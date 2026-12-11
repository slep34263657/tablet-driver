/// Zero-allocation parsed tablet report produced by every HID report parser.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParsedReport {
    Tablet {
        x: f32,
        y: f32,
        pressure: u32,
        btn1: bool,
        btn2: bool,
        eraser: bool,
        near_proximity: bool,
        /// Normalized hover height (0 = touching/closest, 63 = max hover), if reported by hardware.
        hover_distance: Option<u8>,
    },
    OutOfRange,
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParserKind {
    Intuos,
    WacomDriverIntuos,
    IntuosV1,
    WacomDriverIntuosV1,
    IntuosV2,
    WacomDriverIntuosV2,
    IntuosV3,
    IntuosPro,
    WacomDriverIntuosPro,
    Bamboo,
    XpPen,
    XpPenGen2,
    XpPenOffsetPressure,
    UcLogic,
    UcLogicV1,
    UcLogicV2,
    Inspiroy,
    Veikk,
    VeikkV1,
    SkipByte,
    GenericTablet,
}

impl ParserKind {
    pub fn from_otd_name(name: &str) -> Self {
        let short = name.rsplit('.').next().unwrap_or(name);
        match short {
            "IntuosReportParser" => Self::Intuos,
            "WacomDriverIntuosReportParser" => Self::WacomDriverIntuos,
            "IntuosV1ReportParser" => Self::IntuosV1,
            "WacomDriverIntuosV1ReportParser" => Self::WacomDriverIntuosV1,
            "IntuosV2ReportParser" => Self::IntuosV2,
            "WacomDriverIntuosV2ReportParser" => Self::WacomDriverIntuosV2,
            "IntuosV3ReportParser" => Self::IntuosV3,
            "IntuosProReportParser" | "Intuos4ReportParser" | "Intuos3ReportParser" => Self::IntuosPro,
            "WacomDriverIntuosProReportParser" | "WacomDriverIntuos4ReportParser" | "WacomDriverIntuos3ReportParser" => Self::WacomDriverIntuosPro,
            "BambooReportParser" | "GraphireReportParser" => Self::Bamboo,
            "XP_PenReportParser" | "XP_PenDeco03ReportParser" | "XP_PenOffsetAuxReportParser" => Self::XpPen,
            "XP_PenGen2ReportParser" => Self::XpPenGen2,
            "XP_PenOffsetPressureReportParser" => Self::XpPenOffsetPressure,
            "UCLogicReportParser" | "UCLogicTiltReportParser" | "UCLogicV0ReportParser" | "HuionTiltReportParser" | "GianoReportParser" => Self::UcLogic,
            "UCLogicV1ReportParser" => Self::UcLogicV1,
            "UCLogicV2ReportParser" => Self::UcLogicV2,
            "InspiroyReportParser" => Self::Inspiroy,
            "VeikkReportParser" | "VeikkTiltReportParser" | "VeikkA15ReportParser" => Self::Veikk,
            "VeikkV1ReportParser" => Self::VeikkV1,
            "SkipByteTabletReportParser" => Self::SkipByte,
            _ => Self::GenericTablet,
        }
    }

    #[inline(always)]
    pub fn parse(self, report: &[u8]) -> ParsedReport {
        match self {
            Self::Intuos => parse_intuos(report),
            Self::WacomDriverIntuos => {
                if report.len() > 1 {
                    parse_intuos(&report[1..])
                } else {
                    ParsedReport::Ignore
                }
            }
            Self::IntuosV1 => parse_intuos_v1(report),
            Self::WacomDriverIntuosV1 => {
                if report.len() > 1 {
                    parse_intuos_v1(&report[1..])
                } else {
                    ParsedReport::Ignore
                }
            }
            Self::IntuosV2 => parse_intuos_v2(report),
            Self::WacomDriverIntuosV2 => {
                if report.len() > 1 {
                    parse_intuos_v2(&report[1..])
                } else {
                    ParsedReport::Ignore
                }
            }
            Self::IntuosV3 => parse_intuos_v3(report),
            Self::IntuosPro => parse_intuos_pro(report),
            Self::WacomDriverIntuosPro => {
                if report.len() > 1 {
                    parse_intuos_pro(&report[1..])
                } else {
                    ParsedReport::Ignore
                }
            }
            Self::Bamboo => parse_bamboo(report),
            Self::XpPen => parse_xp_pen(report),
            Self::XpPenGen2 => parse_xp_pen_gen2(report),
            Self::XpPenOffsetPressure => parse_xp_pen_offset_pressure(report),
            Self::UcLogic => parse_uclogic(report),
            Self::UcLogicV1 => parse_uclogic_v1(report),
            Self::UcLogicV2 => parse_uclogic_v2(report),
            Self::Inspiroy => parse_inspiroy(report),
            Self::Veikk => parse_veikk(report),
            Self::VeikkV1 => parse_veikk_v1(report),
            Self::SkipByte => {
                if report.len() > 1 {
                    parse_generic_tablet(&report[1..])
                } else {
                    ParsedReport::Ignore
                }
            }
            Self::GenericTablet => parse_generic_tablet(report),
        }
    }
}

#[inline(always)]
fn bit(b: u8, idx: u8) -> bool {
    (b & (1 << idx)) != 0
}

#[inline(always)]
fn read_u16_le(r: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([r[off], r[off + 1]])
}

#[inline(always)]
fn read_u16_be(r: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([r[off], r[off + 1]])
}

/// Wacom CTL-472 / CTL-480 / CTH-480 / CTL-672 (`IntuosReportParser`).
#[inline(always)]
fn parse_intuos(r: &[u8]) -> ParsedReport {
    if r.len() < 9 || r[0] != 0x02 {
        return ParsedReport::Ignore;
    }
    if bit(r[1], 6) {
        ParsedReport::Tablet {
            x: read_u16_le(r, 2) as f32,
            y: read_u16_le(r, 4) as f32,
            pressure: read_u16_le(r, 6) as u32,
            btn1: bit(r[1], 1),
            btn2: bit(r[1], 2),
            eraser: bit(r[1], 3),
            near_proximity: bit(r[1], 7),
            hover_distance: Some(63u8.saturating_sub(r[8].min(63))),
        }
    } else if r[1] == 0x80 {
        ParsedReport::OutOfRange
    } else {
        ParsedReport::Ignore
    }
}

/// Wacom Intuos V1 (PTK/PTH/CTH-460/660/etc.).
#[inline(always)]
fn parse_intuos_v1(r: &[u8]) -> ParsedReport {
    if r.len() < 9 || (r[0] != 0x02 && r[0] != 0x10) {
        return ParsedReport::Ignore;
    }
    if r[0] == 0x10 && r[1] == 0x20 {
        return ParsedReport::Ignore;
    }
    if r[1] == 0x80 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 5) {
        let x = ((r[2] as u32) << 9) | ((r[3] as u32) << 1) | (((r[9.min(r.len() - 1)] as u32) >> 1) & 1);
        let y = ((r[4] as u32) << 9) | ((r[5] as u32) << 1) | ((r[9.min(r.len() - 1)] as u32) & 1);
        let pressure = ((r[6] as u32) << 3) | ((r[7] as u32) >> 5);
        ParsedReport::Tablet {
            x: x as f32,
            y: y as f32,
            pressure,
            btn1: bit(r[1], 1),
            btn2: bit(r[1], 2),
            eraser: false,
            near_proximity: bit(r[1], 6),
            hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

/// Wacom Intuos V2 (CTL-490 / CTL-4100 / CTL-6100).
#[inline(always)]
fn parse_intuos_v2(r: &[u8]) -> ParsedReport {
    if r.len() < 10 || (r[0] != 0x02 && r[0] != 0x10) {
        return ParsedReport::Ignore;
    }
    if r[1] == 0x80 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 5) {
        let x = ((r[2] as u32) << 16) | ((r[3] as u32) << 8) | (r[4] as u32);
        let y = ((r[5] as u32) << 16) | ((r[6] as u32) << 8) | (r[7] as u32);
        let pressure = read_u16_le(r, 8) as u32;
        ParsedReport::Tablet {
            x: x as f32,
            y: y as f32,
            pressure,
            btn1: bit(r[1], 1),
            btn2: bit(r[1], 2),
            eraser: bit(r[1], 3),
            near_proximity: bit(r[1], 6),
            hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

/// Wacom Intuos V3 (PTH-460/660/860 etc.).
#[inline(always)]
fn parse_intuos_v3(r: &[u8]) -> ParsedReport {
    if r.len() < 10 || (r[0] != 0x02 && r[0] != 0x10) {
        return ParsedReport::Ignore;
    }
    if r[1] == 0x80 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 5) {
        let x = (r[2] as u32) | ((r[3] as u32) << 8) | ((r[4] as u32) << 16);
        let y = (r[5] as u32) | ((r[6] as u32) << 8) | ((r[7] as u32) << 16);
        let pressure = read_u16_le(r, 8) as u32;
        ParsedReport::Tablet {
            x: x as f32,
            y: y as f32,
            pressure,
            btn1: bit(r[1], 1),
            btn2: bit(r[1], 2),
            eraser: bit(r[1], 3),
            near_proximity: bit(r[1], 6),
            hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

/// Wacom Intuos Pro / Intuos 4 / Intuos 3 (big-endian 16-bit + low bit).
#[inline(always)]
fn parse_intuos_pro(r: &[u8]) -> ParsedReport {
    if r.len() < 9 || (r[0] != 0x02 && r[0] != 0x10) {
        return ParsedReport::Ignore;
    }
    if r[1] == 0x80 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 5) {
        let x = ((read_u16_be(r, 2) as u32) << 1) | ((r[9.min(r.len() - 1)] as u32 >> 1) & 1);
        let y = ((read_u16_be(r, 4) as u32) << 1) | (r[9.min(r.len() - 1)] as u32 & 1);
        let pressure = ((r[6] as u32) << 3) | ((r[7] as u32) >> 5);
        ParsedReport::Tablet {
            x: x as f32,
            y: y as f32,
            pressure,
            btn1: bit(r[1], 1),
            btn2: bit(r[1], 2),
            eraser: false,
            near_proximity: bit(r[1], 6),
            hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

/// Wacom Bamboo / Graphire.
#[inline(always)]
fn parse_bamboo(r: &[u8]) -> ParsedReport {
    if r.len() < 8 || r[0] != 0x02 {
        return ParsedReport::Ignore;
    }
    if r[1] == 0x80 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 5) {
        ParsedReport::Tablet {
            x: read_u16_le(r, 2) as f32,
            y: read_u16_le(r, 4) as f32,
            pressure: read_u16_le(r, 6) as u32,
            btn1: bit(r[1], 1),
            btn2: bit(r[1], 2),
            eraser: bit(r[1], 3),
            near_proximity: bit(r[1], 7),
        hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

/// XP-Pen standard (Star G640, G430S, Deco 01, etc.).
#[inline(always)]
fn parse_xp_pen(r: &[u8]) -> ParsedReport {
    if r.len() < 8 {
        return ParsedReport::Ignore;
    }
    if r[1] == 0xC0 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 4) && !bit(r[1], 6) {
        // Aux report
        return ParsedReport::Ignore;
    }
    if (r[1] & 0xF0) == 0xA0 || bit(r[1], 7) {
        ParsedReport::Tablet {
            x: read_u16_le(r, 2) as f32,
            y: read_u16_le(r, 4) as f32,
            pressure: read_u16_le(r, 6) as u32,
            btn1: bit(r[1], 1),
            btn2: bit(r[1], 2),
            eraser: bit(r[1], 3),
            near_proximity: true,
            hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

/// XP-Pen Gen2 (Deco L/LW, Artist Pro Gen 2, etc.).
#[inline(always)]
fn parse_xp_pen_gen2(r: &[u8]) -> ParsedReport {
    if r.len() < 10 {
        return ParsedReport::Ignore;
    }
    match r[1] {
        0xC0 => ParsedReport::OutOfRange,
        0xB4 | 0xF2 | 0xF8 | 0xF0 => ParsedReport::Ignore,
        b if (b & 0xF0) == 0xA0 => {
            let x = (r[2] as u32) | ((r[3] as u32) << 8) | ((r[4] as u32) << 16);
            let y = (r[5] as u32) | ((r[6] as u32) << 8) | ((r[7] as u32) << 16);
            let pressure = read_u16_le(r, 8) as u32;
            ParsedReport::Tablet {
                x: x as f32,
                y: y as f32,
                pressure,
                btn1: bit(r[1], 1),
                btn2: bit(r[1], 2),
                eraser: bit(r[1], 3),
                near_proximity: true,
            hover_distance: None,
            }
        }
        _ => ParsedReport::Ignore,
    }
}

#[inline(always)]
fn parse_xp_pen_offset_pressure(r: &[u8]) -> ParsedReport {
    if r.len() < 9 {
        return ParsedReport::Ignore;
    }
    if r[1] == 0xC0 {
        return ParsedReport::OutOfRange;
    }
    if (r[1] & 0xF0) == 0xA0 {
        ParsedReport::Tablet {
            x: read_u16_le(r, 2) as f32,
            y: read_u16_le(r, 4) as f32,
            pressure: read_u16_le(r, 7) as u32,
            btn1: bit(r[1], 1),
            btn2: bit(r[1], 2),
            eraser: bit(r[1], 3),
            near_proximity: true,
            hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

/// UC-Logic / Huion / Gaomon standard.
#[inline(always)]
fn parse_uclogic(r: &[u8]) -> ParsedReport {
    if r.len() < 8 {
        return ParsedReport::Ignore;
    }
    if r[1] == 0xC0 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 6) {
        return ParsedReport::Ignore; // Aux report
    }
    let mut x = read_u16_le(r, 2) as u32;
    let mut y = read_u16_le(r, 4) as u32;
    let pressure = read_u16_le(r, 6) as u32;
    if r.len() >= 10 {
        x |= (r[8] as u32) << 16;
        y |= (r[9] as u32) << 16;
    }
    ParsedReport::Tablet {
        x: x as f32,
        y: y as f32,
        pressure,
        btn1: bit(r[1], 1),
        btn2: bit(r[1], 2),
        eraser: false,
        near_proximity: bit(r[1], 7),
        hover_distance: None,
    }
}

#[inline(always)]
fn parse_uclogic_v1(r: &[u8]) -> ParsedReport {
    if r.len() < 8 {
        return ParsedReport::Ignore;
    }
    if r[1] == 0xC0 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 6) {
        return ParsedReport::Ignore;
    }
    let x = read_u16_le(r, 2) as u32;
    let y = read_u16_le(r, 4) as u32;
    let pressure = read_u16_le(r, 6) as u32;
    ParsedReport::Tablet {
        x: x as f32,
        y: y as f32,
        pressure,
        btn1: bit(r[1], 1),
        btn2: bit(r[1], 2),
        eraser: false,
        near_proximity: bit(r[1], 7),
        hover_distance: None,
    }
}

#[inline(always)]
fn parse_uclogic_v2(r: &[u8]) -> ParsedReport {
    if r.len() < 10 {
        return ParsedReport::Ignore;
    }
    if r[1] == 0xC0 || r[1] == 0x00 {
        return ParsedReport::OutOfRange;
    }
    if bit(r[1], 6) {
        return ParsedReport::Ignore;
    }
    let x = (read_u16_le(r, 2) as u32) | ((r[8] as u32) << 16);
    let y = (read_u16_le(r, 4) as u32) | ((r[9] as u32) << 16);
    let pressure = read_u16_le(r, 6) as u32;
    ParsedReport::Tablet {
        x: x as f32,
        y: y as f32,
        pressure,
        btn1: bit(r[1], 1),
        btn2: bit(r[1], 2),
        eraser: false,
        near_proximity: bit(r[1], 7),
        hover_distance: None,
    }
}

#[inline(always)]
fn parse_inspiroy(r: &[u8]) -> ParsedReport {
    if r.len() < 10 {
        return ParsedReport::Ignore;
    }
    match r[1] {
        0x00 => ParsedReport::OutOfRange,
        0xE0 | 0xE3 | 0xF1 => ParsedReport::Ignore,
        b if bit(b, 7) => {
            let x = (read_u16_le(r, 2) as u32) | ((r[8] as u32) << 16);
            let y = (read_u16_le(r, 4) as u32) | ((r[9] as u32) << 16);
            let pressure = read_u16_le(r, 6) as u32;
            ParsedReport::Tablet {
                x: x as f32,
                y: y as f32,
                pressure,
                btn1: bit(r[1], 1),
                btn2: bit(r[1], 2),
                eraser: false,
                near_proximity: true,
            hover_distance: None,
            }
        }
        _ => ParsedReport::Ignore,
    }
}

#[inline(always)]
fn parse_veikk(r: &[u8]) -> ParsedReport {
    if r.len() < 9 || r[1] == 0x43 {
        return ParsedReport::Ignore;
    }
    if bit(r[2], 5) {
        let x = read_u16_le(r, 3) as f32;
        let y = read_u16_le(r, 5) as f32;
        let pressure = read_u16_le(r, 7) as u32;
        ParsedReport::Tablet {
            x,
            y,
            pressure,
            btn1: bit(r[2], 1),
            btn2: bit(r[2], 2),
            eraser: false,
            near_proximity: true,
            hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

#[inline(always)]
fn parse_veikk_v1(r: &[u8]) -> ParsedReport {
    if r.len() < 10 || r[1] == 0x43 {
        return ParsedReport::Ignore;
    }
    if bit(r[2], 5) {
        let x = (r[3] as u32) | ((r[4] as u32) << 8) | ((r[5] as u32) << 16);
        let y = (r[6] as u32) | ((r[7] as u32) << 8) | ((r[8] as u32) << 16);
        let pressure = if r.len() >= 11 {
            read_u16_le(r, 9) as u32
        } else {
            r[9] as u32
        };
        ParsedReport::Tablet {
            x: x as f32,
            y: y as f32,
            pressure,
            btn1: bit(r[2], 1),
            btn2: bit(r[2], 2),
            eraser: false,
            near_proximity: true,
            hover_distance: None,
        }
    } else {
        ParsedReport::Ignore
    }
}

/// Generic OTD `TabletReportParser`.
#[inline(always)]
fn parse_generic_tablet(r: &[u8]) -> ParsedReport {
    if r.len() < 8 {
        return ParsedReport::Ignore;
    }
    ParsedReport::Tablet {
        x: read_u16_le(r, 2) as f32,
        y: read_u16_le(r, 4) as f32,
        pressure: read_u16_le(r, 6) as u32,
        btn1: bit(r[1], 1),
        btn2: bit(r[1], 2),
        eraser: false,
        near_proximity: bit(r[1], 7) || bit(r[1], 6) || bit(r[1], 5),
        hover_distance: None,
    }
}
