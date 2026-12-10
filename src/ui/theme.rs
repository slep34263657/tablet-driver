use crate::config::{AccentPreset, ThemeMode};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub bg: D2D1_COLOR_F,
    pub surface: D2D1_COLOR_F,
    pub hover: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_hint: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_fill: D2D1_COLOR_F,
    pub error: D2D1_COLOR_F,
    pub caption_colorref: u32, // 0x00BBGGRR for DWMWA_CAPTION_COLOR
}

const fn rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some((r, g, b))
}

impl Theme {
    pub fn from_config(
        mode: ThemeMode,
        accent_preset: AccentPreset,
        custom_accent: Option<&str>,
    ) -> Self {
        let custom_rgb = custom_accent.and_then(parse_hex_rgb);
        let (accent, accent_fill) = match custom_rgb.or_else(|| accent_preset.rgb()) {
            Some((r, g, b)) => (rgb(r, g, b), rgba(r, g, b, 0.14)),
            None => (rgb(0xe8, 0xe8, 0xea), rgba(0xe8, 0xe8, 0xea, 0.10)),
        };

        match mode {
            ThemeMode::DarkGrey => Self {
                bg: rgb(0x1c, 0x1c, 0x1e),
                surface: rgb(0x24, 0x24, 0x26),
                hover: rgb(0x2c, 0x2c, 0x2f),
                border: rgb(0x36, 0x36, 0x3a),
                text_primary: rgb(0xe8, 0xe8, 0xea),
                text_secondary: rgb(0x98, 0x98, 0x9d),
                text_hint: rgb(0x63, 0x63, 0x66),
                accent,
                accent_fill,
                error: rgb(0xe5, 0x48, 0x4d),
                caption_colorref: 0x001e1c1c,
            },
            ThemeMode::PureBlack => Self {
                bg: rgb(0x00, 0x00, 0x00),
                surface: rgb(0x0b, 0x0b, 0x0d),
                hover: rgb(0x16, 0x16, 0x19),
                border: rgb(0x22, 0x22, 0x26),
                text_primary: rgb(0xe8, 0xe8, 0xea),
                text_secondary: rgb(0x8e, 0x8e, 0x93),
                text_hint: rgb(0x55, 0x55, 0x5a),
                accent,
                accent_fill,
                error: rgb(0xe5, 0x48, 0x4d),
                caption_colorref: 0x00000000,
            },
        }
    }
}
