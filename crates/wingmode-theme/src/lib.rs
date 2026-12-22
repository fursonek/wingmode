//! Brand tokens from `brand/tokens.json` (Night theme) and the brand fonts as static TTF.
//!
//! The fonts are converted from `brand/fonts/*.woff2` (OFL; licences in `fonts/`): static
//! instances, because the app's text renderer reads only a variable font's default instance.
#![forbid(unsafe_code)]

/// An sRGB colour, opaque unless stated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(v: u32) -> Self {
        Self((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
}

/// Night theme, the primary one.
pub mod night {
    use super::Rgb;

    /// The ground of a page.
    pub const SURFACE_100: Rgb = Rgb::hex(0x090d16);
    /// The window's pages.
    pub const SURFACE_200: Rgb = Rgb::hex(0x0e121c);
    /// Cards on a page, and what lights up under the pointer.
    pub const SURFACE_300: Rgb = Rgb::hex(0x161c2b);
    /// Hairlines.
    pub const LINE: Rgb = Rgb::hex(0x242d40);
    /// Borders of controls a person must find.
    pub const LINE_STRONG: Rgb = Rgb::hex(0x4c586e);
    pub const INK: Rgb = Rgb::hex(0xf3f6fb);
    pub const INK_MUTED: Rgb = Rgb::hex(0x94a3b8);
    pub const ON_INK: Rgb = Rgb::hex(0x090d16);
    /// The one signal: Wingmode has control.
    pub const VOLT: Rgb = Rgb::hex(0xc8ff3d);
    /// Second state (listening / hold / focus) and the flight path.
    pub const ICE: Rgb = Rgb::hex(0x7dd3fc);
    /// It worked.
    pub const OK: Rgb = Rgb::hex(0x34d399);
    /// Wingmode waits, or stopped before the end.
    pub const AMBER: Rgb = Rgb::hex(0xfbbf24);
    /// Permanent actions and failures, always with a word.
    pub const DANGER: Rgb = Rgb::hex(0xff6b5f);
    pub const ON_DANGER: Rgb = Rgb::hex(0x090d16);
}

pub mod fonts {
    /// Display: uppercase headings.
    pub const DISPLAY_EXTRABOLD: &[u8] = include_bytes!("../fonts/ArchivoExpanded-ExtraBold.ttf");
    /// Text.
    pub const SANS_REGULAR: &[u8] = include_bytes!("../fonts/Archivo-Regular.ttf");
    pub const SANS_SEMIBOLD: &[u8] = include_bytes!("../fonts/Archivo-SemiBold.ttf");
    /// Numbers that change in place, code and keys.
    pub const MONO_REGULAR: &[u8] = include_bytes!("../fonts/GeistMono-Regular.ttf");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parses() {
        assert_eq!(night::VOLT, Rgb(0xc8, 0xff, 0x3d));
    }

    #[test]
    fn fonts_are_truetype() {
        for f in [
            fonts::DISPLAY_EXTRABOLD,
            fonts::SANS_REGULAR,
            fonts::SANS_SEMIBOLD,
            fonts::MONO_REGULAR,
        ] {
            assert_eq!(&f[..4], &[0, 1, 0, 0], "not a TrueType font");
        }
    }
}
