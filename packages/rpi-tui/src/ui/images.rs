use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::attachment;
use base64::{engine::general_purpose::STANDARD, Engine};
use rpi_extcore::prompt::{
    PromptBlock, PromptImages, MAX_IMAGES, MAX_IMAGE_BASE64_BYTES, MAX_IMAGE_BYTES,
    MAX_TOTAL_IMAGE_BYTES,
};
use rpi_tui::{get_capabilities, Component, Image, ImageOptions, ImageProtocol, Text};
use serde_json::{json, Value};

const MAX_PATH_PASTE_BYTES: usize = 16 * 1024;
const MAX_TOTAL_PIXELS: u64 = MAX_IMAGES as u64 * 4_000_000;
const PIXEL_LIMIT: &str = "Images exceed 16 million pixels per prompt";

#[derive(Default)]
pub(super) struct StagedImages {
    pub(super) policy: PromptImages,
    images: Vec<PromptBlock>,
    bytes: usize,
    pixels: u64,
}

impl StagedImages {
    pub(super) fn clear(&mut self) {
        self.images.clear();
        self.bytes = 0;
        self.pixels = 0;
    }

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
        match self.stage_paths(&paths) {
            // A malformed or oversized first image must not hide a later
            // text file. On error, inspect signatures only (no body decode).
            Err(_)
                if paths.len() > 1 && paths.iter().any(|p| matches!(open_image(p), Ok(None))) =>
            {
                None
            }
            result => result.transpose(),
        }
    }

    // Do not partially stage a mixed paste. Text (including the name of
    // an ordinary local file) should still reach the editor unchanged.
    fn stage_paths(&mut self, paths: &[PathBuf]) -> Result<Option<()>, String> {
        let mut blocks = Vec::new();
        let mut bytes = self.bytes;
        let mut pixels = self.pixels;
        for path in paths {
            let capacity = MAX_IMAGE_BYTES.min(MAX_TOTAL_IMAGE_BYTES - bytes);
            let Some((data, mime)) = read_image(path, capacity, self.policy)? else {
                return Ok(None);
            };
            if self.len() + blocks.len() >= self.policy.limit() {
                return Err(format!(
                    "Attach up to {} images per prompt",
                    self.policy.limit()
                ));
            }
            pixels += image_pixels(&data, mime, 2000, 4_000_000)
                .ok_or("Attach an image up to 2000 × 2000 pixels")?;
            if pixels > MAX_TOTAL_PIXELS {
                return Err(PIXEL_LIMIT.into());
            }
            bytes += data.len();
            blocks.push(PromptBlock::Image {
                data: STANDARD.encode(data),
                mime_type: mime.into(),
            });
        }
        self.policy.validate(&blocks)?;
        self.images.extend(blocks);
        self.bytes = bytes;
        self.pixels = pixels;
        Ok(Some(()))
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub(super) fn stage_bitmap(&mut self, bitmap: arboard::ImageData<'_>) -> Result<(), String> {
        if self.len() >= self.policy.limit() {
            return Err(format!(
                "Attach up to {} images per prompt",
                self.policy.limit()
            ));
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
        let pixels = self.pixels + (width * height) as u64;
        if pixels > MAX_TOTAL_PIXELS {
            return Err(PIXEL_LIMIT.into());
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
        self.pixels = pixels;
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
        let mut pixels = 0;
        if images.len() > PromptImages::DRAFT.limit() {
            return Err("Too many reclaimed images".into());
        }
        for image in images {
            let data = image["data"]
                .as_str()
                .ok_or("Reclaimed image has no data")?;
            let mime_type = image["mediaType"]
                .as_str()
                .ok_or("Reclaimed image has no media type")?;
            if data.len() > MAX_IMAGE_BASE64_BYTES {
                return Err("Reclaimed image is too large".into());
            }
            let decoded = STANDARD
                .decode(data)
                .map_err(|_| "Reclaimed image is invalid")?;
            bytes += decoded.len();
            if bytes > MAX_TOTAL_IMAGE_BYTES {
                return Err("Reclaimed images exceed 2 MiB".into());
            }
            pixels += image_pixels(&decoded, mime_type, 2000, 4_000_000)
                .ok_or("Invalid reclaimed image dimensions")?;
            if pixels > MAX_TOTAL_PIXELS {
                return Err(PIXEL_LIMIT.into());
            }
            blocks.push(PromptBlock::Image {
                data: data.to_owned(),
                mime_type: mime_type.to_owned(),
            });
        }
        if !blocks.is_empty() {
            PromptImages::DRAFT.validate(&blocks)?;
        }
        Ok(Self {
            policy: PromptImages::default(),
            images: blocks,
            bytes,
            pixels,
        })
    }

    pub(super) fn prompt(&self, text: &str) -> Result<Value, String> {
        if self.images.is_empty() {
            return Ok(json!({"type":"prompt", "message":text}));
        }
        let mut blocks = Vec::with_capacity(self.len() + 1);
        // The native user message always starts with its text block.
        blocks.push(PromptBlock::Text { text: text.into() });
        blocks.extend(self.images.iter().cloned());
        self.policy.validate(&blocks)?;
        Ok(json!({"type":"prompt", "contentBlocks":blocks}))
    }
}

// Support terminal drops with Finder escapes and quoted path lists.
// Only interpret the paste as attachments if every token is a
// local path to a regular file. Preserve other text in the editor.
fn pasted_paths(text: &str) -> Option<Vec<PathBuf>> {
    let regular = |path: &Path| path.symlink_metadata().is_ok_and(|m| m.is_file());
    if let Some(single) = image_path(text).filter(|path| regular(path)) {
        return Some(vec![single]);
    }
    let paths = split_paths(text)?;
    // Probe at most one more file than the largest native batch. Never
    // classify a prefix alone as a drop and discard unexamined trailing text.
    if paths.len() > PromptImages::DRAFT.limit() + 1 {
        return None;
    }
    paths
        .iter()
        .map(|path| image_path(path).filter(|p| regular(p)))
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

fn image_path(line: &str) -> Option<PathBuf> {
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
    if line.contains("://") || path.as_os_str().is_empty() {
        return None;
    }
    Some(path)
}

type LocalImage = (Vec<u8>, &'static str);

fn read_image(
    path: &Path,
    limit: usize,
    policy: PromptImages,
) -> Result<Option<LocalImage>, String> {
    let Some((file, mut data, format)) = open_image(path)? else {
        return Ok(None);
    };
    let over_limit = "Images are limited to 1 MiB each and 2 MiB per prompt";
    if file
        .metadata()
        .map_err(|err| format!("Inspect image: {err}"))?
        .len()
        > limit as u64
    {
        return Err(over_limit.into());
    }
    file.take((limit + 1).saturating_sub(data.len()) as u64)
        .read_to_end(&mut data)
        .map_err(|err| format!("Read image: {err}"))?;
    if data.len() > limit {
        return Err(over_limit.into());
    }
    attachment::prepare(data, format, limit, policy).map(Some)
}

type ImageHeader = (fs::File, Vec<u8>, image::ImageFormat);

fn open_image(path: &Path) -> Result<Option<ImageHeader>, String> {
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
    let mut file = options
        .open(path)
        .map_err(|err| format!("Open image: {err}"))?;
    let metadata = file
        .metadata()
        .map_err(|err| format!("Inspect image: {err}"))?;
    if !metadata.is_file() {
        return Err("Attach a regular image file".into());
    }
    // Inspect a bounded header before reading an arbitrary pasted path.
    let mut data = Vec::new();
    file.by_ref()
        .take(32)
        .read_to_end(&mut data)
        .map_err(|err| format!("Read image header: {err}"))?;
    let Some(format) = attachment::format(&data) else {
        return Ok(None);
    };
    Ok(Some((file, data, format)))
}

#[derive(Default)]
pub(super) struct ImageBudget {
    count: usize,
    input_bytes: usize,
    preview_bytes: usize,
    pixels: u64,
}

impl ImageBudget {
    pub(super) fn decode(&mut self, block: &Value) -> Option<Vec<u8>> {
        let encoded = block["data"].as_str()?;
        let mime = block["mimeType"].as_str()?;
        if self.count >= PromptImages::DRAFT.limit()
            || encoded.len() > MAX_IMAGE_BASE64_BYTES
            || encoded.len() > (MAX_TOTAL_IMAGE_BYTES - self.input_bytes).div_ceil(3) * 4
            || self.preview_bytes >= MAX_TOTAL_IMAGE_BYTES
        {
            return None;
        }
        // Charge attempts before decoding. A bad frame or an oversized PNG
        // still cost us the input scan, bitmap allocation and conversion.
        self.count += 1;
        let data = STANDARD.decode(encoded).ok()?;
        if data.len() > MAX_IMAGE_BYTES || self.input_bytes + data.len() > MAX_TOTAL_IMAGE_BYTES {
            return None;
        }
        self.input_bytes += data.len();
        // More small previews fit without raising the old aggregate pixel budget.
        let pixels = image_pixels(&data, mime, 4096, 8_000_000)?;
        if self.pixels + pixels > MAX_IMAGES as u64 * 8_000_000 {
            return None;
        }
        self.pixels += pixels;
        let remaining = MAX_TOTAL_IMAGE_BYTES - self.preview_bytes;
        // Kitty's f=100 protocol accepts PNG only. Convert the preview,
        // never the original bytes stored in the prompt or the journal.
        let data = if matches!(mime, "image/gif" | "image/webp")
            || (get_capabilities().protocol == ImageProtocol::Kitty && mime != "image/png")
        {
            let format = match mime {
                "image/jpeg" => image::ImageFormat::Jpeg,
                "image/gif" => image::ImageFormat::Gif,
                "image/webp" => image::ImageFormat::WebP,
                _ => return None,
            };
            attachment::as_png(&data, format, 4096, remaining)?
        } else {
            if data.len() > remaining {
                return None;
            }
            data
        };
        self.preview_bytes += data.len();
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

fn image_pixels(data: &[u8], mime: &str, max_side: u32, max_pixels: u64) -> Option<u64> {
    // Decode only the header. The widget's fast WebP estimator misses
    // extended canvases and can mistake VP8L chunk lengths for dimensions.
    let format = match mime {
        "image/png" => image::ImageFormat::Png,
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/gif" => image::ImageFormat::Gif,
        "image/webp" => image::ImageFormat::WebP,
        _ => return None,
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    limits.max_alloc = Some(40 * 1024 * 1024);
    reader.limits(limits);
    let (width, height) = reader.into_dimensions().ok()?;
    let pixels = u64::from(width) * u64::from(height);
    ((1..=max_side).contains(&width) && (1..=max_side).contains(&height) && pixels <= max_pixels)
        .then_some(pixels)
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
        assert_eq!(image_pixels(&bytes, "image/png", 1, 1), Some(1));
        assert_eq!(images.len(), 1);
    }

    #[test]
    fn kitty_jpeg_previews_are_bounded_pngs() {
        let mut data = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(3, 2)
            .write_to(&mut data, image::ImageFormat::Jpeg)
            .unwrap();
        let data = data.into_inner();
        let jpeg_preview = |bytes: &[u8], capacity| {
            attachment::as_png(bytes, image::ImageFormat::Jpeg, 4096, capacity)
        };
        let png = jpeg_preview(&data, 4096).unwrap();
        assert_eq!(image_pixels(&png, "image/png", 3, 6), Some(6));
        assert!(jpeg_preview(&data, 12).is_none());
        assert!(jpeg_preview(&data[..4], 4096).is_none());
    }

    #[test]
    fn failed_conversions_spend_the_input_and_pixel_budget() {
        let data = "R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
        let block = json!({"mimeType":"image/gif","data":data});
        let input_size = STANDARD.decode(data).unwrap().len();
        let mut budget = ImageBudget {
            preview_bytes: MAX_TOTAL_IMAGE_BYTES - 1,
            ..Default::default()
        };
        // The GIF is valid but one remaining byte cannot hold its PNG.
        assert!(budget.decode(&block).is_none());
        assert_eq!(budget.count, 1);
        assert_eq!(budget.input_bytes, input_size);
        assert_eq!(budget.pixels, 1);
        assert_eq!(budget.preview_bytes, MAX_TOTAL_IMAGE_BYTES - 1);
        budget.preview_bytes = 0;
        assert!(budget.decode(&block).is_some());
        assert_eq!(budget.input_bytes, 2 * input_size);
        assert!(budget.preview_bytes > input_size);
        budget.input_bytes = MAX_TOTAL_IMAGE_BYTES;
        assert!(budget.decode(&block).is_none());
        assert_eq!(budget.pixels, 2);
    }

    #[test]
    fn lossless_webp_uses_the_canvas_size_and_converts_only_the_preview() {
        let data = STANDARD
            .decode("UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==")
            .unwrap();
        assert_eq!(image_pixels(&data, "image/webp", 1, 1), Some(1));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.webp");
        fs::write(&path, &data).unwrap();
        let mut staged = StagedImages {
            policy: PromptImages::DRAFT,
            ..Default::default()
        };
        staged.stage(path.to_str().unwrap()).unwrap().unwrap();
        let prompt = staged.prompt("describe").unwrap();
        let block = &prompt["contentBlocks"][1];
        assert_eq!(block["mimeType"], "image/webp");
        assert_eq!(block["data"], STANDARD.encode(&data));
        let preview = ImageBudget::default().decode(block).unwrap();
        assert_eq!(image_pixels(&preview, "image/png", 1, 1), Some(1));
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
    fn paths_require_a_regular_file_and_recognized_bytes() {
        assert_eq!(image_path("notes.png"), Some("notes.png".into()));
        assert_eq!(image_path("sub/shot"), Some("sub/shot".into()));
        assert!(image_path("https://example.org/photo.png").is_none());
        assert_eq!(image_path("'./a photo.JPG'"), Some("./a photo.JPG".into()));
        assert_eq!(image_path("./a\\ photo.png"), Some("./a photo.png".into()));
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("notes.png");
        fs::write(&text, b"BMP text is not an image").unwrap();
        let mut staged = StagedImages::default();
        assert!(staged.stage(text.to_str().unwrap()).is_none());
        let long = format!(
            "{}ordinary text",
            format!("{}\n", text.display()).repeat(64)
        );
        assert!(pasted_paths(&long).is_none());
        let bad = dir.path().join("broken.jpg");
        fs::write(&bad, b"\xff\xd8\xff\xaa").unwrap();
        assert!(staged
            .stage(&format!("{}\n{}", bad.display(), text.display()))
            .is_none());
        assert_eq!(staged.len(), 0);
        for format in [
            image::ImageFormat::Gif,
            image::ImageFormat::WebP,
            image::ImageFormat::Bmp,
        ] {
            let path = dir.path().join("dotless");
            let mut data = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(3, 2)
                .write_to(&mut data, format)
                .unwrap();
            fs::write(&path, data.get_ref()).unwrap();
            assert!(attachment::as_png(data.get_ref(), format, 2, MAX_IMAGE_BYTES).is_none());
            assert!(read_image(&path, 10, PromptImages::default()).is_err());
            assert!(staged
                .stage(&format!("{}\n{}", path.display(), text.display()))
                .is_none());
            staged.stage(path.to_str().unwrap()).unwrap().unwrap();
        }
        let drop =
            vec![dir.path().join("dotless").display().to_string(); MAX_IMAGES + 2].join("\n");
        let mut empty = StagedImages::default();
        assert!(empty.stage(&drop).unwrap().is_err());
        assert_eq!(empty.len(), 0);
        empty.policy = PromptImages::DRAFT;
        empty.stage(&drop).unwrap().unwrap();
        assert_eq!(empty.len(), MAX_IMAGES + 2);
        let mut previews = ImageBudget::default();
        for block in &empty.images {
            assert!(previews
                .decode(&serde_json::to_value(block).unwrap())
                .is_some());
        }
        empty.pixels = MAX_TOTAL_PIXELS;
        assert_eq!(empty.stage(&drop).unwrap().unwrap_err(), PIXEL_LIMIT);
        assert_eq!(empty.len(), MAX_IMAGES + 2);
        empty.clear();
        assert_eq!(empty.policy, PromptImages::DRAFT);
        assert_eq!(empty.pixels, 0);
        assert_eq!(staged.len(), 3);
        let prompt = staged.prompt("").unwrap();
        let blocks = prompt["contentBlocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 4);
        for block in &blocks[1..] {
            assert_eq!(block["mimeType"], "image/png");
            let data = STANDARD.decode(block["data"].as_str().unwrap()).unwrap();
            assert_eq!(image_pixels(&data, "image/png", 3, 6), Some(6));
        }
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
        let only_image = images.prompt("").unwrap();
        assert_eq!(
            only_image["contentBlocks"][0],
            json!({"type":"text","text":""})
        );
        assert_eq!(only_image["contentBlocks"][1]["data"], png);
        let prompt = images.prompt("describe this").unwrap();
        assert_eq!(prompt["contentBlocks"][0]["text"], "describe this");
        assert_eq!(prompt["contentBlocks"][1]["mimeType"], "image/png");
        assert!(prompt.get("message").is_none());
    }
}
