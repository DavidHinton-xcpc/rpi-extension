use std::{io::Write, path::PathBuf, process::Stdio, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::session::Session;

const CHUNK_BYTES: usize = 32 * 1024;

pub(crate) struct Export {
    file: tempfile::NamedTempFile,
    file_name: String,
}

// Local /export uses the native UI's session name, current leaf or
// "session". Never allow a journal name to supply a path or an extension.
// Keep the validated receipt name for remote hosts and unsafe local stems.
fn local_file_name(state: &Value, format: &str) -> Option<String> {
    let stem = state["sessionName"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| state["leafId"].as_str())
        .unwrap_or("session");
    if stem.is_empty()
        || stem.len() > 200
        || stem.starts_with('.')
        || stem.trim() != stem
        || !stem
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.'))
        || !matches!(format, "md" | "html" | "jsonl")
    {
        return None;
    }
    Some(format!("{stem}.{format}"))
}

impl Export {
    pub(crate) async fn download(
        session: &Session,
        format: &str,
        save: bool,
    ) -> Result<Self, String> {
        let local_name = if save && session.is_local_terminal() {
            session
                .command(json!({"type":"get_state"}))
                .await
                .ok()
                .and_then(|state| local_file_name(&state, format))
        } else {
            None
        };
        let receipt = session
            .command(json!({"type":"start_session_export","format":format}))
            .await?;
        let id = receipt["exportId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Missing native session export ID")?;
        let result = async {
            let file_name = receipt["fileName"]
                .as_str()
                .filter(|name| {
                    name.starts_with("rpi-")
                        && name.ends_with(&format!(".{format}"))
                        && name.len() <= 140
                        && name.chars().all(|character| {
                            character.is_alphanumeric()
                                || matches!(character, ' ' | '-' | '_' | '.')
                        })
                })
                .ok_or("Invalid native session export filename")?;
            let file_name = local_name.as_deref().unwrap_or(file_name);
            let total = receipt["bytes"]
                .as_u64()
                .ok_or("Missing native session export size")?;
            let mut file = if save {
                tempfile::NamedTempFile::new_in(".")
            } else {
                tempfile::NamedTempFile::new()
            }
            .map_err(|error| error.to_string())?;
            let mut offset = 0;
            while offset < total {
                let page = session
                    .command(json!({"type":"read_session_export","exportId":id,"offset":offset}))
                    .await?;
                let encoded = page["data"]
                    .as_str()
                    .filter(|data| data.len() <= CHUNK_BYTES.div_ceil(3) * 4)
                    .ok_or("Invalid native session export chunk")?;
                let bytes = STANDARD
                    .decode(encoded)
                    .map_err(|error| error.to_string())?;
                let next = offset
                    .checked_add(bytes.len() as u64)
                    .ok_or("Invalid native session export offset")?;
                if bytes.is_empty()
                    || bytes.len() > CHUNK_BYTES
                    || next > total
                    || page["offset"] != offset
                    || page["nextOffset"] != next
                {
                    return Err("Invalid native session export cursor".into());
                }
                file.write_all(&bytes).map_err(|error| error.to_string())?;
                offset = next;
            }
            Ok(Self {
                file,
                file_name: file_name.to_owned(),
            })
        }
        .await;
        let _ = session
            .command(json!({"type":"release_session_export","exportId":id}))
            .await;
        result
    }

    pub(crate) fn save(self) -> Result<PathBuf, String> {
        let dir = std::env::current_dir().map_err(|error| error.to_string())?;
        let mut file = self.file;
        let original = dir.join(&self.file_name);
        let (stem, extension) = self
            .file_name
            .rsplit_once('.')
            .ok_or("Invalid export filename")?;
        for copy in 1..=100 {
            let path = if copy == 1 {
                original.clone()
            } else {
                dir.join(format!("{stem}-{copy}.{extension}"))
            };
            match file.persist_noclobber(&path) {
                Ok(_) => return Ok(path),
                Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                    file = error.file
                }
                Err(error) => {
                    return Err(format!("Could not save session export: {}", error.error))
                }
            }
        }
        Err("All 100 export filenames are already occupied".into())
    }

    pub(crate) fn markdown(&self) -> Result<String, String> {
        std::fs::read_to_string(self.file.path()).map_err(|error| error.to_string())
    }

    pub(crate) async fn gist(&self) -> Result<String, String> {
        let input = self.file.reopen().map_err(|error| error.to_string())?;
        let mut command = tokio::process::Command::new("gh");
        command
            .args(["gist", "create", "--filename", "session.md", "-"])
            .stdin(Stdio::from(input))
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(30), command.output())
            .await
            .map_err(|_| "Gist creation timed out. Check GitHub before retrying")?
            .map_err(|error| format!("Could not run gh: {error}"))?;
        let url = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !output.status.success()
            || !url.starts_with("https://")
            || url.chars().any(char::is_whitespace)
        {
            return Err("gh did not return a gist URL".into());
        }
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_name_uses_safe_local_metadata_only() {
        let name = |state| local_file_name(&state, "md");
        assert_eq!(name(json!({})).as_deref(), Some("session.md"));
        assert_eq!(
            name(json!({"sessionName":"", "leafId":"leaf"})).as_deref(),
            Some("leaf.md")
        );
        assert_eq!(
            name(json!({"sessionName":"测试 1.0", "leafId":"leaf"})).as_deref(),
            Some("测试 1.0.md")
        );
        for invalid in ["../private", "sub/file", "a\\b", ".hidden", "a\nb"] {
            assert!(name(json!({"sessionName":invalid})).is_none());
            assert!(name(json!({"leafId":invalid})).is_none());
        }
    }
}
