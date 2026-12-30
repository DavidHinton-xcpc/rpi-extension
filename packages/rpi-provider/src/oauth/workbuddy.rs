//! WorkBuddy China browser authorization. A check exchanges only the state
//! issued to this registration. Desktop credentials are never imported.
use super::{
    bounded_json, credential, envelope, interaction, oauth_json, required_string,
    MAX_TOKEN_RESPONSE_BYTES,
};
use crate::workbuddy::{save_catalog, valid_token, Account, ORIGIN};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;

const LIFETIME: Duration = Duration::from_secs(300);
// A single exchange may read the token, account, and catalog in sequence.
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
const CONFIG_LIMIT: usize = 2 * 1024 * 1024;
const TOKEN_PENDING: u64 = 11217;
const ACCOUNT_PENDING: u64 = 12151;
const INVALID: &str = "Invalid WorkBuddy sign-in response";
const RESTART: &str = "Start a new WorkBuddy sign-in";

pub(super) struct Login {
    state: String,
    display: Value,
    code: String,
    deadline: Instant,
    token: Option<Value>,
}

fn response(
    (status, body): (reqwest::StatusCode, Value),
    pending: Option<u64>,
) -> Result<Option<Value>, String> {
    let code = body["code"].as_u64().ok_or(INVALID)?;
    if Some(code) == pending {
        return Ok(None);
    }
    if !status.is_success() || code != 0 {
        return Err("WorkBuddy rejected sign-in".into());
    }
    if pending.is_some()
        && (body["data"].is_null() || body["data"].as_object().is_some_and(|o| o.is_empty()))
    {
        return Ok(None);
    }
    Ok(Some(body["data"].clone()))
}

impl Login {
    fn new(data: &Value) -> Result<Self, String> {
        let state = required_string(data, "state")?;
        let url = Url::parse(required_string(data, "authUrl")?).map_err(|_| INVALID)?;
        if !valid_token(state)
            || state.len() > 512
            || url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.fragment().is_some()
            || url.as_str().len() > 8192
            || !matches!(
                url.host_str(),
                Some("copilot.tencent.com" | "www.codebuddy.cn" | "www.workbuddy.cn")
            )
            || !url
                .query_pairs()
                .filter(|(key, _)| key == "state")
                .map(|(_, value)| value)
                .eq([state])
        {
            return Err(INVALID.into());
        }
        let code = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        let mut display = interaction("Sign in to WorkBuddy (China)", &url,
            &format!("Complete sign-in in your browser, then check sign-in or enter {code} in the terminal."));
        display["payload"]["display"]["user_code"] = json!(code);
        display["payload"]["display"]["verification_uri"] = json!(url.as_str());
        Ok(Self {
            state: state.to_owned(),
            display,
            code,
            deadline: Instant::now() + LIFETIME,
            token: None,
        })
    }

    fn check(&mut self, origin: &str, dir: &std::path::Path) -> Result<Value, String> {
        if self.token.is_none() {
            let state = self.state.clone();
            let result = bounded_json(
                &format!("{origin}/v2/plugin/auth/token"),
                MAX_TOKEN_RESPONSE_BYTES,
                STEP_TIMEOUT,
                move |client, url| client.get(url).query(&[("state", state)]),
            )?;
            self.token = response(result, Some(TOKEN_PENDING))?;
        }
        let Some(token) = self.token.as_ref() else {
            return Ok(self.display.clone());
        };
        let access = access_token(token)?.to_owned();
        let state = self.state.clone();
        let result = bounded_json(
            &format!("{origin}/v2/plugin/login/account"),
            MAX_TOKEN_RESPONSE_BYTES,
            STEP_TIMEOUT,
            move |client, url| {
                client
                    .get(url)
                    .query(&[("state", state)])
                    .bearer_auth(access)
                    .header("X-Domain", "copilot.tencent.com")
                    .header("X-No-User-Id", "true")
                    .header("X-No-Enterprise-Id", "true")
            },
        )?;
        let Some(who) = response(result, Some(ACCOUNT_PENDING))? else {
            return Ok(self.display.clone());
        };
        if Instant::now() >= self.deadline {
            return Err(RESTART.into());
        }
        let account = Account {
            access: access_token(token)?.into(),
            uid: required_string(&who, "uid")?.into(),
            enterprise: who["enterpriseId"]
                .as_str()
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
        };
        let credentials = tokens(&account, token, "")?;
        // Catalog availability does not decide whether the user signed in.
        let catalog = catalog(origin, &account).unwrap_or_else(|_| json!([]));
        if Instant::now() >= self.deadline {
            return Err(RESTART.into());
        }
        save_catalog(dir, &catalog)?;
        Ok(credentials)
    }
}

fn access_token(data: &Value) -> Result<&str, String> {
    if !data["domain"].is_null()
        && !matches!(data["domain"].as_str(), Some("" | "copilot.tencent.com"))
    {
        return Err("Unsupported WorkBuddy account domain".into());
    }
    let access = required_string(data, "accessToken")?;
    if !valid_token(access) {
        return Err(INVALID.into());
    }
    Ok(access)
}

fn tokens(account: &Account, data: &Value, previous: &str) -> Result<Value, String> {
    // A token may omit account metadata, but it cannot change the identity
    // established by the account exchange or the host's saved binding.
    if (!data["uid"].is_null() && data["uid"].as_str() != Some(&account.uid))
        || (!data["enterpriseId"].is_null()
            && data["enterpriseId"].as_str()
                != Some(account.enterprise.as_deref().unwrap_or_default()))
    {
        return Err(INVALID.into());
    }
    let refresh = match &data["refreshToken"] {
        Value::Null => previous,
        Value::String(token) if token.is_empty() => previous,
        Value::String(token) => token,
        _ => return Err(INVALID.into()),
    };
    if !refresh.is_empty() && !valid_token(refresh) {
        return Err(INVALID.into());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| INVALID)?
        .as_secs();
    // Missing expiry is allowed by the host. Malformed and negative values
    // must not silently become credentials without an expiry.
    let time_field = |key: &str| match &data[key] {
        Value::Null => Ok(None),
        value => value.as_u64().map(Some).ok_or(INVALID),
    };
    let expires = match time_field("expiresAt")?.filter(|n| *n > 0) {
        Some(ms) if ms >= 1_000_000_000_000 => ms / 1000,
        Some(seconds) => seconds,
        None => match time_field("expiresIn")? {
            Some(seconds) => now.checked_add(seconds).ok_or(INVALID)?,
            None => 0,
        },
    };
    if expires != 0 && expires <= now {
        return Err(INVALID.into());
    }
    Ok(credential(
        &account.encode()?,
        refresh,
        i64::try_from(expires).map_err(|_| INVALID)?,
    ))
}

fn catalog(origin: &str, account: &Account) -> Result<Value, String> {
    let headers = account.headers();
    let result = bounded_json(
        &format!("{origin}/v3/config"),
        CONFIG_LIMIT,
        STEP_TIMEOUT,
        move |client, url| {
            headers
                .into_iter()
                .fold(client.get(url), |request, (name, value)| {
                    request.header(name, value)
                })
        },
    )?;
    let config = response(result, None)?.ok_or(INVALID)?;
    let ids = config["agents"]
        .as_array()
        .and_then(|agents| agents.iter().find(|a| a["name"] == "cli"))
        .and_then(|agent| agent["models"].as_array())
        .ok_or(INVALID)?;
    let models = config["models"].as_array().ok_or(INVALID)?;
    let mut result = Vec::new();
    for id in ids.iter().filter_map(Value::as_str).take(256) {
        let Some(m) = models.iter().find(|m| m["id"] == id) else {
            continue;
        };
        if m["configurable"] == true || m["supportsToolCall"] == false || id.len() > 160 {
            continue;
        }
        let name = m["name"]
            .as_str()
            .filter(|s| s.len() < 256 && !s.contains(char::is_control))
            .unwrap_or(id);
        result.push(
            json!({"id":id,"name":name,"input":m["maxInputTokens"].as_u64(),
            "output":m["maxOutputTokens"].as_u64(),"images":m["supportsImages"]==true,
            "reasoning":m["supportsReasoning"]==true || m["reasoning"].is_object()}),
        );
    }
    Ok(Value::Array(result))
}

fn refresh(origin: &str, stored: &Value) -> Result<Value, String> {
    let mut account = Account::decode(required_string(stored, "access")?)?;
    let previous = required_string(stored, "refresh")?;
    if !valid_token(previous) {
        return Err(RESTART.into());
    }
    let token = previous.to_owned();
    let enterprise = account.enterprise.clone();
    let result = oauth_json(
        &format!("{origin}/v2/plugin/auth/token/refresh"),
        move |client, url| {
            let mut post = client
                .post(url)
                .header("X-Refresh-Token", token)
                .header("X-Auth-Refresh-Source", "plugin")
                .header("X-Domain", "copilot.tencent.com");
            if let Some(id) = enterprise {
                post = post
                    .header("X-Enterprise-Id", &id)
                    .header("X-Tenant-Id", id);
            }
            post.json(&json!({}))
        },
    )?;
    let data = response(result, None)?.ok_or(INVALID)?;
    account.access = access_token(&data)?.into();
    tokens(&account, &data, previous)
}

pub(super) fn action(
    pending: &Mutex<Option<Login>>,
    action: &str,
    input: &Value,
) -> Result<Value, String> {
    handle(
        pending,
        action,
        input,
        ORIGIN,
        &crate::workbuddy::directory()?,
    )
}

fn handle(
    pending: &Mutex<Option<Login>>,
    action: &str,
    input: &Value,
    origin: &str,
    dir: &std::path::Path,
) -> Result<Value, String> {
    let mut active = pending.lock().map_err(|_| RESTART)?;
    match action {
        "begin" => {
            active.take();
            let result = oauth_json(&format!("{origin}/v2/plugin/auth/state"), |client, url| {
                client
                    .post(url)
                    .query(&[("platform", "workbuddy")])
                    .header("X-No-Authorization", "true")
                    .header("X-No-User-Id", "true")
                    .header("X-No-Enterprise-Id", "true")
                    .header("X-No-Department-Info", "true")
                    .json(&json!({}))
            })?;
            let login = Login::new(&response(result, None)?.ok_or(INVALID)?)?;
            let display = login.display.clone();
            *active = Some(login);
            Ok(display)
        }
        "exchange" => {
            if input.get("cancel").is_some_and(|v| !v.is_boolean()) {
                return Err(INVALID.into());
            }
            let login = active.as_ref().ok_or(RESTART)?;
            if login.deadline <= Instant::now() {
                active.take();
                return Err(RESTART.into());
            }
            if input["value"] != login.code {
                return Err("Enter the current WorkBuddy confirmation code".into());
            }
            let mut login = active.take().ok_or(RESTART)?;
            if input["cancel"] == true {
                return Ok(envelope("success", json!({})));
            }
            let step = login.check(origin, dir)?;
            if step["kind"] == "interaction" {
                *active = Some(login);
            }
            Ok(step)
        }
        "refresh" => refresh(origin, &input["credential"]),
        "revoke" => {
            active.take();
            Ok(envelope("success", json!({})))
        }
        _ => Err("Unknown WorkBuddy authorization action".into()),
    }
}

#[cfg(test)]
mod tests;
