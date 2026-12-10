pub mod theme;

use crate::brand::{APP_DISPLAY_NAME, WINDOW_CLASS_NAME};
use crate::config::{AccentPreset, AreaPreset, AreaRect, PluginEntryConfig, ThemeMode, UserConfig};
use crate::filter::{estimate_delays_ms, estimate_resampler_delay_ms};
use crate::pipeline::{SharedState, STABILITY_GRID_H, STABILITY_GRID_W};
use crate::plugin_host::{PluginDescriptor, PluginHost};
use crate::plugin_repo::{self, RepoPlugin};
use crate::tray::{set_run_at_startup, TrayIcon, CMD_TRAY_QUIT, CMD_TRAY_SHOW, WM_TRAYICON};
use crate::ui::theme::{parse_hex_rgb, Theme};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use windows::core::{PCWSTR, PCSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_CAPTION_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, CS_DBLCLKS, CW_USEDEFAULT, GWLP_USERDATA, HICON, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, ICON_BIG, IDC_ARROW, LR_DEFAULTCOLOR, MF_CHECKED, MF_STRING, MF_UNCHECKED, MSG,
    SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOW, TPM_LEFTALIGN, TPM_TOPALIGN, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY,
    WM_DEVICECHANGE, WM_DISPLAYCHANGE, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP,
    WM_SETICON, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

const TIMER_UI_REFRESH: usize = 1;
const TIMER_ALERT_CHECK: usize = 2;
const CMD_CANVAS_FLIP_PREVIEW: u32 = 1010;
const CMD_CANVAS_LOCK_AREA: u32 = 1013;
const CMD_CANVAS_LOCK_ASPECT: u32 = 1014;
const CMD_PRESET_OVERWRITE: u32 = 1011;
const CMD_PRESET_DELETE: u32 = 1012;
const CMD_DISPLAY_SET_ALL: u32 = 1020;
const CMD_DISPLAY_TOGGLE_OSU: u32 = 1021;
const CMD_CUSTOM_COLOR_DELETE: u32 = 1022;
const CMD_REPO_DELETE: u32 = 1023;
const CMD_DISPLAY_SET_MON_BASE: u32 = 1030;
const MAX_CUSTOM_COLORS: usize = 5;
const MAX_UNDO_STEPS: usize = 50;

/// Enables native Windows 10/11 dark mode for Win32 popup context menus (uxtheme ordinals 135 & 136).
fn enable_dark_context_menus() {
    unsafe {
        let dll: Vec<u16> = "uxtheme.dll\0".encode_utf16().collect();
        let Ok(hmod) = LoadLibraryW(PCWSTR(dll.as_ptr())) else {
            return;
        };
        // Ordinal 135: SetPreferredAppMode(int mode) -> 2 = ForceDark
        if let Some(proc) = GetProcAddress(hmod, PCSTR(135usize as *const u8)) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(proc);
            let _ = set_mode(2);
        }
        // Ordinal 136: FlushMenuThemes()
        if let Some(proc) = GetProcAddress(hmod, PCSTR(136usize as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(proc);
            flush();
        }
    }
}
const ICO_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.ico"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Area,
    Plugins,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluginView {
    Installed,
    Browse,
}

#[derive(Default)]
struct RepoUiState {
    loading: bool,
    loaded_once: bool,
    busy_folder: Option<String>,
    error: Option<String>,
    catalog: Vec<RepoPlugin>,
    need_rescan: bool,
    dirty: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AreaView {
    Tablet,
    Display,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AreaDragMode {
    None,
    Move,
}

#[derive(Debug, Clone)]
struct UndoEntry {
    tablet_area: AreaRect,
    display_area: AreaRect,
    lock_aspect_ratio: bool,
    monitor_index: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NumericField {
    Width,
    Height,
    PosX,
    PosY,
    Rotation,
}

#[derive(Debug, Clone)]
enum ActiveSlider {
    None,
    TipThreshold,
    AcMinCutoff {
        track_x: f32,
        track_w: f32,
    },
    AcBeta {
        track_x: f32,
        track_w: f32,
    },
    RsBuffer {
        track_x: f32,
        track_w: f32,
    },
    RsPrediction {
        track_x: f32,
        track_w: f32,
    },
    PluginProp {
        type_name: String,
        prop_name: String,
        min: f32,
        max: f32,
        is_int: bool,
        track_x: f32,
        track_w: f32,
    },
}

#[derive(Debug, Clone)]
enum HitAction {
    SwitchTab(Tab),
    WindowMinimize,
    WindowClose,
    SwitchAreaView(AreaView),
    ToggleAspectLock,
    CenterArea,
    FullArea,
    ImportOtd,
    CycleMonitor,
    FocusNumeric(NumericField),
    StartSavePreset,
    LoadPreset(usize),
    OpenPluginsFolder,
    RescanPlugins,
    SwitchPluginView(PluginView),
    RefreshRepo,
    FocusPluginSearch,
    StartAddRepo,
    RepoChipNoop(usize),
    InstallRepoPlugin(usize),
    UninstallRepoPlugin(usize),
    ToggleNativeAntiChatter,
    StartAcMinCutoffSlider {
        track_x: f32,
        track_w: f32,
    },
    StartAcBetaSlider {
        track_x: f32,
        track_w: f32,
    },
    ToggleAcPreview,
    ToggleAutoCalibrate,
    ToggleNativeResampler,
    SetResamplerTargetHz(u32),
    StartRsBufferSlider {
        track_x: f32,
        track_w: f32,
    },
    StartRsPredictionSlider {
        track_x: f32,
        track_w: f32,
    },
    ToggleRsAutoBypass,
    ToggleDiagTest,
    ResetDiagTest,
    ApplySafeZone,
    ToggleSafeZoneBlock,
    ToggleAreaDropAlert,
    TogglePlugin(String),
    TogglePluginBool {
        type_name: String,
        prop_name: String,
    },
    StartPluginSlider {
        type_name: String,
        prop_name: String,
        min: f32,
        max: f32,
        is_int: bool,
        track_x: f32,
        track_w: f32,
    },
    SetTheme(ThemeMode),
    SetAccent(AccentPreset),
    SelectCustomAccent(usize),
    AddCustomAccent,
    ToggleRoundValues,
    ToggleAreaDimensions,
    ToggleAspectRatio,
    ToggleOsuPlayfield,
    ToggleTipClick,
    StartTipSlider {
        track_x: f32,
        track_w: f32,
    },
    ToggleDisableButtons,
    ToggleAllowOtherMonitors,
    SetMainMonitor(i32),
    ToggleCloseToTray,
    ToggleRunAtStartup,
    ResetDefaults,
}

struct HitRect {
    rect: D2D_RECT_F,
    action: HitAction,
}

#[derive(Debug, Clone, Copy)]
struct CanvasGeom {
    canvas_box: D2D_RECT_F,
    tablet_rect: D2D_RECT_F,
    tablet_w_mm: f32,
    tablet_h_mm: f32,
    scale: f32,
}

struct AppUi {
    hwnd: HWND,
    state: Arc<SharedState>,
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    fmt_body: IDWriteTextFormat,
    fmt_body_center: IDWriteTextFormat,
    fmt_body_right: IDWriteTextFormat,
    fmt_small: IDWriteTextFormat,
    fmt_small_top: IDWriteTextFormat,
    fmt_small_center: IDWriteTextFormat,
    fmt_small_right: IDWriteTextFormat,
    fmt_heading: IDWriteTextFormat,

    tray: Option<TrayIcon>,
    visible: bool,
    dpi: f32,
    width: f32,
    height: f32,

    tab: Tab,
    area_view: AreaView,
    plugin_view: PluginView,
    mouse_x: f32,
    mouse_y: f32,
    tracking_mouse_leave: bool,
    last_hover_idx: Option<usize>,
    hits: Vec<HitRect>,
    canvas_geom: Option<CanvasGeom>,

    drag_mode: AreaDragMode,
    drag_start_x: f32,
    drag_start_y: f32,
    drag_orig_x: f32,
    drag_orig_y: f32,
    drag_pushed_undo: bool,
    snap_guide_x: Option<f32>, // visual canvas X coordinate of active vertical alignment guide
    snap_guide_y: Option<f32>, // visual canvas Y coordinate of active horizontal alignment guide

    editing_field: Option<NumericField>,
    editing_text: String,

    naming_preset: bool,
    preset_name_text: String,
    context_preset_idx: Option<usize>,
    context_display_mon: Option<usize>,
    context_custom_color_idx: Option<usize>,
    context_repo_idx: Option<usize>,
    undo_stack: Vec<UndoEntry>,

    active_slider: ActiveSlider,
    plugin_scroll_y: f32,
    browse_scroll_y: f32,
    settings_scroll_y: f32,
    plugins_list: Vec<PluginDescriptor>,
    repo_state: Arc<Mutex<RepoUiState>>,
    searching_plugins: bool,
    plugin_search_text: String,
    adding_repo: bool,
    repo_input_text: String,
    last_draw_sig: (bool, bool, u32, u32, u32),
}

pub fn run_ui(state: Arc<SharedState>, start_minimized: bool) {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        enable_dark_context_menus();

        let d2d_factory: ID2D1Factory =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).expect("D2D1CreateFactory");
        let dwrite_factory: IDWriteFactory =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("DWriteCreateFactory");

        let mk_fmt = |size: f32, weight, align| -> IDWriteTextFormat {
            let font: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            let locale: Vec<u16> = "en-us\0".encode_utf16().collect();
            let fmt = dwrite_factory
                .CreateTextFormat(
                    PCWSTR(font.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    PCWSTR(locale.as_ptr()),
                )
                .expect("CreateTextFormat");
            let _ = fmt.SetTextAlignment(align);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            fmt
        };

        let fmt_body = mk_fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
        let fmt_body_center = mk_fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        let fmt_body_right = mk_fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING);
        let fmt_small = mk_fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
        let fmt_small_top = mk_fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = fmt_small_top.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let fmt_small_center = mk_fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        let fmt_small_right = mk_fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING);
        let fmt_heading = mk_fmt(13.5, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING);

        let hinstance = GetModuleHandleW(None).unwrap();
        let class_w: Vec<u16> = WINDOW_CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let app_icon = create_hicon_from_ico(ICO_BYTES);

        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: HICON::default(),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let title_w: Vec<u16> = APP_DISPLAY_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_THICKFRAME
            | if start_minimized {
                windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(0)
            } else {
                WS_VISIBLE
            };

        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            760,
            460,
            None,
            None,
            hinstance,
            None,
        )
        .expect("CreateWindowExW");

        // Keep app icon on taskbar/Alt-Tab only; integrated custom top bar has no icon or wasted gap
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(app_icon.0 as isize));
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let dpi = GetDpiForWindow(hwnd).max(96) as f32;
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let width = ((rc.right - rc.left) as f32) * 96.0 / dpi;
        let height = ((rc.bottom - rc.top) as f32) * 96.0 / dpi;

        // Scan OTD plugins once on startup (no-op & 0 .NET overhead if plugins/ is empty)
        let _ = state.plugin_host.scan_plugins();
        let saved_plugins = state.config.read().plugins.clone();
        let _ = state.plugin_host.configure_pipeline(&saved_plugins);
        let plugins_list = state.plugin_host.discovered_plugins();

        let tray = Some(TrayIcon::add(hwnd, app_icon));
        state.ui_visible.store(!start_minimized, Ordering::Relaxed);

        let app = Box::new(AppUi {
            hwnd,
            state,
            d2d_factory,
            dwrite_factory,
            rt: None,
            fmt_body,
            fmt_body_center,
            fmt_body_right,
            fmt_small,
            fmt_small_top,
            fmt_small_center,
            fmt_small_right,
            fmt_heading,
            tray,
            visible: !start_minimized,
            dpi,
            width: width.max(1.0),
            height: height.max(1.0),
            tab: Tab::Area,
            area_view: AreaView::Tablet,
            plugin_view: PluginView::Installed,
            mouse_x: -1.0,
            mouse_y: -1.0,
            tracking_mouse_leave: false,
            last_hover_idx: None,
            hits: Vec::new(),
            canvas_geom: None,
            drag_mode: AreaDragMode::None,
            drag_start_x: 0.0,
            drag_start_y: 0.0,
            drag_orig_x: 0.0,
            drag_orig_y: 0.0,
            drag_pushed_undo: false,
            snap_guide_x: None,
            snap_guide_y: None,
            editing_field: None,
            editing_text: String::new(),
            naming_preset: false,
            preset_name_text: String::new(),
            context_preset_idx: None,
            context_display_mon: None,
            context_custom_color_idx: None,
            context_repo_idx: None,
            undo_stack: Vec::new(),
            active_slider: ActiveSlider::None,
            plugin_scroll_y: 0.0,
            browse_scroll_y: 0.0,
            settings_scroll_y: 0.0,
            plugins_list,
            repo_state: Arc::new(Mutex::new(RepoUiState::default())),
            searching_plugins: false,
            plugin_search_text: String::new(),
            adding_repo: false,
            repo_input_text: String::new(),
            last_draw_sig: (false, false, 0, 0, 0),
        });

        app.apply_dwm_theme();
        if app.visible {
            let _ = SetTimer(hwnd, TIMER_UI_REFRESH, 1, None);
        }
        let _ = SetTimer(hwnd, TIMER_ALERT_CHECK, 1000, None);

        let app_ptr = Box::into_raw(app);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr as isize);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        );

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = Box::from_raw(app_ptr);
    }
}

fn create_hicon_from_ico(ico: &[u8]) -> HICON {
    // ICO header is 6 bytes, first ICONDIRENTRY is 16 bytes -> DIB starts at offset 22
    if ico.len() <= 22 {
        return HICON::default();
    }
    unsafe {
        CreateIconFromResourceEx(&ico[22..], true, 0x00030000, 32, 32, LR_DEFAULTCOLOR)
            .unwrap_or_default()
    }
}

impl AppUi {
    fn current_theme(&self) -> Theme {
        let cfg = self.state.config.read();
        Theme::from_config(cfg.theme_mode, cfg.accent, cfg.custom_accent.as_deref())
    }

    fn apply_dwm_theme(&self) {
        let theme = self.current_theme();
        unsafe {
            let dark: BOOL = BOOL(1);
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const _ as *const c_void,
                size_of::<BOOL>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_CAPTION_COLOR,
                &theme.caption_colorref as *const _ as *const c_void,
                size_of::<u32>() as u32,
            );
        }
    }

    fn ensure_rt(&mut self) -> Option<ID2D1HwndRenderTarget> {
        if let Some(rt) = &self.rt {
            return Some(rt.clone());
        }
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut rc);
            let pw = (rc.right - rc.left).max(1) as u32;
            let ph = (rc.bottom - rc.top).max(1) as u32;

            let props = D2D1_RENDER_TARGET_PROPERTIES::default();
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: self.hwnd,
                pixelSize: D2D_SIZE_U { width: pw, height: ph },
                presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
            };
            if let Ok(rt) = self.d2d_factory.CreateHwndRenderTarget(&props, &hwnd_props) {
                self.rt = Some(rt.clone());
                Some(rt)
            } else {
                None
            }
        }
    }

    fn hide_to_tray(&mut self) {
        self.visible = false;
        self.mouse_x = -1.0;
        self.mouse_y = -1.0;
        self.last_hover_idx = None;
        self.tracking_mouse_leave = false;
        self.state.ui_visible.store(false, Ordering::Relaxed);
        self.state.diag_active.store(false, Ordering::Relaxed);
        self.state.filter_preview_active.store(false, Ordering::Relaxed);
        self.state.cal_active.store(false, Ordering::Relaxed);
        self.rt = None; // Release GPU surface -> 0% GPU/UI overhead while playing osu!
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_UI_REFRESH);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn show_from_tray(&mut self) {
        self.visible = true;
        self.mouse_x = -1.0;
        self.mouse_y = -1.0;
        self.last_hover_idx = None;
        self.tracking_mouse_leave = false;
        self.state.ui_visible.store(true, Ordering::Relaxed);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetTimer(self.hwnd, TIMER_UI_REFRESH, 1, None);
        }
        self.apply_dwm_theme();
        self.render();
    }

    fn tablet_dims_mm(&self) -> (f32, f32) {
        if let Some(t) = self.state.connected_tablet.read().as_ref() {
            (t.width_mm, t.height_mm)
        } else {
            // Fallback to CTL-472 dimensions when disconnected
            (152.0, 95.0)
        }
    }

    fn target_monitor_aspect(&self) -> f32 {
        let cfg = self.state.config.read();
        (cfg.display_area.width.max(1.0)) / (cfg.display_area.height.max(1.0))
    }

    fn render(&mut self) {
        if !self.visible {
            return;
        }
        let Some(rt) = self.ensure_rt() else {
            return;
        };

        let theme = self.current_theme();
        self.hits.clear();
        self.canvas_geom = None;

        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&theme.bg));

            let brush = |c: D2D1_COLOR_F| -> ID2D1SolidColorBrush {
                rt.CreateSolidColorBrush(&c, None).unwrap()
            };

            let b_surface = brush(theme.surface);
            let b_hover = brush(theme.hover);
            let b_border = brush(theme.border);
            let b_text = brush(theme.text_primary);
            let b_sec = brush(theme.text_secondary);
            let b_hint = brush(theme.text_hint);
            let b_accent = brush(theme.accent);
            let b_accent_fill = brush(theme.accent_fill);
            let b_err = brush(theme.error);

            // Integrated compact top bar (34px): tabs on left, status + window controls on right
            let top_h = 34.0;
            let div_rect = D2D_RECT_F {
                left: 0.0,
                top: top_h - 1.0,
                right: self.width,
                bottom: top_h,
            };
            rt.FillRectangle(&div_rect, &b_border);

            let tabs = [
                (Tab::Area, "Area"),
                (Tab::Plugins, "Plugins"),
                (Tab::Settings, "Settings"),
            ];
            let mut tx = 10.0;
            for (tab_id, label) in tabs {
                let tw = 64.0;
                let r = D2D_RECT_F {
                    left: tx,
                    top: 3.0,
                    right: tx + tw,
                    bottom: top_h - 3.0,
                };
                let hovered = pt_in_rect(self.mouse_x, self.mouse_y, r);
                if hovered && self.tab != tab_id {
                    draw_round_fill(&rt, r, 6.0, &b_hover);
                }
                let text_brush = if self.tab == tab_id { &b_text } else { &b_sec };
                draw_text(&rt, label, &self.fmt_body_center, r, text_brush);
                if self.tab == tab_id {
                    let ind = D2D_RECT_F {
                        left: tx + 10.0,
                        top: top_h - 2.0,
                        right: tx + tw - 10.0,
                        bottom: top_h,
                    };
                    rt.FillRectangle(&ind, &b_accent);
                }
                self.hits.push(HitRect {
                    rect: r,
                    action: HitAction::SwitchTab(tab_id),
                });
                tx += tw + 4.0;
            }

            // Minimal native-feeling window buttons (Minimize & Close) on far right
            let close_r = D2D_RECT_F {
                left: self.width - 36.0,
                top: 0.0,
                right: self.width,
                bottom: top_h - 1.0,
            };
            let close_hov = pt_in_rect(self.mouse_x, self.mouse_y, close_r);
            if close_hov {
                rt.FillRectangle(&close_r, &b_err);
            }
            let cx_c = (close_r.left + close_r.right) * 0.5;
            let cy_c = (close_r.top + close_r.bottom) * 0.5;
            let close_b = if close_hov { &b_text } else { &b_sec };
            rt.DrawLine(
                D2D_POINT_2F { x: cx_c - 4.5, y: cy_c - 4.5 },
                D2D_POINT_2F { x: cx_c + 4.5, y: cy_c + 4.5 },
                close_b,
                1.1,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx_c + 4.5, y: cy_c - 4.5 },
                D2D_POINT_2F { x: cx_c - 4.5, y: cy_c + 4.5 },
                close_b,
                1.1,
                None,
            );
            self.hits.push(HitRect {
                rect: close_r,
                action: HitAction::WindowClose,
            });

            let min_r = D2D_RECT_F {
                left: self.width - 72.0,
                top: 0.0,
                right: self.width - 36.0,
                bottom: top_h - 1.0,
            };
            if pt_in_rect(self.mouse_x, self.mouse_y, min_r) {
                rt.FillRectangle(&min_r, &b_hover);
            }
            let mx_c = (min_r.left + min_r.right) * 0.5;
            let my_c = (min_r.top + min_r.bottom) * 0.5;
            rt.DrawLine(
                D2D_POINT_2F { x: mx_c - 4.5, y: my_c },
                D2D_POINT_2F { x: mx_c + 4.5, y: my_c },
                &b_sec,
                1.1,
                None,
            );
            self.hits.push(HitRect {
                rect: min_r,
                action: HitAction::WindowMinimize,
            });

            // Live status (connected tablet + polling rate Hz + latency) right beside window buttons
            let connected = self.state.is_connected.load(Ordering::Acquire);
            let hz_x10 = self.state.polling_hz_x10.load(Ordering::Relaxed);
            let lat_ns = self.state.latency_ns.load(Ordering::Relaxed);
            let tab_name = self
                .state
                .connected_tablet
                .read()
                .as_ref()
                .map(|t| t.name.clone())
                .unwrap_or_else(|| "No tablet".to_string());

            let status_str = if connected {
                if hz_x10 > 0 {
                    format!(
                        "{}  ·  {:.0} Hz  ·  {:.2} ms",
                        tab_name,
                        hz_x10 as f32 / 10.0,
                        lat_ns as f32 / 1_000_000.0
                    )
                } else {
                    format!("{}  ·  Idle", tab_name)
                }
            } else {
                "No tablet detected".to_string()
            };

            let status_r = D2D_RECT_F {
                left: (self.width - 420.0).max(220.0),
                top: 0.0,
                right: self.width - 96.0,
                bottom: top_h,
            };
            draw_text(
                &rt,
                &status_str,
                &self.fmt_small_right,
                status_r,
                if connected { &b_sec } else { &b_hint },
            );

            // Connection indicator dot
            let dot_x = self.width - 84.0;
            let dot = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: dot_x, y: top_h * 0.5 },
                radiusX: 3.5,
                radiusY: 3.5,
            };
            rt.FillEllipse(&dot, if connected { &b_accent } else { &b_hint });

            // Body content area (tight, condensed padding)
            let body = D2D_RECT_F {
                left: 14.0,
                top: top_h + 6.0,
                right: self.width - 14.0,
                bottom: self.height - 10.0,
            };

            match self.tab {
                Tab::Area => self.render_area_tab(
                    &rt, body, &b_surface, &b_hover, &b_border, &b_text, &b_sec, &b_hint,
                    &b_accent, &b_accent_fill,
                ),
                Tab::Plugins => self.render_plugins_tab(
                    &rt, body, &b_surface, &b_hover, &b_border, &b_text, &b_sec, &b_hint,
                    &b_accent, &b_err,
                ),
                Tab::Settings => self.render_settings_tab(
                    &rt, body, &b_surface, &b_hover, &b_border, &b_text, &b_sec, &b_hint,
                    &b_accent, &b_err,
                ),
            }

            if rt.EndDraw(None, None).is_err() {
                self.rt = None;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_area_tab(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        body: D2D_RECT_F,
        b_surface: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_accent_fill: &ID2D1SolidColorBrush,
    ) {
        let controls_h = 38.0;
        let canvas_box = D2D_RECT_F {
            left: body.left,
            top: body.top,
            right: body.right,
            bottom: (body.bottom - controls_h - 6.0).max(body.top + 140.0),
        };

        let cfg = self.state.config.read().clone();

        // Compact Tablet / Display view switcher in top-left (no outer frame box)
        let sw_x = canvas_box.left;
        let sw_y = canvas_box.top;
        let sw_x2 = self.draw_pill_button(
            rt,
            sw_x,
            sw_y,
            52.0,
            22.0,
            "Tablet",
            self.area_view == AreaView::Tablet,
            HitAction::SwitchAreaView(AreaView::Tablet),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        let _ = self.draw_pill_button(
            rt,
            sw_x2 + 4.0,
            sw_y,
            56.0,
            22.0,
            "Display",
            self.area_view == AreaView::Display,
            HitAction::SwitchAreaView(AreaView::Display),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );

        let pad_top = 28.0;
        let pad_side = 12.0;
        let pad_bot = 8.0;
        let avail_w = (canvas_box.right - canvas_box.left - pad_side * 2.0).max(40.0);
        let avail_h = (canvas_box.bottom - canvas_box.top - pad_top - pad_bot).max(40.0);

        if self.area_view == AreaView::Tablet {
            let (tw_mm, th_mm) = self.tablet_dims_mm();
            let scale = (avail_w / tw_mm).min(avail_h / th_mm);
            let draw_w = tw_mm * scale;
            let draw_h = th_mm * scale;
            let ox = canvas_box.left + (canvas_box.right - canvas_box.left - draw_w) * 0.5;
            let oy = canvas_box.top + pad_top + (avail_h - draw_h) * 0.5;

            let tablet_rect = D2D_RECT_F {
                left: ox,
                top: oy,
                right: ox + draw_w,
                bottom: oy + draw_h,
            };
            self.canvas_geom = Some(CanvasGeom {
                canvas_box,
                tablet_rect,
                tablet_w_mm: tw_mm,
                tablet_h_mm: th_mm,
                scale,
            });

            let flipped = cfg.flip_tablet_preview;

            // Sharp 90-degree physical digitizer outline + center crosshairs + cable side indicator
            unsafe {
                rt.DrawRectangle(&tablet_rect, b_border, 1.0, None);

                // Blocked bad edge zones (from 1000Hz Stability surface map)
                if cfg.safe_zone.enabled && cfg.safe_zone.has_margins() {
                    let (ml, mr, mt, mb) = if flipped {
                        (
                            cfg.safe_zone.margin_right_mm,
                            cfg.safe_zone.margin_left_mm,
                            cfg.safe_zone.margin_bottom_mm,
                            cfg.safe_zone.margin_top_mm,
                        )
                    } else {
                        (
                            cfg.safe_zone.margin_left_mm,
                            cfg.safe_zone.margin_right_mm,
                            cfg.safe_zone.margin_top_mm,
                            cfg.safe_zone.margin_bottom_mm,
                        )
                    };
                    let sl = ox + ml * scale;
                    let sr = ox + (tw_mm - mr) * scale;
                    let st = oy + mt * scale;
                    let sb = oy + (th_mm - mb) * scale;
                    let bad_col = D2D1_COLOR_F {
                        r: 0xe5 as f32 / 255.0,
                        g: 0x48 as f32 / 255.0,
                        b: 0x4d as f32 / 255.0,
                        a: 0.16,
                    };
                    if let Ok(b_bad) = rt.CreateSolidColorBrush(&bad_col, None) {
                        if ml > 0.0 {
                            rt.FillRectangle(&D2D_RECT_F { left: ox, top: oy, right: sl, bottom: oy + draw_h }, &b_bad);
                        }
                        if mr > 0.0 {
                            rt.FillRectangle(&D2D_RECT_F { left: sr, top: oy, right: ox + draw_w, bottom: oy + draw_h }, &b_bad);
                        }
                        if mt > 0.0 {
                            rt.FillRectangle(&D2D_RECT_F { left: sl, top: oy, right: sr, bottom: st }, &b_bad);
                        }
                        if mb > 0.0 {
                            rt.FillRectangle(&D2D_RECT_F { left: sl, top: sb, right: sr, bottom: oy + draw_h }, &b_bad);
                        }
                    }
                    rt.DrawRectangle(
                        &D2D_RECT_F { left: sl, top: st, right: sr, bottom: sb },
                        b_border,
                        1.0,
                        None,
                    );
                }

                let nub_y = oy + draw_h * 0.5;
                let nub_r = if flipped {
                    D2D_RECT_F {
                        left: tablet_rect.right,
                        top: nub_y - 6.0,
                        right: tablet_rect.right + 4.0,
                        bottom: nub_y + 6.0,
                    }
                } else {
                    D2D_RECT_F {
                        left: tablet_rect.left - 4.0,
                        top: nub_y - 6.0,
                        right: tablet_rect.left,
                        bottom: nub_y + 6.0,
                    }
                };
                rt.FillRectangle(&nub_r, b_border);

                rt.DrawLine(
                    D2D_POINT_2F { x: ox + draw_w * 0.5, y: oy },
                    D2D_POINT_2F { x: ox + draw_w * 0.5, y: oy + draw_h },
                    b_border,
                    0.75,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F { x: ox, y: oy + draw_h * 0.5 },
                    D2D_POINT_2F { x: ox + draw_w, y: oy + draw_h * 0.5 },
                    b_border,
                    0.75,
                    None,
                );
            }

            // Active tablet area (with optional 180° visual preview flip)
            let vis_x_mm = if flipped { tw_mm - cfg.tablet_area.x } else { cfg.tablet_area.x };
            let vis_y_mm = if flipped { th_mm - cfg.tablet_area.y } else { cfg.tablet_area.y };
            let vis_rot = if flipped {
                cfg.tablet_area.rotation + 180.0
            } else {
                cfg.tablet_area.rotation
            };

            let cx = ox + vis_x_mm * scale;
            let cy = oy + vis_y_mm * scale;
            let aw = cfg.tablet_area.width * scale;
            let ah = cfg.tablet_area.height * scale;

            let area_r = D2D_RECT_F {
                left: cx - aw * 0.5,
                top: cy - ah * 0.5,
                right: cx + aw * 0.5,
                bottom: cy + ah * 0.5,
            };

            unsafe {
                let rot_mat = Matrix3x2::rotation(vis_rot, cx, cy);
                rt.SetTransform(&rot_mat);
                rt.FillRectangle(&area_r, b_accent_fill);
                rt.DrawRectangle(&area_r, b_accent, 1.5, None);

                // Aspect ratio centered subtly inside the area
                if cfg.show_aspect_ratio {
                    let ar_lbl = format_aspect_ratio(cfg.tablet_area.width, cfg.tablet_area.height);
                    draw_text(rt, &ar_lbl, &self.fmt_small_center, area_r, b_sec);
                }

                // Width centered outside the top edge along the X axis
                if cfg.show_area_dimensions {
                    let w_lbl = format!("{} mm", format_num(cfg.tablet_area.width, cfg.round_display_values));
                    let w_rect = D2D_RECT_F {
                        left: cx - 80.0,
                        top: area_r.top - 17.0,
                        right: cx + 80.0,
                        bottom: area_r.top - 2.0,
                    };
                    draw_text(rt, &w_lbl, &self.fmt_small_center, w_rect, b_sec);

                    // Height centered outside the left edge rotated -90° along the Y axis
                    let h_lbl = format!("{} mm", format_num(cfg.tablet_area.height, cfg.round_display_values));
                    let h_anchor_x = area_r.left - 9.0;
                    let h_rot = Matrix3x2::rotation(-90.0, h_anchor_x, cy) * rot_mat;
                    rt.SetTransform(&h_rot);
                    let h_rect = D2D_RECT_F {
                        left: h_anchor_x - 80.0,
                        top: cy - 8.0,
                        right: h_anchor_x + 80.0,
                        bottom: cy + 8.0,
                    };
                    draw_text(rt, &h_lbl, &self.fmt_small_center, h_rect, b_sec);
                }

                rt.SetTransform(&Matrix3x2::identity());

                if self.state.pen_in_range.load(Ordering::Relaxed) {
                    let px_mm = self.state.pen_mm_x_x100.load(Ordering::Relaxed) as f32 / 100.0;
                    let py_mm = self.state.pen_mm_y_x100.load(Ordering::Relaxed) as f32 / 100.0;
                    let vis_px = if flipped { tw_mm - px_mm } else { px_mm };
                    let vis_py = if flipped { th_mm - py_mm } else { py_mm };
                    let px = ox + vis_px * scale;
                    let py = oy + vis_py * scale;
                    let pen_dot = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: px, y: py },
                        radiusX: 4.5,
                        radiusY: 4.5,
                    };
                    rt.FillEllipse(&pen_dot, b_accent);
                }
            }

            let dim_hint = format!("{:.0} × {:.0} mm", tw_mm, th_mm);
            let dim_r = D2D_RECT_F {
                left: canvas_box.right - 104.0,
                top: sw_y,
                right: canvas_box.right,
                bottom: sw_y + 22.0,
            };
            let dim_hov = !cfg.area_locked && pt_in_rect(self.mouse_x, self.mouse_y, dim_r);
            draw_text(
                rt,
                &dim_hint,
                &self.fmt_small_right,
                dim_r,
                if dim_hov { b_text } else { b_hint },
            );
            if !cfg.area_locked {
                self.hits.push(HitRect {
                    rect: dim_r,
                    action: HitAction::FullArea,
                });
            }
        } else {
            // Display mapping canvas: shows all monitors in virtual desktop + draggable mapped Display area
            let vd = crate::input::get_virtual_desktop();
            let vd_w = vd.width.max(1) as f32;
            let vd_h = vd.height.max(1) as f32;
            let scale = (avail_w / vd_w).min(avail_h / vd_h);
            let draw_w = vd_w * scale;
            let draw_h = vd_h * scale;
            let ox = canvas_box.left + (canvas_box.right - canvas_box.left - draw_w) * 0.5;
            let oy = canvas_box.top + pad_top + (avail_h - draw_h) * 0.5;

            let vd_rect = D2D_RECT_F {
                left: ox,
                top: oy,
                right: ox + draw_w,
                bottom: oy + draw_h,
            };
            self.canvas_geom = Some(CanvasGeom {
                canvas_box,
                tablet_rect: vd_rect,
                tablet_w_mm: vd_w,
                tablet_h_mm: vd_h,
                scale,
            });

            // Draw each physical monitor inside the virtual desktop
            let mons = self.state.monitors.read().clone();
            for m in &mons {
                let mx = ox + (m.left - vd.left) as f32 * scale;
                let my = oy + (m.top - vd.top) as f32 * scale;
                let mw = m.width as f32 * scale;
                let mh = m.height as f32 * scale;
                let mr = D2D_RECT_F {
                    left: mx,
                    top: my,
                    right: mx + mw,
                    bottom: my + mh,
                };
                unsafe {
                    rt.DrawRectangle(&mr, b_border, 1.0, None);
                }
                let mlbl = format!("Display {} ({}×{})", m.index + 1, m.width, m.height);
                draw_text(
                    rt,
                    &mlbl,
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: mr.left + 6.0,
                        top: mr.bottom - 20.0,
                        right: mr.right - 4.0,
                        bottom: mr.bottom - 2.0,
                    },
                    b_hint,
                );

                // Exact osu! / osu!lazer playfield overlay only on the selected monitor
                if cfg.osu_playfield_monitor == Some(m.index) {
                    let (pf_left_px, pf_top_px, pf_w_px, pf_h_px) =
                        osu_playfield_rect(m.width as f32, m.height as f32);
                    let pf_r = D2D_RECT_F {
                        left: mx + pf_left_px * scale,
                        top: my + pf_top_px * scale,
                        right: mx + (pf_left_px + pf_w_px) * scale,
                        bottom: my + (pf_top_px + pf_h_px) * scale,
                    };
                    unsafe {
                        rt.DrawRectangle(&pf_r, b_text, 1.25, None);
                        // Center crosshair inside playfield
                        let pcx = (pf_r.left + pf_r.right) * 0.5;
                        let pcy = (pf_r.top + pf_r.bottom) * 0.5;
                        rt.DrawLine(
                            D2D_POINT_2F { x: pcx - 5.0, y: pcy },
                            D2D_POINT_2F { x: pcx + 5.0, y: pcy },
                            b_sec,
                            1.0,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: pcx, y: pcy - 5.0 },
                            D2D_POINT_2F { x: pcx, y: pcy + 5.0 },
                            b_sec,
                            1.0,
                            None,
                        );
                    }
                    let pflbl = format!("osu! {:.0}×{:.0}", pf_w_px, pf_h_px);
                    draw_text(
                        rt,
                        &pflbl,
                        &self.fmt_small,
                        D2D_RECT_F {
                            left: pf_r.left + 5.0,
                            top: pf_r.top + 3.0,
                            right: pf_r.right - 4.0,
                            bottom: pf_r.top + 19.0,
                        },
                        b_sec,
                    );
                }
            }

            // Active Display area box (draggable to reposition on monitor(s))
            let cx = ox + cfg.display_area.x * scale;
            let cy = oy + cfg.display_area.y * scale;
            let aw = cfg.display_area.width * scale;
            let ah = cfg.display_area.height * scale;
            let area_r = D2D_RECT_F {
                left: cx - aw * 0.5,
                top: cy - ah * 0.5,
                right: cx + aw * 0.5,
                bottom: cy + ah * 0.5,
            };
            unsafe {
                rt.FillRectangle(&area_r, b_accent_fill);
                rt.DrawRectangle(&area_r, b_accent, 1.5, None);

                if cfg.show_aspect_ratio {
                    let ar_lbl = format_aspect_ratio(cfg.display_area.width, cfg.display_area.height);
                    draw_text(rt, &ar_lbl, &self.fmt_small_center, area_r, b_sec);
                }

                if cfg.show_area_dimensions {
                    let w_lbl = format!("{} px", format_num(cfg.display_area.width, cfg.round_display_values));
                    draw_text(
                        rt,
                        &w_lbl,
                        &self.fmt_small_center,
                        D2D_RECT_F {
                            left: cx - 80.0,
                            top: area_r.top - 17.0,
                            right: cx + 80.0,
                            bottom: area_r.top - 2.0,
                        },
                        b_sec,
                    );

                    let h_lbl = format!("{} px", format_num(cfg.display_area.height, cfg.round_display_values));
                    let h_anchor_x = area_r.left - 9.0;
                    rt.SetTransform(&Matrix3x2::rotation(-90.0, h_anchor_x, cy));
                    draw_text(
                        rt,
                        &h_lbl,
                        &self.fmt_small_center,
                        D2D_RECT_F {
                            left: h_anchor_x - 80.0,
                            top: cy - 8.0,
                            right: h_anchor_x + 80.0,
                            bottom: cy + 8.0,
                        },
                        b_sec,
                    );
                    rt.SetTransform(&Matrix3x2::identity());
                }
            }

            let dim_hint = format!("{} × {} px", vd.width, vd.height);
            let dim_r = D2D_RECT_F {
                left: canvas_box.right - 110.0,
                top: sw_y,
                right: canvas_box.right,
                bottom: sw_y + 22.0,
            };
            let dim_hov = !cfg.area_locked && pt_in_rect(self.mouse_x, self.mouse_y, dim_r);
            draw_text(
                rt,
                &dim_hint,
                &self.fmt_small_right,
                dim_r,
                if dim_hov { b_text } else { b_hint },
            );
            if !cfg.area_locked {
                self.hits.push(HitRect {
                    rect: dim_r,
                    action: HitAction::FullArea,
                });
            }
        }

        // Center alignment guides while dragging and snapped
        if self.drag_mode == AreaDragMode::Move {
            if let Some(g) = self.canvas_geom {
                unsafe {
                    if let Some(gx) = self.snap_guide_x {
                        rt.DrawLine(
                            D2D_POINT_2F { x: gx, y: g.tablet_rect.top },
                            D2D_POINT_2F { x: gx, y: g.tablet_rect.bottom },
                            b_accent,
                            1.0,
                            None,
                        );
                    }
                    if let Some(gy) = self.snap_guide_y {
                        rt.DrawLine(
                            D2D_POINT_2F { x: g.tablet_rect.left, y: gy },
                            D2D_POINT_2F { x: g.tablet_rect.right, y: gy },
                            b_accent,
                            1.0,
                            None,
                        );
                    }
                }
            }
        }

        // Bottom controls strip (frameless, condensed single row: W H X Y ↻ | + presets)
        let ctrl_top = canvas_box.bottom + 6.0;
        unsafe {
            rt.DrawLine(
                D2D_POINT_2F { x: body.left, y: ctrl_top },
                D2D_POINT_2F { x: body.right, y: ctrl_top },
                b_border,
                1.0,
                None,
            );
        }

        let active_area = if self.area_view == AreaView::Tablet {
            &cfg.tablet_area
        } else {
            &cfg.display_area
        };
        let fields = if self.area_view == AreaView::Tablet {
            vec![
                (NumericField::Width, "W", active_area.width),
                (NumericField::Height, "H", active_area.height),
                (NumericField::PosX, "X", active_area.x),
                (NumericField::PosY, "Y", active_area.y),
                (NumericField::Rotation, "↻", active_area.rotation),
            ]
        } else {
            vec![
                (NumericField::Width, "W", active_area.width),
                (NumericField::Height, "H", active_area.height),
                (NumericField::PosX, "X", active_area.x),
                (NumericField::PosY, "Y", active_area.y),
            ]
        };

        let row_top = ctrl_top + 10.0;
        let row_bot = row_top + 26.0;
        let row_h = 26.0;
        let mut fx = body.left;
        let max_px = body.right;

        for (field, label, val) in &fields {
            let is_editing = self.editing_field == Some(*field);
            let txt = if is_editing {
                format!("{}|", self.editing_text)
            } else {
                format_num(*val, cfg.round_display_values)
            };

            // Tightly fit each box to its label + value text, expanding only when digits need it
            let label_w = 14.0;
            let text_w = (txt.chars().count() as f32 * 6.8).max(20.0);
            let lock_w = if cfg.area_locked { 12.0 } else { 0.0 };
            let fw = (8.0 + label_w + 6.0 + text_w + lock_w + 8.0).clamp(54.0, 126.0);

            let box_r = D2D_RECT_F {
                left: fx,
                top: row_top,
                right: fx + fw,
                bottom: row_bot,
            };
            let hovered = !cfg.area_locked && pt_in_rect(self.mouse_x, self.mouse_y, box_r);
            if hovered || is_editing {
                draw_round_fill(rt, box_r, 6.0, b_hover);
            }
            draw_round_stroke(
                rt,
                box_r,
                6.0,
                if is_editing { b_accent } else { b_border },
                1.0,
            );
            if *field == NumericField::Rotation {
                draw_rotate_icon(
                    rt,
                    &self.d2d_factory,
                    box_r.left + 8.0 + label_w * 0.5,
                    (box_r.top + box_r.bottom) * 0.5,
                    b_hint,
                );
            } else {
                draw_text(
                    rt,
                    label,
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: box_r.left + 8.0,
                        top: box_r.top,
                        right: box_r.left + 8.0 + label_w,
                        bottom: box_r.bottom,
                    },
                    b_hint,
                );
            }
            let val_right = if cfg.area_locked {
                box_r.right - 18.0
            } else {
                box_r.right - 8.0
            };
            draw_text(
                rt,
                &txt,
                &self.fmt_small_right,
                D2D_RECT_F {
                    left: box_r.left + 8.0 + label_w + 4.0,
                    top: box_r.top,
                    right: val_right,
                    bottom: box_r.bottom,
                },
                if cfg.area_locked { b_sec } else { b_text },
            );
            if cfg.area_locked {
                draw_tiny_lock(
                    rt,
                    box_r.right - 14.0,
                    (box_r.top + box_r.bottom) * 0.5 - 4.0,
                    b_hint,
                );
            } else {
                self.hits.push(HitRect {
                    rect: box_r,
                    action: HitAction::FocusNumeric(*field),
                });
            }
            fx += fw + 6.0;
        }

        // Divider + presets on the same row
        let mut px = fx + 6.0;
        if px + 26.0 <= max_px {
            unsafe {
                rt.DrawLine(
                    D2D_POINT_2F { x: fx + 1.0, y: row_top + 4.0 },
                    D2D_POINT_2F { x: fx + 1.0, y: row_bot - 4.0 },
                    b_border,
                    1.0,
                    None,
                );
            }

            if self.naming_preset {
                let input_w = 120.0_f32.min((max_px - px).max(54.0));
                let in_r = D2D_RECT_F {
                    left: px,
                    top: row_top,
                    right: px + input_w,
                    bottom: row_bot,
                };
                draw_round_fill(rt, in_r, 6.0, b_hover);
                draw_round_stroke(rt, in_r, 6.0, b_accent, 1.0);
                let txt = if self.preset_name_text.is_empty() {
                    "Name...|".to_string()
                } else {
                    format!("{}|", self.preset_name_text)
                };
                draw_text(
                    rt,
                    &txt,
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: in_r.left + 7.0,
                        top: in_r.top,
                        right: in_r.right - 7.0,
                        bottom: in_r.bottom,
                    },
                    if self.preset_name_text.is_empty() { b_hint } else { b_text },
                );
                px += input_w + 5.0;
            } else {
                px = self.draw_pill_button(
                    rt,
                    px,
                    row_top,
                    26.0,
                    row_h,
                    "+",
                    false,
                    HitAction::StartSavePreset,
                    b_hover,
                    b_border,
                    b_accent,
                    b_text,
                    b_hint,
                ) + 5.0;
            }

            for (idx, preset) in cfg.presets.iter().enumerate() {
                let chip_w = ((preset.name.len() as f32 * 6.6) + 16.0).clamp(42.0, 110.0);
                if px + chip_w > max_px {
                    break;
                }
                let is_match = (preset.tablet_area.width - cfg.tablet_area.width).abs() < 0.05
                    && (preset.tablet_area.height - cfg.tablet_area.height).abs() < 0.05
                    && (preset.tablet_area.x - cfg.tablet_area.x).abs() < 0.05
                    && (preset.tablet_area.y - cfg.tablet_area.y).abs() < 0.05
                    && (preset.tablet_area.rotation - cfg.tablet_area.rotation).abs() < 0.05;
                px = self.draw_pill_button(
                    rt,
                    px,
                    row_top,
                    chip_w,
                    row_h,
                    &preset.name,
                    is_match,
                    HitAction::LoadPreset(idx),
                    b_hover,
                    b_border,
                    b_accent,
                    b_text,
                    b_sec,
                ) + 5.0;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_plugins_tab(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        body: D2D_RECT_F,
        b_surface: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_err: &ID2D1SolidColorBrush,
    ) {
        // Header row: Installed | Browse switcher on left, actions on right
        let sw1 = self.draw_pill_button(
            rt,
            body.left,
            body.top,
            72.0,
            26.0,
            "Installed",
            self.plugin_view == PluginView::Installed,
            HitAction::SwitchPluginView(PluginView::Installed),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        let _ = self.draw_pill_button(
            rt,
            sw1 + 6.0,
            body.top,
            66.0,
            26.0,
            "Browse",
            self.plugin_view == PluginView::Browse,
            HitAction::SwitchPluginView(PluginView::Browse),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );

        let _ = self.draw_pill_button(
            rt,
            body.right - 176.0,
            body.top,
            94.0,
            26.0,
            "Open Folder",
            false,
            HitAction::OpenPluginsFolder,
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        if self.plugin_view == PluginView::Installed {
            let _ = self.draw_pill_button(
                rt,
                body.right - 74.0,
                body.top,
                74.0,
                26.0,
                "Rescan",
                false,
                HitAction::RescanPlugins,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        } else {
            let _ = self.draw_pill_button(
                rt,
                body.right - 74.0,
                body.top,
                74.0,
                26.0,
                "Refresh",
                false,
                HitAction::RefreshRepo,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        }

        if self.plugin_view == PluginView::Browse {
            self.render_plugins_browse(
                rt, body, b_surface, b_hover, b_border, b_text, b_sec, b_hint, b_accent, b_err,
            );
            return;
        }

        let mut y = body.top + 38.0 - self.plugin_scroll_y;

        if let Some(err) = self.state.plugin_host.last_error() {
            draw_text(
                rt,
                &err,
                &self.fmt_small,
                D2D_RECT_F {
                    left: body.left,
                    top: y,
                    right: body.right,
                    bottom: y + 20.0,
                },
                b_err,
            );
            y += 24.0;
        }

        let cfg = self.state.config.read().clone();
        let ac = &cfg.anti_chatter;
        let cal_active = self.state.cal_active.load(Ordering::Relaxed);
        let cal_pct = self.state.cal_progress_pct.load(Ordering::Relaxed);
        self.state
            .filter_preview_active
            .store(ac.enabled && ac.show_preview, Ordering::Relaxed);

        let list_clip = D2D_RECT_F {
            left: body.left,
            top: body.top + 34.0,
            right: body.right,
            bottom: body.bottom,
        };
        unsafe {
            rt.PushAxisAlignedClip(
                &list_clip,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        // Anti-Chatter plugin card
        let ac_card_h = if !ac.enabled {
            46.0
        } else if ac.show_preview {
            218.0
        } else {
            138.0
        };
        let ac_card = D2D_RECT_F {
            left: list_clip.left,
            top: y,
            right: list_clip.right,
            bottom: y + ac_card_h,
        };
        if ac_card.bottom >= list_clip.top && ac_card.top <= list_clip.bottom {
            draw_round_fill(rt, ac_card, 8.0, b_surface);
            draw_round_stroke(rt, ac_card, 8.0, b_border, 1.0);

            let tog_r = D2D_RECT_F {
                left: ac_card.left + 14.0,
                top: ac_card.top + 14.0,
                right: ac_card.left + 46.0,
                bottom: ac_card.top + 32.0,
            };
            draw_toggle(rt, tog_r, ac.enabled, b_border, b_accent, b_surface);
            self.hits.push(HitRect {
                rect: tog_r,
                action: HitAction::ToggleNativeAntiChatter,
            });

            draw_text(
                rt,
                "Anti-Chatter",
                &self.fmt_body,
                D2D_RECT_F {
                    left: ac_card.left + 56.0,
                    top: ac_card.top + 6.0,
                    right: ac_card.left + 200.0,
                    bottom: ac_card.top + 26.0,
                },
                b_text,
            );
            let ac_sub = if ac.enabled {
                let (s_ms, f_ms) = estimate_delays_ms(ac.min_cutoff, ac.beta);
                format!("+{:.2} ms still · +{:.2} ms jump", s_ms, f_ms)
            } else {
                "Velocity-adaptive chatter filter".to_string()
            };
            draw_text(
                rt,
                &ac_sub,
                &self.fmt_small,
                D2D_RECT_F {
                    left: ac_card.left + 56.0,
                    top: ac_card.top + 24.0,
                    right: ac_card.right - 14.0,
                    bottom: ac_card.top + 42.0,
                },
                b_hint,
            );

            if ac.enabled {
                let (still_ms, fast_ms) = estimate_delays_ms(ac.min_cutoff, ac.beta);

                // Row 1: Min cutoff slider + still delay
                let r1_y = ac_card.top + 48.0;
                draw_text(
                    rt,
                    "Min cutoff",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: ac_card.left + 16.0,
                        top: r1_y,
                        right: ac_card.left + 112.0,
                        bottom: r1_y + 22.0,
                    },
                    b_sec,
                );
                let tx = ac_card.left + 116.0;
                let tw = 190.0_f32.min((ac_card.right - 200.0 - tx).max(90.0));
                let tr1 = D2D_RECT_F {
                    left: tx,
                    top: r1_y + 3.0,
                    right: tx + tw,
                    bottom: r1_y + 19.0,
                };
                let f1 = ((ac.min_cutoff - 5.0) / 115.0).clamp(0.0, 1.0);
                draw_slider(rt, tr1, f1, b_border, b_accent);
                self.hits.push(HitRect {
                    rect: tr1,
                    action: HitAction::StartAcMinCutoffSlider { track_x: tx, track_w: tw },
                });
                draw_text(
                    rt,
                    &format!("{:.1} Hz  (+{:.2} ms still)", ac.min_cutoff, still_ms),
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: tx + tw + 10.0,
                        top: r1_y,
                        right: ac_card.right - 12.0,
                        bottom: r1_y + 22.0,
                    },
                    b_sec,
                );

                // Row 2: Speed response (beta) slider + fast jump delay
                let r2_y = ac_card.top + 76.0;
                draw_text(
                    rt,
                    "Speed response",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: ac_card.left + 16.0,
                        top: r2_y,
                        right: ac_card.left + 112.0,
                        bottom: r2_y + 22.0,
                    },
                    b_sec,
                );
                let tr2 = D2D_RECT_F {
                    left: tx,
                    top: r2_y + 3.0,
                    right: tx + tw,
                    bottom: r2_y + 19.0,
                };
                let f2 = (ac.beta / 5.0).clamp(0.0, 1.0);
                draw_slider(rt, tr2, f2, b_border, b_accent);
                self.hits.push(HitRect {
                    rect: tr2,
                    action: HitAction::StartAcBetaSlider { track_x: tx, track_w: tw },
                });
                draw_text(
                    rt,
                    &format!("{:.2}  (+{:.2} ms jump)", ac.beta, fast_ms),
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: tx + tw + 10.0,
                        top: r2_y,
                        right: ac_card.right - 12.0,
                        bottom: r2_y + 22.0,
                    },
                    b_sec,
                );

                // Auto-Calibrate and Preview buttons
                let r3_y = ac_card.top + 104.0;
                let cal_phase = self.state.cal_phase.load(Ordering::Relaxed);
                let cal_lbl = if cal_active {
                    match cal_phase {
                        0 | 1 => format!("1/2 Hold pen still... {}%", cal_pct),
                        2 => format!("Get ready to move... {}", cal_pct.clamp(1, 2)),
                        _ => format!("2/2 Move & flick pen... {}%", cal_pct),
                    }
                } else {
                    "Auto-Calibrate".to_string()
                };
                let cal_w = if cal_active { 206.0 } else { 104.0 };
                let after_cal = self.draw_pill_button(
                    rt,
                    ac_card.left + 16.0,
                    r3_y,
                    cal_w,
                    24.0,
                    &cal_lbl,
                    cal_active,
                    HitAction::ToggleAutoCalibrate,
                    b_hover,
                    b_border,
                    b_accent,
                    b_text,
                    b_sec,
                );
                let _ = self.draw_pill_button(
                    rt,
                    after_cal + 8.0,
                    r3_y,
                    72.0,
                    24.0,
                    "Preview",
                    ac.show_preview,
                    HitAction::ToggleAcPreview,
                    b_hover,
                    b_border,
                    b_accent,
                    b_text,
                    b_sec,
                );

                // Scrolling waveform preview: raw (grey) vs filtered (selected color)
                if ac.show_preview {
                    let pv_r = D2D_RECT_F {
                        left: ac_card.left + 16.0,
                        top: ac_card.top + 136.0,
                        right: ac_card.right - 16.0,
                        bottom: ac_card.bottom - 10.0,
                    };
                    draw_round_stroke(rt, pv_r, 6.0, b_border, 1.0);
                    let samples: Vec<(f32, f32)> =
                        self.state.filter_preview.lock().iter().copied().collect();
                    if samples.len() >= 4 {
                        let mut max_step = 0.06f32;
                        let mut raw_sum = 0.0f32;
                        let mut filt_sum = 0.0f32;
                        for &(rd, fd) in &samples {
                            if rd > max_step {
                                max_step = rd;
                            }
                            if fd > max_step {
                                max_step = fd;
                            }
                            raw_sum += rd;
                            filt_sum += fd;
                        }
                        let raw_avg = raw_sum / samples.len() as f32;
                        let filt_avg = filt_sum / samples.len() as f32;
                        let reduction = if raw_avg > 0.0001 {
                            ((1.0 - filt_avg / raw_avg) * 100.0).clamp(0.0, 99.0)
                        } else {
                            0.0
                        };

                        let pw = (pv_r.right - pv_r.left - 8.0).max(10.0);
                        let ph = (pv_r.bottom - pv_r.top - 22.0).max(10.0);
                        let base_y = pv_r.bottom - 4.0;
                        let n = (samples.len() - 1).max(1) as f32;

                        unsafe {
                            rt.PushAxisAlignedClip(
                                &pv_r,
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            for i in 0..samples.len() - 1 {
                                let x0 = pv_r.left + 4.0 + (i as f32 / n) * pw;
                                let x1 = pv_r.left + 4.0 + ((i + 1) as f32 / n) * pw;
                                let ry0 = base_y - (samples[i].0 / max_step) * ph;
                                let ry1 = base_y - (samples[i + 1].0 / max_step) * ph;
                                let fy0 = base_y - (samples[i].1 / max_step) * ph;
                                let fy1 = base_y - (samples[i + 1].1 / max_step) * ph;
                                rt.DrawLine(
                                    D2D_POINT_2F { x: x0, y: ry0 },
                                    D2D_POINT_2F { x: x1, y: ry1 },
                                    b_hint,
                                    1.0,
                                    None,
                                );
                                rt.DrawLine(
                                    D2D_POINT_2F { x: x0, y: fy0 },
                                    D2D_POINT_2F { x: x1, y: fy1 },
                                    b_accent,
                                    1.6,
                                    None,
                                );
                            }
                            rt.PopAxisAlignedClip();
                        }

                        let color_name = cfg.active_color_name();
                        draw_text(
                            rt,
                            &format!(
                                "Raw (grey) vs Filtered ({})  ·  Chatter -{:.0}%",
                                color_name, reduction
                            ),
                            &self.fmt_small,
                            D2D_RECT_F {
                                left: pv_r.left + 8.0,
                                top: pv_r.top + 2.0,
                                right: pv_r.right - 8.0,
                                bottom: pv_r.top + 18.0,
                            },
                            b_sec,
                        );
                    } else {
                        let color_name = cfg.active_color_name();
                        draw_text(
                            rt,
                            &format!(
                                "Rest or move pen on tablet to compare raw (grey) vs filtered ({})",
                                color_name
                            ),
                            &self.fmt_small_center,
                            pv_r,
                            b_hint,
                        );
                    }
                }
            }
        }
        y += ac_card_h + 10.0;

        // Temporal Resampler plugin card
        let rs = &cfg.resampler;
        let auto_mon_hz = {
            let mons = self.state.monitors.read();
            if cfg.monitor_index >= 0 {
                mons.get(cfg.monitor_index as usize).map(|m| m.refresh_hz)
            } else {
                mons.iter().find(|m| m.is_primary).map(|m| m.refresh_hz)
            }
            .or_else(|| mons.first().map(|m| m.refresh_hz))
            .unwrap_or(240)
            .clamp(60, 1000)
        };
        let eff_target_hz = if rs.target_hz == 0 {
            auto_mon_hz
        } else {
            rs.target_hz.clamp(60, 1000)
        };
        let live_hz = self.state.polling_hz_x10.load(Ordering::Relaxed) as f32 / 10.0;
        let disp_in_hz = if live_hz >= 20.0 { live_hz } else { 133.3 };
        let rs_est = estimate_resampler_delay_ms(
            disp_in_hz,
            eff_target_hz,
            rs.extra_buffer_ms,
            rs.prediction,
            rs.auto_bypass,
        );

        let rs_card_h = if !rs.enabled { 46.0 } else { 166.0 };
        let rs_card = D2D_RECT_F {
            left: list_clip.left,
            top: y,
            right: list_clip.right,
            bottom: y + rs_card_h,
        };
        if rs_card.bottom >= list_clip.top && rs_card.top <= list_clip.bottom {
            draw_round_fill(rt, rs_card, 8.0, b_surface);
            draw_round_stroke(rt, rs_card, 8.0, b_border, 1.0);

            let tog_r = D2D_RECT_F {
                left: rs_card.left + 14.0,
                top: rs_card.top + 14.0,
                right: rs_card.left + 46.0,
                bottom: rs_card.top + 32.0,
            };
            draw_toggle(rt, tog_r, rs.enabled, b_border, b_accent, b_surface);
            self.hits.push(HitRect {
                rect: tog_r,
                action: HitAction::ToggleNativeResampler,
            });

            draw_text(
                rt,
                "Temporal Resampler",
                &self.fmt_body,
                D2D_RECT_F {
                    left: rs_card.left + 56.0,
                    top: rs_card.top + 6.0,
                    right: rs_card.left + 260.0,
                    bottom: rs_card.top + 26.0,
                },
                b_text,
            );
            let rs_sub = if !rs.enabled {
                "Resamples tablet input to match monitor refresh rate".to_string()
            } else if rs_est.bypassed {
                format!(
                    "Bypassed (+0.00 ms · {:.0}Hz >= {}Hz)",
                    disp_in_hz, eff_target_hz
                )
            } else {
                format!(
                    "+{:.2} ms total ({:.0}Hz -> {}Hz)",
                    rs_est.total_ms, disp_in_hz, eff_target_hz
                )
            };
            draw_text(
                rt,
                &rs_sub,
                &self.fmt_small,
                D2D_RECT_F {
                    left: rs_card.left + 56.0,
                    top: rs_card.top + 24.0,
                    right: rs_card.right - 14.0,
                    bottom: rs_card.top + 42.0,
                },
                b_hint,
            );

            if rs.enabled {
                // Row 1: Target Hz selector pills + base interpolation delay
                let r1_y = rs_card.top + 48.0;
                draw_text(
                    rt,
                    "Target Hz",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: rs_card.left + 16.0,
                        top: r1_y + 2.0,
                        right: rs_card.left + 108.0,
                        bottom: r1_y + 22.0,
                    },
                    b_sec,
                );
                let mut px = rs_card.left + 116.0;
                let auto_lbl = format!("Auto ({}Hz)", auto_mon_hz);
                let presets: [(u32, &str, f32); 6] = [
                    (0, &auto_lbl, 86.0),
                    (144, "144", 38.0),
                    (240, "240", 38.0),
                    (360, "360", 38.0),
                    (500, "500", 38.0),
                    (1000, "1000", 44.0),
                ];
                for (hz_val, lbl, pw) in presets {
                    px = self.draw_pill_button(
                        rt,
                        px,
                        r1_y,
                        pw,
                        22.0,
                        lbl,
                        rs.target_hz == hz_val,
                        HitAction::SetResamplerTargetHz(hz_val),
                        b_hover,
                        b_border,
                        b_accent,
                        b_text,
                        b_sec,
                    ) + 4.0;
                }
                let base_lbl = if rs_est.bypassed {
                    format!("+0.00 ms ({:.2} ms/step)", rs_est.frame_ms)
                } else {
                    format!("+{:.2} ms base ({:.2} ms/step)", rs_est.base_ms, rs_est.frame_ms)
                };
                if px + 10.0 < rs_card.right - 12.0 {
                    draw_text(
                        rt,
                        &base_lbl,
                        &self.fmt_small,
                        D2D_RECT_F {
                            left: px + 6.0,
                            top: r1_y + 2.0,
                            right: rs_card.right - 12.0,
                            bottom: r1_y + 22.0,
                        },
                        b_sec,
                    );
                }

                // Row 2: Jitter buffer slider + delay readout
                let r2_y = rs_card.top + 78.0;
                draw_text(
                    rt,
                    "Jitter buffer",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: rs_card.left + 16.0,
                        top: r2_y,
                        right: rs_card.left + 112.0,
                        bottom: r2_y + 22.0,
                    },
                    b_sec,
                );
                let tx = rs_card.left + 116.0;
                let tw = 190.0_f32.min((rs_card.right - 200.0 - tx).max(90.0));
                let tr_buf = D2D_RECT_F {
                    left: tx,
                    top: r2_y + 3.0,
                    right: tx + tw,
                    bottom: r2_y + 19.0,
                };
                let f_buf = (rs.extra_buffer_ms / 6.0).clamp(0.0, 1.0);
                draw_slider(rt, tr_buf, f_buf, b_border, b_accent);
                self.hits.push(HitRect {
                    rect: tr_buf,
                    action: HitAction::StartRsBufferSlider {
                        track_x: tx,
                        track_w: tw,
                    },
                });
                draw_text(
                    rt,
                    &format!("{:.1} ms  (+{:.2} ms delay)", rs.extra_buffer_ms, rs_est.buffer_ms),
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: tx + tw + 10.0,
                        top: r2_y,
                        right: rs_card.right - 12.0,
                        bottom: r2_y + 22.0,
                    },
                    b_sec,
                );

                // Row 3: Clamped hybrid prediction slider + saved delay readout
                let r3_y = rs_card.top + 106.0;
                draw_text(
                    rt,
                    "Prediction",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: rs_card.left + 16.0,
                        top: r3_y,
                        right: rs_card.left + 112.0,
                        bottom: r3_y + 22.0,
                    },
                    b_sec,
                );
                let tr_pred = D2D_RECT_F {
                    left: tx,
                    top: r3_y + 3.0,
                    right: tx + tw,
                    bottom: r3_y + 19.0,
                };
                let f_pred = (rs.prediction / 0.5).clamp(0.0, 1.0);
                draw_slider(rt, tr_pred, f_pred, b_border, b_accent);
                self.hits.push(HitRect {
                    rect: tr_pred,
                    action: HitAction::StartRsPredictionSlider {
                        track_x: tx,
                        track_w: tw,
                    },
                });
                draw_text(
                    rt,
                    &format!(
                        "{:.0}%  (-{:.2} ms saved · +{:.2} ms net)",
                        rs.prediction * 100.0,
                        rs_est.pred_saved_ms,
                        rs_est.total_ms
                    ),
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: tx + tw + 10.0,
                        top: r3_y,
                        right: rs_card.right - 12.0,
                        bottom: r3_y + 22.0,
                    },
                    b_sec,
                );

                // Row 4: Auto-bypass toggle (+0.00 ms when tablet already >= target Hz)
                let r4_y = rs_card.top + 135.0;
                let ab_tog = D2D_RECT_F {
                    left: rs_card.left + 16.0,
                    top: r4_y + 1.0,
                    right: rs_card.left + 48.0,
                    bottom: r4_y + 19.0,
                };
                draw_toggle(rt, ab_tog, rs.auto_bypass, b_border, b_accent, b_surface);
                self.hits.push(HitRect {
                    rect: ab_tog,
                    action: HitAction::ToggleRsAutoBypass,
                });
                draw_text(
                    rt,
                    "Auto-bypass when tablet >= target Hz  (+0.00 ms)",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: rs_card.left + 58.0,
                        top: r4_y,
                        right: rs_card.right - 12.0,
                        bottom: r4_y + 20.0,
                    },
                    b_sec,
                );
            }
        }
        y += rs_card_h + 10.0;

        let plugins = self.plugins_list.clone();

        for plug in plugins {
            let saved = cfg.plugins.iter().find(|p| p.type_name == plug.type_name);
            let enabled = saved.map(|p| p.enabled).unwrap_or(false);
            let card_h = 50.0 + if enabled { plug.properties.len() as f32 * 34.0 } else { 0.0 };

            let card = D2D_RECT_F {
                left: body.left,
                top: y,
                right: body.right,
                bottom: y + card_h,
            };

            if card.bottom >= body.top + 38.0 && card.top <= body.bottom {
                draw_round_fill(rt, card, 8.0, b_surface);
                draw_round_stroke(rt, card, 8.0, b_border, 1.0);

                // Toggle switch directly on the left of the plugin name
                let tog_r = D2D_RECT_F {
                    left: card.left + 14.0,
                    top: card.top + 15.0,
                    right: card.left + 48.0,
                    bottom: card.top + 35.0,
                };
                draw_toggle(rt, tog_r, enabled, b_border, b_accent, b_surface);
                self.hits.push(HitRect {
                    rect: tog_r,
                    action: HitAction::TogglePlugin(plug.type_name.clone()),
                });

                draw_text(
                    rt,
                    &plug.display_name,
                    &self.fmt_body,
                    D2D_RECT_F {
                        left: card.left + 58.0,
                        top: card.top + 6.0,
                        right: card.right - 14.0,
                        bottom: card.top + 28.0,
                    },
                    b_text,
                );
                draw_text(
                    rt,
                    &plug.position,
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: card.left + 58.0,
                        top: card.top + 26.0,
                        right: card.right - 14.0,
                        bottom: card.top + 44.0,
                    },
                    b_hint,
                );

                if enabled {
                    let mut py = card.top + 52.0;
                    for prop in &plug.properties {
                        let val_str = saved
                            .and_then(|s| s.properties.get(&prop.name))
                            .cloned()
                            .unwrap_or_else(|| prop.default_value.clone());

                        if prop.kind == "bool" {
                            let bval = val_str.eq_ignore_ascii_case("true");
                            let ptog = D2D_RECT_F {
                                left: card.left + 18.0,
                                top: py + 3.0,
                                right: card.left + 50.0,
                                bottom: py + 21.0,
                            };
                            draw_toggle(rt, ptog, bval, b_border, b_accent, b_surface);
                            self.hits.push(HitRect {
                                rect: ptog,
                                action: HitAction::TogglePluginBool {
                                    type_name: plug.type_name.clone(),
                                    prop_name: prop.name.clone(),
                                },
                            });
                            draw_text(
                                rt,
                                &prop.label,
                                &self.fmt_small,
                                D2D_RECT_F {
                                    left: card.left + 60.0,
                                    top: py,
                                    right: card.right - 16.0,
                                    bottom: py + 24.0,
                                },
                                b_sec,
                            );
                        } else {
                            draw_text(
                                rt,
                                &prop.label,
                                &self.fmt_small,
                                D2D_RECT_F {
                                    left: card.left + 18.0,
                                    top: py,
                                    right: card.left + 178.0,
                                    bottom: py + 24.0,
                                },
                                b_sec,
                            );
                            let cur: f32 = val_str.parse().unwrap_or(prop.min);
                            let track_x = card.left + 186.0;
                            let track_w = 210.0_f32.min((card.right - 96.0 - track_x).max(80.0));
                            let track_r = D2D_RECT_F {
                                left: track_x,
                                top: py + 4.0,
                                right: track_x + track_w,
                                bottom: py + 20.0,
                            };
                            let frac = ((cur - prop.min) / (prop.max - prop.min).max(0.0001))
                                .clamp(0.0, 1.0);
                            draw_slider(rt, track_r, frac, b_border, b_accent);
                            self.hits.push(HitRect {
                                rect: track_r,
                                action: HitAction::StartPluginSlider {
                                    type_name: plug.type_name.clone(),
                                    prop_name: prop.name.clone(),
                                    min: prop.min,
                                    max: prop.max,
                                    is_int: prop.kind == "int",
                                    track_x,
                                    track_w,
                                },
                            });

                            let disp = if prop.unit.is_empty() {
                                format!("{:.2}", cur)
                            } else {
                                format!("{:.2} {}", cur, prop.unit)
                            };
                            draw_text(
                                rt,
                                &disp,
                                &self.fmt_small,
                                D2D_RECT_F {
                                    left: track_x + track_w + 10.0,
                                    top: py,
                                    right: card.right - 16.0,
                                    bottom: py + 24.0,
                                },
                                b_text,
                            );
                        }
                        py += 32.0;
                    }
                }
            }

            y += card_h + 10.0;
        }

        unsafe {
            rt.PopAxisAlignedClip();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_plugins_browse(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        body: D2D_RECT_F,
        b_surface: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_err: &ID2D1SolidColorBrush,
    ) {
        // Search box + "+ Repo" button on same row
        let add_repo_w = if self.adding_repo { 210.0 } else { 66.0 };
        let search_r = D2D_RECT_F {
            left: body.left,
            top: body.top + 36.0,
            right: (body.right - add_repo_w - 6.0).max(body.left + 120.0),
            bottom: body.top + 62.0,
        };
        let sh = pt_in_rect(self.mouse_x, self.mouse_y, search_r);
        if sh || self.searching_plugins {
            draw_round_fill(rt, search_r, 6.0, b_hover);
        } else {
            draw_round_fill(rt, search_r, 6.0, b_surface);
        }
        draw_round_stroke(
            rt,
            search_r,
            6.0,
            if self.searching_plugins { b_accent } else { b_border },
            1.0,
        );
        let search_txt = if self.searching_plugins {
            format!("{}|", self.plugin_search_text)
        } else if self.plugin_search_text.is_empty() {
            "Search plugins...".to_string()
        } else {
            self.plugin_search_text.clone()
        };
        draw_text(
            rt,
            &search_txt,
            &self.fmt_small,
            D2D_RECT_F {
                left: search_r.left + 10.0,
                top: search_r.top,
                right: search_r.right - 10.0,
                bottom: search_r.bottom,
            },
            if self.plugin_search_text.is_empty() && !self.searching_plugins {
                b_hint
            } else {
                b_text
            },
        );
        self.hits.push(HitRect {
            rect: search_r,
            action: HitAction::FocusPluginSearch,
        });

        let repo_btn_x = search_r.right + 6.0;
        if self.adding_repo {
            let rr = D2D_RECT_F {
                left: repo_btn_x,
                top: search_r.top,
                right: body.right,
                bottom: search_r.bottom,
            };
            draw_round_fill(rt, rr, 6.0, b_hover);
            draw_round_stroke(rt, rr, 6.0, b_accent, 1.0);
            let rtxt = if self.repo_input_text.is_empty() {
                "owner/repo or URL...|".to_string()
            } else {
                format!("{}|", self.repo_input_text)
            };
            draw_text(
                rt,
                &rtxt,
                &self.fmt_small,
                D2D_RECT_F {
                    left: rr.left + 8.0,
                    top: rr.top,
                    right: rr.right - 8.0,
                    bottom: rr.bottom,
                },
                if self.repo_input_text.is_empty() { b_hint } else { b_text },
            );
        } else {
            let _ = self.draw_pill_button(
                rt,
                repo_btn_x,
                search_r.top,
                add_repo_w,
                26.0,
                "+ Repo",
                false,
                HitAction::StartAddRepo,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        }

        // Compact repo source chips (right-click a repo chip to remove)
        let repos = self.state.config.read().plugin_repos.clone();
        let mut rx = body.left;
        let repo_row_y = body.top + 68.0;
        for (ridx, rname) in repos.iter().enumerate() {
            let clean = rname
                .trim_start_matches("https://github.com/")
                .trim_start_matches("http://github.com/")
                .trim_end_matches(".git")
                .trim_end_matches('/');
            let short = if clean.eq_ignore_ascii_case("OpenTabletDriver/Plugin-Repository") {
                "OpenTabletDriver"
            } else {
                clean.rsplit('/').next().unwrap_or(clean)
            };
            let rw = ((short.len() as f32 * 6.4) + 16.0).clamp(58.0, 160.0);
            if rx + rw > body.right {
                break;
            }
            let rr = D2D_RECT_F {
                left: rx,
                top: repo_row_y,
                right: rx + rw,
                bottom: repo_row_y + 20.0,
            };
            draw_round_stroke(rt, rr, 5.0, b_border, 1.0);
            draw_text(rt, short, &self.fmt_small_center, rr, b_hint);
            self.hits.push(HitRect {
                rect: rr,
                action: HitAction::RepoChipNoop(ridx),
            });
            rx += rw + 6.0;
        }

        let list_clip = D2D_RECT_F {
            left: body.left,
            top: body.top + 96.0,
            right: body.right,
            bottom: body.bottom,
        };

        let (loading, busy_folder, error, catalog) = {
            let st = self.repo_state.lock();
            (
                st.loading,
                st.busy_folder.clone(),
                st.error.clone(),
                st.catalog.clone(),
            )
        };

        if loading && catalog.is_empty() {
            draw_text(
                rt,
                "Fetching plugin catalog from GitHub...",
                &self.fmt_body_center,
                D2D_RECT_F {
                    left: list_clip.left,
                    top: list_clip.top + 20.0,
                    right: list_clip.right,
                    bottom: list_clip.top + 56.0,
                },
                b_sec,
            );
            return;
        }

        if let Some(err) = error {
            draw_text(
                rt,
                &err,
                &self.fmt_small,
                D2D_RECT_F {
                    left: list_clip.left,
                    top: list_clip.top,
                    right: list_clip.right,
                    bottom: list_clip.top + 22.0,
                },
                b_err,
            );
        }

        let query = self.plugin_search_text.trim().to_lowercase();
        let mut y = list_clip.top - self.browse_scroll_y;

        unsafe {
            rt.PushAxisAlignedClip(
                &list_clip,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        // Partition into "Popular plugins" (top) and "All plugins" when not filtering
        let mut popular_indices = Vec::new();
        let mut other_indices = Vec::new();
        for (idx, p) in catalog.iter().enumerate() {
            if !query.is_empty()
                && !p.name.to_lowercase().contains(&query)
                && !p.owner.to_lowercase().contains(&query)
                && !p.description.to_lowercase().contains(&query)
            {
                continue;
            }
            if query.is_empty() && p.is_popular {
                popular_indices.push(idx);
            } else {
                other_indices.push(idx);
            }
        }

        let sections: Vec<(&str, Vec<usize>)> = if query.is_empty() && !popular_indices.is_empty() {
            vec![
                ("Popular plugins", popular_indices),
                ("All plugins", other_indices),
            ]
        } else {
            vec![("", other_indices)]
        };

        for (sec_title, indices) in sections {
            if !sec_title.is_empty() {
                let hdr = D2D_RECT_F {
                    left: list_clip.left + 2.0,
                    top: y,
                    right: list_clip.right,
                    bottom: y + 20.0,
                };
                if hdr.bottom >= list_clip.top && hdr.top <= list_clip.bottom {
                    draw_text(rt, sec_title, &self.fmt_small, hdr, b_sec);
                }
                y += 22.0;
            }

            let desc_avail_w = (list_clip.right - list_clip.left - 110.0).max(120.0);
            for idx in indices {
                let p = &catalog[idx];
                let card_h = if p.description.is_empty() {
                    34.0
                } else {
                    let wide: Vec<u16> = p.description.encode_utf16().collect();
                    let desc_h = unsafe {
                        self.dwrite_factory
                            .CreateTextLayout(&wide, &self.fmt_small_top, desc_avail_w, 120.0)
                            .and_then(|layout| {
                                let mut m = DWRITE_TEXT_METRICS::default();
                                layout.GetMetrics(&mut m)?;
                                Ok(m.height)
                            })
                            .unwrap_or(16.0)
                    };
                    (24.0 + desc_h.ceil() + 8.0).clamp(44.0, 96.0)
                };
                let card = D2D_RECT_F {
                    left: list_clip.left,
                    top: y,
                    right: list_clip.right,
                    bottom: y + card_h,
                };
                if card.bottom >= list_clip.top && card.top <= list_clip.bottom {
                    draw_round_fill(rt, card, 6.0, b_surface);
                    draw_round_stroke(rt, card, 6.0, b_border, 1.0);

                    let title_line = format!("{}  ·  {}  v{}", p.name, p.owner, p.version);
                    draw_text(
                        rt,
                        &title_line,
                        &self.fmt_body,
                        D2D_RECT_F {
                            left: card.left + 12.0,
                            top: card.top + 5.0,
                            right: card.right - 98.0,
                            bottom: card.top + 23.0,
                        },
                        b_text,
                    );
                    if !p.description.is_empty() {
                        draw_text(
                            rt,
                            &p.description,
                            &self.fmt_small_top,
                            D2D_RECT_F {
                                left: card.left + 12.0,
                                top: card.top + 24.0,
                                right: card.right - 98.0,
                                bottom: card.bottom - 4.0,
                            },
                            b_hint,
                        );
                    }

                    let is_busy = busy_folder.as_deref() == Some(p.folder_name.as_str());
                    let btn_top = card.top + (card_h - 24.0) * 0.5;
                    let btn_r = D2D_RECT_F {
                        left: card.right - 84.0,
                        top: btn_top,
                        right: card.right - 12.0,
                        bottom: btn_top + 24.0,
                    };
                    if is_busy {
                        draw_round_stroke(rt, btn_r, 6.0, b_border, 1.0);
                        draw_text(rt, "...", &self.fmt_small_center, btn_r, b_hint);
                    } else if p.installed {
                        let hov = pt_in_rect(self.mouse_x, self.mouse_y, btn_r);
                        if hov {
                            draw_round_fill(rt, btn_r, 6.0, b_hover);
                            draw_round_stroke(rt, btn_r, 6.0, b_err, 1.0);
                            draw_text(rt, "Remove", &self.fmt_small_center, btn_r, b_err);
                        } else {
                            draw_round_stroke(rt, btn_r, 6.0, b_accent, 1.0);
                            draw_text(rt, "Installed", &self.fmt_small_center, btn_r, b_text);
                        }
                        self.hits.push(HitRect {
                            rect: btn_r,
                            action: HitAction::UninstallRepoPlugin(idx),
                        });
                    } else {
                        let _ = self.draw_pill_button(
                            rt,
                            btn_r.left,
                            btn_r.top,
                            btn_r.right - btn_r.left,
                            btn_r.bottom - btn_r.top,
                            "Install",
                            false,
                            HitAction::InstallRepoPlugin(idx),
                            b_hover,
                            b_border,
                            b_accent,
                            b_text,
                            b_sec,
                        );
                    }
                }
                y += card_h + 7.0;
            }
            if !sec_title.is_empty() {
                y += 6.0;
            }
        }

        unsafe {
            rt.PopAxisAlignedClip();
        }
    }

    fn trigger_repo_fetch(&self) {
        {
            let mut st = self.repo_state.lock();
            if st.loading {
                return;
            }
            st.loading = true;
            st.loaded_once = true;
            st.error = None;
            st.dirty = true;
        }
        let repos = self.state.config.read().plugin_repos.clone();
        let repo_state = Arc::clone(&self.repo_state);
        std::thread::spawn(move || {
            let res = plugin_repo::fetch_catalogs(&repos);
            let mut st = repo_state.lock();
            st.loading = false;
            match res {
                Ok(list) => {
                    st.catalog = list;
                    st.error = None;
                }
                Err(e) => {
                    st.error = Some(e);
                }
            }
            st.dirty = true;
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_settings_tab(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        body: D2D_RECT_F,
        b_surface: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_err: &ID2D1SolidColorBrush,
    ) {
        let cfg = self.state.config.read().clone();
        let mut y = body.top - self.settings_scroll_y;
        unsafe {
            rt.PushAxisAlignedClip(&body, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        // Card 1: Appearance (Grey/Black + visual color swatches + up to 5 custom colors + toggles)
        let app_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 234.0,
        };
        draw_round_fill(rt, app_card, 8.0, b_surface);
        draw_round_stroke(rt, app_card, 8.0, b_border, 1.0);

        draw_text(
            rt,
            "Appearance",
            &self.fmt_heading,
            D2D_RECT_F {
                left: app_card.left + 16.0,
                top: app_card.top + 10.0,
                right: app_card.right - 16.0,
                bottom: app_card.top + 30.0,
            },
            b_text,
        );

        draw_text(
            rt,
            "Theme",
            &self.fmt_body,
            D2D_RECT_F {
                left: app_card.left + 16.0,
                top: app_card.top + 40.0,
                right: app_card.left + 84.0,
                bottom: app_card.top + 66.0,
            },
            b_sec,
        );
        let x1 = self.draw_pill_button(
            rt,
            app_card.left + 84.0,
            app_card.top + 40.0,
            58.0,
            26.0,
            "Grey",
            cfg.theme_mode == ThemeMode::DarkGrey,
            HitAction::SetTheme(ThemeMode::DarkGrey),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        let _ = self.draw_pill_button(
            rt,
            x1 + 6.0,
            app_card.top + 40.0,
            58.0,
            26.0,
            "Black",
            cfg.theme_mode == ThemeMode::PureBlack,
            HitAction::SetTheme(ThemeMode::PureBlack),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );

        // Color swatches (White + simple presets + up to 5 custom colors + '+' picker)
        draw_text(
            rt,
            "Color",
            &self.fmt_body,
            D2D_RECT_F {
                left: app_card.left + 16.0,
                top: app_card.top + 76.0,
                right: app_card.left + 84.0,
                bottom: app_card.top + 102.0,
            },
            b_sec,
        );
        let sw_cy = app_card.top + 89.0;
        let mut sx = app_card.left + 94.0;
        let sw_r = 9.0;

        for preset in AccentPreset::ALL {
            let is_selected = cfg.custom_accent.is_none() && cfg.accent == preset;
            let hit_r = D2D_RECT_F {
                left: sx - sw_r - 2.0,
                top: sw_cy - sw_r - 2.0,
                right: sx + sw_r + 2.0,
                bottom: sw_cy + sw_r + 2.0,
            };
            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: sx, y: sw_cy },
                radiusX: sw_r,
                radiusY: sw_r,
            };
            unsafe {
                if let Some((r, g, b)) = preset.rgb() {
                    let c = D2D1_COLOR_F {
                        r: r as f32 / 255.0,
                        g: g as f32 / 255.0,
                        b: b as f32 / 255.0,
                        a: 1.0,
                    };
                    if let Ok(br) = rt.CreateSolidColorBrush(&c, None) {
                        rt.FillEllipse(&ell, &br);
                    }
                } else {
                    // Monochrome swatch with diagonal slash
                    rt.DrawEllipse(&ell, b_sec, 1.2, None);
                    rt.DrawLine(
                        D2D_POINT_2F { x: sx - 5.5, y: sw_cy + 5.5 },
                        D2D_POINT_2F { x: sx + 5.5, y: sw_cy - 5.5 },
                        b_sec,
                        1.2,
                        None,
                    );
                }
                if is_selected {
                    let ring = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: sx, y: sw_cy },
                        radiusX: sw_r + 3.0,
                        radiusY: sw_r + 3.0,
                    };
                    rt.DrawEllipse(&ring, b_text, 1.5, None);
                }
            }
            self.hits.push(HitRect {
                rect: hit_r,
                action: HitAction::SetAccent(preset),
            });
            sx += 28.0;
        }

        // Separator before custom colors
        if !cfg.custom_accents.is_empty() || cfg.custom_accents.len() < MAX_CUSTOM_COLORS {
            unsafe {
                rt.DrawLine(
                    D2D_POINT_2F { x: sx - 8.0, y: sw_cy - 8.0 },
                    D2D_POINT_2F { x: sx - 8.0, y: sw_cy + 8.0 },
                    b_border,
                    1.0,
                    None,
                );
            }
            sx += 6.0;
        }

        for (idx, hex) in cfg.custom_accents.iter().enumerate() {
            let is_selected = cfg.custom_accent.as_deref() == Some(hex.as_str());
            let hit_r = D2D_RECT_F {
                left: sx - sw_r - 2.0,
                top: sw_cy - sw_r - 2.0,
                right: sx + sw_r + 2.0,
                bottom: sw_cy + sw_r + 2.0,
            };
            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: sx, y: sw_cy },
                radiusX: sw_r,
                radiusY: sw_r,
            };
            unsafe {
                if let Some((r, g, b)) = parse_hex_rgb(hex) {
                    let c = D2D1_COLOR_F {
                        r: r as f32 / 255.0,
                        g: g as f32 / 255.0,
                        b: b as f32 / 255.0,
                        a: 1.0,
                    };
                    if let Ok(br) = rt.CreateSolidColorBrush(&c, None) {
                        rt.FillEllipse(&ell, &br);
                    }
                }
                if is_selected {
                    let ring = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: sx, y: sw_cy },
                        radiusX: sw_r + 3.0,
                        radiusY: sw_r + 3.0,
                    };
                    rt.DrawEllipse(&ring, b_text, 1.5, None);
                }
            }
            self.hits.push(HitRect {
                rect: hit_r,
                action: HitAction::SelectCustomAccent(idx),
            });
            sx += 28.0;
        }

        if cfg.custom_accents.len() < MAX_CUSTOM_COLORS {
            let _ = self.draw_pill_button(
                rt,
                sx - sw_r,
                sw_cy - 11.0,
                22.0,
                22.0,
                "+",
                false,
                HitAction::AddCustomAccent,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        }

        self.draw_setting_toggle_row(
            rt,
            app_card.left + 16.0,
            app_card.right - 16.0,
            app_card.top + 112.0,
            "Round numbers (2 decimals)",
            cfg.round_display_values,
            HitAction::ToggleRoundValues,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        self.draw_setting_toggle_row(
            rt,
            app_card.left + 16.0,
            app_card.right - 16.0,
            app_card.top + 142.0,
            "Show dimensions",
            cfg.show_area_dimensions,
            HitAction::ToggleAreaDimensions,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        self.draw_setting_toggle_row(
            rt,
            app_card.left + 16.0,
            app_card.right - 16.0,
            app_card.top + 172.0,
            "Show aspect ratio",
            cfg.show_aspect_ratio,
            HitAction::ToggleAspectRatio,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        self.draw_setting_toggle_row(
            rt,
            app_card.left + 16.0,
            app_card.right - 16.0,
            app_card.top + 202.0,
            "osu! playfield overlay",
            cfg.osu_playfield_monitor.is_some(),
            HitAction::ToggleOsuPlayfield,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );

        y = app_card.bottom + 12.0;

        // Card 2: Input
        let in_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 196.0,
        };
        draw_round_fill(rt, in_card, 8.0, b_surface);
        draw_round_stroke(rt, in_card, 8.0, b_border, 1.0);

        draw_text(
            rt,
            "Input",
            &self.fmt_heading,
            D2D_RECT_F {
                left: in_card.left + 16.0,
                top: in_card.top + 10.0,
                right: in_card.right - 16.0,
                bottom: in_card.top + 30.0,
            },
            b_text,
        );

        self.draw_setting_toggle_row(
            rt,
            in_card.left + 16.0,
            in_card.right - 16.0,
            in_card.top + 38.0,
            "Pen tip click",
            cfg.enable_tip_click,
            HitAction::ToggleTipClick,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );

        // Compact tip threshold slider right beside its label
        let ty = in_card.top + 68.0;
        draw_text(
            rt,
            "Tip threshold",
            &self.fmt_body,
            D2D_RECT_F {
                left: in_card.left + 16.0,
                top: ty,
                right: in_card.left + 112.0,
                bottom: ty + 24.0,
            },
            b_sec,
        );
        let track_x = in_card.left + 116.0;
        let track_w = 190.0_f32.min((in_card.right - 84.0 - track_x).max(80.0));
        let track_r = D2D_RECT_F {
            left: track_x,
            top: ty + 4.0,
            right: track_x + track_w,
            bottom: ty + 20.0,
        };
        let frac = ((cfg.tip_threshold - 0.01) / 0.49).clamp(0.0, 1.0);
        draw_slider(rt, track_r, frac, b_border, b_accent);
        self.hits.push(HitRect {
            rect: track_r,
            action: HitAction::StartTipSlider { track_x, track_w },
        });
        draw_text(
            rt,
            &format!("{:.0}%", cfg.tip_threshold * 100.0),
            &self.fmt_small,
            D2D_RECT_F {
                left: track_x + track_w + 10.0,
                top: ty,
                right: track_x + track_w + 60.0,
                bottom: ty + 24.0,
            },
            b_text,
        );

        self.draw_setting_toggle_row(
            rt,
            in_card.left + 16.0,
            in_card.right - 16.0,
            in_card.top + 98.0,
            "Disable pen buttons",
            cfg.disable_pen_buttons,
            HitAction::ToggleDisableButtons,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        self.draw_setting_toggle_row(
            rt,
            in_card.left + 16.0,
            in_card.right - 16.0,
            in_card.top + 128.0,
            "Reach other monitors",
            cfg.allow_other_monitors,
            HitAction::ToggleAllowOtherMonitors,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );

        // Main monitor picker row (compact labels right next to "Main monitor")
        let mm_y = in_card.top + 160.0;
        draw_text(
            rt,
            "Main monitor",
            &self.fmt_body,
            D2D_RECT_F {
                left: in_card.left + 16.0,
                top: mm_y,
                right: in_card.left + 112.0,
                bottom: mm_y + 26.0,
            },
            b_sec,
        );
        let mons = self.state.monitors.read().clone();
        let mut mx = in_card.left + 116.0;
        for m in &mons {
            let lbl = format!("Display {}", m.index + 1);
            let mw = 74.0;
            mx = self.draw_pill_button(
                rt,
                mx,
                mm_y,
                mw,
                26.0,
                &lbl,
                cfg.monitor_index == m.index as i32,
                HitAction::SetMainMonitor(m.index as i32),
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            ) + 6.0;
        }

        y = in_card.bottom + 12.0;

        // Card 3: System
        let sys_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 136.0,
        };
        draw_round_fill(rt, sys_card, 8.0, b_surface);
        draw_round_stroke(rt, sys_card, 8.0, b_border, 1.0);

        draw_text(
            rt,
            "System",
            &self.fmt_heading,
            D2D_RECT_F {
                left: sys_card.left + 16.0,
                top: sys_card.top + 10.0,
                right: sys_card.right - 16.0,
                bottom: sys_card.top + 30.0,
            },
            b_text,
        );

        self.draw_setting_toggle_row(
            rt,
            sys_card.left + 16.0,
            sys_card.right - 16.0,
            sys_card.top + 38.0,
            "Close to tray",
            cfg.close_to_tray,
            HitAction::ToggleCloseToTray,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        self.draw_setting_toggle_row(
            rt,
            sys_card.left + 16.0,
            sys_card.right - 16.0,
            sys_card.top + 68.0,
            "Run at startup",
            cfg.run_at_startup,
            HitAction::ToggleRunAtStartup,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );

        // Import OTD + Reset defaults buttons in System card
        let imp_end = self.draw_pill_button(
            rt,
            sys_card.left + 16.0,
            sys_card.top + 100.0,
            116.0,
            26.0,
            "Import OTD",
            false,
            HitAction::ImportOtd,
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );

        let reset_r = D2D_RECT_F {
            left: imp_end + 8.0,
            top: sys_card.top + 100.0,
            right: imp_end + 116.0,
            bottom: sys_card.top + 126.0,
        };
        if pt_in_rect(self.mouse_x, self.mouse_y, reset_r) {
            draw_round_fill(rt, reset_r, 6.0, b_hover);
        }
        draw_round_stroke(rt, reset_r, 6.0, b_err, 1.0);
        draw_text(rt, "Reset Defaults", &self.fmt_body_center, reset_r, b_err);
        self.hits.push(HitRect {
            rect: reset_r,
            action: HitAction::ResetDefaults,
        });

        y = sys_card.bottom + 12.0;

        // Card 4: 1000Hz Stability + High-Res 48x30 Surface Quality Map + In-Game Drop Alert
        let diag_on = self.state.diag_active.load(Ordering::Relaxed);
        let has_sz = cfg.safe_zone.has_margins();
        let has_saved_map = cfg.safe_zone.saved_quality_grid.len() == STABILITY_GRID_W * STABILITY_GRID_H;
        let show_map = diag_on || has_saved_map;
        let diag_h = if diag_on {
            344.0
        } else if show_map {
            286.0
        } else {
            116.0
        };
        let diag_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + diag_h,
        };
        draw_round_fill(rt, diag_card, 8.0, b_surface);
        draw_round_stroke(rt, diag_card, 8.0, b_border, 1.0);

        draw_text(
            rt,
            "1000Hz Stability",
            &self.fmt_heading,
            D2D_RECT_F {
                left: diag_card.left + 16.0,
                top: diag_card.top + 11.0,
                right: diag_card.left + 160.0,
                bottom: diag_card.top + 37.0,
            },
            b_text,
        );
        let btn_x2 = self.draw_pill_button(
            rt,
            diag_card.left + 160.0,
            diag_card.top + 11.0,
            60.0,
            26.0,
            if diag_on { "Stop" } else { "Start" },
            diag_on,
            HitAction::ToggleDiagTest,
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        if diag_on {
            let btn_x3 = self.draw_pill_button(
                rt,
                btn_x2 + 6.0,
                diag_card.top + 11.0,
                54.0,
                26.0,
                "Reset",
                false,
                HitAction::ResetDiagTest,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
            let _ = self.draw_pill_button(
                rt,
                btn_x3 + 6.0,
                diag_card.top + 11.0,
                122.0,
                26.0,
                "Save Map & Zone",
                false,
                HitAction::ApplySafeZone,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        }

        let mut dy = diag_card.top + 44.0;

        if diag_on {
            let snap = self.state.stability.lock().clone();
            let stats_str = if snap.total_samples > 0 {
                format!(
                    "Avg {:.2} ms  ·  Min {:.2} ms  ·  p99 {:.2} ms  ·  Drops: {}  (Pen input paused - use mouse to Stop)",
                    snap.avg_ms, snap.min_ms, snap.p99_ms, snap.drops
                )
            } else {
                "Pen input paused - sweep pen across your tablet (use mouse to Stop)".to_string()
            };
            draw_text(
                rt,
                &stats_str,
                &self.fmt_small,
                D2D_RECT_F {
                    left: diag_card.left + 16.0,
                    top: dy,
                    right: diag_card.right - 16.0,
                    bottom: dy + 18.0,
                },
                b_sec,
            );
            dy += 22.0;

            // Compact full-width sparkline (38px tall)
            let g_r = D2D_RECT_F {
                left: diag_card.left + 16.0,
                top: dy,
                right: diag_card.right - 16.0,
                bottom: dy + 38.0,
            };
            draw_round_stroke(rt, g_r, 4.0, b_border, 1.0);
            let gw = g_r.right - g_r.left;
            let gh = g_r.bottom - g_r.top;
            let y_1ms = g_r.bottom - (1.0 / 2.5) * gh;
            unsafe {
                rt.DrawLine(
                    D2D_POINT_2F { x: g_r.left, y: y_1ms },
                    D2D_POINT_2F { x: g_r.right, y: y_1ms },
                    b_border,
                    0.8,
                    None,
                );
                if snap.intervals_ms.len() >= 2 {
                    let n = (snap.intervals_ms.len() - 1) as f32;
                    for i in 0..snap.intervals_ms.len() - 1 {
                        let x0 = g_r.left + (i as f32 / n) * gw;
                        let x1 = g_r.left + ((i + 1) as f32 / n) * gw;
                        let y0 = g_r.bottom - (snap.intervals_ms[i].clamp(0.0, 2.5) / 2.5) * gh;
                        let y1 = g_r.bottom - (snap.intervals_ms[i + 1].clamp(0.0, 2.5) / 2.5) * gh;
                        rt.DrawLine(
                            D2D_POINT_2F { x: x0, y: y0 },
                            D2D_POINT_2F { x: x1, y: y1 },
                            b_accent,
                            1.25,
                            None,
                        );
                    }
                }
            }
            dy += 46.0;
        }

        // Large high-res 48x30 5-level gradient Surface Quality Map (persisted & live!)
        if show_map {
            let snap = self.state.stability.lock().clone();
            let (tw_mm, th_mm) = self.tablet_dims_mm();
            let map_h = 152.0;
            let map_w = (map_h * (tw_mm / th_mm.max(1.0))).min(diag_card.right - diag_card.left - 32.0);
            let map_r = D2D_RECT_F {
                left: diag_card.left + 16.0,
                top: dy,
                right: diag_card.left + 16.0 + map_w,
                bottom: dy + map_h,
            };
            let cell_w = map_w / STABILITY_GRID_W as f32;
            let cell_h = map_h / STABILITY_GRID_H as f32;
            let flipped = cfg.flip_tablet_preview;

            unsafe {
                // 5-level quality gradient: Optimal (mint), Great (lime), Fair (amber), Poor (orange), Bad (red)
                let c_opt = D2D1_COLOR_F { r: 0.25, g: 0.82, b: 0.60, a: 0.48 };
                let c_grt = D2D1_COLOR_F { r: 0.58, g: 0.84, b: 0.34, a: 0.48 };
                let c_far = D2D1_COLOR_F { r: 0.94, g: 0.72, b: 0.16, a: 0.54 };
                let c_por = D2D1_COLOR_F { r: 0.95, g: 0.48, b: 0.18, a: 0.62 };
                let c_bad = D2D1_COLOR_F { r: 0.90, g: 0.25, b: 0.28, a: 0.72 };
                let b_opt = rt.CreateSolidColorBrush(&c_opt, None).ok();
                let b_grt = rt.CreateSolidColorBrush(&c_grt, None).ok();
                let b_far = rt.CreateSolidColorBrush(&c_far, None).ok();
                let b_por = rt.CreateSolidColorBrush(&c_por, None).ok();
                let b_bad = rt.CreateSolidColorBrush(&c_bad, None).ok();

                for gy in 0..STABILITY_GRID_H {
                    for gx in 0..STABILITY_GRID_W {
                        let q = snap.cell_quality(gy * STABILITY_GRID_W + gx);
                        if q == 0 {
                            continue;
                        }
                        let vx = if flipped { STABILITY_GRID_W - 1 - gx } else { gx };
                        let vy = if flipped { STABILITY_GRID_H - 1 - gy } else { gy };
                        let cr = D2D_RECT_F {
                            left: map_r.left + vx as f32 * cell_w,
                            top: map_r.top + vy as f32 * cell_h,
                            right: map_r.left + (vx + 1) as f32 * cell_w,
                            bottom: map_r.top + (vy + 1) as f32 * cell_h,
                        };
                        let br = if q >= 92 {
                            &b_opt
                        } else if q >= 80 {
                            &b_grt
                        } else if q >= 65 {
                            &b_far
                        } else if q >= 45 {
                            &b_por
                        } else {
                            &b_bad
                        };
                        if let Some(b) = br {
                            rt.FillRectangle(&cr, b);
                        }
                    }
                }

                // Draw current active osu! area outline on the heatmap so you see how it overlaps
                let vis_ax = if flipped { tw_mm - cfg.tablet_area.x } else { cfg.tablet_area.x };
                let vis_ay = if flipped { th_mm - cfg.tablet_area.y } else { cfg.tablet_area.y };
                let ax_c = map_r.left + (vis_ax / tw_mm) * map_w;
                let ay_c = map_r.top + (vis_ay / th_mm) * map_h;
                let aw_p = (cfg.tablet_area.width / tw_mm) * map_w;
                let ah_p = (cfg.tablet_area.height / th_mm) * map_h;
                rt.DrawRectangle(
                    &D2D_RECT_F {
                        left: ax_c - aw_p * 0.5,
                        top: ay_c - ah_p * 0.5,
                        right: ax_c + aw_p * 0.5,
                        bottom: ay_c + ah_p * 0.5,
                    },
                    b_text,
                    1.0,
                    None,
                );

                // Live pen position dot on the surface map
                if self.state.pen_in_range.load(Ordering::Relaxed) {
                    let px_mm = self.state.pen_mm_x_x100.load(Ordering::Relaxed) as f32 / 100.0;
                    let py_mm = self.state.pen_mm_y_x100.load(Ordering::Relaxed) as f32 / 100.0;
                    let vpx = if flipped { tw_mm - px_mm } else { px_mm };
                    let vpy = if flipped { th_mm - py_mm } else { py_mm };
                    let dot = D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: map_r.left + (vpx / tw_mm).clamp(0.0, 1.0) * map_w,
                            y: map_r.top + (vpy / th_mm).clamp(0.0, 1.0) * map_h,
                        },
                        radiusX: 3.5,
                        radiusY: 3.5,
                    };
                    rt.FillEllipse(&dot, b_text);
                }

                rt.DrawRectangle(&map_r, b_border, 1.0, None);
            }

            // Right side of heatmap: compact legend + Block Bad Edges toggle
            let leg_x = map_r.right + 14.0;
            if leg_x + 120.0 < diag_card.right {
                draw_text(
                    rt,
                    "Surface Quality",
                    &self.fmt_small,
                    D2D_RECT_F { left: leg_x, top: dy, right: diag_card.right - 12.0, bottom: dy + 18.0 },
                    b_text,
                );
                let legend = [
                    ("Optimal (1000Hz)", D2D1_COLOR_F { r: 0.25, g: 0.82, b: 0.60, a: 0.85 }),
                    ("Good (<1% drops)", D2D1_COLOR_F { r: 0.58, g: 0.84, b: 0.34, a: 0.85 }),
                    ("Fair (1-3% drops)", D2D1_COLOR_F { r: 0.94, g: 0.72, b: 0.16, a: 0.85 }),
                    ("Poor (3-8% drops)", D2D1_COLOR_F { r: 0.95, g: 0.48, b: 0.18, a: 0.85 }),
                    ("Bad (>8% drops)", D2D1_COLOR_F { r: 0.90, g: 0.25, b: 0.28, a: 0.90 }),
                ];
                let mut ly = dy + 22.0;
                for (lbl, col) in legend {
                    unsafe {
                        if let Ok(br) = rt.CreateSolidColorBrush(&col, None) {
                            rt.FillRectangle(
                                &D2D_RECT_F { left: leg_x, top: ly + 4.0, right: leg_x + 10.0, bottom: ly + 14.0 },
                                &br,
                            );
                        }
                    }
                    draw_text(
                        rt,
                        lbl,
                        &self.fmt_small,
                        D2D_RECT_F { left: leg_x + 16.0, top: ly, right: diag_card.right - 12.0, bottom: ly + 18.0 },
                        b_hint,
                    );
                    ly += 19.0;
                }
                if has_sz {
                    self.draw_setting_toggle_row(
                        rt,
                        leg_x,
                        diag_card.right - 12.0,
                        ly + 6.0,
                        "Block bad edges",
                        cfg.safe_zone.enabled,
                        HitAction::ToggleSafeZoneBlock,
                        b_sec,
                        b_border,
                        b_accent,
                        b_surface,
                    );
                }
            }
            dy += map_h + 12.0;
        }

        // In-game drop alert toggle
        self.draw_setting_toggle_row(
            rt,
            diag_card.left + 16.0,
            diag_card.right - 16.0,
            dy,
            "Alert on drops in active area",
            cfg.safe_zone.area_drop_alert,
            HitAction::ToggleAreaDropAlert,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        draw_text(
            rt,
            "~0.00002 ms overhead, background notification only",
            &self.fmt_small,
            D2D_RECT_F {
                left: diag_card.left + 58.0,
                top: dy + 23.0,
                right: diag_card.right - 16.0,
                bottom: dy + 40.0,
            },
            b_hint,
        );

        unsafe {
            rt.PopAxisAlignedClip();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_setting_toggle_row(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        left: f32,
        right: f32,
        top: f32,
        label: &str,
        value: bool,
        action: HitAction,
        b_sec: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_surface: &ID2D1SolidColorBrush,
    ) {
        // Toggle switch directly on the left of its label (zero eye-travel across the window)
        let tog_r = D2D_RECT_F {
            left,
            top: top + 3.0,
            right: left + 32.0,
            bottom: top + 21.0,
        };
        draw_toggle(rt, tog_r, value, b_border, b_accent, b_surface);
        draw_text(
            rt,
            label,
            &self.fmt_body,
            D2D_RECT_F {
                left: left + 42.0,
                top,
                right,
                bottom: top + 24.0,
            },
            b_sec,
        );
        // Make both toggle and label clickable
        self.hits.push(HitRect {
            rect: D2D_RECT_F {
                left,
                top,
                right: (left + 42.0 + label.len() as f32 * 7.5).min(right),
                bottom: top + 24.0,
            },
            action,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill_button(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        active: bool,
        action: HitAction,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
    ) -> f32 {
        let r = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let hovered = pt_in_rect(self.mouse_x, self.mouse_y, r);
        if hovered || active {
            draw_round_fill(rt, r, 6.0, b_hover);
        }
        draw_round_stroke(rt, r, 6.0, if active { b_accent } else { b_border }, 1.0);
        draw_text(
            rt,
            label,
            &self.fmt_body_center,
            r,
            if active || hovered { b_text } else { b_sec },
        );
        self.hits.push(HitRect { rect: r, action });
        x + w
    }

    fn on_lbutton_down(&mut self, x: f32, y: f32) {
        self.mouse_x = x;
        self.mouse_y = y;

        // Commit/clear any open text input when clicking elsewhere
        let had_focus = self.editing_field.is_some()
            || self.naming_preset
            || self.searching_plugins
            || self.adding_repo;

        if self.editing_field.is_some() {
            self.commit_numeric_edit();
        }
        if self.naming_preset {
            self.naming_preset = false;
            self.preset_name_text.clear();
        }
        if self.searching_plugins {
            self.searching_plugins = false;
        }
        if self.adding_repo {
            self.adding_repo = false;
            self.repo_input_text.clear();
        }

        // Check interactive canvas drag (reposition only, disabled when area is locked)
        if self.tab == Tab::Area && !self.state.config.read().area_locked {
            if let Some(geom) = self.canvas_geom {
                if let Some(mode) = self.hit_test_canvas(x, y, geom) {
                    let cfg = self.state.config.read();
                    self.drag_mode = mode;
                    self.drag_start_x = x;
                    self.drag_start_y = y;
                    if self.area_view == AreaView::Tablet {
                        self.drag_orig_x = cfg.tablet_area.x;
                        self.drag_orig_y = cfg.tablet_area.y;
                    } else {
                        self.drag_orig_x = cfg.display_area.x;
                        self.drag_orig_y = cfg.display_area.y;
                    }
                    self.drag_pushed_undo = false;
                    drop(cfg);
                    if had_focus {
                        self.render();
                    }
                    return;
                }
            }
        }

        // Check registered UI hit rects
        let clicked = self
            .hits
            .iter()
            .rev()
            .find(|h| pt_in_rect(x, y, h.rect))
            .map(|h| h.action.clone());

        if let Some(action) = clicked {
            self.handle_action(action, x);
            self.render();
        } else if had_focus {
            self.render();
        }
    }

    fn clear_all_focus(&mut self) {
        let had = self.editing_field.is_some()
            || self.naming_preset
            || self.searching_plugins
            || self.adding_repo
            || self.drag_mode != AreaDragMode::None
            || !matches!(self.active_slider, ActiveSlider::None);
        if self.editing_field.is_some() {
            self.commit_numeric_edit();
        }
        self.naming_preset = false;
        self.preset_name_text.clear();
        self.searching_plugins = false;
        self.adding_repo = false;
        self.repo_input_text.clear();
        self.drag_mode = AreaDragMode::None;
        self.snap_guide_x = None;
        self.snap_guide_y = None;
        self.active_slider = ActiveSlider::None;
        if had {
            self.render();
        }
    }

    fn hit_test_canvas(&self, x: f32, y: f32, g: CanvasGeom) -> Option<AreaDragMode> {
        let cfg = self.state.config.read();
        if self.area_view == AreaView::Display {
            let cx = g.tablet_rect.left + cfg.display_area.x * g.scale;
            let cy = g.tablet_rect.top + cfg.display_area.y * g.scale;
            let hw = cfg.display_area.width * g.scale * 0.5;
            let hh = cfg.display_area.height * g.scale * 0.5;
            if (x - cx).abs() <= hw && (y - cy).abs() <= hh {
                return Some(AreaDragMode::Move);
            }
            return None;
        }

        let flipped = cfg.flip_tablet_preview;
        let vis_x_mm = if flipped { g.tablet_w_mm - cfg.tablet_area.x } else { cfg.tablet_area.x };
        let vis_y_mm = if flipped { g.tablet_h_mm - cfg.tablet_area.y } else { cfg.tablet_area.y };
        let vis_rot = if flipped {
            cfg.tablet_area.rotation + 180.0
        } else {
            cfg.tablet_area.rotation
        };

        let cx = g.tablet_rect.left + vis_x_mm * g.scale;
        let cy = g.tablet_rect.top + vis_y_mm * g.scale;
        let hw = cfg.tablet_area.width * g.scale * 0.5;
        let hh = cfg.tablet_area.height * g.scale * 0.5;

        // Rotate mouse point into unrotated visual area space
        let rad = -vis_rot.to_radians();
        let dx = x - cx;
        let dy = y - cy;
        let lx = dx * rad.cos() - dy * rad.sin();
        let ly = dx * rad.sin() + dy * rad.cos();

        if lx.abs() <= hw && ly.abs() <= hh {
            return Some(AreaDragMode::Move);
        }
        None
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse_x = x;
        self.mouse_y = y;

        if !self.tracking_mouse_leave {
            self.tracking_mouse_leave = true;
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
        }

        // Handle active slider drag
        match self.active_slider.clone() {
            ActiveSlider::TipThreshold => {
                if let Some(h) = self.hits.iter().find(|h| matches!(h.action, HitAction::StartTipSlider { .. })) {
                    let frac = ((x - h.rect.left) / (h.rect.right - h.rect.left).max(1.0)).clamp(0.0, 1.0);
                    self.state.config.write().tip_threshold = 0.01 + frac * 0.49;
                    self.state.update_snapshot();
                    self.render();
                }
                return;
            }
            ActiveSlider::AcMinCutoff { track_x, track_w } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = ((5.0 + frac * 115.0) * 10.0).round() / 10.0;
                self.state.config.write().anti_chatter.min_cutoff = val;
                self.state.update_snapshot();
                self.render();
                return;
            }
            ActiveSlider::AcBeta { track_x, track_w } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = ((frac * 5.0) * 100.0).round() / 100.0;
                self.state.config.write().anti_chatter.beta = val;
                self.state.update_snapshot();
                self.render();
                return;
            }
            ActiveSlider::RsBuffer { track_x, track_w } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = ((frac * 6.0) * 10.0).round() / 10.0;
                self.state.config.write().resampler.extra_buffer_ms = val;
                self.state.update_snapshot();
                self.render();
                return;
            }
            ActiveSlider::RsPrediction { track_x, track_w } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = ((frac * 0.5) * 100.0).round() / 100.0;
                self.state.config.write().resampler.prediction = val;
                self.state.update_snapshot();
                self.render();
                return;
            }
            ActiveSlider::PluginProp {
                type_name,
                prop_name,
                min,
                max,
                is_int,
                track_x,
                track_w,
            } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = min + frac * (max - min);
                let val_str = if is_int {
                    format!("{}", val.round() as i64)
                } else {
                    format!("{:.2}", val)
                };
                self.set_plugin_prop(&type_name, &prop_name, val_str);
                self.render();
                return;
            }
            ActiveSlider::None => {}
        }

        // Handle area canvas drag (reposition only, for either Tablet or Display view)
        if self.drag_mode == AreaDragMode::Move {
            if let Some(g) = self.canvas_geom {
                if !self.drag_pushed_undo && ((x - self.drag_start_x).abs() > 1.0 || (y - self.drag_start_y).abs() > 1.0) {
                    self.push_undo();
                    self.drag_pushed_undo = true;
                }
                let dx_u = (x - self.drag_start_x) / g.scale;
                let dy_u = (y - self.drag_start_y) / g.scale;

                let mut cfg = self.state.config.write();
                self.snap_guide_x = None;
                self.snap_guide_y = None;
                if self.area_view == AreaView::Tablet {
                    let flipped = cfg.flip_tablet_preview;
                    let flip_sign = if flipped { -1.0 } else { 1.0 };
                    let hw = cfg.tablet_area.width * 0.5;
                    let hh = cfg.tablet_area.height * 0.5;
                    let (min_x, max_x, min_y, max_y) = if cfg.safe_zone.enabled && cfg.safe_zone.has_margins() {
                        let lo_x = cfg.safe_zone.margin_left_mm + hw;
                        let hi_x = (g.tablet_w_mm - cfg.safe_zone.margin_right_mm - hw).max(lo_x);
                        let lo_y = cfg.safe_zone.margin_top_mm + hh;
                        let hi_y = (g.tablet_h_mm - cfg.safe_zone.margin_bottom_mm - hh).max(lo_y);
                        (lo_x, hi_x, lo_y, hi_y)
                    } else {
                        (hw, (g.tablet_w_mm - hw).max(hw), hh, (g.tablet_h_mm - hh).max(hh))
                    };
                    let mut nx = (self.drag_orig_x + dx_u * flip_sign).clamp(min_x, max_x);
                    let mut ny = (self.drag_orig_y + dy_u * flip_sign).clamp(min_y, max_y);

                    // Magnetic center alignment guides (snap within 2.2 mm)
                    let center_x = g.tablet_w_mm * 0.5;
                    let center_y = g.tablet_h_mm * 0.5;
                    if (nx - center_x).abs() < 2.2 {
                        nx = center_x;
                        self.snap_guide_x = Some(g.tablet_rect.left + center_x * g.scale);
                    }
                    if (ny - center_y).abs() < 2.2 {
                        ny = center_y;
                        self.snap_guide_y = Some(g.tablet_rect.top + center_y * g.scale);
                    }
                    cfg.tablet_area.x = nx;
                    cfg.tablet_area.y = ny;
                } else {
                    let hw = cfg.display_area.width * 0.5;
                    let hh = cfg.display_area.height * 0.5;
                    let mut nx = (self.drag_orig_x + dx_u)
                        .clamp(hw, (g.tablet_w_mm - hw).max(hw));
                    let mut ny = (self.drag_orig_y + dy_u)
                        .clamp(hh, (g.tablet_h_mm - hh).max(hh));

                    // Snap to any monitor center within 18px
                    let vd = crate::input::get_virtual_desktop();
                    let mons = self.state.monitors.read();
                    for m in mons.iter() {
                        let mcx = (m.left - vd.left) as f32 + m.width as f32 * 0.5;
                        let mcy = (m.top - vd.top) as f32 + m.height as f32 * 0.5;
                        if (nx - mcx).abs() < 18.0 {
                            nx = mcx;
                            self.snap_guide_x = Some(g.tablet_rect.left + mcx * g.scale);
                        }
                        if (ny - mcy).abs() < 18.0 {
                            ny = mcy;
                            self.snap_guide_y = Some(g.tablet_rect.top + mcy * g.scale);
                        }
                    }
                    cfg.display_area.x = nx;
                    cfg.display_area.y = ny;
                }
                drop(cfg);
                self.state.update_snapshot();
                self.render();
            }
            return;
        }

        // Repaint immediately whenever hover enters/leaves any interactive button or field
        let hover_idx = self
            .hits
            .iter()
            .rposition(|h| pt_in_rect(x, y, h.rect));
        if hover_idx != self.last_hover_idx {
            self.last_hover_idx = hover_idx;
            self.render();
        }
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_mouse_leave = false;
        self.mouse_x = -1.0;
        self.mouse_y = -1.0;
        if self.last_hover_idx.is_some() {
            self.last_hover_idx = None;
            self.render();
        }
    }

    fn push_undo(&mut self) {
        let cfg = self.state.config.read();
        let entry = UndoEntry {
            tablet_area: cfg.tablet_area.clone(),
            display_area: cfg.display_area.clone(),
            lock_aspect_ratio: cfg.lock_aspect_ratio,
            monitor_index: cfg.monitor_index,
        };
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(entry);
    }

    fn perform_undo(&mut self) {
        let Some(prev) = self.undo_stack.pop() else {
            return;
        };
        {
            let mut cfg = self.state.config.write();
            cfg.tablet_area = prev.tablet_area;
            cfg.display_area = prev.display_area;
            cfg.lock_aspect_ratio = prev.lock_aspect_ratio;
            cfg.monitor_index = prev.monitor_index;
        }
        self.state.update_snapshot();
        self.state.save_config();
        self.render();
    }

    fn commit_preset_save(&mut self) {
        self.naming_preset = false;
        let raw_name = self.preset_name_text.trim().to_string();
        self.preset_name_text.clear();
        {
            let mut cfg = self.state.config.write();
            let name = if raw_name.is_empty() {
                format!("{:.0}x{:.0}mm", cfg.tablet_area.width, cfg.tablet_area.height)
            } else {
                raw_name
            };
            let new_preset = AreaPreset {
                name: name.clone(),
                tablet_area: cfg.tablet_area.clone(),
                display_area: Some(cfg.display_area.clone()),
                lock_aspect_ratio: cfg.lock_aspect_ratio,
                monitor_index: cfg.monitor_index,
            };
            if let Some(existing) = cfg.presets.iter_mut().find(|p| p.name.eq_ignore_ascii_case(&name)) {
                *existing = new_preset;
            } else {
                cfg.presets.push(new_preset);
            }
        }
        self.state.save_config();
    }

    fn snap_display_to_monitor(&mut self, mon_idx: i32) {
        self.push_undo();
        let vd = crate::input::get_virtual_desktop();
        let mons = self.state.monitors.read().clone();
        let mut cfg = self.state.config.write();
        cfg.monitor_index = mon_idx;
        if mon_idx >= 0 {
            if let Some(m) = mons.get(mon_idx as usize) {
                cfg.display_area.width = m.width as f32;
                cfg.display_area.height = m.height as f32;
                cfg.display_area.x = (m.left - vd.left) as f32 + m.width as f32 * 0.5;
                cfg.display_area.y = (m.top - vd.top) as f32 + m.height as f32 * 0.5;
            }
        } else {
            cfg.display_area.width = vd.width as f32;
            cfg.display_area.height = vd.height as f32;
            cfg.display_area.x = vd.width as f32 * 0.5;
            cfg.display_area.y = vd.height as f32 * 0.5;
        }
        drop(cfg);
        self.state.update_snapshot();
        self.state.save_config();
        self.render();
    }

    fn on_lbutton_dblclk(&mut self, x: f32, y: f32) {
        if self.tab != Tab::Area || self.area_view != AreaView::Display {
            return;
        }
        let Some(g) = self.canvas_geom else {
            return;
        };
        if !pt_in_rect(x, y, g.canvas_box) {
            return;
        }
        let vd = crate::input::get_virtual_desktop();
        let mons = self.state.monitors.read().clone();
        for m in &mons {
            let mx = g.tablet_rect.left + (m.left - vd.left) as f32 * g.scale;
            let my = g.tablet_rect.top + (m.top - vd.top) as f32 * g.scale;
            let mw = m.width as f32 * g.scale;
            let mh = m.height as f32 * g.scale;
            if x >= mx && x <= mx + mw && y >= my && y <= my + mh {
                self.snap_display_to_monitor(m.index as i32);
                return;
            }
        }
    }

    fn on_rbutton_up(&mut self, x: f32, y: f32) {
        // Right-click on a custom accent swatch in Settings -> Delete Color
        if self.tab == Tab::Settings {
            let clicked_color = self.hits.iter().rev().find_map(|h| {
                if pt_in_rect(x, y, h.rect) {
                    if let HitAction::SelectCustomAccent(idx) = h.action {
                        return Some(idx);
                    }
                }
                None
            });
            if let Some(idx) = clicked_color {
                self.context_custom_color_idx = Some(idx);
                unsafe {
                    let Ok(menu) = CreatePopupMenu() else {
                        return;
                    };
                    let del: Vec<u16> = "Delete Color\0".encode_utf16().collect();
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        CMD_CUSTOM_COLOR_DELETE as usize,
                        PCWSTR(del.as_ptr()),
                    );
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let _ = SetForegroundWindow(self.hwnd);
                    let _ = TrackPopupMenu(
                        menu,
                        TPM_LEFTALIGN | TPM_TOPALIGN,
                        pt.x,
                        pt.y,
                        0,
                        self.hwnd,
                        None,
                    );
                    let _ = DestroyMenu(menu);
                }
            }
            return;
        }
        // Right-click on a repo chip in Plugins -> Browse -> Remove Repo
        if self.tab == Tab::Plugins && self.plugin_view == PluginView::Browse {
            let clicked_repo = self.hits.iter().rev().find_map(|h| {
                if pt_in_rect(x, y, h.rect) {
                    if let HitAction::RepoChipNoop(idx) = h.action {
                        return Some(idx);
                    }
                }
                None
            });
            if let Some(idx) = clicked_repo {
                self.context_repo_idx = Some(idx);
                unsafe {
                    let Ok(menu) = CreatePopupMenu() else {
                        return;
                    };
                    let del: Vec<u16> = "Remove Repository\0".encode_utf16().collect();
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        CMD_REPO_DELETE as usize,
                        PCWSTR(del.as_ptr()),
                    );
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let _ = SetForegroundWindow(self.hwnd);
                    let _ = TrackPopupMenu(
                        menu,
                        TPM_LEFTALIGN | TPM_TOPALIGN,
                        pt.x,
                        pt.y,
                        0,
                        self.hwnd,
                        None,
                    );
                    let _ = DestroyMenu(menu);
                }
            }
            return;
        }
        if self.tab != Tab::Area {
            return;
        }

        // Right-click on a saved preset chip -> Overwrite / Delete menu
        let clicked_preset = self.hits.iter().rev().find_map(|h| {
            if pt_in_rect(x, y, h.rect) {
                if let HitAction::LoadPreset(idx) = h.action {
                    return Some(idx);
                }
            }
            None
        });
        if let Some(idx) = clicked_preset {
            self.context_preset_idx = Some(idx);
            unsafe {
                let Ok(menu) = CreatePopupMenu() else {
                    return;
                };
                let ow: Vec<u16> = "Overwrite with Current Area\0".encode_utf16().collect();
                let del: Vec<u16> = "Delete Preset\0".encode_utf16().collect();
                let _ = AppendMenuW(menu, MF_STRING, CMD_PRESET_OVERWRITE as usize, PCWSTR(ow.as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, CMD_PRESET_DELETE as usize, PCWSTR(del.as_ptr()));
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(self.hwnd);
                let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_TOPALIGN, pt.x, pt.y, 0, self.hwnd, None);
                let _ = DestroyMenu(menu);
            }
            return;
        }

        let Some(g) = self.canvas_geom else {
            return;
        };
        if !pt_in_rect(x, y, g.canvas_box) {
            return;
        }
        let (flipped, locked, osu_mon) = {
            let c = self.state.config.read();
            (c.flip_tablet_preview, c.area_locked, c.osu_playfield_monitor)
        };
        // Detect which monitor was right-clicked in Display view
        let mut clicked_mon: Option<usize> = None;
        if self.area_view == AreaView::Display {
            let vd = crate::input::get_virtual_desktop();
            let mons = self.state.monitors.read();
            for m in mons.iter() {
                let mx = g.tablet_rect.left + (m.left - vd.left) as f32 * g.scale;
                let my = g.tablet_rect.top + (m.top - vd.top) as f32 * g.scale;
                let mw = m.width as f32 * g.scale;
                let mh = m.height as f32 * g.scale;
                if x >= mx && x <= mx + mw && y >= my && y <= my + mh {
                    clicked_mon = Some(m.index);
                    break;
                }
            }
        }
        self.context_display_mon = clicked_mon;

        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            if self.area_view == AreaView::Display {
                let mons = self.state.monitors.read().clone();
                for m in &mons {
                    let lbl: Vec<u16> = format!("Set to Display {} ({}×{})\0", m.index + 1, m.width, m.height)
                        .encode_utf16()
                        .collect();
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        (CMD_DISPLAY_SET_MON_BASE + m.index as u32) as usize,
                        PCWSTR(lbl.as_ptr()),
                    );
                }
                let all_lbl: Vec<u16> = "Set to Full Desktop\0".encode_utf16().collect();
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_DISPLAY_SET_ALL as usize,
                    PCWSTR(all_lbl.as_ptr()),
                );
                if let Some(target_m) = clicked_mon {
                    let osu_lbl: Vec<u16> = format!("Show osu! Playfield (Display {})\0", target_m + 1)
                        .encode_utf16()
                        .collect();
                    let osu_flags = MF_STRING
                        | if osu_mon == Some(target_m) {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        };
                    let _ = AppendMenuW(
                        menu,
                        osu_flags,
                        CMD_DISPLAY_TOGGLE_OSU as usize,
                        PCWSTR(osu_lbl.as_ptr()),
                    );
                }
            } else {
                let aspect_locked = self.state.config.read().lock_aspect_ratio;
                let asp_lbl: Vec<u16> = "Lock Aspect Ratio\0".encode_utf16().collect();
                let asp_flags = MF_STRING | if aspect_locked { MF_CHECKED } else { MF_UNCHECKED };
                let _ = AppendMenuW(
                    menu,
                    asp_flags,
                    CMD_CANVAS_LOCK_ASPECT as usize,
                    PCWSTR(asp_lbl.as_ptr()),
                );

                let flip_lbl: Vec<u16> = "Flip Tablet Preview (180°)\0".encode_utf16().collect();
                let flip_flags = MF_STRING | if flipped { MF_CHECKED } else { MF_UNCHECKED };
                let _ = AppendMenuW(
                    menu,
                    flip_flags,
                    CMD_CANVAS_FLIP_PREVIEW as usize,
                    PCWSTR(flip_lbl.as_ptr()),
                );
            }

            let lock_lbl: Vec<u16> = "Lock Area\0".encode_utf16().collect();
            let lock_flags = MF_STRING | if locked { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(
                menu,
                lock_flags,
                CMD_CANVAS_LOCK_AREA as usize,
                PCWSTR(lock_lbl.as_ptr()),
            );
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_TOPALIGN,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }

    fn on_lbutton_up(&mut self) {
        let changed = self.drag_mode != AreaDragMode::None
            || !matches!(self.active_slider, ActiveSlider::None);
        self.drag_mode = AreaDragMode::None;
        self.snap_guide_x = None;
        self.snap_guide_y = None;
        self.active_slider = ActiveSlider::None;
        if changed {
            self.state.save_config();
            self.render();
        }
    }

    fn on_mouse_wheel(&mut self, delta: i16) {
        if self.tab == Tab::Plugins {
            if self.plugin_view == PluginView::Browse {
                self.browse_scroll_y =
                    (self.browse_scroll_y - (delta as f32 / 120.0) * 42.0).max(0.0);
            } else {
                self.plugin_scroll_y =
                    (self.plugin_scroll_y - (delta as f32 / 120.0) * 32.0).max(0.0);
            }
            self.render();
            return;
        }
        if self.tab == Tab::Settings {
            self.settings_scroll_y =
                (self.settings_scroll_y - (delta as f32 / 120.0) * 32.0).clamp(0.0, 620.0);
            self.render();
            return;
        }
        if self.tab == Tab::Area {
            if self.state.config.read().area_locked {
                return;
            }
            let step = if delta > 0 { 1.0 } else { -1.0 };
            let hovered_field = self.hits.iter().find_map(|h| {
                if pt_in_rect(self.mouse_x, self.mouse_y, h.rect) {
                    if let HitAction::FocusNumeric(f) = h.action {
                        return Some(f);
                    }
                }
                None
            });
            if let Some(f) = hovered_field {
                self.push_undo();
                if self.area_view == AreaView::Tablet {
                    let (tw, th) = self.tablet_dims_mm();
                    let aspect = self.target_monitor_aspect();
                    let mut cfg = self.state.config.write();
                    match f {
                        NumericField::Width => {
                            cfg.tablet_area.width = (cfg.tablet_area.width + step).clamp(5.0, tw);
                            if cfg.lock_aspect_ratio {
                                cfg.tablet_area.height = (cfg.tablet_area.width / aspect).clamp(5.0, th);
                            }
                        }
                        NumericField::Height => {
                            cfg.tablet_area.height = (cfg.tablet_area.height + step).clamp(5.0, th);
                            if cfg.lock_aspect_ratio {
                                cfg.tablet_area.width = (cfg.tablet_area.height * aspect).clamp(5.0, tw);
                            }
                        }
                        NumericField::PosX => {
                            cfg.tablet_area.x = (cfg.tablet_area.x + step).clamp(0.0, tw);
                        }
                        NumericField::PosY => {
                            cfg.tablet_area.y = (cfg.tablet_area.y + step).clamp(0.0, th);
                        }
                        NumericField::Rotation => {
                            cfg.tablet_area.rotation = (cfg.tablet_area.rotation + step).clamp(-180.0, 180.0);
                        }
                    }
                } else {
                    let vd = crate::input::get_virtual_desktop();
                    let dstep = step * 10.0;
                    let mut cfg = self.state.config.write();
                    match f {
                        NumericField::Width => {
                            cfg.display_area.width = (cfg.display_area.width + dstep).clamp(50.0, vd.width as f32);
                        }
                        NumericField::Height => {
                            cfg.display_area.height = (cfg.display_area.height + dstep).clamp(50.0, vd.height as f32);
                        }
                        NumericField::PosX => {
                            cfg.display_area.x = (cfg.display_area.x + dstep).clamp(0.0, vd.width as f32);
                        }
                        NumericField::PosY => {
                            cfg.display_area.y = (cfg.display_area.y + dstep).clamp(0.0, vd.height as f32);
                        }
                        NumericField::Rotation => {}
                    }
                }
                self.state.update_snapshot();
                self.state.save_config();
                self.render();
            }
        }
    }

    fn on_char(&mut self, ch: char) {
        if self.adding_repo {
            if ch == '\x08' {
                self.repo_input_text.pop();
                self.render();
            } else if ch == '\r' || ch == '\n' {
                let repo = self.repo_input_text.trim().to_string();
                self.adding_repo = false;
                self.repo_input_text.clear();
                if !repo.is_empty() {
                    {
                        let mut cfg = self.state.config.write();
                        if !cfg.plugin_repos.iter().any(|r| r.eq_ignore_ascii_case(&repo)) {
                            cfg.plugin_repos.push(repo);
                        }
                    }
                    self.state.save_config();
                    self.trigger_repo_fetch();
                }
                self.render();
            } else if ch == '\x1b' {
                self.adding_repo = false;
                self.repo_input_text.clear();
                self.render();
            } else if !ch.is_control() && self.repo_input_text.len() < 120 {
                self.repo_input_text.push(ch);
                self.render();
            }
            return;
        }
        if self.searching_plugins {
            if ch == '\x08' {
                self.plugin_search_text.pop();
                self.browse_scroll_y = 0.0;
                self.render();
            } else if ch == '\x1b' {
                self.searching_plugins = false;
                self.render();
            } else if !ch.is_control() && self.plugin_search_text.len() < 40 {
                self.plugin_search_text.push(ch);
                self.browse_scroll_y = 0.0;
                self.render();
            }
            return;
        }
        if self.naming_preset {
            if ch == '\x08' {
                self.preset_name_text.pop();
                self.render();
            } else if ch == '\r' || ch == '\n' {
                self.commit_preset_save();
                self.render();
            } else if ch == '\x1b' {
                self.naming_preset = false;
                self.preset_name_text.clear();
                self.render();
            } else if !ch.is_control() && self.preset_name_text.len() < 24 {
                self.preset_name_text.push(ch);
                self.render();
            }
            return;
        }
        if self.editing_field.is_none() {
            return;
        }
        if ch.is_ascii_digit() || ch == '.' || ch == '-' {
            if self.editing_text.len() < 14 {
                self.editing_text.push(ch);
                self.render();
            }
        } else if ch == '\x08' {
            self.editing_text.pop();
            self.render();
        } else if ch == '\r' || ch == '\n' {
            self.commit_numeric_edit();
            self.render();
        } else if ch == '\x1b' {
            self.editing_field = None;
            self.editing_text.clear();
            self.render();
        }
    }

    fn commit_numeric_edit(&mut self) {
        let Some(field) = self.editing_field.take() else {
            return;
        };
        if let Ok(val) = self.editing_text.trim().parse::<f32>() {
            self.push_undo();
            if self.area_view == AreaView::Tablet {
                let (tw, th) = self.tablet_dims_mm();
                let aspect = self.target_monitor_aspect();
                let mut cfg = self.state.config.write();
                match field {
                    NumericField::Width => {
                        cfg.tablet_area.width = val.clamp(5.0, tw);
                        if cfg.lock_aspect_ratio {
                            cfg.tablet_area.height = (cfg.tablet_area.width / aspect).clamp(5.0, th);
                        }
                    }
                    NumericField::Height => {
                        cfg.tablet_area.height = val.clamp(5.0, th);
                        if cfg.lock_aspect_ratio {
                            cfg.tablet_area.width = (cfg.tablet_area.height * aspect).clamp(5.0, tw);
                        }
                    }
                    NumericField::PosX => cfg.tablet_area.x = val.clamp(0.0, tw),
                    NumericField::PosY => cfg.tablet_area.y = val.clamp(0.0, th),
                    NumericField::Rotation => cfg.tablet_area.rotation = val.clamp(-180.0, 180.0),
                }
            } else {
                let vd = crate::input::get_virtual_desktop();
                let mut cfg = self.state.config.write();
                match field {
                    NumericField::Width => cfg.display_area.width = val.clamp(50.0, vd.width as f32),
                    NumericField::Height => cfg.display_area.height = val.clamp(50.0, vd.height as f32),
                    NumericField::PosX => cfg.display_area.x = val.clamp(0.0, vd.width as f32),
                    NumericField::PosY => cfg.display_area.y = val.clamp(0.0, vd.height as f32),
                    NumericField::Rotation => {}
                }
            }
            self.state.update_snapshot();
            self.state.save_config();
        }
        self.editing_text.clear();
    }

    fn handle_action(&mut self, action: HitAction, mouse_x: f32) {
        match action {
            HitAction::SwitchTab(t) => {
                self.tab = t;
                if t != Tab::Settings {
                    self.state.diag_active.store(false, Ordering::Relaxed);
                }
                if t != Tab::Plugins {
                    self.state.filter_preview_active.store(false, Ordering::Relaxed);
                }
            }
            HitAction::WindowMinimize => {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                }
            }
            HitAction::WindowClose => {
                unsafe {
                    SendMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            HitAction::SwitchAreaView(v) => {
                self.area_view = v;
                self.editing_field = None;
                self.editing_text.clear();
            }
            HitAction::ToggleAspectLock => {
                if self.state.config.read().area_locked {
                    return;
                }
                self.push_undo();
                let aspect = self.target_monitor_aspect();
                let (_, th) = self.tablet_dims_mm();
                let mut cfg = self.state.config.write();
                cfg.lock_aspect_ratio = !cfg.lock_aspect_ratio;
                if cfg.lock_aspect_ratio {
                    cfg.tablet_area.height = (cfg.tablet_area.width / aspect).clamp(5.0, th);
                }
                drop(cfg);
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::CenterArea => {
                if self.state.config.read().area_locked {
                    return;
                }
                self.push_undo();
                if self.area_view == AreaView::Tablet {
                    let (tw, th) = self.tablet_dims_mm();
                    let mut cfg = self.state.config.write();
                    cfg.tablet_area.x = tw * 0.5;
                    cfg.tablet_area.y = th * 0.5;
                } else {
                    let vd = crate::input::get_virtual_desktop();
                    let mons = self.state.monitors.read().clone();
                    let mut cfg = self.state.config.write();
                    if cfg.monitor_index >= 0 {
                        if let Some(m) = mons.get(cfg.monitor_index as usize) {
                            cfg.display_area.x = (m.left - vd.left) as f32 + m.width as f32 * 0.5;
                            cfg.display_area.y = (m.top - vd.top) as f32 + m.height as f32 * 0.5;
                        }
                    } else {
                        cfg.display_area.x = vd.width as f32 * 0.5;
                        cfg.display_area.y = vd.height as f32 * 0.5;
                    }
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::FullArea => {
                if self.state.config.read().area_locked {
                    return;
                }
                self.push_undo();
                if self.area_view == AreaView::Tablet {
                    let (tw, th) = self.tablet_dims_mm();
                    let mut cfg = self.state.config.write();
                    cfg.tablet_area.width = tw;
                    cfg.tablet_area.height = th;
                    cfg.tablet_area.x = tw * 0.5;
                    cfg.tablet_area.y = th * 0.5;
                    cfg.tablet_area.rotation = 0.0;
                } else {
                    let vd = crate::input::get_virtual_desktop();
                    let mons = self.state.monitors.read().clone();
                    let mut cfg = self.state.config.write();
                    if cfg.monitor_index >= 0 {
                        if let Some(m) = mons.get(cfg.monitor_index as usize) {
                            cfg.display_area.width = m.width as f32;
                            cfg.display_area.height = m.height as f32;
                            cfg.display_area.x = (m.left - vd.left) as f32 + m.width as f32 * 0.5;
                            cfg.display_area.y = (m.top - vd.top) as f32 + m.height as f32 * 0.5;
                        }
                    } else {
                        cfg.display_area.width = vd.width as f32;
                        cfg.display_area.height = vd.height as f32;
                        cfg.display_area.x = vd.width as f32 * 0.5;
                        cfg.display_area.y = vd.height as f32 * 0.5;
                    }
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ImportOtd => {
                self.push_undo();
                let preferred = self
                    .state
                    .connected_tablet
                    .read()
                    .as_ref()
                    .map(|t| t.name.clone());
                let mons = self.state.monitors.read().clone();
                let ok = self
                    .state
                    .config
                    .write()
                    .import_from_otd(preferred.as_deref(), &mons)
                    .is_ok();
                if ok {
                    self.state.update_snapshot();
                    self.state.save_config();
                } else {
                    self.undo_stack.pop();
                }
            }
            HitAction::CycleMonitor => {
                self.push_undo();
                let vd = crate::input::get_virtual_desktop();
                let mons = self.state.monitors.read().clone();
                let mon_count = mons.len() as i32;
                let mut cfg = self.state.config.write();
                cfg.monitor_index += 1;
                if cfg.monitor_index >= mon_count {
                    cfg.monitor_index = -1;
                }
                // Snap Display area to newly selected monitor (or full virtual desktop)
                if cfg.monitor_index >= 0 {
                    if let Some(m) = mons.get(cfg.monitor_index as usize) {
                        cfg.display_area.width = m.width as f32;
                        cfg.display_area.height = m.height as f32;
                        cfg.display_area.x = (m.left - vd.left) as f32 + m.width as f32 * 0.5;
                        cfg.display_area.y = (m.top - vd.top) as f32 + m.height as f32 * 0.5;
                    }
                } else {
                    cfg.display_area.width = vd.width as f32;
                    cfg.display_area.height = vd.height as f32;
                    cfg.display_area.x = vd.width as f32 * 0.5;
                    cfg.display_area.y = vd.height as f32 * 0.5;
                }
                drop(cfg);
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::StartSavePreset => {
                self.naming_preset = true;
                self.preset_name_text.clear();
            }
            HitAction::LoadPreset(idx) => {
                let preset = self.state.config.read().presets.get(idx).cloned();
                if let Some(p) = preset {
                    self.push_undo();
                    {
                        let mut cfg = self.state.config.write();
                        cfg.tablet_area = p.tablet_area;
                        if let Some(da) = p.display_area {
                            cfg.display_area = da;
                        }
                        cfg.lock_aspect_ratio = p.lock_aspect_ratio;
                        cfg.monitor_index = p.monitor_index;
                    }
                    self.state.update_snapshot();
                    self.state.save_config();
                }
            }
            HitAction::FocusNumeric(field) => {
                let cfg = self.state.config.read();
                let area = if self.area_view == AreaView::Tablet {
                    &cfg.tablet_area
                } else {
                    &cfg.display_area
                };
                let val = match field {
                    NumericField::Width => area.width,
                    NumericField::Height => area.height,
                    NumericField::PosX => area.x,
                    NumericField::PosY => area.y,
                    NumericField::Rotation => area.rotation,
                };
                self.editing_field = Some(field);
                self.editing_text = format_num(val, cfg.round_display_values);
            }
            HitAction::OpenPluginsFolder => {
                let dir = PluginHost::plugins_dir();
                let op: Vec<u16> = "open\0".encode_utf16().collect();
                let path_w: Vec<u16> = dir
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                unsafe {
                    ShellExecuteW(
                        self.hwnd,
                        PCWSTR(op.as_ptr()),
                        PCWSTR(path_w.as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOW,
                    );
                }
            }
            HitAction::RescanPlugins => {
                let _ = self.state.plugin_host.scan_plugins();
                self.plugins_list = self.state.plugin_host.discovered_plugins();
                let entries = self.state.config.read().plugins.clone();
                let _ = self.state.plugin_host.configure_pipeline(&entries);
            }
            HitAction::SwitchPluginView(v) => {
                self.plugin_view = v;
                self.searching_plugins = false;
                if v == PluginView::Browse && !self.repo_state.lock().loaded_once {
                    self.trigger_repo_fetch();
                }
            }
            HitAction::RefreshRepo => {
                self.trigger_repo_fetch();
            }
            HitAction::FocusPluginSearch => {
                self.searching_plugins = true;
            }
            HitAction::StartAddRepo => {
                self.adding_repo = true;
                self.repo_input_text.clear();
            }
            HitAction::RepoChipNoop(_) => {}
            HitAction::InstallRepoPlugin(idx) => {
                let plugin_opt = {
                    let mut st = self.repo_state.lock();
                    if st.busy_folder.is_some() {
                        None
                    } else if let Some(p) = st.catalog.get(idx).cloned() {
                        st.busy_folder = Some(p.folder_name.clone());
                        st.error = None;
                        st.dirty = true;
                        Some(p)
                    } else {
                        None
                    }
                };
                if let Some(plugin) = plugin_opt {
                    let repo_state = Arc::clone(&self.repo_state);
                    std::thread::spawn(move || {
                        let res = plugin_repo::install_plugin(&plugin);
                        let mut st = repo_state.lock();
                        st.busy_folder = None;
                        match res {
                            Ok(()) => {
                                if let Some(item) = st
                                    .catalog
                                    .iter_mut()
                                    .find(|c| c.folder_name == plugin.folder_name)
                                {
                                    item.installed = true;
                                }
                                st.need_rescan = true;
                            }
                            Err(e) => {
                                st.error = Some(e);
                            }
                        }
                        st.dirty = true;
                    });
                }
            }
            HitAction::UninstallRepoPlugin(idx) => {
                let plugin_opt = {
                    let mut st = self.repo_state.lock();
                    if st.busy_folder.is_some() {
                        None
                    } else {
                        st.catalog.get(idx).cloned()
                    }
                };
                if let Some(plugin) = plugin_opt {
                    if plugin_repo::uninstall_plugin(&plugin).is_ok() {
                        let mut st = self.repo_state.lock();
                        if let Some(item) = st
                            .catalog
                            .iter_mut()
                            .find(|c| c.folder_name == plugin.folder_name)
                        {
                            item.installed = false;
                        }
                        drop(st);
                        let _ = self.state.plugin_host.scan_plugins();
                        self.plugins_list = self.state.plugin_host.discovered_plugins();
                        let entries = self.state.config.read().plugins.clone();
                        let _ = self.state.plugin_host.configure_pipeline(&entries);
                    }
                }
            }
            HitAction::ToggleNativeAntiChatter => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.anti_chatter.enabled = !cfg.anti_chatter.enabled;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::StartAcMinCutoffSlider { track_x, track_w } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = ((5.0 + frac * 115.0) * 10.0).round() / 10.0;
                self.state.config.write().anti_chatter.min_cutoff = val;
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::AcMinCutoff { track_x, track_w };
            }
            HitAction::StartAcBetaSlider { track_x, track_w } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = ((frac * 5.0) * 100.0).round() / 100.0;
                self.state.config.write().anti_chatter.beta = val;
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::AcBeta { track_x, track_w };
            }
            HitAction::ToggleAcPreview => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.anti_chatter.show_preview = !cfg.anti_chatter.show_preview;
                }
                self.state.filter_preview.lock().clear();
                self.state.save_config();
            }
            HitAction::ToggleAutoCalibrate => {
                let cur = self.state.cal_active.load(Ordering::Relaxed);
                if cur {
                    self.state.cal_active.store(false, Ordering::Relaxed);
                } else {
                    self.state.cal_progress_pct.store(0, Ordering::Relaxed);
                    *self.state.cal_result.lock() = None;
                    self.state.cal_active.store(true, Ordering::Release);
                }
            }
            HitAction::ToggleNativeResampler => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.resampler.enabled = !cfg.resampler.enabled;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::SetResamplerTargetHz(hz) => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.resampler.target_hz = hz;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::StartRsBufferSlider { track_x, track_w } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = ((frac * 6.0) * 10.0).round() / 10.0;
                self.state.config.write().resampler.extra_buffer_ms = val;
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::RsBuffer { track_x, track_w };
            }
            HitAction::StartRsPredictionSlider { track_x, track_w } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = ((frac * 0.5) * 100.0).round() / 100.0;
                self.state.config.write().resampler.prediction = val;
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::RsPrediction { track_x, track_w };
            }
            HitAction::ToggleRsAutoBypass => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.resampler.auto_bypass = !cfg.resampler.auto_bypass;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ToggleDiagTest => {
                let next = !self.state.diag_active.load(Ordering::Relaxed);
                if next {
                    self.state.stability.lock().reset();
                }
                self.state.diag_active.store(next, Ordering::Release);
            }
            HitAction::ResetDiagTest => {
                self.state.stability.lock().reset();
            }
            HitAction::ApplySafeZone => {
                let (tw, th) = self.tablet_dims_mm();
                let (ml, mr, mt, mb, grid) = {
                    let st = self.state.stability.lock();
                    let (l, r, t, b) = st.compute_safe_margins(tw, th);
                    let g = st.export_quality_grid();
                    (l, r, t, b, g)
                };
                self.state.stability.lock().load_saved(&grid);
                {
                    let mut cfg = self.state.config.write();
                    cfg.safe_zone.margin_left_mm = ml;
                    cfg.safe_zone.margin_right_mm = mr;
                    cfg.safe_zone.margin_top_mm = mt;
                    cfg.safe_zone.margin_bottom_mm = mb;
                    cfg.safe_zone.saved_quality_grid = grid;
                    cfg.safe_zone.enabled = cfg.safe_zone.has_margins();
                    if cfg.safe_zone.enabled {
                        let hw = cfg.tablet_area.width * 0.5;
                        let hh = cfg.tablet_area.height * 0.5;
                        let lo_x = ml + hw;
                        let hi_x = (tw - mr - hw).max(lo_x);
                        let lo_y = mt + hh;
                        let hi_y = (th - mb - hh).max(lo_y);
                        cfg.tablet_area.x = cfg.tablet_area.x.clamp(lo_x, hi_x);
                        cfg.tablet_area.y = cfg.tablet_area.y.clamp(lo_y, hi_y);
                    }
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ToggleSafeZoneBlock => {
                let (tw, th) = self.tablet_dims_mm();
                {
                    let mut cfg = self.state.config.write();
                    cfg.safe_zone.enabled = !cfg.safe_zone.enabled;
                    if cfg.safe_zone.enabled && cfg.safe_zone.has_margins() {
                        let hw = cfg.tablet_area.width * 0.5;
                        let hh = cfg.tablet_area.height * 0.5;
                        let lo_x = cfg.safe_zone.margin_left_mm + hw;
                        let hi_x = (tw - cfg.safe_zone.margin_right_mm - hw).max(lo_x);
                        let lo_y = cfg.safe_zone.margin_top_mm + hh;
                        let hi_y = (th - cfg.safe_zone.margin_bottom_mm - hh).max(lo_y);
                        cfg.tablet_area.x = cfg.tablet_area.x.clamp(lo_x, hi_x);
                        cfg.tablet_area.y = cfg.tablet_area.y.clamp(lo_y, hi_y);
                    }
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ToggleAreaDropAlert => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.safe_zone.area_drop_alert = !cfg.safe_zone.area_drop_alert;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::TogglePlugin(type_name) => {
                {
                    let mut cfg = self.state.config.write();
                    if let Some(entry) = cfg.plugins.iter_mut().find(|p| p.type_name == type_name) {
                        entry.enabled = !entry.enabled;
                    } else {
                        let mut props = BTreeMap::new();
                        if let Some(desc) = self.plugins_list.iter().find(|d| d.type_name == type_name) {
                            for pr in &desc.properties {
                                props.insert(pr.name.clone(), pr.default_value.clone());
                            }
                        }
                        cfg.plugins.push(PluginEntryConfig {
                            type_name,
                            enabled: true,
                            properties: props,
                        });
                    }
                }
                let entries = self.state.config.read().plugins.clone();
                let _ = self.state.plugin_host.configure_pipeline(&entries);
                self.state.save_config();
            }
            HitAction::TogglePluginBool { type_name, prop_name } => {
                let cur = self
                    .state
                    .config
                    .read()
                    .plugins
                    .iter()
                    .find(|p| p.type_name == type_name)
                    .and_then(|p| p.properties.get(&prop_name))
                    .map(|v| v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                self.set_plugin_prop(&type_name, &prop_name, (!cur).to_string());
                self.state.save_config();
            }
            HitAction::StartPluginSlider {
                type_name,
                prop_name,
                min,
                max,
                is_int,
                track_x,
                track_w,
            } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let val = min + frac * (max - min);
                let val_str = if is_int {
                    format!("{}", val.round() as i64)
                } else {
                    format!("{:.2}", val)
                };
                self.set_plugin_prop(&type_name, &prop_name, val_str);
                self.active_slider = ActiveSlider::PluginProp {
                    type_name,
                    prop_name,
                    min,
                    max,
                    is_int,
                    track_x,
                    track_w,
                };
            }
            HitAction::SetTheme(mode) => {
                self.state.config.write().theme_mode = mode;
                self.apply_dwm_theme();
                self.state.save_config();
            }
            HitAction::SetAccent(accent) => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.accent = accent;
                    cfg.custom_accent = None;
                }
                self.state.save_config();
            }
            HitAction::SelectCustomAccent(idx) => {
                {
                    let mut cfg = self.state.config.write();
                    if let Some(hex) = cfg.custom_accents.get(idx).cloned() {
                        cfg.custom_accent = Some(hex);
                    }
                }
                self.state.save_config();
            }
            HitAction::AddCustomAccent => {
                if self.state.config.read().custom_accents.len() >= MAX_CUSTOM_COLORS {
                    return;
                }
                let mut cust_colors = [COLORREF(0x00262424); 16];
                let mut cc = CHOOSECOLORW {
                    lStructSize: size_of::<CHOOSECOLORW>() as u32,
                    hwndOwner: self.hwnd,
                    rgbResult: COLORREF(0x00b672f4),
                    lpCustColors: cust_colors.as_mut_ptr(),
                    Flags: CC_FULLOPEN | CC_RGBINIT,
                    ..Default::default()
                };
                let ok = unsafe { ChooseColorW(&mut cc).as_bool() };
                if ok {
                    let cr = cc.rgbResult.0;
                    let r = (cr & 0xFF) as u8;
                    let g = ((cr >> 8) & 0xFF) as u8;
                    let b = ((cr >> 16) & 0xFF) as u8;
                    let hex = format!("#{:02x}{:02x}{:02x}", r, g, b);
                    {
                        let mut cfg = self.state.config.write();
                        if !cfg.custom_accents.iter().any(|c| c.eq_ignore_ascii_case(&hex))
                            && cfg.custom_accents.len() < MAX_CUSTOM_COLORS
                        {
                            cfg.custom_accents.push(hex.clone());
                        }
                        cfg.custom_accent = Some(hex);
                    }
                    self.state.save_config();
                }
            }
            HitAction::ToggleRoundValues => {
                let mut cfg = self.state.config.write();
                cfg.round_display_values = !cfg.round_display_values;
                drop(cfg);
                self.state.save_config();
            }
            HitAction::ToggleAreaDimensions => {
                let mut cfg = self.state.config.write();
                cfg.show_area_dimensions = !cfg.show_area_dimensions;
                drop(cfg);
                self.state.save_config();
            }
            HitAction::ToggleAspectRatio => {
                let mut cfg = self.state.config.write();
                cfg.show_aspect_ratio = !cfg.show_aspect_ratio;
                drop(cfg);
                self.state.save_config();
            }
            HitAction::ToggleOsuPlayfield => {
                let mut cfg = self.state.config.write();
                if cfg.osu_playfield_monitor.is_some() {
                    cfg.osu_playfield_monitor = None;
                } else {
                    cfg.osu_playfield_monitor = Some(cfg.monitor_index.max(0) as usize);
                }
                drop(cfg);
                self.state.save_config();
            }
            HitAction::ToggleTipClick => {
                let mut cfg = self.state.config.write();
                cfg.enable_tip_click = !cfg.enable_tip_click;
                drop(cfg);
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::StartTipSlider { track_x, track_w } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                self.state.config.write().tip_threshold = 0.01 + frac * 0.49;
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::TipThreshold;
            }
            HitAction::ToggleDisableButtons => {
                let mut cfg = self.state.config.write();
                cfg.disable_pen_buttons = !cfg.disable_pen_buttons;
                drop(cfg);
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ToggleAllowOtherMonitors => {
                let mut cfg = self.state.config.write();
                cfg.allow_other_monitors = !cfg.allow_other_monitors;
                drop(cfg);
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::SetMainMonitor(idx) => {
                self.snap_display_to_monitor(idx);
            }
            HitAction::ToggleCloseToTray => {
                let mut cfg = self.state.config.write();
                cfg.close_to_tray = !cfg.close_to_tray;
                drop(cfg);
                self.state.save_config();
            }
            HitAction::ToggleRunAtStartup => {
                let next = !self.state.config.read().run_at_startup;
                if set_run_at_startup(next).is_ok() {
                    self.state.config.write().run_at_startup = next;
                    self.state.save_config();
                }
            }
            HitAction::ResetDefaults => {
                *self.state.config.write() = UserConfig::default();
                self.apply_dwm_theme();
                self.state.update_snapshot();
                let _ = self.state.plugin_host.configure_pipeline(&[]);
                self.state.save_config();
            }
        }
    }

    fn set_plugin_prop(&mut self, type_name: &str, prop_name: &str, val: String) {
        {
            let mut cfg = self.state.config.write();
            if let Some(entry) = cfg.plugins.iter_mut().find(|p| p.type_name == type_name) {
                entry.properties.insert(prop_name.to_string(), val);
            }
        }
        let entries = self.state.config.read().plugins.clone();
        let _ = self.state.plugin_host.configure_pipeline(&entries);
    }
}

/// Exact osu! / osu!lazer playfield rect within a monitor of size (mon_w, mon_h).
/// Matches `OsuPlayfieldAdjustmentContainer.cs` in ppy/osu:
/// - 4:3 aspect box scaled by `playfield_size_adjust = 0.8`
/// - Vertical shift downward by `8 * (pf_w / 512)` (PlayfieldShift = true in gameplay).
fn osu_playfield_rect(mon_w: f32, mon_h: f32) -> (f32, f32, f32, f32) {
    let pf_w = mon_w.min(mon_h * (4.0 / 3.0)) * 0.8;
    let pf_h = pf_w * (3.0 / 4.0);
    let scale = pf_w / 512.0;
    let y_shift = 8.0 * scale;
    let left = (mon_w - pf_w) * 0.5;
    let top = (mon_h - pf_h) * 0.5 + y_shift;
    (left, top, pf_w, pf_h)
}

fn format_aspect_ratio(w: f32, h: f32) -> String {
    if h <= 0.0001 {
        return "-".to_string();
    }
    let r = w / h;
    let presets: [(f32, &str); 7] = [
        (16.0 / 9.0, "16:9"),
        (16.0 / 10.0, "16:10"),
        (4.0 / 3.0, "4:3"),
        (3.0 / 2.0, "3:2"),
        (5.0 / 4.0, "5:4"),
        (21.0 / 9.0, "21:9"),
        (1.0, "1:1"),
    ];
    for (val, label) in presets {
        if (r - val).abs() < 0.005 {
            return label.to_string();
        }
    }
    format!("{:.2}:1", r)
}

fn format_num(val: f32, round_2: bool) -> String {
    if round_2 {
        format!("{:.2}", val)
    } else {
        let s = format!("{:.5}", val);
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" || trimmed.is_empty() {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

fn pt_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn draw_rotate_icon(
    rt: &ID2D1HwndRenderTarget,
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    // Bold clockwise ~260° circular arc from ~8 o'clock (160°) over the top to bottom (90°),
    // with a filled triangle arrowhead pointing left at the bottom.
    let r = 4.4_f32;
    let start_ang = 160.0_f32.to_radians();
    let end_ang = 90.0_f32.to_radians();
    let start = D2D_POINT_2F {
        x: cx + r * start_ang.cos(),
        y: cy + r * start_ang.sin(),
    };
    let end = D2D_POINT_2F {
        x: cx + r * end_ang.cos(),
        y: cy + r * end_ang.sin(),
    };

    unsafe {
        if let Ok(arc_geo) = factory.CreatePathGeometry() {
            if let Ok(sink) = arc_geo.Open() {
                sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: end,
                    size: D2D_SIZE_F { width: r, height: r },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_LARGE,
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok() {
                    rt.DrawGeometry(&arc_geo, brush, 1.6, None);
                }
            }
        }

        // Filled arrowhead at bottom pointing left
        if let Ok(tri_geo) = factory.CreatePathGeometry() {
            if let Ok(sink) = tri_geo.Open() {
                let tip = D2D_POINT_2F { x: end.x - 3.3, y: end.y };
                let top_v = D2D_POINT_2F { x: end.x + 0.6, y: end.y - 2.3 };
                let bot_v = D2D_POINT_2F { x: end.x + 0.6, y: end.y + 2.3 };
                sink.BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(top_v);
                sink.AddLine(bot_v);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.FillGeometry(&tri_geo, brush, None);
                }
            }
        }
    }
}

fn draw_tiny_lock(rt: &ID2D1HwndRenderTarget, x: f32, y: f32, brush: &ID2D1SolidColorBrush) {
    // Minimal 7x8px vector padlock (shackle + body)
    let shackle = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x + 1.5,
            top: y,
            right: x + 5.5,
            bottom: y + 4.5,
        },
        radiusX: 2.0,
        radiusY: 2.0,
    };
    let body = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y + 3.5,
            right: x + 7.0,
            bottom: y + 8.5,
        },
        radiusX: 1.2,
        radiusY: 1.2,
    };
    unsafe {
        rt.DrawRoundedRectangle(&shackle, brush, 1.0, None);
        rt.FillRoundedRectangle(&body, brush);
    }
}

fn draw_round_fill(rt: &ID2D1HwndRenderTarget, rect: D2D_RECT_F, r: f32, brush: &ID2D1SolidColorBrush) {
    let rr = D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r };
    unsafe { rt.FillRoundedRectangle(&rr, brush) };
}

fn draw_round_stroke(rt: &ID2D1HwndRenderTarget, rect: D2D_RECT_F, r: f32, brush: &ID2D1SolidColorBrush, w: f32) {
    let rr = D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r };
    unsafe { rt.DrawRoundedRectangle(&rr, brush, w, None) };
}

fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        rt.DrawText(
            &wide,
            fmt,
            &rect,
            brush,
            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn draw_toggle(
    rt: &ID2D1HwndRenderTarget,
    r: D2D_RECT_F,
    on: bool,
    b_border: &ID2D1SolidColorBrush,
    b_accent: &ID2D1SolidColorBrush,
    b_surface: &ID2D1SolidColorBrush,
) {
    let h = r.bottom - r.top;
    let rad = h * 0.5;
    if on {
        draw_round_fill(rt, r, rad, b_accent);
    } else {
        draw_round_stroke(rt, r, rad, b_border, 1.0);
    }
    let knob_r = (h * 0.5) - 3.0;
    let kx = if on { r.right - rad } else { r.left + rad };
    let ky = r.top + rad;
    let ell = D2D1_ELLIPSE {
        point: D2D_POINT_2F { x: kx, y: ky },
        radiusX: knob_r,
        radiusY: knob_r,
    };
    unsafe {
        rt.FillEllipse(&ell, if on { b_surface } else { b_border });
    }
}

fn draw_slider(
    rt: &ID2D1HwndRenderTarget,
    r: D2D_RECT_F,
    frac: f32,
    b_border: &ID2D1SolidColorBrush,
    b_accent: &ID2D1SolidColorBrush,
) {
    let mid_y = (r.top + r.bottom) * 0.5;
    let track = D2D_RECT_F {
        left: r.left,
        top: mid_y - 2.0,
        right: r.right,
        bottom: mid_y + 2.0,
    };
    draw_round_fill(rt, track, 2.0, b_border);
    let fill_x = r.left + (r.right - r.left) * frac.clamp(0.0, 1.0);
    let fill = D2D_RECT_F {
        left: r.left,
        top: mid_y - 2.0,
        right: fill_x,
        bottom: mid_y + 2.0,
    };
    draw_round_fill(rt, fill, 2.0, b_accent);
    let knob = D2D1_ELLIPSE {
        point: D2D_POINT_2F { x: fill_x, y: mid_y },
        radiusX: 5.5,
        radiusY: 5.5,
    };
    unsafe {
        rt.FillEllipse(&knob, b_accent);
    }
}

#[allow(unused_imports)]
use PCSTR as _unused_pcstr;

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Handle WM_NCCALCSIZE even during CreateWindowExW (before GWLP_USERDATA is set)
    if msg == WM_NCCALCSIZE && wparam.0 != 0 {
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppUi;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *ptr;

    match msg {
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let border = 6;
            let left = sx < wr.left + border;
            let right = sx >= wr.right - border;
            let top = sy < wr.top + border;
            let bottom = sy >= wr.bottom - border;
            if top && left { return LRESULT(HTTOPLEFT as isize); }
            if top && right { return LRESULT(HTTOPRIGHT as isize); }
            if bottom && left { return LRESULT(HTBOTTOMLEFT as isize); }
            if bottom && right { return LRESULT(HTBOTTOMRIGHT as isize); }
            if left { return LRESULT(HTLEFT as isize); }
            if right { return LRESULT(HTRIGHT as isize); }
            if top { return LRESULT(HTTOP as isize); }
            if bottom { return LRESULT(HTBOTTOM as isize); }

            let lx = (sx - wr.left) as f32 * 96.0 / app.dpi;
            let ly = (sy - wr.top) as f32 * 96.0 / app.dpi;
            if ly < 34.0 {
                // Allow dragging the window from empty space on the integrated top bar
                let on_control = app.hits.iter().any(|h| pt_in_rect(lx, ly, h.rect));
                if !on_control {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_SIZE => {
            let pw = (lparam.0 & 0xFFFF) as u32;
            let ph = ((lparam.0 >> 16) & 0xFFFF) as u32;
            app.dpi = GetDpiForWindow(hwnd).max(96) as f32;
            app.width = (pw as f32 * 96.0 / app.dpi).max(1.0);
            app.height = (ph as f32 * 96.0 / app.dpi).max(1.0);
            if let Some(rt) = &app.rt {
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: pw.max(1),
                    height: ph.max(1),
                });
            }
            app.render();
            LRESULT(0)
        }
        WM_PAINT => {
            app.render();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ALERT_CHECK {
                let count = app.state.pending_drop_alert_count.swap(0, Ordering::AcqRel);
                if count > 0 {
                    if let Some(tray) = &app.tray {
                        tray.show_balloon(
                            "Tablet Polling Drops Detected",
                            &format!(
                                "{} drops (>2.2 ms) occurred inside your active area.",
                                count
                            ),
                        );
                    }
                }
                return LRESULT(0);
            }
            // Check if background plugin repository fetch/install completed
            let (repo_dirty, need_rescan) = {
                let mut st = app.repo_state.lock();
                let d = st.dirty;
                let r = st.need_rescan;
                st.dirty = false;
                st.need_rescan = false;
                (d, r)
            };
            if need_rescan {
                let _ = app.state.plugin_host.scan_plugins();
                app.plugins_list = app.state.plugin_host.discovered_plugins();
                let entries = app.state.config.read().plugins.clone();
                let _ = app.state.plugin_host.configure_pipeline(&entries);
            }
            // Apply auto-calibration result as soon as HID thread finishes sampling
            let mut cal_updated = false;
            if let Some((mc, bt)) = app.state.cal_result.lock().take() {
                {
                    let mut cfg = app.state.config.write();
                    cfg.anti_chatter.min_cutoff = mc;
                    cfg.anti_chatter.beta = bt;
                }
                app.state.update_snapshot();
                app.state.save_config();
                cal_updated = true;
            }
            let live_tool_active = app.state.diag_active.load(Ordering::Relaxed)
                || app.state.filter_preview_active.load(Ordering::Relaxed)
                || app.state.cal_active.load(Ordering::Relaxed);
            // Dirty-only repaint: immediate zero-VSync update whenever pen moves or status changes,
            // ~0% GPU when pen is stationary.
            let sig = (
                app.state.is_connected.load(Ordering::Relaxed),
                app.state.pen_in_range.load(Ordering::Relaxed),
                app.state.pen_mm_x_x100.load(Ordering::Relaxed),
                app.state.pen_mm_y_x100.load(Ordering::Relaxed),
                app.state.polling_hz_x10.load(Ordering::Relaxed),
            );
            if repo_dirty || cal_updated || (live_tool_active && sig.1) || sig != app.last_draw_sig {
                app.last_draw_sig = sig;
                app.render();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let lx = (lparam.0 & 0xFFFF) as i16 as f32 * 96.0 / app.dpi;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 * 96.0 / app.dpi;
            app.on_mouse_move(lx, ly);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            app.on_mouse_leave();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let lx = (lparam.0 & 0xFFFF) as i16 as f32 * 96.0 / app.dpi;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 * 96.0 / app.dpi;
            app.on_lbutton_down(lx, ly);
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let lx = (lparam.0 & 0xFFFF) as i16 as f32 * 96.0 / app.dpi;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 * 96.0 / app.dpi;
            app.on_lbutton_dblclk(lx, ly);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            app.on_lbutton_up();
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let lx = (lparam.0 & 0xFFFF) as i16 as f32 * 96.0 / app.dpi;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 * 96.0 / app.dpi;
            app.on_rbutton_up(lx, ly);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            app.on_mouse_wheel(delta);
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                app.on_char(ch);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == 0x5A && (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
                if app.editing_field.is_none()
                    && !app.naming_preset
                    && !app.searching_plugins
                    && !app.adding_repo
                {
                    app.perform_undo();
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            app.clear_all_focus();
            LRESULT(0)
        }
        WM_DEVICECHANGE => {
            app.state.rescan_requested.store(true, Ordering::Release);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            app.state.refresh_monitors();
            LRESULT(0)
        }
        WM_TRAYICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONDBLCLK || ev == WM_LBUTTONUP {
                app.show_from_tray();
            } else if ev == WM_RBUTTONUP {
                if let Some(tray) = &app.tray {
                    tray.show_context_menu();
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = (wparam.0 & 0xFFFF) as u32;
            match cmd {
                CMD_TRAY_SHOW => app.show_from_tray(),
                CMD_TRAY_QUIT => {
                    app.state.shutdown.store(true, Ordering::Release);
                    if let Some(tray) = &mut app.tray {
                        tray.remove();
                    }
                    let _ = DestroyWindow(hwnd);
                }
                CMD_CANVAS_LOCK_AREA => {
                    {
                        let mut cfg = app.state.config.write();
                        cfg.area_locked = !cfg.area_locked;
                    }
                    app.editing_field = None;
                    app.editing_text.clear();
                    app.state.save_config();
                    app.render();
                }
                CMD_CANVAS_LOCK_ASPECT => {
                    app.handle_action(HitAction::ToggleAspectLock, 0.0);
                    app.render();
                }
                CMD_CANVAS_FLIP_PREVIEW => {
                    {
                        let mut cfg = app.state.config.write();
                        cfg.flip_tablet_preview = !cfg.flip_tablet_preview;
                    }
                    app.state.save_config();
                    app.render();
                }
                CMD_PRESET_OVERWRITE => {
                    if let Some(idx) = app.context_preset_idx.take() {
                        {
                            let mut cfg = app.state.config.write();
                            let area = cfg.tablet_area.clone();
                            let d_area = cfg.display_area.clone();
                            let lock = cfg.lock_aspect_ratio;
                            let mon = cfg.monitor_index;
                            if let Some(p) = cfg.presets.get_mut(idx) {
                                p.tablet_area = area;
                                p.display_area = Some(d_area);
                                p.lock_aspect_ratio = lock;
                                p.monitor_index = mon;
                            }
                        }
                        app.state.save_config();
                        app.render();
                    }
                }
                CMD_PRESET_DELETE => {
                    if let Some(idx) = app.context_preset_idx.take() {
                        {
                            let mut cfg = app.state.config.write();
                            if idx < cfg.presets.len() {
                                cfg.presets.remove(idx);
                            }
                        }
                        app.state.save_config();
                        app.render();
                    }
                }
                CMD_DISPLAY_SET_ALL => {
                    app.snap_display_to_monitor(-1);
                }
                CMD_DISPLAY_TOGGLE_OSU => {
                    if let Some(target_m) = app.context_display_mon.take() {
                        {
                            let mut cfg = app.state.config.write();
                            if cfg.osu_playfield_monitor == Some(target_m) {
                                cfg.osu_playfield_monitor = None;
                            } else {
                                cfg.osu_playfield_monitor = Some(target_m);
                            }
                        }
                        app.state.save_config();
                        app.render();
                    }
                }
                CMD_CUSTOM_COLOR_DELETE => {
                    if let Some(idx) = app.context_custom_color_idx.take() {
                        {
                            let mut cfg = app.state.config.write();
                            if idx < cfg.custom_accents.len() {
                                let removed = cfg.custom_accents.remove(idx);
                                if cfg.custom_accent.as_deref() == Some(removed.as_str()) {
                                    cfg.custom_accent = None;
                                }
                            }
                        }
                        app.state.save_config();
                        app.render();
                    }
                }
                CMD_REPO_DELETE => {
                    if let Some(idx) = app.context_repo_idx.take() {
                        {
                            let mut cfg = app.state.config.write();
                            if idx < cfg.plugin_repos.len() {
                                cfg.plugin_repos.remove(idx);
                            }
                        }
                        app.state.save_config();
                        app.trigger_repo_fetch();
                        app.render();
                    }
                }
                c if c >= CMD_DISPLAY_SET_MON_BASE && c < CMD_DISPLAY_SET_MON_BASE + 32 => {
                    app.snap_display_to_monitor((c - CMD_DISPLAY_SET_MON_BASE) as i32);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if app.state.config.read().close_to_tray {
                app.hide_to_tray();
                LRESULT(0)
            } else {
                app.state.shutdown.store(true, Ordering::Release);
                if let Some(tray) = &mut app.tray {
                    tray.remove();
                }
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
        }
        WM_DESTROY => {
            app.state.shutdown.store(true, Ordering::Release);
            let _ = KillTimer(hwnd, TIMER_UI_REFRESH);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
