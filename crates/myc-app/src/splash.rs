//! Splash screens: turning any picture into the 800 × 450 PNG Easy Anti-Cheat shows while the
//! game starts, and the small previews the library shows.

use std::io::Cursor;

use image::ImageFormat;
use image::imageops::FilterType;
use myc_core::game::{SPLASH_H, SPLASH_W};
use myc_core::splashes::{Library, Presets};

use crate::avatars::Pixels;

/// File types offered in the picker.
pub const EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "bmp", "webp"];

/// Preview size: the picker's 160 × 90 tiles on a 2× screen.
const THUMB_W: u32 = 320;
const THUMB_H: u32 = 180;

/// Scales and center-crops the image to fill 800 × 450 exactly, as PNG.
pub fn fit(bytes: &[u8]) -> Result<Vec<u8>, image::ImageError> {
    let img = image::load_from_memory(bytes)?;
    let fitted = img.resize_to_fill(SPLASH_W, SPLASH_H, FilterType::Lanczos3).to_rgba8();
    let mut out = Vec::new();
    fitted.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)?;
    Ok(out)
}

/// A small preview of an image, cropped to 16:9.
pub fn thumbnail(bytes: &[u8]) -> Option<Pixels> {
    preview(bytes, THUMB_W, THUMB_H)
}

/// An image scaled and center-cropped to fill `width` × `height`.
pub fn preview(bytes: &[u8], width: u32, height: u32) -> Option<Pixels> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = img.resize_to_fill(width, height, FilterType::Triangle).to_rgba8();
    Some(Pixels { width: img.width(), height: img.height(), rgba: img.into_raw() })
}

/// The PNG to write for a chosen image: one from the library as it is (already 800 × 450), an
/// official one fitted to 800 × 450.
pub fn resolve(lib: &Library, presets: &Presets, id: &str) -> Option<Vec<u8>> {
    if lib.get(id).is_some() {
        return lib.bytes(id).ok();
    }
    presets.bytes(id).and_then(|bytes| fit(&bytes).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut src = Vec::new();
        image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut Cursor::new(&mut src), ImageFormat::Png)
            .expect("encode");
        src
    }

    #[test]
    fn fits_any_aspect_ratio() {
        let out = fit(&png(1000, 300)).expect("fit");
        let back = image::load_from_memory(&out).expect("decode");
        assert_eq!((back.width(), back.height()), (SPLASH_W, SPLASH_H));
        let t = thumbnail(&png(600, 600)).expect("thumbnail");
        assert_eq!((t.width, t.height), (THUMB_W, THUMB_H));
    }
}
