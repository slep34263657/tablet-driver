use crate::config::UserConfig;
use crate::input::{enumerate_monitors, get_virtual_desktop, MonitorInfo, VirtualDesktop};
use crate::plugin_host::PluginHost;
use parking_lot::{Mutex, RwLock};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

pub const STABILITY_GRID_W: usize = 48;
pub const STABILITY_GRID_H: usize = 30;
pub const STABILITY_GRID_LEN: usize = STABILITY_GRID_W * STABILITY_GRID_H;

#[derive(Debug, Clone)]
pub struct StabilitySnapshot {
    pub intervals_ms: VecDeque<f32>,
    pub total_samples: u64,
    pub drops: u64,
    pub avg_ms: f32,
    pub min_ms: f32,
    pub p99_ms: f32,
    pub cell_samples: Vec<u32>,
    pub cell_drops: Vec<u32>,
    pub cell_sum_ms: Vec<f32>,
    pub saved_quality: Vec<u8>,
}

impl Default for StabilitySnapshot {
    fn default() -> Self {
        Self {
            intervals_ms: VecDeque::new(),
            total_samples: 0,
            drops: 0,
            avg_ms: 0.0,
            min_ms: 0.0,
            p99_ms: 0.0,
            cell_samples: vec![0; STABILITY_GRID_LEN],
            cell_drops: vec![0; STABILITY_GRID_LEN],
            cell_sum_ms: vec![0.0; STABILITY_GRID_LEN],
            saved_quality: vec![0; STABILITY_GRID_LEN],
        }
    }
}

impl StabilitySnapshot {
    pub fn reset(&mut self) {
        self.intervals_ms.clear();
        self.total_samples = 0;
        self.drops = 0;
        self.avg_ms = 0.0;
        self.min_ms = 0.0;
        self.p99_ms = 0.0;
        self.cell_samples.fill(0);
        self.cell_drops.fill(0);
        self.cell_sum_ms.fill(0.0);
    }

    pub fn load_saved(&mut self, grid: &[u8]) {
        if grid.len() == STABILITY_GRID_LEN {
            self.saved_quality.copy_from_slice(grid);
        }
    }

    /// Returns 0 = untested, 1..=100 = quality score (100 = no drops, 1 = heavy drops).
    pub fn cell_quality(&self, idx: usize) -> u8 {
        let s = self.cell_samples[idx];
        if s == 0 {
            return self.saved_quality.get(idx).copied().unwrap_or(0);
        }
        let d = self.cell_drops[idx];
        let drop_rate = d as f32 / s as f32;
        let avg_dt = self.cell_sum_ms[idx] / s as f32;
        let jitter_pen = ((avg_dt - 1.05).max(0.0) * 60.0).min(40.0);
        let drop_pen = (drop_rate * 700.0).min(95.0);
        (100.0 - drop_pen - jitter_pen).clamp(1.0, 100.0) as u8
    }

    pub fn export_quality_grid(&self) -> Vec<u8> {
        (0..STABILITY_GRID_LEN)
            .map(|i| self.cell_quality(i))
            .collect()
    }

    pub fn push(&mut self, dt_ms: f32, norm_x: f32, norm_y: f32) {
        if dt_ms <= 0.05 || dt_ms > 25.0 {
            return;
        }
        if self.intervals_ms.len() >= 180 {
            self.intervals_ms.pop_front();
        }
        self.intervals_ms.push_back(dt_ms);
        self.total_samples += 1;
        let is_drop = dt_ms > 1.8;
        if is_drop {
            self.drops += 1;
        }

        // Update 48x30 2D tablet surface quality heatmap cell
        let gx = ((norm_x.clamp(0.0, 0.9999)) * STABILITY_GRID_W as f32) as usize;
        let gy = ((norm_y.clamp(0.0, 0.9999)) * STABILITY_GRID_H as f32) as usize;
        let idx = gy * STABILITY_GRID_W + gx;
        self.cell_samples[idx] = self.cell_samples[idx].saturating_add(1);
        self.cell_sum_ms[idx] += dt_ms;
        if is_drop {
            self.cell_drops[idx] = self.cell_drops[idx].saturating_add(1);
        }

        if !self.intervals_ms.is_empty() {
            let mut sum = 0.0f32;
            let mut min_v = f32::MAX;
            let mut sorted: Vec<f32> = Vec::with_capacity(self.intervals_ms.len());
            for &v in &self.intervals_ms {
                sum += v;
                if v < min_v {
                    min_v = v;
                }
                sorted.push(v);
            }
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let p99_idx = ((sorted.len() as f32 * 0.99) as usize).min(sorted.len() - 1);
            self.avg_ms = sum / sorted.len() as f32;
            self.min_ms = min_v;
            self.p99_ms = sorted[p99_idx];
        }
    }

    /// Computes bad outer edge margins (left, right, top, bottom in mm) from the 48x30 quality map.
    pub fn compute_safe_margins(&self, width_mm: f32, height_mm: f32) -> (f32, f32, f32, f32) {
        let cell_bad = |gx: usize, gy: usize| -> bool {
            let q = self.cell_quality(gy * STABILITY_GRID_W + gx);
            q > 0 && q < 65
        };
        let col_bad = |gx: usize| -> bool {
            (0..STABILITY_GRID_H).any(|gy| cell_bad(gx, gy))
        };
        let row_bad = |gy: usize| -> bool {
            (0..STABILITY_GRID_W).any(|gx| cell_bad(gx, gy))
        };

        let mut left_cols = 0usize;
        while left_cols < STABILITY_GRID_W / 3 && col_bad(left_cols) {
            left_cols += 1;
        }
        let mut right_cols = 0usize;
        while right_cols < STABILITY_GRID_W / 3 && col_bad(STABILITY_GRID_W - 1 - right_cols) {
            right_cols += 1;
        }
        let mut top_rows = 0usize;
        while top_rows < STABILITY_GRID_H / 3 && row_bad(top_rows) {
            top_rows += 1;
        }
        let mut bot_rows = 0usize;
        while bot_rows < STABILITY_GRID_H / 3 && row_bad(STABILITY_GRID_H - 1 - bot_rows) {
            bot_rows += 1;
        }

        let cw = width_mm / STABILITY_GRID_W as f32;
        let ch = height_mm / STABILITY_GRID_H as f32;
        (
            (left_cols as f32 * cw * 10.0).round() / 10.0,
            (right_cols as f32 * cw * 10.0).round() / 10.0,
            (top_rows as f32 * ch * 10.0).round() / 10.0,
            (bot_rows as f32 * ch * 10.0).round() / 10.0,
        )
    }
}

#[derive(Debug, Clone)]
pub struct ConnectedTabletInfo {
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    pub width_mm: f32,
    pub height_mm: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub max_pressure: u32,
}

/// Compact Copy snapshot used on the 1000Hz HID thread with zero locking.
#[derive(Debug, Clone, Copy)]
pub struct MappingSnapshot {
    pub tablet_area_x: f32,
    pub tablet_area_y: f32,
    pub tablet_area_w: f32,
    pub tablet_area_h: f32,
    pub cos_rot: f32,
    pub sin_rot: f32,
    pub target_left: f32,
    pub target_top: f32,
    pub target_w: f32,
    pub target_h: f32,
    pub vd: VirtualDesktop,
    pub tip_threshold: f32,
    pub enable_tip_click: bool,
    pub disable_pen_buttons: bool,
    pub allow_other_monitors: bool,
    pub ac_enabled: bool,
    pub ac_min_cutoff: f32,
    pub ac_beta: f32,
    pub rs_enabled: bool,
    pub rs_target_hz: u32,
    pub rs_extra_buffer_ms: f32,
    pub rs_prediction: f32,
    pub rs_auto_bypass: bool,
    pub area_drop_alert: bool,
}

impl MappingSnapshot {
    pub fn from_config(cfg: &UserConfig, monitors: &[MonitorInfo]) -> Self {
        let vd = get_virtual_desktop();
        let target_w = cfg.display_area.width.max(1.0);
        let target_h = cfg.display_area.height.max(1.0);
        // display_area.x / y is the center relative to the virtual desktop top-left (same as OTD)
        let target_left = vd.left as f32 + cfg.display_area.x - target_w * 0.5;
        let target_top = vd.top as f32 + cfg.display_area.y - target_h * 0.5;

        let auto_hz = if cfg.monitor_index >= 0 {
            monitors
                .get(cfg.monitor_index as usize)
                .map(|m| m.refresh_hz)
        } else {
            monitors.iter().find(|m| m.is_primary).map(|m| m.refresh_hz)
        }
        .or_else(|| monitors.first().map(|m| m.refresh_hz))
        .unwrap_or(240)
        .clamp(60, 1000);
        let rs_target_hz = if cfg.resampler.target_hz == 0 {
            auto_hz
        } else {
            cfg.resampler.target_hz.clamp(60, 1000)
        };

        let rad = -cfg.tablet_area.rotation.to_radians();
        Self {
            tablet_area_x: cfg.tablet_area.x,
            tablet_area_y: cfg.tablet_area.y,
            tablet_area_w: cfg.tablet_area.width.max(1.0),
            tablet_area_h: cfg.tablet_area.height.max(1.0),
            cos_rot: rad.cos(),
            sin_rot: rad.sin(),
            target_left,
            target_top,
            target_w,
            target_h,
            vd,
            tip_threshold: cfg.tip_threshold.clamp(0.0, 1.0),
            enable_tip_click: cfg.enable_tip_click,
            disable_pen_buttons: cfg.disable_pen_buttons,
            allow_other_monitors: cfg.allow_other_monitors,
            ac_enabled: cfg.anti_chatter.enabled,
            ac_min_cutoff: cfg.anti_chatter.min_cutoff.clamp(1.0, 150.0),
            ac_beta: cfg.anti_chatter.beta.clamp(0.0, 5.0),
            rs_enabled: cfg.resampler.enabled,
            rs_target_hz,
            rs_extra_buffer_ms: cfg.resampler.extra_buffer_ms.clamp(0.0, 6.0),
            rs_prediction: cfg.resampler.prediction.clamp(0.0, 0.5),
            rs_auto_bypass: cfg.resampler.auto_bypass,
            area_drop_alert: cfg.safe_zone.area_drop_alert,
        }
    }

    /// Maps raw tablet coordinates (0..max_x, 0..max_y) to screen pixel coordinates.
    #[inline(always)]
    pub fn map_raw_to_screen(
        &self,
        raw_x: f32,
        raw_y: f32,
        width_mm: f32,
        height_mm: f32,
        max_x: f32,
        max_y: f32,
    ) -> (f32, f32, f32, f32) {
        let mm_x = (raw_x / max_x) * width_mm;
        let mm_y = (raw_y / max_y) * height_mm;

        // Translate relative to tablet area center and rotate
        let dx = mm_x - self.tablet_area_x;
        let dy = mm_y - self.tablet_area_y;
        let rx = dx * self.cos_rot - dy * self.sin_rot;
        let ry = dx * self.sin_rot + dy * self.cos_rot;

        // Normalize to [0, 1] inside active area
        let nx = ((rx / self.tablet_area_w) + 0.5).clamp(0.0, 1.0);
        let ny = ((ry / self.tablet_area_h) + 0.5).clamp(0.0, 1.0);

        let sx = self.target_left + nx * self.target_w;
        let sy = self.target_top + ny * self.target_h;
        (sx, sy, mm_x, mm_y)
    }

    /// Precomputes a division-free affine transform directly from raw tablet counts to [0, 65535] SendInput coordinates.
    pub fn build_fast_transform(
        &self,
        width_mm: f32,
        height_mm: f32,
        max_x: f32,
        max_y: f32,
        max_pressure: u32,
    ) -> FastTransform {
        let sx_mm = width_mm / max_x.max(1.0);
        let sy_mm = height_mm / max_y.max(1.0);
        let inv_w = 1.0 / self.tablet_area_w.max(1.0);
        let inv_h = 1.0 / self.tablet_area_h.max(1.0);
        let inv_vd_w = 65535.0 / (self.vd.width.max(1) as f32);
        let inv_vd_h = 65535.0 / (self.vd.height.max(1) as f32);

        FastTransform {
            a: sx_mm * self.cos_rot * inv_w,
            b: -sy_mm * self.sin_rot * inv_w,
            tx: (-self.tablet_area_x * self.cos_rot + self.tablet_area_y * self.sin_rot) * inv_w + 0.5,
            c: sx_mm * self.sin_rot * inv_h,
            d: sy_mm * self.cos_rot * inv_h,
            ty: (-self.tablet_area_x * self.sin_rot - self.tablet_area_y * self.cos_rot) * inv_h + 0.5,
            abs_scale_x: self.target_w * inv_vd_w,
            abs_scale_y: self.target_h * inv_vd_h,
            abs_off_x: (self.target_left - self.vd.left as f32) * inv_vd_w,
            abs_off_y: (self.target_top - self.vd.top as f32) * inv_vd_h,
            sx_mm,
            sy_mm,
            inv_sx_mm: if sx_mm > 0.0 { 1.0 / sx_mm } else { 1.0 },
            inv_sy_mm: if sy_mm > 0.0 { 1.0 / sy_mm } else { 1.0 },
            tip_threshold_raw: (self.tip_threshold * max_pressure as f32).ceil() as u32,
            enable_tip_click: self.enable_tip_click,
            disable_pen_buttons: self.disable_pen_buttons,
            allow_other_monitors: self.allow_other_monitors,
            ac_enabled: self.ac_enabled,
            ac_min_cutoff: self.ac_min_cutoff,
            ac_beta: self.ac_beta,
            rs_enabled: self.rs_enabled,
            rs_target_hz: self.rs_target_hz,
            rs_extra_buffer_ms: self.rs_extra_buffer_ms,
            rs_prediction: self.rs_prediction,
            rs_auto_bypass: self.rs_auto_bypass,
            area_drop_alert: self.area_drop_alert,
        }
    }
}

/// Division-free precomputed hot-path transform (4 FMAs -> SendInput [0, 65535]).
#[derive(Debug, Clone, Copy)]
pub struct FastTransform {
    a: f32,
    b: f32,
    tx: f32,
    c: f32,
    d: f32,
    ty: f32,
    abs_scale_x: f32,
    abs_scale_y: f32,
    abs_off_x: f32,
    abs_off_y: f32,
    pub sx_mm: f32,
    pub sy_mm: f32,
    pub inv_sx_mm: f32,
    pub inv_sy_mm: f32,
    pub tip_threshold_raw: u32,
    pub enable_tip_click: bool,
    pub disable_pen_buttons: bool,
    pub allow_other_monitors: bool,
    pub ac_enabled: bool,
    pub ac_min_cutoff: f32,
    pub ac_beta: f32,
    pub rs_enabled: bool,
    pub rs_target_hz: u32,
    pub rs_extra_buffer_ms: f32,
    pub rs_prediction: f32,
    pub rs_auto_bypass: bool,
    pub area_drop_alert: bool,
}

impl FastTransform {
    #[inline(always)]
    pub fn raw_to_abs(&self, raw_x: f32, raw_y: f32) -> (i32, i32, bool) {
        let raw_nx = self.a * raw_x + self.b * raw_y + self.tx;
        let raw_ny = self.c * raw_x + self.d * raw_y + self.ty;
        let in_area = (0.0..=1.0).contains(&raw_nx) && (0.0..=1.0).contains(&raw_ny);
        let (nx, ny) = if self.allow_other_monitors {
            (raw_nx, raw_ny)
        } else {
            (raw_nx.clamp(0.0, 1.0), raw_ny.clamp(0.0, 1.0))
        };
        let dx = (self.abs_off_x + nx * self.abs_scale_x)
            .clamp(0.0, 65535.0)
            .round() as i32;
        let dy = (self.abs_off_y + ny * self.abs_scale_y)
            .clamp(0.0, 65535.0)
            .round() as i32;
        (dx, dy, in_area)
    }
}

/// Shared state between the real-time HID thread and the UI thread.
pub struct SharedState {
    pub config: RwLock<UserConfig>,
    pub monitors: RwLock<Vec<MonitorInfo>>,
    pub snapshot: RwLock<MappingSnapshot>,
    pub snapshot_version: AtomicU64,

    pub connected_tablet: RwLock<Option<ConnectedTabletInfo>>,
    pub is_connected: AtomicBool,
    pub ui_visible: AtomicBool,
    pub rescan_requested: AtomicBool,
    pub shutdown: AtomicBool,

    /// Live telemetry updated atomically from the 1000Hz thread
    pub polling_hz_x10: AtomicU32,
    pub latency_ns: AtomicU32,
    pub pen_mm_x_x100: AtomicU32,
    pub pen_mm_y_x100: AtomicU32,
    pub pen_in_range: AtomicBool,

    /// Anti-Chatter preview buffer (8ms peak-hold buckets).
    pub filter_preview_active: AtomicBool,
    pub filter_preview: Mutex<VecDeque<(f32, f32)>>,
    pub cal_active: AtomicBool,
    pub cal_phase: AtomicU32, // 1 = hold still, 2 = pause, 3 = move pen
    pub cal_progress_pct: AtomicU32,
    pub cal_result: Mutex<Option<(f32, f32)>>,

    /// Optional 1000Hz USB Stability Tester + in-game area drop alert counter
    pub diag_active: AtomicBool,
    pub stability: Mutex<StabilitySnapshot>,
    pub pending_drop_alert_count: AtomicU32,

    /// Lazy .NET OTD plugin host (zero overhead when no plugins are active)
    pub plugin_host: Arc<PluginHost>,
}

impl SharedState {
    pub fn new(config: UserConfig) -> Arc<Self> {
        let monitors = enumerate_monitors();
        let snapshot = MappingSnapshot::from_config(&config, &monitors);
        let plugin_host = Arc::new(PluginHost::new());
        let mut stability = StabilitySnapshot::default();
        stability.load_saved(&config.safe_zone.saved_quality_grid);
        Arc::new(Self {
            config: RwLock::new(config),
            monitors: RwLock::new(monitors),
            snapshot: RwLock::new(snapshot),
            snapshot_version: AtomicU64::new(1),
            connected_tablet: RwLock::new(None),
            is_connected: AtomicBool::new(false),
            ui_visible: AtomicBool::new(true),
            rescan_requested: AtomicBool::new(true),
            shutdown: AtomicBool::new(false),
            polling_hz_x10: AtomicU32::new(0),
            latency_ns: AtomicU32::new(0),
            pen_mm_x_x100: AtomicU32::new(0),
            pen_mm_y_x100: AtomicU32::new(0),
            pen_in_range: AtomicBool::new(false),
            filter_preview_active: AtomicBool::new(false),
            filter_preview: Mutex::new(VecDeque::with_capacity(180)),
            cal_active: AtomicBool::new(false),
            cal_phase: AtomicU32::new(0),
            cal_progress_pct: AtomicU32::new(0),
            cal_result: Mutex::new(None),
            diag_active: AtomicBool::new(false),
            stability: Mutex::new(stability),
            pending_drop_alert_count: AtomicU32::new(0),
            plugin_host,
        })
    }

    pub fn update_snapshot(&self) {
        let cfg = self.config.read();
        let mons = self.monitors.read();
        let snap = MappingSnapshot::from_config(&cfg, &mons);
        *self.snapshot.write() = snap;
        self.snapshot_version.fetch_add(1, Ordering::Release);
    }

    pub fn refresh_monitors(&self) {
        let mons = enumerate_monitors();
        *self.monitors.write() = mons;
        self.update_snapshot();
    }

    pub fn save_config(&self) {
        let cfg = self.config.read().clone();
        let _ = cfg.save();
    }
}
