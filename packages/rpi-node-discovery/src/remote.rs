//! A private, per-binding directory. Endpoints come from the previously
//! authenticated node. They are never broadcast as public mDNS observations.
use serde::{Deserialize, Serialize};

pub const MAX_CONTACTS: usize = 16;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RemoteMode {
    Auto,
    Relay,
    P2p,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemoteRoute {
    pub mode: RemoteMode,
    pub url: String,
}

/// Resolve only the exact binding the caller selected. A rejected update must
/// not replace the caller's last known directory. Do not accept wildcard IDs.
pub fn discover_bound<'a>(
    expected: &str,
    advertised: &str,
    routes: &'a [RemoteRoute],
) -> Result<&'a [RemoteRoute], &'static str> {
    if expected.is_empty() || expected.len() > 128 || expected != advertised {
        return Err("Remote directory does not match the binding");
    }
    validate_contacts(routes.iter().map(|route| route.url.as_str()))?;
    Ok(routes)
}

/// Validate the whole supplied set before returning any address. Preserve
/// caller order and reject duplicates, credentials and query parameters.
pub fn validate_contacts<'a>(peers: impl IntoIterator<Item = &'a str>) -> Result<(), &'static str> {
    const INVALID: &str = "Expected 1 to 16 distinct remote contact URLs";
    let mut seen = std::collections::HashSet::new();
    for peer in peers {
        if seen.len() >= MAX_CONTACTS || peer.len() > 512 {
            return Err(INVALID);
        }
        let url = url::Url::parse(peer).map_err(|_| INVALID)?;
        if peer.chars().any(|c| c.is_control() || c.is_whitespace())
            || peer.contains(['@', '#', '?', '\\', '"'])
            || !peer
                .split_once("://")
                .is_some_and(|(_, rest)| !rest.starts_with('/'))
            || !url.has_host()
            || url.port_or_known_default().is_none_or(|p| p == 0)
            || !matches!(url.scheme(), "wss" | "tcp" | "udp")
            || (url.scheme() != "wss" && !url.path().is_empty())
            || !seen.insert(url)
        {
            return Err(INVALID);
        }
    }
    if seen.is_empty() {
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_never_crosses_bindings_or_partially_replaces_the_directory() {
        let mut routes = [
            RemoteRoute {
                mode: RemoteMode::P2p,
                url: "wss://one.example".into(),
            },
            RemoteRoute {
                mode: RemoteMode::Relay,
                url: "udp://two.example:1111".into(),
            },
        ];
        assert_eq!(discover_bound("a", "a", &routes).unwrap(), &routes);
        assert!(discover_bound("a", "b", &routes).is_err());
        assert!(discover_bound("", "", &routes).is_err());
        assert!(discover_bound("a", "a", &[]).is_err());
        routes[1].url = "wss://ONE.example/".into();
        assert!(discover_bound("a", "a", &routes).is_err());
        routes[1].url = "tcp://user@two.example:1111".into();
        assert!(discover_bound("a", "a", &routes).is_err());
    }

    #[test]
    fn remote_discovery_is_bounded() {
        let urls: Vec<_> = (0..=MAX_CONTACTS)
            .map(|n| format!("wss://{n}.example"))
            .collect();
        assert!(validate_contacts(urls[..MAX_CONTACTS].iter().map(String::as_str)).is_ok());
        assert!(validate_contacts(urls.iter().map(String::as_str)).is_err());
    }
}
