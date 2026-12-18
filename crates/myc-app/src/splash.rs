//! Turning any picture into the 800 × 450 PNG Easy Anti-Cheat shows while the game starts.

use std::io::Cursor;

use image::ImageFormat;
use image::imageops::FilterType;
use myc_core::game::{SPLASH_H, SPLASH_W};

/// File types offered in the picker.
pub const EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "bmp", "webp"];

/// Scales and center-crops the image to fill 800 × 450 exactly, as PNG.
pub fn fit(bytes: &[u8]) -> Result<Vec<u8>, image::ImageError> {
    let img = image::load_from_memory(bytes)?;
    let fitted = img.resize_to_fill(SPLASH_W, SPLASH_H, FilterType::Lanczos3).to_rgba8();
    let mut out = Vec::new();
    fitted.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_any_aspect_ratio() {
        let mut src = Vec::new();
        image::RgbaImage::from_pixel(1000, 300, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut Cursor::new(&mut src), ImageFormat::Png)
            .expect("encode");
        let out = fit(&src).expect("fit");
        let back = image::load_from_memory(&out).expect("decode");
        assert_eq!((back.width(), back.height()), (SPLASH_W, SPLASH_H));
    }
}
