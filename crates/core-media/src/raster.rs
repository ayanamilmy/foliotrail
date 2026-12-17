use core_model::FileId;
use lmdb::{Environment, Transaction, WriteFlags};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub cached: bool,
}
fn cached(data: &[u8], edge: u32) -> Option<Thumbnail> {
    let width = u32::from_le_bytes(data.get(..4)?.try_into().ok()?);
    let height = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
    if width == 0
        || height == 0
        || width > edge
        || height > edge
        || data.len() != 8 + (width * height * 4) as usize
    {
        return None;
    }
    Some(Thumbnail {
        width,
        height,
        bgra: data[8..].to_vec(),
        cached: true,
    })
}

/// Called in a short-lived decoder process. Cache entries contain premultiplied BGRA.
pub fn thumbnail(path: &Path, id: FileId, edge: u32, cache: &Path) -> io::Result<Thumbnail> {
    if !(16..=384).contains(&edge) {
        return Err(io::Error::other("invalid dimensions"));
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
        return Err(io::Error::other("not a bounded image"));
    }
    let time = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let key = Sha256::digest(format!("v1:{id:?}:{path:?}:{}:{time}:{edge}", meta.len()).as_bytes());
    fs::create_dir_all(cache)?;
    let env = Environment::new()
        .set_map_size(512 * 1024 * 1024)
        .open(cache)
        .map_err(io::Error::other)?;
    let db = env.open_db(None).map_err(io::Error::other)?;
    {
        let tx = env.begin_ro_txn().map_err(io::Error::other)?;
        if let Ok(bytes) = tx.get(db, &key) {
            if let Some(hit) = cached(bytes, edge) {
                return Ok(hit);
            }
        }
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(meta.len() + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(io::Error::other("source changed"));
    }
    let mut reader = image::ImageReader::new(io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(io::Error::other)?
        .thumbnail(edge, edge)
        .into_rgba8();
    let (width, height) = image.dimensions();
    let mut bgra = image.into_raw();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let alpha = u16::from(pixel[3]);
        for c in &mut pixel[..3] {
            *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
        }
    }
    let mut data = Vec::with_capacity(8 + bgra.len());
    data.extend(width.to_le_bytes());
    data.extend(height.to_le_bytes());
    data.extend_from_slice(&bgra);
    if let Ok(mut tx) = env.begin_rw_txn() {
        if tx.put(db, &key, &data, WriteFlags::empty()).is_ok() {
            let _ = tx.commit();
        }
    }
    Ok(Thumbnail {
        width,
        height,
        bgra,
        cached: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_round_trip_and_bad_image() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("tiny.png");
        image::RgbaImage::from_pixel(32, 16, image::Rgba([255, 0, 0, 128])).save(&path)?;
        let cache = temp.path().join("cache");
        let load = || thumbnail(&path, FileId::new(1, 44), 16, &cache);
        let a = load()?;
        assert_eq!((a.width, a.height, a.cached), (16, 8, false));
        assert_eq!(&a.bgra[..4], &[0, 0, 128, 128]);
        assert!(load()?.cached);
        fs::write(&path, b"\x89PNG\r\n\x1a\n")?;
        assert!(load().is_err());
        Ok(())
    }
}
