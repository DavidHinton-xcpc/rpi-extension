//! Explicit positional prompts are sent as model input. They never pass
//! through the interactive slash-command or user-shell dispatchers.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD, Engine};
use rpi_extcore::prompt::{
    PromptBlock, PromptImages, MAX_IMAGE_BYTES, MAX_TEXT_BYTES, MAX_TOTAL_IMAGE_BYTES,
};
use serde_json::{json, Value};

#[derive(Default)]
pub(crate) struct Arguments {
    files: Vec<PathBuf>,
    messages: VecDeque<String>,
}

impl Arguments {
    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty() && self.messages.is_empty()
    }

    pub(crate) fn push(&mut self, value: OsString) -> Result<(), String> {
        let text = crate::option_text(value)?;
        if let Some(path) = text.strip_prefix('@').filter(|s| !s.is_empty()) {
            self.files.push(path.into());
        } else {
            self.messages.push_back(text);
        }
        Ok(())
    }

    /// Freeze attachments against the launch directory before opening a
    /// session. A resume picker may subsequently choose another project.
    pub(crate) fn prepare(mut self, cwd: &Path) -> Result<VecDeque<Value>, String> {
        let mut requests = VecDeque::new();
        let mut prefix = String::new();
        let mut images = Vec::new();
        let mut remaining = MAX_TOTAL_IMAGE_BYTES;
        for file in self.files {
            let path = cwd.join(file);
            let bytes = read_attachment(&path)?;
            if let Some(format) = crate::attachment::format(&bytes) {
                let (bytes, mime) = crate::attachment::prepare(
                    bytes,
                    format,
                    MAX_IMAGE_BYTES.min(remaining),
                    PromptImages::DRAFT,
                )?;
                remaining = remaining
                    .checked_sub(bytes.len())
                    .ok_or("Images exceed 2 MiB per prompt")?;
                let limit = PromptImages::DRAFT.limit();
                if images.len() >= limit {
                    return Err(format!("Attach up to {limit} images per prompt"));
                }
                images.push(PromptBlock::Image {
                    mime_type: mime.into(),
                    data: STANDARD.encode(bytes),
                });
            } else {
                let text = String::from_utf8(bytes).map_err(|_| {
                    format!(
                        "file is not valid UTF-8 text or a supported image: {}",
                        path.display()
                    )
                })?;
                prefix.push_str(&format!(
                    "<file name=\"{}\">\n{text}\n</file>\n",
                    path.display()
                ));
                if prefix.len() > MAX_TEXT_BYTES {
                    return Err(format!(
                        "File text exceeds the {MAX_TEXT_BYTES}-byte prompt limit"
                    ));
                }
            }
        }
        if !prefix.is_empty() || !images.is_empty() {
            if let Some(first) = self.messages.pop_front() {
                prefix.push_str(&first);
            }
            if images.is_empty() {
                self.messages.push_front(prefix);
            } else {
                if !prefix.is_empty() {
                    images.insert(0, PromptBlock::Text { text: prefix });
                }
                // Freeze before session selection. The selected host must
                // advertise batch support before submit_prompt writes it.
                PromptImages::DRAFT.validate(&images)?;
                requests.push_back(json!({"type":"prompt", "contentBlocks":images}));
            }
        }
        for message in self.messages {
            if message.len() > MAX_TEXT_BYTES {
                return Err(format!("Startup prompt exceeds {MAX_TEXT_BYTES} bytes"));
            }
            requests.push_back(json!({"type":"prompt", "message":message}));
        }
        Ok(requests)
    }
}

fn read_attachment(path: &Path) -> Result<Vec<u8>, String> {
    let error = |err| format!("could not read file {}: {err}", path.display());
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(error)?;
    if !file.metadata().map_err(error)?.is_file() {
        return Err(format!("Expected a regular file: {}", path.display()));
    }
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!("File exceeds 1 MiB: {}", path.display()));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_belong_to_the_first_turn_and_mime_is_detected_from_bytes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note");
        std::fs::write(&path, "contents").unwrap();
        std::fs::write(root.path().join("photo.txt"), b"\xff\xd8\xff\xe0jpg").unwrap();
        let mut args = Arguments::default();
        for arg in ["first", "@note", "@photo.txt", "!literal", "@"] {
            args.push(arg.into()).unwrap();
        }
        let turns = args.prepare(root.path()).unwrap();
        assert_eq!(turns.len(), 3);
        assert_eq!(
            turns[0]["contentBlocks"][0]["text"],
            format!(
                "<file name=\"{}\">\ncontents\n</file>\nfirst",
                path.display()
            )
        );
        assert_eq!(turns[0]["contentBlocks"][1]["mimeType"], "image/jpeg");
        assert_eq!(turns[1]["message"], "!literal");
        assert_eq!(turns[2]["message"], "@");
    }

    #[test]
    fn gif_arguments_are_frozen_and_adapted_to_the_selected_host() {
        let root = tempfile::tempdir().unwrap();
        let gif = STANDARD
            .decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
            .unwrap();
        std::fs::write(root.path().join("dotless"), gif).unwrap();
        let mut args = Arguments::default();
        args.push("@dotless".into()).unwrap();
        let turns = args.prepare(root.path()).unwrap();
        let mut native = turns[0].clone();
        crate::attachment::adapt_prompt(&mut native, PromptImages::DRAFT).unwrap();
        assert_eq!(native["imageFormats"], "gif-webp-v1");
        assert_eq!(native["contentBlocks"][0]["mimeType"], "image/gif");
        let mut legacy = turns[0].clone();
        crate::attachment::adapt_prompt(&mut legacy, PromptImages::default()).unwrap();
        assert!(legacy.get("imageFormats").is_none());
        let image = &legacy["contentBlocks"][0];
        assert_eq!(image["mimeType"], "image/png");
        assert!(STANDARD
            .decode(image["data"].as_str().unwrap())
            .unwrap()
            .starts_with(b"\x89PNG"));
    }

    #[test]
    fn reject_missing_files_directories_and_oversized_input_before_submission() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("large"), vec![b'a'; MAX_TEXT_BYTES]).unwrap();
        for arg in ["@missing", "@.", "@large"] {
            let mut args = Arguments::default();
            args.push(arg.into()).unwrap();
            assert!(args.prepare(root.path()).is_err());
        }
    }
}
