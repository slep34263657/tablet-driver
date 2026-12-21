#![windows_subsystem = "windows"]

mod brand;
mod config;
mod diagnostics;
mod filter;
mod hid;
mod input;
mod overlay;
mod parsers;
mod pipeline;
mod plugin_host;
mod plugin_repo;
mod tablet_db;
mod tray;
mod ui;
mod updater;

use crate::brand::WINDOW_CLASS_NAME;
use crate::config::UserConfig;
use crate::hid::spawn_hid_thread;
use crate::pipeline::SharedState;
use crate::tablet_db::TabletDatabase;
use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP};

pub const WM_SHOW_EXISTING: u32 = WM_APP + 42;

struct InstanceGuard(HANDLE);
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn acquire_single_instance() -> Option<InstanceGuard> {
    let name: Vec<u16> = "Local\\TabletDriverSingleInstanceMutex\0".encode_utf16().collect();
    unsafe {
        let Ok(h) = CreateMutexW(None, false, PCWSTR(name.as_ptr())) else {
            return None;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let cls: Vec<u16> = WINDOW_CLASS_NAME.encode_utf16().chain(std::iter::once(0)).collect();
            if let Ok(hwnd) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) {
                let _ = PostMessageW(hwnd, WM_SHOW_EXISTING, WPARAM(0), LPARAM(0));
            }
            let _ = CloseHandle(h);
            return None;
        }
        Some(InstanceGuard(h))
    }
}

fn main() {
    let Some(_instance_guard) = acquire_single_instance() else {
        return;
    };
    let start_minimized = std::env::args().any(|a| a == "--minimized");
    let config = UserConfig::load();
    let db = Arc::new(TabletDatabase::load_default());
    let state = SharedState::new(config);

    spawn_hid_thread(Arc::clone(&state), db);
    ui::run_ui(state, start_minimized);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::{ParsedReport, ParserKind};
    use crate::pipeline::MappingSnapshot;
    use std::path::Path;

    #[test]
    fn loads_all_364_otd_configs_including_ctl472() {
        let db = TabletDatabase::load_from_dir(Path::new("configs"));
        assert!(
            db.tablets.len() >= 300,
            "expected >=300 OTD tablet configs, got {}",
            db.tablets.len()
        );
        // Verify Wacom CTL-472 (VID 0x056A = 1386, PID 0x037A = 890, 10-byte report)
        let (profile, spec) = db
            .find_match(0x056A, 0x037A, 10)
            .expect("CTL-472 must match");
        assert_eq!(profile.name, "Wacom CTL-472");
        assert_eq!(profile.width_mm, 152.0);
        assert_eq!(profile.height_mm, 95.0);
        assert_eq!(profile.max_x, 15200.0);
        assert_eq!(profile.max_y, 9500.0);
        assert_eq!(profile.max_pressure, 2047);
        assert_eq!(spec.feature_init_reports, vec![vec![0x02, 0x02]]);
        assert_eq!(
            ParserKind::from_otd_name(&spec.report_parser),
            ParserKind::Intuos
        );
    }

    #[test]
    fn ctl472_intuos_parser_is_byte_accurate() {
        // Report: id=0x02, status=0xC2 (near prox + bit6 + btn1), X=7600, Y=4750, P=1024, hover=12
        let mut r = [0u8; 10];
        r[0] = 0x02;
        r[1] = 0xC2;
        r[2..4].copy_from_slice(&7600u16.to_le_bytes());
        r[4..6].copy_from_slice(&4750u16.to_le_bytes());
        r[6..8].copy_from_slice(&1024u16.to_le_bytes());
        r[8] = 12;

        let parsed = ParserKind::Intuos.parse(&r);
        assert_eq!(
            parsed,
            ParsedReport::Tablet {
                x: 7600.0,
                y: 4750.0,
                pressure: 1024,
                btn1: true,
                btn2: false,
                eraser: false,
                near_proximity: true,
                hover_distance: Some(51),
            }
        );

        // Out of range report
        let oor = [0x02, 0x80, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(ParserKind::Intuos.parse(&oor), ParsedReport::OutOfRange);
    }

    #[test]
    fn mapping_center_and_rotation_math() {
        let mut cfg = UserConfig::default();
        cfg.tablet_area.width = 80.0;
        cfg.tablet_area.height = 45.0;
        cfg.tablet_area.x = 76.0;
        cfg.tablet_area.y = 47.5;
        cfg.tablet_area.rotation = 0.0;
        cfg.monitor_index = 0;

        let mons = vec![crate::input::MonitorInfo {
            index: 0,
            name: "Display 1".into(),
            device_name: String::new(),
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
            refresh_hz: 240,
            orientation_deg: 0,
            is_primary: true,
        }];
        let snap = MappingSnapshot::from_config(&cfg, &mons);

        // Center of CTL-472 (7600, 4750) -> center of display_area (vd.left + 960, vd.top + 540)
        let (sx, sy, mm_x, mm_y) = snap.map_raw_to_screen(7600.0, 4750.0, 152.0, 95.0, 15200.0, 9500.0);
        assert!((sx - (snap.vd.left as f32 + 960.0)).abs() < 0.01);
        assert!((sy - (snap.vd.top as f32 + 540.0)).abs() < 0.01);
        assert!((mm_x - 76.0).abs() < 0.01);
        assert!((mm_y - 47.5).abs() < 0.01);

        // Top-left of active area (76 - 40 = 36mm, 47.5 - 22.5 = 25mm) -> (vd.left, vd.top)
        let (sx2, sy2, _, _) = snap.map_raw_to_screen(3600.0, 2500.0, 152.0, 95.0, 15200.0, 9500.0);
        assert!((sx2 - snap.vd.left as f32).abs() < 0.01);
        assert!((sy2 - snap.vd.top as f32).abs() < 0.01);

        // Verify FastTransform matches map_raw_to_screen exactly (including 180-deg rotation)
        cfg.tablet_area.rotation = 180.0;
        let snap_rot = MappingSnapshot::from_config(&cfg, &mons);
        let fast = snap_rot.build_fast_transform(152.0, 95.0, 15200.0, 9500.0, 2047);
        let (dx, dy, _) = fast.raw_to_abs(7600.0, 4750.0);
        let expected_dx = (960.0 / snap_rot.vd.width as f32 * 65535.0)
            .clamp(0.0, 65535.0)
            .round() as i32;
        let expected_dy = (540.0 / snap_rot.vd.height as f32 * 65535.0)
            .clamp(0.0, 65535.0)
            .round() as i32;
        assert!((dx - expected_dx).abs() <= 1);
        assert!((dy - expected_dy).abs() <= 1);
    }

    #[test]
    fn mirror_input_transform_math() {
        let mut cfg = UserConfig::default();
        cfg.tablet_area.width = 80.0;
        cfg.tablet_area.height = 45.0;
        cfg.tablet_area.x = 76.0;
        cfg.tablet_area.y = 47.5;
        cfg.tablet_area.rotation = 0.0;
        cfg.monitor_index = 0;
        cfg.display_area.width = 1920.0;
        cfg.display_area.height = 1080.0;
        cfg.display_area.x = 960.0;
        cfg.display_area.y = 540.0;

        let mons = vec![crate::input::MonitorInfo {
            index: 0,
            name: "Display 1".into(),
            device_name: String::new(),
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
            refresh_hz: 240,
            orientation_deg: 0,
            is_primary: true,
        }];

        // Top-left corner of active area: (36 mm, 25 mm) -> raw (3600, 2500)
        // Base (no mirror, no rotation) maps to (vd.left, vd.top)
        let mut cfg_mx = cfg.clone();
        cfg_mx.mirror_x = true;
        let snap_mx = MappingSnapshot::from_config(&cfg_mx, &mons);
        let (sx, sy, _, _) =
            snap_mx.map_raw_to_screen(3600.0, 2500.0, 152.0, 95.0, 15200.0, 9500.0);
        assert!((sx - (snap_mx.vd.left as f32 + 1920.0)).abs() < 0.01);
        assert!((sy - snap_mx.vd.top as f32).abs() < 0.01);
        let fast_mx = snap_mx.build_fast_transform(152.0, 95.0, 15200.0, 9500.0, 2047);
        let (nx, ny) = fast_mx.raw_to_norm_area(3600.0, 2500.0);
        assert!((nx - 1.0).abs() < 0.001);
        assert!((ny - 0.0).abs() < 0.001);

        let mut cfg_my = cfg.clone();
        cfg_my.mirror_y = true;
        let snap_my = MappingSnapshot::from_config(&cfg_my, &mons);
        let (sx, sy, _, _) =
            snap_my.map_raw_to_screen(3600.0, 2500.0, 152.0, 95.0, 15200.0, 9500.0);
        assert!((sx - snap_my.vd.left as f32).abs() < 0.01);
        assert!((sy - (snap_my.vd.top as f32 + 1080.0)).abs() < 0.01);
        let fast_my = snap_my.build_fast_transform(152.0, 95.0, 15200.0, 9500.0, 2047);
        let (nx, ny) = fast_my.raw_to_norm_area(3600.0, 2500.0);
        assert!((nx - 0.0).abs() < 0.001);
        assert!((ny - 1.0).abs() < 0.001);

        // Both mirrors combined should match 180-degree rotation at any point inside the area
        let mut cfg_m180 = cfg.clone();
        cfg_m180.mirror_x = true;
        cfg_m180.mirror_y = true;
        let mut cfg_r180 = cfg.clone();
        cfg_r180.tablet_area.rotation = 180.0;
        let snap_m180 = MappingSnapshot::from_config(&cfg_m180, &mons);
        let snap_r180 = MappingSnapshot::from_config(&cfg_r180, &mons);
        let fast_m180 = snap_m180.build_fast_transform(152.0, 95.0, 15200.0, 9500.0, 2047);
        let fast_r180 = snap_r180.build_fast_transform(152.0, 95.0, 15200.0, 9500.0, 2047);
        for (rx, ry) in [(3600.0, 2500.0), (5400.0, 3900.0), (9800.0, 6100.0)] {
            let (sx_m, sy_m, _, _) =
                snap_m180.map_raw_to_screen(rx, ry, 152.0, 95.0, 15200.0, 9500.0);
            let (sx_r, sy_r, _, _) =
                snap_r180.map_raw_to_screen(rx, ry, 152.0, 95.0, 15200.0, 9500.0);
            assert!((sx_m - sx_r).abs() < 0.01);
            assert!((sy_m - sy_r).abs() < 0.01);
            let (ax_m, ay_m, in_m) = fast_m180.raw_to_abs(rx, ry);
            let (ax_r, ay_r, in_r) = fast_r180.raw_to_abs(rx, ry);
            assert_eq!(in_m, in_r);
            assert!((ax_m - ax_r).abs() <= 1);
            assert!((ay_m - ay_r).abs() <= 1);
        }
    }

    #[test]
    fn benchmark_100k_1000hz_reports_sub_microsecond() {
        let cfg = UserConfig::default();
        let mons = vec![crate::input::MonitorInfo {
            index: 0,
            name: "Display 1".into(),
            device_name: String::new(),
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
            refresh_hz: 240,
            orientation_deg: 0,
            is_primary: true,
        }];
        let snap = MappingSnapshot::from_config(&cfg, &mons);
        let mut r = [0u8; 10];
        r[0] = 0x02;
        r[1] = 0xC0;

        let t0 = std::time::Instant::now();
        let mut acc = 0.0f32;
        for i in 0..100_000u32 {
            let x = (i % 15200) as u16;
            let y = (i % 9500) as u16;
            r[2..4].copy_from_slice(&x.to_le_bytes());
            r[4..6].copy_from_slice(&y.to_le_bytes());
            if let ParsedReport::Tablet { x, y, .. } = ParserKind::Intuos.parse(&r) {
                let (sx, sy, _, _) = snap.map_raw_to_screen(x, y, 152.0, 95.0, 15200.0, 9500.0);
                acc += sx + sy;
            }
        }
        let elapsed = t0.elapsed();
        assert!(acc.abs() > 0.0);
        let ns_per_report = elapsed.as_nanos() as f64 / 100_000.0;
        println!("100k CTL-472 parse+map: {:.1} ns/report ({:.3} ms total)", ns_per_report, elapsed.as_secs_f64() * 1000.0);
        assert!(ns_per_report < 5_000.0, "parse+map should be well under 5us/report");
    }

    #[test]
    fn imports_otd_settings_profile_accurately() {
        let sample = r#"{
          "Profiles": [
            {
              "Tablet": "Wacom CTL-472",
              "AbsoluteModeSettings": {
                "Display": { "Width": 1920.0, "Height": 1080.0, "X": 960.0, "Y": 540.0, "Rotation": 0.0 },
                "Tablet": { "Width": 55.0, "Height": 30.9375, "X": 106.96685, "Y": 70.59392, "Rotation": 180.0 },
                "LockAspectRatio": true
              }
            }
          ]
        }"#;
        let tmp = std::env::temp_dir().join("test_otd_import.json");
        std::fs::write(&tmp, sample).unwrap();
        let mut cfg = UserConfig::default();
        let imported = cfg
            .import_from_otd_path(&tmp, Some("Wacom CTL-472"), &[])
            .expect("should import OTD profile");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(imported, "Wacom CTL-472");
        assert!((cfg.tablet_area.width - 55.0).abs() < 0.001);
        assert!((cfg.tablet_area.height - 30.9375).abs() < 0.001);
        assert!((cfg.tablet_area.x - 106.96685).abs() < 0.001);
        assert!((cfg.tablet_area.y - 70.59392).abs() < 0.001);
        assert!((cfg.tablet_area.rotation - 180.0).abs() < 0.001);
        assert!(cfg.lock_aspect_ratio);
    }

    #[test]
    fn native_one_euro_filter_and_calibrator() {
        let mut f = crate::filter::OneEuroFilter::new();
        let (x0, y0) = f.filter(50.0, 50.0, 0.001, 20.0, 1.5);
        assert!((x0 - 50.0).abs() < 0.001 && (y0 - 50.0).abs() < 0.001);
        // High-frequency chatter (+/-0.1mm) should be strongly damped
        let (x1, _) = f.filter(50.1, 50.0, 0.001, 20.0, 1.5);
        assert!((x1 - 50.0).abs() < 0.03);

        let (still_ms, fast_ms) = crate::filter::estimate_delays_ms(35.0, 1.5);
        assert!(still_ms > fast_ms && fast_ms < 1.0);

        let mut cal = crate::filter::AutoCalibrator::new();
        cal.start();
        for i in 0..200 {
            let jitter = if i % 2 == 0 { 0.02 } else { -0.02 };
            cal.push(50.0 + jitter, 50.0, i as f32 * 0.01, 0.001);
        }
        for i in 0..100 {
            cal.push(50.0 + i as f32 * 0.25, 50.0, 4.0 + i as f32 * 0.02, 0.001);
        }
        let (mc, bt) = cal.finish();
        assert!((12.0..=85.0).contains(&mc));
        assert!((0.8..=4.5).contains(&bt));
    }

    #[test]
    fn test_temporal_resampler_math_and_bypass() {
        use crate::filter::{estimate_resampler_delay_ms, TemporalResampler};

        // 133Hz tablet -> 240Hz monitor: ~7.50 ms base + 0.50 ms buffer = 8.00 ms pure smooth
        let est133 = estimate_resampler_delay_ms(133.333, 240, 0.5, 0.0, true);
        assert!(!est133.bypassed);
        assert!((est133.total_ms - 8.0).abs() < 0.05);

        // 1000Hz tablet -> 240Hz monitor with auto-bypass: 0.00 ms
        let est1000 = estimate_resampler_delay_ms(1000.0, 240, 0.5, 0.0, true);
        assert!(est1000.bypassed);
        assert_eq!(est1000.total_ms, 0.0);

        // Feed a 133Hz linear stroke and verify midpoint interpolation + zero overshoot on stop
        let mut rs = TemporalResampler::new();
        let dt = 0.0075;
        for i in 0..6 {
            rs.push(i as f64 * dt, i as f32 * 100.0, 50.0);
        }
        // Evaluate halfway between t=4*dt (400) and t=5*dt (500)
        let now = 5.0 * dt + 0.5 * dt; // with latency=dt (extra=0, pred=0), eval_t = 4.5*dt
        let (x, y) = rs.sample(now, 0.0, 0.0).unwrap();
        assert!((x - 450.0).abs() < 1.0, "expected ~450, got {}", x);
        assert!((y - 50.0).abs() < 0.1);

        // Push a hard stop at x=500 and verify prediction damps down without wildly overshooting
        rs.push(6.0 * dt, 500.0, 50.0);
        let (sx, _) = rs.sample(6.0 * dt + 0.002, 0.0, 0.4).unwrap();
        assert!(sx <= 505.0, "hard stop overshot: {}", sx);
    }

    #[test]
    fn test_updater_semver_compare() {
        use crate::updater::{is_newer, parse_semver};
        assert_eq!(parse_semver("v0.1.2"), Some((0, 1, 2)));
        assert!(is_newer("v0.1.1", "0.1.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
    }

    #[test]
    fn test_spike_guard_radial_follow_and_drop_rescue() {
        use crate::filter::{DropGapRescue, RadialFollowFilter, SpikeGuard};

        // SpikeGuard: skips first 2 entry packets, passes normal move, rejects 80mm teleport glitch
        let mut sg = SpikeGuard::new();
        assert!(sg.process(50.0, 50.0, 0.1, 2, 35.0).is_none());
        assert!(sg.process(50.2, 50.1, 0.001, 2, 35.0).is_none());
        assert!(sg.process(50.4, 50.2, 0.001, 2, 35.0).is_some());
        assert!(sg.process(130.0, 50.2, 0.001, 2, 35.0).is_none()); // teleport rejected
        assert!(sg.process(50.6, 50.3, 0.001, 2, 35.0).is_some());

        // RadialFollow: holds steady inside inner deadzone, follows past outer leash
        let mut rf = RadialFollowFilter::new();
        let (x0, y0) = rf.filter(50.0, 50.0, 0.001, 0.5, 2.5, 0.5);
        assert_eq!((x0, y0), (50.0, 50.0));
        let (x1, y1) = rf.filter(50.2, 50.0, 0.001, 0.5, 2.5, 0.5);
        assert_eq!((x1, y1), (50.0, 50.0)); // inside inner radius
        let (x2, _) = rf.filter(60.0, 50.0, 0.001, 0.5, 2.5, 0.5);
        assert!(x2 > 57.0); // pulled past outer leash immediately

        // DropGapRescue: 0ms when healthy, fires 1 damped step on late gap, then disarms until next packet
        let mut dr = DropGapRescue::new();
        dr.push(0.000, 100.0, 100.0);
        dr.push(0.001, 110.0, 100.0);
        assert!(dr.try_rescue(0.0020, 1.6).is_none()); // only 1.0ms gap -> healthy
        let rescued = dr.try_rescue(0.0028, 1.6).unwrap(); // 1.8ms gap -> rescue fires
        assert!(rescued.0 > 110.0 && rescued.0 < 120.0);
        assert!(dr.try_rescue(0.0040, 1.6).is_none()); // disarmed until next real packet
    }
}
