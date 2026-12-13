use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD, Engine};
use rpi_extcore::prompt::{
    PromptBlock, PromptContent, MAX_IMAGES, MAX_IMAGE_BASE64_BYTES, MAX_IMAGE_BYTES,
    MAX_TOTAL_IMAGE_BYTES,
};
use rpi_tui::{get_capabilities, Component, Image, ImageOptions, ImageProtocol, Text};
use serde_json::{json, Value};

const MAX_PATH_PASTE_BYTES: usize = 16 * 1024;

#[derive(Default)]
pub(super) struct StagedImages {
    images: Vec<PromptBlock>,
    bytes: usize,
}

impl StagedImages {
    pub(super) fn len(&self) -> usize {
        self.images.len()
    }

    pub(super) fn stage(&mut self, text: &str) -> Option<Result<(), String>> {
        if text.len() > MAX_PATH_PASTE_BYTES {
            return None;
        }
        let paths = pasted_paths(text)?;
        if paths.is_empty() {
            return None;
        }
        Some(self.stage_paths(&paths))
    }

    fn stage_paths(&mut self, paths: &[(PathBuf, &'static str)]) -> Result<(), String> {
        if self.len() + paths.len() > MAX_IMAGES {
            return Err(format!("Attach up to {MAX_IMAGES} images per prompt"));
        }
        let mut blocks = Vec::new();
        let mut bytes = self.bytes;
        for (path, mime) in paths {
            let data = read_image(path, MAX_IMAGE_BYTES.min(MAX_TOTAL_IMAGE_BYTES - bytes))?;
            if !dimensions_fit(&data, mime, 2000, 4_000_000) {
                return Err("Attach a PNG or JPEG image up to 2000 × 2000 pixels".into());
            }
            bytes += data.len();
            blocks.push(PromptBlock::Image {
                data: STANDARD.encode(data),
                mime_type: (*mime).into(),
            });
        }
        PromptContent::new(blocks.clone())?;
        self.images.extend(blocks);
        self.bytes = bytes;
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub(super) fn stage_bitmap(&mut self, bitmap: arboard::ImageData<'_>) -> Result<(), String> {
        if self.len() >= MAX_IMAGES {
            return Err(format!("Attach up to {MAX_IMAGES} images per prompt"));
        }
        let (width, height) = (bitmap.width, bitmap.height);
        if width == 0
            || height == 0
            || width > 2000
            || height > 2000
            || bitmap.bytes.len() != width * height * 4
        {
            return Err("Clipboard images must be at most 2000 × 2000 pixels".into());
        }
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .and_then(|mut writer| writer.write_image_data(&bitmap.bytes))
                .map_err(|error| format!("Could not encode clipboard image: {error}"))?;
        }
        if png.len() > MAX_IMAGE_BYTES || png.len() > MAX_TOTAL_IMAGE_BYTES - self.bytes {
            return Err("Clipboard image exceeds the native RPC image byte limit".into());
        }
        self.bytes += png.len();
        self.images.push(PromptBlock::Image {
            data: STANDARD.encode(&png),
            mime_type: "image/png".into(),
        });
        Ok(())
    }

    pub(super) fn from_reclaimed(images: &[Value]) -> Result<Self, String> {
        let mut blocks = Vec::new();
        let mut bytes = 0;
        for image in images {
            let data = image["data"]
                .as_str()
                .ok_or("Reclaimed image has no data")?;
            let mime_type = image["mediaType"]
                .as_str()
                .ok_or("Reclaimed image has no media type")?;
            let decoded = STANDARD
                .decode(data)
                .map_err(|_| "Reclaimed image is invalid")?;
            bytes += decoded.len();
            blocks.push(PromptBlock::Image {
                data: data.to_owned(),
                mime_type: mime_type.to_owned(),
            });
        }
        if !blocks.is_empty() {
            PromptContent::new(blocks.clone())?;
        }
        Ok(Self {
            images: blocks,
            bytes,
        })
    }

    pub(super) fn prompt(&self, text: &str) -> Result<Value, String> {
        if self.images.is_empty() {
            return Ok(json!({"type":"prompt", "message":text}));
        }
        let mut blocks = Vec::with_capacity(self.len() + 1);
        if !text.trim().is_empty() {
            blocks.push(PromptBlock::Text { text: text.into() });
        }
        blocks.extend(self.images.iter().cloned());
        let blocks = PromptContent::new(blocks)?;
        Ok(json!({"type":"prompt", "contentBlocks":blocks}))
    }
}

// Support terminal drops with Finder escapes and quoted path lists.
// Only interpret the paste as attachments if every token is an explicit
// local path to a regular file. Preserve other text in the editor.
fn pasted_paths(text: &str) -> Option<Vec<(PathBuf, &'static str)>> {
    let regular = |path: &Path| path.symlink_metadata().is_ok_and(|m| m.is_file());
    if let Some(single) = image_path(text).filter(|(path, _)| regular(path)) {
        return Some(vec![single]);
    }
    let paths = split_paths(text)?;
    paths
        .iter()
        .map(|path| image_path(path).filter(|(p, _)| regular(p)))
        .collect()
}

fn split_paths(text: &str) -> Option<Vec<String>> {
    if text.contains('\n') {
        return Some(
            text.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        );
    }
    let mut paths = Vec::new();
    let mut path = String::new();
    let mut quote = None;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' | '"' if quote == Some(ch) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(ch),
            '\\' if quote != Some('\'')
                && chars.peek().is_some_and(|next| {
                    next.is_whitespace() || matches!(next, '\'' | '"' | '\\')
                }) =>
            {
                path.push(chars.next()?)
            }
            c if c.is_whitespace() && quote.is_none() => {
                if !path.is_empty() {
                    paths.push(std::mem::take(&mut path));
                }
            }
            _ => path.push(ch),
        }
    }
    if !path.is_empty() {
        paths.push(path);
    }
    quote.is_none().then_some(paths)
}

fn image_path(line: &str) -> Option<(PathBuf, &'static str)> {
    let line = line.trim();
    let path = line
        .strip_prefix('"')
        .and_then(|path| path.strip_suffix('"'))
        .or_else(|| {
            line.strip_prefix('\'')
                .and_then(|path| path.strip_suffix('\''))
        })
        .unwrap_or(line);
    if path.chars().any(char::is_control) {
        return None;
    }
    let path = PathBuf::from(path.replace("\\ ", " "));
    if !path.is_absolute() && !path.starts_with(".") {
        return None;
    }
    let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpeg" | "jpg" => "image/jpeg",
        _ => return None,
    };
    Some((path, mime))
}

fn read_image(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let metadata = fs::symlink_metadata(path).map_err(|err| format!("Open image: {err}"))?;
    if !metadata.is_file() {
        return Err("Attach a regular image file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|err| format!("Open image: {err}"))?;
    let metadata = file
        .metadata()
        .map_err(|err| format!("Inspect image: {err}"))?;
    if !metadata.is_file() {
        return Err("Attach a regular image file".into());
    }
    let over_limit = "Images are limited to 1 MiB each and 2 MiB per prompt";
    if metadata.len() > limit as u64 {
        return Err(over_limit.into());
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|err| format!("Read image: {err}"))?;
    if data.len() > limit {
        return Err(over_limit.into());
    }
    Ok(data)
}

#[derive(Default)]
pub(super) struct ImageBudget {
    count: usize,
    bytes: usize,
}

impl ImageBudget {
    pub(super) fn decode(&mut self, block: &Value) -> Option<Vec<u8>> {
        let encoded = block["data"].as_str()?;
        let mime = block["mimeType"].as_str()?;
        if self.count >= MAX_IMAGES || encoded.len() > MAX_IMAGE_BASE64_BYTES {
            return None;
        }
        let data = STANDARD.decode(encoded).ok()?;
        if data.len() > MAX_IMAGE_BYTES
            || self.bytes + data.len() > MAX_TOTAL_IMAGE_BYTES
            || !dimensions_fit(&data, mime, 4096, 8_000_000)
        {
            return None;
        }
        // Kitty's f=100 protocol accepts PNG only. Convert the preview,
        // never the original bytes stored in the prompt or the journal.
        let data = if get_capabilities().protocol == ImageProtocol::Kitty && mime != "image/png" {
            if mime != "image/jpeg" {
                return None;
            }
            jpeg_preview(&data, MAX_TOTAL_IMAGE_BYTES - self.bytes)?
        } else {
            data
        };
        self.count += 1;
        self.bytes += data.len();
        Some(data)
    }

    pub(super) fn component(&mut self, block: &Value, visible: bool) -> Arc<dyn Component> {
        let preview = Arc::new(rpi_tui::Container::new());
        let image = if get_capabilities().protocol == ImageProtocol::None {
            // Preserve the terminal component's distinct no-protocol and
            // hidden placeholders without decoding an unused payload.
            let mut image = Image::new();
            image.set_alt_text("[Attached image]");
            image
        } else if let Some(data) = self.decode(block) {
            Image::from_data(
                data,
                ImageOptions {
                    width: Some(60),
                    alt_text: Some("[Attached image]".into()),
                    ..Default::default()
                },
            )
        } else {
            return Arc::new(Text::new("[Image preview unavailable]", 1, 0));
        };
        image.set_inline_visible(visible);
        preview.add_child(Arc::new(image));
        preview.add_child(Arc::new(rpi_tui::Spacer::new(1)));
        preview
    }
}

fn jpeg_preview(bytes: &[u8], capacity: usize) -> Option<Vec<u8>> {
    use image::{ImageFormat, ImageReader, Limits};
    use std::io::Cursor;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(40 * 1024 * 1024);
    reader.limits(limits);
    let bitmap = reader.decode().ok()?;
    let mut output = vec![0; capacity.min(MAX_IMAGE_BYTES)];
    let mut writer = Cursor::new(output.as_mut_slice());
    bitmap.write_to(&mut writer, ImageFormat::Png).ok()?;
    let size = writer.position() as usize;
    output.truncate(size);
    Some(output)
}

fn dimensions_fit(data: &[u8], mime: &str, max_side: u32, max_pixels: u64) -> bool {
    let size = match mime {
        "image/png" => rpi_tui::get_png_dimensions(data),
        "image/jpeg" => rpi_tui::get_jpeg_dimensions(data),
        "image/gif" => rpi_tui::get_gif_dimensions(data),
        "image/webp" => rpi_tui::get_webp_dimensions(data),
        _ => None,
    };
    size.is_some_and(|size| {
        (1..=max_side).contains(&size.width)
            && (1..=max_side).contains(&size.height)
            && u64::from(size.width) * u64::from(size.height) <= max_pixels
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn stages_clipboard_rgba_as_a_native_png() {
        let mut images = StagedImages::default();
        let bitmap = arboard::ImageData {
            width: 1,
            height: 1,
            bytes: std::borrow::Cow::Borrowed(&[255, 0, 0, 255]),
        };
        images.stage_bitmap(bitmap).unwrap();
        let prompt = images.prompt("look at this").unwrap();
        let image = &prompt["contentBlocks"][1];
        assert_eq!(image["mimeType"], "image/png");
        let bytes = STANDARD.decode(image["data"].as_str().unwrap()).unwrap();
        assert!(dimensions_fit(&bytes, "image/png", 1, 1));
        assert_eq!(images.len(), 1);
    }

    #[test]
    fn kitty_jpeg_previews_are_bounded_pngs() {
        let mut data = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(3, 2)
            .write_to(&mut data, image::ImageFormat::Jpeg)
            .unwrap();
        let data = data.into_inner();
        let png = jpeg_preview(&data, 4096).unwrap();
        assert!(dimensions_fit(&png, "image/png", 3, 6));
        assert!(jpeg_preview(&data, 12).is_none());
        assert!(jpeg_preview(&data[..4], 4096).is_none());
    }

    #[test]
    fn native_multi_file_drop_quotes_and_escapes() {
        assert_eq!(
            split_paths(r#"'/tmp/1 a.png' "/tmp/2 b.jpg" /tmp/3\ c.png"#).unwrap(),
            ["/tmp/1 a.png", "/tmp/2 b.jpg", "/tmp/3 c.png"]
        );
        assert!(split_paths("'/tmp/not closed.png").is_none());
        assert_eq!(
            split_paths("/tmp/1 a.png\n\n/tmp/2 b.jpg\n").unwrap(),
            ["/tmp/1 a.png", "/tmp/2 b.jpg"]
        );
        assert!(pasted_paths("write /tmp/new.png").is_none());
    }

    #[test]
    fn recognizes_only_explicit_local_image_paths() {
        assert!(image_path("notes.png").is_none());
        assert!(image_path("https://example.org/photo.png").is_none());
        assert!(image_path("./image.svg").is_none());
        assert_eq!(
            image_path("'./a photo.JPG'"),
            Some((PathBuf::from("./a photo.JPG"), "image/jpeg"))
        );
        assert_eq!(
            image_path("./a\\ photo.png"),
            Some((PathBuf::from("./a photo.png"), "image/png"))
        );
    }

    #[test]
    fn empty_and_populated_attachment_drafts_use_the_expected_envelope() {
        let mut images = StagedImages::default();
        assert_eq!(images.prompt("hello").unwrap()["message"], "hello");
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+s7yQAAAAASUVORK5CYII=";
        images.images.push(PromptBlock::Image {
            data: png.into(),
            mime_type: "image/png".into(),
        });
        assert_eq!(images.prompt("").unwrap()["contentBlocks"][0]["data"], png);
        let prompt = images.prompt("describe this").unwrap();
        assert_eq!(prompt["contentBlocks"][0]["text"], "describe this");
        assert_eq!(prompt["contentBlocks"][1]["mimeType"], "image/png");
        assert!(prompt.get("message").is_none());
    }
}
