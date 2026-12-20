//! Bounded conversion of user-supplied clipboard image data to a PNG.
use crate::MediaError;
use std::io::Cursor;

/// A normalized, size-limited image ready to be previewed and optionally written as PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedImage {
    pub width: u32,
    pub height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
    /// Premultiplied BGRA for the state-layer preview bitmap.
    pub preview_bgra: Vec<u8>,
    pub png: Vec<u8>,
}

/// Decode clipboard image bytes (PNG, JPEG, BMP, ...) with hard dimension and allocation
/// limits, then encode a fresh PNG. Any corrupt/oversized input is a structured error.
pub fn normalize_image(
    bytes: &[u8],
    max_input: u64,
    max_output: u64,
    max_side: u32,
    preview_edge: u32,
    max_alloc: u64,
) -> Result<NormalizedImage, MediaError> {
    if bytes.is_empty() || bytes.len() as u64 > max_input {
        return Err(MediaError::CorruptInput(
            "image input is empty or exceeds the size limit".into(),
        ));
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|err| MediaError::CorruptInput(err.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    limits.max_alloc = Some(max_alloc);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|err| MediaError::CorruptInput(err.to_string()))?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 || width > max_side || height > max_side {
        return Err(MediaError::CorruptInput(
            "image dimensions exceed the limit".into(),
        ));
    }
    let mut png = Vec::new();
    decoded
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|err| MediaError::CorruptInput(err.to_string()))?;
    if png.len() as u64 > max_output {
        return Err(MediaError::CorruptInput(
            "encoded PNG exceeds the size limit".into(),
        ));
    }
    let preview = decoded
        .thumbnail(preview_edge.max(1), preview_edge.max(1))
        .to_rgba8();
    let (preview_width, preview_height) = preview.dimensions();
    let mut preview_bgra = preview.into_raw();
    for pixel in preview_bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    Ok(NormalizedImage {
        width,
        height,
        preview_width,
        preview_height,
        preview_bgra,
        png,
    })
}

/// Windows clipboard `CF_DIB` data starts at `BITMAPINFOHEADER`, but image decoders expect
/// a 14-byte BMP file header. Wrap only valid headers; never scan or index beyond `dib`.
pub fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let header_size = u32::from_le_bytes(dib.get(0..4)?.try_into().ok()?) as usize;
    if !(40..=124).contains(&header_size) || dib.len() < header_size {
        return None;
    }
    let bit_count = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    if !matches!(bit_count, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    let compression = u32::from_le_bytes(dib.get(16..20)?.try_into().ok()?);
    let colors_used = u32::from_le_bytes(dib.get(32..36)?.try_into().ok()?) as usize;
    let mut extra = 0usize;
    if bit_count <= 8 {
        let count = if colors_used == 0 {
            1usize.checked_shl(u32::from(bit_count))?
        } else {
            colors_used
        };
        extra = count.checked_mul(4)?;
    }
    if header_size == 40 && matches!(compression, 3 | 6) {
        extra = extra.checked_add(if compression == 3 { 12 } else { 16 })?;
    }
    let offset = 14usize.checked_add(header_size)?.checked_add(extra)?;
    let file_len = 14usize.checked_add(dib.len())?;
    if offset > dib.len() || file_len > u32::MAX as usize {
        return None;
    }
    let mut out = Vec::with_capacity(file_len);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_len as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(offset as u32).to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_bounded_images_and_rejects_oversized_or_corrupt_input(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let image = image::RgbaImage::from_pixel(24, 12, image::Rgba([200, 100, 50, 255]));
        let mut bytes = Vec::new();
        image.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)?;
        let normalized = normalize_image(&bytes, 1_000_000, 1_000_000, 1024, 16, 16_000_000)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!((normalized.width, normalized.height), (24, 12));
        assert!(normalized.preview_width <= 16 && normalized.preview_height <= 16);
        assert_eq!(
            normalized.preview_bgra.len(),
            (normalized.preview_width * normalized.preview_height * 4) as usize
        );
        assert!(normalized.png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(normalize_image(&bytes, 8, 1_000_000, 1024, 16, 16_000_000).is_err());
        assert!(normalize_image(b"not an image", 1000, 1000, 1024, 16, 16_000_000).is_err());
        assert!(normalize_image(&bytes, 1_000_000, 1_000_000, 8, 16, 16_000_000).is_err());
        Ok(())
    }

    #[test]
    fn wraps_clipboard_dib_headers_for_bmp_decoders() -> Result<(), Box<dyn std::error::Error>> {
        let image = image::RgbImage::from_pixel(8, 4, image::Rgb([10, 20, 30]));
        let mut bmp = Vec::new();
        image.write_to(&mut Cursor::new(&mut bmp), image::ImageFormat::Bmp)?;
        assert!(bmp.starts_with(b"BM"));
        let dib = &bmp[14..];
        let wrapped =
            dib_to_bmp(dib).ok_or_else(|| std::io::Error::other("DIB header must be accepted"))?;
        assert!(wrapped.starts_with(b"BM"));
        assert_eq!(&wrapped[14..], dib);
        let normalized = normalize_image(&wrapped, 1_000_000, 1_000_000, 1024, 16, 16_000_000)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        assert_eq!((normalized.width, normalized.height), (8, 4));
        assert!(dib_to_bmp(b"short").is_none());
        Ok(())
    }
}
