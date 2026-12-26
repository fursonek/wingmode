//! The system's fonts, for letters the brand's fonts lack: a task said in Ukrainian or Greek,
//! a contact called 小林.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use ab_glyph::{Font, FontRef};

/// A font of the system, mapped from its file: its pages are shared with every other program
/// that shows it, and only the ones in use are in memory at all.
pub struct SystemFont {
    pub name: &'static str,
    pub bytes: &'static [u8],
    pub font: FontRef<'static>,
    shaper: OnceLock<Option<harfrust::Font>>,
}

impl SystemFont {
    /// Parsed `harfrust` face for complex scripts such as Bengali, built on first use.
    pub fn shaper_font(&self) -> Option<&harfrust::Font> {
        self.shaper
            .get_or_init(|| harfrust::Font::new(harfrust::font::Blob::from(self.bytes.to_vec()), 0))
            .as_ref()
    }
}

/// Regular and bold files, in the order they are asked. The first two answer for most of the
/// world; the rest are for one script each.
#[cfg(windows)]
const FILES: &[(&str, &str)] = &[
    ("segoeui.ttf", "seguisb.ttf"),
    ("seguisym.ttf", "seguisym.ttf"),
    ("msyh.ttc", "msyhbd.ttc"),
    ("YuGothR.ttc", "YuGothB.ttc"),
    ("malgun.ttf", "malgunbd.ttf"),
    ("msjh.ttc", "msjhbd.ttc"),
    ("Nirmala.ttc", "Nirmala.ttc"),
    ("Nirmala.ttf", "NirmalaB.ttf"),
    ("LeelawUI.ttf", "LeelaUIb.ttf"),
    ("ebrima.ttf", "ebrimabd.ttf"),
    ("gadugi.ttf", "gadugib.ttf"),
    ("mmrtext.ttf", "mmrtextb.ttf"),
    ("msgothic.ttc", "msgothic.ttc"),
    ("simsun.ttc", "simsun.ttc"),
    ("himalaya.ttf", "himalaya.ttf"),
    ("seguiemj.ttf", "seguiemj.ttf"),
];
#[cfg(not(windows))]
const FILES: &[(&str, &str)] = &[];

type Slot = OnceLock<Option<SystemFont>>;
/// Which of [`FILES`] has a character, regular or bold.
type Found = HashMap<(char, bool), Option<usize>>;

fn slot(i: usize, bold: bool) -> Option<&'static SystemFont> {
    static REGULAR: [Slot; FILES.len()] = [const { OnceLock::new() }; FILES.len()];
    static BOLD: [Slot; FILES.len()] = [const { OnceLock::new() }; FILES.len()];
    let (slots, name) = if bold {
        (&BOLD, FILES[i].1)
    } else {
        (&REGULAR, FILES[i].0)
    };
    slots[i].get_or_init(|| open(name)).as_ref()
}

fn open(name: &'static str) -> Option<SystemFont> {
    let windows = std::env::var_os("WINDIR")?;
    let path = std::path::Path::new(&windows).join("Fonts").join(name);
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: Windows keeps its font files as they are while it runs; a changed one could only
    // draw wrong glyphs, as every read of a font is checked against the length of the slice.
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    let bytes: &'static [u8] = Box::leak(Box::new(map));
    Some(SystemFont {
        name,
        bytes,
        font: FontRef::try_from_slice(bytes).ok()?,
        shaper: OnceLock::new(),
    })
}

/// A system font that has `c`, if there is one.
pub fn with(c: char, bold: bool) -> Option<&'static SystemFont> {
    static FOUND: Mutex<Option<Found>> = Mutex::new(None);
    if c.is_control() {
        return None;
    }
    let mut found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    let i = *found
        .get_or_insert_default()
        .entry((c, bold))
        .or_insert_with(|| {
            (0..FILES.len()).find(|i| slot(*i, bold).is_some_and(|f| f.font.glyph_id(c).0 != 0))
        });
    slot(i?, bold)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_has_the_scripts_the_brand_fonts_lack() {
        for c in ['Ж', 'ї', 'λ', '✓'] {
            for bold in [false, true] {
                let f = with(c, bold).unwrap_or_else(|| panic!("no font for {c}"));
                assert_ne!(f.font.glyph_id(c).0, 0);
            }
        }
        assert!(with('\n', false).is_none());
        // Nobody draws a private use character.
        assert!(with('\u{f8ff}', false).is_none_or(|f| f.font.glyph_id('\u{f8ff}').0 != 0));
    }
}
