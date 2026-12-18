//! GitHub profile pictures for About: decoded off the UI thread, cached on disk.

use std::fs;
use std::path::{Path, PathBuf};

use image::imageops::FilterType;

/// Pixels big enough for the 50px avatar on a 2× screen.
const SIZE: u32 = 128;

/// A decoded picture, ready to become a `slint::Image` on the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Pixels {
    pub fn to_image(&self) -> slint::Image {
        let buffer =
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&self.rgba, self.width, self.height);
        slint::Image::from_rgba8(buffer)
    }
}

pub fn decode(bytes: &[u8]) -> Option<Pixels> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = img.resize_to_fill(SIZE, SIZE, FilterType::Lanczos3).to_rgba8();
    Some(Pixels { width: img.width(), height: img.height(), rgba: img.into_raw() })
}

pub fn cache_file(cache_dir: &Path, id: u64) -> PathBuf {
    cache_dir.join("avatars").join(format!("{id}.img"))
}

pub fn load_cached(cache_dir: &Path, id: u64) -> Option<Pixels> {
    decode(&fs::read(cache_file(cache_dir, id)).ok()?)
}

/// Downloads the picture; returns it when it differs from the cached one (which it replaces).
pub fn refresh(cache_dir: &Path, id: u64) -> Option<Pixels> {
    let bytes = match myc_core::credits::fetch_avatar(id) {
        Ok(b) => b,
        Err(e) => {
            log::info!("avatar {id}: {e}");
            return None;
        }
    };
    let path = cache_file(cache_dir, id);
    if fs::read(&path).is_ok_and(|old| old == bytes) {
        return None;
    }
    let pixels = decode(&bytes)?;
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(&path, &bytes);
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn decodes_and_squares_any_picture() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(300, 200, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode");
        let p = decode(&png).expect("decode");
        assert_eq!((p.width, p.height), (SIZE, SIZE));
        assert_eq!(p.rgba.len(), (SIZE * SIZE * 4) as usize);
        assert!(decode(b"not an image").is_none());
    }
}
