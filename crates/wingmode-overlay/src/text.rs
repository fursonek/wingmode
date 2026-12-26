//! Text in the brand's fonts, one line at a time, onto a premultiplied RGBA picture.

use std::sync::LazyLock;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, point};
use tiny_skia::{Mask, Pixmap};
use wingmode_theme::{Rgb, fonts};

use crate::system_fonts;

struct Brand {
    font: FontRef<'static>,
    bold: bool,
}

impl Brand {
    fn new(bytes: &'static [u8], bold: bool) -> Self {
        Self {
            font: FontRef::try_from_slice(bytes).expect("bundled font parses"),
            bold,
        }
    }
}

static SANS: LazyLock<Brand> = LazyLock::new(|| Brand::new(fonts::SANS_REGULAR, false));
static SANS_BOLD: LazyLock<Brand> = LazyLock::new(|| Brand::new(fonts::SANS_SEMIBOLD, true));
static MONO: LazyLock<Brand> = LazyLock::new(|| Brand::new(fonts::MONO_REGULAR, false));

/// A font at a size, with letter spacing.
pub struct Face {
    brand: &'static Brand,
    pub px: f32,
    track: f32,
}

/// One glyph, positioned for drawing.
struct Set {
    byte_start: usize,
    byte_end: usize,
    font: &'static FontRef<'static>,
    /// `ab_glyph` scales by the font's full height; two fonts at one size need two scales.
    scale: PxScale,
    id: GlyphId,
    /// Pen position from the start of the line (monotonic).
    pen_x: f32,
    /// Glyph draw offset from the start of the line and baseline.
    x: f32,
    y: f32,
    advance: f32,
}

fn needs_shaping(c: char) -> bool {
    matches!(
        c,
        '\u{0600}'..='\u{06FF}'
            | '\u{0900}'..='\u{0DFF}'
            | '\u{0E00}'..='\u{0EFF}'
            | '\u{1000}'..='\u{109F}'
            | '\u{1780}'..='\u{17FF}'
    )
}

fn cluster_end(run: &str, start: usize, sorted_starts: &[usize]) -> usize {
    sorted_starts
        .iter()
        .copied()
        .find(|&s| s > start)
        .unwrap_or(run.len())
}

impl Face {
    pub fn sans(px: f32) -> Self {
        Self::new(&SANS, px, 0.0)
    }
    /// Labels and headings.
    pub fn bold(px: f32) -> Self {
        Self::new(&SANS_BOLD, px, -0.01)
    }
    pub fn mono(px: f32) -> Self {
        Self::new(&MONO, px, 0.0)
    }

    fn new(brand: &'static Brand, px: f32, track_em: f32) -> Self {
        Self {
            brand,
            px,
            track: track_em * px,
        }
    }

    fn find(
        &self,
        c: char,
        px: f32,
    ) -> (
        &'static FontRef<'static>,
        Option<&'static system_fonts::SystemFont>,
        PxScale,
        GlyphId,
    ) {
        let own = &self.brand.font;
        let id = own.glyph_id(c);
        if id.0 == 0
            && let Some(other) = system_fonts::with(c, self.brand.bold)
        {
            let em = |f: &FontRef| f.height_unscaled() / f.units_per_em().unwrap_or(1000.0);
            let scale = PxScale::from(px / em(own) * em(&other.font));
            return (&other.font, Some(other), scale, other.font.glyph_id(c));
        }
        (own, None, PxScale::from(px), id)
    }

    /// `s` set in one line, `zoom` times as large, shaping complex scripts with `harfrust`.
    fn set(&self, s: &str, zoom: f32) -> (Vec<Set>, f32) {
        let px = self.px * zoom;
        let track = self.track * zoom;
        if !s.chars().any(needs_shaping) {
            let mut x = 0.0;
            let mut before: Option<(&'static FontRef<'static>, GlyphId)> = None;
            let mut out = Vec::new();
            for (byte_start, ch) in s.char_indices() {
                let (font, _, scale, id) = self.find(ch, px);
                let scaled = font.as_scaled(scale);
                if let Some((f, p)) = before
                    && std::ptr::eq(f, font)
                {
                    x += scaled.kern(p, id);
                }
                before = Some((font, id));
                let advance = scaled.h_advance(id) + track;
                out.push(Set {
                    byte_start,
                    byte_end: byte_start + ch.len_utf8(),
                    font,
                    scale,
                    id,
                    pen_x: x,
                    x,
                    y: 0.0,
                    advance,
                });
                x += advance;
            }
            return (out, (x - track).max(0.0));
        }

        // Split into consecutive font runs so complex scripts (e.g. Bengali) shape properly.
        let mut out = Vec::new();
        let mut pen_x = 0.0;
        let mut iter = s.char_indices().peekable();
        while let Some((run_start, first_ch)) = iter.next() {
            let (font, sys, scale, _) = self.find(first_ch, px);
            let mut run_end = run_start + first_ch.len_utf8();
            while let Some(&(idx, ch)) = iter.peek() {
                let (next_font, _, _, _) = self.find(ch, px);
                if !std::ptr::eq(next_font, font) {
                    break;
                }
                iter.next();
                run_end = idx + ch.len_utf8();
            }
            let run = &s[run_start..run_end];
            if run.chars().any(needs_shaping)
                && let Some(sys_font) = sys
                && let Some(shaper_font) = sys_font.shaper_font()
            {
                let mut buf = harfrust::Buffer::new();
                buf.set_flags(
                    harfrust::BufferFlags::BEGINNING_OF_TEXT | harfrust::BufferFlags::END_OF_TEXT,
                );
                buf.push_str(run);
                buf.guess_segment_properties();
                let sf = harfrust::ShaperFont::new(shaper_font);
                if harfrust::shape(&sf, &mut buf, harfrust::ShapeOptions::new()).is_ok() {
                    let infos = buf.glyph_infos();
                    let positions = buf.glyph_positions();
                    let mut starts: Vec<usize> = infos.iter().map(|i| i.cluster as usize).collect();
                    starts.sort_unstable();
                    starts.dedup();
                    let unit_to_px = scale.y / font.height_unscaled();
                    for (info, pos) in infos.iter().zip(positions.iter()) {
                        let local_start = info.cluster as usize;
                        let local_end = cluster_end(run, local_start, &starts);
                        let advance = pos.x_advance as f32 * unit_to_px + track;
                        out.push(Set {
                            byte_start: run_start + local_start,
                            byte_end: run_start + local_end,
                            font,
                            scale,
                            id: GlyphId(info.glyph_id as u16),
                            pen_x,
                            x: pen_x + pos.x_offset as f32 * unit_to_px,
                            y: -(pos.y_offset as f32 * unit_to_px),
                            advance,
                        });
                        pen_x += advance;
                    }
                    continue;
                }
            }
            let scaled = font.as_scaled(scale);
            let mut before: Option<GlyphId> = None;
            for (local_start, ch) in run.char_indices() {
                let id = font.glyph_id(ch);
                if let Some(p) = before {
                    pen_x += scaled.kern(p, id);
                }
                before = Some(id);
                let advance = scaled.h_advance(id) + track;
                out.push(Set {
                    byte_start: run_start + local_start,
                    byte_end: run_start + local_start + ch.len_utf8(),
                    font,
                    scale,
                    id,
                    pen_x,
                    x: pen_x,
                    y: 0.0,
                    advance,
                });
                pen_x += advance;
            }
        }
        (out, (pen_x - track).max(0.0))
    }

    pub fn width(&self, s: &str) -> f32 {
        self.set(s, 1.0).1
    }

    /// The longest start of `s` that fits in `max_w`, with an ellipsis when cut.
    pub fn fit(&self, s: &str, max_w: f32) -> String {
        if self.width(s) <= max_w {
            return s.to_string();
        }
        let budget = max_w - self.width("…") + self.track;
        let mut end = 0;
        let (set, _) = self.set(s, 1.0);
        for g in set {
            if g.pen_x + g.advance > budget {
                break;
            }
            end = end.max(g.byte_end);
        }
        format!("{}…", s[..end].trim_end())
    }

    /// The longest end of `s` that fits (an input field showing its newest text).
    pub fn tail_fit<'s>(&self, s: &'s str, max_w: f32) -> &'s str {
        let (set, end) = self.set(s, 1.0);
        let mut from = 0;
        for g in &set {
            if end - g.pen_x <= max_w {
                from = g.byte_start;
                break;
            }
            from = g.byte_end;
        }
        &s[from.min(s.len())..]
    }

    /// Draws `s` from `x` (its baseline at `y`, all in pixels) and returns how far it went.
    /// `color` gives each character's colour and alpha for the pixel it starts at.
    pub fn draw(
        &self,
        pm: &mut Pixmap,
        clip: Option<&Mask>,
        s: &str,
        (x, y): (f32, f32),
        zoom: f32,
        color: &dyn Fn(f32) -> (Rgb, f32),
    ) -> f32 {
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        let clip = clip.map(Mask::data);
        let data = pm.data_mut();
        let (set, end) = self.set(s, zoom);
        for g in set {
            let (c, alpha) = color(x + g.x);
            if alpha <= 0.003 {
                continue;
            }
            let glyph =
                g.id.with_scale_and_position(g.scale, point(x + g.x, y + g.y));
            let Some(outline) = g.font.outline_glyph(glyph) else {
                continue;
            };
            let b = outline.px_bounds();
            outline.draw(|gx, gy, cover| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let at = py as usize * w as usize + px as usize;
                let seen = clip.map_or(1.0, |m| f32::from(m[at]) / 255.0);
                let a = (cover * alpha * seen).clamp(0.0, 1.0);
                if a <= 0.0 {
                    return;
                }
                let ink = [c.0, c.1, c.2, 255];
                for (d, ink) in data[at * 4..at * 4 + 4].iter_mut().zip(ink) {
                    *d = (f32::from(ink) * a + f32::from(*d) * (1.0 - a)).round() as u8;
                }
            });
        }
        end
    }
}

/// Words broken into lines that fit `max_w`; each line keeps its words' indices.
pub fn wrap_words(f: &Face, words: &[&str], max_w: f32) -> Vec<Vec<usize>> {
    let space = f.width(" ");
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut w = 0.0;
    for (i, word) in words.iter().enumerate() {
        let ww = f.width(word);
        let need = if cur.is_empty() { ww } else { w + space + ww };
        if !cur.is_empty() && need > max_w {
            lines.push(std::mem::take(&mut cur));
            w = ww;
        } else {
            w = need;
        }
        cur.push(i);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Plain text wrapped to at most `max_lines` (the last one ends in "…" when cut).
pub fn wrap(f: &Face, text: &str, max_w: f32, max_lines: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cut = false;
    for para in text.split('\n') {
        let words: Vec<&str> = para
            .split_whitespace()
            .flat_map(|w| pieces(f, w, max_w))
            .collect();
        for line in wrap_words(f, &words, max_w) {
            if out.len() == max_lines {
                cut = true;
                break;
            }
            let s = line.iter().map(|&i| words[i]).collect::<Vec<_>>().join(" ");
            out.push(f.fit(&s, max_w));
        }
    }
    if cut && let Some(last) = out.last_mut() {
        *last = f.fit(&format!("{last} …"), max_w);
    }
    out
}

/// Text to read: every line of it, with an empty one where the text has one.
pub fn wrap_text(f: &Face, text: &str, max_w: f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for para in text.trim().split('\n') {
        if para.trim().is_empty() {
            if out.last().is_some_and(|l| !l.is_empty()) {
                out.push(String::new());
            }
        } else {
            out.extend(wrap(f, para, max_w, usize::MAX));
        }
    }
    out
}

/// A word too long for a line (a path, a link, a sentence in Chinese), in parts that fit.
fn pieces<'s>(f: &Face, word: &'s str, max_w: f32) -> Vec<&'s str> {
    if f.width(word) <= max_w {
        return vec![word];
    }
    let mut out = Vec::new();
    let (mut from, mut from_x) = (0, 0.0);
    let (set, _) = f.set(word, 1.0);
    for g in set {
        if g.byte_start > from && g.pen_x + g.advance - from_x > max_w {
            out.push(&word[from..g.byte_start]);
            (from, from_x) = (g.byte_start, g.pen_x);
        }
    }
    out.push(&word[from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_wraps_and_ends_in_an_ellipsis() {
        let f = Face::bold(17.5);
        let lines = wrap(&f, &"word ".repeat(200), 300.0, 3);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].ends_with('…'));
        assert!(lines.iter().all(|l| f.width(l) <= 300.5));
    }

    #[test]
    fn a_word_wider_than_the_line_breaks_inside() {
        let f = Face::mono(12.0);
        let path = "C:\\Users\\someone\\Documents\\a-very-long-folder-name\\report.pdf";
        let lines = wrap(&f, path, 120.0, 9);
        assert!(lines.len() > 2, "{lines:?}");
        assert_eq!(lines.concat(), path);
        assert!(lines.iter().all(|l| f.width(l) <= 120.5));
    }

    #[test]
    fn a_line_is_cut_from_either_end() {
        let f = Face::sans(14.0);
        let s = "Write a shopping list";
        let w = f.width("Write a sho");
        assert!(f.fit(s, w).starts_with("Write a"));
        assert!(f.fit(s, w).ends_with('…'));
        let tail = f.tail_fit(s, w);
        assert!(s.ends_with(tail) && tail.len() > 5 && f.width(tail) <= w);
        assert_eq!(f.tail_fit(s, 1000.0), s);
    }

    /// Letters the brand's fonts lack come from the system, at the same size.
    #[cfg(windows)]
    #[test]
    fn other_scripts_are_drawn_too() {
        let f = Face::sans(14.0);
        let (latin, cyrillic) = (f.width("nnnn"), f.width("нннн"));
        assert!((cyrillic / latin - 1.0).abs() < 0.25, "{latin} {cyrillic}");
        let ink = |s: &str| {
            let mut pm = Pixmap::new(60, 20).unwrap();
            f.draw(&mut pm, None, s, (2.0, 15.0), 1.0, &|_| {
                (Rgb(255, 255, 255), 1.0)
            });
            pm.data().to_vec()
        };
        // A missing letter is a box: two different ones would look the same.
        assert_ne!(ink("Ж"), ink("Д"));
        assert_ne!(ink("λ"), ink("ω"));
    }

    #[cfg(windows)]
    #[test]
    fn bengali_text_is_shaped_into_conjuncts() {
        let f = Face::sans(24.0);
        let text = "ফাইল এক্সপ্লোরার বন্ধ করে দেওয়া হয়েছে।";
        let (shaped, w) = f.set(text, 1.0);
        assert!(w > 0.0);
        // Shaping folds conjuncts/matras into fewer glyphs than raw Unicode chars.
        let total_chars = text.chars().count();
        assert!(
            shaped.len() < total_chars,
            "expected shaping to fold conjuncts: {} glyphs vs {total_chars} chars",
            shaped.len()
        );
        if let Ok(path) = std::env::var("WINGMODE_BN_RENDER_PNG") {
            let mut pm = Pixmap::new((w.ceil() as u32) + 24, 48).unwrap();
            pm.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));
            f.draw(&mut pm, None, text, (12.0, 32.0), 1.0, &|_| {
                (Rgb(243, 246, 251), 1.0)
            });
            let file = std::fs::File::create(path).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pm.width(), pm.height());
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(pm.data()).unwrap();
        }
    }
}
