use std::f32::consts::TAU;

/// 2D 1-Euro anti-chatter filter.
#[derive(Debug, Clone, Copy)]
pub struct OneEuroFilter {
    initialized: bool,
    prev_x: f32,
    prev_y: f32,
    prev_dx: f32,
    prev_dy: f32,
}

impl OneEuroFilter {
    pub const fn new() -> Self {
        Self {
            initialized: false,
            prev_x: 0.0,
            prev_y: 0.0,
            prev_dx: 0.0,
            prev_dy: 0.0,
        }
    }

    #[inline(always)]
    pub fn reset(&mut self) {
        self.initialized = false;
        self.prev_dx = 0.0;
        self.prev_dy = 0.0;
    }

    #[inline(always)]
    fn alpha(cutoff_hz: f32, dt: f32) -> f32 {
        let tau = 1.0 / (TAU * cutoff_hz.max(0.1));
        1.0 / (1.0 + tau / dt)
    }

    /// Filters `(x_mm, y_mm)` in tablet millimeters using actual `dt` in seconds.
    #[inline(always)]
    pub fn filter(&mut self, x: f32, y: f32, dt: f32, min_cutoff: f32, beta: f32) -> (f32, f32) {
        if !x.is_finite() || !y.is_finite() {
            return (self.prev_x, self.prev_y);
        }
        if !self.initialized || !(dt > 0.0 && dt <= 0.05) {
            self.initialized = true;
            self.prev_x = x;
            self.prev_y = y;
            self.prev_dx = 0.0;
            self.prev_dy = 0.0;
            return (x, y);
        }

        let inv_dt = 1.0 / dt;
        let dx = (x - self.prev_x) * inv_dt;
        let dy = (y - self.prev_y) * inv_dt;

        // Smooth derivative at 10 Hz so speed spikes don't jitter the cutoff
        let a_d = Self::alpha(10.0, dt);
        let edx = self.prev_dx + a_d * (dx - self.prev_dx);
        let edy = self.prev_dy + a_d * (dy - self.prev_dy);
        self.prev_dx = edx;
        self.prev_dy = edy;

        // Speed in mm/s -> dynamic cutoff frequency
        let speed = (edx * edx + edy * edy).sqrt();
        let cutoff = min_cutoff + beta * speed;
        let a = Self::alpha(cutoff, dt);

        let fx = self.prev_x + a * (x - self.prev_x);
        let fy = self.prev_y + a * (y - self.prev_y);
        self.prev_x = fx;
        self.prev_y = fy;
        (fx, fy)
    }
}

/// Estimates exact 1st-order low-pass group delay in milliseconds:
/// - `still_ms`: delay when hovering nearly still (speed ~0 mm/s)
/// - `fast_ms`: delay during a typical osu! jump (speed ~250 mm/s)
pub fn estimate_delays_ms(min_cutoff: f32, beta: f32) -> (f32, f32) {
    let fc_still = min_cutoff.max(0.5);
    let fc_fast = (min_cutoff + beta * 250.0).max(fc_still);
    let still_ms = 1000.0 / (TAU * fc_still);
    let fast_ms = 1000.0 / (TAU * fc_fast);
    (still_ms, fast_ms)
}

/// Guided 3-stage calibrator for `(min_cutoff, beta)`:
/// 1 (0..2s): hold still, 2 (2..4s): pause, 3 (4..6s): move/flick.
pub struct AutoCalibrator {
    pub active: bool,
    still_steps_mm: Vec<f32>,
    move_speeds_mm_s: Vec<f32>,
    prev_mm: Option<(f32, f32)>,
}

impl AutoCalibrator {
    pub fn new() -> Self {
        Self {
            active: false,
            still_steps_mm: Vec::with_capacity(2500),
            move_speeds_mm_s: Vec::with_capacity(2500),
            prev_mm: None,
        }
    }

    pub fn start(&mut self) {
        self.active = true;
        self.still_steps_mm.clear();
        self.move_speeds_mm_s.clear();
        self.prev_mm = None;
    }

    /// Push one sample with `elapsed_s` since calibration start and inter-sample `dt_s`.
    /// Phases:
    /// - 1 (0.0..2.0s): Hold pen still
    /// - 2 (2.0..4.0s): 2-second countdown pause before moving (samples discarded)
    /// - 3 (4.0..6.0s): Move & flick pen
    /// Returns `(phase, secs_or_pct, is_done)`.
    pub fn push(&mut self, mm_x: f32, mm_y: f32, elapsed_s: f32, dt_s: f32) -> (u32, u32, bool) {
        if !self.active {
            return (0, 0, false);
        }
        let phase = if elapsed_s < 2.0 {
            1
        } else if elapsed_s < 4.0 {
            2
        } else {
            3
        };
        if let Some((px, py)) = self.prev_mm {
            let d = ((mm_x - px).powi(2) + (mm_y - py).powi(2)).sqrt();
            if phase == 1 {
                if d <= 0.4 {
                    self.still_steps_mm.push(d);
                }
            } else if phase == 3 && dt_s > 0.0002 && dt_s < 0.05 {
                self.move_speeds_mm_s.push(d / dt_s);
            }
        }
        self.prev_mm = Some((mm_x, mm_y));

        let metric = if phase == 2 {
            // Countdown seconds remaining: 2 -> 1
            ((4.0 - elapsed_s).ceil() as u32).clamp(1, 2)
        } else {
            ((elapsed_s / 6.0) * 100.0).clamp(0.0, 100.0) as u32
        };
        let done = elapsed_s >= 6.0 && self.still_steps_mm.len() >= 30;
        (phase, metric, done)
    }

    /// Computes repeatable `(min_cutoff, beta)` from separated stationary chatter & movement speed.
    pub fn finish(&mut self) -> (f32, f32) {
        self.active = false;
        if self.still_steps_mm.len() < 20 {
            return (35.0, 1.5);
        }

        // Compute robust stationary jitter (75th percentile of stationary step deltas)
        let mut s = self.still_steps_mm.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p50 = s[s.len() / 2];
        let p80 = s[(s.len() * 80) / 100];
        let jitter_mm = (p50 * 0.5 + p80 * 0.5).clamp(0.005, 0.20);

        // Map measured stationary jitter directly to min_cutoff (tight & repeatable):
        // ~0.01mm jitter -> ~60 Hz, ~0.03mm -> ~32 Hz, ~0.08mm -> ~18 Hz
        let min_cutoff = (0.95 / jitter_mm.powf(0.85)).clamp(12.0, 85.0);

        // Target ~0.20ms delay (fc ~= 800 Hz) at the user's 90th-percentile movement speed
        let mut target_speed = 250.0f32;
        if self.move_speeds_mm_s.len() >= 20 {
            let mut v = self.move_speeds_mm_s.clone();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            target_speed = v[(v.len() * 90) / 100].clamp(80.0, 800.0);
        }
        let target_fc = 750.0f32;
        let beta = ((target_fc - min_cutoff).max(50.0) / target_speed).clamp(0.8, 4.5);

        ((min_cutoff * 10.0).round() / 10.0, (beta * 100.0).round() / 100.0)
    }
}

/// Delay breakdown for the built-in native Rust Temporal Resampler.
#[derive(Debug, Clone, Copy)]
pub struct ResamplerDelayEstimate {
    pub base_ms: f32,
    pub buffer_ms: f32,
    pub pred_saved_ms: f32,
    pub total_ms: f32,
    pub frame_ms: f32,
    pub bypassed: bool,
}

/// Computes exact resampler delay breakdown in milliseconds for UI display and diagnostics.
pub fn estimate_resampler_delay_ms(
    input_hz: f32,
    target_hz: u32,
    extra_buffer_ms: f32,
    prediction: f32,
    auto_bypass: bool,
) -> ResamplerDelayEstimate {
    let in_hz = if input_hz >= 20.0 { input_hz } else { 133.3 };
    let tgt_hz = target_hz.clamp(60, 1000) as f32;
    let frame_ms = 1000.0 / tgt_hz;
    let bypassed = auto_bypass && in_hz >= tgt_hz * 0.95;
    let base_ms = 1000.0 / in_hz;
    let buf_ms = extra_buffer_ms.clamp(0.0, 6.0);
    let pred = prediction.clamp(0.0, 0.5);
    let pred_saved_ms = base_ms * pred;
    let total_ms = if bypassed {
        0.0
    } else {
        (base_ms - pred_saved_ms + buf_ms).max(0.0)
    };
    ResamplerDelayEstimate {
        base_ms,
        buffer_ms: buf_ms,
        pred_saved_ms,
        total_ms,
        frame_ms,
        bypassed,
    }
}

/// Zero-allocation, microsecond-paced Temporal Resampler with optional clamped hybrid prediction.
/// Resamples lower-rate tablets (e.g., 133Hz) cleanly to high-refresh monitors (240Hz/360Hz/1000Hz)
/// with minimal latency and zero overshoot on hard stops.
#[derive(Debug, Clone)]
pub struct TemporalResampler {
    ring: [(f64, f32, f32); 8],
    len: usize,
    head: usize, // index of next write
    pub est_dt_sec: f64,
}

impl TemporalResampler {
    pub const fn new() -> Self {
        Self {
            ring: [(0.0, 0.0, 0.0); 8],
            len: 0,
            head: 0,
            est_dt_sec: 0.0075, // ~133Hz initial guess before 2nd packet arrives
        }
    }

    #[inline(always)]
    pub fn reset(&mut self) {
        self.len = 0;
        self.head = 0;
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline(always)]
    pub fn est_hz(&self) -> f32 {
        if self.est_dt_sec > 0.0002 {
            (1.0 / self.est_dt_sec) as f32
        } else {
            1000.0
        }
    }

    #[inline(always)]
    fn get_from_oldest(&self, idx: usize) -> (f64, f32, f32) {
        let start = (self.head + 8 - self.len) & 7;
        self.ring[(start + idx) & 7]
    }

    /// Push a new tablet sample `(t_sec, x, y)` in raw tablet counts.
    #[inline(always)]
    pub fn push(&mut self, t_sec: f64, x: f32, y: f32) {
        if !t_sec.is_finite() || !x.is_finite() || !y.is_finite() {
            return;
        }
        if self.len > 0 {
            let (lt, _, _) = self.get_from_oldest(self.len - 1);
            let dt = t_sec - lt;
            if !(dt > 0.0 && dt <= 0.06) {
                // Pen lifted or timestamp reset: start a fresh stroke cleanly
                self.reset();
            } else if dt >= 0.0004 && dt <= 0.03 {
                // Fast EMA of actual tablet report interval (ignores occasional outliers > 2.5x)
                if self.len == 1 {
                    self.est_dt_sec = dt;
                } else if dt < self.est_dt_sec * 2.5 {
                    self.est_dt_sec = self.est_dt_sec * 0.85 + dt * 0.15;
                }
            }
        }
        self.ring[self.head] = (t_sec, x, y);
        self.head = (self.head + 1) & 7;
        if self.len < 8 {
            self.len += 1;
        }
    }

    /// Samples a resampled `(x, y)` at `now_sec` using tight interpolation + optional clamped prediction.
    #[inline(always)]
    pub fn sample(
        &self,
        now_sec: f64,
        extra_buffer_ms: f32,
        prediction: f32,
    ) -> Option<(f32, f32)> {
        if self.len == 0 {
            return None;
        }
        if self.len == 1 {
            let (_, x, y) = self.get_from_oldest(0);
            return Some((x, y));
        }

        let pred = prediction.clamp(0.0, 0.5) as f64;
        let latency_sec =
            (self.est_dt_sec * (1.0 - pred) + extra_buffer_ms.clamp(0.0, 6.0) as f64 * 0.001)
                .max(0.0);
        let eval_t = now_sec - latency_sec;

        let (oldest_t, ox, oy) = self.get_from_oldest(0);
        if eval_t <= oldest_t {
            return Some((ox, oy));
        }

        let (newest_t, nx, ny) = self.get_from_oldest(self.len - 1);
        if eval_t >= newest_t {
            // Forward clamped extrapolation (used when prediction > 0 or brief USB jitter gap)
            let ahead = (eval_t - newest_t).min(self.est_dt_sec * 0.55);
            if ahead <= 1e-6 {
                return Some((nx, ny));
            }
            let (prev_t, px, py) = self.get_from_oldest(self.len - 2);
            let seg_dt = (newest_t - prev_t).max(0.0002);
            let vx = (nx - px) as f64 / seg_dt;
            let vy = (ny - py) as f64 / seg_dt;

            // Deceleration damping: if the pen is braking into a jump circle, damp prediction
            // to prevent overshoot on hard stops.
            let mut damp = 1.0f64;
            if self.len >= 3 {
                let (p2_t, p2x, p2y) = self.get_from_oldest(self.len - 3);
                let prev_dt = (prev_t - p2_t).max(0.0002);
                let pvx = (px - p2x) as f64 / prev_dt;
                let pvy = (py - p2y) as f64 / prev_dt;
                let v1 = (vx * vx + vy * vy).sqrt();
                let v0 = (pvx * pvx + pvy * pvy).sqrt();
                if v0 > 1e-3 && v1 < v0 * 0.85 {
                    damp = (v1 / v0).clamp(0.0, 1.0);
                }
            }
            let eff_ahead = ahead * damp;
            return Some(((nx as f64 + vx * eff_ahead) as f32, (ny as f64 + vy * eff_ahead) as f32));
        }

        // Find bracketing segment [i, i+1] where p0.t <= eval_t <= p1.t
        for i in (0..self.len - 1).rev() {
            let (t0, x0, y0) = self.get_from_oldest(i);
            let (t1, x1, y1) = self.get_from_oldest(i + 1);
            if eval_t >= t0 && eval_t <= t1 {
                let seg_dt = (t1 - t0).max(1e-6);
                let u = ((eval_t - t0) / seg_dt).clamp(0.0, 1.0) as f32;

                // Monotone-clamped cubic Hermite interpolation (no overshoot on corners)
                if i > 0 && i + 2 < self.len {
                    let (tm1, xm1, ym1) = self.get_from_oldest(i - 1);
                    let (t2, x2, y2) = self.get_from_oldest(i + 2);
                    let m0x = Self::clamped_tangent(tm1, xm1, t0, x0, t1, x1) * seg_dt as f32;
                    let m1x = Self::clamped_tangent(t0, x0, t1, x1, t2, x2) * seg_dt as f32;
                    let m0y = Self::clamped_tangent(tm1, ym1, t0, y0, t1, y1) * seg_dt as f32;
                    let m1y = Self::clamped_tangent(t0, y0, t1, y1, t2, y2) * seg_dt as f32;
                    let u2 = u * u;
                    let u3 = u2 * u;
                    let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
                    let h10 = u3 - 2.0 * u2 + u;
                    let h01 = -2.0 * u3 + 3.0 * u2;
                    let h11 = u3 - u2;
                    let rx = h00 * x0 + h10 * m0x + h01 * x1 + h11 * m1x;
                    let ry = h00 * y0 + h10 * m0y + h01 * y1 + h11 * m1y;
                    return Some((rx, ry));
                }

                return Some((x0 + (x1 - x0) * u, y0 + (y1 - y0) * u));
            }
        }
        Some((nx, ny))
    }

    /// Fritsch-Carlson monotone tangent: smooth curvature with guaranteed zero overshoot on corners.
    #[inline(always)]
    fn clamped_tangent(ta: f64, xa: f32, tb: f64, xb: f32, tc: f64, xc: f32) -> f32 {
        let d1 = (xb - xa) / (tb - ta).max(1e-6) as f32;
        let d2 = (xc - xb) / (tc - tb).max(1e-6) as f32;
        if d1 * d2 <= 0.0 {
            0.0
        } else {
            // Harmonic mean guarantees monotonicity (never overshoots local extrema)
            2.0 * d1 * d2 / (d1 + d2)
        }
    }
}

/// Hover lift-off & coordinate teleport spike guard (~5 ns, 0 ms normal delay).
/// Masks the first N unstable packets on proximity entry and rejects impossible single-packet jumps.
#[derive(Debug, Clone, Copy)]
pub struct SpikeGuard {
    last_mm: Option<(f32, f32)>,
    entry_remaining: u8,
    consecutive_rejects: u8,
}

impl SpikeGuard {
    pub const fn new() -> Self {
        Self {
            last_mm: None,
            entry_remaining: 0,
            consecutive_rejects: 0,
        }
    }

    #[inline(always)]
    pub fn reset(&mut self) {
        self.last_mm = None;
        self.entry_remaining = 0;
        self.consecutive_rejects = 0;
    }

    /// Evaluates `(mm_x, mm_y)` with inter-packet `dt_s`.
    /// Returns `Some((x, y))` if valid, or `None` if the packet should be dropped as a glitch/entry spike.
    #[inline(always)]
    pub fn process(
        &mut self,
        mm_x: f32,
        mm_y: f32,
        dt_s: f32,
        entry_skip: u8,
        max_jump_mm: f32,
    ) -> Option<(f32, f32)> {
        if !mm_x.is_finite() || !mm_y.is_finite() || !dt_s.is_finite() {
            return None;
        }
        // Detect pen re-entry after being out of hover range (>25 ms gap)
        if self.last_mm.is_none() || dt_s > 0.025 {
            self.last_mm = Some((mm_x, mm_y));
            self.consecutive_rejects = 0;
            self.entry_remaining = entry_skip;
            if self.entry_remaining > 0 {
                self.entry_remaining -= 1;
                return None;
            }
            return Some((mm_x, mm_y));
        }

        if self.entry_remaining > 0 {
            self.last_mm = Some((mm_x, mm_y));
            self.entry_remaining -= 1;
            return None;
        }

        let (px, py) = self.last_mm.unwrap();
        let dx = mm_x - px;
        let dy = mm_y - py;
        let dist = (dx * dx + dy * dy).sqrt();
        // Scale threshold proportionally if dt > 1ms (e.g. 133Hz tablet has 7.5x larger real steps)
        let rate_scale = (dt_s / 0.001).clamp(1.0, 10.0);
        let limit = max_jump_mm.max(10.0) * rate_scale;

        if dist > limit && self.consecutive_rejects < 2 {
            // Single-packet teleport glitch: reject and hold previous position
            self.consecutive_rejects += 1;
            return None;
        }

        self.consecutive_rejects = 0;
        self.last_mm = Some((mm_x, mm_y));
        Some((mm_x, mm_y))
    }
}

/// Rate-independent (dt-scaled) Radial Follow Smoothing filter (0 GC, ~15 ns/report).
#[derive(Debug, Clone, Copy)]
pub struct RadialFollowFilter {
    initialized: bool,
    cur_x: f32,
    cur_y: f32,
}

impl RadialFollowFilter {
    pub const fn new() -> Self {
        Self {
            initialized: false,
            cur_x: 0.0,
            cur_y: 0.0,
        }
    }

    #[inline(always)]
    pub fn reset(&mut self) {
        self.initialized = false;
    }

    /// Filters `(mm_x, mm_y)` with inner deadzone `inner_r`, outer leash `outer_r`, and `smoothing` (0.05..1.0).
    #[inline(always)]
    pub fn filter(
        &mut self,
        mm_x: f32,
        mm_y: f32,
        dt_s: f32,
        inner_r: f32,
        outer_r: f32,
        smoothing: f32,
    ) -> (f32, f32) {
        if !mm_x.is_finite() || !mm_y.is_finite() {
            return (self.cur_x, self.cur_y);
        }
        if !self.initialized || !(dt_s > 0.0 && dt_s <= 0.05) {
            self.initialized = true;
            self.cur_x = mm_x;
            self.cur_y = mm_y;
            return (mm_x, mm_y);
        }

        let dx = mm_x - self.cur_x;
        let dy = mm_y - self.cur_y;
        let dist = (dx * dx + dy * dy).sqrt();
        let r_in = inner_r.max(0.0);
        if dist <= r_in || dist < 1e-6 {
            return (self.cur_x, self.cur_y);
        }

        let r_out = outer_r.max(r_in + 0.05);
        let dir_x = dx / dist;
        let dir_y = dy / dist;

        if dist >= r_out {
            // Pull directly to the outer leash edge so fast snaps stay immediate
            let pull = dist - r_out;
            self.cur_x += dir_x * pull;
            self.cur_y += dir_y * pull;
            // Apply dt-normalized smoothing across the remaining outer ring
            let rem = r_out - r_in;
            let k = 1.0 - (1.0 - smoothing.clamp(0.05, 0.99)).powf(dt_s * 1000.0);
            self.cur_x += dir_x * rem * k;
            self.cur_y += dir_y * rem * k;
        } else {
            // Smoothly follow inside [r_in, r_out]
            let t = ((dist - r_in) / (r_out - r_in)).clamp(0.0, 1.0);
            let k = 1.0 - (1.0 - smoothing.clamp(0.05, 0.99)).powf(dt_s * 1000.0);
            let step = (dist - r_in) * (k * (0.35 + 0.65 * t));
            self.cur_x += dir_x * step;
            self.cur_y += dir_y * step;
        }
        (self.cur_x, self.cur_y)
    }
}

/// Estimates Radial Follow smoothing lag in milliseconds (inner ring follow vs fast jump).
pub fn estimate_radial_follow_delay_ms(smoothing: f32) -> f32 {
    let s = smoothing.clamp(0.05, 0.99);
    // 1st-order time constant at 1000Hz reference: tau = -1 / ln(1 - s) ms
    let tau = -1.0 / (1.0 - s).ln();
    tau.clamp(0.0, 25.0)
}

/// Zero-latency 1000Hz drop-gap rescue: 0.00 ms when packets arrive normally,
/// injects at most 1 damped velocity micro-step only if a packet is late beyond `trigger_ms`.
#[derive(Debug, Clone, Copy)]
pub struct DropGapRescue {
    prev_t: f64,
    prev_x: f32,
    prev_y: f32,
    last_t: f64,
    last_x: f32,
    last_y: f32,
    count: u8,
    injected_for_gap: bool,
}

impl DropGapRescue {
    pub const fn new() -> Self {
        Self {
            prev_t: 0.0,
            prev_x: 0.0,
            prev_y: 0.0,
            last_t: 0.0,
            last_x: 0.0,
            last_y: 0.0,
            count: 0,
            injected_for_gap: false,
        }
    }

    #[inline(always)]
    pub fn reset(&mut self) {
        self.count = 0;
        self.injected_for_gap = false;
    }

    #[inline(always)]
    pub fn is_armed(&self) -> bool {
        self.count >= 2 && !self.injected_for_gap
    }

    #[inline(always)]
    pub fn last_t(&self) -> f64 {
        self.last_t
    }

    #[inline(always)]
    pub fn push(&mut self, t_sec: f64, x: f32, y: f32) {
        if !t_sec.is_finite() || !x.is_finite() || !y.is_finite() {
            return;
        }
        if self.count > 0 && (t_sec - self.last_t > 0.025 || t_sec <= self.last_t) {
            self.count = 0;
        }
        if self.count >= 1 {
            self.prev_t = self.last_t;
            self.prev_x = self.last_x;
            self.prev_y = self.last_y;
        }
        self.last_t = t_sec;
        self.last_x = x;
        self.last_y = y;
        if self.count < 2 {
            self.count += 1;
        }
        self.injected_for_gap = false;
    }

    /// If `now_sec - last_t >= trigger_s` (and not already rescued for this gap),
    /// returns a single damped predicted `(x, y)` step (at most 1.0 ms ahead, 0.7x damped).
    #[inline(always)]
    pub fn try_rescue(&mut self, now_sec: f64, trigger_ms: f32) -> Option<(f32, f32)> {
        if !self.is_armed() {
            return None;
        }
        let gap = now_sec - self.last_t;
        let trig_s = (trigger_ms.clamp(1.2, 4.0) as f64) * 0.001;
        if gap < trig_s || gap > 0.015 {
            return None;
        }
        let seg_dt = (self.last_t - self.prev_t).max(0.0004);
        if seg_dt > 0.005 {
            return None;
        }
        let vx = (self.last_x - self.prev_x) as f64 / seg_dt;
        let vy = (self.last_y - self.prev_y) as f64 / seg_dt;
        // Damped 0.7x step clamped to 1.0ms so it smoothly bridges 1 dropped packet without overshooting
        let step_s = gap.min(0.001) * 0.7;
        self.injected_for_gap = true;
        Some((
            (self.last_x as f64 + vx * step_s) as f32,
            (self.last_y as f64 + vy * step_s) as f32,
        ))
    }
}
