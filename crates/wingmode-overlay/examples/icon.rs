//! Writes the Windows icon the programs and the installer carry:
//! `cargo run -p wingmode-overlay --example icon` (after a change to the mark).

use std::path::Path;

use wingmode_overlay::mark::{app_icon, to_rgba};

/// The sizes Windows asks for in lists, the taskbar and the Start menu, at 100 to 400 %.
const SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];

fn main() -> std::io::Result<()> {
    let images: Vec<(u32, Vec<u8>)> = SIZES
        .iter()
        .map(|&size| {
            let icon = app_icon(size);
            let data = if size < 128 {
                bitmap(&icon)
            } else {
                png_of(&icon).expect("a picture in memory encodes")
            };
            (size, data)
        })
        .collect();

    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    let mut at = 6 + 16 * images.len();
    for (size, data) in &images {
        // 256 is written as 0.
        ico.extend_from_slice(&[*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(at as u32).to_le_bytes());
        at += data.len();
    }
    for (_, data) in &images {
        ico.extend_from_slice(data);
    }

    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../brand/assets/wingmode.ico");
    std::fs::write(&out, &ico)?;
    println!("{} ({} bytes)", out.display(), ico.len());
    Ok(())
}

fn png_of(icon: &tiny_skia::Pixmap) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, icon.width(), icon.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&to_rgba(icon))?;
    Ok(out)
}

/// A picture as the icon format's own bitmap: rows bottom up, BGRA, then a 1-bit mask that
/// the alpha channel makes redundant.
fn bitmap(icon: &tiny_skia::Pixmap) -> Vec<u8> {
    let (w, h) = (icon.width(), icon.height());
    let mut out = Vec::new();
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    // The height counts the mask too.
    out.extend_from_slice(&(h * 2).to_le_bytes());
    out.extend_from_slice(&[1, 0, 32, 0]);
    out.extend_from_slice(&[0; 24]);
    for row in to_rgba(icon).chunks_exact(w as usize * 4).rev() {
        for px in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    let mask_row = w.div_ceil(32) * 4;
    out.resize(out.len() + (mask_row * h) as usize, 0);
    out
}
