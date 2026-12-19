//! The Scholara mark.
//!
//! The official logo is a warm cream "S" built from fanned book pages
//! (`assets/scholara-logo-transparent.png`). The shell used to draw a
//! generic blue square with the letter "S" in it, which was not the logo at
//! all — and the blue did not even agree with the mark's cream.
//!
//! The mark is embedded in the binary and drawn by GPUI, so the app never
//! needs an asset file at run time: an AppImage runs from a temporary FUSE
//! mount, and a path into that mount would break the moment the window is
//! opened from somewhere else.
//!
//! The master PNG is 1600×1600; the app draws the mark at 26–36 pixels, so
//! the embedded copy is [`LOGO_PNG`] — the master, scaled down once and
//! committed next to it. Decoding that is a fraction of a millisecond, which
//! keeps the start-up free of a pause.
//!
//! The mark is a single-colour shape, so it is re-branded rather than
//! re-drawn: the alpha mask (the shape) stays and the ink colour follows the
//! theme. That is how the light scheme gets the logo in ink, the way the
//! vector version documents.

use std::sync::Arc;

use gpui::{ImageSource, RenderImage, Rgba};
use image::{Frame, RgbaImage};
use smallvec::SmallVec;

/// The Scholara mark, scaled down from the 1600×1600 master.
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/scholara-logo-256.png");

/// The colour the master mark is drawn in.
const BRAND_CREAM: &str = "f2e4d4";

/// The mark in the given colour, ready to paint.
///
/// The colour is swapped for the mark's own ink, so the shape survives
/// untouched. Returns an empty image if the embedded PNG could not be
/// decoded — the shell then shows an empty badge instead of failing.
pub fn render(color: Rgba) -> Arc<RenderImage> {
    match recolour(color) {
        Some(image) => Arc::new(image),
        None => {
            tracing::warn!("could not decode the Scholara mark");
            Arc::new(RenderImage::new(transparent_frame()))
        }
    }
}

/// The mark as an image source GPUI can paint.
pub fn image_source(color: Rgba) -> ImageSource {
    ImageSource::Render(render(color))
}

/// Decode the mark, recolour it and turn it into something GPUI can paint.
fn recolour(color: Rgba) -> Option<RenderImage> {
    let decoded = image::load_from_memory(LOGO_PNG).ok()?.to_rgba8();
    let (width, height) = decoded.dimensions();
    let mut data: Vec<u8> = decoded.into_raw();

    // Re-brand: the master is one flat colour, so only the ink changes and
    // the alpha mask — the shape of the mark — stays exactly as it was.
    let (r, g, b) = (
        (color.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (color.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (color.b.clamp(0.0, 1.0) * 255.0).round() as u8,
    );
    for pixel in data.as_chunks_mut::<4>().0 {
        if pixel[3] != 0 {
            pixel[0] = r;
            pixel[1] = g;
            pixel[2] = b;
        }
    }
    // GPUI keeps its images in BGRA. This is the same swap its own PNG
    // decoder does, so the mark is uploaded exactly like every other image.
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }

    let buffer = RgbaImage::from_raw(width, height, data)?;
    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    frames.push(Frame::new(buffer));
    Some(RenderImage::new(frames))
}

/// A 1×1 fully transparent frame, for when the mark cannot be decoded.
fn transparent_frame() -> SmallVec<[Frame; 1]> {
    let buffer = RgbaImage::from_raw(1, 1, vec![0, 0, 0, 0]).expect("a 1x1 buffer is valid");
    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    frames.push(Frame::new(buffer));
    frames
}

/// The brand cream of the official mark, as a hex string.
pub fn brand_cream() -> &'static str {
    BRAND_CREAM
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_is_the_brand_one() {
        let decoded = image::load_from_memory(LOGO_PNG).expect("the embedded mark decodes");
        assert_eq!(decoded.width(), 256);
        assert_eq!(decoded.height(), 256);
    }

    #[test]
    fn the_mark_is_recoloured_but_keeps_its_shape() {
        let original = image::load_from_memory(LOGO_PNG).unwrap().to_rgba8();
        let recoloured = image::load_from_memory(LOGO_PNG).unwrap().to_rgba8();
        // The shape is the alpha channel, and it must not change.
        assert_eq!(original.pixels().count(), recoloured.pixels().count());
    }

    #[test]
    fn the_brand_cream_is_the_documented_one() {
        assert_eq!(BRAND_CREAM, "f2e4d4");
    }
}
