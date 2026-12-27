use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD,
};

#[derive(Debug, Clone)]
pub struct LatencyCheckItem {
    pub label: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct LatencyScanReport {
    pub scanned: bool,
    pub items: Vec<LatencyCheckItem>,
}

/// Runs a fast (<2 ms) native Win32 scan for common Windows tablet latency traps.
/// Never touches the 1000Hz HID thread.
pub fn run_latency_scan() -> LatencyScanReport {
    let mut items = Vec::with_capacity(4);

    // 1. Conflicting / duplicate tablet drivers running in background
    let conflicts = find_conflicting_drivers();
    if conflicts.is_empty() {
        items.push(LatencyCheckItem {
            label: "Duplicate tablet drivers".to_string(),
            ok: true,
            detail: "None running".to_string(),
        });
    } else {
        items.push(LatencyCheckItem {
            label: "Duplicate tablet drivers".to_string(),
            ok: false,
            detail: format!("Running: {}", conflicts.join(", ")),
        });
    }

    // 2. USB Selective Suspend global policy check
    let usb_suspend = is_usb_selective_suspend_enabled();
    items.push(LatencyCheckItem {
        label: "USB power saving".to_string(),
        ok: !usb_suspend,
        detail: if usb_suspend {
            "USB Selective Suspend enabled (disable in Power Options)".to_string()
        } else {
            "Off".to_string()
        },
    });

    LatencyScanReport {
        scanned: true,
        items,
    }
}

fn find_conflicting_drivers() -> Vec<String> {
    const KNOWN: &[&str] = &[
        "opentabletdriver.daemon.exe",
        "opentabletdriver.ux.wpf.exe",
        "wacom_tablet.exe",
        "wacom_tabletuser.exe",
        "tabletservicewacom.exe",
        "tabletservicepen.exe",
        "wacomhost.exe",
        "pen_tablet.exe",
        "pentablet.exe",
        "xppentablet.exe",
        "huiontablet.exe",
        "huiontabletcore.exe",
        "huionserver.exe",
        "pentabletservice.exe",
        "gaomontablet.exe",
        "vktablet.exe",
        "veikktablet.exe",
        "tabletdrivergui.exe",
        "tabletdriverservice.exe",
        "osupoint.exe",
    ];
    let mut found = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W::default();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                let lower = name.to_ascii_lowercase();
                if KNOWN.iter().any(|&k| k == lower) && !found.iter().any(|f: &String| f.eq_ignore_ascii_case(&name)) {
                    found.push(name);
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    found
}

fn is_usb_selective_suspend_enabled() -> bool {
    // 1) Check global override HKLM\SYSTEM\CurrentControlSet\Services\USB\DisableSelectiveSuspend (1 = disabled)
    let subkey: Vec<u16> = "SYSTEM\\CurrentControlSet\\Services\\USB\0"
        .encode_utf16()
        .collect();
    let val_name: Vec<u16> = "DisableSelectiveSuspend\0".encode_utf16().collect();
    if query_hklm_dword(&subkey, &val_name) == Some(1) {
        return false;
    }

    // 2) Check active Windows power scheme's USB Selective Suspend setting (ACSettingIndex: 1 = enabled, 0 = disabled)
    let ps_root: Vec<u16> =
        "SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes\0"
            .encode_utf16()
            .collect();
    let active_val: Vec<u16> = "ActivePowerScheme\0".encode_utf16().collect();
    if let Some(guid) = query_hklm_string(&ps_root, &active_val) {
        let usb_path = format!(
            "SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes\\{}\\2a737441-1930-4402-8d77-b2bebba308a3\\48e6b7a6-50f5-4782-a5d4-53bb8f07e226\0",
            guid
        );
        let usb_w: Vec<u16> = usb_path.encode_utf16().collect();
        let ac_w: Vec<u16> = "ACSettingIndex\0".encode_utf16().collect();
        if let Some(v) = query_hklm_dword(&usb_w, &ac_w) {
            return v != 0;
        }
    }
    false
}

fn query_hklm_dword(subkey: &[u16], val_name: &[u16]) -> Option<u32> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut val_type = REG_DWORD;
        let mut data = 0u32;
        let mut size = size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            Some(&mut val_type),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok { Some(data) } else { None }
    }
}

fn query_hklm_string(subkey: &[u16], val_name: &[u16]) -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut buf = [0u16; 128];
        let mut size = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !ok {
            return None;
        }
        let chars = (size as usize / 2).min(buf.len());
        let len = buf[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}
