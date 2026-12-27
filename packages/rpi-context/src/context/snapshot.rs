use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

pub(crate) fn directory(root: &Path, create: bool) -> io::Result<PathBuf> {
    let mut dir = root.to_owned();
    for part in [
        "extension-snapshots-v1".to_owned(),
        digest(env!("CARGO_PKG_NAME")),
    ] {
        dir.push(part);
        if !create {
            if !fs::symlink_metadata(&dir)?.is_dir() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            continue;
        }
        match fs::create_dir(&dir) {
            Ok(()) => (),
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    && fs::symlink_metadata(&dir)?.is_dir() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(dir)
}
pub(crate) fn publish_at(root: &Path, session: &str, summary: &Value) -> io::Result<()> {
    let dir = directory(root, true)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(&mut tmp, summary)?;
    tmp.flush()?;
    tmp.persist(dir.join(format!("{}.json", digest(session))))?;
    Ok(())
}
