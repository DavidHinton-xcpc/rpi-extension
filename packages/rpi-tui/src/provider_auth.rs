use serde_json::{json, Value};

use crate::session::Session;

pub(crate) enum Login {
    Key(String),
    Interaction {
        provider: String,
        title: String,
        details: String,
    },
    Waiting {
        provider: String,
        action: OAuthAction,
        cancel: bool,
    },
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum OAuthAction {
    Begin,
    Exchange,
    Revoke,
}

impl OAuthAction {
    pub(crate) fn status(self, provider: &str) -> String {
        match self {
            Self::Begin => format!("Starting OAuth login for {provider}…"),
            Self::Exchange => format!("Completing OAuth login for {provider}…"),
            Self::Revoke => format!("Revoking OAuth credentials for {provider}…"),
        }
    }
}

impl Login {
    pub(crate) fn interaction(provider: String, display: &Value) -> Self {
        let title = display["title"]
            .as_str()
            .unwrap_or("OAuth authorization")
            .to_owned();
        let mut details = Vec::new();
        if let Some(url) = display["url"]
            .as_str()
            .or_else(|| display["verification_uri"].as_str())
        {
            details.push(format!("Open: {url}"));
        }
        if let Some(code) = display["user_code"].as_str() {
            details.push(code.to_owned());
        }
        if let Some(text) = display["instructions"].as_str() {
            details.push(text.to_owned());
        } else if let Some(lines) = display["instructions"].as_array() {
            details.extend(lines.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        if details.is_empty() {
            details.push("Enter the authorization value returned by the provider.".to_owned());
        }
        Self::Interaction {
            provider,
            title,
            details: details.join("\n"),
        }
    }
}

/// Native shortcut semantics, including canonical catalog case. A single
/// unknown token is an Anthropic key, never a provider name to print or log.
pub(crate) fn inline_key<'a>(
    args: &'a str,
    providers: &[crate::options_picker::OptionRow],
) -> Result<(String, &'a str), String> {
    use crate::options_picker::Pick;
    let (first, key) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
    let provider = providers
        .iter()
        .find(|row| row.label.eq_ignore_ascii_case(first));
    match (provider,key.trim()) {
        (Some(_),"") => Err(format!("Missing API key for provider '{first}'.")),
        (None,"") => Ok(("anthropic".into(),first)),
        (Some(row),_) if matches!(row.pick,Pick::Login{oauth:true,..}) =>
            Err(format!("Provider '{first}' uses OAuth. Use /login to start its interactive login.")),
        (Some(row),key) => Ok((row.label.clone(),key)),
        (None,_) => Err(format!("Unknown provider '{first}'. Use /login to choose a provider, or /login <api-key> for the Anthropic shortcut.")),
    }
}

pub(crate) fn login_args(text: &str) -> Option<&str> {
    text.trim_start()
        .strip_prefix("/login")?
        .strip_prefix(char::is_whitespace)
}

pub(crate) async fn save_key(session: &Session, provider: &str, key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err(format!("API key for {provider} cannot be empty."));
    }
    if key.len() > 16 * 1024 {
        return Err("API key exceeds 16 KiB.".into());
    }
    session
        .command(json!({"type":"set_api_key","provider":provider,"apiKey":key}))
        .await
        .map(|_| ())
        .map_err(|error| format!("Could not save {provider} credentials: {error}"))
}

#[derive(Default)]
pub(crate) struct ProviderForm {
    step: usize,
    fields: serde_json::Map<String, Value>,
}

impl ProviderForm {
    const FIELDS: [(&str, &str, &str); 6] = [
        (
            "provider",
            "Provider id — a short unique name, e.g. openrouter.",
            "openrouter",
        ),
        ("api", "Protocol — choose one with ↑/↓ and Enter", ""),
        (
            "baseUrl",
            "Base URL — OpenAI-compatible endpoints usually end in /v1.",
            "https://api.example.com/v1",
        ),
        (
            "apiKey",
            "API key — a literal sk-… or an env reference like $SOME_API_KEY.",
            "$SOME_API_KEY",
        ),
        ("modelId", "Model id — at least one.", "my-model"),
        (
            "modelName",
            "Model name — optional, empty keeps the id.",
            "My Model",
        ),
    ];

    pub(crate) fn prompt(&self) -> (String, &'static str, &'static str) {
        let (_, question, placeholder) = Self::FIELDS[self.step];
        (
            format!(
                "Add provider · step {}/{}",
                self.step + 1,
                Self::FIELDS.len()
            ),
            question,
            placeholder,
        )
    }

    pub(crate) fn protocol(&self) -> bool {
        Self::FIELDS[self.step].0 == "api"
    }

    pub(crate) fn masked(&self) -> bool {
        Self::FIELDS[self.step].0 == "apiKey"
    }

    fn has_next_step(&self) -> bool {
        self.step + 1 < Self::FIELDS.len()
    }

    pub(crate) fn submit(&mut self, input: &str) -> Result<Option<Value>, String> {
        let input = input.trim();
        if input.len() > 4096 || input.chars().any(char::is_control) {
            return Err("Enter a single line of at most 4096 bytes".into());
        }
        let (field, _, _) = Self::FIELDS[self.step];
        let value = match field {
            "provider"
                if crate::appearance::configured_providers()?
                    .iter()
                    .any(|p| p.id == input) =>
            {
                return Err(format!(
                    "Provider \"{input}\" already exists. Choose another id."
                ));
            }
            "api" => match input {
                "1" => "openai-completions",
                "2" => "anthropic-messages",
                "3" => "openai-responses",
                _ => return Err("Choose a provider protocol by number".into()),
            },
            "baseUrl" if !(input.starts_with("http://") || input.starts_with("https://")) => {
                return Err(format!(
                    "Invalid URL \"{input}\". It must start with http:// or https://."
                ));
            }
            _ => input,
        };
        self.fields.insert(field.into(), json!(value));
        if self.has_next_step() {
            self.step += 1;
            Ok(None)
        } else {
            let mut request = self.fields.clone();
            request.insert("type".into(), json!("set_provider_config"));
            Ok(Some(Value::Object(request)))
        }
    }
}
