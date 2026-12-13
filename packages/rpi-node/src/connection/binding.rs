//! Device authorization state is private to the connection. Discovery receives
//! a binding identifier and addresses, never the credential or login session.
use rpi_node_discovery::{discover_bound, RemoteRoute};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub id: String,
    pub expires_at: Option<u64>,
    pub revoked: bool,
}

impl Binding {
    /// Resolve an authenticated update or a stored directory at dial time.
    /// The caller supplies the current Unix time in seconds.
    pub fn discover<'a>(
        &self,
        directory_id: &str,
        routes: &'a [RemoteRoute],
        now: u64,
    ) -> Result<&'a [RemoteRoute], &'static str> {
        if self.revoked || self.expires_at.is_some_and(|expiry| expiry <= now) {
            return Err("Device binding is no longer active");
        }
        discover_bound(&self.id, directory_id, routes)
    }
}

pub(super) fn valid_device_key(value: &str) -> bool {
    value.len() == 44
        && value.ends_with('=')
        && value
            .bytes()
            .take(43)
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpi_node_discovery::RemoteMode;

    #[test]
    fn expired_and_revoked_devices_lose_remote_routes() {
        let mut binding = Binding {
            id: "device".into(),
            expires_at: Some(100),
            revoked: false,
        };
        let directory = [RemoteRoute {
            mode: RemoteMode::Auto,
            url: "wss://mesh.example".into(),
        }];
        assert!(binding.discover("device", &directory, 99).is_ok());
        assert!(binding.discover("other", &directory, 99).is_err());
        assert!(binding.discover("device", &directory, 100).is_err());
        binding.expires_at = None;
        binding.revoked = true;
        assert!(binding.discover("device", &directory, 99).is_err());
    }
}
