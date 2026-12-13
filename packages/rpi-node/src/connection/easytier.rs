//! Transport policy for rpi-node clients and supervisors. No endpoint defaults.
use serde::Deserialize;
use std::{ffi::CString, path::Path};

use rpi_node_discovery::validate_contacts;
pub use rpi_node_discovery::RemoteMode as Mode;

const HOST: &str = "10.201.17.2";
const FLAGS: &str = "[flags]
no_tun = true
disable_relay_data = true
enable_ipv6 = false
disable_kcp_input = true
disable_quic_input = true";

fn quote(value: &str) -> Result<String, &'static str> {
    serde_json::to_string(value).map_err(|_| "Invalid EasyTier string")
}

/// Keep the supplied order. The caller selects the provider and addresses.
pub fn parse_peers(value: &str) -> Result<Vec<String>, String> {
    const INVALID: &str = "Expected 1 to 16 distinct EasyTier peer URLs";
    let peers: Vec<String> = serde_json::from_str(value).map_err(|_| INVALID)?;
    validate_contacts(peers.iter().map(String::as_str))?;
    Ok(peers)
}

/// Build a host limited to a single TCP port. The optional storage directory
/// enables device credentials. Callers own storage and the instance lifetime.
pub fn host_config(
    instance: &str,
    name: &str,
    secret: &str,
    port: u16,
    relay: &str,
    peers: &[String],
    storage: Option<&Path>,
) -> Result<CString, &'static str> {
    if port == 0 {
        return Err("Invalid EasyTier service port");
    }
    validate_contacts(std::iter::once(relay).chain(peers.iter().map(String::as_str)))?;
    let instance = quote(instance)?;
    let (credential_file, secure_mode) = if let Some(storage) = storage {
        let path = storage.join("credentials.json");
        let path = quote(path.to_str().ok_or("Invalid EasyTier credentials path")?)?;
        (
            format!("credential_file = {path}\n"),
            "[secure_mode]\nenabled = true\n",
        )
    } else {
        (String::new(), "")
    };
    let mut peer_config = format!("[[peer]]\nuri = {}\n", quote(relay)?);
    for peer in peers {
        peer_config.push_str(&format!("[[peer]]\nuri = {}\n", quote(peer)?));
    }
    let name = quote(name)?;
    let secret = quote(secret)?;
    let acl = isolation(port, false);
    let config = format!(
        r#"instance_name = {instance}
ipv4 = "{HOST}"
listeners = []
{credential_file}
[network_identity]
network_name = {name}
network_secret = {secret}

{secure_mode}
{FLAGS}
encryption_algorithm = "aes-gcm"

{peer_config}
{acl}"#
    );
    CString::new(config).map_err(|_| "Invalid EasyTier configuration")
}

/// One isolated loopback listener. Never derive addresses or ports from a
/// discovery response apart from the authenticated service port and peer URL.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Forward {
    pub instance: String,
    pub network: String,
    pub credential: String,
    pub mode: Mode,
    pub url: String,
    pub local_port: u16,
    pub port: u16,
}

impl Forward {
    pub fn config(&self) -> Result<String, &'static str> {
        validate_contacts([self.url.as_str()])?;
        if self.instance.is_empty()
            || self.instance.len() > 128
            || self.network.is_empty()
            || self.network.len() > 256
            || !super::binding::valid_device_key(&self.credential)
        {
            return Err("Invalid device profile");
        }
        let instance = quote(&self.instance)?;
        let name = quote(&self.network)?;
        let key = quote(&self.credential)?;
        let peer = quote(&self.url)?;
        let p2p_only = self.mode == Mode::P2p;
        let disable_p2p = self.mode == Mode::Relay;
        let forward = local_forward(self.local_port, self.port)?;
        Ok(format!(
            r#"instance_name = {instance}
dhcp = true
listeners = []

[network_identity]
network_name = {name}

[secure_mode]
enabled = true
local_private_key = {key}

{FLAGS}
bind_device = false
p2p_only = {p2p_only}
disable_p2p = {disable_p2p}

[[peer]]
uri = {peer}

{forward}"#
        ))
    }
}

pub fn local_forward(local: u16, port: u16) -> Result<String, &'static str> {
    if local == 0 || port == 0 {
        return Err("Invalid forward port");
    }
    let acl = isolation(port, true);
    Ok(format!(
        r#"[[port_forward]]
bind_addr = "127.0.0.1:{local}"
dst_addr = "{HOST}:{port}"
proto = "tcp"

{acl}"#
    ))
}

// EasyTier tracks replies. Clients cannot accept inbound requests. Both roles
// block subnet forwarding (3) independently of disable_relay_data.
fn isolation(port: u16, client: bool) -> String {
    let chain = |name: &str, kind: u8| {
        format!(
            r#"[[acl.acl_v1.chains]]
name = "{name}"
chain_type = {kind}
enabled = true
default_action = 2

"#
        )
    };
    let mut acl = String::new();
    if client {
        acl.push_str(&chain("no_inbound", 1));
    }
    acl.push_str(&chain("service_tls", if client { 2 } else { 1 }));
    acl.push_str(&format!(
        r#"[[acl.acl_v1.chains.rules]]
name = "allow_service_tls"
priority = 1000
protocol = 1
destination_ips = ["{HOST}/32"]
ports = ["{port}"]
action = 1
enabled = true

"#
    ));
    acl.push_str(&chain("no_subnets", 3));
    acl
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_is_loopback_only_and_forbids_transit() {
        let mut profile = Forward {
            instance: "example".into(),
            network: "private".into(),
            credential: "A".repeat(43) + "=",
            url: "wss://custom.example/signal".into(),
            mode: Mode::Auto,
            port: 9443,
            local_port: 44555,
        };
        for mode in [Mode::P2p, Mode::Relay, Mode::Auto] {
            profile.mode = mode;
            let config = profile.config().unwrap();
            assert!(config.contains(&format!("p2p_only = {}", mode == Mode::P2p)));
            assert!(config.contains(&format!("disable_p2p = {}", mode == Mode::Relay)));
            assert!(config.contains("disable_relay_data = true"));
            assert!(config.contains("127.0.0.1:44555"));
            assert!(config.contains("10.201.17.2:9443"));
            assert_eq!(config.matches("default_action = 2").count(), 3);
            assert_eq!(config.matches("[[acl.acl_v1.chains.rules]]").count(), 1);
        }
        profile.url = "tcp://a:1234\n[[peer]]".into();
        assert!(profile.config().is_err());
        assert!(local_forward(0, 10).is_err());
    }
}
