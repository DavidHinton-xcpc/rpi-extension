//! Optional userspace mesh inside the rpi-node extension.
use std::{
    ffi::CString,
    fs::{self, File},
    io::{self, Read as _},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{Instant, MissedTickBehavior};

#[allow(unsafe_code)] // Only the two documented upstream FFI calls use unsafe code.
mod sdk;

const BUNDLED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/easytier-ffi.bin"));

pub(super) struct Supervisor {
    sdk: std::sync::Arc<sdk::Library>,
    directory: tempfile::TempDir,
    relay: String,
}

impl Supervisor {
    pub(super) fn configured() -> Result<Option<Self>, String> {
        let relay = std::env::var("RPI_NODE_EASYTIER_RELAY")
            .ok()
            .or_else(|| option_env!("RPI_NODE_EASYTIER_RELAY").map(str::to_owned));
        let Some(relay) = relay.filter(|value| !value.is_empty()) else {
            return Ok(None);
        };
        if relay.len() > 512 || relay.chars().any(char::is_control) {
            return Err("Invalid EasyTier relay address".into());
        }
        let directory = control_directory().map_err(|error| error.to_string())?;
        std::fs::write(directory.path().join("relay"), &relay)
            .map_err(|error| error.to_string())?;
        let sdk = sdk::Library::open(&library_path(directory.path())?)?;
        Ok(Some(Self {
            sdk,
            directory,
            relay,
        }))
    }

    pub(super) fn directory(&self) -> &Path {
        self.directory.path()
    }

    pub(super) async fn run(self) {
        let requested = self.directory().join("workrpi.json");
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut instance = None;
        let mut generation = None;
        let mut next_start = Instant::now();
        loop {
            interval.tick().await;
            let desired = RequestedProfile::read(&requested);
            if desired != generation {
                // Stop before applying a replacement, even if both reads saw a
                // file. WorkrPi can remove and recreate it between our ticks.
                instance = None;
                generation = desired;
                next_start = Instant::now();
            }
            if instance.is_some() || Instant::now() < next_start {
                continue;
            }
            if let Some(request) = &generation {
                next_start = Instant::now() + Duration::from_secs(3);
                match instance_config(&request.profile, &self.relay)
                    .and_then(|config| self.sdk.start(&config))
                {
                    Ok(running) => instance = Some(running),
                    Err(error) => eprintln!("rpi-node could not enable EasyTier: {error}"),
                }
            }
        }
    }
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
    fn read(path: &Path) -> Option<Self> {
        if !path.is_file() {
            return None;
        }
        let file = same_file::Handle::from_file(File::open(path).ok()?).ok()?;
        let mut bytes = Vec::new();
        file.as_file().take(2049).read_to_end(&mut bytes).ok()?;
        if bytes.len() > 2048 {
            return None;
        }
        let profile = serde_json::from_slice(&bytes).ok()?;
        Some(Self { file, profile })
    }
}

#[derive(serde::Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Profile {
    relay: String,
    network: String,
    secret: String,
    port: u16,
}

fn instance_config(profile: &Profile, relay: &str) -> Result<CString, &'static str> {
    let hex = |value: &str, length| {
        value.len() == length
            && value
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    };
    if profile.relay != relay
        || profile
            .network
            .strip_prefix("work-")
            .is_none_or(|value| !hex(value, 32))
        || !hex(&profile.secret, 64)
        || profile.port == 0
    {
        return Err("Invalid WorkrPi tunnel profile");
    }
    let relay = serde_json::to_string(relay).map_err(|_| "Invalid EasyTier relay address")?;
    let config = format!(
        r#"instance_name = "work-node"
ipv4 = "10.201.17.2"
listeners = []

[network_identity]
network_name = "{}"
network_secret = "{}"

[flags]
no_tun = true
encryption_algorithm = "aes-gcm"
enable_ipv6 = false
disable_kcp_input = true
disable_quic_input = true

[[peer]]
uri = {relay}

[[acl.acl_v1.chains]]
name = "workrpi_tls"
chain_type = 1
enabled = true
default_action = 2

[[acl.acl_v1.chains.rules]]
name = "allow_workrpi_app"
priority = 1000
protocol = 1
ports = ["{}"]
action = 1
enabled = true
"#,
        profile.network, profile.secret, profile.port
    );
    CString::new(config).map_err(|_| "Invalid EasyTier configuration")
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
    use std::io::Write as _;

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
    use std::io::Write as _;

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
    fn work_profile_produces_a_userspace_instance_with_a_single_allowed_port() {
        let folder = tempfile::tempdir().unwrap();
        let request = folder.path().join("profile.json");
        let relay = "tcp://127.0.0.1:11010";
        let mut profile = serde_json::json!({
            "relay": relay,
            "network": format!("work-{}", "a".repeat(32)),
            "secret": "b".repeat(64),
            "port": 13033,
        });
        std::fs::write(&request, profile.to_string()).unwrap();
        let config =
            instance_config(&RequestedProfile::read(&request).unwrap().profile, relay).unwrap();
        let config = config.to_str().unwrap();
        assert!(config.contains("no_tun = true"));
        assert!(config.contains("listeners = []"));
        assert!(config.contains("default_action = 2"));
        assert!(config.contains("ports = [\"13033\"]"));

        profile["relay"] = serde_json::json!("tcp://127.0.0.1:12000");
        std::fs::write(&request, profile.to_string()).unwrap();
        assert!(
            instance_config(&RequestedProfile::read(&request).unwrap().profile, relay).is_err()
        );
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
        let first = RequestedProfile::read(&path).unwrap();
        assert!(RequestedProfile::read(&path).unwrap() == first);
        fs::remove_file(&path).unwrap();
        fs::write(&path, &data).unwrap();
        assert!(RequestedProfile::read(&path).unwrap() != first);
    }
}
