//! Images sent to Claude: pasted, dropped or picked in the composer, and shown in the transcript.

use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use gpui_kit::{Image, ImageFormat};

use super::fold::ChatImage;

/// What Claude accepts, like the Electron composer.
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

fn media_type(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::Webp => Some("image/webp"),
        _ => None,
    }
}

fn format_of(media_type: &str) -> Option<ImageFormat> {
    match media_type {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
        "image/gif" => Some(ImageFormat::Gif),
        "image/webp" => Some(ImageFormat::Webp),
        _ => None,
    }
}

/// The format a file name says, when it's one Claude reads.
pub fn format_of_path(path: &Path) -> Option<ImageFormat> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        _ => None,
    }
}

/// An attachment from raw bytes; None when the format isn't accepted or it's too big.
pub fn from_bytes(format: ImageFormat, bytes: Vec<u8>) -> Option<(ChatImage, Arc<Image>)> {
    let media_type = media_type(format)?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let data: Arc<str> = base64::engine::general_purpose::STANDARD.encode(&bytes).into();
    Some((ChatImage { media_type: media_type.into(), data }, Arc::new(Image::from_bytes(format, bytes))))
}

/// An attachment read from an image file.
pub fn from_path(path: &Path) -> Option<(ChatImage, Arc<Image>)> {
    let format = format_of_path(path)?;
    let size = std::fs::metadata(path).ok()?.len() as usize;
    if size > MAX_IMAGE_BYTES {
        return None;
    }
    from_bytes(format, std::fs::read(path).ok()?)
}

/// What GPUI draws for an image of the transcript; None when it can't be decoded.
pub fn drawable(image: &ChatImage) -> Option<Arc<Image>> {
    let format = format_of(&image.media_type)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(image.data.as_bytes()).ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let (chat, _) = from_bytes(ImageFormat::Png, vec![1, 2, 3]).unwrap();
        assert_eq!(chat.media_type, "image/png");
        assert_eq!(&*chat.data, "AQID");
        assert!(drawable(&chat).is_some());
        assert!(from_bytes(ImageFormat::Svg, vec![1]).is_none());
        assert!(from_bytes(ImageFormat::Png, Vec::new()).is_none());
        assert_eq!(format_of_path(Path::new("a/B.JPG")), Some(ImageFormat::Jpeg));
        assert_eq!(format_of_path(Path::new("a.txt")), None);
    }
}
