use crate::filter::{
    AutoCalibrator, DropGapRescue, OneEuroFilter, RadialFollowFilter, SpikeGuard,
    TemporalResampler,
};
use crate::input::MouseInjector;
use crate::parsers::{ParsedReport, ParserKind};
use crate::pipeline::{ConnectedTabletInfo, SharedState};
use crate::tablet_db::{DeviceMatchSpec, TabletDatabase, TabletProfile};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidD_SetFeature, HidD_SetNumInputBuffers, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Media::timeBeginPeriod;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::SetProcessWorkingSetSizeEx;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    AvSetMmThreadCharacteristicsW, CreateEventW, GetCurrentProcess, GetCurrentThread,
    ProcessPowerThrottling, SetProcessInformation, SetThreadIdealProcessor, SetThreadPriority,
    WaitForSingleObject, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};

struct OpenedTablet {
    handle: HANDLE,
    profile: TabletProfile,
    spec: DeviceMatchSpec,
    input_len: usize,
    output_len: usize,
    feature_len: usize,
    device_path: String,
}

impl Drop for OpenedTablet {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// Spawns the dedicated 1000Hz+ raw-HID input thread.
pub fn spawn_hid_thread(state: Arc<SharedState>, db: Arc<TabletDatabase>) {
    thread::Builder::new()
        .name("hid-realtime".into())
        .spawn(move || {
            run_hid_loop(state, db);
        })
        .expect("failed to spawn HID thread");
}

fn run_hid_loop(state: Arc<SharedState>, db: Arc<TabletDatabase>) {
    // 1000Hz real-time OS tuning:
    // 1) Opt out of Windows 11 EcoQoS / background power & timer throttling (critical when hidden in tray)
    // 2) Request 0.5 ms kernel timer resolution (ntdll!NtSetTimerResolution) + timeBeginPeriod(1)
    // 3) Pin soft ideal processor away from Core 0 (keeps hot 80-byte transform in L1 cache)
    // 4) Request minimum working set in RAM to prevent paging hitches
    // 5) Elevate thread to TIME_CRITICAL + MMCSS "Pro Audio"
    let mut nt_set_timer: Option<unsafe extern "system" fn(u32, u8, *mut u32) -> i32> = None;
    let mut timer_res_active = false;
    unsafe {
        let throttling = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &throttling as *const _ as *const c_void,
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );

        // Request 0.5 ms (5000 * 100ns) NT kernel timer resolution
        let ntdll_w: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        if let Ok(hntdll) = GetModuleHandleW(PCWSTR(ntdll_w.as_ptr())) {
            if let Some(proc) = GetProcAddress(hntdll, PCSTR(b"NtSetTimerResolution\0".as_ptr())) {
                let f: unsafe extern "system" fn(u32, u8, *mut u32) -> i32 =
                    std::mem::transmute(proc);
                nt_set_timer = Some(f);
            }
        }
        set_timer_res(nt_set_timer, &mut timer_res_active, true);
        timeBeginPeriod(1);

        // Keep minimum working set resident in RAM (QUOTA_LIMITS_HARDWS_MIN_ENABLE = 0x1)
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            4 * 1024 * 1024,
            32 * 1024 * 1024,
            windows::Win32::System::Memory::SETPROCESSWORKINGSETSIZEEX_FLAGS(0x1),
        );

        // Prefer a clean non-Core-0 logical processor (Core 2 on 4+ core CPUs, else Core 1)
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        if cores >= 2 {
            let ideal = if cores >= 4 { 2u32 } else { 1u32 };
            let _ = SetThreadIdealProcessor(GetCurrentThread(), ideal);
        }

        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut task_idx = 0u32;
        let pro_audio: Vec<u16> = "Pro Audio\0".encode_utf16().collect();
        let _ = AvSetMmThreadCharacteristicsW(PCWSTR(pro_audio.as_ptr()), &mut task_idx);
    }

    let mut qpc_freq = 1i64;
    unsafe {
        let _ = QueryPerformanceFrequency(&mut qpc_freq);
    }
    let qpc_freq_f64 = qpc_freq.max(1) as f64;
    let mut last_activity_qpc = qpc_now();

    let mut injector = MouseInjector::new();

    while !state.shutdown.load(Ordering::Relaxed) {
        // Scan for a supported tablet
        let Some(tablet) = find_and_open_tablet(&db) else {
            state.is_connected.store(false, Ordering::Release);
            state.pen_in_range.store(false, Ordering::Release);
            state.polling_hz_x10.store(0, Ordering::Release);
            if state.connected_tablet.read().is_some() {
                *state.connected_tablet.write() = None;
            }
            injector.release_all();
            if timer_res_active && (qpc_now() - last_activity_qpc) as f64 / qpc_freq_f64 >= 3.0 {
                set_timer_res(nt_set_timer, &mut timer_res_active, false);
            }
            // Sleep briefly until hotplug or periodic poll
            for _ in 0..10 {
                if state.shutdown.load(Ordering::Relaxed)
                    || state.rescan_requested.swap(false, Ordering::AcqRel)
                {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            continue;
        };

        // Shrink Windows HID ring buffer to minimum (2) so stale packets never queue up
        unsafe {
            let _ = HidD_SetNumInputBuffers(tablet.handle, 2);
        }

        // Send initialization reports (e.g., Wacom CTL-472 Feature [0x02, 0x02] to switch to raw digitizer mode)
        send_init_reports(&tablet);

        let info = ConnectedTabletInfo {
            name: tablet.profile.name.clone(),
            vid: tablet.spec.vendor_id,
            pid: tablet.spec.product_id,
            width_mm: tablet.profile.width_mm,
            height_mm: tablet.profile.height_mm,
            max_x: tablet.profile.max_x,
            max_y: tablet.profile.max_y,
            max_pressure: tablet.profile.max_pressure,
        };
        *state.connected_tablet.write() = Some(info.clone());
        state.is_connected.store(true, Ordering::Release);
        state.log_event(format!(
            "Connected: {} (VID {:04X} PID {:04X}, {:.0}x{:.0} mm)",
            info.name, info.vid, info.pid, info.width_mm, info.height_mm
        ));

        // Notify OTD plugin bridge of tablet dimensions if loaded
        state.plugin_host.set_tablet_specs(
            tablet.profile.width_mm,
            tablet.profile.height_mm,
            tablet.profile.max_x,
            tablet.profile.max_y,
            tablet.profile.max_pressure,
        );

        let parser = ParserKind::from_otd_name(&tablet.spec.report_parser);
        let mut buf = vec![0u8; tablet.input_len.max(64)];
        let event = unsafe { CreateEventW(None, true, false, None) }.unwrap_or(HANDLE(null_mut()));
        let pace_timer = create_high_res_timer();
        let mut overlapped = OVERLAPPED::default();
        overlapped.hEvent = event;

        let mut cached_ver = 0u64;
        let mut fast = state.snapshot.read().build_fast_transform(
            info.width_mm,
            info.height_mm,
            info.max_x,
            info.max_y,
            info.max_pressure,
        );

        let mut last_report_qpc = 0i64;
        let mut last_filter_qpc = 0i64;
        let mut last_diag_qpc = 0i64;
        let mut last_presence_check_qpc = qpc_now();
        let mut last_alert_pkt_qpc = 0i64;
        let mut alert_base_ms = 0.0f32;
        let mut alert_stable_pkts = 0u32;
        let mut alert_prev_click = (false, false, false);
        let mut ema_hz = 0.0f64;
        let mut report_count_window = 0u32;
        let mut window_start_qpc = qpc_now();
        let mut one_euro = OneEuroFilter::new();
        let mut spike_guard = SpikeGuard::new();
        let mut radial_follow = RadialFollowFilter::new();
        let mut drop_rescue = DropGapRescue::new();
        let mut last_sg_qpc = 0i64;
        let mut last_rf_qpc = 0i64;
        let mut resampler = TemporalResampler::new();
        let mut next_rs_tick_qpc = 0i64;
        let mut last_rs_pkt_qpc = 0i64;
        let mut rs_want_left = false;
        let mut rs_want_right = false;
        let mut read_pending = false;
        let mut calibrator = AutoCalibrator::new();
        let mut cal_start_qpc = 0i64;
        let mut cal_last_qpc = 0i64;
        // 8ms peak-hold bucket for readable scrolling preview waveform (~1.3s visible window)
        let mut pv_bucket_start_qpc = 0i64;
        let mut pv_prev_raw: Option<(f32, f32)> = None;
        let mut pv_prev_filt: Option<(f32, f32)> = None;
        let mut pv_peak_raw = 0.0f32;
        let mut pv_peak_filt = 0.0f32;

        while !state.shutdown.load(Ordering::Relaxed) {
            // Check lock-free snapshot version
            let ver = state.snapshot_version.load(Ordering::Acquire);
            if ver != cached_ver {
                fast = state.snapshot.read().build_fast_transform(
                    info.width_mm,
                    info.height_mm,
                    info.max_x,
                    info.max_y,
                    info.max_pressure,
                );
                cached_ver = ver;
            }

            // Determine whether temporal resampling ticks should actively pace output right now.
            let rs_bypassed = fast.rs_auto_bypass
                && resampler.len() >= 2
                && resampler.est_hz() >= fast.rs_target_hz as f32 * 0.95;
            let rs_active = fast.rs_enabled && !rs_bypassed;
            let rs_pacing = rs_active
                && resampler.len() >= 2
                && !state.diag_active.load(Ordering::Relaxed);
            let dr_armed = fast.dr_enabled
                && !rs_pacing
                && drop_rescue.is_armed()
                && !state.diag_active.load(Ordering::Relaxed);

            if !read_pending {
                overlapped.Internal = 0;
                overlapped.InternalHigh = 0;
                overlapped.Anonymous.Anonymous.Offset = 0;
                overlapped.Anonymous.Anonymous.OffsetHigh = 0;
            }

            let mut bytes_read = 0u32;
            let read_ok = if read_pending {
                Err(windows::core::Error::from_win32())
            } else {
                unsafe {
                    ReadFile(
                        tablet.handle,
                        Some(&mut buf[..tablet.input_len]),
                        Some(&mut bytes_read),
                        Some(&mut overlapped),
                    )
                }
            };

            let got_data = match read_ok {
                Ok(()) => {
                    read_pending = false;
                    true
                }
                Err(_) => {
                    let is_pending = read_pending || unsafe { GetLastError() } == ERROR_IO_PENDING;
                    if is_pending {
                        read_pending = true;
                        let wait_us: Option<i64> = if rs_pacing {
                            let now = qpc_now();
                            let step_qpc = (qpc_freq_f64 / fast.rs_target_hz.clamp(60, 1000) as f64)
                                .max(1.0) as i64;
                            if next_rs_tick_qpc <= 0 || now - next_rs_tick_qpc > step_qpc * 4 {
                                next_rs_tick_qpc = now + step_qpc;
                            }
                            let rem_us = (next_rs_tick_qpc - now) as f64 / qpc_freq_f64 * 1_000_000.0;
                            if rem_us <= 150.0 {
                                Some(0)
                            } else {
                                Some((rem_us as i64).clamp(150, 8_000))
                            }
                        } else if dr_armed {
                            let now_sec = qpc_now() as f64 / qpc_freq_f64;
                            let rem_us = (drop_rescue.last_t()
                                + fast.dr_trigger_ms as f64 * 0.001
                                - now_sec)
                                * 1_000_000.0;
                            if rem_us <= 150.0 {
                                Some(0)
                            } else {
                                Some((rem_us as i64).clamp(150, 4_000))
                            }
                        } else {
                            None
                        };

                        let event_ready = match wait_us {
                            Some(0) => unsafe { WaitForSingleObject(event, 0) == WAIT_OBJECT_0 },
                            Some(us) => wait_event_or_timer_us(event, pace_timer, us),
                            None => unsafe { WaitForSingleObject(event, 200) == WAIT_OBJECT_0 },
                        };

                        if event_ready {
                            read_pending = false;
                            unsafe {
                                GetOverlappedResult(
                                    tablet.handle,
                                    &overlapped,
                                    &mut bytes_read,
                                    false,
                                )
                                .is_ok()
                            }
                        } else {
                            let now = qpc_now();
                            let device_change =
                                state.rescan_requested.swap(false, Ordering::AcqRel);
                            // Avoid running SetupDiGetClassDevsW on the TIME_CRITICAL thread while actively
                            // receiving packets; WM_DEVICECHANGE still triggers immediate disconnect checks.
                            let is_idle = last_report_qpc == 0
                                || (now - last_report_qpc) as f64 / qpc_freq_f64 >= 0.25;
                            if device_change
                                || (is_idle
                                    && (now - last_presence_check_qpc) as f64 / qpc_freq_f64 >= 1.0)
                            {
                                last_presence_check_qpc = now;
                                if !is_hid_device_path_present(&tablet.device_path) {
                                    break;
                                }
                            }
                            if rs_pacing {
                                // Emit resampled cursor position on exact QPC tick cadence
                                if last_rs_pkt_qpc > 0
                                    && (now - last_rs_pkt_qpc) as f64 / qpc_freq_f64 > 0.025
                                {
                                    resampler.reset();
                                    next_rs_tick_qpc = 0;
                                } else {
                                    let step_qpc =
                                        (qpc_freq_f64 / fast.rs_target_hz.clamp(60, 1000) as f64)
                                            .max(1.0) as i64;
                                    if now >= next_rs_tick_qpc {
                                        let now_sec = now as f64 / qpc_freq_f64;
                                        if let Some((rx, ry)) = resampler.sample(
                                            now_sec,
                                            fast.rs_extra_buffer_ms,
                                            fast.rs_prediction,
                                        ) {
                                            let (rdx, rdy, _) = fast.raw_to_abs(rx, ry);
                                            injector.send_abs(
                                                rdx,
                                                rdy,
                                                rs_want_left,
                                                rs_want_right,
                                            );
                                        }
                                        next_rs_tick_qpc += step_qpc;
                                        if next_rs_tick_qpc <= now {
                                            next_rs_tick_qpc = now + step_qpc;
                                        }
                                    } else {
                                        std::hint::spin_loop();
                                    }
                                }
                            } else if dr_armed {
                                let now_sec = now as f64 / qpc_freq_f64;
                                if let Some((rx, ry)) =
                                    drop_rescue.try_rescue(now_sec, fast.dr_trigger_ms)
                                {
                                    let (rdx, rdy, _) = fast.raw_to_abs(rx, ry);
                                    injector.send_abs(rdx, rdy, rs_want_left, rs_want_right);
                                    state.gaps_filled.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                            if (now - last_report_qpc) as f64 / qpc_freq_f64 > 0.25 {
                                state.polling_hz_x10.store(0, Ordering::Relaxed);
                                state.pen_in_range.store(false, Ordering::Relaxed);
                                resampler.reset();
                                drop_rescue.reset();
                                spike_guard.reset();
                                radial_follow.reset();
                            }
                            if timer_res_active
                                && (now - last_activity_qpc) as f64 / qpc_freq_f64 >= 3.0
                            {
                                set_timer_res(nt_set_timer, &mut timer_res_active, false);
                            }
                            continue;
                        }
                    } else {
                        // Device disconnected or fatal HID error
                        break;
                    }
                }
            };

            if !got_data || bytes_read == 0 {
                break;
            }

            let track_telemetry = state.ui_visible.load(Ordering::Relaxed);
            let track_diag = track_telemetry && state.diag_active.load(Ordering::Relaxed);
            let track_preview = track_telemetry && state.filter_preview_active.load(Ordering::Relaxed);
            let want_cal = state.cal_active.load(Ordering::Relaxed);
            let need_qpc = track_telemetry
                || fast.ac_enabled
                || fast.rs_enabled
                || fast.sg_enabled
                || fast.dr_enabled
                || fast.rf_enabled
                || want_cal
                || fast.area_drop_alert;
            let t0 = if need_qpc { qpc_now() } else { 0 };

            if want_cal && !calibrator.active {
                calibrator.start();
                cal_start_qpc = t0;
                cal_last_qpc = t0;
                state.cal_phase.store(1, Ordering::Relaxed);
            } else if !want_cal && calibrator.active {
                calibrator.active = false;
                state.cal_phase.store(0, Ordering::Relaxed);
            }

            match parser.parse(&buf[..bytes_read as usize]) {
                ParsedReport::Tablet {
                    mut x,
                    mut y,
                    pressure,
                    btn1,
                    btn2,
                    near_proximity,
                    hover_distance,
                    ..
                } => {
                    last_activity_qpc = if t0 != 0 { t0 } else { qpc_now() };
                    if !timer_res_active {
                        set_timer_res(nt_set_timer, &mut timer_res_active, true);
                    }
                    let raw_mm_x = x * fast.sx_mm;
                    let raw_mm_y = y * fast.sy_mm;

                    // 3-stage Auto-Calibrate (2s still, 2s pause, 2s move)
                    if calibrator.active {
                        let elapsed_s = ((t0 - cal_start_qpc) as f64 / qpc_freq_f64) as f32;
                        let dt_cal = ((t0 - cal_last_qpc) as f64 / qpc_freq_f64) as f32;
                        cal_last_qpc = t0;
                        let (phase, pct, done) = calibrator.push(raw_mm_x, raw_mm_y, elapsed_s, dt_cal);
                        state.cal_phase.store(phase, Ordering::Relaxed);
                        state.cal_progress_pct.store(pct, Ordering::Relaxed);
                        if done {
                            let (mc, bt) = calibrator.finish();
                            *state.cal_result.lock() = Some((mc, bt));
                            state.cal_active.store(false, Ordering::Release);
                            state.cal_phase.store(0, Ordering::Relaxed);
                            state.cal_progress_pct.store(100, Ordering::Relaxed);
                        }
                    }

                    // Hover lift-off & coordinate teleport spike guard (~5 ns, 0 ms normal delay)
                    if fast.sg_enabled && !track_diag {
                        let dt_sg = if last_sg_qpc > 0 {
                            ((t0 - last_sg_qpc) as f64 / qpc_freq_f64) as f32
                        } else {
                            0.001
                        };
                        last_sg_qpc = t0;
                        if spike_guard
                            .process(
                                raw_mm_x,
                                raw_mm_y,
                                dt_sg,
                                fast.sg_entry_skip,
                                fast.sg_max_jump_mm,
                            )
                            .is_none()
                        {
                            state.spikes_blocked.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                    } else {
                        last_sg_qpc = 0;
                    }

                    // 1-Euro anti-chatter filter
                    let mut filt_mm_x = raw_mm_x;
                    let mut filt_mm_y = raw_mm_y;
                    if fast.ac_enabled {
                        let dt = if last_filter_qpc > 0 {
                            ((t0 - last_filter_qpc) as f64 / qpc_freq_f64) as f32
                        } else {
                            0.001
                        };
                        last_filter_qpc = t0;
                        let (fx, fy) = one_euro.filter(
                            raw_mm_x,
                            raw_mm_y,
                            dt,
                            fast.ac_min_cutoff,
                            fast.ac_beta,
                        );
                        filt_mm_x = fx;
                        filt_mm_y = fy;
                        x = fx * fast.inv_sx_mm;
                        y = fy * fast.inv_sy_mm;
                    } else {
                        last_filter_qpc = 0;
                    }

                    // Rate-independent Radial Follow Smoothing (~15 ns, 0 GC)
                    if fast.rf_enabled {
                        let dt_rf = if last_rf_qpc > 0 {
                            ((t0 - last_rf_qpc) as f64 / qpc_freq_f64) as f32
                        } else {
                            0.001
                        };
                        last_rf_qpc = t0;
                        let (rx_mm, ry_mm) = radial_follow.filter(
                            filt_mm_x,
                            filt_mm_y,
                            dt_rf,
                            fast.rf_inner_r,
                            fast.rf_outer_r,
                            fast.rf_smoothing,
                        );
                        filt_mm_x = rx_mm;
                        filt_mm_y = ry_mm;
                        x = rx_mm * fast.inv_sx_mm;
                        y = ry_mm * fast.inv_sy_mm;
                    } else {
                        last_rf_qpc = 0;
                    }

                    // Run optional OTD .NET plugin pipeline (zero overhead if no plugins active)
                    if state.plugin_host.has_active_plugins() {
                        let (px, py) = state.plugin_host.process_report(
                            x,
                            y,
                            pressure,
                            (btn1 as u32) | ((btn2 as u32) << 1),
                        );
                        x = px;
                        y = py;
                    }

                    let (dx, dy, in_area) = fast.raw_to_abs(x, y);

                    // Lock-free OBS overlay feed (~1 ns idle, ~5 ns streaming, 0 ns when disabled)
                    if fast.overlay_active && state.overlay.has_clients() {
                        let (ox, oy) = if fast.overlay_area_only {
                            fast.raw_to_norm_area(x, y)
                        } else {
                            (x * fast.inv_max_x, y * fast.inv_max_y)
                        };
                        let op = if fast.overlay_show_pressure {
                            pressure as f32 * fast.inv_max_pressure
                        } else {
                            0.0
                        };
                        state.overlay.push_sample(ox, oy, op);
                    }

                    // Pause pen cursor & clicks during 1000Hz Stability surface scan so sweeping edges never clicks anything
                    if track_diag {
                        injector.release_all();
                        resampler.reset();
                        drop_rescue.reset();
                    } else {
                        let want_left = fast.enable_tip_click && pressure >= fast.tip_threshold_raw;
                        let want_right = !fast.disable_pen_buttons && btn1;
                        if fast.rs_enabled {
                            let t_sec = t0 as f64 / qpc_freq_f64;
                            resampler.push(t_sec, x, y);
                            last_rs_pkt_qpc = t0;
                            let btn_changed =
                                want_left != rs_want_left || want_right != rs_want_right;
                            rs_want_left = want_left;
                            rs_want_right = want_right;
                            let bypassed_now = fast.rs_auto_bypass
                                && resampler.len() >= 2
                                && resampler.est_hz() >= fast.rs_target_hz as f32 * 0.95;
                            if bypassed_now || resampler.len() < 2 {
                                if fast.dr_enabled {
                                    drop_rescue.push(t_sec, x, y);
                                }
                                injector.send_abs(dx, dy, want_left, want_right);
                            } else if btn_changed {
                                // Click state changes fire immediately at 0ms extra delay
                                if let Some((rx, ry)) = resampler.sample(
                                    t_sec,
                                    fast.rs_extra_buffer_ms,
                                    fast.rs_prediction,
                                ) {
                                    let (rdx, rdy, _) = fast.raw_to_abs(rx, ry);
                                    injector.send_abs(rdx, rdy, want_left, want_right);
                                } else {
                                    injector.send_abs(dx, dy, want_left, want_right);
                                }
                            }
                        } else {
                            if resampler.len() > 0 {
                                resampler.reset();
                            }
                            if fast.dr_enabled {
                                rs_want_left = want_left;
                                rs_want_right = want_right;
                                drop_rescue.push(t0 as f64 / qpc_freq_f64, x, y);
                            }
                            injector.send_abs(dx, dy, want_left, want_right);
                        }
                    }

                    // Optional active-area drop logger (~20 ns cost; only logs when close to surface in clean tracking range)
                    let cur_click = (pressure > 0, btn1, btn2);
                    let click_edge = cur_click != alert_prev_click;
                    alert_prev_click = cur_click;
                    let close_hover =
                        pressure > 0 || hover_distance.map(|h| h <= 20).unwrap_or(true);
                    if fast.area_drop_alert
                        && !track_diag
                        && in_area
                        && near_proximity
                        && close_hover
                    {
                        if click_edge {
                            alert_stable_pkts = 0;
                        } else if last_alert_pkt_qpc > 0 {
                            let dt_ms = ((t0 - last_alert_pkt_qpc) as f64 / qpc_freq_f64 * 1000.0) as f32;
                            if dt_ms > 0.2 && dt_ms < 40.0 {
                                if alert_base_ms <= 0.0 {
                                    alert_base_ms = dt_ms;
                                    alert_stable_pkts = 1;
                                } else {
                                    let drop_thresh = (alert_base_ms * 2.2).max(2.3);
                                    if dt_ms > drop_thresh && dt_ms < (alert_base_ms * 10.0).max(25.0) {
                                        if alert_stable_pkts >= 8 {
                                            if let Some(mut log) = state.drop_log.try_lock() {
                                                log.record_drop(raw_mm_x, raw_mm_y, dt_ms, alert_base_ms);
                                            }
                                        }
                                    } else if dt_ms <= drop_thresh {
                                        alert_base_ms = alert_base_ms * 0.95 + dt_ms * 0.05;
                                        alert_stable_pkts = alert_stable_pkts.saturating_add(1);
                                    }
                                }
                            } else {
                                alert_stable_pkts = 0;
                            }
                        }
                        last_alert_pkt_qpc = t0;
                    } else {
                        last_alert_pkt_qpc = 0;
                        alert_stable_pkts = 0;
                    }

                    if track_diag {
                        if last_diag_qpc > 0 {
                            let dt_ms = ((t0 - last_diag_qpc) as f64 / qpc_freq_f64 * 1000.0) as f32;
                            if let Some(mut st) = state.stability.try_lock() {
                                st.push(
                                    dt_ms,
                                    raw_mm_x / info.width_mm.max(1.0),
                                    raw_mm_y / info.height_mm.max(1.0),
                                );
                            }
                        }
                        last_diag_qpc = t0;
                    } else {
                        last_diag_qpc = 0;
                    }

                    if track_preview {
                        if let (Some((prx, pry)), Some((pfx, pfy))) = (pv_prev_raw, pv_prev_filt) {
                            let rd = ((raw_mm_x - prx).powi(2) + (raw_mm_y - pry).powi(2)).sqrt();
                            let fd = ((filt_mm_x - pfx).powi(2) + (filt_mm_y - pfy).powi(2)).sqrt();
                            if rd > pv_peak_raw {
                                pv_peak_raw = rd;
                            }
                            if fd > pv_peak_filt {
                                pv_peak_filt = fd;
                            }
                        }
                        pv_prev_raw = Some((raw_mm_x, raw_mm_y));
                        pv_prev_filt = Some((filt_mm_x, filt_mm_y));
                        if pv_bucket_start_qpc == 0 {
                            pv_bucket_start_qpc = t0;
                        } else if ((t0 - pv_bucket_start_qpc) as f64 / qpc_freq_f64) >= 0.008 {
                            if let Some(mut buf) = state.filter_preview.try_lock() {
                                if buf.len() >= 160 {
                                    buf.pop_front();
                                }
                                buf.push_back((pv_peak_raw, pv_peak_filt));
                            }
                            pv_peak_raw = 0.0;
                            pv_peak_filt = 0.0;
                            pv_bucket_start_qpc = t0;
                        }
                    } else {
                        pv_prev_raw = None;
                        pv_prev_filt = None;
                        pv_bucket_start_qpc = 0;
                    }

                    if track_telemetry {
                        let t1 = qpc_now();
                        let proc_ns = (((t1 - t0) as f64 / qpc_freq_f64) * 1e9) as u32;
                        state.latency_ns.store(proc_ns, Ordering::Relaxed);

                        // Update live pen coordinates for UI preview
                        let mm_x = x * fast.sx_mm;
                        let mm_y = y * fast.sy_mm;
                        state
                            .pen_mm_x_x100
                            .store((mm_x.max(0.0) * 100.0) as u32, Ordering::Relaxed);
                        state
                            .pen_mm_y_x100
                            .store((mm_y.max(0.0) * 100.0) as u32, Ordering::Relaxed);
                        state.pen_in_range.store(true, Ordering::Relaxed);

                        // Measure live polling rate accurately for 100Hz..4000Hz+
                        report_count_window += 1;
                        let window_dt = (t0 - window_start_qpc) as f64 / qpc_freq_f64;
                        if window_dt >= 0.25 {
                            let inst_hz = (report_count_window as f64) / window_dt;
                            ema_hz = if ema_hz == 0.0 {
                                inst_hz
                            } else {
                                ema_hz * 0.5 + inst_hz * 0.5
                            };
                            state
                                .polling_hz_x10
                                .store((ema_hz * 10.0) as u32, Ordering::Relaxed);
                            report_count_window = 0;
                            window_start_qpc = t0;
                        }
                    }
                    if t0 != 0 {
                        last_report_qpc = t0;
                    }
                }
                ParsedReport::OutOfRange => {
                    injector.release_all();
                    one_euro.reset();
                    resampler.reset();
                    drop_rescue.reset();
                    spike_guard.reset();
                    radial_follow.reset();
                    rs_want_left = false;
                    rs_want_right = false;
                    next_rs_tick_qpc = 0;
                    last_rs_pkt_qpc = 0;
                    last_sg_qpc = 0;
                    last_rf_qpc = 0;
                    last_filter_qpc = 0;
                    last_diag_qpc = 0;
                    last_alert_pkt_qpc = 0;
                    alert_stable_pkts = 0;
                    if track_telemetry {
                        state.pen_in_range.store(false, Ordering::Relaxed);
                        state.polling_hz_x10.store(0, Ordering::Relaxed);
                    }
                }
                ParsedReport::Ignore => {}
            }
        }

        if read_pending {
            #[link(name = "kernel32")]
            extern "system" {
                fn CancelIoEx(h_file: *mut c_void, lp_overlapped: *const OVERLAPPED) -> i32;
            }
            unsafe {
                let _ = CancelIoEx(tablet.handle.0, &overlapped);
                let mut drained = 0u32;
                let _ = GetOverlappedResult(tablet.handle, &overlapped, &mut drained, true);
            }
        }
        if !event.is_invalid() {
            unsafe {
                let _ = CloseHandle(event);
            }
        }
        if pace_timer != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(pace_timer as *mut c_void));
            }
        }
        if !state.shutdown.load(Ordering::Relaxed) {
            state.log_event(format!("Disconnected: {}", info.name));
        }
        injector.release_all();
        state.is_connected.store(false, Ordering::Release);
        state.pen_in_range.store(false, Ordering::Release);
        state.polling_hz_x10.store(0, Ordering::Release);
        *state.connected_tablet.write() = None;
    }
    set_timer_res(nt_set_timer, &mut timer_res_active, false);
}

#[inline(always)]
fn set_timer_res(
    nt_set_timer: Option<unsafe extern "system" fn(u32, u8, *mut u32) -> i32>,
    active: &mut bool,
    enable: bool,
) {
    if *active == enable {
        return;
    }
    if let Some(f) = nt_set_timer {
        let mut current_res = 0u32;
        let status = unsafe { f(5000, enable as u8, &mut current_res) };
        if status >= 0 {
            *active = enable;
        }
    }
}

#[inline(always)]
fn qpc_now() -> i64 {
    let mut t = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
    }
    t
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateWaitableTimerExW(
        lp_timer_attributes: *const c_void,
        lp_timer_name: *const u16,
        dw_flags: u32,
        dw_desired_access: u32,
    ) -> isize;
    fn SetWaitableTimer(
        h_timer: isize,
        lp_due_time: *const i64,
        l_period: i32,
        pfn_completion_routine: *const c_void,
        lp_arg_to_completion_routine: *const c_void,
        f_resume: i32,
    ) -> i32;
    fn WaitForMultipleObjects(
        n_count: u32,
        lp_handles: *const isize,
        b_wait_all: i32,
        dw_milliseconds: u32,
    ) -> u32;
}

/// Creates a high-resolution waitable timer (Windows 10 1803+) for sub-ms pacing.
/// Returns 0 if unsupported, in which case callers fall back to millisecond waits.
fn create_high_res_timer() -> isize {
    const CREATE_WAITABLE_TIMER_HIGH_RESOLUTION: u32 = 0x0000_0002;
    const TIMER_ALL_ACCESS: u32 = 0x001F_0003;
    unsafe {
        let h = CreateWaitableTimerExW(
            null(),
            null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        );
        if h != 0 {
            h
        } else {
            CreateWaitableTimerExW(null(), null(), 0, TIMER_ALL_ACCESS)
        }
    }
}

/// Waits until either the overlapped HID event signals or `timeout_us` elapses.
/// Returns `true` if `event` signaled, `false` on timeout.
#[inline(always)]
fn wait_event_or_timer_us(event: HANDLE, timer: isize, timeout_us: i64) -> bool {
    if timer == 0 {
        let fallback_ms = ((timeout_us + 999) / 1000).clamp(1, 200) as u32;
        return unsafe { WaitForSingleObject(event, fallback_ms) == WAIT_OBJECT_0 };
    }
    // Negative due time = relative interval in 100ns units
    let due_100ns = -(timeout_us.max(1) * 10);
    unsafe {
        if SetWaitableTimer(timer, &due_100ns, 0, null(), null(), 0) == 0 {
            let fallback_ms = ((timeout_us + 999) / 1000).clamp(1, 200) as u32;
            return WaitForSingleObject(event, fallback_ms) == WAIT_OBJECT_0;
        }
        let handles = [event.0 as isize, timer];
        WaitForMultipleObjects(2, handles.as_ptr(), 0, 200) == WAIT_OBJECT_0.0
    }
}

fn send_init_reports(tablet: &OpenedTablet) {
    // Send FeatureInitReport(s) (e.g. Wacom CTL-472 [0x02, 0x02])
    for report in &tablet.spec.feature_init_reports {
        if report.is_empty() {
            continue;
        }
        let len = tablet.feature_len.max(report.len());
        let mut buf = vec![0u8; len];
        buf[..report.len()].copy_from_slice(report);
        unsafe {
            let _ = HidD_SetFeature(tablet.handle, buf.as_ptr() as *const c_void, buf.len() as u32);
        }
    }

    // Send OutputInitReport(s) if configured
    for report in &tablet.spec.output_init_reports {
        if report.is_empty() {
            continue;
        }
        let len = tablet.output_len.max(report.len());
        let mut buf = vec![0u8; len];
        buf[..report.len()].copy_from_slice(report);
        let mut written = 0u32;
        unsafe {
            let _ = WriteFile(tablet.handle, Some(&buf), Some(&mut written), None);
        }
    }
}

/// Checks whether a previously opened HID interface path is still present.
/// SetupDi is used instead of an IOCTL so a pending overlapped read cannot block
/// the check, which is important when a USB tablet is unplugged while idle.
fn is_hid_device_path_present(device_path: &str) -> bool {
    unsafe {
        let hid_guid = HidD_GetHidGuid();
        let Ok(dev_info) = SetupDiGetClassDevsW(
            Some(&hid_guid),
            PCWSTR(null()),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        ) else {
            return true;
        };

        let mut index = 0u32;
        let mut present = false;
        loop {
            let mut if_data = SP_DEVICE_INTERFACE_DATA::default();
            if_data.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(dev_info, None, &hid_guid, index, &mut if_data).is_err()
            {
                break;
            }
            index += 1;

            let mut required_size = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &if_data,
                None,
                0,
                Some(&mut required_size),
                None,
            );
            if (required_size as usize) < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() {
                continue;
            }

            let mut detail_buf = vec![0u32; (required_size as usize).div_ceil(4)];
            let detail_ptr = detail_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail_ptr).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &if_data,
                Some(detail_ptr),
                required_size,
                None,
                None,
            )
            .is_err()
            {
                continue;
            }

            let path_ptr = &(*detail_ptr).DevicePath[0] as *const u16;
            let header_size = (path_ptr as usize).saturating_sub(detail_ptr as usize);
            let max_chars = (required_size as usize).saturating_sub(header_size) / 2;
            let mut path_len = 0usize;
            while path_len < max_chars && *path_ptr.add(path_len) != 0 {
                path_len += 1;
            }
            if path_len == 0 {
                continue;
            }
            let current =
                String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, path_len));
            if current.eq_ignore_ascii_case(device_path) {
                present = true;
                break;
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(dev_info);
        present
    }
}

fn find_and_open_tablet(db: &TabletDatabase) -> Option<OpenedTablet> {
    unsafe {
        let hid_guid = HidD_GetHidGuid();
        let dev_info = SetupDiGetClassDevsW(
            Some(&hid_guid),
            PCWSTR(null()),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
        .ok()?;

        let mut index = 0u32;
        let mut found: Option<OpenedTablet> = None;

        loop {
            let mut if_data = SP_DEVICE_INTERFACE_DATA::default();
            if_data.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(dev_info, None, &hid_guid, index, &mut if_data).is_err() {
                break;
            }
            index += 1;

            let mut required_size = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &if_data,
                None,
                0,
                Some(&mut required_size),
                None,
            );
            if (required_size as usize) < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() {
                continue;
            }

            let mut detail_buf = vec![0u32; (required_size as usize).div_ceil(4)];
            let detail_ptr = detail_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail_ptr).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;

            if SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &if_data,
                Some(detail_ptr),
                required_size,
                None,
                None,
            )
            .is_err()
            {
                continue;
            }

            let path_ptr = &(*detail_ptr).DevicePath[0] as *const u16;
            let header_size = (path_ptr as usize).saturating_sub(detail_ptr as usize);
            let max_chars = (required_size as usize).saturating_sub(header_size) / 2;
            let mut path_len = 0usize;
            while path_len < max_chars && *path_ptr.add(path_len) != 0 {
                path_len += 1;
            }
            if path_len == 0 {
                continue;
            }
            let device_path =
                String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, path_len));
            let handle = match CreateFileW(
                PCWSTR(path_ptr),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            ) {
                Ok(h) if !h.is_invalid() => h,
                _ => continue,
            };

            let mut attrs = HIDD_ATTRIBUTES {
                Size: size_of::<HIDD_ATTRIBUTES>() as u32,
                ..Default::default()
            };
            if !HidD_GetAttributes(handle, &mut attrs).as_bool() {
                let _ = CloseHandle(handle);
                continue;
            }

            let mut preparsed = PHIDP_PREPARSED_DATA::default();
            if !HidD_GetPreparsedData(handle, &mut preparsed).as_bool() {
                let _ = CloseHandle(handle);
                continue;
            }

            let mut caps = HIDP_CAPS::default();
            let caps_ok = HidP_GetCaps(preparsed, &mut caps).is_ok();
            let _ = HidD_FreePreparsedData(preparsed);

            if !caps_ok {
                let _ = CloseHandle(handle);
                continue;
            }

            if let Some((profile, spec)) =
                db.find_match(attrs.VendorID, attrs.ProductID, caps.InputReportByteLength)
            {
                found = Some(OpenedTablet {
                    handle,
                    profile: profile.clone(),
                    spec: spec.clone(),
                    input_len: caps.InputReportByteLength as usize,
                    output_len: caps.OutputReportByteLength as usize,
                    feature_len: caps.FeatureReportByteLength as usize,
                    device_path,
                });
                break;
            }

            let _ = CloseHandle(handle);
        }

        let _ = SetupDiDestroyDeviceInfoList(dev_info);
        found
    }
}
