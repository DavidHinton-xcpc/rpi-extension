//! Convert local files to the two image formats accepted by ordered RPC prompts.

use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};
use rpi_extcore::prompt::{PromptImages, MAX_IMAGES, MAX_IMAGE_BYTES, MAX_TOTAL_IMAGE_BYTES};
use serde_json::{json, Value};
use std::io::Cursor;

pub fn format(data: &[u8]) -> Option<ImageFormat> {
    use ImageFormat::*;
    match image::guess_format(data).ok()? {
        format @ (Png | Jpeg | Gif | WebP) => Some(format),
        // A text attachment can also start with the two letters "BM".
        Bmp if data.len() >= 26 && data[6..10] == [0; 4] => Some(Bmp),
        _ => None,
    }
}

pub fn prepare(
    data: Vec<u8>,
    format: ImageFormat,
    capacity: usize,
    policy: PromptImages,
) -> Result<(Vec<u8>, &'static str), String> {
    match format {
        ImageFormat::Png => Ok((data, "image/png")),
        ImageFormat::Jpeg => Ok((data, "image/jpeg")),
        ImageFormat::Gif if policy.preserves_gif_webp() => Ok((data, "image/gif")),
        ImageFormat::WebP if policy.preserves_gif_webp() => Ok((data, "image/webp")),
        _ => {
            // A still PNG preserves the first frame without changing the
            // wire protocol or the host's validation of prompt blocks.
            let png = as_png(&data, format, 2000, capacity).ok_or(
                "Cannot convert image to PNG within the 2000 × 2000 pixel and RPC byte limits",
            )?;
            Ok((png, "image/png"))
        }
    }
}

/// Launch arguments are frozen before choosing a session. Convert legacy
/// hosts' images from that snapshot, never by reopening the user's file.
pub fn adapt_prompt(request: &mut Value, policy: PromptImages) -> Result<(), String> {
    let Some(blocks) = request["contentBlocks"].as_array_mut() else {
        return Ok(());
    };
    let count = blocks.iter().filter(|b| b["type"] == "image").count();
    if count > policy.limit() {
        return Err(format!("Attach up to {} images per prompt", policy.limit()));
    }
    let originals = blocks
        .iter()
        .any(|b| matches!(b["mimeType"].as_str(), Some("image/gif" | "image/webp")));
    if originals && !policy.preserves_gif_webp() {
        let mut remaining = MAX_TOTAL_IMAGE_BYTES;
        for block in blocks.iter_mut().filter(|b| b["type"] == "image") {
            let data = STANDARD
                .decode(block["data"].as_str().ok_or("Missing image data")?)
                .map_err(|_| "Invalid image data")?;
            let format = format(&data).ok_or("Unsupported image format")?;
            let (bytes, mime) = prepare(data, format, remaining.min(MAX_IMAGE_BYTES), policy)?;
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or("Images exceed 2 MiB per prompt")?;
            block["data"] = json!(STANDARD.encode(bytes));
            block["mimeType"] = json!(mime);
        }
        policy.validate_value(blocks)?;
    } else if originals {
        request["imageFormats"] = json!(PromptImages::ORIGINAL_FORMATS);
    }
    if count > MAX_IMAGES {
        request["imageBatch"] = json!("v1");
    }
    Ok(())
}

pub fn as_png(
    bytes: &[u8],
    format: ImageFormat,
    max_side: u32,
    capacity: usize,
) -> Option<Vec<u8>> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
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
