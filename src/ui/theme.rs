use crate::config::{AccentPreset, ThemeMode};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub bg: D2D1_COLOR_F,
    pub surface: D2D1_COLOR_F,
    pub surface_subtle: D2D1_COLOR_F,
    pub control_bg: D2D1_COLOR_F,
    pub hover: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub hairline: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_hint: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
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

pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h_slice(s, 0, 2)?, 16).ok()?;
    let g = u8::from_str_radix(&h_slice(s, 2, 4)?, 16).ok()?;
    let b = u8::from_str_radix(&h_slice(s, 4, 6)?, 16).ok()?;
    Some((r, g, b))
}

fn h_slice(s: &str, a: usize, b: usize) -> Option<&str> {
    s.get(a..b)
}

impl Theme {
    pub fn from_config(
        mode: ThemeMode,
        accent_preset: AccentPreset,
        custom_accent: Option<&str>,
    ) -> Self {
        let custom_rgb = custom_accent.and_then(parse_hex_rgb);
        let is_light = mode == ThemeMode::Light;
        let preset_rgb = if is_light {
            match accent_preset {
                AccentPreset::None => None,
                AccentPreset::Mint => Some((0x16, 0xa3, 0x4a)),
                AccentPreset::Sky => Some((0x25, 0x63, 0xeb)),
                AccentPreset::Rose => Some((0xdb, 0x27, 0x77)),
                AccentPreset::Amber => Some((0xd9, 0x77, 0x06)),
                AccentPreset::Lavender => Some((0x7c, 0x3a, 0xed)),
            }
        } else {
            accent_preset.rgb()
        };
        let accent = match custom_rgb.or(preset_rgb) {
            Some((r, g, b)) => rgb(r, g, b),
            None if is_light => rgb(0x18, 0x18, 0x1b),
            None => rgb(0xe8, 0xe8, 0xea),
        };

        match mode {
            ThemeMode::PureBlack => Self {
                bg: rgb(0x00, 0x00, 0x00),
                surface: rgb(0x0a, 0x0a, 0x0c),
                surface_subtle: rgb(0x08, 0x08, 0x0a),
                control_bg: rgb(0x12, 0x12, 0x15),
                hover: rgb(0x1b, 0x1b, 0x1f),
                border: rgb(0x22, 0x22, 0x27),
                hairline: rgb(0x16, 0x16, 0x1a),
                text_primary: rgb(0xec, 0xec, 0xee),
                text_secondary: rgb(0x90, 0x90, 0x96),
                text_hint: rgb(0x56, 0x56, 0x5c),
                accent,
                error: rgb(0xe5, 0x48, 0x4d),
                caption_colorref: 0x000c0a0a,
            },
            ThemeMode::DarkGrey => Self {
                bg: rgb(0x18, 0x18, 0x1a),
                surface: rgb(0x20, 0x20, 0x23),
                surface_subtle: rgb(0x14, 0x14, 0x16),
                control_bg: rgb(0x27, 0x27, 0x2b),
                hover: rgb(0x30, 0x30, 0x35),
                border: rgb(0x34, 0x34, 0x39),
                hairline: rgb(0x26, 0x26, 0x2a),
                text_primary: rgb(0xec, 0xec, 0xee),
                text_secondary: rgb(0x9a, 0x9a, 0xa0),
                text_hint: rgb(0x63, 0x63, 0x68),
                accent,
                error: rgb(0xe5, 0x48, 0x4d),
                caption_colorref: 0x00232020,
            },
            ThemeMode::Light => Self {
                bg: rgb(0xf6, 0xf6, 0xf8),
                surface: rgb(0xff, 0xff, 0xff),
                surface_subtle: rgb(0xfb, 0xfb, 0xfc),
                control_bg: rgb(0xed, 0xed, 0xf1),
                hover: rgb(0xe4, 0xe4, 0xea),
                border: rgb(0xd2, 0xd2, 0xda),
                hairline: rgb(0xe6, 0xe6, 0xec),
                text_primary: rgb(0x14, 0x14, 0x17),
                text_secondary: rgb(0x55, 0x55, 0x60),
                text_hint: rgb(0x8a, 0x8a, 0x96),
                accent,
                error: rgb(0xd9, 0x38, 0x3e),
                caption_colorref: 0x00ffffff,
            },
        }
    }
}
