//! Frame encoding for models and for `wingmode shot`.
#![forbid(unsafe_code)]

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer};
use wingmode_core::{Error, Frame, Point, Result};

/// A frame prepared for a model, with what it takes to map model coordinates back.
#[derive(Debug, Clone)]
pub struct EncodedImage {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Physical pixels per image pixel (≥ 1.0).
    pub scale: f64,
    /// Top-left of the monitor on the virtual desktop.
    pub origin: Point,
}

impl EncodedImage {
    /// Maps a point in image pixels to physical virtual-desktop pixels, clamped to the image.
    pub fn to_desktop(&self, p: Point) -> Point {
        let x = (p.x.clamp(0, self.width as i32 - 1) as f64 * self.scale).round() as i32;
        let y = (p.y.clamp(0, self.height as i32 - 1) as f64 * self.scale).round() as i32;
        Point::new(self.origin.x + x, self.origin.y + y)
    }
}

/// Size that fits `long_edge` on the longer side, keeping the aspect ratio. Never upscales.
pub fn fit(width: u32, height: u32, long_edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= long_edge {
        return (width, height);
    }
    let s = long_edge as f64 / longest as f64;
    (
        ((width as f64 * s).round() as u32).max(1),
        ((height as f64 * s).round() as u32).max(1),
    )
}

/// Returns a copy of `frame` with every desktop rectangle in `masks` painted solid dark slate
/// so password/secret fields never leave the machine inside model screenshots.
pub fn mask_rects<'a>(
    frame: &'a Frame,
    masks: &[wingmode_core::Rect],
) -> std::borrow::Cow<'a, Frame> {
    if masks.is_empty() {
        return std::borrow::Cow::Borrowed(frame);
    }
    let ox = frame.monitor.bounds.x;
    let oy = frame.monitor.bounds.y;
    let fw = frame.width as i32;
    let fh = frame.height as i32;
    let mut clipped = Vec::new();
    for r in masks {
        let x0 = (r.x - ox).clamp(0, fw);
        let y0 = (r.y - oy).clamp(0, fh);
        let x1 = (r.x + r.w - ox).clamp(0, fw);
        let y1 = (r.y + r.h - oy).clamp(0, fh);
        if x1 > x0 && y1 > y0 {
            clipped.push((x0 as usize, y0 as usize, x1 as usize, y1 as usize));
        }
    }
    if clipped.is_empty() {
        return std::borrow::Cow::Borrowed(frame);
    }
    let mut data = frame.data.to_vec();
    let row = frame.width as usize * 4;
    for (x0, y0, x1, y1) in clipped {
        for y in y0..y1 {
            let off = y * row;
            for x in x0..x1 {
                let p = off + x * 4;
                // BGRA solid dark mask (#0c0f16).
                data[p] = 22;
                data[p + 1] = 15;
                data[p + 2] = 12;
                data[p + 3] = 255;
            }
        }
    }
    std::borrow::Cow::Owned(Frame {
        data: std::sync::Arc::from(data),
        ..frame.clone()
    })
}

/// Downscales a BGRA frame so its long edge is at most `long_edge`, then JPEG-encodes it.
pub fn encode_for_model(frame: &Frame, long_edge: u32, quality: u8) -> Result<EncodedImage> {
    let (w, h) = fit(frame.width, frame.height, long_edge);
    let pixels: std::borrow::Cow<'_, [u8]> = if (w, h) == (frame.width, frame.height) {
        std::borrow::Cow::Borrowed(&frame.data[..])
    } else {
        let src = ImageRef::new(frame.width, frame.height, &frame.data, PixelType::U8x4)
            .map_err(|e| Error::Other(format!("resize source: {e}")))?;
        let mut dst = Image::new(w, h, PixelType::U8x4);
        // Desktop alpha is not meaningful: resize the four channels independently.
        let opts = ResizeOptions::new()
            .resize_alg(ResizeAlg::Convolution(fast_image_resize::FilterType::Box))
            .use_alpha(false);
        Resizer::new()
            .resize(&src, &mut dst, &opts)
            .map_err(|e| Error::Other(format!("resize: {e}")))?;
        std::borrow::Cow::Owned(dst.into_vec())
    };

    let mut jpeg = Vec::with_capacity((w * h / 4) as usize);
    let enc = jpeg_encoder::Encoder::new(&mut jpeg, quality);
    enc.encode(&pixels, w as u16, h as u16, jpeg_encoder::ColorType::Bgra)
        .map_err(|e| Error::Other(format!("jpeg: {e}")))?;

    Ok(EncodedImage {
        jpeg,
        width: w,
        height: h,
        scale: frame.width as f64 / w as f64,
        origin: Point::new(frame.monitor.bounds.x, frame.monitor.bounds.y),
    })
}

/// Encodes a frame as an opaque RGBA PNG.
pub fn encode_png(frame: &Frame) -> Result<Vec<u8>> {
    let mut rgba = Vec::with_capacity(frame.data.len());
    for px in frame.data.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, frame.width, frame.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc
            .write_header()
            .map_err(|e| Error::Other(e.to_string()))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| Error::Other(e.to_string()))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;
    use wingmode_core::{MonitorId, MonitorInfo, Rect};

    fn frame(w: u32, h: u32, origin: (i32, i32)) -> Frame {
        let mut data = vec![0u8; (w * h * 4) as usize];
        for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px.copy_from_slice(&[(i % 251) as u8, 80, 200, 0]);
        }
        Frame {
            monitor: MonitorInfo {
                id: MonitorId(0),
                name: "test".into(),
                bounds: Rect::new(origin.0, origin.1, w as i32, h as i32),
                scale: 1.0,
                primary: true,
            },
            seq: 1,
            captured_at: Instant::now(),
            width: w,
            height: h,
            data: Arc::from(data),
            dirty: vec![],
        }
    }

    #[test]
    fn mask_rects_redacts_target_pixels_only() {
        let f = frame(20, 20, (100, 50));
        let masked = mask_rects(&f, &[Rect::new(102, 52, 4, 4)]);
        let px = |x: usize, y: usize| {
            let off = (y * 20 + x) * 4;
            [
                masked.data[off],
                masked.data[off + 1],
                masked.data[off + 2],
                masked.data[off + 3],
            ]
        };
        assert_eq!(px(3, 3), [22, 15, 12, 255]);
        assert_ne!(px(10, 10), [22, 15, 12, 255]);
    }

    #[test]
    fn fit_keeps_aspect_and_never_upscales() {
        assert_eq!(fit(3840, 2160, 1280), (1280, 720));
        assert_eq!(fit(1080, 1920, 1280), (720, 1280));
        assert_eq!(fit(800, 600, 1280), (800, 600));
    }

    #[test]
    fn encodes_and_maps_back() {
        let f = frame(2560, 1440, (-2560, 0));
        let img = encode_for_model(&f, 1280, 70).unwrap();
        assert_eq!((img.width, img.height), (1280, 720));
        assert_eq!(&img.jpeg[..2], &[0xff, 0xd8]);
        assert_eq!(img.to_desktop(Point::new(640, 360)), Point::new(-1280, 720));
        // Out-of-image coordinates clamp to the monitor instead of escaping it.
        assert_eq!(img.to_desktop(Point::new(99999, -5)), Point::new(-2, 0));
    }

    #[test]
    fn png_has_signature() {
        let png = encode_png(&frame(16, 8, (0, 0))).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }
}
