use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS,
    HDC, HMONITOR, MONITORINFOEXW,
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
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub refresh_hz: u32,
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
            let mut dm = DEVMODEW::default();
            dm.dmSize = size_of::<DEVMODEW>() as u16;
            let refresh_hz = if EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
            )
            .as_bool()
                && dm.dmDisplayFrequency >= 30
                && dm.dmDisplayFrequency <= 1000
            {
                dm.dmDisplayFrequency
            } else {
                60
            };
            list.push(MonitorInfo {
                index: idx,
                name,
                left: r.left,
                top: r.top,
                width,
                height,
                refresh_hz,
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
            left: vd.left,
            top: vd.top,
            width: vd.width,
            height: vd.height,
            refresh_hz: 60,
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

/// Stateful absolute mouse injector using Win32 SendInput.
pub struct MouseInjector {
    left_down: bool,
    right_down: bool,
    last_dx: i32,
    last_dy: i32,
    has_last: bool,
}

impl MouseInjector {
    pub fn new() -> Self {
        Self {
            left_down: false,
            right_down: false,
            last_dx: 0,
            last_dy: 0,
            has_last: false,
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

        unsafe {
            SendInput(&[input], size_of::<INPUT>() as i32);
        }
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
        unsafe {
            SendInput(&[input], size_of::<INPUT>() as i32);
        }
    }
}
