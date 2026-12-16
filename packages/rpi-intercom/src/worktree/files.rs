//! Anchor every lookup to the opened checkout. Refuse symlinks at every hop,
//! including the leaf. Replace files atomically instead of mutating hard links.
use super::{validate, Checkout};
use rpi_extcore::file_io::{
    FileIOCancellation, FileIOError, FileIOErrorCode as Code, FileIOHandler, FileIOOperation,
    FileIOReadRange, FileIORequest, FileIOResponse, MAX_TEXT_BYTES,
};
use rustix::fs::{mkdirat, open, openat, renameat, unlinkat, AtFlags, Mode, OFlags};
use rustix::io::Errno;
use std::{
    collections::BTreeSet,
    fs::File,
    future::Future,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    pin::Pin,
};
use uuid::Uuid;

pub struct Files {
    root: PathBuf,
    directory: File,
    allowed: BTreeSet<String>,
    restrict_reads: bool,
}
const DIR: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
fn denied() -> FileIOError {
    FileIOError::new(
        Code::Denied,
        "path outside worker file scope or not a regular text file",
    )
}
fn lookup_error(error: Errno) -> FileIOError {
    if error == Errno::NOENT {
        FileIOError::new(Code::NotFound, "missing worker file")
    } else {
        denied()
    }
}
fn failed() -> FileIOError {
    FileIOError::new(Code::Denied, "worker file operation failed")
}
fn too_large() -> FileIOError {
    FileIOError::new(Code::TooLarge, "worker text file exceeds the byte limit")
}

impl Checkout {
    // Both snapshots use the same immutable, sorted writePaths. Reopen the
    // checkout each time so a replacement directory cannot hide changes.
    pub(crate) fn input_hashes(&self) -> Result<Vec<Option<[u8; 32]>>, String> {
        use sha2::{Digest, Sha256};
        let files = Files::open(self)?;
        self.paths
            .iter()
            .map(|path| {
                let full = self.root.join(path);
                match files.read(full.to_str().ok_or("invalid worker path")?) {
                    Ok((text, _)) => Ok(Some(Sha256::digest(text.as_bytes()).into())),
                    Err(e) if e.code == Code::NotFound => Ok(None),
                    Err(_) => Err(format!("cannot safely read check input {path}")),
                }
            })
            .collect()
    }
}

impl Files {
    pub fn open(checkout: &Checkout) -> Result<Self, String> {
        Self::open_root(&checkout.root, &checkout.paths)
    }

    fn open_root(root: &Path, paths: &BTreeSet<String>) -> Result<Self, String> {
        let directory = open(root, DIR, Mode::empty())
            .map_err(|_| "cannot open worker directory")?
            .into();
        Ok(Self {
            root: root.to_owned(),
            directory,
            allowed: paths.clone(),
            restrict_reads: false,
        })
    }
    pub fn shared(root: &Path, paths: &BTreeSet<String>) -> Result<Self, String> {
        let mut files = Self::open_root(root, paths)?;
        files.restrict_reads = true;
        Ok(files)
    }
    fn resolve<'a>(
        &self,
        absolute: &'a str,
        writing: bool,
    ) -> Result<(File, &'a str), FileIOError> {
        let relative = Path::new(absolute)
            .strip_prefix(&self.root)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(denied)?;
        validate(relative).map_err(|_| denied())?;
        if (writing || self.restrict_reads) && !self.allowed.contains(relative) {
            return Err(denied());
        }
        let mut parts = relative.split('/');
        let leaf = parts.next_back().ok_or_else(denied)?;
        let mut dir = self.directory.try_clone().map_err(|_| failed())?;
        for part in parts {
            let fd = match openat(&dir, part, DIR, Mode::empty()) {
                Err(Errno::NOENT) if writing => {
                    match mkdirat(&dir, part, Mode::RWXU) {
                        Ok(_) | Err(Errno::EXIST) => (),
                        Err(_) => return Err(failed()),
                    }
                    openat(&dir, part, DIR, Mode::empty())
                }
                other => other,
            }
            .map_err(lookup_error)?;
            dir = fd.into();
        }
        Ok((dir, leaf))
    }
    pub(crate) fn read(&self, path: &str) -> Result<(String, u32), FileIOError> {
        let (dir, leaf) = self.resolve(path, false)?;
        let file: File = openat(
            &dir,
            leaf,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(lookup_error)?
        .into();
        let meta = file.metadata().map_err(|_| failed())?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(denied());
        }
        let mut bytes = Vec::new();
        file.take(MAX_TEXT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| failed())?;
        if bytes.len() > MAX_TEXT_BYTES {
            return Err(too_large());
        }
        if bytes.contains(&0) {
            return Err(denied());
        }
        Ok((
            String::from_utf8(bytes).map_err(|_| denied())?,
            meta.mode() & 0o777,
        ))
    }
    pub(crate) fn write(
        &self,
        path: &str,
        text: &str,
        cancel: &FileIOCancellation,
    ) -> Result<(), FileIOError> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(too_large());
        }
        if text.contains('\0') {
            return Err(denied());
        }
        let (dir, leaf) = self.resolve(path, true)?;
        let mode = match self.read(path) {
            Ok((_, mode)) => mode,
            Err(e) if e.code == Code::NotFound => 0o600,
            Err(e) => return Err(e),
        };
        let tmp = format!(".intercom-{}", Uuid::new_v4());
        let mut file: File = openat(
            &dir,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| failed())?
        .into();
        let result = (|| {
            file.write_all(text.as_bytes()).map_err(|_| failed())?;
            rustix::fs::fchmod(&file, Mode::from_bits_truncate(mode as _)).map_err(|_| failed())?;
            if cancel.is_cancelled() {
                return Err(FileIOError::new(Code::Cancelled, "write cancelled"));
            }
            renameat(&dir, tmp.as_str(), &dir, leaf).map_err(|_| failed())
        })();
        if result.is_err() {
            let _ = unlinkat(&dir, tmp.as_str(), AtFlags::empty());
        }
        result
    }
}
impl FileIOHandler for Files {
    fn request(
        &self,
        request: FileIORequest,
        cancel: FileIOCancellation,
    ) -> Pin<Box<dyn Future<Output = Result<FileIOResponse, FileIOError>> + Send + '_>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(FileIOError::new(Code::Cancelled, "request cancelled"));
            }
            match request.operation {
                FileIOOperation::ReadText {
                    absolute_path,
                    range,
                    max_bytes,
                } => {
                    let (mut content, _) = self.read(&absolute_path)?;
                    if let FileIOReadRange::Lines {
                        offset_1based,
                        limit,
                    } = range
                    {
                        content = content
                            .split_inclusive('\n')
                            .skip(offset_1based.saturating_sub(1) as usize)
                            .take(limit as usize)
                            .collect();
                    }
                    if content.len() > max_bytes {
                        return Err(too_large());
                    }
                    Ok(FileIOResponse::Text { content })
                }
                FileIOOperation::WriteText {
                    absolute_path,
                    content,
                } => {
                    self.write(&absolute_path, &content, &cancel)?;
                    Ok(FileIOResponse::Written)
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
    };
    fn setup() -> (tempfile::TempDir, Files) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("checkout");
        fs::create_dir(&root).unwrap();
        let files = Files::open(&Checkout {
            root,
            paths: ["allowed", "nested/file", "link", "hard", ".git/config"]
                .map(str::to_owned)
                .into(),
        })
        .unwrap();
        (temp, files)
    }
    #[test]
    fn rejects_outside_paths_links_git_and_unlisted_writes() {
        let (temp, files) = setup();
        let other = temp.path().join("other");
        fs::write(&other, "original").unwrap();
        symlink(&other, files.root.join("link")).unwrap();
        symlink(temp.path(), files.root.join("nested")).unwrap();
        fs::hard_link(&other, files.root.join("hard")).unwrap();
        let cancel = FileIOCancellation::default();
        for path in [
            "../other",
            "link",
            "hard",
            "nested/file",
            ".git/config",
            "not-allowed",
        ] {
            let path = files.root.join(path);
            assert!(files
                .write(path.to_str().unwrap(), "oops", &cancel)
                .is_err());
            assert!(files.read(path.to_str().unwrap()).is_err());
        }
        assert!(!temp.path().join("file").exists());
        assert_eq!(fs::read_to_string(other).unwrap(), "original");
    }
    #[test]
    fn check_inputs_distinguish_missing_empty_and_unsafe_paths() {
        let (_temp, files) = setup();
        let tree = Checkout {
            root: files.root.clone(),
            paths: ["nested/file".to_owned()].into(),
        };
        let path = tree.root.join("nested/file");
        let missing = tree.input_hashes().unwrap();
        fs::create_dir(tree.root.join("nested")).unwrap();
        assert_eq!(tree.input_hashes().unwrap(), missing);
        fs::write(&path, "").unwrap();
        let empty = tree.input_hashes().unwrap();
        assert_ne!(empty, missing);
        fs::write(&path, "edited").unwrap();
        assert_ne!(tree.input_hashes().unwrap(), empty);
        fs::remove_file(&path).unwrap();
        assert_eq!(tree.input_hashes().unwrap(), missing);
        symlink("absent", path).unwrap();
        assert!(tree.input_hashes().is_err());
    }
    #[test]
    fn preserves_modes_and_never_replaces_cancelled_or_binary_content() {
        let (_temp, files) = setup();
        let path = files.root.join("allowed");
        let name = path.to_str().unwrap();
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let cancel = FileIOCancellation::default();
        files.write(name, "new", &cancel).unwrap();
        assert_eq!(files.read(name).unwrap(), ("new".into(), 0o755));
        assert!(files
            .write(name, &"a".repeat(MAX_TEXT_BYTES + 1), &cancel)
            .is_err());
        cancel.cancel();
        assert!(files.write(name, "aborted", &cancel).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::read_dir(&files.root).unwrap().count(), 1);
        fs::write(&path, b"binary\0").unwrap();
        assert!(files
            .write(name, "overwrite", &FileIOCancellation::default())
            .is_err());
        assert_eq!(fs::read(path).unwrap(), b"binary\0");
    }
    #[tokio::test]
    async fn ranged_read_applies_offset_once_and_preserves_blank_lines() {
        let (_temp, files) = setup();
        let path = files.root.join("nested/file");
        let cancel = FileIOCancellation::default();
        files
            .write(path.to_str().unwrap(), "first\n\n三\nlast", &cancel)
            .unwrap();
        let request = FileIORequest {
            request_id: "fixture".into(),
            operation: FileIOOperation::ReadText {
                absolute_path: path.to_string_lossy().into(),
                max_bytes: 64,
                range: FileIOReadRange::Lines {
                    offset_1based: 2,
                    limit: 2,
                },
            },
        };
        assert_eq!(
            files.request(request, cancel).await.unwrap(),
            FileIOResponse::Text {
                content: "\n三\n".into()
            }
        );
    }
}
