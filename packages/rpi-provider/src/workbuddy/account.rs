//! The host saves OAuth access and refresh separately. Keep routing metadata
//! with the access token so switching accounts cannot reuse another user's ID.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const ORIGIN: &str = "https://copilot.tencent.com";
const PREFIX: &str = "wb-cn-v1.";
const SIGN_IN: &str =
    "Sign in to your WorkBuddy account again with rpi auth login --provider workbuddy";
const MAX_TOKEN: usize = 16384;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Account {
    pub access: String,
    pub uid: String,
    pub enterprise: Option<String>,
}

pub(crate) fn valid_token(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_TOKEN && value.bytes().all(|b| b.is_ascii_graphic())
}

impl Account {
    fn valid(&self) -> bool {
        let identifier = |s: &str| s.len() <= 256 && valid_token(s);
        valid_token(&self.access)
            && identifier(&self.uid)
            && self.enterprise.as_deref().is_none_or(identifier)
    }

    pub fn encode(&self) -> Result<String, String> {
        if !self.valid() {
            return Err(SIGN_IN.into());
        }
        let bytes = serde_json::to_vec(self).map_err(|_| SIGN_IN)?;
        Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
    }

    pub fn decode(value: &str) -> Result<Self, String> {
        // An old SDK binding has no bearer credential. Never send it upstream.
        let raw = value
            .strip_prefix(PREFIX)
            .filter(|s| s.len() <= MAX_TOKEN * 3)
            .ok_or(SIGN_IN)?;
        let account: Self =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(raw).map_err(|_| SIGN_IN)?)
                .map_err(|_| SIGN_IN)?;
        if !account.valid() {
            return Err(SIGN_IN.into());
        }
        Ok(account)
    }

    pub fn headers(&self) -> BTreeMap<String, String> {
        let mut headers = BTreeMap::from([
            ("Authorization".into(), format!("Bearer {}", self.access)),
            ("X-User-Id".into(), self.uid.clone()),
            ("X-Domain".into(), "copilot.tencent.com".into()),
            ("X-Product".into(), "SaaS".into()),
            ("X-Requested-With".into(), "XMLHttpRequest".into()),
            (
                "User-Agent".into(),
                concat!("rpi-provider/", env!("CARGO_PKG_VERSION")).into(),
            ),
        ]);
        if let Some(id) = &self.enterprise {
            headers.insert("X-Enterprise-Id".into(), id.clone());
            headers.insert("X-Tenant-Id".into(), id.clone());
        }
        headers
    }
}
