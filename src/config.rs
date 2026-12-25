use crate::input::{get_virtual_desktop, MonitorInfo};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    PureBlack,
    DarkGrey,
    Light,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::PureBlack
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccentPreset {
    None,
    Mint,
    Sky,
    Rose,
    Amber,
    Lavender,
}

impl Default for AccentPreset {
    fn default() -> Self {
        Self::None
    }
}

impl AccentPreset {
    pub const ALL: [AccentPreset; 6] = [
        AccentPreset::None,
        AccentPreset::Mint,
        AccentPreset::Sky,
        AccentPreset::Rose,
        AccentPreset::Amber,
        AccentPreset::Lavender,
    ];

    pub fn color_name(self) -> &'static str {
        match self {
            AccentPreset::None => "white",
            AccentPreset::Mint => "green",
            AccentPreset::Sky => "blue",
            AccentPreset::Rose => "pink",
            AccentPreset::Amber => "orange",
            AccentPreset::Lavender => "purple",
        }
    }

    /// Returns RGB hex value for this accent, or None when monochrome.
    pub fn rgb(self) -> Option<(u8, u8, u8)> {
        match self {
            AccentPreset::None => None,
            AccentPreset::Mint => Some((0x5e, 0xd4, 0xa5)),
            AccentPreset::Sky => Some((0x60, 0xa5, 0xfa)),
            AccentPreset::Rose => Some((0xf4, 0x72, 0xb6)),
            AccentPreset::Amber => Some((0xf5, 0x9e, 0x0b)),
            AccentPreset::Lavender => Some((0xa7, 0x8b, 0xfa)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AreaRect {
    /// Width in mm (for tablet) or px (for display).
    pub width: f32,
    /// Height in mm (for tablet) or px (for display).
    pub height: f32,
    /// Center X in mm (for tablet) or px (for display).
    pub x: f32,
    /// Center Y in mm (for tablet) or px (for display).
    pub y: f32,
    /// Rotation in degrees (-180..180).
    pub rotation: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginEntryConfig {
    pub type_name: String,
    pub enabled: bool,
    pub properties: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AreaPreset {
    pub name: String,
    pub tablet_area: AreaRect,
    #[serde(default)]
    pub display_area: Option<AreaRect>,
    pub lock_aspect_ratio: bool,
    pub monitor_index: i32,
    #[serde(default)]
    pub mirror_x: bool,
    #[serde(default)]
    pub mirror_y: bool,
    #[serde(default)]
    pub monitor_rotation: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SafeZoneConfig {
    pub enabled: bool,
    pub margin_left_mm: f32,
    pub margin_right_mm: f32,
    pub margin_top_mm: f32,
    pub margin_bottom_mm: f32,
    /// Optional in-game drop alert while playing (~0.00002 ms / 20 ns cost; tray balloon never steals focus).
    pub area_drop_alert: bool,
    /// Persisted 48x30 surface quality map: 0 = untested, 1..=100 = quality score (100 = perfect, 1 = worst).
    pub saved_quality_grid: Vec<u8>,
}

impl Default for SafeZoneConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            margin_left_mm: 0.0,
            margin_right_mm: 0.0,
            margin_top_mm: 0.0,
            margin_bottom_mm: 0.0,
            area_drop_alert: false,
            saved_quality_grid: Vec::new(),
        }
    }
}

impl SafeZoneConfig {
    pub fn has_margins(&self) -> bool {
        self.margin_left_mm > 0.0
            || self.margin_right_mm > 0.0
            || self.margin_top_mm > 0.0
            || self.margin_bottom_mm > 0.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NativeAntiChatterConfig {
    pub enabled: bool,
    /// Minimum cutoff frequency in Hz (lower = stronger chatter removal, higher = less delay).
    pub min_cutoff: f32,
    /// Speed coefficient (higher = opens up faster during jumps for ~0ms aim lag).
    pub beta: f32,
    pub show_preview: bool,
}

impl Default for NativeAntiChatterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            min_cutoff: 35.0,
            beta: 1.5,
            show_preview: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NativeResamplerConfig {
    pub enabled: bool,
    /// Target output rate in Hz. 0 = Auto (matches main/active monitor refresh rate).
    pub target_hz: u32,
    /// Extra USB jitter safety buffer in ms (0.0..6.0, default 0.5 ms).
    pub extra_buffer_ms: f32,
    /// Clamped hybrid prediction ratio (0.0 = pure smooth, up to 0.5 = cuts up to 50% of 1-packet delay).
    pub prediction: f32,
    /// Auto-bypass at +0.00 ms when tablet live Hz >= target Hz (e.g. 1000Hz tablet on 240Hz monitor).
    pub auto_bypass: bool,
}

impl Default for NativeResamplerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            target_hz: 0,
            extra_buffer_ms: 0.5,
            prediction: 0.0,
            auto_bypass: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SpikeGuardConfig {
    pub enabled: bool,
    /// Ignore the first N unstable packets when pen enters hover proximity (0..4).
    pub entry_skip: u8,
    /// Reject impossible single-packet jumps larger than this distance in mm (10..120).
    pub max_jump_mm: f32,
}

impl Default for SpikeGuardConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            entry_skip: 2,
            max_jump_mm: 35.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DropRescueConfig {
    pub enabled: bool,
    /// Inject a single damped micro-step only if a packet is late beyond this threshold in ms (1.2..4.0).
    pub trigger_ms: f32,
}

impl Default for DropRescueConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            trigger_ms: 1.6,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RadialFollowConfig {
    pub enabled: bool,
    /// Inner deadzone radius in mm (0.0..5.0).
    pub inner_radius_mm: f32,
    /// Outer smooth follow radius in mm (0.5..15.0).
    pub outer_radius_mm: f32,
    /// Smoothing strength in the outer ring (0.05..1.0; higher = snappier, lower = smoother).
    pub smoothing: f32,
}

impl Default for RadialFollowConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            inner_radius_mm: 0.3,
            outer_radius_mm: 2.5,
            smoothing: 0.45,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    /// Installed from Browse -> slep plugins (false by default so it doesn't clutter Installed).
    pub installed: bool,
    pub enabled: bool,
    pub port: u16,
    pub active_area_only: bool,
    pub show_pressure: bool,
    pub cursor_color: String,
    pub trail_color: String,
    pub bg_color: String,
    pub bg_opacity: u8,
    pub border_color: String,
    pub border_opacity: u8,
    pub border_width: f32,
    pub trail_length_ms: u32,
    pub trail_width: f32,
    pub trail_smooth: bool,
    pub corners_rounded: bool,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            installed: true,
            enabled: false,
            port: 5139,
            active_area_only: true,
            show_pressure: false,
            cursor_color: "#ffffff".to_string(),
            trail_color: "#ffffff".to_string(),
            bg_color: "#000000".to_string(),
            bg_opacity: 204,
            border_color: "#ffffff".to_string(),
            border_opacity: 255,
            border_width: 1.5,
            trail_length_ms: 200,
            trail_width: 2.0,
            trail_smooth: false,
            corners_rounded: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UserConfig {
    pub tablet_area: AreaRect,
    pub display_area: AreaRect,
    /// Index of target monitor (-1 = full virtual desktop, 0+ = specific monitor).
    pub monitor_index: i32,
    pub lock_aspect_ratio: bool,
    /// Pressure threshold (0.0..1.0) to trigger left click. 0.01 = light touch, 1.01 = disabled.
    pub tip_threshold: f32,
    pub enable_tip_click: bool,
    pub disable_pen_buttons: bool,
    pub hide_non_main_monitors: bool,
    pub flip_tablet_preview: bool,
    pub flip_display_with_area: bool,
    pub mirror_x: bool,
    pub mirror_y: bool,
    pub grid_snap: bool,
    pub area_locked: bool,
    pub round_display_values: bool,
    pub show_area_dimensions: bool,
    pub show_aspect_ratio: bool,
    pub osu_playfield_monitor: Option<usize>,
    pub close_to_tray: bool,
    pub run_at_startup: bool,
    pub auto_check_updates: bool,
    #[serde(default = "default_ui_zoom")]
    pub ui_zoom: f32,
    pub theme_mode: ThemeMode,
    pub accent: AccentPreset,
    /// When Some("#rrggbb"), overrides `accent` preset with a custom user swatch.
    pub custom_accent: Option<String>,
    /// Up to 5 saved custom hex colors ("#rrggbb").
    pub custom_accents: Vec<String>,
    pub presets: Vec<AreaPreset>,
    pub plugin_repos: Vec<String>,
    pub anti_chatter: NativeAntiChatterConfig,
    pub resampler: NativeResamplerConfig,
    pub spike_guard: SpikeGuardConfig,
    pub drop_rescue: DropRescueConfig,
    pub radial_follow: RadialFollowConfig,
    pub overlay: OverlayConfig,
    pub safe_zone: SafeZoneConfig,
    pub plugins: Vec<PluginEntryConfig>,
    pub hidden_plugins: Vec<String>,
}

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            // Default area for Wacom CTL-472 (152x95mm): 80x45mm centered
            tablet_area: AreaRect {
                width: 80.0,
                height: 45.0,
                x: 76.0,
                y: 47.5,
                rotation: 0.0,
            },
            display_area: AreaRect {
                width: 1920.0,
                height: 1080.0,
                x: 960.0,
                y: 540.0,
                rotation: 0.0,
            },
            monitor_index: 0,
            lock_aspect_ratio: true,
            tip_threshold: 0.01,
            enable_tip_click: true,
            disable_pen_buttons: true,
            hide_non_main_monitors: false,
            flip_tablet_preview: false,
            flip_display_with_area: false,
            mirror_x: false,
            mirror_y: false,
            grid_snap: false,
            area_locked: false,
            round_display_values: false,
            show_area_dimensions: true,
            show_aspect_ratio: true,
            osu_playfield_monitor: None,
            close_to_tray: true,
            run_at_startup: false,
            auto_check_updates: true,
            ui_zoom: 1.0,
            theme_mode: ThemeMode::PureBlack,
            accent: AccentPreset::None,
            custom_accent: None,
            custom_accents: Vec::new(),
            presets: Vec::new(),
            plugin_repos: vec![
                "OpenTabletDriver/Plugin-Repository".to_string(),
            ],
            anti_chatter: NativeAntiChatterConfig::default(),
            resampler: NativeResamplerConfig::default(),
            spike_guard: SpikeGuardConfig::default(),
            drop_rescue: DropRescueConfig::default(),
            radial_follow: RadialFollowConfig::default(),
            overlay: OverlayConfig::default(),
            safe_zone: SafeZoneConfig::default(),
            plugins: Vec::new(),
            hidden_plugins: Vec::new(),
        }
    }
}

impl UserConfig {
    /// Returns a simple lowercase color name ("pink", "green", "blue", "white", etc.) for the selected color.
    pub fn active_color_name(&self) -> &'static str {
        if let Some(hex) = self.custom_accent.as_deref() {
            if let Some((r, g, b)) = parse_hex_rgb_simple(hex) {
                return simple_color_name_from_rgb(r, g, b);
            }
        }
        self.accent.color_name()
    }

    pub fn config_path() -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let candidate = dir.join("settings.json");
                if candidate.exists() || fs::OpenOptions::new().write(true).create(true).open(&candidate).is_ok() {
                    return candidate;
                }
            }
        }
        PathBuf::from("settings.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let mut cfg: Self = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        };
        // Tablet Overlay is built-in (hideable via right-click in Plugins)
        cfg.overlay.installed = true;
        // Ensure the official OTD repository is always present and strip deprecated personal repo
        cfg.plugin_repos
            .retain(|r| !r.to_ascii_lowercase().contains("slep34263657/tablet-plugins"));
        let has_otd = cfg
            .plugin_repos
            .iter()
            .any(|r| r.to_ascii_lowercase().contains("opentabletdriver/plugin-repository"));
        if !has_otd {
            cfg.plugin_repos
                .insert(0, "OpenTabletDriver/Plugin-Repository".to_string());
        }
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, &json).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &path).or_else(|_| fs::write(&path, &json)).map_err(|e| e.to_string())
    }

    pub fn default_otd_settings_path() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("OpenTabletDriver").join("settings.json"))
    }

    pub fn import_from_otd(
        &mut self,
        preferred_tablet: Option<&str>,
        monitors: &[MonitorInfo],
    ) -> Result<String, String> {
        let path = Self::default_otd_settings_path()
            .ok_or_else(|| "LOCALAPPDATA not set".to_string())?;
        self.import_from_otd_path(&path, preferred_tablet, monitors)
    }

    pub fn import_from_otd_path(
        &mut self,
        path: &Path,
        preferred_tablet: Option<&str>,
        monitors: &[MonitorInfo],
    ) -> Result<String, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("Could not read OTD settings: {e}"))?;
        let otd: OtdSettings =
            serde_json::from_str(&text).map_err(|e| format!("Invalid OTD settings JSON: {e}"))?;

        let profile = preferred_tablet
            .and_then(|name| {
                otd.profiles.iter().find(|p| {
                    p.tablet.eq_ignore_ascii_case(name)
                        && p.absolute_mode_settings
                            .as_ref()
                            .and_then(|a| a.tablet.as_ref())
                            .is_some()
                })
            })
            .or_else(|| {
                otd.profiles.iter().find(|p| {
                    p.absolute_mode_settings
                        .as_ref()
                        .and_then(|a| a.tablet.as_ref())
                        .is_some()
                })
            })
            .ok_or_else(|| "No tablet profile with absolute area found in OTD settings".to_string())?;

        let abs = profile
            .absolute_mode_settings
            .as_ref()
            .ok_or_else(|| "Missing AbsoluteModeSettings".to_string())?;
        let tab = abs
            .tablet
            .as_ref()
            .ok_or_else(|| "Missing Tablet area".to_string())?;

        self.tablet_area = AreaRect {
            width: tab.width.max(1.0),
            height: tab.height.max(1.0),
            x: tab.x,
            y: tab.y,
            rotation: tab.rotation,
        };
        if let Some(lock) = abs.lock_aspect_ratio {
            self.lock_aspect_ratio = lock;
        }

        // Match OTD Display center (stored relative to virtual desktop top-left) to a Windows monitor.
        if let Some(disp) = &abs.display {
            self.display_area = AreaRect {
                width: disp.width.max(1.0),
                height: disp.height.max(1.0),
                x: disp.x,
                y: disp.y,
                rotation: disp.rotation,
            };
            let vd = get_virtual_desktop();
            let abs_cx = vd.left as f32 + disp.x;
            let abs_cy = vd.top as f32 + disp.y;
            if let Some((idx, _)) = monitors.iter().enumerate().find(|(_, m)| {
                abs_cx >= m.left as f32
                    && abs_cx <= (m.left + m.width) as f32
                    && abs_cy >= m.top as f32
                    && abs_cy <= (m.top + m.height) as f32
            }) {
                self.monitor_index = idx as i32;
            }
        }

        Ok(profile.tablet.clone())
    }
}

#[derive(Debug, Deserialize)]
struct OtdSettings {
    #[serde(rename = "Profiles", default)]
    profiles: Vec<OtdProfile>,
}

#[derive(Debug, Deserialize)]
struct OtdProfile {
    #[serde(rename = "Tablet", default)]
    tablet: String,
    #[serde(rename = "AbsoluteModeSettings")]
    absolute_mode_settings: Option<OtdAbsoluteModeSettings>,
}

#[derive(Debug, Deserialize)]
struct OtdAbsoluteModeSettings {
    #[serde(rename = "Display")]
    display: Option<OtdArea>,
    #[serde(rename = "Tablet")]
    tablet: Option<OtdArea>,
    #[serde(rename = "LockAspectRatio")]
    lock_aspect_ratio: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct OtdArea {
    #[serde(rename = "Width")]
    width: f32,
    #[serde(rename = "Height")]
    height: f32,
    #[serde(rename = "X")]
    x: f32,
    #[serde(rename = "Y")]
    y: f32,
    #[serde(rename = "Rotation", default)]
    rotation: f32,
}

fn parse_hex_rgb_simple(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some((r, g, b))
}

fn simple_color_name_from_rgb(r: u8, g: u8, b: u8) -> &'static str {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let sat = if max > 0.0 { d / max } else { 0.0 };
    if sat < 0.14 {
        return if max > 0.78 {
            "white"
        } else if max < 0.22 {
            "black"
        } else {
            "grey"
        };
    }
    let mut hue = if d == 0.0 {
        0.0
    } else if max == rf {
        60.0 * (((gf - bf) / d) % 6.0)
    } else if max == gf {
        60.0 * (((bf - rf) / d) + 2.0)
    } else {
        60.0 * (((rf - gf) / d) + 4.0)
    };
    if hue < 0.0 {
        hue += 360.0;
    }
    match hue {
        h if h < 15.0 || h >= 345.0 => "red",
        h if h < 42.0 => "orange",
        h if h < 68.0 => "yellow",
        h if h < 165.0 => "green",
        h if h < 198.0 => "cyan",
        h if h < 255.0 => "blue",
        h if h < 295.0 => "purple",
        _ => "pink",
    }
}

fn default_ui_zoom() -> f32 {
    1.0
}
