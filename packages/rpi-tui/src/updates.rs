//! Read the native update inventory without starting a second interactive session.
use semver::Version;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

const MAX_INVENTORY: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct Inventory {
    host: Entry,
    extensions: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    current: String,
    latest: Option<String>,
    updatable: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Notice {
    pub name: String,
    pub current: String,
    pub latest: String,
    pub command: String,
}

pub(crate) fn enabled(offline: bool) -> bool {
    !offline
        && std::env::var_os("RPI_DISABLE_UPDATE_CHECK").is_none()
        && !std::env::var("RPI_OFFLINE").is_ok_and(|value| {
            value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
        })
}

fn homebrew(exe: &Path) -> bool {
    let resolved = if exe.components().count() == 1 {
        std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join(exe))
                .find(|candidate| candidate.is_file())
        })
    } else {
        Some(exe.to_owned())
    };
    let Some(path) = resolved.and_then(|p| p.canonicalize().ok()) else {
        return false;
    };
    let Some(keg) = path.parent().and_then(Path::parent) else {
        return false;
    };
    path.ends_with("bin/rpi")
        && keg.parent().is_some_and(|p| p.ends_with("Cellar/rpi"))
        && keg.join("INSTALL_RECEIPT.json").is_file()
}

fn version(raw: &str) -> Option<Version> {
    (raw.len() <= 128)
        .then(|| Version::parse(raw.trim_start_matches('v')).ok())
        .flatten()
}

fn notices(bytes: &[u8], brew: bool) -> Vec<Notice> {
    let Ok(inventory) = serde_json::from_slice::<Inventory>(bytes) else {
        return vec![];
    };
    std::iter::once((true, inventory.host))
        .chain(inventory.extensions.into_iter().map(|entry| (false, entry)))
        .filter_map(|(host, entry)| {
            let Entry {
                name,
                current,
                latest,
                updatable,
            } = entry;
            let latest = latest?;
            if !updatable
                || !version(&latest)?
                    .cmp_precedence(&version(&current)?)
                    .is_gt()
            {
                return None;
            }
            // Construct display commands only from package identifiers. Never
            // interpolate arbitrary registry text into a copyable command.
            let command = if host && name == "rpi" {
                if brew {
                    "brew upgrade rpi"
                } else {
                    "rpi update"
                }
                .to_owned()
            } else if !host
                && name != "rpi"
                && !name.starts_with('-')
                && !name.is_empty()
                && name.len() <= 128
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                format!("rpi extension update {name}")
            } else {
                return None;
            };
            Some(Notice {
                name,
                current,
                latest,
                command,
            })
        })
        .collect()
}

pub(crate) async fn check(exe: PathBuf) -> Vec<Notice> {
    // The host owns registry access, compatibility filtering and cache fallback.
    // Dropping this future on timeout, switch or exit also stops the child.
    let read = async {
        let mut child = Command::new(&exe)
            .args(["updates", "refresh", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        let mut bytes = Vec::new();
        child
            .stdout
            .take()?
            .take(MAX_INVENTORY + 1)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        if bytes.len() as u64 > MAX_INVENTORY || !child.wait().await.ok()?.success() {
            return None;
        }
        Some(notices(&bytes, homebrew(&exe)))
    };
    tokio::time::timeout(Duration::from_secs(15), read)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inventory_uses_native_eligibility_and_safe_commands() {
        let item = |name, latest, updatable| json!({"name":name,"current":"1.2.0","latest":latest,"updatable":updatable});
        let data = json!({"host":item("rpi","v1.10.0",true),"extensions":[
            item("local","3.0.0",false), item("rpi-tui","2.0.0",true),
            item("same","1.2.0+build",true), item("older","1.2.0-rc.1",true),
            item("bad;cmd","3.0.0",true), item("--all","3.0.0",true), item("bad","2.0.0\u{1b}[2J",true)
        ]}).to_string();
        let list = notices(data.as_bytes(), false);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].command, "rpi update");
        assert_eq!(list[1].command, "rpi extension update rpi-tui");
        assert_eq!(
            notices(data.as_bytes(), true)[0].command,
            "brew upgrade rpi"
        );
        assert!(notices(b"not an inventory", false).is_empty());
    }
}
