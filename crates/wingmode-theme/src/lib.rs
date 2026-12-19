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

    /// Page ground.
    pub const SURFACE_100: Rgb = Rgb::hex(0x07090d);
    /// Raised panels: command bar, review card, flight log.
    pub const SURFACE_200: Rgb = Rgb::hex(0x0f131a);
    /// Sunken fills: kbd keys, the current log row, hover.
    pub const SURFACE_300: Rgb = Rgb::hex(0x181e28);
    /// Hairlines and the HUD dot grid.
    pub const LINE: Rgb = Rgb::hex(0x222a37);
    /// Borders of controls a person must find.
    pub const LINE_STRONG: Rgb = Rgb::hex(0x5d6879);
    pub const INK: Rgb = Rgb::hex(0xf2f5f9);
    pub const INK_MUTED: Rgb = Rgb::hex(0x8b95a7);
    pub const ON_INK: Rgb = Rgb::hex(0x07090d);
    /// The one signal: Wingmode has control.
    pub const VOLT: Rgb = Rgb::hex(0xc8ff3d);
    pub const ON_SIGNAL: Rgb = Rgb::hex(0x07090d);
    /// Second state (You have control) and the flight path.
    pub const ICE: Rgb = Rgb::hex(0xa8d8ff);
    pub const ON_ICE: Rgb = Rgb::hex(0x07090d);
    /// Permanent actions only, always with a word.
    pub const DANGER: Rgb = Rgb::hex(0xff6b4a);
    pub const ON_DANGER: Rgb = Rgb::hex(0x07090d);
}

/// Sizes in logical pixels.
pub mod size {
    pub const SPACE_1: f32 = 4.0;
    pub const SPACE_2: f32 = 8.0;
    pub const SPACE_3: f32 = 12.0;
    pub const SPACE_4: f32 = 16.0;
    pub const SPACE_5: f32 = 24.0;
    pub const SPACE_6: f32 = 32.0;
    pub const SPACE_7: f32 = 40.0;
    pub const RADIUS_SM: f32 = 6.0;
    pub const RADIUS_MD: f32 = 10.0;
    pub const RADIUS_LG: f32 = 18.0;
    pub const STROKE_BRACKET: f32 = 4.0;
    pub const BRACKET_ARM: f32 = 28.0;
    pub const CONTROL_HEIGHT: f32 = 40.0;
    pub const COMMAND_HEIGHT: f32 = 56.0;
}

/// The handover calls, word for word.
pub mod calls {
    pub const AGENT: &str = "Wingmode has control";
    pub const YOU: &str = "You have control";
    pub const HOLD: &str = "Holding · your OK";
}

pub mod fonts {
    /// Display: uppercase headings.
    pub const DISPLAY_EXTRABOLD: &[u8] = include_bytes!("../fonts/ArchivoExpanded-ExtraBold.ttf");
    pub const DISPLAY_SEMIBOLD: &[u8] = include_bytes!("../fonts/ArchivoExpanded-SemiBold.ttf");
    /// Text.
    pub const SANS_REGULAR: &[u8] = include_bytes!("../fonts/Archivo-Regular.ttf");
    pub const SANS_SEMIBOLD: &[u8] = include_bytes!("../fonts/Archivo-SemiBold.ttf");
    /// Readouts and HUD captions.
    pub const MONO_REGULAR: &[u8] = include_bytes!("../fonts/GeistMono-Regular.ttf");
    pub const MONO_SEMIBOLD: &[u8] = include_bytes!("../fonts/GeistMono-SemiBold.ttf");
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
            fonts::DISPLAY_SEMIBOLD,
            fonts::SANS_REGULAR,
            fonts::SANS_SEMIBOLD,
            fonts::MONO_REGULAR,
            fonts::MONO_SEMIBOLD,
        ] {
            assert_eq!(&f[..4], &[0, 1, 0, 0], "not a TrueType font");
        }
    }
}
