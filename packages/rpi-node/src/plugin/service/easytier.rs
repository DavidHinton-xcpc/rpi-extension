//! Optional userspace mesh inside the rpi-node extension.
use crate::connection::easytier::{host_config as instance_config, parse_peers};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    ffi::CString,
    fs::{self, File},
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{Instant, MissedTickBehavior};

#[allow(unsafe_code)] // The pinned SDK ABI is bound in one module.
mod sdk;

const BUNDLED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/easytier-ffi.bin"));
const PROTOCOL: &str = "workrpi-easytier-credentials-v1";

pub(super) struct Supervisor {
    sdk: std::sync::Arc<sdk::Library>,
    directory: tempfile::TempDir,
    relay: String,
    peers: Vec<String>,
}

impl Supervisor {
    pub(super) fn configured() -> Result<Option<Self>, String> {
        let contacts = match std::env::var("RPI_NODE_EASYTIER_PEERS") {
            Ok(value) => parse_peers(&value)?,
            Err(std::env::VarError::NotPresent) => {
                let relay = std::env::var("RPI_NODE_EASYTIER_RELAY")
                    .ok()
                    .or_else(|| option_env!("RPI_NODE_EASYTIER_RELAY").map(str::to_owned));
                let Some(relay) = relay.filter(|value| !value.is_empty()) else {
                    return Ok(None);
                };
                if relay.len() > 512 || relay.chars().any(char::is_control) {
                    return Err("Invalid EasyTier relay address".into());
                }
                vec![relay]
            }
            Err(_) => return Err("Invalid EasyTier peers".into()),
        };
        let (relay, peers) = contacts.split_first().expect("non-empty peer list");
        let directory = control_directory().map_err(|error| error.to_string())?;
        std::fs::write(directory.path().join("relay"), relay).map_err(|error| error.to_string())?;
        let sdk = sdk::Library::open(&library_path(directory.path())?)?;
        if sdk.supports_credentials() {
            fs::write(
                directory.path().join("peers.json"),
                json!(contacts).to_string(),
            )
            .map_err(|e| e.to_string())?;
            // An explicit capability lets newer hosts refuse older supervisors
            // without changing the credential format used by existing clients.
            fs::write(directory.path().join("isolation"), "app-tls-only-v1")
                .map_err(|error| error.to_string())?;
            fs::write(directory.path().join("protocol"), PROTOCOL)
                .map_err(|error| error.to_string())?;
        }
        Ok(Some(Self {
            sdk,
            directory,
            relay: relay.clone(),
            peers: peers.to_vec(),
        }))
    }

    pub(super) fn directory(&self) -> &Path {
        self.directory.path()
    }

    pub(super) async fn run(self) {
        let mut interval = tokio::time::interval(Duration::from_millis(100));
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut instance = None;
        let mut generation = None;
        let mut next_start = Instant::now();
        loop {
            interval.tick().await;
            let desired = RequestedProfile::read(self.directory());
            if desired != generation {
                // Stop before applying a replacement, even if both reads saw a
                // file. WorkrPi can remove and recreate it between our ticks.
                instance = None;
                generation = desired;
                next_start = Instant::now();
            }
            if let Some(Running { credentials, .. }) = &instance {
                if let Some((network, port)) = credentials {
                    self.serve_requests(network, *port);
                }
                continue;
            }
            if Instant::now() < next_start {
                continue;
            }
            if let Some(request) = &generation {
                next_start = Instant::now() + Duration::from_secs(3);
                match self.start_profile(&request.profile) {
                    Ok(running) => instance = Some(running),
                    Err(error) => eprintln!("rpi-node could not enable EasyTier: {error}"),
                }
            }
        }
    }

    fn start_profile(&self, profile: &Profile) -> Result<Running, &'static str> {
        let (config, credentials) = match profile {
            Profile::Legacy(profile) => (profile.config(&self.relay)?, None),
            Profile::Secure(profile) => {
                if !self.sdk.supports_credentials() {
                    return Err("EasyTier SDK does not support device credentials");
                }
                let network = Network::load(&profile.storage)?;
                let config = instance_config(
                    "work-node",
                    &network.name,
                    &network.secret,
                    profile.port,
                    &self.relay,
                    &self.peers,
                    Some(&profile.storage),
                )?;
                (config, Some((network, profile.port)))
            }
        };
        Ok(Running {
            _instance: self.sdk.start(&config)?,
            credentials,
        })
    }

    fn serve_requests(&self, network: &Network, port: u16) {
        let Ok(entries) = std::fs::read_dir(self.directory()) else {
            return;
        };
        for entry in entries
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("request-"))
            .take(32)
        {
            let directory = entry.path();
            let request = directory.join("request.json");
            let claimed = directory.join("processing.json");
            if std::fs::rename(request, &claimed).is_err() {
                continue;
            }
            let result = self.handle_request(&claimed, network, port);
            let response = match result {
                Ok(result) => json!({"result": result}),
                Err(error) => json!({"error": error}),
            };
            let _ = save_json(&directory.join("response.json"), &response);
        }
    }

    fn handle_request(
        &self,
        path: &Path,
        network: &Network,
        port: u16,
    ) -> Result<Value, &'static str> {
        let request: Request = read_json(path, 1024)?;
        if let Request::Revoke { id } = &request {
            uuid::Uuid::parse_str(id).map_err(|_| "Invalid EasyTier credential ID")?;
        }
        let input =
            CString::new(serde_json::to_vec(&request).map_err(|_| "Invalid EasyTier request")?)
                .map_err(|_| "Invalid EasyTier request")?;
        let response = self.sdk.credentials(&input)?;
        match request {
            Request::Issue => {
                let credential = response["credential"]
                    .as_str()
                    .ok_or("Missing EasyTier credential")?;
                let id = response["id"]
                    .as_str()
                    .ok_or("Missing EasyTier credential ID")?;
                Ok(
                    json!({"relay": self.relay, "network": network.name, "credential": credential, "id": id, "port": port}),
                )
            }
            Request::List | Request::Revoke { .. } => Ok(response),
        }
    }
}

struct Running {
    _instance: sdk::Instance,
    credentials: Option<(Network, u16)>,
}

fn control_directory() -> io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("rpi-node-easytier-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

#[derive(PartialEq)]
struct RequestedProfile {
    // Keeping the old handle open prevents its identity from being reused
    // after a delete. It also distinguishes replacements with identical JSON.
    file: same_file::Handle,
    profile: Profile,
}

impl RequestedProfile {
    fn read(directory: &Path) -> Option<Self> {
        let secure_path = directory.join("workrpi-secure.json");
        let secure = secure_path.try_exists().ok()?;
        let (path, limit) = if secure {
            (secure_path, 4096)
        } else {
            (directory.join("workrpi.json"), 2048)
        };
        if !path.is_file() {
            return None;
        }
        let file = same_file::Handle::from_file(File::open(path).ok()?).ok()?;
        let mut bytes = Vec::new();
        file.as_file()
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > limit {
            return None;
        }
        let profile = if secure {
            Profile::Secure(serde_json::from_slice(&bytes).ok()?)
        } else {
            Profile::Legacy(serde_json::from_slice(&bytes).ok()?)
        };
        Some(Self { file, profile })
    }
}

#[derive(PartialEq)]
enum Profile {
    Legacy(LegacyProfile),
    Secure(SecureProfile),
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct LegacyProfile {
    relay: String,
    network: String,
    secret: String,
    port: u16,
}

impl LegacyProfile {
    fn config(&self, relay: &str) -> Result<CString, &'static str> {
        let hex = |value: &str, length| {
            value.len() == length
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        };
        if self.relay != relay
            || self
                .network
                .strip_prefix("work-")
                .is_none_or(|value| !hex(value, 32))
            || !hex(&self.secret, 64)
            || self.port == 0
        {
            return Err("Invalid WorkrPi tunnel profile");
        }
        instance_config(
            "work-node",
            &self.network,
            &self.secret,
            self.port,
            relay,
            &[],
            None,
        )
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct SecureProfile {
    storage: PathBuf,
    port: u16,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Issue,
    List,
    Revoke { id: String },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Network {
    name: String,
    secret: String,
}

impl Network {
    fn load(storage: &Path) -> Result<Self, &'static str> {
        if !storage.is_absolute() || !storage.is_dir() {
            return Err("Invalid EasyTier storage directory");
        }
        let path = storage.join("network.json");
        if path.exists() {
            return read_json(&path, 1024);
        }
        let network = Self {
            name: format!("work-{}", uuid::Uuid::new_v4().simple()),
            secret: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
        };
        save_json(&path, &network)?;
        Ok(network)
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, maximum: u64) -> Result<T, &'static str> {
    let file = std::fs::File::open(path).map_err(|_| "Could not read EasyTier configuration")?;
    if file.metadata().map_err(|_| "Invalid EasyTier file")?.len() > maximum {
        return Err("EasyTier configuration is too large");
    }
    serde_json::from_reader(file.take(maximum)).map_err(|_| "Invalid EasyTier configuration")
}

fn save_json(path: &Path, value: &impl Serialize) -> Result<(), &'static str> {
    let parent = path.parent().ok_or("Invalid EasyTier file path")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| "Cannot save EasyTier configuration")?;
    serde_json::to_writer(file.as_file_mut(), value)
        .map_err(|_| "Cannot encode EasyTier configuration")?;
    file.flush()
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| "Cannot save EasyTier configuration")?;
    file.persist(path)
        .map_err(|_| "Cannot replace EasyTier configuration")?;
    Ok(())
}

#[test]
fn peers_are_provider_neutral_and_ordered() {
    let peers = [
        "wss://one.example/signal",
        "tcp://two.example:11010",
        "udp://three.example:11010",
        "wss://four.example",
    ];
    assert_eq!(parse_peers(&json!(peers).to_string()).unwrap(), peers);
    for bad in [
        json!([]),
        json!(["tcp://host"]),
        json!(["wss://first", "wss://FIRST/"]),
        json!(["wss://user@host"]),
        json!(["udp://host:0"]),
        json!(["wss://host?secret=x"]),
        json!([{"mode":"p2p","url":"wss://host"}]),
        json!(["ws://host"]),
    ] {
        assert!(parse_peers(&bad.to_string()).is_err());
    }
}

fn library_path(directory: &Path) -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("RPI_NODE_EASYTIER_LIBRARY") {
        let path = PathBuf::from(path);
        return if path.is_absolute() && path.is_file() {
            Ok(path)
        } else {
            Err("EasyTier SDK requires an absolute library path".into())
        };
    }
    if BUNDLED.is_empty() {
        return Err("This rpi-node build has no bundled EasyTier SDK".into());
    }
    materialize_bundled_library(directory).map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn materialize_bundled_library(directory: &Path) -> io::Result<PathBuf> {
    let path = directory.join(format!(
        "{}easytier_ffi{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));

    let mut output = fs::OpenOptions::new();
    output.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        output.mode(0o600);
    }
    output.open(&path)?.write_all(BUNDLED)?;
    Ok(path)
}

#[cfg(windows)]
fn materialize_bundled_library(_: &Path) -> io::Result<PathBuf> {
    use sha2::{Digest as _, Sha256};

    // Windows keeps a loaded DLL locked. Cache the exact SDK separately so
    // shutdown can remove the private profile directory, and reuse the DLL on
    // later starts instead of leaving a new locked temporary file each time.
    let directory = crate::plugin::identity_path()
        .map_err(io::Error::other)?
        .with_file_name("easytier-sdk");
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!("easytier_ffi-{:x}.dll", Sha256::digest(BUNDLED)));
    if !path.try_exists()? {
        let mut staged = tempfile::NamedTempFile::new_in(directory)?;
        staged.write_all(BUNDLED)?;
        match staged.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.error),
        }
    }
    let mut cached = io::BufReader::new(File::open(&path)?);
    let mut buffer = [0; 8192];
    for chunk in BUNDLED.chunks(buffer.len()) {
        let read = &mut buffer[..chunk.len()];
        cached.read_exact(read)?;
        if read != chunk {
            return Err(io::Error::other(
                "Cached EasyTier SDK does not match the bundled library",
            ));
        }
    }
    if cached.read(&mut buffer[..1])? != 0 {
        return Err(io::Error::other(
            "Cached EasyTier SDK does not match the bundled library",
        ));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn control_directory_and_extracted_sdk_are_private_at_creation() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = control_directory().unwrap();
        let sdk = materialize_bundled_library(directory.path()).unwrap();
        for path in [directory.path(), &sdk] {
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
        assert_eq!(
            materialize_bundled_library(directory.path())
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn work_profile_restores_the_private_network_and_limits_access_to_app_tls() {
        let folder = tempfile::tempdir().unwrap();
        let profile = SecureProfile {
            storage: folder.path().to_owned(),
            port: 13033,
        };
        let network = Network::load(folder.path()).unwrap();
        let restored = Network::load(folder.path()).unwrap();
        assert_eq!(network.name, restored.name);
        assert_eq!(network.secret, restored.secret);
        let config = instance_config(
            "work-node",
            &network.name,
            &network.secret,
            profile.port,
            "tcp://127.0.0.1:11010",
            &[
                "wss://signal.example".into(),
                "udp://relay.example:1234".into(),
            ],
            Some(&profile.storage),
        )
        .unwrap();
        let config = config.to_str().unwrap();
        assert!(config.contains("[secure_mode]\nenabled = true"));
        assert!(config.contains("credential_file = "));
        assert_eq!(config.matches("[[peer]]").count(), 3);
        assert!(
            config.contains("wss://signal.example") && config.contains("udp://relay.example:1234")
        );
        assert!(config.contains("no_tun = true"));
        assert!(config.contains("listeners = []"));
        assert!(config.contains("disable_relay_data = true"));
        let chains: Vec<_> = config.split("[[acl.acl_v1.chains]]").skip(1).collect();
        assert_eq!(chains.len(), 2);
        for chain in &chains {
            assert!(chain.contains("enabled = true\ndefault_action = 2"));
        }
        assert!(chains[0].contains("chain_type = 1"));
        assert!(chains[0].contains("protocol = 1\ndestination_ips = [\"10.201.17.2/32\"]"));
        assert!(chains[0].contains("ports = [\"13033\"]"));
        assert!(chains[1].contains("chain_type = 3"));
        assert!(!chains[1].contains("rules"));
        assert_eq!(config.matches("[[acl.acl_v1.chains.rules]]").count(), 1);
    }

    #[test]
    fn work_profile_produces_a_userspace_instance_with_a_single_allowed_port() {
        let folder = tempfile::tempdir().unwrap();
        let request = folder.path().join("workrpi.json");
        let relay = "tcp://127.0.0.1:11010";
        let mut profile = serde_json::json!({
            "relay": relay,
            "network": format!("work-{}", "a".repeat(32)),
            "secret": "b".repeat(64),
            "port": 13033,
        });
        std::fs::write(&request, profile.to_string()).unwrap();
        let config = || {
            let Profile::Legacy(profile) = RequestedProfile::read(folder.path()).unwrap().profile
            else {
                panic!("expected legacy profile")
            };
            profile.config(relay)
        };
        let legacy_config = config().unwrap();
        let text = legacy_config.to_str().unwrap();
        assert!(!text.contains("secure_mode"));
        assert!(!text.contains("credential_file"));
        assert!(text.contains("no_tun = true"));
        assert!(text.contains("disable_relay_data = true"));
        assert!(text.contains("chain_type = 3\nenabled = true\ndefault_action = 2"));
        assert!(text.contains("listeners = []"));
        assert!(text.contains("default_action = 2"));
        assert!(text.contains("ports = [\"13033\"]"));

        profile["relay"] = serde_json::json!("tcp://127.0.0.1:12000");
        std::fs::write(&request, profile.to_string()).unwrap();
        assert!(config().is_err());
    }

    #[test]
    fn secure_profile_takes_precedence_until_removed() {
        let folder = tempfile::tempdir().unwrap();
        let read = || RequestedProfile::read(folder.path());
        let secure = folder.path().join("workrpi-secure.json");
        let legacy = folder.path().join("workrpi.json");
        let profile = json!({"storage": folder.path(), "port": 13033});
        save_json(
            &legacy,
            &json!({"relay": "r", "network": "n", "secret": "s", "port": 1}),
        )
        .unwrap();
        let initial = read().unwrap();
        assert!(matches!(initial.profile, Profile::Legacy(_)));
        save_json(&secure, &profile).unwrap();
        let first = read().unwrap();
        assert!(matches!(first.profile, Profile::Secure(_)));
        // WorkrPi removes the previous request before publishing a new one.
        fs::remove_file(&secure).unwrap();
        save_json(&secure, &profile).unwrap();
        assert!(read().unwrap() != first);
        fs::write(&secure, b"{}").unwrap();
        assert!(read().is_none());
        fs::remove_file(secure).unwrap();
        assert!(read().unwrap() == initial);
    }

    #[test]
    fn reopening_with_the_same_profile_has_a_new_generation() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("workrpi.json");
        let data = serde_json::json!({
            "relay": "tcp://127.0.0.1:11010",
            "network": format!("work-{}", "a".repeat(32)),
            "secret": "b".repeat(64),
            "port": 13033,
        })
        .to_string();
        fs::write(&path, &data).unwrap();
        let first = RequestedProfile::read(folder.path()).unwrap();
        assert!(RequestedProfile::read(folder.path()).unwrap() == first);
        fs::remove_file(&path).unwrap();
        fs::write(&path, &data).unwrap();
        assert!(RequestedProfile::read(folder.path()).unwrap() != first);
    }
}
