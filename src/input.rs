use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    CDS_UPDATEREGISTRY, DEVMODEW, DEVMODE_DISPLAY_ORIENTATION, DISP_CHANGE_SUCCESSFUL,
    DMDO_180, DMDO_270, DMDO_90, DMDO_DEFAULT, DM_DISPLAYORIENTATION, DM_PELSHEIGHT,
    DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub index: usize,
    #[allow(dead_code)]
    pub name: String,
    pub device_name: String,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub refresh_hz: u32,
    pub orientation_deg: u32,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct VirtualDesktop {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

pub fn get_virtual_desktop() -> VirtualDesktop {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        VirtualDesktop {
            left,
            top,
            width,
            height,
        }
    }
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe extern "system" fn callback(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
            let r = info.monitorInfo.rcMonitor;
            let is_primary = (info.monitorInfo.dwFlags & 1) != 0;
            let idx = list.len();
            let width = (r.right - r.left).max(1);
            let height = (r.bottom - r.top).max(1);
            let name = if is_primary {
                format!("Display {} ({}x{}, Primary)", idx + 1, width, height)
            } else {
                format!("Display {} ({}x{})", idx + 1, width, height)
            };
            let dev_len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let device_name = String::from_utf16_lossy(&info.szDevice[..dev_len]);
            let mut dm = DEVMODEW::default();
            dm.dmSize = size_of::<DEVMODEW>() as u16;
            let got_mode = EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
            )
            .as_bool();
            let refresh_hz = if got_mode
                && dm.dmDisplayFrequency >= 30
                && dm.dmDisplayFrequency <= 1000
            {
                dm.dmDisplayFrequency
            } else {
                60
            };
            let orientation_deg = if got_mode {
                match dm.Anonymous1.Anonymous2.dmDisplayOrientation {
                    DMDO_90 => 90,
                    DMDO_180 => 180,
                    DMDO_270 => 270,
                    _ => 0,
                }
            } else {
                0
            };
            list.push(MonitorInfo {
                index: idx,
                name,
                device_name,
                left: r.left,
                top: r.top,
                width,
                height,
                refresh_hz,
                orientation_deg,
                is_primary,
            });
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(callback),
            LPARAM(&mut list as *mut Vec<MonitorInfo> as isize),
        );
    }

    if list.is_empty() {
        let vd = get_virtual_desktop();
        list.push(MonitorInfo {
            index: 0,
            name: format!("Display 1 ({}x{})", vd.width, vd.height),
            device_name: String::new(),
            left: vd.left,
            top: vd.top,
            width: vd.width,
            height: vd.height,
            refresh_hz: 60,
            orientation_deg: 0,
            is_primary: true,
        });
    } else {
        // Keep Windows primary monitor as Display 1 (index 0), then order others left-to-right.
        list.sort_by_key(|m| (!m.is_primary, m.left, m.top));
        for (i, m) in list.iter_mut().enumerate() {
            m.index = i;
            m.name = if m.is_primary {
                format!("Display {} ({}x{}, Primary)", i + 1, m.width, m.height)
            } else {
                format!("Display {} ({}x{})", i + 1, m.width, m.height)
            };
        }
    }
    list
}

/// Rotates a specific Windows monitor (`device_name`, e.g. `\\.\DISPLAY1`) to 0, 90, 180, or 270 degrees.
/// Returns `Ok(true)` if orientation changed, `Ok(false)` if already at `target_deg`.
pub fn set_monitor_rotation(device_name: &str, target_deg: u32) -> Result<bool, String> {
    if device_name.is_empty() {
        return Err("No display device name".to_string());
    }
    let target_dmdo: DEVMODE_DISPLAY_ORIENTATION = match target_deg % 360 {
        0 => DMDO_DEFAULT,
        90 => DMDO_90,
        180 => DMDO_180,
        270 => DMDO_270,
        other => return Err(format!("Unsupported rotation {other}")),
    };
    let dev_w: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut dm = DEVMODEW::default();
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        if !EnumDisplaySettingsW(PCWSTR(dev_w.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool()
        {
            return Err("Failed to query display settings".to_string());
        }
        let cur_dmdo = dm.Anonymous1.Anonymous2.dmDisplayOrientation;
        if cur_dmdo == target_dmdo {
            return Ok(false);
        }
        let cur_portrait = cur_dmdo == DMDO_90 || cur_dmdo == DMDO_270;
        let tgt_portrait = target_dmdo == DMDO_90 || target_dmdo == DMDO_270;
        if cur_portrait != tgt_portrait {
            std::mem::swap(&mut dm.dmPelsWidth, &mut dm.dmPelsHeight);
        }
        dm.Anonymous1.Anonymous2.dmDisplayOrientation = target_dmdo;
        dm.dmFields = DM_DISPLAYORIENTATION | DM_PELSWIDTH | DM_PELSHEIGHT;
        let res = ChangeDisplaySettingsExW(
            PCWSTR(dev_w.as_ptr()),
            Some(&dm),
            None,
            CDS_UPDATEREGISTRY,
            None,
        );
        if res == DISP_CHANGE_SUCCESSFUL {
            Ok(true)
        } else {
            Err(format!("ChangeDisplaySettingsExW returned {}", res.0))
        }
    }
}

/// Stateful absolute mouse injector using Win32 SendInput.
pub struct MouseInjector {
    left_down: bool,
    right_down: bool,
    last_dx: i32,
    last_dy: i32,
    has_last: bool,
    last_attach_attempt: Option<std::time::Instant>,
}

impl MouseInjector {
    pub fn new() -> Self {
        Self {
            left_down: false,
            right_down: false,
            last_dx: 0,
            last_dy: 0,
            has_last: false,
            last_attach_attempt: None,
        }
    }

    /// Injects pre-normalized [0, 65535] absolute mouse movement + button edge transitions.
    /// Skips the SendInput kernel syscall completely when state is unchanged.
    #[inline(always)]
    pub fn send_abs(&mut self, dx: i32, dy: i32, want_left: bool, want_right: bool) {
        if self.has_last
            && dx == self.last_dx
            && dy == self.last_dy
            && want_left == self.left_down
            && want_right == self.right_down
        {
            return;
        }
        self.last_dx = dx;
        self.last_dy = dy;
        self.has_last = true;

        let mut flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;

        if want_left != self.left_down {
            flags |= if want_left {
                MOUSEEVENTF_LEFTDOWN
            } else {
                MOUSEEVENTF_LEFTUP
            };
            self.left_down = want_left;
        }
        if want_right != self.right_down {
            flags |= if want_right {
                MOUSEEVENTF_RIGHTDOWN
            } else {
                MOUSEEVENTF_RIGHTUP
            };
            self.right_down = want_right;
        }

        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };

        self.send_mouse_input(input);
    }

    #[inline(always)]
    pub fn release_all(&mut self) {
        self.has_last = false;
        if !self.left_down && !self.right_down {
            return;
        }
        let mut flags = windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS(0);
        if self.left_down {
            flags |= MOUSEEVENTF_LEFTUP;
            self.left_down = false;
        }
        if self.right_down {
            flags |= MOUSEEVENTF_RIGHTUP;
            self.right_down = false;
        }
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        self.send_mouse_input(input);
    }

    #[inline(always)]
    fn send_mouse_input(&mut self, input: INPUT) {
        unsafe {
            if SendInput(&[input], size_of::<INPUT>() as i32) == 0 {
                self.retry_after_desktop_attach(input);
            }
        }
    }

    /// Re-attaches at most every 200 ms so persistent UIPI blocks over elevated
    /// windows never hot-loop OpenInputDesktop/SetThreadDesktop at 1000Hz+.
    #[cold]
    fn retry_after_desktop_attach(&mut self, input: INPUT) {
        let now = std::time::Instant::now();
        if let Some(prev) = self.last_attach_attempt {
            if now.duration_since(prev) < std::time::Duration::from_millis(200) {
                return;
            }
        }
        self.last_attach_attempt = Some(now);
        if ensure_input_desktop_attached() {
            unsafe {
                let _ = SendInput(&[input], size_of::<INPUT>() as i32);
            }
        }
    }
}

/// Re-attaches the calling thread to the active input desktop so SendInput
/// recovers after UAC prompts, lock screens, or desktop switches.
/// Returns `true` only when the thread desktop was successfully updated.
#[cold]
fn ensure_input_desktop_attached() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn OpenInputDesktop(dw_flags: u32, f_inherit: i32, dw_desired_access: u32) -> isize;
        fn SetThreadDesktop(h_desktop: isize) -> i32;
        fn CloseDesktop(h_desktop: isize) -> i32;
    }

    // DESKTOP_READOBJECTS (0x0001) | DESKTOP_WRITEOBJECTS (0x0080) | DESKTOP_SWITCHDESKTOP (0x0100)
    const DESKTOP_ATTACH_ACCESS: u32 = 0x0181;
    unsafe {
        let h_desk = OpenInputDesktop(0, 0, DESKTOP_ATTACH_ACCESS);
        if h_desk == 0 {
            return false;
        }
        let ok = SetThreadDesktop(h_desk) != 0;
        let _ = CloseDesktop(h_desk);
        ok
    }
}
