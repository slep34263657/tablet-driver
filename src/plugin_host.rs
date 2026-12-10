use crate::config::PluginEntryConfig;
use libloading::Library;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginPropertyDesc {
    pub name: String,
    pub label: String,
    pub kind: String, // "float" | "int" | "bool" | "string"
    pub default_value: String,
    pub min: f32,
    pub max: f32,
    pub unit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub type_name: String,
    pub display_name: String,
    pub position: String,
    pub properties: Vec<PluginPropertyDesc>,
}

type FnSetTabletSpecs = unsafe extern "system" fn(f32, f32, f32, f32, u32);
type FnScanPlugins = unsafe extern "system" fn(*const c_char, *mut c_char, c_int) -> c_int;
type FnConfigurePipeline = unsafe extern "system" fn(*const c_char) -> c_int;
type FnProcessReport =
    unsafe extern "system" fn(f32, f32, u32, u32, *mut f32, *mut f32) -> c_int;

// hostfxr C API types
type HostfxrHandle = *mut c_void;
type HostfxrInitRuntimeConfigFn = unsafe extern "C" fn(
    runtime_config_path: *const u16,
    parameters: *const c_void,
    host_context_handle: *mut HostfxrHandle,
) -> i32;
type HostfxrGetRuntimeDelegateFn = unsafe extern "C" fn(
    host_context_handle: HostfxrHandle,
    delegate_type: i32,
    delegate: *mut *mut c_void,
) -> i32;
type LoadAssemblyAndGetFnPtr = unsafe extern "system" fn(
    assembly_path: *const u16,
    type_name: *const u16,
    method_name: *const u16,
    delegate_type_name: *const u16,
    reserved: *mut c_void,
    delegate: *mut *mut c_void,
) -> i32;

const HDT_LOAD_ASSEMBLY_AND_GET_FUNCTION_POINTER: i32 = 5;
const UNMANAGEDCALLERSONLY_METHOD: *const u16 = usize::MAX as *const u16;

struct LoadedBridge {
    _lib: Library,
    set_tablet_specs: FnSetTabletSpecs,
    scan_plugins: FnScanPlugins,
    configure_pipeline: FnConfigurePipeline,
    process_report: FnProcessReport,
}

unsafe impl Send for LoadedBridge {}
unsafe impl Sync for LoadedBridge {}

pub struct PluginHost {
    bridge: Mutex<Option<LoadedBridge>>,
    /// Lock-free hot-path function pointer (null when no OTD plugins are active -> 0 overhead!)
    hot_process_fn: AtomicPtr<c_void>,
    active: AtomicBool,
    discovered: Mutex<Vec<PluginDescriptor>>,
    last_error: Mutex<Option<String>>,
    cached_specs: Mutex<Option<(f32, f32, f32, f32, u32)>>,
}

impl PluginHost {
    pub fn new() -> Self {
        Self {
            bridge: Mutex::new(None),
            hot_process_fn: AtomicPtr::new(null_mut()),
            active: AtomicBool::new(false),
            discovered: Mutex::new(Vec::new()),
            last_error: Mutex::new(None),
            cached_specs: Mutex::new(None),
        }
    }

    pub fn plugins_dir() -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let p = dir.join("plugins");
                let _ = fs::create_dir_all(&p);
                return p;
            }
        }
        let p = PathBuf::from("plugins");
        let _ = fs::create_dir_all(&p);
        p
    }

    #[inline(always)]
    pub fn has_active_plugins(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn process_report(&self, x: f32, y: f32, pressure: u32, buttons: u32) -> (f32, f32) {
        let ptr = self.hot_process_fn.load(Ordering::Acquire);
        if ptr.is_null() {
            return (x, y);
        }
        let func: FnProcessReport = unsafe { std::mem::transmute(ptr) };
        let mut ox = x;
        let mut oy = y;
        unsafe {
            func(x, y, pressure, buttons, &mut ox, &mut oy);
        }
        (ox, oy)
    }

    pub fn set_tablet_specs(&self, width_mm: f32, height_mm: f32, max_x: f32, max_y: f32, max_pressure: u32) {
        *self.cached_specs.lock() = Some((width_mm, height_mm, max_x, max_y, max_pressure));
        if let Some(b) = self.bridge.lock().as_ref() {
            unsafe {
                (b.set_tablet_specs)(width_mm, height_mm, max_x, max_y, max_pressure);
            }
        }
    }

    pub fn discovered_plugins(&self) -> Vec<PluginDescriptor> {
        self.discovered.lock().clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    /// Scans `plugins/` for OTD `.dll` plugins. Only loads .NET if at least one `.dll` exists in `plugins/`.
    pub fn scan_plugins(&self) -> Result<Vec<PluginDescriptor>, String> {
        let dir = Self::plugins_dir();
        let has_dlls = has_any_dll(&dir);
        if !has_dlls {
            *self.discovered.lock() = Vec::new();
            self.active.store(false, Ordering::Release);
            self.hot_process_fn.store(null_mut(), Ordering::Release);
            *self.last_error.lock() = None;
            return Ok(Vec::new());
        }

        self.ensure_loaded()?;
        let guard = self.bridge.lock();
        let b = guard.as_ref().ok_or_else(|| "Bridge not loaded".to_string())?;

        if let Some((w, h, mx, my, mp)) = *self.cached_specs.lock() {
            unsafe { (b.set_tablet_specs)(w, h, mx, my, mp) };
        }

        let dir_str = dir.to_string_lossy().to_string();
        let c_dir = CString::new(dir_str).map_err(|e| e.to_string())?;
        let mut out_buf = vec![0u8; 256 * 1024];
        let written = unsafe {
            (b.scan_plugins)(
                c_dir.as_ptr(),
                out_buf.as_mut_ptr() as *mut c_char,
                out_buf.len() as c_int,
            )
        };
        if written < 0 {
            let err = "Failed to scan OTD plugins".to_string();
            *self.last_error.lock() = Some(err.clone());
            return Err(err);
        }

        let json_str = std::str::from_utf8(&out_buf[..written as usize])
            .map_err(|e| e.to_string())?;
        let list: Vec<PluginDescriptor> =
            serde_json::from_str(json_str).map_err(|e| e.to_string())?;
        *self.discovered.lock() = list.clone();
        *self.last_error.lock() = None;
        Ok(list)
    }

    /// Configures the active OTD plugin chain. If none are enabled, clears the hot-path pointer (0 overhead).
    pub fn configure_pipeline(&self, entries: &[PluginEntryConfig]) -> Result<usize, String> {
        let any_enabled = entries.iter().any(|e| e.enabled);
        if !any_enabled {
            self.active.store(false, Ordering::Release);
            self.hot_process_fn.store(null_mut(), Ordering::Release);
            if let Some(b) = self.bridge.lock().as_ref() {
                let empty = CString::new("[]").unwrap();
                unsafe { (b.configure_pipeline)(empty.as_ptr()) };
            }
            return Ok(0);
        }

        self.ensure_loaded()?;
        let guard = self.bridge.lock();
        let b = guard.as_ref().ok_or_else(|| "Bridge not loaded".to_string())?;

        let json = serde_json::to_string(entries).map_err(|e| e.to_string())?;
        let c_json = CString::new(json).map_err(|e| e.to_string())?;
        let count = unsafe { (b.configure_pipeline)(c_json.as_ptr()) };
        if count < 0 {
            let err = "Failed to configure OTD plugin pipeline".to_string();
            *self.last_error.lock() = Some(err.clone());
            return Err(err);
        }

        if count > 0 {
            self.hot_process_fn
                .store(b.process_report as *mut c_void, Ordering::Release);
            self.active.store(true, Ordering::Release);
        } else {
            self.active.store(false, Ordering::Release);
            self.hot_process_fn.store(null_mut(), Ordering::Release);
        }
        *self.last_error.lock() = None;
        Ok(count as usize)
    }

    fn ensure_loaded(&self) -> Result<(), String> {
        let mut guard = self.bridge.lock();
        if guard.is_some() {
            return Ok(());
        }

        let bridge_dll = find_bridge_file("OtdBridge.dll")
            .ok_or_else(|| "OtdBridge.dll not found in bridge/ folder".to_string())?;
        let runtime_cfg = find_bridge_file("OtdBridge.runtimeconfig.json")
            .ok_or_else(|| "OtdBridge.runtimeconfig.json not found in bridge/ folder".to_string())?;
        let hostfxr_path = find_hostfxr_dll()
            .ok_or_else(|| ".NET 8+ runtime (hostfxr.dll) not found".to_string())?;

        unsafe {
            let lib = Library::new(&hostfxr_path)
                .map_err(|e| format!("Failed to load hostfxr.dll: {e}"))?;

            let init_fn: libloading::Symbol<HostfxrInitRuntimeConfigFn> = lib
                .get(b"hostfxr_initialize_for_runtime_config\0")
                .map_err(|e| e.to_string())?;
            let get_delegate_fn: libloading::Symbol<HostfxrGetRuntimeDelegateFn> = lib
                .get(b"hostfxr_get_runtime_delegate\0")
                .map_err(|e| e.to_string())?;

            let cfg_w = to_wide(&runtime_cfg.to_string_lossy());
            let mut ctx: HostfxrHandle = null_mut();
            let rc = init_fn(cfg_w.as_ptr(), null_mut(), &mut ctx);
            if rc < 0 || ctx.is_null() {
                return Err(format!("hostfxr_initialize_for_runtime_config failed: 0x{rc:08x}"));
            }

            let mut load_fn_ptr: *mut c_void = null_mut();
            let rc = get_delegate_fn(ctx, HDT_LOAD_ASSEMBLY_AND_GET_FUNCTION_POINTER, &mut load_fn_ptr);
            if rc < 0 || load_fn_ptr.is_null() {
                return Err(format!("hostfxr_get_runtime_delegate failed: 0x{rc:08x}"));
            }

            let load_fn: LoadAssemblyAndGetFnPtr = std::mem::transmute(load_fn_ptr);
            let dll_w = to_wide(&bridge_dll.to_string_lossy());
            let type_w = to_wide("OtdBridge.Bridge, OtdBridge");

            let get_method = |name: &str| -> Result<*mut c_void, String> {
                let name_w = to_wide(name);
                let mut fn_ptr: *mut c_void = null_mut();
                let r = load_fn(
                    dll_w.as_ptr(),
                    type_w.as_ptr(),
                    name_w.as_ptr(),
                    UNMANAGEDCALLERSONLY_METHOD,
                    null_mut(),
                    &mut fn_ptr,
                );
                if r < 0 || fn_ptr.is_null() {
                    Err(format!("Failed to bind OtdBridge.{name}: 0x{r:08x}"))
                } else {
                    Ok(fn_ptr)
                }
            };

            let set_tablet_specs: FnSetTabletSpecs =
                std::mem::transmute(get_method("SetTabletSpecs")?);
            let scan_plugins: FnScanPlugins = std::mem::transmute(get_method("ScanPlugins")?);
            let configure_pipeline: FnConfigurePipeline =
                std::mem::transmute(get_method("ConfigurePipeline")?);
            let process_report: FnProcessReport =
                std::mem::transmute(get_method("ProcessReport")?);

            *guard = Some(LoadedBridge {
                _lib: lib,
                set_tablet_specs,
                scan_plugins,
                configure_pipeline,
                process_report,
            });
            Ok(())
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn has_any_dll(dir: &Path) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&d) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case("dll")).unwrap_or(false) {
                    return true;
                }
            }
        }
    }
    false
}

fn find_bridge_file(name: &str) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            dirs.push(p.join("bridge"));
            if let Some(pp) = p.parent() {
                dirs.push(pp.join("bridge"));
                if let Some(ppp) = pp.parent() {
                    dirs.push(ppp.join("bridge"));
                }
            }
        }
    }
    dirs.push(PathBuf::from("bridge"));

    for d in dirs {
        let candidate = d.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_hostfxr_dll() -> Option<PathBuf> {
    let base = PathBuf::from(r"C:\Program Files\dotnet\host\fxr");
    let entries = fs::read_dir(&base).ok()?;
    let mut versions: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            let dll = p.join("hostfxr.dll");
            if dll.is_file() {
                let ver_nums: Vec<u32> = e
                    .file_name()
                    .to_string_lossy()
                    .split('.')
                    .filter_map(|s| s.parse::<u32>().ok())
                    .collect();
                versions.push((ver_nums, dll));
            }
        }
    }
    versions.sort_by(|a, b| b.0.cmp(&a.0));
    versions.into_iter().next().map(|(_, p)| p)
}
