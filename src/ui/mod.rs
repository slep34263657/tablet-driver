pub mod theme;

use crate::brand::{APP_DISPLAY_NAME, WINDOW_CLASS_NAME};
use crate::config::{AccentPreset, AreaPreset, AreaRect, PluginEntryConfig, ThemeMode, UserConfig};
use crate::diagnostics::{self, LatencyScanReport};
use crate::filter::{
    estimate_delays_ms, estimate_radial_follow_delay_ms, estimate_resampler_delay_ms,
};
use crate::pipeline::{DropSeverity, SharedState, STABILITY_GRID_H, STABILITY_GRID_W};
use crate::plugin_host::{PluginDescriptor, PluginHost};
use crate::plugin_repo::{self, RepoPlugin};
use crate::tray::{set_run_at_startup, TrayIcon, CMD_TRAY_QUIT, CMD_TRAY_SHOW, WM_TRAYICON};
use crate::ui::theme::{parse_hex_rgb, Theme};
use crate::updater::{self, UpdateStatus, CURRENT_VERSION};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::core::{PCSTR, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTypography,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_CAPTION_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_ESCAPE, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, IsIconic, IsZoomed, KillTimer, LoadCursorW,
    MessageBoxW, MINMAXINFO, NCCALCSIZE_PARAMS,
    PostQuitMessage, RegisterClassW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, CS_DBLCLKS,
    CW_USEDEFAULT, GWLP_USERDATA, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, ICON_BIG, IDC_ARROW, IDC_HAND,
    IDC_IBEAM, IDC_SIZEALL, IDC_SIZEWE, IDYES, LR_DEFAULTCOLOR, MB_DEFBUTTON2, MB_ICONWARNING,
    MB_YESNO, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SIZE_MINIMIZED,
    SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOW,
    TPM_LEFTALIGN, TPM_TOPALIGN, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DEVICECHANGE,
    WM_CAPTURECHANGED, WM_DISPLAYCHANGE, WM_GETMINMAXINFO, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SETICON, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

const TIMER_UI_REFRESH: usize = 1;
const TIMER_ALERT_CHECK: usize = 2;
const CMD_CANVAS_FLIP_PREVIEW: u32 = 1010;
const CMD_CANVAS_LOCK_AREA: u32 = 1013;
const CMD_CANVAS_LOCK_ASPECT: u32 = 1014;
const CMD_CANVAS_GRID_SNAP: u32 = 1015;
const CMD_CANVAS_CENTER_AREA: u32 = 1016;
const CMD_CANVAS_FULL_AREA: u32 = 1017;
const CMD_CANVAS_ALSO_FLIP_DISPLAY: u32 = 1019;
const CMD_DISPLAY_FLIP_180: u32 = 1026;
const CMD_DISPLAY_SET_ALL: u32 = 1020;
const CMD_DISPLAY_TOGGLE_OSU: u32 = 1021;
const CMD_CUSTOM_COLOR_DELETE: u32 = 1022;
const CMD_REPO_DELETE: u32 = 1023;
const CMD_PLUGIN_TOGGLE_HIDE: u32 = 1024;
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
    Diagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluginView {
    Input,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScrollTarget {
    Input,
    Installed,
    Browse,
    Settings,
    Diagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingMenu {
    Area,
}

#[derive(Debug, Clone)]
struct UndoEntry {
    tablet_area: AreaRect,
    display_area: AreaRect,
    lock_aspect_ratio: bool,
    monitor_index: i32,
    mirror_x: bool,
    mirror_y: bool,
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
    RfSlider {
        kind: u8, // 0=inner_r, 1=outer_r, 2=smoothing
        track_x: f32,
        track_w: f32,
    },
    SgMaxJump {
        track_x: f32,
        track_w: f32,
    },
    DrTrigger {
        track_x: f32,
        track_w: f32,
    },
    OverlaySlider {
        kind: u8, // 0=trail_len, 1=trail_w, 2=border_w, 3=bg_op, 4=border_op
        track_x: f32,
        track_w: f32,
    },
    NumericScrub {
        field: NumericField,
        start_x: f32,
        start_val: f32,
        dragged: bool,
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
    Scrollbar {
        target: ScrollTarget,
        track_top: f32,
        track_h: f32,
        thumb_h: f32,
        max_scroll: f32,
    },
}

#[derive(Debug, Clone)]
enum HitAction {
    SwitchTab(Tab),
    WindowMinimize,
    WindowMaximize,
    WindowClose,
    SwitchAreaView(AreaView),
    ToggleAspectLock,
    ToggleAreaLock,
    OpenAreaMenu,
    #[allow(dead_code)]
    CenterArea,
    FullArea,
    ImportOtd,
    #[allow(dead_code)]
    CycleMonitor,
    FocusNumeric(NumericField),
    ToggleFlipArea,
    StartSavePreset,
    OpenPresetMenu,
    CommitPresetSave,
    PresetNameInput,
    LoadPreset(usize),
    OverwritePreset(usize),
    DeletePreset(usize),
    PresetPopoverBg,
    OpenPluginsFolder,
    RescanPlugins,
    SwitchPluginView(PluginView),
    RefreshRepo,
    FocusPluginSearch,
    RepoNameInput,
    StartAddRepo,
    SelectPluginRepo(usize),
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
    ToggleRadialFollow,
    StartRfSlider {
        kind: u8,
        track_x: f32,
        track_w: f32,
    },
    ToggleSpikeGuard,
    SetSgEntrySkip(u8),
    StartSgMaxJumpSlider {
        track_x: f32,
        track_w: f32,
    },
    ToggleDropRescue,
    StartDrTriggerSlider {
        track_x: f32,
        track_w: f32,
    },
    RunLatencyScan,
    ClearSavedMap,
    ClearDropLog,
    CopyEventLog,
    ClearEventLog,
    ToggleNativeOverlay,
    CopyOverlayUrl,
    ApplyOverlayPreset(u8),
    PickOverlayColor(u8), // 0=cursor, 1=trail, 2=bg, 3=border
    StartOverlaySlider {
        kind: u8,
        track_x: f32,
        track_w: f32,
    },
    SetOverlaySmooth(bool),
    SetOverlayRounded(bool),
    ToggleOverlayAreaOnly,
    ToggleOverlayShowPressure,
    ToggleHiddenPluginsSection,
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
    StepZoom(i8),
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
    ToggleHideNonMainMonitors,
    SetMainMonitor(i32),
    RotateMainMonitor(u32),
    ToggleCloseToTray,
    ToggleRunAtStartup,
    ToggleAutoCheckUpdates,
    CheckForUpdates,
    InstallUpdate,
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
    origin_x: f32,
    origin_y: f32,
    scale: f32,
}

#[derive(Debug, Clone, Copy)]
struct ScrollbarGeom {
    target: ScrollTarget,
    track_top: f32,
    track_h: f32,
    thumb_h: f32,
    max_scroll: f32,
    hit_rect: D2D_RECT_F,
}

struct AppUi {
    hwnd: HWND,
    state: Arc<SharedState>,
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    fmt_body: IDWriteTextFormat,
    fmt_body_center: IDWriteTextFormat,
    fmt_body_semi_center: IDWriteTextFormat,
    #[allow(dead_code)]
    fmt_body_right: IDWriteTextFormat,
    fmt_small: IDWriteTextFormat,
    fmt_small_top: IDWriteTextFormat,
    fmt_small_center: IDWriteTextFormat,
    fmt_small_right: IDWriteTextFormat,
    fmt_heading: IDWriteTextFormat,
    fmt_mono: IDWriteTextFormat,
    fmt_mono_center: IDWriteTextFormat,
    fmt_mono_right: IDWriteTextFormat,
    tnum_typography: Option<IDWriteTypography>,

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
    mouse_down: bool,
    tracking_mouse_leave: bool,
    last_hover_idx: Option<usize>,
    hover_since: Option<std::time::Instant>,
    tooltip_shown: bool,
    hits: Vec<HitRect>,
    canvas_geom: Option<CanvasGeom>,
    scrollbar_geom: Option<ScrollbarGeom>,

    drag_mode: AreaDragMode,
    drag_start_x: f32,
    drag_start_y: f32,
    drag_orig_x: f32,
    drag_orig_y: f32,
    drag_pushed_undo: bool,
    pending_menu: Option<PendingMenu>,
    snap_guide_x: Option<f32>, // visual canvas X coordinate of active vertical alignment guide
    snap_guide_y: Option<f32>, // visual canvas Y coordinate of active horizontal alignment guide

    editing_field: Option<NumericField>,
    editing_text: String,

    naming_preset: bool,
    preset_menu_open: bool,
    preset_name_text: String,
    context_display_mon: Option<usize>,
    context_custom_color_idx: Option<usize>,
    context_repo_idx: Option<usize>,
    context_plugin_id: Option<String>,
    plugin_card_rects: Vec<(D2D_RECT_F, String)>,
    show_hidden_plugins: bool,
    undo_stack: Vec<UndoEntry>,

    active_slider: ActiveSlider,
    input_scroll_y: f32,
    installed_scroll_y: f32,
    browse_scroll_y: f32,
    settings_scroll_y: f32,
    settings_scroll_max: f32,
    diag_scroll_y: f32,
    diag_scroll_max: f32,
    browse_scroll_max: f32,
    latency_report: LatencyScanReport,
    plugins_list: Vec<PluginDescriptor>,
    repo_state: Arc<Mutex<RepoUiState>>,
    searching_plugins: bool,
    plugin_search_text: String,
    adding_repo: bool,
    repo_input_text: String,
    selected_repo_idx: usize,
    overlay_copied_at: Option<std::time::Instant>,
    update_status: Arc<Mutex<UpdateStatus>>,
    update_dirty: Arc<AtomicBool>,
    update_exit_now: Arc<AtomicBool>,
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

        let fmt_body = mk_fmt(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        let fmt_body_center = mk_fmt(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
        let fmt_body_semi_center = mk_fmt(
            13.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
        let fmt_body_right = mk_fmt(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        );
        let fmt_small = mk_fmt(
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        let fmt_small_top = mk_fmt(
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        let _ = fmt_small_top.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let fmt_small_center = mk_fmt(
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
        let fmt_small_right = mk_fmt(
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        );
        let fmt_heading = mk_fmt(
            14.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        let mk_mono = |size: f32, align| -> IDWriteTextFormat {
            let font: Vec<u16> = "Consolas\0".encode_utf16().collect();
            let locale: Vec<u16> = "en-us\0".encode_utf16().collect();
            let fmt = dwrite_factory
                .CreateTextFormat(
                    PCWSTR(font.as_ptr()),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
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
        let fmt_mono = mk_mono(11.5, DWRITE_TEXT_ALIGNMENT_LEADING);
        let fmt_mono_center = mk_mono(11.0, DWRITE_TEXT_ALIGNMENT_CENTER);
        let fmt_mono_right = mk_mono(11.5, DWRITE_TEXT_ALIGNMENT_TRAILING);
        let tnum_typography = dwrite_factory.CreateTypography().ok().and_then(|typo| {
            let feat = DWRITE_FONT_FEATURE {
                nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                parameter: 1,
            };
            typo.AddFontFeature(feat).ok().map(|_| typo)
        });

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

        let style = WS_OVERLAPPED
            | WS_CAPTION
            | WS_SYSMENU
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_THICKFRAME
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
        SendMessageW(
            hwnd,
            WM_SETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(app_icon.0 as isize),
        );
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let zoom = state.config.read().ui_zoom.clamp(0.75, 1.50);
        let dpi = GetDpiForWindow(hwnd).max(96) as f32 * zoom;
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
            fmt_body_semi_center,
            fmt_body_right,
            fmt_small,
            fmt_small_top,
            fmt_small_center,
            fmt_small_right,
            fmt_heading,
            fmt_mono,
            fmt_mono_center,
            fmt_mono_right,
            tnum_typography,
            tray,
            visible: !start_minimized,
            dpi,
            width: width.max(1.0),
            height: height.max(1.0),
            tab: Tab::Area,
            area_view: AreaView::Tablet,
            plugin_view: PluginView::Input,
            mouse_x: -1.0,
            mouse_y: -1.0,
            mouse_down: false,
            tracking_mouse_leave: false,
            last_hover_idx: None,
            hover_since: None,
            tooltip_shown: false,
            hits: Vec::new(),
            canvas_geom: None,
            scrollbar_geom: None,
            drag_mode: AreaDragMode::None,
            drag_start_x: 0.0,
            drag_start_y: 0.0,
            drag_orig_x: 0.0,
            drag_orig_y: 0.0,
            drag_pushed_undo: false,
            pending_menu: None,
            snap_guide_x: None,
            snap_guide_y: None,
            editing_field: None,
            editing_text: String::new(),
            naming_preset: false,
            preset_menu_open: false,
            preset_name_text: String::new(),
            context_display_mon: None,
            context_custom_color_idx: None,
            context_repo_idx: None,
            context_plugin_id: None,
            plugin_card_rects: Vec::new(),
            show_hidden_plugins: false,
            undo_stack: Vec::new(),
            active_slider: ActiveSlider::None,
            input_scroll_y: 0.0,
            installed_scroll_y: 0.0,
            browse_scroll_y: 0.0,
            settings_scroll_y: 0.0,
            settings_scroll_max: 0.0,
            diag_scroll_y: 0.0,
            diag_scroll_max: 0.0,
            browse_scroll_max: 0.0,
            latency_report: LatencyScanReport::default(),
            plugins_list,
            repo_state: Arc::new(Mutex::new(RepoUiState::default())),
            searching_plugins: false,
            plugin_search_text: String::new(),
            adding_repo: false,
            repo_input_text: String::new(),
            selected_repo_idx: 0,
            overlay_copied_at: None,
            update_status: Arc::new(Mutex::new(UpdateStatus::Idle)),
            update_dirty: Arc::new(AtomicBool::new(false)),
            update_exit_now: Arc::new(AtomicBool::new(false)),
            last_draw_sig: (false, false, 0, 0, 0),
        });

        app.apply_dwm_theme();
        if app.state.config.read().auto_check_updates {
            app.trigger_update_check();
        }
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
        let is_dark = self.state.config.read().theme_mode != ThemeMode::Light;
        unsafe {
            let dark: BOOL = BOOL(if is_dark { 1 } else { 0 });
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
                pixelSize: D2D_SIZE_U {
                    width: pw,
                    height: ph,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
            };
            if let Ok(rt) = self.d2d_factory.CreateHwndRenderTarget(&props, &hwnd_props) {
                rt.SetDpi(self.dpi, self.dpi);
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
        self.hover_since = None;
        self.tooltip_shown = false;
        self.preset_menu_open = false;
        self.tracking_mouse_leave = false;
        self.state.ui_visible.store(false, Ordering::Relaxed);
        self.state.diag_active.store(false, Ordering::Relaxed);
        self.state
            .filter_preview_active
            .store(false, Ordering::Relaxed);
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
        self.hover_since = None;
        self.tooltip_shown = false;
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
        if !self.visible || unsafe { IsIconic(self.hwnd).as_bool() } {
            return;
        }
        let Some(rt) = self.ensure_rt() else {
            return;
        };

        let theme = self.current_theme();
        self.hits.clear();
        self.plugin_card_rects.clear();
        self.canvas_geom = None;
        self.scrollbar_geom = None;

        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&theme.bg));

            let brush = |c: D2D1_COLOR_F| -> ID2D1SolidColorBrush {
                rt.CreateSolidColorBrush(&c, None).unwrap()
            };

            let b_surface = brush(theme.surface);
            let b_surface_subtle = brush(theme.surface_subtle);
            let b_control = brush(theme.control_bg);
            let b_hover = brush(theme.hover);
            let b_border = brush(theme.border);
            let b_hairline = brush(theme.hairline);
            let b_text = brush(theme.text_primary);
            let b_sec = brush(theme.text_secondary);
            let b_hint = brush(theme.text_hint);
            let b_accent = brush(theme.accent);
            let b_err = brush(theme.error);

            // Integrated top bar (38px): subtle elevated chrome, tabs on left, status + controls on right
            let top_h = 38.0;
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: self.width,
                    bottom: top_h,
                },
                &b_surface,
            );
            let div_rect = D2D_RECT_F {
                left: 0.0,
                top: top_h - 1.0,
                right: self.width,
                bottom: top_h,
            };
            rt.FillRectangle(&div_rect, &b_hairline);

            let tabs = [
                (Tab::Area, "Area", 56.0),
                (Tab::Plugins, "Input processing", 122.0),
                (Tab::Settings, "Settings", 68.0),
                (Tab::Diagnostics, "Diagnostics", 86.0),
            ];
            let mut tx = 14.0;
            for (tab_id, label, tw) in tabs {
                let r = D2D_RECT_F {
                    left: tx,
                    top: 5.0,
                    right: tx + tw,
                    bottom: top_h - 5.0,
                };
                let hovered = matches!(self.active_slider, ActiveSlider::None)
            && self.drag_mode == AreaDragMode::None
            && pt_in_rect(self.mouse_x, self.mouse_y, r);
                if hovered && self.tab != tab_id {
                    draw_round_fill(&rt, r, 6.0, &b_hover);
                }
                let active_tab = self.tab == tab_id;
                let text_brush = if active_tab { &b_text } else { &b_sec };
                let tab_fmt = if active_tab {
                    &self.fmt_body_semi_center
                } else {
                    &self.fmt_body_center
                };
                draw_text(&rt, label, tab_fmt, r, text_brush);
                if active_tab {
                    let ind = D2D_RECT_F {
                        left: tx + 14.0,
                        top: top_h - 2.5,
                        right: tx + tw - 14.0,
                        bottom: top_h - 0.5,
                    };
                    draw_round_fill(&rt, ind, 1.0, &b_accent);
                }
                self.hits.push(HitRect {
                    rect: r,
                    action: HitAction::SwitchTab(tab_id),
                });
                tx += tw + 4.0;
            }

            // Quiet update pill in top bar (only visible when a newer release exists or is downloading)
            let top_upd = self.update_status.lock().clone();
            let mut update_reserve = 0.0;
            match top_upd {
                UpdateStatus::Available(info) => {
                    let lbl = format!("Update v{}", info.version);
                    let uw = 92.0;
                    let ur = D2D_RECT_F {
                        left: tx + 6.0,
                        top: 6.0,
                        right: tx + 6.0 + uw,
                        bottom: top_h - 6.0,
                    };
                    if pt_in_rect(self.mouse_x, self.mouse_y, ur) {
                        draw_round_fill(&rt, ur, 5.0, &b_hover);
                    }
                    draw_round_stroke(&rt, ur, 5.0, &b_accent, 1.0);
                    draw_text(&rt, &lbl, &self.fmt_small_center, ur, &b_text);
                    self.hits.push(HitRect {
                        rect: ur,
                        action: HitAction::InstallUpdate,
                    });
                    update_reserve = uw + 12.0;
                }
                UpdateStatus::Downloading => {
                    let ur = D2D_RECT_F {
                        left: tx + 6.0,
                        top: 6.0,
                        right: tx + 86.0,
                        bottom: top_h - 6.0,
                    };
                    draw_text(&rt, "Updating...", &self.fmt_small_center, ur, &b_sec);
                    update_reserve = 92.0;
                }
                _ => {}
            }

            // Minimal native-feeling window buttons (Minimize, Maximize, Close) on far right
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
                D2D_POINT_2F {
                    x: cx_c - 4.5,
                    y: cy_c - 4.5,
                },
                D2D_POINT_2F {
                    x: cx_c + 4.5,
                    y: cy_c + 4.5,
                },
                close_b,
                1.1,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx_c + 4.5,
                    y: cy_c - 4.5,
                },
                D2D_POINT_2F {
                    x: cx_c - 4.5,
                    y: cy_c + 4.5,
                },
                close_b,
                1.1,
                None,
            );
            self.hits.push(HitRect {
                rect: close_r,
                action: HitAction::WindowClose,
            });

            let max_r = D2D_RECT_F {
                left: self.width - 72.0,
                top: 0.0,
                right: self.width - 36.0,
                bottom: top_h - 1.0,
            };
            if pt_in_rect(self.mouse_x, self.mouse_y, max_r) {
                rt.FillRectangle(&max_r, &b_hover);
            }
            let zx = (max_r.left + max_r.right) * 0.5;
            let zy = (max_r.top + max_r.bottom) * 0.5;
            let zoomed = IsZoomed(self.hwnd).as_bool();
            let max_b = if pt_in_rect(self.mouse_x, self.mouse_y, max_r) {
                &b_text
            } else {
                &b_sec
            };
            if zoomed {
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: zx - 2.5,
                        y: zy - 5.5,
                    },
                    D2D_POINT_2F {
                        x: zx + 4.5,
                        y: zy - 5.5,
                    },
                    max_b,
                    1.1,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: zx + 4.5,
                        y: zy - 5.5,
                    },
                    D2D_POINT_2F {
                        x: zx + 4.5,
                        y: zy + 1.5,
                    },
                    max_b,
                    1.1,
                    None,
                );
                rt.DrawRectangle(
                    &D2D_RECT_F {
                        left: zx - 4.5,
                        top: zy - 3.5,
                        right: zx + 2.5,
                        bottom: zy + 3.5,
                    },
                    max_b,
                    1.1,
                    None,
                );
            } else {
                rt.DrawRectangle(
                    &D2D_RECT_F {
                        left: zx - 4.0,
                        top: zy - 4.0,
                        right: zx + 4.0,
                        bottom: zy + 4.0,
                    },
                    max_b,
                    1.1,
                    None,
                );
            }
            self.hits.push(HitRect {
                rect: max_r,
                action: HitAction::WindowMaximize,
            });

            let min_r = D2D_RECT_F {
                left: self.width - 108.0,
                top: 0.0,
                right: self.width - 72.0,
                bottom: top_h - 1.0,
            };
            if pt_in_rect(self.mouse_x, self.mouse_y, min_r) {
                rt.FillRectangle(&min_r, &b_hover);
            }
            let mx_c = (min_r.left + min_r.right) * 0.5;
            let my_c = (min_r.top + min_r.bottom) * 0.5;
            rt.DrawLine(
                D2D_POINT_2F {
                    x: mx_c - 4.5,
                    y: my_c,
                },
                D2D_POINT_2F {
                    x: mx_c + 4.5,
                    y: my_c,
                },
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
                        "{}   {:.0} Hz   {:.2} ms",
                        tab_name,
                        hz_x10 as f32 / 10.0,
                        lat_ns as f32 / 1_000_000.0
                    )
                } else {
                    tab_name.clone()
                }
            } else {
                "No tablet detected".to_string()
            };

            let status_left = if update_reserve > 0.0 {
                tx + 6.0 + update_reserve
            } else {
                tx + 12.0
            };
            let status_r = D2D_RECT_F {
                left: status_left,
                top: 0.0,
                right: self.width - 120.0,
                bottom: top_h,
            };
            if status_r.right > status_r.left + 24.0 {
            draw_text_tabular(
                &rt,
                &self.dwrite_factory,
                self.tnum_typography.as_ref(),
                &status_str,
                &self.fmt_mono_right,
                status_r,
                if connected { &b_sec } else { &b_hint },
            );
            }

            // Body content area (balanced 18px side / 12px vertical rhythm)
            let body = D2D_RECT_F {
                left: 18.0,
                top: top_h + 12.0,
                right: self.width - 18.0,
                bottom: self.height - 14.0,
            };

            let top_bar_hits_end = self.hits.len();
            match self.tab {
                Tab::Area => self.render_area_tab(
                    &rt,
                    body,
                    &b_surface,
                    &b_surface_subtle,
                    &b_control,
                    &b_hover,
                    &b_border,
                    &b_hairline,
                    &b_text,
                    &b_sec,
                    &b_hint,
                    &b_accent,
                    &b_err,
                ),
                Tab::Plugins => self.render_plugins_tab(
                    &rt, body, &b_surface, &b_hover, &b_border, &b_hairline, &b_text, &b_sec,
                    &b_hint, &b_accent, &b_err,
                ),
                Tab::Settings => self.render_settings_tab(
                    &rt, body, &b_surface, &b_hover, &b_border, &b_hairline, &b_text, &b_sec,
                    &b_hint, &b_accent, &b_err,
                ),
                Tab::Diagnostics => self.render_diagnostics_tab(
                    &rt, body, &b_surface, &b_hover, &b_border, &b_hairline, &b_text, &b_sec,
                    &b_hint, &b_accent, &b_err,
                ),
            }
            // Clip body hit rects to below the top bar so scrolled content never blocks tab clicks
            let mut idx = top_bar_hits_end;
            while idx < self.hits.len() {
                if self.hits[idx].rect.bottom <= top_h {
                    self.hits.remove(idx);
                } else {
                    if self.hits[idx].rect.top < top_h {
                        self.hits[idx].rect.top = top_h;
                    }
                    idx += 1;
                }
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
        b_surface_subtle: &ID2D1SolidColorBrush,
        b_control: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_hairline: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_err: &ID2D1SolidColorBrush,
    ) {
        let controls_h = 42.0;
        let canvas_box = D2D_RECT_F {
            left: body.left,
            top: body.top,
            right: body.right,
            bottom: (body.bottom - controls_h - 10.0).max(body.top + 140.0),
        };

        let cfg = self.state.config.read().clone();

        // Native segmented control for Tablet / Display
        let sw_x = canvas_box.left;
        let sw_y = canvas_box.top;
        let seg_r = D2D_RECT_F {
            left: sw_x,
            top: sw_y,
            right: sw_x + 122.0,
            bottom: sw_y + 26.0,
        };
        draw_round_fill(rt, seg_r, 6.0, b_control);
        draw_round_stroke(rt, seg_r, 6.0, b_hairline, 1.0);
        let segs = [
            (AreaView::Tablet, "Tablet", sw_x + 2.0, 58.0),
            (AreaView::Display, "Display", sw_x + 62.0, 58.0),
        ];
        for (v, lbl, sx, sw) in segs {
            let sr = D2D_RECT_F {
                left: sx,
                top: sw_y + 2.0,
                right: sx + sw,
                bottom: sw_y + 24.0,
            };
            let is_act = self.area_view == v;
            let hov = pt_in_rect(self.mouse_x, self.mouse_y, sr);
            if is_act {
                draw_round_fill(rt, sr, 4.5, b_hover);
                draw_round_stroke(rt, sr, 4.5, b_border, 1.0);
            } else if hov {
                draw_round_fill(rt, sr, 4.5, b_hover);
            }
            let fmt = if is_act {
                &self.fmt_body_semi_center
            } else {
                &self.fmt_body_center
            };
            draw_text(rt, lbl, fmt, sr, if is_act || hov { b_text } else { b_sec });
            self.hits.push(HitRect {
                rect: sr,
                action: HitAction::SwitchAreaView(v),
            });
        }

        if self.area_view == AreaView::Tablet && !self.state.is_connected.load(Ordering::Acquire) {
            self.editing_field = None;
            self.editing_text.clear();
            self.naming_preset = false;
            self.preset_name_text.clear();
            self.drag_mode = AreaDragMode::None;
            self.snap_guide_x = None;
            self.snap_guide_y = None;
            self.pending_menu = None;
            if matches!(self.active_slider, ActiveSlider::NumericScrub { .. }) {
                self.active_slider = ActiveSlider::None;
            }
            draw_text(
                rt,
                "No tablet detected",
                &self.fmt_body_semi_center,
                D2D_RECT_F {
                    left: body.left,
                    top: body.top + 56.0,
                    right: body.right,
                    bottom: body.bottom,
                },
                b_sec,
            );
            return;
        }

        let lock_r = D2D_RECT_F {
            left: sw_x + 130.0,
            top: sw_y,
            right: sw_x + 156.0,
            bottom: sw_y + 26.0,
        };
        let lock_hov = pt_in_rect(self.mouse_x, self.mouse_y, lock_r);
        if lock_hov {
            draw_round_fill(rt, lock_r, 6.0, b_hover);
        }
        draw_round_stroke(
            rt,
            lock_r,
            6.0,
            if cfg.area_locked { b_accent } else { b_border },
            1.0,
        );
        draw_lock_icon(
            rt,
            &self.d2d_factory,
            (lock_r.left + lock_r.right) * 0.5,
            (lock_r.top + lock_r.bottom) * 0.5 - 0.5,
            cfg.area_locked,
            if lock_hov || cfg.area_locked { b_text } else { b_sec },
        );
        self.hits.push(HitRect {
            rect: lock_r,
            action: HitAction::ToggleAreaLock,
        });

        let more_r = D2D_RECT_F {
            left: lock_r.right + 6.0,
            top: sw_y,
            right: lock_r.right + 32.0,
            bottom: sw_y + 26.0,
        };
        let more_hov = pt_in_rect(self.mouse_x, self.mouse_y, more_r);
        if more_hov {
            draw_round_fill(rt, more_r, 6.0, b_hover);
        }
        draw_round_stroke(rt, more_r, 6.0, b_border, 1.0);
        draw_more_icon(
            rt,
            (more_r.left + more_r.right) * 0.5,
            (more_r.top + more_r.bottom) * 0.5,
            if more_hov { b_text } else { b_sec },
        );
        self.hits.push(HitRect {
            rect: more_r,
            action: HitAction::OpenAreaMenu,
        });

        let mut tooltip: Option<(&'static str, D2D_RECT_F)> = if lock_hov {
            Some((
                if cfg.area_locked {
                    "Unlock area"
                } else {
                    "Lock area"
                },
                lock_r,
            ))
        } else if more_hov {
            Some(("More area options", more_r))
        } else {
            None
        };

        let pad_top = 34.0;
        let pad_side = 16.0;
        let pad_bot = 10.0;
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
                origin_x: 0.0,
                origin_y: 0.0,
                scale,
            });

            let flipped = cfg.flip_tablet_preview;

            // Sharp 90-degree physical digitizer surface + subtle crosshairs + cable side indicator
            unsafe {
                rt.FillRectangle(&tablet_rect, b_surface_subtle);
                let snapped_tab = D2D_RECT_F {
                    left: tablet_rect.left.round() + 0.5,
                    top: tablet_rect.top.round() + 0.5,
                    right: tablet_rect.right.round() - 0.5,
                    bottom: tablet_rect.bottom.round() - 0.5,
                };
                rt.DrawRectangle(&snapped_tab, b_border, 1.0, None);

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
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: ox,
                                    top: oy,
                                    right: sl,
                                    bottom: oy + draw_h,
                                },
                                &b_bad,
                            );
                        }
                        if mr > 0.0 {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: sr,
                                    top: oy,
                                    right: ox + draw_w,
                                    bottom: oy + draw_h,
                                },
                                &b_bad,
                            );
                        }
                        if mt > 0.0 {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: sl,
                                    top: oy,
                                    right: sr,
                                    bottom: st,
                                },
                                &b_bad,
                            );
                        }
                        if mb > 0.0 {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: sl,
                                    top: sb,
                                    right: sr,
                                    bottom: oy + draw_h,
                                },
                                &b_bad,
                            );
                        }
                    }
                    rt.DrawRectangle(
                        &D2D_RECT_F {
                            left: sl,
                            top: st,
                            right: sr,
                            bottom: sb,
                        },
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

                if cfg.grid_snap {
                    let (step_x, step_y) =
                        tablet_grid_steps_mm(tw_mm, cfg.tablet_area.width, cfg.tablet_area.height);
                    let cx_mm = tw_mm * 0.5;
                    let cy_mm = th_mm * 0.5;
                    let mut k = 1i32;
                    loop {
                        let off = k as f32 * step_x;
                        let x_hi = cx_mm + off;
                        let x_lo = cx_mm - off;
                        if x_hi >= tw_mm - 0.25 && x_lo <= 0.25 {
                            break;
                        }
                        if x_hi < tw_mm - 0.25 {
                            let gx = ox + x_hi * scale;
                            rt.DrawLine(
                                D2D_POINT_2F { x: gx, y: oy },
                                D2D_POINT_2F {
                                    x: gx,
                                    y: oy + draw_h,
                                },
                                b_hairline,
                                1.0,
                                None,
                            );
                        }
                        if x_lo > 0.25 {
                            let gx = ox + x_lo * scale;
                            rt.DrawLine(
                                D2D_POINT_2F { x: gx, y: oy },
                                D2D_POINT_2F {
                                    x: gx,
                                    y: oy + draw_h,
                                },
                                b_hairline,
                                1.0,
                                None,
                            );
                        }
                        k += 1;
                    }
                    let mut k = 1i32;
                    loop {
                        let off = k as f32 * step_y;
                        let y_hi = cy_mm + off;
                        let y_lo = cy_mm - off;
                        if y_hi >= th_mm - 0.25 && y_lo <= 0.25 {
                            break;
                        }
                        if y_hi < th_mm - 0.25 {
                            let gy = oy + y_hi * scale;
                            rt.DrawLine(
                                D2D_POINT_2F { x: ox, y: gy },
                                D2D_POINT_2F {
                                    x: ox + draw_w,
                                    y: gy,
                                },
                                b_hairline,
                                1.0,
                                None,
                            );
                        }
                        if y_lo > 0.25 {
                            let gy = oy + y_lo * scale;
                            rt.DrawLine(
                                D2D_POINT_2F { x: ox, y: gy },
                                D2D_POINT_2F {
                                    x: ox + draw_w,
                                    y: gy,
                                },
                                b_hairline,
                                1.0,
                                None,
                            );
                        }
                        k += 1;
                    }
                }

                let center_brush = if cfg.grid_snap { b_border } else { b_hairline };
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: ox + draw_w * 0.5,
                        y: oy,
                    },
                    D2D_POINT_2F {
                        x: ox + draw_w * 0.5,
                        y: oy + draw_h,
                    },
                    center_brush,
                    1.0,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: ox,
                        y: oy + draw_h * 0.5,
                    },
                    D2D_POINT_2F {
                        x: ox + draw_w,
                        y: oy + draw_h * 0.5,
                    },
                    center_brush,
                    1.0,
                    None,
                );
            }

            // Active tablet area (with optional 180° visual preview flip)
            let vis_x_mm = if flipped {
                tw_mm - cfg.tablet_area.x
            } else {
                cfg.tablet_area.x
            };
            let vis_y_mm = if flipped {
                th_mm - cfg.tablet_area.y
            } else {
                cfg.tablet_area.y
            };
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
                rt.DrawRectangle(&area_r, b_accent, 1.5, None);

                // Aspect ratio centered subtly inside the area
                if cfg.show_aspect_ratio {
                    let ar_lbl = format_aspect_ratio(cfg.tablet_area.width, cfg.tablet_area.height);
                    draw_text(rt, &ar_lbl, &self.fmt_small_center, area_r, b_sec);
                }

                // Width centered outside the top edge along the X axis
                if cfg.show_area_dimensions {
                    let w_lbl = format!(
                        "{} mm",
                        format_num(cfg.tablet_area.width, cfg.round_display_values)
                    );
                    let w_rect = D2D_RECT_F {
                        left: cx - 80.0,
                        top: area_r.top - 17.0,
                        right: cx + 80.0,
                        bottom: area_r.top - 2.0,
                    };
                    draw_text(rt, &w_lbl, &self.fmt_mono_center, w_rect, b_sec);

                    // Height centered outside the left edge rotated -90° along the Y axis
                    let h_lbl = format!(
                        "{} mm",
                        format_num(cfg.tablet_area.height, cfg.round_display_values)
                    );
                    let h_anchor_x = area_r.left - 9.0;
                    let h_rot = Matrix3x2::rotation(-90.0, h_anchor_x, cy) * rot_mat;
                    rt.SetTransform(&h_rot);
                    let h_rect = D2D_RECT_F {
                        left: h_anchor_x - 80.0,
                        top: cy - 8.0,
                        right: h_anchor_x + 80.0,
                        bottom: cy + 8.0,
                    };
                    draw_text(rt, &h_lbl, &self.fmt_mono_center, h_rect, b_sec);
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

            let mirror_lbl = if cfg.mirror_x && cfg.mirror_y {
                "Flipped 180°   "
            } else {
                ""
            };
            let dim_hint = format!("{mirror_lbl}{:.0} × {:.0} mm", tw_mm, th_mm);
            let dim_r = D2D_RECT_F {
                left: canvas_box.right
                    - if mirror_lbl.is_empty() { 104.0 } else { 220.0 },
                top: sw_y,
                right: canvas_box.right,
                bottom: sw_y + 22.0,
            };
            draw_text(rt, &dim_hint, &self.fmt_mono_right, dim_r, b_hint);
        } else {
            // Display mapping canvas: shows all monitors (or only the main monitor when hidden)
            let vd = crate::input::get_virtual_desktop();
            let all_mons = self.state.monitors.read().clone();
            let main_idx = resolve_main_monitor_index(&cfg, &all_mons, vd);
            let main_mon = all_mons.get(main_idx).cloned();

            let (view_w, view_h, origin_x, origin_y, vis_mons) = if cfg.hide_non_main_monitors {
                    if let Some(m) = main_mon {
                        (
                            m.width.max(1) as f32,
                            m.height.max(1) as f32,
                            (m.left - vd.left) as f32,
                            (m.top - vd.top) as f32,
                            vec![m],
                        )
                    } else {
                    (
                        vd.width.max(1) as f32,
                        vd.height.max(1) as f32,
                        0.0,
                        0.0,
                        all_mons,
                    )
                    }
                } else {
                (
                    vd.width.max(1) as f32,
                    vd.height.max(1) as f32,
                    0.0,
                    0.0,
                    all_mons,
                )
                };

            let scale = (avail_w / view_w).min(avail_h / view_h);
            let draw_w = view_w * scale;
            let draw_h = view_h * scale;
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
                tablet_w_mm: view_w,
                tablet_h_mm: view_h,
                origin_x,
                origin_y,
                scale,
            });

            // Draw each visible physical monitor
            for m in &vis_mons {
                let mx = ox + ((m.left - vd.left) as f32 - origin_x) * scale;
                let my = oy + ((m.top - vd.top) as f32 - origin_y) * scale;
                let mw = m.width as f32 * scale;
                let mh = m.height as f32 * scale;
                let mr = D2D_RECT_F {
                    left: mx,
                    top: my,
                    right: mx + mw,
                    bottom: my + mh,
                };
                unsafe {
                    rt.FillRectangle(&mr, b_surface_subtle);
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
                            D2D_POINT_2F {
                                x: pcx - 5.0,
                                y: pcy,
                            },
                            D2D_POINT_2F {
                                x: pcx + 5.0,
                                y: pcy,
                            },
                            b_sec,
                            1.0,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: pcx,
                                y: pcy - 5.0,
                            },
                            D2D_POINT_2F {
                                x: pcx,
                                y: pcy + 5.0,
                            },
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
            let cx = ox + (cfg.display_area.x - origin_x) * scale;
            let cy = oy + (cfg.display_area.y - origin_y) * scale;
            let aw = cfg.display_area.width * scale;
            let ah = cfg.display_area.height * scale;
            let area_r = D2D_RECT_F {
                left: cx - aw * 0.5,
                top: cy - ah * 0.5,
                right: cx + aw * 0.5,
                bottom: cy + ah * 0.5,
            };
            unsafe {
                rt.DrawRectangle(&area_r, b_accent, 1.5, None);

                if cfg.show_aspect_ratio {
                    let ar_lbl =
                        format_aspect_ratio(cfg.display_area.width, cfg.display_area.height);
                    draw_text(rt, &ar_lbl, &self.fmt_small_center, area_r, b_sec);
                }

                if cfg.show_area_dimensions {
                    let w_lbl = format!(
                        "{} px",
                        format_num(cfg.display_area.width, cfg.round_display_values)
                    );
                    draw_text(
                        rt,
                        &w_lbl,
                        &self.fmt_mono_center,
                        D2D_RECT_F {
                            left: cx - 80.0,
                            top: area_r.top - 17.0,
                            right: cx + 80.0,
                            bottom: area_r.top - 2.0,
                        },
                        b_sec,
                    );

                    let h_lbl = format!(
                        "{} px",
                        format_num(cfg.display_area.height, cfg.round_display_values)
                    );
                    let h_anchor_x = area_r.left - 9.0;
                    rt.SetTransform(&Matrix3x2::rotation(-90.0, h_anchor_x, cy));
                    draw_text(
                        rt,
                        &h_lbl,
                        &self.fmt_mono_center,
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

            let dim_hint = format!("{:.0} × {:.0} px", view_w, view_h);
            let dim_r = D2D_RECT_F {
                left: canvas_box.right - 110.0,
                top: sw_y,
                right: canvas_box.right,
                bottom: sw_y + 22.0,
            };
            draw_text(rt, &dim_hint, &self.fmt_mono_right, dim_r, b_hint);
        }

        // Center alignment guides while dragging and snapped
        if self.drag_mode == AreaDragMode::Move {
            if let Some(g) = self.canvas_geom {
                unsafe {
                    if let Some(gx) = self.snap_guide_x {
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: gx,
                                y: g.tablet_rect.top,
                            },
                            D2D_POINT_2F {
                                x: gx,
                                y: g.tablet_rect.bottom,
                            },
                            b_accent,
                            1.0,
                            None,
                        );
                    }
                    if let Some(gy) = self.snap_guide_y {
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: g.tablet_rect.left,
                                y: gy,
                            },
                            D2D_POINT_2F {
                                x: g.tablet_rect.right,
                                y: gy,
                            },
                            b_accent,
                            1.0,
                            None,
                        );
                    }
                }
            }
        }

        // Bottom controls strip (clean single row: W H X Y ↻ | + presets)
        let ctrl_top = canvas_box.bottom + 8.0;
        unsafe {
            rt.DrawLine(
                D2D_POINT_2F {
                    x: body.left,
                    y: ctrl_top,
                },
                D2D_POINT_2F {
                    x: body.right,
                    y: ctrl_top,
                },
                b_hairline,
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

        let row_top = ctrl_top + 12.0;
        let row_bot = row_top + 28.0;
        let row_h = 28.0;
        let mut fx = body.left;
        let max_px = body.right;

        let scrubbing_field = match self.active_slider {
            ActiveSlider::NumericScrub { field, .. } => Some(field),
            _ => None,
        };
        let is_dragging = !matches!(self.active_slider, ActiveSlider::None)
            || self.drag_mode != AreaDragMode::None;

        for (field, label, val) in &fields {
            let is_editing = self.editing_field == Some(*field);
            let is_scrubbing = scrubbing_field == Some(*field);
            let txt = if is_editing {
                format!("{}|", self.editing_text)
            } else {
                format_num(*val, cfg.round_display_values)
            };

            // Tightly fit each box to its label + value text, expanding only when digits need it
            let label_w = 14.0;
            let text_w = (txt.chars().count() as f32 * 6.8).max(20.0);
            let fw = (8.0 + label_w + 6.0 + text_w + 8.0).clamp(54.0, 96.0);

            let box_r = D2D_RECT_F {
                left: fx,
                top: row_top,
                right: fx + fw,
                bottom: row_bot,
            };
            let hovered =
                !cfg.area_locked && !is_dragging && pt_in_rect(self.mouse_x, self.mouse_y, box_r);
            draw_round_fill(rt, box_r, 6.0, b_surface_subtle);
            draw_round_stroke(
                rt,
                box_r,
                6.0,
                if cfg.area_locked {
                    b_hairline
                } else if is_editing || is_scrubbing {
                    b_accent
                } else if hovered {
                    b_sec
                } else {
                    b_border
                },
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
            draw_text_tabular(
                rt,
                &self.dwrite_factory,
                self.tnum_typography.as_ref(),
                &txt,
                &self.fmt_mono_right,
                D2D_RECT_F {
                    left: box_r.left + 8.0 + label_w + 4.0,
                    top: box_r.top,
                    right: box_r.right - 8.0,
                    bottom: box_r.bottom,
                },
                if cfg.area_locked { b_hint } else { b_text },
            );
            self.hits.push(HitRect {
                rect: box_r,
                action: HitAction::FocusNumeric(*field),
            });
            if cfg.area_locked && pt_in_rect(self.mouse_x, self.mouse_y, box_r) {
                tooltip = Some(("Area locked", box_r));
            }
            fx += fw + 6.0;
        }

        if self.area_view == AreaView::Tablet {
            let area_flipped = cfg.mirror_x && cfg.mirror_y;
            let btn_r = D2D_RECT_F {
                left: fx,
                top: row_top,
                right: fx + row_h,
                bottom: row_bot,
            };
            let hovered = !is_dragging && pt_in_rect(self.mouse_x, self.mouse_y, btn_r);
            draw_round_fill(
                rt,
                btn_r,
                6.0,
                if area_flipped || hovered {
                    b_hover
                } else {
                    b_surface_subtle
                },
            );
            draw_round_stroke(
                rt,
                btn_r,
                6.0,
                if area_flipped {
                    b_accent
                } else if hovered {
                    b_sec
                } else {
                    b_border
                },
                1.0,
            );
            let icon_brush = if area_flipped {
                b_accent
            } else if hovered {
                b_text
            } else {
                b_sec
            };
            draw_mirror_icon(
                rt,
                &self.d2d_factory,
                (btn_r.left + btn_r.right) * 0.5,
                (btn_r.top + btn_r.bottom) * 0.5,
                icon_brush,
            );
            self.hits.push(HitRect {
                rect: btn_r,
                action: HitAction::ToggleFlipArea,
            });
            if hovered {
                tooltip = Some((
                    if area_flipped {
                        "Flip 180° (on)"
                    } else {
                        "Flip 180°"
                    },
                    btn_r,
                ));
            }
        }

        // Preset control (right aligned, compact)
        if self.naming_preset {
            let save_w = 48.0;
            let gap = 6.0;
            let input_w = 150.0;
            let start_x = max_px - (input_w + gap + save_w);
            let in_r = D2D_RECT_F {
                left: start_x,
                top: row_top,
                right: start_x + input_w,
                bottom: row_bot,
            };
            draw_round_fill(rt, in_r, 6.0, b_hover);
            draw_round_stroke(rt, in_r, 6.0, b_accent, 1.0);
            let txt = if self.preset_name_text.is_empty() {
                "Preset name...|".to_string()
            } else {
                format!("{}|", self.preset_name_text)
            };
            draw_text(
                rt,
                &txt,
                &self.fmt_small,
                D2D_RECT_F {
                    left: in_r.left + 8.0,
                    top: in_r.top,
                    right: in_r.right - 8.0,
                    bottom: in_r.bottom,
                },
                if self.preset_name_text.is_empty() {
                    b_hint
                } else {
                    b_text
                },
            );
            self.hits.push(HitRect {
                rect: in_r,
                action: HitAction::PresetNameInput,
            });
            let _ = self.draw_pill_button(
                rt,
                in_r.right + gap,
                row_top,
                save_w,
                row_h,
                "Save",
                false,
                HitAction::CommitPresetSave,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        } else {
            let main_rot = self.main_monitor_orientation();
            let active_idx = active_preset_index(&cfg, main_rot);
            let label = match active_idx {
                Some(idx) => cfg
                    .presets
                    .get(idx)
                    .map(|p| ellipsize_preset_name(&p.name, 14))
                    .unwrap_or_else(|| "Presets".to_string()),
                None => "Presets".to_string(),
            };
            let preset_btn_w = (label.chars().count() as f32 * 6.8 + 20.0).clamp(64.0, 124.0);
            let preset_btn_r = D2D_RECT_F {
                left: max_px - preset_btn_w,
                top: row_top,
                right: max_px,
                bottom: row_bot,
            };
            let _ = self.draw_pill_button(
                rt,
                preset_btn_r.left,
                row_top,
                preset_btn_w,
                row_h,
                &label,
                self.preset_menu_open,
                HitAction::OpenPresetMenu,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );

            if self.preset_menu_open {
                let pop_w = 216.0;
                let pad = 6.0;
                let item_h = 28.0;
                let max_preset_rows = 8usize;
                let shown_presets = cfg.presets.len().min(max_preset_rows);
                let preset_rows = shown_presets.max(1);
                let footer_rows = if active_idx.is_some() { 2 } else { 1 };
                let total_h =
                    pad * 2.0 + (preset_rows + footer_rows) as f32 * item_h + 9.0;
                let pop_bottom = preset_btn_r.top - 6.0;
                let pop_top = (pop_bottom - total_h).max(body.top + 4.0);
                let pop_r = D2D_RECT_F {
                    left: (preset_btn_r.right - pop_w).max(body.left),
                    top: pop_top,
                    right: preset_btn_r.right,
                    bottom: pop_bottom,
                };
                draw_round_fill(rt, pop_r, 8.0, b_surface);
                draw_round_stroke(rt, pop_r, 8.0, b_border, 1.0);
                self.hits.push(HitRect {
                    rect: pop_r,
                    action: HitAction::PresetPopoverBg,
                });

                let mut py = pop_r.top + pad;
                if cfg.presets.is_empty() {
                    draw_text(
                        rt,
                        "No saved presets",
                        &self.fmt_small_center,
                        D2D_RECT_F {
                            left: pop_r.left + pad,
                            top: py,
                            right: pop_r.right - pad,
                            bottom: py + item_h,
                        },
                        b_hint,
                    );
                    py += item_h;
                } else {
                    for (idx, preset) in cfg.presets.iter().take(shown_presets).enumerate() {
                        let row_r = D2D_RECT_F {
                            left: pop_r.left + pad,
                            top: py,
                            right: pop_r.right - pad,
                            bottom: py + item_h,
                        };
                        let del_r = D2D_RECT_F {
                            left: row_r.right - 25.0,
                            top: py + 3.0,
                            right: row_r.right - 3.0,
                            bottom: py + item_h - 3.0,
                        };
                        let del_hov = pt_in_rect(self.mouse_x, self.mouse_y, del_r);
                        let row_hov = !del_hov && pt_in_rect(self.mouse_x, self.mouse_y, row_r);
                        let is_act = Some(idx) == active_idx;
                        if row_hov {
                            draw_round_fill(rt, row_r, 5.0, b_hover);
                        }
                        if is_act {
                            unsafe {
                                rt.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F {
                                            x: row_r.left + 10.0,
                                            y: py + item_h * 0.5,
                                        },
                                        radiusX: 2.5,
                                        radiusY: 2.5,
                                    },
                                    b_accent,
                                );
                            }
                        }
                        let name_lbl = ellipsize_preset_name(&preset.name, 20);
                        draw_text(
                            rt,
                            &name_lbl,
                            &self.fmt_small,
                            D2D_RECT_F {
                                left: row_r.left + 20.0,
                                top: row_r.top,
                                right: del_r.left - 4.0,
                                bottom: row_r.bottom,
                            },
                            if is_act || row_hov { b_text } else { b_sec },
                        );
                        self.hits.push(HitRect {
                            rect: row_r,
                            action: HitAction::LoadPreset(idx),
                        });
                        if del_hov {
                            draw_round_fill(rt, del_r, 4.0, b_hover);
                        }
                        draw_close_icon(
                            rt,
                            (del_r.left + del_r.right) * 0.5,
                            (del_r.top + del_r.bottom) * 0.5,
                            if del_hov { b_err } else { b_hint },
                        );
                        self.hits.push(HitRect {
                            rect: del_r,
                            action: HitAction::DeletePreset(idx),
                        });
                        py += item_h;
                    }
                }

                // Divider
                unsafe {
                    rt.DrawLine(
                        D2D_POINT_2F {
                            x: pop_r.left + pad + 4.0,
                            y: py + 4.5,
                        },
                        D2D_POINT_2F {
                            x: pop_r.right - pad - 4.0,
                            y: py + 4.5,
                        },
                        b_hairline,
                        1.0,
                        None,
                    );
                }
                py += 9.0;

                // Save current as preset
                let save_r = D2D_RECT_F {
                    left: pop_r.left + pad,
                    top: py,
                    right: pop_r.right - pad,
                    bottom: py + item_h,
                };
                let save_hov = pt_in_rect(self.mouse_x, self.mouse_y, save_r);
                if save_hov {
                    draw_round_fill(rt, save_r, 5.0, b_hover);
                }
                let save_brush = if save_hov { b_text } else { b_sec };
                draw_plus_icon(rt, save_r.left + 12.0, py + item_h * 0.5, save_brush);
                draw_text(
                    rt,
                    "Save current as preset",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: save_r.left + 22.0,
                        top: save_r.top,
                        right: save_r.right - 8.0,
                        bottom: save_r.bottom,
                    },
                    save_brush,
                );
                self.hits.push(HitRect {
                    rect: save_r,
                    action: HitAction::StartSavePreset,
                });
                py += item_h;

                // Overwrite active preset
                if let Some(idx) = active_idx {
                    if let Some(preset) = cfg.presets.get(idx) {
                        let ow_r = D2D_RECT_F {
                            left: pop_r.left + pad,
                            top: py,
                            right: pop_r.right - pad,
                            bottom: py + item_h,
                        };
                        let ow_hov = pt_in_rect(self.mouse_x, self.mouse_y, ow_r);
                        if ow_hov {
                            draw_round_fill(rt, ow_r, 5.0, b_hover);
                        }
                        let ow_lbl = format!(
                            "Overwrite \"{}\"",
                            ellipsize_preset_name(&preset.name, 14)
                        );
                        draw_text(
                            rt,
                            &ow_lbl,
                            &self.fmt_small,
                            D2D_RECT_F {
                                left: ow_r.left + 8.0,
                                top: ow_r.top,
                                right: ow_r.right - 8.0,
                                bottom: ow_r.bottom,
                            },
                            if ow_hov { b_text } else { b_sec },
                        );
                        self.hits.push(HitRect {
                            rect: ow_r,
                            action: HitAction::OverwritePreset(idx),
                        });
                    }
                }
            }
        }

        if self.tooltip_shown && !self.mouse_down {
            if let Some((text, anchor)) = tooltip {
                draw_tooltip(
                    rt,
                    text,
                    anchor,
                    body,
                    b_surface_subtle,
                    b_hairline,
                    b_sec,
                    &self.fmt_small_center,
                );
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
        b_hairline: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_err: &ID2D1SolidColorBrush,
    ) {
        // Header row: segmented Input | Plugins | Browse switcher on left, actions on right
        let seg_r = D2D_RECT_F {
            left: body.left,
            top: body.top,
            right: body.left + 194.0,
            bottom: body.top + 26.0,
        };
        draw_round_fill(rt, seg_r, 6.0, b_surface);
        draw_round_stroke(rt, seg_r, 6.0, b_border, 1.0);
        let psegs = [
            (PluginView::Input, "Input", body.left + 2.0, 56.0),
            (PluginView::Installed, "Plugins", body.left + 60.0, 66.0),
            (PluginView::Browse, "Browse", body.left + 128.0, 64.0),
        ];
        for (pv, lbl, sx, sw) in psegs {
            let sr = D2D_RECT_F {
                left: sx,
                top: body.top + 2.0,
                right: sx + sw,
                bottom: body.top + 24.0,
            };
            let is_act = self.plugin_view == pv;
            let hov = pt_in_rect(self.mouse_x, self.mouse_y, sr);
            if is_act {
                draw_round_fill(rt, sr, 4.5, b_hover);
                draw_round_stroke(rt, sr, 4.5, b_border, 1.0);
            } else if hov {
                draw_round_fill(rt, sr, 4.5, b_hover);
            }
            let fmt = if is_act {
                &self.fmt_body_semi_center
            } else {
                &self.fmt_body_center
            };
            draw_text(rt, lbl, fmt, sr, if is_act || hov { b_text } else { b_sec });
            self.hits.push(HitRect {
                rect: sr,
                action: HitAction::SwitchPluginView(pv),
            });
        }

        if self.plugin_view != PluginView::Input {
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
        }

        if self.plugin_view == PluginView::Browse {
            self.state
                .filter_preview_active
                .store(false, Ordering::Relaxed);
            self.render_plugins_browse(
                rt, body, b_surface, b_hover, b_border, b_hairline, b_text, b_sec, b_hint,
                b_accent, b_err,
            );
            return;
        }

        let cfg = self.state.config.read().clone();
        let ac = &cfg.anti_chatter;
        let cal_active = self.state.cal_active.load(Ordering::Relaxed);
        let cal_pct = self.state.cal_progress_pct.load(Ordering::Relaxed);
        let input_view = self.plugin_view == PluginView::Input;
        let installed_view = self.plugin_view == PluginView::Installed;
        self.state.filter_preview_active.store(
            input_view && ac.enabled && ac.show_preview,
            Ordering::Relaxed,
        );

        let list_clip = D2D_RECT_F {
            left: body.left,
            top: body.top + 34.0,
            right: body.right,
            bottom: body.bottom,
        };
        let content_hits_start = self.hits.len();

        // Clamp the active view's scroll offset to its actual content height
        let is_hidden = |id: &str| cfg.hidden_plugins.iter().any(|h| h == id);
        let ac_h = if is_hidden("builtin:anti_chatter") {
            0.0
        } else if !ac.enabled {
            40.0
        } else if ac.show_preview {
            210.0
        } else {
            130.0
        };
        let rs_h = if is_hidden("builtin:resampler") {
            0.0
        } else if !cfg.resampler.enabled {
            40.0
        } else {
            158.0
        };
        let rf_h = if is_hidden("builtin:radial_follow") {
            0.0
        } else if !cfg.radial_follow.enabled {
            40.0
        } else {
            128.0
        };
        let ov_h = if is_hidden("builtin:overlay") {
            0.0
        } else if !cfg.overlay.enabled {
            40.0
        } else {
            442.0
        };
        let ext_h: f32 = self
            .plugins_list
            .iter()
            .filter(|p| !is_hidden(&p.type_name))
            .map(|p| {
                let en = cfg
                    .plugins
                    .iter()
                    .find(|s| s.type_name == p.type_name)
                    .map(|s| s.enabled)
                    .unwrap_or(false);
                60.0 + if en {
                    p.properties.len() as f32 * 34.0
                } else {
                    0.0
                }
            })
            .sum();
        let hidden_input_count = [
            "builtin:anti_chatter",
            "builtin:resampler",
            "builtin:radial_follow",
            "builtin:overlay",
        ]
        .iter()
        .filter(|id| is_hidden(id))
        .count();
        let hidden_external_count = self
            .plugins_list
            .iter()
            .filter(|p| is_hidden(&p.type_name))
            .count();
        let hidden_count = if input_view {
            hidden_input_count
        } else {
            hidden_external_count
        };
        let hidden_h = if hidden_count == 0 {
            0.0
        } else {
            34.0 + if self.show_hidden_plugins {
                hidden_count as f32 * 50.0
            } else {
                0.0
            }
        };
        let input_card_h = if input_view {
            self.input_settings_card_height(&cfg) + 12.0
        } else {
            0.0
        };
        let error_h = if self.state.plugin_host.last_error().is_some() {
            24.0
        } else {
            0.0
        };
        let total_content_h = if input_view {
            8.0 + error_h + input_card_h + ac_h + rs_h + rf_h + ov_h + hidden_h
        } else {
            8.0 + error_h + ext_h + hidden_h
        };
        let view_h = (list_clip.bottom - list_clip.top).max(1.0);
        let max_scroll = (total_content_h - view_h).max(0.0);
        let scroll_y = if input_view {
            self.input_scroll_y = self.input_scroll_y.clamp(0.0, max_scroll);
            self.input_scroll_y
        } else {
            self.installed_scroll_y = self.installed_scroll_y.clamp(0.0, max_scroll);
            self.installed_scroll_y
        };

        let mut y = body.top + 38.0 - scroll_y;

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

        unsafe {
            rt.PushAxisAlignedClip(
                &list_clip,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        if input_view {
            self.render_input_settings_card(
                rt, body.left, body.right, y, b_surface, b_hover, b_border, b_text, b_sec, b_hint,
                b_accent,
            );
            y += self.input_settings_card_height(&cfg) + 6.0;
        }

        if input_view {
        // Anti-Chatter plugin card
        if !is_hidden("builtin:anti_chatter") {
        let ac_card_h = if !ac.enabled {
            34.0
        } else if ac.show_preview {
            204.0
        } else {
            124.0
        };
        let ac_card = D2D_RECT_F {
            left: list_clip.left,
            top: y,
            right: list_clip.right,
            bottom: y + ac_card_h,
        };
        if ac_card.bottom >= list_clip.top && ac_card.top <= list_clip.bottom {
            self.plugin_card_rects
                .push((ac_card, "builtin:anti_chatter".to_string()));
            draw_section_divider(rt, ac_card.left, ac_card.right, ac_card.top - 3.0, b_hairline);

            let tog_r = D2D_RECT_F {
                left: ac_card.left,
                top: ac_card.top + 8.0,
                right: ac_card.left + 32.0,
                bottom: ac_card.top + 26.0,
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
                    left: ac_card.left + 42.0,
                    top: ac_card.top + 5.0,
                    right: ac_card.left + 200.0,
                    bottom: ac_card.top + 29.0,
                },
                b_text,
            );

            if ac.enabled {
                let (still_ms, fast_ms) = estimate_delays_ms(ac.min_cutoff, ac.beta);

                // Row 1: Chatter filter slider + still delay
                let r1_y = ac_card.top + 34.0;
                draw_text(
                    rt,
                    "Chatter filter",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: ac_card.left + 42.0,
                        top: r1_y,
                        right: ac_card.left + 128.0,
                        bottom: r1_y + 22.0,
                    },
                    b_sec,
                );
                let tx = ac_card.left + 132.0;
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
                            action: HitAction::StartAcMinCutoffSlider {
                                track_x: tx,
                                track_w: tw,
                            },
                });
                draw_text(
                    rt,
                    &format!("{:.1} Hz  +{:.2} ms", ac.min_cutoff, still_ms),
                    &self.fmt_mono,
                    D2D_RECT_F {
                        left: tx + tw + 10.0,
                        top: r1_y,
                        right: ac_card.right - 12.0,
                        bottom: r1_y + 22.0,
                    },
                    b_sec,
                );

                // Row 2: Snap speed slider + fast jump delay
                let r2_y = ac_card.top + 60.0;
                draw_text(
                    rt,
                    "Snap speed",
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: ac_card.left + 42.0,
                        top: r2_y,
                        right: ac_card.left + 128.0,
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
                            action: HitAction::StartAcBetaSlider {
                                track_x: tx,
                                track_w: tw,
                            },
                });
                draw_text(
                    rt,
                    &format!("{:.2}  +{:.2} ms", ac.beta, fast_ms),
                    &self.fmt_mono,
                    D2D_RECT_F {
                        left: tx + tw + 10.0,
                        top: r2_y,
                        right: ac_card.right - 12.0,
                        bottom: r2_y + 22.0,
                    },
                    b_sec,
                );

                // Auto-Calibrate and Preview buttons
                let r3_y = ac_card.top + 88.0;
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
                        left: ac_card.left + 42.0,
                        top: ac_card.top + 120.0,
                        right: ac_card.right - 12.0,
                        bottom: ac_card.bottom - 8.0,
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
                                "Raw (grey) vs Filtered ({})   Chatter -{:.0}%",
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
        y += ac_card_h + 6.0;
        }

        // Temporal Resampler plugin card
        if !is_hidden("builtin:resampler") {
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

        let rs_card_h = if !rs.enabled { 34.0 } else { 152.0 };
        let rs_card = D2D_RECT_F {
            left: list_clip.left,
            top: y,
            right: list_clip.right,
            bottom: y + rs_card_h,
        };
        if rs_card.bottom >= list_clip.top && rs_card.top <= list_clip.bottom {
            self.plugin_card_rects
                .push((rs_card, "builtin:resampler".to_string()));
            draw_section_divider(rt, rs_card.left, rs_card.right, rs_card.top - 3.0, b_hairline);

            let tog_r = D2D_RECT_F {
                left: rs_card.left,
                top: rs_card.top + 8.0,
                right: rs_card.left + 32.0,
                bottom: rs_card.top + 26.0,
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
                    left: rs_card.left + 42.0,
                    top: rs_card.top + 5.0,
                    right: rs_card.left + 200.0,
                    bottom: rs_card.top + 29.0,
                },
                b_text,
            );
            if rs.enabled {
                let rs_sub = if rs_est.bypassed {
                    format!("Bypassed ({:.0}Hz >= {}Hz)", disp_in_hz, eff_target_hz)
                } else {
                    format!(
                        "+{:.2} ms ({:.0}Hz -> {}Hz)",
                        rs_est.total_ms, disp_in_hz, eff_target_hz
                    )
                };
                draw_text(
                    rt,
                    &rs_sub,
                    &self.fmt_mono,
                    D2D_RECT_F {
                        left: rs_card.left + 190.0,
                        top: rs_card.top + 5.0,
                        right: rs_card.right - 12.0,
                        bottom: rs_card.top + 29.0,
                    },
                    b_hint,
                );
            }

            if rs.enabled {
                // Row 1: Target Hz selector pills + base interpolation delay
                let r1_y = rs_card.top + 34.0;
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
                            format!(
                                "+{:.2} ms base ({:.2} ms/step)",
                                rs_est.base_ms, rs_est.frame_ms
                            )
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
                let r2_y = rs_card.top + 64.0;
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
                            &format!(
                                "{:.1} ms  (+{:.2} ms delay)",
                                rs.extra_buffer_ms, rs_est.buffer_ms
                            ),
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
                let r3_y = rs_card.top + 92.0;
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
                        "{:.0}%  (-{:.2} ms saved, +{:.2} ms net)",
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
                let r4_y = rs_card.top + 121.0;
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
        y += rs_card_h + 6.0;
        }

        // Radial Follow Smoothing plugin card
        if !is_hidden("builtin:radial_follow") {
            let rf = &cfg.radial_follow;
            let rf_card_h = if !rf.enabled { 34.0 } else { 122.0 };
            let rf_card = D2D_RECT_F {
                left: list_clip.left,
                top: y,
                right: list_clip.right,
                bottom: y + rf_card_h,
            };
            if rf_card.bottom >= list_clip.top && rf_card.top <= list_clip.bottom {
                self.plugin_card_rects
                    .push((rf_card, "builtin:radial_follow".to_string()));
                draw_section_divider(rt, rf_card.left, rf_card.right, rf_card.top - 3.0, b_hairline);

                let tog_r = D2D_RECT_F {
                    left: rf_card.left,
                    top: rf_card.top + 8.0,
                    right: rf_card.left + 32.0,
                    bottom: rf_card.top + 26.0,
                };
                draw_toggle(rt, tog_r, rf.enabled, b_border, b_accent, b_surface);
                self.hits.push(HitRect {
                    rect: tog_r,
                    action: HitAction::ToggleRadialFollow,
                });

                draw_text(
                    rt,
                    "Radial Follow",
                    &self.fmt_body,
                    D2D_RECT_F {
                        left: rf_card.left + 42.0,
                        top: rf_card.top + 5.0,
                        right: rf_card.left + 260.0,
                        bottom: rf_card.top + 29.0,
                    },
                    b_text,
                );
                let rf_ms = estimate_radial_follow_delay_ms(rf.smoothing);

                if rf.enabled {
                    let tx = rf_card.left + 116.0;
                    let tw = 190.0_f32.min((rf_card.right - 200.0 - tx).max(90.0));
                    let rows: [(u8, &str, f32, String); 3] = [
                        (
                            0,
                            "Inner radius",
                            (rf.inner_radius_mm / 5.0).clamp(0.0, 1.0),
                            format!("{:.2} mm  (+0.00 ms moving)", rf.inner_radius_mm),
                        ),
                        (
                            1,
                            "Outer radius",
                            ((rf.outer_radius_mm - 0.5) / 14.5).clamp(0.0, 1.0),
                            format!("{:.1} mm  (+0.00 ms snap)", rf.outer_radius_mm),
                        ),
                        (
                            2,
                            "Smoothing",
                            ((rf.smoothing - 0.05) / 0.95).clamp(0.0, 1.0),
                            format!("{:.2}  (+{:.2} ms ring)", rf.smoothing, rf_ms),
                        ),
                    ];
                    for (idx, (kind, lbl, frac, val_txt)) in rows.into_iter().enumerate() {
                        let ry = rf_card.top + 34.0 + idx as f32 * 28.0;
                        draw_text(
                            rt,
                            lbl,
                            &self.fmt_small,
                            D2D_RECT_F {
                                left: rf_card.left + 16.0,
                                top: ry,
                                right: rf_card.left + 112.0,
                                bottom: ry + 22.0,
                            },
                            b_sec,
                        );
                        let tr = D2D_RECT_F {
                            left: tx,
                            top: ry + 3.0,
                            right: tx + tw,
                            bottom: ry + 19.0,
                        };
                        draw_slider(rt, tr, frac, b_border, b_accent);
                        self.hits.push(HitRect {
                            rect: tr,
                            action: HitAction::StartRfSlider {
                                kind,
                                track_x: tx,
                                track_w: tw,
                            },
                        });
                        draw_text(
                            rt,
                            &val_txt,
                            &self.fmt_small,
                            D2D_RECT_F {
                                left: tx + tw + 10.0,
                                top: ry,
                                right: rf_card.right - 12.0,
                                bottom: ry + 22.0,
                            },
                            b_sec,
                        );
                    }
                }
            }
            y += rf_card_h + 10.0;
        }

        // Built-in OBS Tablet Overlay card
        if !is_hidden("builtin:overlay") {
            let ov = &cfg.overlay;
            let ov_card_h = if !ov.enabled { 34.0 } else { 436.0 };
            let ov_card = D2D_RECT_F {
                left: list_clip.left,
                top: y,
                right: list_clip.right,
                bottom: y + ov_card_h,
            };
            if ov_card.bottom >= list_clip.top && ov_card.top <= list_clip.bottom {
                self.plugin_card_rects
                    .push((ov_card, "builtin:overlay".to_string()));
                draw_section_divider(rt, ov_card.left, ov_card.right, ov_card.top - 3.0, b_hairline);

                let tog_r = D2D_RECT_F {
                    left: ov_card.left,
                    top: ov_card.top + 8.0,
                    right: ov_card.left + 32.0,
                    bottom: ov_card.top + 26.0,
                };
                draw_toggle(rt, tog_r, ov.enabled, b_border, b_accent, b_surface);
                self.hits.push(HitRect {
                    rect: tog_r,
                    action: HitAction::ToggleNativeOverlay,
                });

                draw_text(
                    rt,
                    "Tablet Overlay",
                    &self.fmt_body,
                    D2D_RECT_F {
                        left: ov_card.left + 42.0,
                        top: ov_card.top + 5.0,
                        right: ov_card.left + 220.0,
                        bottom: ov_card.top + 29.0,
                    },
                    b_text,
                );

                let (src_w, src_h) = if ov.active_area_only {
                        (
                            cfg.tablet_area.width.max(1.0),
                            cfg.tablet_area.height.max(1.0),
                        )
                } else {
                    self.tablet_dims_mm()
                };
                let obs_w = 360u32;
                let obs_h = ((obs_w as f32) / (src_w / src_h).max(0.1)).round().max(1.0) as u32;
                if ov.enabled {
                    let ov_sub = format!(
                        "http://localhost:{}/   OBS {}×{} px",
                        ov.port, obs_w, obs_h
                    );
                    draw_text(
                        rt,
                        &ov_sub,
                        &self.fmt_mono,
                        D2D_RECT_F {
                            left: ov_card.left + 42.0,
                            top: ov_card.top + 26.0,
                            right: ov_card.right - 168.0,
                            bottom: ov_card.top + 44.0,
                        },
                        b_hint,
                    );
                }

                if ov.enabled {
                    let copied = self
                        .overlay_copied_at
                        .map(|t| t.elapsed().as_secs_f32() < 1.5)
                        .unwrap_or(false);
                    let _ = self.draw_pill_button(
                        rt,
                        ov_card.right - 92.0,
                        ov_card.top + 11.0,
                        80.0,
                        24.0,
                        if copied { "Copied" } else { "Copy URL" },
                        copied,
                        HitAction::CopyOverlayUrl,
                        b_hover,
                        b_border,
                        b_accent,
                        b_text,
                        b_sec,
                    );

                    // Live visual preview stage showing exact bg, border, corners, trail, and cursor
                    let pv_stage = D2D_RECT_F {
                        left: ov_card.left + 16.0,
                        top: ov_card.top + 48.0,
                        right: ov_card.right - 16.0,
                        bottom: ov_card.top + 158.0,
                    };
                        let pv_bg_col = D2D1_COLOR_F {
                            r: 0.03,
                            g: 0.03,
                            b: 0.035,
                            a: 1.0,
                        };
                    unsafe {
                        if let Ok(b_pv_bg) = rt.CreateSolidColorBrush(&pv_bg_col, None) {
                            draw_round_fill(rt, pv_stage, 6.0, &b_pv_bg);
                        }
                    }
                    draw_round_stroke(rt, pv_stage, 6.0, b_border, 1.0);

                    // Fit overlay rectangle to active area / tablet aspect ratio inside preview stage
                    let pv_avail_w = (pv_stage.right - pv_stage.left - 24.0).max(40.0);
                    let pv_avail_h = (pv_stage.bottom - pv_stage.top - 18.0).max(30.0);
                    let pv_aspect = (src_w / src_h).clamp(0.4, 3.0);
                    let (box_w, box_h) = if pv_avail_w / pv_avail_h > pv_aspect {
                        (pv_avail_h * pv_aspect, pv_avail_h)
                    } else {
                        (pv_avail_w, pv_avail_w / pv_aspect)
                    };
                    let bx = (pv_stage.left + pv_stage.right - box_w) * 0.5;
                    let by = (pv_stage.top + pv_stage.bottom - box_h) * 0.5;
                    let ov_r = D2D_RECT_F {
                        left: bx,
                        top: by,
                        right: bx + box_w,
                        bottom: by + box_h,
                    };
                    let corner_rad = if ov.corners_rounded {
                        (box_w.min(box_h) * 0.09).clamp(3.0, 10.0)
                    } else {
                        0.0
                    };

                    // Subtle checkerboard behind overlay box so background opacity is clearly visible
                    unsafe {
                            let chk_col = D2D1_COLOR_F {
                                r: 0.14,
                                g: 0.14,
                                b: 0.16,
                                a: 1.0,
                            };
                        if let Ok(b_chk) = rt.CreateSolidColorBrush(&chk_col, None) {
                            let cell = 8.0f32;
                            let cols = (box_w / cell).ceil() as i32;
                            let rows = (box_h / cell).ceil() as i32;
                            for r_i in 0..rows {
                                for c_i in 0..cols {
                                    if (r_i + c_i) % 2 == 0 {
                                        let cr = D2D_RECT_F {
                                            left: (bx + c_i as f32 * cell).min(ov_r.right),
                                            top: (by + r_i as f32 * cell).min(ov_r.bottom),
                                                right: (bx + (c_i + 1) as f32 * cell)
                                                    .min(ov_r.right),
                                                bottom: (by + (r_i + 1) as f32 * cell)
                                                    .min(ov_r.bottom),
                                        };
                                        rt.FillRectangle(&cr, &b_chk);
                                    }
                                }
                            }
                        }

                        // Overlay background fill
                            let (bgr, bgg, bgb) =
                                parse_hex_rgb(&ov.bg_color).unwrap_or((0x4d, 0x4d, 0x4d));
                        let bg_c = D2D1_COLOR_F {
                            r: bgr as f32 / 255.0,
                            g: bgg as f32 / 255.0,
                            b: bgb as f32 / 255.0,
                            a: ov.bg_opacity as f32 / 255.0,
                        };
                        if let Ok(b_ov_bg) = rt.CreateSolidColorBrush(&bg_c, None) {
                            if corner_rad > 0.5 {
                                draw_round_fill(rt, ov_r, corner_rad, &b_ov_bg);
                            } else {
                                rt.FillRectangle(&ov_r, &b_ov_bg);
                            }
                        }

                        // Overlay border stroke
                        if ov.border_width > 0.05 && ov.border_opacity > 0 {
                                let (brr, brg, brb) =
                                    parse_hex_rgb(&ov.border_color).unwrap_or((255, 255, 255));
                            let br_c = D2D1_COLOR_F {
                                r: brr as f32 / 255.0,
                                g: brg as f32 / 255.0,
                                b: brb as f32 / 255.0,
                                a: ov.border_opacity as f32 / 255.0,
                            };
                            if let Ok(b_ov_br) = rt.CreateSolidColorBrush(&br_c, None) {
                                let sw = ov.border_width.clamp(0.5, 8.0);
                                if corner_rad > 0.5 {
                                    draw_round_stroke(rt, ov_r, corner_rad, &b_ov_br, sw);
                                } else {
                                    rt.DrawRectangle(&ov_r, &b_ov_br, sw, None);
                                }
                            }
                        }

                        // Demo trail stroke (scales with trail_length_ms, trail_width, Raw vs Smooth)
                        let steps = if ov.trail_smooth { 24usize } else { 9usize };
                        let mut stroke_pts: Vec<(f32, f32)> = Vec::with_capacity(steps);
                        for i in 0..steps {
                            let t = i as f32 / (steps - 1) as f32;
                            let nx = 0.14 + 0.72 * t;
                            let ny = 0.50 + 0.28 * (t * std::f32::consts::TAU - 0.6).sin();
                            stroke_pts.push((bx + nx * box_w, by + ny * box_h));
                        }
                        if ov.trail_length_ms > 0 {
                                let (tr, tg, tb) =
                                    parse_hex_rgb(&ov.trail_color).unwrap_or((255, 255, 255));
                            let len_frac = (ov.trail_length_ms as f32 / 600.0).clamp(0.25, 1.0);
                            let start_i = ((1.0 - len_frac) * (steps - 1) as f32) as usize;
                            for i in (start_i + 1)..steps {
                                    let frac =
                                        (i - start_i) as f32 / (steps - 1 - start_i).max(1) as f32;
                                let tc = D2D1_COLOR_F {
                                    r: tr as f32 / 255.0,
                                    g: tg as f32 / 255.0,
                                    b: tb as f32 / 255.0,
                                    a: frac.clamp(0.08, 1.0),
                                };
                                if let Ok(b_tr) = rt.CreateSolidColorBrush(&tc, None) {
                                        let p_boost = if ov.show_pressure {
                                            1.0 + frac * 0.9
                                        } else {
                                            1.0
                                        };
                                    let lw = (ov.trail_width * 0.65 * p_boost).clamp(1.0, 9.0);
                                    rt.DrawLine(
                                            D2D_POINT_2F {
                                                x: stroke_pts[i - 1].0,
                                                y: stroke_pts[i - 1].1,
                                            },
                                            D2D_POINT_2F {
                                                x: stroke_pts[i].0,
                                                y: stroke_pts[i].1,
                                            },
                                        &b_tr,
                                        lw,
                                        None,
                                    );
                                }
                            }
                        }

                        // Cursor dot (at end of demo stroke, or live pen position if pen is in range!)
                            let (dot_x, dot_y) = if self.state.pen_in_range.load(Ordering::Relaxed)
                            {
                                let pmx =
                                    self.state.pen_mm_x_x100.load(Ordering::Relaxed) as f32 / 100.0;
                                let pmy =
                                    self.state.pen_mm_y_x100.load(Ordering::Relaxed) as f32 / 100.0;
                            let (nx, ny) = if ov.active_area_only {
                                let rad = -cfg.tablet_area.rotation.to_radians();
                                let dx = pmx - cfg.tablet_area.x;
                                let dy = pmy - cfg.tablet_area.y;
                                let rx = dx * rad.cos() - dy * rad.sin();
                                let ry = dx * rad.sin() + dy * rad.cos();
                                (
                                    (rx / cfg.tablet_area.width.max(1.0) + 0.5).clamp(0.0, 1.0),
                                        (ry / cfg.tablet_area.height.max(1.0) + 0.5)
                                            .clamp(0.0, 1.0),
                                )
                            } else {
                                let (tw_m, th_m) = self.tablet_dims_mm();
                                    (
                                        (pmx / tw_m.max(1.0)).clamp(0.0, 1.0),
                                        (pmy / th_m.max(1.0)).clamp(0.0, 1.0),
                                    )
                            };
                            (bx + nx * box_w, by + ny * box_h)
                        } else {
                            *stroke_pts.last().unwrap()
                        };
                            let (cr, cg, cb) =
                                parse_hex_rgb(&ov.cursor_color).unwrap_or((255, 255, 255));
                        let cur_c = D2D1_COLOR_F {
                            r: cr as f32 / 255.0,
                            g: cg as f32 / 255.0,
                            b: cb as f32 / 255.0,
                            a: 1.0,
                        };
                        if let Ok(b_cur) = rt.CreateSolidColorBrush(&cur_c, None) {
                            let dot = D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: dot_x, y: dot_y },
                                radiusX: 3.6,
                                radiusY: 3.6,
                            };
                            rt.FillEllipse(&dot, &b_cur);
                            if ov.show_pressure {
                                let ring = D2D1_ELLIPSE {
                                    point: D2D_POINT_2F { x: dot_x, y: dot_y },
                                    radiusX: 7.5,
                                    radiusY: 7.5,
                                };
                                rt.DrawEllipse(&ring, &b_cur, 1.2, None);
                            }
                        }
                    }

                    // Row 1: Presets
                    let r1_y = ov_card.top + 168.0;
                    draw_text(
                        rt,
                        "Presets",
                        &self.fmt_small,
                            D2D_RECT_F {
                                left: ov_card.left + 16.0,
                                top: r1_y + 2.0,
                                right: ov_card.left + 108.0,
                                bottom: r1_y + 22.0,
                            },
                        b_sec,
                    );
                    let mut px = ov_card.left + 116.0;
                    for (pi, plbl, pw) in [
                        (0u8, "Default", 60.0),
                        (1u8, "Cursor only", 80.0),
                        (2u8, "Dot only", 64.0),
                    ] {
                        px = self.draw_pill_button(
                            rt,
                            px,
                            r1_y,
                            pw,
                            22.0,
                            plbl,
                            false,
                            HitAction::ApplyOverlayPreset(pi),
                            b_hover,
                            b_border,
                            b_accent,
                            b_text,
                            b_sec,
                        ) + 5.0;
                    }

                    // Row 2: Color swatches (Cursor, Trail, Background, Border)
                    let r2_y = ov_card.top + 198.0;
                    draw_text(
                        rt,
                        "Colors",
                        &self.fmt_small,
                            D2D_RECT_F {
                                left: ov_card.left + 16.0,
                                top: r2_y + 2.0,
                                right: ov_card.left + 108.0,
                                bottom: r2_y + 22.0,
                            },
                        b_sec,
                    );
                    let mut cx = ov_card.left + 116.0;
                    let c_items = [
                        (0u8, "Cursor", ov.cursor_color.as_str()),
                        (1u8, "Trail", ov.trail_color.as_str()),
                        (2u8, "Bg", ov.bg_color.as_str()),
                        (3u8, "Border", ov.border_color.as_str()),
                    ];
                    for (ci, clbl, hex) in c_items {
                            let sw_r = D2D_RECT_F {
                                left: cx,
                                top: r2_y + 2.0,
                                right: cx + 18.0,
                                bottom: r2_y + 20.0,
                            };
                        let (r, g, b) = parse_hex_rgb(hex).unwrap_or((255, 255, 255));
                            let col = D2D1_COLOR_F {
                                r: r as f32 / 255.0,
                                g: g as f32 / 255.0,
                                b: b as f32 / 255.0,
                                a: 1.0,
                            };
                            unsafe {
                                if let Ok(br) = rt.CreateSolidColorBrush(&col, None) {
                                    draw_round_fill(rt, sw_r, 4.0, &br);
                            }
                        }
                        draw_round_stroke(rt, sw_r, 4.0, b_border, 1.0);
                        let lw = (clbl.len() as f32 * 6.5) + 6.0;
                        draw_text(
                            rt,
                            clbl,
                            &self.fmt_small,
                                D2D_RECT_F {
                                    left: cx + 23.0,
                                    top: r2_y + 2.0,
                                    right: cx + 23.0 + lw,
                                    bottom: r2_y + 20.0,
                                },
                            b_sec,
                        );
                        self.hits.push(HitRect {
                                rect: D2D_RECT_F {
                                    left: cx,
                                    top: r2_y,
                                    right: cx + 23.0 + lw,
                                    bottom: r2_y + 22.0,
                                },
                            action: HitAction::PickOverlayColor(ci),
                        });
                        cx += 23.0 + lw + 10.0;
                    }

                    // Rows 3..7: Sliders (Trail length, Trail width, Border width, Bg opacity, Border opacity)
                    let tx = ov_card.left + 116.0;
                    let tw = 190.0_f32.min((ov_card.right - 160.0 - tx).max(90.0));
                    let sliders = [
                        (
                            0u8,
                            "Trail length",
                            (ov.trail_length_ms as f32 / 2000.0).clamp(0.0, 1.0),
                            if ov.trail_length_ms == 0 {
                                "Off".to_string()
                            } else {
                                format!("{} ms", ov.trail_length_ms)
                            },
                        ),
                        (
                            1u8,
                            "Trail width",
                            ((ov.trail_width - 1.0) / 11.0).clamp(0.0, 1.0),
                            format!("{:.1} px", ov.trail_width),
                        ),
                        (
                            2u8,
                            "Border width",
                            (ov.border_width / 8.0).clamp(0.0, 1.0),
                            if ov.border_width <= 0.05 {
                                "Off".to_string()
                            } else {
                                format!("{:.1} px", ov.border_width)
                            },
                        ),
                        (
                            3u8,
                            "Bg opacity",
                            ov.bg_opacity as f32 / 255.0,
                            format!("{:.0}%", ov.bg_opacity as f32 / 2.55),
                        ),
                        (
                            4u8,
                            "Border opacity",
                            ov.border_opacity as f32 / 255.0,
                            format!("{:.0}%", ov.border_opacity as f32 / 2.55),
                        ),
                    ];
                    for (idx, (kind, lbl, frac, val_str)) in sliders.into_iter().enumerate() {
                        let ry = ov_card.top + 228.0 + idx as f32 * 28.0;
                        draw_text(
                            rt,
                            lbl,
                            &self.fmt_small,
                                D2D_RECT_F {
                                    left: ov_card.left + 16.0,
                                    top: ry,
                                    right: ov_card.left + 112.0,
                                    bottom: ry + 22.0,
                                },
                            b_sec,
                        );
                            let tr = D2D_RECT_F {
                                left: tx,
                                top: ry + 3.0,
                                right: tx + tw,
                                bottom: ry + 19.0,
                            };
                        draw_slider(rt, tr, frac, b_border, b_accent);
                        self.hits.push(HitRect {
                            rect: tr,
                                action: HitAction::StartOverlaySlider {
                                    kind,
                                    track_x: tx,
                                    track_w: tw,
                                },
                        });
                        draw_text(
                            rt,
                            &val_str,
                            &self.fmt_small,
                                D2D_RECT_F {
                                    left: tx + tw + 10.0,
                                    top: ry,
                                    right: ov_card.right - 12.0,
                                    bottom: ry + 22.0,
                                },
                            b_sec,
                        );
                    }

                    // Row 8: Style (Raw | Smooth) & Corners (Rounded | Sharp)
                    let r8_y = ov_card.top + 370.0;
                    draw_text(
                        rt,
                        "Style",
                        &self.fmt_small,
                            D2D_RECT_F {
                                left: ov_card.left + 16.0,
                                top: r8_y + 2.0,
                                right: ov_card.left + 108.0,
                                bottom: r8_y + 22.0,
                            },
                            b_sec,
                        );
                        let s1 = self.draw_pill_button(
                            rt,
                            tx,
                            r8_y,
                            50.0,
                            22.0,
                            "Raw",
                            !ov.trail_smooth,
                            HitAction::SetOverlaySmooth(false),
                            b_hover,
                            b_border,
                            b_accent,
                            b_text,
                            b_sec,
                        );
                        let s2 = self.draw_pill_button(
                            rt,
                            s1 + 4.0,
                            r8_y,
                            64.0,
                            22.0,
                            "Smooth",
                            ov.trail_smooth,
                            HitAction::SetOverlaySmooth(true),
                            b_hover,
                            b_border,
                            b_accent,
                            b_text,
                        b_sec,
                    );
                    draw_text(
                        rt,
                        "Corners",
                        &self.fmt_small,
                            D2D_RECT_F {
                                left: s2 + 16.0,
                                top: r8_y + 2.0,
                                right: s2 + 72.0,
                                bottom: r8_y + 22.0,
                            },
                            b_sec,
                        );
                        let c1 = self.draw_pill_button(
                            rt,
                            s2 + 74.0,
                            r8_y,
                            66.0,
                            22.0,
                            "Rounded",
                            ov.corners_rounded,
                            HitAction::SetOverlayRounded(true),
                            b_hover,
                            b_border,
                            b_accent,
                            b_text,
                            b_sec,
                        );
                        let _ = self.draw_pill_button(
                            rt,
                            c1 + 4.0,
                            r8_y,
                            54.0,
                            22.0,
                            "Sharp",
                            !ov.corners_rounded,
                            HitAction::SetOverlayRounded(false),
                            b_hover,
                            b_border,
                            b_accent,
                            b_text,
                        b_sec,
                    );

                    // Row 9: Active area only + Show pressure toggles
                    let r9_y = ov_card.top + 402.0;
                        let t1 = D2D_RECT_F {
                            left: ov_card.left + 16.0,
                            top: r9_y + 1.0,
                            right: ov_card.left + 48.0,
                            bottom: r9_y + 19.0,
                        };
                    draw_toggle(rt, t1, ov.active_area_only, b_border, b_accent, b_surface);
                        self.hits.push(HitRect {
                            rect: t1,
                            action: HitAction::ToggleOverlayAreaOnly,
                        });
                    draw_text(
                        rt,
                        "Active area only",
                        &self.fmt_small,
                            D2D_RECT_F {
                                left: ov_card.left + 56.0,
                                top: r9_y,
                                right: ov_card.left + 170.0,
                                bottom: r9_y + 20.0,
                            },
                        b_sec,
                    );
                        let t2 = D2D_RECT_F {
                            left: ov_card.left + 178.0,
                            top: r9_y + 1.0,
                            right: ov_card.left + 210.0,
                            bottom: r9_y + 19.0,
                        };
                    draw_toggle(rt, t2, ov.show_pressure, b_border, b_accent, b_surface);
                        self.hits.push(HitRect {
                            rect: t2,
                            action: HitAction::ToggleOverlayShowPressure,
                        });
                    draw_text(
                        rt,
                        "Show pressure",
                        &self.fmt_small,
                            D2D_RECT_F {
                                left: ov_card.left + 218.0,
                                top: r9_y,
                                right: ov_card.right - 12.0,
                                bottom: r9_y + 20.0,
                            },
                        b_sec,
                    );
                }
            }
            y += ov_card_h + 10.0;
        }
        }

        let plugins = self.plugins_list.clone();

        if installed_view {
            let has_visible_plugin = plugins.iter().any(|plug| !is_hidden(&plug.type_name));
            if !has_visible_plugin {
                draw_text(
                    rt,
                    "No plugins installed",
                    &self.fmt_body_semi_center,
                    D2D_RECT_F {
                        left: list_clip.left,
                        top: list_clip.top + 20.0,
                        right: list_clip.right,
                        bottom: list_clip.top + 48.0,
                    },
                    b_sec,
                );
                draw_text(
                    rt,
                    "Use Browse to install an OpenTabletDriver plugin.",
                    &self.fmt_small_center,
                    D2D_RECT_F {
                        left: list_clip.left,
                        top: list_clip.top + 44.0,
                        right: list_clip.right,
                        bottom: list_clip.top + 66.0,
                    },
                    b_hint,
                );
            }

        for plug in &plugins {
            if is_hidden(&plug.type_name) {
                continue;
            }
            let saved = cfg.plugins.iter().find(|p| p.type_name == plug.type_name);
            let enabled = saved.map(|p| p.enabled).unwrap_or(false);
                let card_h = 50.0
                    + if enabled {
                        plug.properties.len() as f32 * 34.0
                    } else {
                        0.0
                    };

            let card = D2D_RECT_F {
                left: body.left,
                top: y,
                right: body.right,
                bottom: y + card_h,
            };

            if card.bottom >= body.top + 38.0 && card.top <= body.bottom {
                    self.plugin_card_rects.push((card, plug.type_name.clone()));
                draw_section_divider(rt, card.left, card.right, card.top - 3.0, b_hairline);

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
                                let track_w =
                                    210.0_f32.min((card.right - 96.0 - track_x).max(80.0));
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
        }

        // Collapsible Hidden plugins section at the bottom (right-click any plugin card to hide/unhide)
        let mut hidden_rows: Vec<(String, String, bool, HitAction)> = Vec::new();
        if input_view {
        if is_hidden("builtin:anti_chatter") {
            hidden_rows.push((
                "builtin:anti_chatter".into(),
                "Anti-Chatter".into(),
                cfg.anti_chatter.enabled,
                HitAction::ToggleNativeAntiChatter,
            ));
        }
        if is_hidden("builtin:resampler") {
            hidden_rows.push((
                "builtin:resampler".into(),
                "Temporal Resampler".into(),
                cfg.resampler.enabled,
                HitAction::ToggleNativeResampler,
            ));
        }
            if is_hidden("builtin:radial_follow") {
                hidden_rows.push((
                    "builtin:radial_follow".into(),
                    "Radial Follow".into(),
                    cfg.radial_follow.enabled,
                    HitAction::ToggleRadialFollow,
                ));
            }
        if is_hidden("builtin:overlay") {
            hidden_rows.push((
                "builtin:overlay".into(),
                "Tablet Overlay".into(),
                cfg.overlay.enabled,
                HitAction::ToggleNativeOverlay,
            ));
        }
        }
        if installed_view {
        for plug in &plugins {
            if is_hidden(&plug.type_name) {
                let en = cfg
                    .plugins
                    .iter()
                    .find(|p| p.type_name == plug.type_name)
                    .map(|p| p.enabled)
                    .unwrap_or(false);
                hidden_rows.push((
                    plug.type_name.clone(),
                    plug.display_name.clone(),
                    en,
                    HitAction::TogglePlugin(plug.type_name.clone()),
                ));
            }
        }
        }
        if !hidden_rows.is_empty() {
            y += 4.0;
            let hdr_r = D2D_RECT_F {
                left: list_clip.left,
                top: y,
                right: list_clip.right,
                bottom: y + 26.0,
            };
            if hdr_r.bottom >= list_clip.top && hdr_r.top <= list_clip.bottom {
                let hov = pt_in_rect(self.mouse_x, self.mouse_y, hdr_r);
                if hov {
                    draw_round_fill(rt, hdr_r, 6.0, b_hover);
                }
                let arrow = if self.show_hidden_plugins {
                    "▾"
                } else {
                    "▸"
                };
                let lbl = format!("{}  Hidden ({})", arrow, hidden_rows.len());
                draw_text(
                    rt,
                    &lbl,
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: hdr_r.left + 8.0,
                        top: hdr_r.top,
                        right: hdr_r.right - 8.0,
                        bottom: hdr_r.bottom,
                    },
                    if hov { b_text } else { b_sec },
                );
                self.hits.push(HitRect {
                    rect: hdr_r,
                    action: HitAction::ToggleHiddenPluginsSection,
                });
            }
            y += 30.0;

            if self.show_hidden_plugins {
                for (pid, pname, pen, toggle_act) in hidden_rows {
                    let hr = D2D_RECT_F {
                        left: list_clip.left,
                        top: y,
                        right: list_clip.right,
                        bottom: y + 42.0,
                    };
                    if hr.bottom >= list_clip.top && hr.top <= list_clip.bottom {
                        self.plugin_card_rects.push((hr, pid));
                        draw_round_fill(rt, hr, 8.0, b_surface);
                        draw_round_stroke(rt, hr, 8.0, b_border, 1.0);
                        let tr = D2D_RECT_F {
                            left: hr.left + 14.0,
                            top: hr.top + 12.0,
                            right: hr.left + 46.0,
                            bottom: hr.top + 30.0,
                        };
                        draw_toggle(rt, tr, pen, b_border, b_accent, b_surface);
                        self.hits.push(HitRect {
                            rect: tr,
                            action: toggle_act,
                        });
                        draw_text(
                            rt,
                            &pname,
                            &self.fmt_body,
                            D2D_RECT_F {
                                left: hr.left + 56.0,
                                top: hr.top,
                                right: hr.right - 130.0,
                                bottom: hr.bottom,
                            },
                            b_sec,
                        );
                        draw_text(
                            rt,
                            "Right-click to unhide",
                            &self.fmt_small_right,
                            D2D_RECT_F {
                                left: hr.right - 140.0,
                                top: hr.top,
                                right: hr.right - 14.0,
                                bottom: hr.bottom,
                            },
                            b_hint,
                        );
                    }
                    y += 50.0;
                }
            }
        }

        unsafe {
            rt.PopAxisAlignedClip();
        }
        clip_hit_rects(&mut self.hits, content_hits_start, list_clip);
        clip_card_rects(&mut self.plugin_card_rects, list_clip);
        self.scrollbar_geom = draw_scroll_indicator(
            rt,
            list_clip,
            scroll_y,
            max_scroll,
            b_hover,
            b_sec,
            if input_view {
                ScrollTarget::Input
            } else {
                ScrollTarget::Installed
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_plugins_browse(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        body: D2D_RECT_F,
        b_surface: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_hairline: &ID2D1SolidColorBrush,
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
            if self.searching_plugins {
                b_accent
            } else {
                b_border
            },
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
                if self.repo_input_text.is_empty() {
                    b_hint
                } else {
                    b_text
                },
            );
            self.hits.push(HitRect {
                rect: rr,
                action: HitAction::RepoNameInput,
            });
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

        // Clickable repo source tabs (filters Browse list to the selected repo)
        let repos = self.state.config.read().plugin_repos.clone();
        if self.selected_repo_idx >= repos.len() {
            self.selected_repo_idx = 0;
        }
        let mut rx = body.left;
        let repo_row_y = body.top + 66.0;
        let mut selected_repo_name = String::new();
        let mut selected_repo_label = String::new();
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
            let is_sel = ridx == self.selected_repo_idx;
            if is_sel {
                selected_repo_name = rname.clone();
                selected_repo_label = short.to_string();
            }
            let rw = ((short.len() as f32 * 6.6) + 18.0).clamp(62.0, 160.0);
            if rx + rw > body.right {
                break;
            }
            let rr = D2D_RECT_F {
                left: rx,
                top: repo_row_y,
                right: rx + rw,
                bottom: repo_row_y + 22.0,
            };
            let hov = pt_in_rect(self.mouse_x, self.mouse_y, rr);
            if is_sel || hov {
                draw_round_fill(rt, rr, 5.0, b_hover);
            }
            draw_round_stroke(rt, rr, 5.0, if is_sel { b_accent } else { b_border }, 1.0);
            draw_text(
                rt,
                short,
                &self.fmt_small_center,
                rr,
                if is_sel || hov { b_text } else { b_sec },
            );
            self.hits.push(HitRect {
                rect: rr,
                action: HitAction::SelectPluginRepo(ridx),
            });
            rx += rw + 6.0;
        }

        let list_clip = D2D_RECT_F {
            left: body.left,
            top: body.top + 96.0,
            right: body.right,
            bottom: body.bottom,
        };
        let content_hits_start = self.hits.len();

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
        self.browse_scroll_y = self.browse_scroll_y.clamp(0.0, self.browse_scroll_max);
        let mut y = list_clip.top - self.browse_scroll_y;

        unsafe {
            rt.PushAxisAlignedClip(
                &list_clip,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        // Partition into "Popular plugins" (top) and "All plugins" for the selected repo
        let mut popular_indices = Vec::new();
        let mut other_indices = Vec::new();
        for (idx, p) in catalog.iter().enumerate() {
            if !selected_repo_name.is_empty()
                && !p.repo_source.eq_ignore_ascii_case(&selected_repo_name)
            {
                continue;
            }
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

        let is_empty = popular_indices.is_empty() && other_indices.is_empty();
        let sections: Vec<(&str, Vec<usize>)> = if query.is_empty() && !popular_indices.is_empty() {
            vec![
                ("Popular plugins", popular_indices),
                ("All plugins", other_indices),
            ]
        } else {
            vec![("", other_indices)]
        };

        if is_empty {
            let empty_msg = if query.is_empty() && !selected_repo_label.is_empty() {
                format!("No plugins in {} yet", selected_repo_label)
            } else {
                "No matching plugins".to_string()
            };
            draw_text(
                rt,
                &empty_msg,
                &self.fmt_body_center,
                D2D_RECT_F {
                    left: list_clip.left,
                    top: list_clip.top + 20.0,
                    right: list_clip.right,
                    bottom: list_clip.top + 52.0,
                },
                b_hint,
            );
        }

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
                    draw_section_divider(rt, card.left, card.right, card.top - 2.0, b_hairline);

                    let title_line = format!("{}  by {}  v{}", p.name, p.owner, p.version);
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
        clip_hit_rects(&mut self.hits, content_hits_start, list_clip);
        let view_h = (list_clip.bottom - list_clip.top).max(1.0);
        let content_h = y - (list_clip.top - self.browse_scroll_y);
        let max_scroll = (content_h - view_h).max(0.0);
        self.browse_scroll_max = max_scroll;
        self.scrollbar_geom = draw_scroll_indicator(
            rt,
            list_clip,
            self.browse_scroll_y,
            max_scroll,
            b_hover,
            b_sec,
            ScrollTarget::Browse,
        );
        if self.browse_scroll_y > max_scroll {
            self.browse_scroll_y = max_scroll;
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

    fn input_settings_card_height(&self, cfg: &UserConfig) -> f32 {
        134.0
            + if cfg.enable_tip_click { 30.0 } else { 0.0 }
            + if cfg.spike_guard.enabled { 58.0 } else { 0.0 }
            + if cfg.drop_rescue.enabled { 28.0 } else { 0.0 }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_input_settings_card(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        left: f32,
        right: f32,
        top: f32,
        b_surface: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
    ) {
        let cfg = self.state.config.read().clone();
        let sg = &cfg.spike_guard;
        let dr = &cfg.drop_rescue;
        let in_card = D2D_RECT_F {
            left,
            top,
            right,
            bottom: top + self.input_settings_card_height(&cfg),
        };

        self.draw_setting_toggle_row(
            rt,
            in_card.left,
            in_card.right,
            in_card.top + 6.0,
            "Pen tip click",
            cfg.enable_tip_click,
            HitAction::ToggleTipClick,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );

        let mut in_y = in_card.top + 36.0;
        if cfg.enable_tip_click {
        draw_text(
            rt,
                "Tip threshold",
            &self.fmt_small,
            D2D_RECT_F {
                    left: in_card.left + 42.0,
                    top: in_y,
                    right: in_card.left + 128.0,
                    bottom: in_y + 24.0,
            },
            b_hint,
        );
            let track_x = in_card.left + 132.0;
            let track_w = 190.0_f32.min((in_card.right - 84.0 - track_x).max(80.0));
            let track_r = D2D_RECT_F {
                left: track_x,
                top: in_y + 4.0,
                right: track_x + track_w,
                bottom: in_y + 20.0,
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
                &self.fmt_mono,
                D2D_RECT_F {
                    left: track_x + track_w + 10.0,
                    top: in_y,
                    right: track_x + track_w + 60.0,
                    bottom: in_y + 24.0,
                },
            b_text,
        );
            in_y += 30.0;
        }

        self.draw_setting_toggle_row(
            rt,
            in_card.left,
            in_card.right,
            in_y,
            "Pen buttons",
            !cfg.disable_pen_buttons,
            HitAction::ToggleDisableButtons,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        in_y += 30.0;

        let blocked = self.state.spikes_blocked.load(Ordering::Relaxed);
        let sg_lbl = if sg.enabled && blocked > 0 {
            format!("Proximity Glitch Filter  ({blocked} blocked)")
        } else {
            "Proximity Glitch Filter".to_string()
        };
        self.draw_setting_toggle_row(
            rt,
            in_card.left,
            in_card.right,
            in_y,
            &sg_lbl,
            sg.enabled,
            HitAction::ToggleSpikeGuard,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        in_y += 30.0;
        if sg.enabled {
            draw_text(
                rt,
                "Entry skip",
                &self.fmt_small,
                D2D_RECT_F {
                    left: in_card.left + 42.0,
                    top: in_y + 2.0,
                    right: in_card.left + 128.0,
                    bottom: in_y + 22.0,
                },
                b_hint,
            );
            let mut px = in_card.left + 132.0;
            for n in 0u8..=4u8 {
                let lbl = format!("{}", n);
                px = self.draw_pill_button(
                    rt,
                    px,
                    in_y,
                    28.0,
                    22.0,
                    &lbl,
                    sg.entry_skip == n,
                    HitAction::SetSgEntrySkip(n),
                    b_hover,
                    b_border,
                    b_accent,
                    b_text,
                    b_sec,
                ) + 4.0;
            }
            draw_text(
                rt,
                &format!("+{} ms on pen land", sg.entry_skip),
                &self.fmt_small,
                D2D_RECT_F {
                    left: px + 6.0,
                    top: in_y + 2.0,
                    right: in_card.right - 16.0,
                    bottom: in_y + 22.0,
                },
                b_hint,
            );
            in_y += 28.0;

            draw_text(
                rt,
                "Max jump",
                &self.fmt_small,
                D2D_RECT_F {
                    left: in_card.left + 42.0,
                    top: in_y,
                    right: in_card.left + 128.0,
                    bottom: in_y + 22.0,
                },
                b_hint,
            );
            let tx = in_card.left + 132.0;
            let tw = 190.0_f32.min((in_card.right - 170.0 - tx).max(80.0));
            let tr = D2D_RECT_F {
                left: tx,
                top: in_y + 3.0,
                right: tx + tw,
                bottom: in_y + 19.0,
            };
            let f = ((sg.max_jump_mm - 10.0) / 110.0).clamp(0.0, 1.0);
            draw_slider(rt, tr, f, b_border, b_accent);
            self.hits.push(HitRect {
                rect: tr,
                action: HitAction::StartSgMaxJumpSlider {
                    track_x: tx,
                    track_w: tw,
                },
            });
            draw_text(
                rt,
                &format!("{:.0} mm/ms", sg.max_jump_mm),
                &self.fmt_mono,
                D2D_RECT_F {
                    left: tx + tw + 10.0,
                    top: in_y,
                    right: in_card.right - 16.0,
                    bottom: in_y + 22.0,
                },
                b_hint,
            );
            in_y += 30.0;
        }

        let filled = self.state.gaps_filled.load(Ordering::Relaxed);
        let dr_lbl = if dr.enabled && filled > 0 {
            format!("Packet Loss Compensation  ({filled} filled)")
        } else {
            "Packet Loss Compensation".to_string()
        };
        self.draw_setting_toggle_row(
            rt,
            in_card.left,
            in_card.right,
            in_y,
            &dr_lbl,
            dr.enabled,
            HitAction::ToggleDropRescue,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        in_y += 30.0;
        if dr.enabled {
            draw_text(
                rt,
                "Trigger gap",
                &self.fmt_small,
                D2D_RECT_F {
                    left: in_card.left + 42.0,
                    top: in_y,
                    right: in_card.left + 128.0,
                    bottom: in_y + 22.0,
                },
                b_hint,
            );
            let tx = in_card.left + 132.0;
            let tw = 190.0_f32.min((in_card.right - 170.0 - tx).max(80.0));
            let tr = D2D_RECT_F {
                left: tx,
                top: in_y + 3.0,
                right: tx + tw,
                bottom: in_y + 19.0,
            };
            let f = ((dr.trigger_ms - 1.2) / 2.8).clamp(0.0, 1.0);
            draw_slider(rt, tr, f, b_border, b_accent);
            self.hits.push(HitRect {
                rect: tr,
                action: HitAction::StartDrTriggerSlider {
                    track_x: tx,
                    track_w: tw,
                },
            });
            draw_text(
                rt,
                &format!("{:.1} ms", dr.trigger_ms),
                &self.fmt_mono,
                D2D_RECT_F {
                    left: tx + tw + 10.0,
                    top: in_y,
                    right: in_card.right - 16.0,
                    bottom: in_y + 22.0,
                },
                b_hint,
            );
            in_y += 28.0;
        }
        let _ = in_y;
    }

    #[allow(clippy::too_many_arguments)]
    fn render_settings_tab(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        body: D2D_RECT_F,
        b_surface: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_hairline: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_err: &ID2D1SolidColorBrush,
    ) {
        let cfg = self.state.config.read().clone();
        let content_h = 144.0 + 12.0 + 194.0 + 12.0 + 96.0 + 12.0 + 166.0;
        let view_h = (body.bottom - body.top).max(1.0);
        let max_scroll = (content_h - view_h).max(0.0);
        self.settings_scroll_max = max_scroll;
        self.settings_scroll_y = self.settings_scroll_y.clamp(0.0, max_scroll);
        let mut y = body.top - self.settings_scroll_y;
        let content_hits_start = self.hits.len();
        unsafe {
            rt.PushAxisAlignedClip(
                &body,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        // Section 1: Appearance (Theme + Color swatches)
        let app_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 144.0,
        };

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
            "Black",
            cfg.theme_mode == ThemeMode::PureBlack,
            HitAction::SetTheme(ThemeMode::PureBlack),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        let x2 = self.draw_pill_button(
            rt,
            x1 + 6.0,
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
            x2 + 6.0,
            app_card.top + 40.0,
            58.0,
            26.0,
            "Light",
            cfg.theme_mode == ThemeMode::Light,
            HitAction::SetTheme(ThemeMode::Light),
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
                        D2D_POINT_2F {
                            x: sx - 5.5,
                            y: sw_cy + 5.5,
                        },
                        D2D_POINT_2F {
                            x: sx + 5.5,
                            y: sw_cy - 5.5,
                        },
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
                    D2D_POINT_2F {
                        x: sx - 8.0,
                        y: sw_cy - 8.0,
                    },
                    D2D_POINT_2F {
                        x: sx - 8.0,
                        y: sw_cy + 8.0,
                    },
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

        draw_text(
            rt,
            "Zoom",
            &self.fmt_body,
            D2D_RECT_F {
                left: app_card.left + 16.0,
                top: app_card.top + 110.0,
                right: app_card.left + 84.0,
                bottom: app_card.top + 134.0,
            },
            b_sec,
        );
        let zx1 = self.draw_pill_button(
            rt,
            app_card.left + 84.0,
            app_card.top + 110.0,
            28.0,
            24.0,
            "-",
            false,
            HitAction::StepZoom(-1),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        let zoom_lbl = format!("{:.0}%", cfg.ui_zoom * 100.0);
        let zx2 = self.draw_pill_button(
            rt,
            zx1 + 5.0,
            app_card.top + 110.0,
            52.0,
            24.0,
            &zoom_lbl,
            false,
            HitAction::StepZoom(0),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        let _ = self.draw_pill_button(
            rt,
            zx2 + 5.0,
            app_card.top + 110.0,
            28.0,
            24.0,
            "+",
            false,
            HitAction::StepZoom(1),
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );

        y = app_card.bottom + 12.0;

        // Section 2: Area Preview (flat hairline divider)
        let prev_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 194.0,
        };
        draw_section_divider(rt, prev_card.left, prev_card.right, prev_card.top - 6.0, b_hairline);

            draw_text(
                rt,
            "Area Preview",
            &self.fmt_heading,
                D2D_RECT_F {
                left: prev_card.left + 16.0,
                top: prev_card.top + 10.0,
                right: prev_card.right - 16.0,
                bottom: prev_card.top + 30.0,
                },
                b_text,
            );

        self.draw_setting_toggle_row(
            rt,
            prev_card.left + 16.0,
            prev_card.right - 16.0,
            prev_card.top + 38.0,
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
            prev_card.left + 16.0,
            prev_card.right - 16.0,
            prev_card.top + 68.0,
            "Show area dimensions",
            cfg.show_area_dimensions,
            HitAction::ToggleAreaDimensions,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        self.draw_setting_toggle_row(
                    rt,
            prev_card.left + 16.0,
            prev_card.right - 16.0,
            prev_card.top + 98.0,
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
            prev_card.left + 16.0,
            prev_card.right - 16.0,
            prev_card.top + 128.0,
            "osu! playfield overlay (Display tab)",
            cfg.osu_playfield_monitor.is_some(),
            HitAction::ToggleOsuPlayfield,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        self.draw_setting_toggle_row(
                rt,
            prev_card.left + 16.0,
            prev_card.right - 16.0,
            prev_card.top + 158.0,
            "Hide non-main monitors (Display tab)",
            cfg.hide_non_main_monitors,
            HitAction::ToggleHideNonMainMonitors,
            b_sec,
            b_border,
            b_accent,
            b_surface,
            );

        y = prev_card.bottom + 12.0;

        // Section 3: Main monitor
        let mon_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 96.0,
        };
        draw_section_divider(rt, mon_card.left, mon_card.right, mon_card.top - 6.0, b_hairline);

        draw_text(
            rt,
            "Main monitor",
            &self.fmt_heading,
            D2D_RECT_F {
                left: mon_card.left + 16.0,
                top: mon_card.top + 10.0,
                right: mon_card.right - 16.0,
                bottom: mon_card.top + 30.0,
            },
            b_text,
        );

        let mons = self.state.monitors.read().clone();
        let map_x = mon_card.left + 16.0;
        let map_w = 190.0f32;
        let map_h = 44.0f32;
        let mm_y = mon_card.top + 40.0;
        if !mons.is_empty() {
            let min_l = mons.iter().map(|m| m.left).min().unwrap_or(0);
            let min_t = mons.iter().map(|m| m.top).min().unwrap_or(0);
            let max_r = mons.iter().map(|m| m.left + m.width).max().unwrap_or(1);
            let max_b = mons.iter().map(|m| m.top + m.height).max().unwrap_or(1);
            let span_w = (max_r - min_l).max(1) as f32;
            let span_h = (max_b - min_t).max(1) as f32;
            let sc = (map_w / span_w).min(map_h / span_h);
            let ox = map_x + (map_w - span_w * sc) * 0.5;
            let oy = mm_y + (map_h - span_h * sc) * 0.5;

            let mut preview_mon = mons
                .iter()
                .find(|m| cfg.monitor_index == m.index as i32)
                .or_else(|| mons.iter().find(|m| m.is_primary))
                .or_else(|| mons.first());

            for m in &mons {
                let r = D2D_RECT_F {
                    left: ox + (m.left - min_l) as f32 * sc + 1.0,
                    top: oy + (m.top - min_t) as f32 * sc + 1.0,
                    right: ox + (m.left - min_l + m.width) as f32 * sc - 1.0,
                    bottom: oy + (m.top - min_t + m.height) as f32 * sc - 1.0,
                };
                let is_sel = cfg.monitor_index == m.index as i32;
                let hov = pt_in_rect(self.mouse_x, self.mouse_y, r);
                if hov {
                    preview_mon = Some(m);
                }
                unsafe {
                    if is_sel || hov {
                        rt.FillRectangle(&r, b_hover);
                    }
                    rt.DrawRectangle(
                        &r,
                        if is_sel { b_accent } else { b_border },
                        if is_sel { 1.5 } else { 1.0 },
                        None,
                    );
                }
                draw_text(
                    rt,
                    &format!("{}", m.index + 1),
                    &self.fmt_small_center,
                    r,
                    if is_sel || hov { b_text } else { b_sec },
                );
                self.hits.push(HitRect {
                    rect: r,
                    action: HitAction::SetMainMonitor(m.index as i32),
                });
            }

            if let Some(pm) = preview_mon {
                draw_text(
                    rt,
                    &format!(
                        "Display {}   {}×{}   {}Hz",
                        pm.index + 1,
                        pm.width,
                        pm.height,
                        pm.refresh_hz
                    ),
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: map_x + map_w + 12.0,
                        top: mm_y + 2.0,
                        right: mon_card.right - 16.0,
                        bottom: mm_y + 20.0,
                    },
                    b_hint,
                );
                let main_rot = self.main_monitor_orientation();
                let is_flipped = main_rot == 180;
                self.draw_pill_button(
                    rt,
                    map_x + map_w + 12.0,
                    mm_y + 22.0,
                    72.0,
                    22.0,
                    "Flip 180°",
                    is_flipped,
                    HitAction::RotateMainMonitor(if is_flipped { 0 } else { 180 }),
                    b_hover,
                    b_border,
                    b_accent,
                    b_text,
                    b_sec,
                );
            }
        }

        y = mon_card.bottom + 12.0;

        // Section 4: System
        let sys_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 166.0,
        };
        draw_section_divider(rt, sys_card.left, sys_card.right, sys_card.top - 6.0, b_hairline);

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
        self.draw_setting_toggle_row(
            rt,
            sys_card.left + 16.0,
            sys_card.right - 16.0,
            sys_card.top + 98.0,
            "Auto-check updates",
            cfg.auto_check_updates,
            HitAction::ToggleAutoCheckUpdates,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );

        // Compact single action row: Import OTD + Check for updates + Reset Defaults + version note
        let upd_state = self.update_status.lock().clone();
        let (upd_btn_lbl, upd_btn_active, upd_action, upd_note) = match &upd_state {
            UpdateStatus::Idle => (
                "Check updates".to_string(),
                false,
                HitAction::CheckForUpdates,
                format!("v{}", CURRENT_VERSION),
            ),
            UpdateStatus::Checking => (
                "Checking...".to_string(),
                false,
                HitAction::CheckForUpdates,
                format!("v{}", CURRENT_VERSION),
            ),
            UpdateStatus::UpToDate => (
                "Check updates".to_string(),
                false,
                HitAction::CheckForUpdates,
                format!("v{}  Up to date", CURRENT_VERSION),
            ),
            UpdateStatus::Available(info) => (
                format!("Install v{}", info.version),
                true,
                HitAction::InstallUpdate,
                format!("v{} -> v{}", CURRENT_VERSION, info.version),
            ),
            UpdateStatus::Downloading => (
                "Downloading...".to_string(),
                true,
                HitAction::CheckForUpdates,
                "Restarting when ready".to_string(),
            ),
            UpdateStatus::Error(e) => (
                "Check updates".to_string(),
                false,
                HitAction::CheckForUpdates,
                e.clone(),
            ),
        };
        let row_y = sys_card.top + 130.0;
        let imp_end = self.draw_pill_button(
            rt,
            sys_card.left + 16.0,
            row_y,
            96.0,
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
        let upd_end = self.draw_pill_button(
            rt,
            imp_end + 8.0,
            row_y,
            110.0,
            26.0,
            &upd_btn_lbl,
            upd_btn_active,
            upd_action,
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );
        let reset_r = D2D_RECT_F {
            left: upd_end + 8.0,
            top: row_y,
            right: upd_end + 114.0,
            bottom: row_y + 26.0,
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
        draw_text(
            rt,
            &upd_note,
            &self.fmt_small,
            D2D_RECT_F {
                left: reset_r.right + 10.0,
                top: row_y + 2.0,
                right: sys_card.right - 16.0,
                bottom: row_y + 24.0,
            },
            b_hint,
        );

        unsafe {
            rt.PopAxisAlignedClip();
        }
        clip_hit_rects(&mut self.hits, content_hits_start, body);
        self.scrollbar_geom = draw_scroll_indicator(
            rt,
            body,
            self.settings_scroll_y,
            max_scroll,
            b_hover,
            b_sec,
            ScrollTarget::Settings,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_diagnostics_tab(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        body: D2D_RECT_F,
        b_surface: &ID2D1SolidColorBrush,
        b_hover: &ID2D1SolidColorBrush,
        b_border: &ID2D1SolidColorBrush,
        b_hairline: &ID2D1SolidColorBrush,
        b_text: &ID2D1SolidColorBrush,
        b_sec: &ID2D1SolidColorBrush,
        b_hint: &ID2D1SolidColorBrush,
        b_accent: &ID2D1SolidColorBrush,
        b_err: &ID2D1SolidColorBrush,
    ) {
        let cfg = self.state.config.read().clone();
        if !self.latency_report.scanned {
            self.latency_report = diagnostics::run_latency_scan();
        }
        let content_hits_start = self.hits.len();

        unsafe {
            rt.PushAxisAlignedClip(
                &body,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        self.diag_scroll_y = self.diag_scroll_y.clamp(0.0, self.diag_scroll_max);
        let mut y = body.top - self.diag_scroll_y;

        // Section 1: System Latency Check
        let items = self.latency_report.items.clone();
        let lat_h = 46.0 + items.len() as f32 * 26.0 + 8.0;
        let lat_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + lat_h,
        };

        draw_text(
            rt,
            "System Latency Check",
            &self.fmt_heading,
            D2D_RECT_F {
                left: lat_card.left + 16.0,
                top: lat_card.top + 11.0,
                right: lat_card.left + 200.0,
                bottom: lat_card.top + 37.0,
            },
            b_text,
        );
        let _ = self.draw_pill_button(
            rt,
            lat_card.left + 196.0,
            lat_card.top + 11.0,
            66.0,
            24.0,
            "Rescan",
            false,
            HitAction::RunLatencyScan,
            b_hover,
            b_border,
            b_accent,
            b_text,
            b_sec,
        );

        let ok_col = D2D1_COLOR_F {
            r: 0.25,
            g: 0.82,
            b: 0.60,
            a: 0.95,
        };
        let warn_col = D2D1_COLOR_F {
            r: 0.95,
            g: 0.62,
            b: 0.18,
            a: 0.95,
        };
        let mut ly = lat_card.top + 44.0;
        for item in &items {
            let dot = D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: lat_card.left + 22.0,
                    y: ly + 9.0,
                },
                radiusX: 3.5,
                radiusY: 3.5,
            };
            unsafe {
                if let Ok(br) =
                    rt.CreateSolidColorBrush(if item.ok { &ok_col } else { &warn_col }, None)
                {
                    rt.FillEllipse(&dot, &br);
                }
            }
            draw_text(
                rt,
                &item.label,
                &self.fmt_small,
                D2D_RECT_F {
                    left: lat_card.left + 34.0,
                    top: ly,
                    right: lat_card.left + 210.0,
                    bottom: ly + 20.0,
                },
                b_text,
            );
            draw_text(
                rt,
                &item.detail,
                &self.fmt_small,
                D2D_RECT_F {
                    left: lat_card.left + 214.0,
                    top: ly,
                    right: lat_card.right - 16.0,
                    bottom: ly + 20.0,
                },
                if item.ok { b_hint } else { b_sec },
            );
            ly += 26.0;
        }

        y = lat_card.bottom + 12.0;

        // Card 2: 1000Hz Polling & Surface Map (saved map is NEVER overwritten unless explicitly clicked)
        let diag_on = self.state.diag_active.load(Ordering::Relaxed);
        let has_sz = cfg.safe_zone.has_margins();
        let has_saved_map =
            cfg.safe_zone.saved_quality_grid.len() == STABILITY_GRID_W * STABILITY_GRID_H;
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
        draw_section_divider(rt, diag_card.left, diag_card.right, diag_card.top - 6.0, b_hairline);

        draw_text(
            rt,
            "Polling Stability",
            &self.fmt_heading,
            D2D_RECT_F {
                left: diag_card.left + 16.0,
                top: diag_card.top + 11.0,
                right: diag_card.left + 160.0,
                bottom: diag_card.top + 37.0,
            },
            b_text,
        );
        let mut bx = self.draw_pill_button(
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
            bx = self.draw_pill_button(
                rt,
                bx + 6.0,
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
            let save_lbl = if has_saved_map {
                "Overwrite Saved Map"
            } else {
                "Save Map & Zone"
            };
            let save_w = if has_saved_map { 142.0 } else { 122.0 };
            bx = self.draw_pill_button(
                rt,
                bx + 6.0,
                diag_card.top + 11.0,
                save_w,
                26.0,
                save_lbl,
                false,
                HitAction::ApplySafeZone,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        }
        if has_saved_map {
            let clr_r = D2D_RECT_F {
                left: bx + 6.0,
                top: diag_card.top + 11.0,
                right: bx + 86.0,
                bottom: diag_card.top + 37.0,
            };
            if pt_in_rect(self.mouse_x, self.mouse_y, clr_r) {
                draw_round_fill(rt, clr_r, 6.0, b_hover);
            }
            draw_round_stroke(rt, clr_r, 6.0, b_err, 1.0);
            draw_text(rt, "Clear Map", &self.fmt_small_center, clr_r, b_err);
            self.hits.push(HitRect {
                rect: clr_r,
                action: HitAction::ClearSavedMap,
            });
        }

        let mut dy = diag_card.top + 44.0;

        if diag_on {
            let snap = self.state.stability.lock().clone();
            let stats_str = if snap.total_samples > 0 {
                format!(
                    "Avg {:.2} ms   Min {:.2} ms   p99 {:.2} ms   Drops: {}   (Pen input paused - use mouse to Stop)",
                    snap.avg_ms, snap.min_ms, snap.p99_ms, snap.drops
                )
            } else {
                "Pen input paused - sweep pen across your tablet (use mouse to Stop)".to_string()
            };
            draw_text_tabular(
                rt,
                &self.dwrite_factory,
                self.tnum_typography.as_ref(),
                &stats_str,
                &self.fmt_mono,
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
            let base_ms = snap.baseline_ms.max(0.5);
            let y_max = base_ms * 2.5;
            let y_ref = g_r.bottom - (base_ms / y_max) * gh;
            unsafe {
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: g_r.left,
                        y: y_ref,
                    },
                    D2D_POINT_2F {
                        x: g_r.right,
                        y: y_ref,
                    },
                    b_border,
                    0.8,
                    None,
                );
                if snap.intervals_ms.len() >= 2 {
                    let n = (snap.intervals_ms.len() - 1) as f32;
                    for i in 0..snap.intervals_ms.len() - 1 {
                        let x0 = g_r.left + (i as f32 / n) * gw;
                        let x1 = g_r.left + ((i + 1) as f32 / n) * gw;
                        let y0 = g_r.bottom - (snap.intervals_ms[i].clamp(0.0, y_max) / y_max) * gh;
                        let y1 =
                            g_r.bottom - (snap.intervals_ms[i + 1].clamp(0.0, y_max) / y_max) * gh;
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
            let map_w =
                (map_h * (tw_mm / th_mm.max(1.0))).min(diag_card.right - diag_card.left - 32.0);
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
                let c_opt = D2D1_COLOR_F {
                    r: 0.25,
                    g: 0.82,
                    b: 0.60,
                    a: 0.48,
                };
                let c_grt = D2D1_COLOR_F {
                    r: 0.58,
                    g: 0.84,
                    b: 0.34,
                    a: 0.48,
                };
                let c_far = D2D1_COLOR_F {
                    r: 0.94,
                    g: 0.72,
                    b: 0.16,
                    a: 0.54,
                };
                let c_por = D2D1_COLOR_F {
                    r: 0.95,
                    g: 0.48,
                    b: 0.18,
                    a: 0.62,
                };
                let c_bad = D2D1_COLOR_F {
                    r: 0.90,
                    g: 0.25,
                    b: 0.28,
                    a: 0.72,
                };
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
                        let vx = if flipped {
                            STABILITY_GRID_W - 1 - gx
                        } else {
                            gx
                        };
                        let vy = if flipped {
                            STABILITY_GRID_H - 1 - gy
                        } else {
                            gy
                        };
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
                let vis_ax = if flipped {
                    tw_mm - cfg.tablet_area.x
                } else {
                    cfg.tablet_area.x
                };
                let vis_ay = if flipped {
                    th_mm - cfg.tablet_area.y
                } else {
                    cfg.tablet_area.y
                };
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
                    D2D_RECT_F {
                        left: leg_x,
                        top: dy,
                        right: diag_card.right - 12.0,
                        bottom: dy + 18.0,
                    },
                    b_text,
                );
                let legend = [
                    (
                        "Optimal (0% drops)",
                        D2D1_COLOR_F {
                            r: 0.25,
                            g: 0.82,
                            b: 0.60,
                            a: 0.85,
                        },
                    ),
                    (
                        "Good (<1% drops)",
                        D2D1_COLOR_F {
                            r: 0.58,
                            g: 0.84,
                            b: 0.34,
                            a: 0.85,
                        },
                    ),
                    (
                        "Fair (1-3% drops)",
                        D2D1_COLOR_F {
                            r: 0.94,
                            g: 0.72,
                            b: 0.16,
                            a: 0.85,
                        },
                    ),
                    (
                        "Poor (3-8% drops)",
                        D2D1_COLOR_F {
                            r: 0.95,
                            g: 0.48,
                            b: 0.18,
                            a: 0.85,
                        },
                    ),
                    (
                        "Bad (>8% drops)",
                        D2D1_COLOR_F {
                            r: 0.90,
                            g: 0.25,
                            b: 0.28,
                            a: 0.90,
                        },
                    ),
                ];
                let mut ly = dy + 22.0;
                for (lbl, col) in legend {
                    unsafe {
                        if let Ok(br) = rt.CreateSolidColorBrush(&col, None) {
                            rt.FillRectangle(
                                &D2D_RECT_F {
                                    left: leg_x,
                                    top: ly + 4.0,
                                    right: leg_x + 10.0,
                                    bottom: ly + 14.0,
                                },
                                &br,
                            );
                        }
                    }
                    draw_text(
                        rt,
                        lbl,
                        &self.fmt_small,
                        D2D_RECT_F {
                            left: leg_x + 16.0,
                            top: ly,
                            right: diag_card.right - 12.0,
                            bottom: ly + 18.0,
                        },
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

        // Active-area input error logger toggle
        self.draw_setting_toggle_row(
            rt,
            diag_card.left + 16.0,
            diag_card.right - 16.0,
            dy,
            "Log input errors",
            cfg.safe_zone.area_drop_alert,
            HitAction::ToggleAreaDropAlert,
            b_sec,
            b_border,
            b_accent,
            b_surface,
        );
        draw_text(
            rt,
            "~0.00002 ms overhead",
            &self.fmt_small,
            D2D_RECT_F {
                left: diag_card.left + 58.0,
                top: dy + 23.0,
                right: diag_card.right - 16.0,
                bottom: dy + 40.0,
            },
            b_hint,
        );

        y = diag_card.bottom + 12.0;

        // Card 3: Active Area Drop Log (grouped by Critical / Warning / Info)
        let dlog = self.state.drop_log.lock().clone();
        let crit: Vec<_> = dlog
            .spots
            .iter()
            .filter(|s| s.severity() == DropSeverity::Critical)
            .collect();
        let warn: Vec<_> = dlog
            .spots
            .iter()
            .filter(|s| s.severity() == DropSeverity::Warning)
            .collect();
        let info: Vec<_> = dlog
            .spots
            .iter()
            .filter(|s| s.severity() == DropSeverity::Info)
            .collect();
        let mut log_rows_h = 0.0f32;
        if dlog.spots.is_empty() {
            log_rows_h = 26.0;
        } else {
            if !crit.is_empty() {
                log_rows_h += 22.0 + crit.len().min(6) as f32 * 22.0 + 4.0;
            }
            if !warn.is_empty() {
                log_rows_h += 22.0 + warn.len().min(6) as f32 * 22.0 + 4.0;
            }
            if !info.is_empty() {
                log_rows_h += 22.0 + info.len().min(6) as f32 * 22.0 + 4.0;
            }
        }
        let log_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 48.0 + log_rows_h + 8.0,
        };
        draw_section_divider(rt, log_card.left, log_card.right, log_card.top - 6.0, b_hairline);

        let log_title = if dlog.total_drops > 0 {
            format!("Input Error Log ({})", dlog.total_drops)
        } else {
            "Input Error Log".to_string()
        };
        draw_text(
            rt,
            &log_title,
            &self.fmt_heading,
            D2D_RECT_F {
                left: log_card.left + 16.0,
                top: log_card.top + 11.0,
                right: log_card.left + 210.0,
                bottom: log_card.top + 37.0,
            },
            b_text,
        );
        if !dlog.spots.is_empty() {
            let _ = self.draw_pill_button(
                rt,
                log_card.right - 92.0,
                log_card.top + 11.0,
                76.0,
                24.0,
                "Clear Log",
                false,
                HitAction::ClearDropLog,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        }

        let mut ry = log_card.top + 44.0;
        if dlog.spots.is_empty() {
            let empty_txt = if cfg.safe_zone.area_drop_alert {
                "No input errors logged"
            } else {
                "Enable 'Log input errors' above to record errors"
            };
            draw_text(
                rt,
                empty_txt,
                &self.fmt_small,
                D2D_RECT_F {
                    left: log_card.left + 16.0,
                    top: ry,
                    right: log_card.right - 16.0,
                    bottom: ry + 20.0,
                },
                b_hint,
            );
        } else {
            let crit_col = D2D1_COLOR_F {
                r: 0.90,
                g: 0.28,
                b: 0.30,
                a: 0.95,
            };
            let warn_col = D2D1_COLOR_F {
                r: 0.95,
                g: 0.65,
                b: 0.18,
                a: 0.95,
            };
            let info_col = D2D1_COLOR_F {
                r: 0.56,
                g: 0.56,
                b: 0.60,
                a: 0.90,
            };
            let groups: [(&str, D2D1_COLOR_F, &[&crate::pipeline::DropSpotEntry]); 3] = [
                ("Critical (consistent bad spot)", crit_col, &crit),
                ("Warning", warn_col, &warn),
                ("Info (isolated)", info_col, &info),
            ];
            for (g_lbl, g_col, list) in groups {
                if list.is_empty() {
                    continue;
                }
                draw_text(
                    rt,
                    g_lbl,
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: log_card.left + 16.0,
                        top: ry,
                        right: log_card.right - 16.0,
                        bottom: ry + 18.0,
                    },
                    b_sec,
                );
                ry += 20.0;
                for s in list.iter().take(6) {
                    let dot = D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: log_card.left + 22.0,
                            y: ry + 9.0,
                        },
                        radiusX: 3.0,
                        radiusY: 3.0,
                    };
                    unsafe {
                        if let Ok(br) = rt.CreateSolidColorBrush(&g_col, None) {
                            rt.FillEllipse(&dot, &br);
                        }
                    }
                    let line = if s.count >= 4 {
                        format!(
                            "Spot ({:.0}, {:.0} mm)   {} drops   max {:.1} ms (normal {:.1} ms)",
                            s.x_mm, s.y_mm, s.count, s.max_dt_ms, s.baseline_ms
                        )
                    } else if s.count > 1 {
                        format!(
                            "Spot ({:.0}, {:.0} mm)   {} drops   max {:.1} ms",
                            s.x_mm, s.y_mm, s.count, s.max_dt_ms
                        )
                    } else {
                        format!(
                            "Isolated drop at ({:.0}, {:.0} mm)   {:.1} ms",
                            s.x_mm, s.y_mm, s.max_dt_ms
                        )
                    };
                    draw_text(
                        rt,
                        &line,
                        &self.fmt_small,
                        D2D_RECT_F {
                            left: log_card.left + 34.0,
                            top: ry,
                            right: log_card.right - 16.0,
                            bottom: ry + 20.0,
                        },
                        b_text,
                    );
                    ry += 22.0;
                }
                ry += 4.0;
            }
        }

        y = log_card.bottom + 12.0;

        // Card 4: Lifecycle Event Log (0 ns HID cost; handy for GitHub issue reports)
        let evs: Vec<String> = self.state.event_log.lock().iter().cloned().collect();
        let show_evs: Vec<&String> = evs.iter().rev().take(10).collect();
        let ev_rows_h = if show_evs.is_empty() {
            22.0
        } else {
            show_evs.len() as f32 * 18.0 + 4.0
        };
        let ev_card = D2D_RECT_F {
            left: body.left,
            top: y,
            right: body.right,
            bottom: y + 48.0 + ev_rows_h + 8.0,
        };
        draw_section_divider(rt, ev_card.left, ev_card.right, ev_card.top - 6.0, b_hairline);

        draw_text(
            rt,
            "Event Log",
            &self.fmt_heading,
            D2D_RECT_F {
                left: ev_card.left + 16.0,
                top: ev_card.top + 11.0,
                right: ev_card.left + 180.0,
                bottom: ev_card.top + 37.0,
            },
            b_text,
        );
        if !evs.is_empty() {
            let _ = self.draw_pill_button(
                rt,
                ev_card.right - 158.0,
                ev_card.top + 11.0,
                76.0,
                24.0,
                "Copy Log",
                false,
                HitAction::CopyEventLog,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
            let _ = self.draw_pill_button(
                rt,
                ev_card.right - 76.0,
                ev_card.top + 11.0,
                60.0,
                24.0,
                "Clear",
                false,
                HitAction::ClearEventLog,
                b_hover,
                b_border,
                b_accent,
                b_text,
                b_sec,
            );
        }
        let mut ey = ev_card.top + 44.0;
        if show_evs.is_empty() {
            draw_text(
                rt,
                "No events logged",
                &self.fmt_small,
                D2D_RECT_F {
                    left: ev_card.left + 16.0,
                    top: ey,
                    right: ev_card.right - 16.0,
                    bottom: ey + 18.0,
                },
                b_hint,
            );
        } else {
            for line in show_evs {
                draw_text(
                    rt,
                    line,
                    &self.fmt_small,
                    D2D_RECT_F {
                        left: ev_card.left + 16.0,
                        top: ey,
                        right: ev_card.right - 16.0,
                        bottom: ey + 18.0,
                    },
                    b_sec,
                );
                ey += 18.0;
            }
        }

        unsafe {
            rt.PopAxisAlignedClip();
        }
        clip_hit_rects(&mut self.hits, content_hits_start, body);
        let view_h = (body.bottom - body.top).max(1.0);
        let content_h = ev_card.bottom - (body.top - self.diag_scroll_y);
        let max_scroll = (content_h - view_h).max(0.0);
        self.diag_scroll_max = max_scroll;
        self.scrollbar_geom = draw_scroll_indicator(
            rt,
            body,
            self.diag_scroll_y,
            max_scroll,
            b_hover,
            b_sec,
            ScrollTarget::Diagnostics,
        );
        if self.diag_scroll_y > max_scroll {
            self.diag_scroll_y = max_scroll;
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
        let hovered = matches!(self.active_slider, ActiveSlider::None)
            && self.drag_mode == AreaDragMode::None
            && pt_in_rect(self.mouse_x, self.mouse_y, r);
        let pressed = hovered && self.mouse_down;
        let draw_r = if pressed {
            D2D_RECT_F {
                left: r.left,
                top: r.top + 0.5,
                right: r.right,
                bottom: r.bottom + 0.5,
            }
        } else {
            r
        };
        if hovered || active {
            draw_round_fill(rt, draw_r, 6.0, b_hover);
        }
        draw_round_stroke(
            rt,
            draw_r,
            6.0,
            if active || pressed {
                b_accent
            } else {
                b_border
            },
            1.0,
        );
        draw_text(
            rt,
            label,
            &self.fmt_body_center,
            draw_r,
            if active || hovered { b_text } else { b_sec },
        );
        self.hits.push(HitRect { rect: r, action });
        x + w
    }

    fn on_lbutton_down(&mut self, x: f32, y: f32) {
        self.mouse_x = x;
        self.mouse_y = y;
        self.mouse_down = true;
        self.hover_since = None;
        self.tooltip_shown = false;
        unsafe {
            let _ = SetCapture(self.hwnd);
        }

        // Commit/clear any open text input when clicking elsewhere
        let had_focus = self.editing_field.is_some()
            || self.naming_preset
            || self.searching_plugins
            || self.adding_repo;
        let preset_naming_control = self.hits.iter().rev().any(|h| {
            pt_in_rect(x, y, h.rect)
                && matches!(
                    h.action,
                    HitAction::CommitPresetSave | HitAction::PresetNameInput
                )
        });
        let repo_input_control = self.hits.iter().rev().any(|h| {
            pt_in_rect(x, y, h.rect) && matches!(h.action, HitAction::RepoNameInput)
        });

        if self.editing_field.is_some() {
            self.commit_numeric_edit();
        }
        if self.naming_preset && !preset_naming_control {
            self.naming_preset = false;
            self.preset_name_text.clear();
        }
        if self.searching_plugins {
            self.searching_plugins = false;
        }
        if self.adding_repo && !repo_input_control {
            self.adding_repo = false;
            self.repo_input_text.clear();
        }

        if let Some(sb) = self.scrollbar_geom {
            if pt_in_rect(x, y, sb.hit_rect) {
                self.active_slider = ActiveSlider::Scrollbar {
                    target: sb.target,
                    track_top: sb.track_top,
                    track_h: sb.track_h,
                    thumb_h: sb.thumb_h,
                    max_scroll: sb.max_scroll,
                };
                self.update_scrollbar_drag(
                    sb.target,
                    sb.track_top,
                    sb.track_h,
                    sb.thumb_h,
                    sb.max_scroll,
                    y,
                );
                self.render();
                return;
            }
        }

        if self.preset_menu_open {
            let hit_popover = self.hits.iter().rev().any(|h| {
                pt_in_rect(x, y, h.rect)
                    && matches!(
                        h.action,
                        HitAction::OpenPresetMenu
                            | HitAction::PresetPopoverBg
                            | HitAction::LoadPreset(_)
                            | HitAction::OverwritePreset(_)
                            | HitAction::DeletePreset(_)
                            | HitAction::StartSavePreset
                    )
            });
            if !hit_popover {
                self.preset_menu_open = false;
                self.render();
                return;
            }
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
            || self.preset_menu_open
            || self.searching_plugins
            || self.adding_repo
            || self.drag_mode != AreaDragMode::None
            || !matches!(self.active_slider, ActiveSlider::None);
        if self.editing_field.is_some() {
            self.commit_numeric_edit();
        }
        self.naming_preset = false;
        self.preset_menu_open = false;
        self.preset_name_text.clear();
        self.searching_plugins = false;
        self.adding_repo = false;
        self.repo_input_text.clear();
        self.drag_mode = AreaDragMode::None;
        self.snap_guide_x = None;
        self.snap_guide_y = None;
        self.active_slider = ActiveSlider::None;
        self.mouse_down = false;
        self.pending_menu = None;
        unsafe {
            let _ = ReleaseCapture();
        }
        if had {
            self.render();
        }
    }

    fn hit_test_canvas(&self, x: f32, y: f32, g: CanvasGeom) -> Option<AreaDragMode> {
        let cfg = self.state.config.read();
        if self.area_view == AreaView::Display {
            let cx = g.tablet_rect.left + (cfg.display_area.x - g.origin_x) * g.scale;
            let cy = g.tablet_rect.top + (cfg.display_area.y - g.origin_y) * g.scale;
            let hw = cfg.display_area.width * g.scale * 0.5;
            let hh = cfg.display_area.height * g.scale * 0.5;
            if (x - cx).abs() <= hw && (y - cy).abs() <= hh {
                return Some(AreaDragMode::Move);
            }
            return None;
        }

        let flipped = cfg.flip_tablet_preview;
        let vis_x_mm = if flipped {
            g.tablet_w_mm - cfg.tablet_area.x
        } else {
            cfg.tablet_area.x
        };
        let vis_y_mm = if flipped {
            g.tablet_h_mm - cfg.tablet_area.y
        } else {
            cfg.tablet_area.y
        };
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
            ActiveSlider::Scrollbar {
                target,
                track_top,
                track_h,
                thumb_h,
                max_scroll,
            } => {
                self.update_scrollbar_drag(target, track_top, track_h, thumb_h, max_scroll, y);
                self.render();
                return;
            }
            ActiveSlider::TipThreshold => {
                if let Some(h) = self
                    .hits
                    .iter()
                    .find(|h| matches!(h.action, HitAction::StartTipSlider { .. }))
                {
                    let frac =
                        ((x - h.rect.left) / (h.rect.right - h.rect.left).max(1.0)).clamp(0.0, 1.0);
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
            ActiveSlider::RfSlider {
                kind,
                track_x,
                track_w,
            } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                let mut cfg = self.state.config.write();
                match kind {
                    0 => cfg.radial_follow.inner_radius_mm = ((frac * 5.0) * 20.0).round() / 20.0,
                    1 => {
                        cfg.radial_follow.outer_radius_mm =
                            ((0.5 + frac * 14.5) * 10.0).round() / 10.0
                    }
                    _ => {
                        cfg.radial_follow.smoothing = ((0.05 + frac * 0.95) * 100.0).round() / 100.0
                    }
                }
                drop(cfg);
                self.state.update_snapshot();
                self.render();
                return;
            }
            ActiveSlider::SgMaxJump { track_x, track_w } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                self.state.config.write().spike_guard.max_jump_mm = (10.0 + frac * 110.0).round();
                self.state.update_snapshot();
                self.render();
                return;
            }
            ActiveSlider::DrTrigger { track_x, track_w } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                self.state.config.write().drop_rescue.trigger_ms =
                    ((1.2 + frac * 2.8) * 10.0).round() / 10.0;
                self.state.update_snapshot();
                self.render();
                return;
            }
            ActiveSlider::OverlaySlider {
                kind,
                track_x,
                track_w,
            } => {
                let frac = ((x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                {
                    let mut cfg = self.state.config.write();
                    match kind {
                        0 => {
                            cfg.overlay.trail_length_ms =
                                ((frac * 2000.0 / 50.0).round() * 50.0) as u32
                        }
                        1 => cfg.overlay.trail_width = ((1.0 + frac * 11.0) * 2.0).round() / 2.0,
                        2 => cfg.overlay.border_width = ((frac * 8.0) * 2.0).round() / 2.0,
                        3 => cfg.overlay.bg_opacity = (frac * 255.0).round() as u8,
                        _ => cfg.overlay.border_opacity = (frac * 255.0).round() as u8,
                    }
                }
                self.state.update_snapshot();
                self.render();
                return;
            }
            ActiveSlider::NumericScrub {
                field,
                start_x,
                start_val,
                dragged,
            } => {
                let dx = x - start_x;
                if !dragged && dx.abs() < 4.0 {
                    return;
                }
                if !dragged {
                    self.editing_field = None;
                    self.push_undo();
                    self.active_slider = ActiveSlider::NumericScrub {
                        field,
                        start_x,
                        start_val,
                        dragged: true,
                    };
                }
                let steps = (dx / 10.0).trunc();
                let step_size = if self.area_view == AreaView::Tablet {
                    1.0
                } else {
                    10.0
                };
                let target = start_val + steps * step_size;
                if self.area_view == AreaView::Tablet {
                    let (tw, th) = self.tablet_dims_mm();
                    let aspect = self.target_monitor_aspect();
                    let mut cfg = self.state.config.write();
                    match field {
                        NumericField::Width => {
                            cfg.tablet_area.width = target.clamp(5.0, tw);
                            if cfg.lock_aspect_ratio {
                                cfg.tablet_area.height =
                                    (cfg.tablet_area.width / aspect).clamp(5.0, th);
                            }
                        }
                        NumericField::Height => {
                            cfg.tablet_area.height = target.clamp(5.0, th);
                            if cfg.lock_aspect_ratio {
                                cfg.tablet_area.width =
                                    (cfg.tablet_area.height * aspect).clamp(5.0, tw);
                            }
                        }
                        NumericField::PosX => {
                            cfg.tablet_area.x = target.clamp(0.0, tw);
                        }
                        NumericField::PosY => {
                            cfg.tablet_area.y = target.clamp(0.0, th);
                        }
                        NumericField::Rotation => {
                            cfg.tablet_area.rotation = target.clamp(-180.0, 180.0);
                        }
                    }
                } else {
                    let vd = crate::input::get_virtual_desktop();
                    let mut cfg = self.state.config.write();
                    match field {
                        NumericField::Width => {
                            cfg.display_area.width = target.clamp(50.0, vd.width as f32);
                        }
                        NumericField::Height => {
                            cfg.display_area.height = target.clamp(50.0, vd.height as f32);
                        }
                        NumericField::PosX => {
                            cfg.display_area.x = target.clamp(0.0, vd.width as f32);
                        }
                        NumericField::PosY => {
                            cfg.display_area.y = target.clamp(0.0, vd.height as f32);
                        }
                        NumericField::Rotation => {}
                    }
                }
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
                if !self.drag_pushed_undo
                    && ((x - self.drag_start_x).abs() > 1.0 || (y - self.drag_start_y).abs() > 1.0)
                {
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
                    let (min_x, max_x, min_y, max_y) = if cfg.safe_zone.enabled
                        && cfg.safe_zone.has_margins()
                    {
                        let lo_x = cfg.safe_zone.margin_left_mm + hw;
                        let hi_x = (g.tablet_w_mm - cfg.safe_zone.margin_right_mm - hw).max(lo_x);
                        let lo_y = cfg.safe_zone.margin_top_mm + hh;
                        let hi_y = (g.tablet_h_mm - cfg.safe_zone.margin_bottom_mm - hh).max(lo_y);
                        (lo_x, hi_x, lo_y, hi_y)
                    } else {
                        (
                            hw,
                            (g.tablet_w_mm - hw).max(hw),
                            hh,
                            (g.tablet_h_mm - hh).max(hh),
                        )
                    };
                    let mut nx = (self.drag_orig_x + dx_u * flip_sign).clamp(min_x, max_x);
                    let mut ny = (self.drag_orig_y + dy_u * flip_sign).clamp(min_y, max_y);

                    let center_x = g.tablet_w_mm * 0.5;
                    let center_y = g.tablet_h_mm * 0.5;
                    if cfg.grid_snap {
                        let (step_x, step_y) = tablet_grid_steps_mm(
                            g.tablet_w_mm,
                            cfg.tablet_area.width,
                            cfg.tablet_area.height,
                        );
                        let k_min_x = ((min_x - center_x) / step_x).ceil();
                        let k_max_x = ((max_x - center_x) / step_x).floor();
                        nx = if k_min_x <= k_max_x {
                            let k = ((nx - center_x) / step_x).round().clamp(k_min_x, k_max_x);
                            center_x + k * step_x
                        } else {
                            nx.clamp(min_x, max_x)
                        };
                        let k_min_y = ((min_y - center_y) / step_y).ceil();
                        let k_max_y = ((max_y - center_y) / step_y).floor();
                        ny = if k_min_y <= k_max_y {
                            let k = ((ny - center_y) / step_y).round().clamp(k_min_y, k_max_y);
                            center_y + k * step_y
                        } else {
                            ny.clamp(min_y, max_y)
                        };
                        if (nx - center_x).abs() < 0.01 {
                            self.snap_guide_x = Some(g.tablet_rect.left + center_x * g.scale);
                        }
                        if (ny - center_y).abs() < 0.01 {
                            self.snap_guide_y = Some(g.tablet_rect.top + center_y * g.scale);
                        }
                    } else {
                        // Magnetic center alignment guides (snap within 2.2 mm)
                        if (nx - center_x).abs() < 2.2 {
                            nx = center_x;
                            self.snap_guide_x = Some(g.tablet_rect.left + center_x * g.scale);
                        }
                        if (ny - center_y).abs() < 2.2 {
                            ny = center_y;
                            self.snap_guide_y = Some(g.tablet_rect.top + center_y * g.scale);
                        }
                    }
                    cfg.tablet_area.x = nx;
                    cfg.tablet_area.y = ny;
                } else {
                    let hw = cfg.display_area.width * 0.5;
                    let hh = cfg.display_area.height * 0.5;
                    let min_x = g.origin_x + hw;
                    let max_x = (g.origin_x + g.tablet_w_mm - hw).max(min_x);
                    let min_y = g.origin_y + hh;
                    let max_y = (g.origin_y + g.tablet_h_mm - hh).max(min_y);
                    let mut nx = (self.drag_orig_x + dx_u).clamp(min_x, max_x);
                    let mut ny = (self.drag_orig_y + dy_u).clamp(min_y, max_y);

                    // Snap to any monitor center within 18px
                    let vd = crate::input::get_virtual_desktop();
                    let mons = self.state.monitors.read();
                    for m in mons.iter() {
                        let mcx = (m.left - vd.left) as f32 + m.width as f32 * 0.5;
                        let mcy = (m.top - vd.top) as f32 + m.height as f32 * 0.5;
                        if (nx - mcx).abs() < 18.0 {
                            nx = mcx;
                            self.snap_guide_x =
                                Some(g.tablet_rect.left + (mcx - g.origin_x) * g.scale);
                        }
                        if (ny - mcy).abs() < 18.0 {
                            ny = mcy;
                            self.snap_guide_y =
                                Some(g.tablet_rect.top + (mcy - g.origin_y) * g.scale);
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
        let hover_idx = self.hits.iter().rposition(|h| pt_in_rect(x, y, h.rect));
        if hover_idx != self.last_hover_idx {
            self.last_hover_idx = hover_idx;
            self.hover_since = hover_idx.map(|_| std::time::Instant::now());
            self.tooltip_shown = false;
            self.render();
        }
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_mouse_leave = false;
        self.mouse_down = false;
        self.mouse_x = -1.0;
        self.mouse_y = -1.0;
        if self.last_hover_idx.is_some() {
            self.last_hover_idx = None;
            self.hover_since = None;
            self.tooltip_shown = false;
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
            mirror_x: cfg.mirror_x,
            mirror_y: cfg.mirror_y,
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
            cfg.mirror_x = prev.mirror_x;
            cfg.mirror_y = prev.mirror_y;
        }
        self.state.update_snapshot();
        self.state.save_config();
        self.render();
    }

    fn main_monitor_orientation(&self) -> u32 {
        let vd = crate::input::get_virtual_desktop();
        let mons = self.state.monitors.read();
        let cfg = self.state.config.read();
        let main_idx = resolve_main_monitor_index(&cfg, &mons, vd);
        mons.get(main_idx).map(|m| m.orientation_deg).unwrap_or(0)
    }

    fn rotate_main_monitor(&mut self, target_deg: u32, snap_display_if_full: bool) {
        let (mon_idx, dev_name, was_full_main) = {
            let vd = crate::input::get_virtual_desktop();
            let mons = self.state.monitors.read();
            let cfg = self.state.config.read();
            let main_idx = resolve_main_monitor_index(&cfg, &mons, vd);
            let Some(m) = mons.get(main_idx) else {
                return;
            };
            let cx = (m.left - vd.left) as f32 + m.width as f32 * 0.5;
            let cy = (m.top - vd.top) as f32 + m.height as f32 * 0.5;
            let is_full = (cfg.display_area.width - m.width as f32).abs() < 2.0
                && (cfg.display_area.height - m.height as f32).abs() < 2.0
                && (cfg.display_area.x - cx).abs() < 2.0
                && (cfg.display_area.y - cy).abs() < 2.0;
            (main_idx, m.device_name.clone(), is_full)
        };
        match crate::input::set_monitor_rotation(&dev_name, target_deg) {
            Ok(true) => {
                self.state.refresh_monitors();
                self.state.log_event(format!(
                    "Rotated Display {} to {} deg",
                    mon_idx + 1,
                    target_deg % 360
                ));
                if snap_display_if_full && was_full_main {
                    let vd = crate::input::get_virtual_desktop();
                    let mons = self.state.monitors.read();
                    if let Some(m) = mons.get(mon_idx) {
                        let mut cfg = self.state.config.write();
                        cfg.display_area.width = m.width as f32;
                        cfg.display_area.height = m.height as f32;
                        cfg.display_area.x = (m.left - vd.left) as f32 + m.width as f32 * 0.5;
                        cfg.display_area.y = (m.top - vd.top) as f32 + m.height as f32 * 0.5;
                    }
                }
                self.state.update_snapshot();
                self.state.save_config();
                self.render();
            }
            Ok(false) => {}
            Err(e) => {
                self.state.log_event(format!(
                    "Failed to rotate Display {} to {} deg: {}",
                    mon_idx + 1,
                    target_deg % 360,
                    e
                ));
            }
        }
    }

    fn commit_preset_save(&mut self) {
        self.naming_preset = false;
        let raw_name = self.preset_name_text.trim().to_string();
        self.preset_name_text.clear();
        let main_rot = self.main_monitor_orientation();
        {
            let mut cfg = self.state.config.write();
            let name = if raw_name.is_empty() {
                format!(
                    "{:.0}x{:.0}mm",
                    cfg.tablet_area.width, cfg.tablet_area.height
                )
            } else {
                raw_name
            };
            let new_preset = AreaPreset {
                name: name.clone(),
                tablet_area: cfg.tablet_area.clone(),
                display_area: Some(cfg.display_area.clone()),
                lock_aspect_ratio: cfg.lock_aspect_ratio,
                monitor_index: cfg.monitor_index,
                mirror_x: cfg.mirror_x,
                mirror_y: cfg.mirror_y,
                monitor_rotation: Some(main_rot),
            };
            if let Some(existing) = cfg
                .presets
                .iter_mut()
                .find(|p| p.name.eq_ignore_ascii_case(&name))
            {
                *existing = new_preset;
            } else {
                cfg.presets.push(new_preset);
            }
        }
        self.state.save_config();
    }

    fn set_ui_zoom(&mut self, next_zoom: f32) {
        let z = ((next_zoom * 20.0).round() / 20.0).clamp(0.75, 1.50);
        self.state.config.write().ui_zoom = z;
        self.state.save_config();
        let sys_dpi = unsafe { GetDpiForWindow(self.hwnd).max(96) as f32 };
        self.dpi = sys_dpi * z;
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        self.width = ((rc.right - rc.left).max(1) as f32 * 96.0 / self.dpi).max(1.0);
        self.height = ((rc.bottom - rc.top).max(1) as f32 * 96.0 / self.dpi).max(1.0);
        if let Some(rt) = &self.rt {
            unsafe {
                rt.SetDpi(self.dpi, self.dpi);
            }
        }
        self.render();
    }

    fn step_ui_zoom(&mut self, dir: i8) {
        if dir == 0 {
            self.set_ui_zoom(1.0);
            return;
        }
        let cur = self.state.config.read().ui_zoom;
        let next = if dir > 0 { cur + 0.10 } else { cur - 0.10 };
        self.set_ui_zoom(next);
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
        if self.tab == Tab::Area && self.area_view == AreaView::Display {
            if let Some(g) = self.canvas_geom {
                if pt_in_rect(x, y, g.canvas_box) {
                    let vd = crate::input::get_virtual_desktop();
                    let mons = self.state.monitors.read().clone();
                    let (hide_non_main, main_idx) = {
                        let c = self.state.config.read();
                        (
                            c.hide_non_main_monitors,
                            resolve_main_monitor_index(&c, &mons, vd),
                        )
                    };
                    for m in &mons {
                        if hide_non_main && m.index != main_idx {
                            continue;
                        }
                        let mx = g.tablet_rect.left
                            + ((m.left - vd.left) as f32 - g.origin_x) * g.scale;
                        let my = g.tablet_rect.top
                            + ((m.top - vd.top) as f32 - g.origin_y) * g.scale;
                        let mw = m.width as f32 * g.scale;
                        let mh = m.height as f32 * g.scale;
                        if x >= mx && x <= mx + mw && y >= my && y <= my + mh {
                            self.snap_display_to_monitor(m.index as i32);
                            return;
                        }
                    }
                }
            }
        }
        // Treat rapid second clicks on buttons, toggles, and popovers as regular clicks.
        self.on_lbutton_down(x, y);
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
        // Right-click on any card in Input processing -> Input / Plugins -> Hide / Unhide
        if self.tab == Tab::Plugins
            && matches!(self.plugin_view, PluginView::Input | PluginView::Installed)
        {
            let clicked_plugin = self.plugin_card_rects.iter().rev().find_map(|(r, id)| {
                if pt_in_rect(x, y, *r) {
                    Some(id.clone())
                } else {
                    None
                }
            });
            if let Some(pid) = clicked_plugin {
                let already_hidden = self
                    .state
                    .config
                    .read()
                    .hidden_plugins
                    .iter()
                    .any(|h| h == &pid);
                self.context_plugin_id = Some(pid);
                unsafe {
                    let Ok(menu) = CreatePopupMenu() else {
                        return;
                    };
                    let lbl: Vec<u16> = if already_hidden {
                        "Unhide plugin\0"
                    } else {
                        "Hide plugin\0"
                    }
                    .encode_utf16()
                    .collect();
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        CMD_PLUGIN_TOGGLE_HIDE as usize,
                        PCWSTR(lbl.as_ptr()),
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
                return;
            }
        }

        // Right-click on a user-added custom repo chip -> Remove Repo (built-in repos cannot be removed)
        if self.tab == Tab::Plugins && self.plugin_view == PluginView::Browse {
            let clicked_repo = self.hits.iter().rev().find_map(|h| {
                if pt_in_rect(x, y, h.rect) {
                    if let HitAction::SelectPluginRepo(idx) = h.action {
                        return Some(idx);
                    }
                }
                None
            });
            if let Some(idx) = clicked_repo {
                let is_builtin = self
                    .state
                    .config
                    .read()
                    .plugin_repos
                    .get(idx)
                    .map(|r| {
                        r.to_ascii_lowercase()
                            .contains("opentabletdriver/plugin-repository")
                    })
                    .unwrap_or(true);
                if is_builtin {
                    return;
                }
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

        // Right-clicking the preset control opens the same preset menu
        let clicked_preset_menu = self.hits.iter().rev().any(|h| {
            pt_in_rect(x, y, h.rect) && matches!(h.action, HitAction::OpenPresetMenu)
        });
        if clicked_preset_menu {
            self.preset_menu_open = !self.preset_menu_open;
            self.render();
            return;
        }

        if self.tab == Tab::Area {
            let hit_flip = self.hits.iter().rev().any(|h| {
                pt_in_rect(x, y, h.rect) && matches!(h.action, HitAction::ToggleFlipArea)
            });
            if hit_flip {
                let also_flip = self.state.config.read().flip_display_with_area;
                unsafe {
                    let Ok(menu) = CreatePopupMenu() else {
                        return;
                    };
                    let lbl: Vec<u16> = "Also flip display\0".encode_utf16().collect();
                    let flags = MF_STRING | if also_flip { MF_CHECKED } else { MF_UNCHECKED };
                    let _ = AppendMenuW(
                        menu,
                        flags,
                        CMD_CANVAS_ALSO_FLIP_DISPLAY as usize,
                        PCWSTR(lbl.as_ptr()),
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
                return;
            }
        }

        let Some(g) = self.canvas_geom else {
            return;
        };
        if !pt_in_rect(x, y, g.canvas_box) {
            return;
        }
        let (flipped, locked, osu_mon, hide_non_main, main_idx) = {
            let vd = crate::input::get_virtual_desktop();
            let mons = self.state.monitors.read();
            let c = self.state.config.read();
            (
                c.flip_tablet_preview,
                c.area_locked,
                c.osu_playfield_monitor,
                c.hide_non_main_monitors,
                resolve_main_monitor_index(&c, &mons, vd),
            )
        };
        // Detect which monitor was right-clicked in Display view
        let mut clicked_mon: Option<usize> = None;
        if self.area_view == AreaView::Display {
            let vd = crate::input::get_virtual_desktop();
            let mons = self.state.monitors.read();
            for m in mons.iter() {
                if hide_non_main && m.index != main_idx {
                    continue;
                }
                let mx = g.tablet_rect.left + ((m.left - vd.left) as f32 - g.origin_x) * g.scale;
                let my = g.tablet_rect.top + ((m.top - vd.top) as f32 - g.origin_y) * g.scale;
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
                    if hide_non_main && m.index != main_idx {
                        continue;
                    }
                    let lbl: Vec<u16> = format!(
                        "Set to Display {} ({}×{})\0",
                        m.index + 1,
                        m.width,
                        m.height
                    )
                        .encode_utf16()
                        .collect();
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        (CMD_DISPLAY_SET_MON_BASE + m.index as u32) as usize,
                        PCWSTR(lbl.as_ptr()),
                    );
                }
                if !hide_non_main {
                    let all_lbl: Vec<u16> = "Set to Full Desktop\0".encode_utf16().collect();
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        CMD_DISPLAY_SET_ALL as usize,
                        PCWSTR(all_lbl.as_ptr()),
                    );
                }
                if let Some(target_m) = clicked_mon {
                    let osu_lbl: Vec<u16> =
                        format!("Show osu! Playfield (Display {})\0", target_m + 1)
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
                let main_rot = mons
                    .get(main_idx)
                    .map(|m| m.orientation_deg)
                    .unwrap_or(0);
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                let lbl: Vec<u16> = "Flip Display (180°)\0".encode_utf16().collect();
                let flags = MF_STRING | if main_rot == 180 { MF_CHECKED } else { MF_UNCHECKED };
                let _ = AppendMenuW(menu, flags, CMD_DISPLAY_FLIP_180 as usize, PCWSTR(lbl.as_ptr()));
            } else {
                let (aspect_locked, grid_snap) = {
                    let c = self.state.config.read();
                    (c.lock_aspect_ratio, c.grid_snap)
                };
                let asp_lbl: Vec<u16> = "Lock Aspect Ratio\0".encode_utf16().collect();
                let asp_flags = MF_STRING
                    | if aspect_locked {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    };
                let _ = AppendMenuW(
                    menu,
                    asp_flags,
                    CMD_CANVAS_LOCK_ASPECT as usize,
                    PCWSTR(asp_lbl.as_ptr()),
                );

                let grid_lbl: Vec<u16> = "Grid Snap\0".encode_utf16().collect();
                let grid_flags = MF_STRING | if grid_snap { MF_CHECKED } else { MF_UNCHECKED };
                let _ = AppendMenuW(
                    menu,
                    grid_flags,
                    CMD_CANVAS_GRID_SNAP as usize,
                    PCWSTR(grid_lbl.as_ptr()),
                );

                let center_lbl: Vec<u16> = "Center Area\0".encode_utf16().collect();
                let center_flags = MF_STRING
                    | if locked {
                        MF_GRAYED
                    } else {
                        Default::default()
                    };
                let _ = AppendMenuW(
                    menu,
                    center_flags,
                    CMD_CANVAS_CENTER_AREA as usize,
                    PCWSTR(center_lbl.as_ptr()),
                );

                let full_lbl: Vec<u16> = "Use Full Area\0".encode_utf16().collect();
                let _ = AppendMenuW(
                    menu,
                    center_flags,
                    CMD_CANVAS_FULL_AREA as usize,
                    PCWSTR(full_lbl.as_ptr()),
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
        let pending = self.pending_menu.take();
        let was_down = self.mouse_down;
        self.mouse_down = false;
        let prev_slider = std::mem::replace(&mut self.active_slider, ActiveSlider::None);
        let scrub_click = match prev_slider {
            ActiveSlider::NumericScrub {
                field,
                start_val,
                dragged: false,
                ..
            } => Some((field, start_val)),
            _ => None,
        };
        let slider_changed = match prev_slider {
            ActiveSlider::None | ActiveSlider::Scrollbar { .. } => false,
            ActiveSlider::NumericScrub { dragged, .. } => dragged,
            _ => true,
        };
        let changed = self.drag_mode != AreaDragMode::None || slider_changed;
        self.drag_mode = AreaDragMode::None;
        self.snap_guide_x = None;
        self.snap_guide_y = None;
        unsafe {
            let _ = ReleaseCapture();
        }

        if let Some(menu) = pending {
            match menu {
                PendingMenu::Area => self.on_rbutton_up(self.mouse_x, self.mouse_y),
            }
            self.render();
            return;
        }

        if let Some((field, val)) = scrub_click {
            let round = self.state.config.read().round_display_values;
            self.editing_field = Some(field);
            self.editing_text = format_num(val, round);
            self.render();
            return;
        }
        if changed {
            self.state.save_config();
            self.render();
        } else if was_down {
            self.render();
        }
    }

    fn resolve_cursor(&self) -> PCWSTR {
        if self.drag_mode != AreaDragMode::None {
            return IDC_SIZEALL;
        }
        match self.active_slider {
            ActiveSlider::NumericScrub { dragged: true, .. } => return IDC_SIZEWE,
            ActiveSlider::NumericScrub { dragged: false, .. } => return IDC_IBEAM,
            ActiveSlider::None => {}
            _ => return IDC_HAND,
        }
        if let Some(sb) = self.scrollbar_geom {
            if pt_in_rect(self.mouse_x, self.mouse_y, sb.hit_rect) {
                return IDC_HAND;
            }
        }
        if let Some(h) = self
            .hits
            .iter()
            .rev()
            .find(|h| pt_in_rect(self.mouse_x, self.mouse_y, h.rect))
        {
            return match h.action {
                HitAction::FocusNumeric(_) => {
                    if self.state.config.read().area_locked {
                        IDC_ARROW
                    } else {
                        IDC_IBEAM
                    }
                }
                HitAction::FocusPluginSearch
                | HitAction::RepoNameInput
                | HitAction::PresetNameInput => IDC_IBEAM,
                _ => IDC_HAND,
            };
        }
        if self.tab == Tab::Area && !self.state.config.read().area_locked {
            if let Some(g) = self.canvas_geom {
                if self
                    .hit_test_canvas(self.mouse_x, self.mouse_y, g)
                    .is_some()
                {
                    return IDC_SIZEALL;
                }
            }
        }
        IDC_ARROW
    }

    fn cycle_numeric_field(&mut self, reverse: bool) {
        let Some(cur) = self.editing_field else {
            return;
        };
        self.commit_numeric_edit();
        let fields: &[NumericField] = if self.area_view == AreaView::Tablet {
            &[
                NumericField::Width,
                NumericField::Height,
                NumericField::PosX,
                NumericField::PosY,
                NumericField::Rotation,
            ]
        } else {
            &[
                NumericField::Width,
                NumericField::Height,
                NumericField::PosX,
                NumericField::PosY,
            ]
        };
        let pos = fields.iter().position(|&f| f == cur).unwrap_or(0);
        let next_idx = if reverse {
            (pos + fields.len() - 1) % fields.len()
        } else {
            (pos + 1) % fields.len()
        };
        let next = fields[next_idx];
        let cfg = self.state.config.read();
        let area = if self.area_view == AreaView::Tablet {
            &cfg.tablet_area
        } else {
            &cfg.display_area
        };
        let val = match next {
            NumericField::Width => area.width,
            NumericField::Height => area.height,
            NumericField::PosX => area.x,
            NumericField::PosY => area.y,
            NumericField::Rotation => area.rotation,
        };
        self.editing_field = Some(next);
        self.editing_text = format_num(val, cfg.round_display_values);
        drop(cfg);
        self.render();
    }

    fn on_mouse_wheel(&mut self, delta: i16) {
        if self.tab == Tab::Plugins {
            if self.plugin_view == PluginView::Browse {
                self.browse_scroll_y = (self.browse_scroll_y - (delta as f32 / 120.0) * 42.0)
                    .clamp(0.0, self.browse_scroll_max);
            } else if self.plugin_view == PluginView::Input {
                self.input_scroll_y =
                    (self.input_scroll_y - (delta as f32 / 120.0) * 32.0).max(0.0);
            } else {
                self.installed_scroll_y =
                    (self.installed_scroll_y - (delta as f32 / 120.0) * 32.0).max(0.0);
            }
            self.render();
            return;
        }
        if self.tab == Tab::Settings {
            self.settings_scroll_y = (self.settings_scroll_y - (delta as f32 / 120.0) * 32.0)
                .clamp(0.0, self.settings_scroll_max);
            self.render();
            return;
        }
        if self.tab == Tab::Diagnostics {
            self.diag_scroll_y = (self.diag_scroll_y - (delta as f32 / 120.0) * 32.0)
                .clamp(0.0, self.diag_scroll_max);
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
                                cfg.tablet_area.height =
                                    (cfg.tablet_area.width / aspect).clamp(5.0, th);
                            }
                        }
                        NumericField::Height => {
                            cfg.tablet_area.height = (cfg.tablet_area.height + step).clamp(5.0, th);
                            if cfg.lock_aspect_ratio {
                                cfg.tablet_area.width =
                                    (cfg.tablet_area.height * aspect).clamp(5.0, tw);
                            }
                        }
                        NumericField::PosX => {
                            cfg.tablet_area.x = (cfg.tablet_area.x + step).clamp(0.0, tw);
                        }
                        NumericField::PosY => {
                            cfg.tablet_area.y = (cfg.tablet_area.y + step).clamp(0.0, th);
                        }
                        NumericField::Rotation => {
                            cfg.tablet_area.rotation =
                                (cfg.tablet_area.rotation + step).clamp(-180.0, 180.0);
                        }
                    }
                } else {
                    let vd = crate::input::get_virtual_desktop();
                    let dstep = step * 10.0;
                    let mut cfg = self.state.config.write();
                    match f {
                        NumericField::Width => {
                            cfg.display_area.width =
                                (cfg.display_area.width + dstep).clamp(50.0, vd.width as f32);
                        }
                        NumericField::Height => {
                            cfg.display_area.height =
                                (cfg.display_area.height + dstep).clamp(50.0, vd.height as f32);
                        }
                        NumericField::PosX => {
                            cfg.display_area.x =
                                (cfg.display_area.x + dstep).clamp(0.0, vd.width as f32);
                        }
                        NumericField::PosY => {
                            cfg.display_area.y =
                                (cfg.display_area.y + dstep).clamp(0.0, vd.height as f32);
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

    fn update_scrollbar_drag(
        &mut self,
        target: ScrollTarget,
        track_top: f32,
        track_h: f32,
        thumb_h: f32,
        max_scroll: f32,
        y: f32,
    ) {
        let travel = (track_h - thumb_h).max(1.0);
        let frac = ((y - track_top - thumb_h * 0.5) / travel).clamp(0.0, 1.0);
        let value = frac * max_scroll.max(0.0);
        match target {
            ScrollTarget::Input => self.input_scroll_y = value,
            ScrollTarget::Installed => self.installed_scroll_y = value,
            ScrollTarget::Browse => self.browse_scroll_y = value,
            ScrollTarget::Settings => self.settings_scroll_y = value,
            ScrollTarget::Diagnostics => self.diag_scroll_y = value,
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
                        if !cfg
                            .plugin_repos
                            .iter()
                            .any(|r| r.eq_ignore_ascii_case(&repo))
                        {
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
                            cfg.tablet_area.height =
                                (cfg.tablet_area.width / aspect).clamp(5.0, th);
                        }
                    }
                    NumericField::Height => {
                        cfg.tablet_area.height = val.clamp(5.0, th);
                        if cfg.lock_aspect_ratio {
                            cfg.tablet_area.width =
                                (cfg.tablet_area.height * aspect).clamp(5.0, tw);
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
                    NumericField::Width => {
                        cfg.display_area.width = val.clamp(50.0, vd.width as f32)
                    }
                    NumericField::Height => {
                        cfg.display_area.height = val.clamp(50.0, vd.height as f32)
                    }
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
                self.preset_menu_open = false;
                if t == Tab::Diagnostics {
                    self.latency_report.scanned = false;
                }
                if t != Tab::Diagnostics {
                    self.state.diag_active.store(false, Ordering::Relaxed);
                }
                if t != Tab::Plugins {
                    self.state
                        .filter_preview_active
                        .store(false, Ordering::Relaxed);
                }
            }
            HitAction::WindowMinimize => unsafe {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            HitAction::WindowMaximize => {
                let zoomed = unsafe { IsZoomed(self.hwnd).as_bool() };
                unsafe {
                    let _ = ShowWindow(self.hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
                }
            }
            HitAction::WindowClose => unsafe {
                SendMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            HitAction::SwitchAreaView(v) => {
                self.area_view = v;
                self.preset_menu_open = false;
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
            HitAction::ToggleAreaLock => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.area_locked = !cfg.area_locked;
                }
                self.editing_field = None;
                self.editing_text.clear();
                self.state.save_config();
            }
            HitAction::OpenAreaMenu => {
                self.pending_menu = Some(PendingMenu::Area);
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
                self.preset_menu_open = false;
                self.naming_preset = true;
                self.preset_name_text.clear();
            }
            HitAction::OpenPresetMenu => {
                self.naming_preset = false;
                self.preset_menu_open = !self.preset_menu_open;
            }
            HitAction::CommitPresetSave => {
                self.commit_preset_save();
            }
            HitAction::PresetNameInput => {}
            HitAction::PresetPopoverBg => {}
            HitAction::OverwritePreset(idx) => {
                let main_rot = self.main_monitor_orientation();
                {
                    let mut cfg = self.state.config.write();
                    let area = cfg.tablet_area.clone();
                    let d_area = cfg.display_area.clone();
                    let lock = cfg.lock_aspect_ratio;
                    let mon = cfg.monitor_index;
                    let mx = cfg.mirror_x;
                    let my = cfg.mirror_y;
                    if let Some(p) = cfg.presets.get_mut(idx) {
                        p.tablet_area = area;
                        p.display_area = Some(d_area);
                        p.lock_aspect_ratio = lock;
                        p.monitor_index = mon;
                        p.mirror_x = mx;
                        p.mirror_y = my;
                        p.monitor_rotation = Some(main_rot);
                    }
                }
                self.preset_menu_open = false;
                self.state.save_config();
            }
            HitAction::DeletePreset(idx) => {
                let is_empty = {
                    let mut cfg = self.state.config.write();
                    if idx < cfg.presets.len() {
                        cfg.presets.remove(idx);
                    }
                    cfg.presets.is_empty()
                };
                if is_empty {
                    self.preset_menu_open = false;
                }
                self.state.save_config();
            }
            HitAction::LoadPreset(idx) => {
                self.preset_menu_open = false;
                let preset = self.state.config.read().presets.get(idx).cloned();
                if let Some(p) = preset {
                    self.push_undo();
                    {
                        let mut cfg = self.state.config.write();
                        cfg.monitor_index = p.monitor_index;
                        cfg.mirror_x = p.mirror_x;
                        cfg.mirror_y = p.mirror_y;
                        cfg.tablet_area = p.tablet_area;
                        cfg.lock_aspect_ratio = p.lock_aspect_ratio;
                    }
                    if let Some(rot_deg) = p.monitor_rotation {
                        self.rotate_main_monitor(rot_deg, false);
                    }
                    if let Some(da) = p.display_area {
                        self.state.config.write().display_area = da;
                    }
                    self.state.update_snapshot();
                    self.state.save_config();
                }
            }
            HitAction::ToggleFlipArea => {
                self.push_undo();
                let (next, also_flip) = {
                    let mut cfg = self.state.config.write();
                    let next = !(cfg.mirror_x && cfg.mirror_y);
                    cfg.mirror_x = next;
                    cfg.mirror_y = next;
                    (next, cfg.flip_display_with_area)
                };
                if also_flip {
                    self.rotate_main_monitor(if next { 180 } else { 0 }, true);
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::FocusNumeric(field) => {
                let (locked, val) = {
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
                    (cfg.area_locked, val)
                };
                if !locked {
                    self.active_slider = ActiveSlider::NumericScrub {
                        field,
                        start_x: mouse_x,
                        start_val: val,
                        dragged: false,
                    };
                }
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
                if v != PluginView::Input {
                    self.state
                        .filter_preview_active
                        .store(false, Ordering::Relaxed);
                }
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
            HitAction::RepoNameInput => {}
            HitAction::StartAddRepo => {
                self.adding_repo = true;
                self.repo_input_text.clear();
            }
            HitAction::SelectPluginRepo(idx) => {
                self.selected_repo_idx = idx;
                self.browse_scroll_y = 0.0;
            }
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
                    let st = self.repo_state.lock();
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
            HitAction::ToggleRadialFollow => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.radial_follow.enabled = !cfg.radial_follow.enabled;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::StartRfSlider {
                kind,
                track_x,
                track_w,
            } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                {
                    let mut cfg = self.state.config.write();
                    match kind {
                        0 => {
                            cfg.radial_follow.inner_radius_mm = ((frac * 5.0) * 20.0).round() / 20.0
                        }
                        1 => {
                            cfg.radial_follow.outer_radius_mm =
                                ((0.5 + frac * 14.5) * 10.0).round() / 10.0
                        }
                        _ => {
                            cfg.radial_follow.smoothing =
                                ((0.05 + frac * 0.95) * 100.0).round() / 100.0
                        }
                    }
                }
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::RfSlider {
                    kind,
                    track_x,
                    track_w,
                };
            }
            HitAction::ToggleSpikeGuard => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.spike_guard.enabled = !cfg.spike_guard.enabled;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::SetSgEntrySkip(n) => {
                self.state.config.write().spike_guard.entry_skip = n.min(4);
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::StartSgMaxJumpSlider { track_x, track_w } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                self.state.config.write().spike_guard.max_jump_mm = (10.0 + frac * 110.0).round();
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::SgMaxJump { track_x, track_w };
            }
            HitAction::ToggleDropRescue => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.drop_rescue.enabled = !cfg.drop_rescue.enabled;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::StartDrTriggerSlider { track_x, track_w } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                self.state.config.write().drop_rescue.trigger_ms =
                    ((1.2 + frac * 2.8) * 10.0).round() / 10.0;
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::DrTrigger { track_x, track_w };
            }
            HitAction::RunLatencyScan => {
                self.latency_report = diagnostics::run_latency_scan();
            }
            HitAction::ClearSavedMap => {
                self.state.stability.lock().clear_saved();
                {
                    let mut cfg = self.state.config.write();
                    cfg.safe_zone.saved_quality_grid.clear();
                    cfg.safe_zone.margin_left_mm = 0.0;
                    cfg.safe_zone.margin_right_mm = 0.0;
                    cfg.safe_zone.margin_top_mm = 0.0;
                    cfg.safe_zone.margin_bottom_mm = 0.0;
                    cfg.safe_zone.enabled = false;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ClearDropLog => {
                self.state.drop_log.lock().clear();
            }
            HitAction::CopyEventLog => {
                let text = self
                    .state
                    .event_log
                    .lock()
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\r\n");
                copy_to_clipboard(&text);
            }
            HitAction::ClearEventLog => {
                self.state.event_log.lock().clear();
            }
            HitAction::ToggleNativeOverlay => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.overlay.enabled = !cfg.overlay.enabled;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::CopyOverlayUrl => {
                let port = self.state.config.read().overlay.port;
                let url = format!("http://localhost:{}/", port);
                copy_to_clipboard(&url);
                self.overlay_copied_at = Some(std::time::Instant::now());
            }
            HitAction::ApplyOverlayPreset(preset_idx) => {
                {
                    let mut cfg = self.state.config.write();
                    match preset_idx {
                        0 => {
                            // Default (dark monochrome box + white border + trail)
                            cfg.overlay.cursor_color = "#ffffff".into();
                            cfg.overlay.trail_color = "#ffffff".into();
                            cfg.overlay.bg_color = "#000000".into();
                            cfg.overlay.bg_opacity = 204;
                            cfg.overlay.border_color = "#ffffff".into();
                            cfg.overlay.border_opacity = 255;
                            cfg.overlay.border_width = 1.5;
                            cfg.overlay.trail_length_ms = 200;
                            cfg.overlay.trail_width = 2.0;
                            cfg.overlay.trail_smooth = false;
                            cfg.overlay.corners_rounded = false;
                        }
                        1 => {
                            // Cursor only (cursor + trail, no background, no border)
                            cfg.overlay.cursor_color = "#ffffff".into();
                            cfg.overlay.trail_color = "#ffffff".into();
                            cfg.overlay.bg_opacity = 0;
                            cfg.overlay.border_opacity = 0;
                            cfg.overlay.border_width = 0.0;
                            cfg.overlay.trail_length_ms = 200;
                            cfg.overlay.trail_width = 2.0;
                            cfg.overlay.trail_smooth = true;
                            cfg.overlay.corners_rounded = false;
                        }
                        _ => {
                            // Dot only (just the cursor dot, no trail, no background, no border)
                            cfg.overlay.cursor_color = "#ffffff".into();
                            cfg.overlay.trail_color = "#ffffff".into();
                            cfg.overlay.bg_opacity = 0;
                            cfg.overlay.border_opacity = 0;
                            cfg.overlay.border_width = 0.0;
                            cfg.overlay.trail_length_ms = 0;
                            cfg.overlay.trail_width = 2.0;
                            cfg.overlay.trail_smooth = false;
                            cfg.overlay.corners_rounded = false;
                        }
                    }
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::PickOverlayColor(kind) => {
                let cur_hex = {
                    let cfg = self.state.config.read();
                    match kind {
                        0 => cfg.overlay.cursor_color.clone(),
                        1 => cfg.overlay.trail_color.clone(),
                        2 => cfg.overlay.bg_color.clone(),
                        _ => cfg.overlay.border_color.clone(),
                    }
                };
                let (ir, ig, ib) = parse_hex_rgb(&cur_hex).unwrap_or((255, 255, 255));
                let init_cr = COLORREF((ir as u32) | ((ig as u32) << 8) | ((ib as u32) << 16));
                let mut cust_colors = [COLORREF(0x00262424); 16];
                let mut cc = CHOOSECOLORW {
                    lStructSize: size_of::<CHOOSECOLORW>() as u32,
                    hwndOwner: self.hwnd,
                    rgbResult: init_cr,
                    lpCustColors: cust_colors.as_mut_ptr(),
                    Flags: CC_FULLOPEN | CC_RGBINIT,
                    ..Default::default()
                };
                if unsafe { ChooseColorW(&mut cc).as_bool() } {
                    let cr = cc.rgbResult.0;
                    let hex = format!(
                        "#{:02x}{:02x}{:02x}",
                        (cr & 0xFF) as u8,
                        ((cr >> 8) & 0xFF) as u8,
                        ((cr >> 16) & 0xFF) as u8
                    );
                    {
                        let mut cfg = self.state.config.write();
                        match kind {
                            0 => cfg.overlay.cursor_color = hex,
                            1 => cfg.overlay.trail_color = hex,
                            2 => cfg.overlay.bg_color = hex,
                            _ => cfg.overlay.border_color = hex,
                        }
                    }
                    self.state.update_snapshot();
                    self.state.save_config();
                }
            }
            HitAction::StartOverlaySlider {
                kind,
                track_x,
                track_w,
            } => {
                let frac = ((mouse_x - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                {
                    let mut cfg = self.state.config.write();
                    match kind {
                        0 => {
                            cfg.overlay.trail_length_ms =
                                ((frac * 2000.0 / 50.0).round() * 50.0) as u32
                        }
                        1 => cfg.overlay.trail_width = ((1.0 + frac * 11.0) * 2.0).round() / 2.0,
                        2 => cfg.overlay.border_width = ((frac * 8.0) * 2.0).round() / 2.0,
                        3 => cfg.overlay.bg_opacity = (frac * 255.0).round() as u8,
                        _ => cfg.overlay.border_opacity = (frac * 255.0).round() as u8,
                    }
                }
                self.state.update_snapshot();
                self.active_slider = ActiveSlider::OverlaySlider {
                    kind,
                    track_x,
                    track_w,
                };
            }
            HitAction::SetOverlaySmooth(v) => {
                self.state.config.write().overlay.trail_smooth = v;
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::SetOverlayRounded(v) => {
                self.state.config.write().overlay.corners_rounded = v;
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ToggleOverlayAreaOnly => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.overlay.active_area_only = !cfg.overlay.active_area_only;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ToggleOverlayShowPressure => {
                {
                    let mut cfg = self.state.config.write();
                    cfg.overlay.show_pressure = !cfg.overlay.show_pressure;
                }
                self.state.update_snapshot();
                self.state.save_config();
            }
            HitAction::ToggleHiddenPluginsSection => {
                self.show_hidden_plugins = !self.show_hidden_plugins;
            }
            HitAction::ToggleDiagTest => {
                let next = !self.state.diag_active.load(Ordering::Relaxed);
                // Only resets live session counters/cells; saved surface map is never touched here.
                self.state.stability.lock().reset();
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
                        if let Some(desc) =
                            self.plugins_list.iter().find(|d| d.type_name == type_name)
                        {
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
            HitAction::TogglePluginBool {
                type_name,
                prop_name,
            } => {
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
            HitAction::StepZoom(dir) => {
                self.step_ui_zoom(dir);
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
                        if !cfg
                            .custom_accents
                            .iter()
                            .any(|c| c.eq_ignore_ascii_case(&hex))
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
            HitAction::ToggleHideNonMainMonitors => {
                let mut cfg = self.state.config.write();
                cfg.hide_non_main_monitors = !cfg.hide_non_main_monitors;
                drop(cfg);
                self.state.save_config();
            }
            HitAction::SetMainMonitor(idx) => {
                self.snap_display_to_monitor(idx);
            }
            HitAction::RotateMainMonitor(deg) => {
                self.rotate_main_monitor(deg, true);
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
            HitAction::ToggleAutoCheckUpdates => {
                let next = {
                    let mut cfg = self.state.config.write();
                    cfg.auto_check_updates = !cfg.auto_check_updates;
                    cfg.auto_check_updates
                };
                self.state.save_config();
                if next {
                    self.trigger_update_check();
                }
            }
            HitAction::CheckForUpdates => {
                self.trigger_update_check();
            }
            HitAction::InstallUpdate => {
                self.trigger_update_install();
            }
            HitAction::ResetDefaults => {
                let text: Vec<u16> = "Reset all settings to defaults?\n\nThis clears your presets and preferences. This cannot be undone.\0"
                    .encode_utf16()
                    .collect();
                let caption: Vec<u16> = "Reset settings\0".encode_utf16().collect();
                let result = unsafe {
                    MessageBoxW(
                        self.hwnd,
                        PCWSTR(text.as_ptr()),
                        PCWSTR(caption.as_ptr()),
                        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                    )
                };
                if result.0 != IDYES.0 {
                    return;
                }
                *self.state.config.write() = UserConfig::default();
                self.apply_dwm_theme();
                self.state.update_snapshot();
                let _ = self.state.plugin_host.configure_pipeline(&[]);
                self.state.save_config();
            }
        }
    }

    fn trigger_update_check(&self) {
        {
            let mut st = self.update_status.lock();
            if matches!(*st, UpdateStatus::Checking | UpdateStatus::Downloading) {
                return;
            }
            *st = UpdateStatus::Checking;
        }
        self.update_dirty.store(true, Ordering::Release);
        let status = self.update_status.clone();
        let dirty = self.update_dirty.clone();
        std::thread::spawn(move || {
            let next = match updater::check_latest_release() {
                Ok(Some(info)) => UpdateStatus::Available(info),
                Ok(None) => UpdateStatus::UpToDate,
                Err(e) => UpdateStatus::Error(e),
            };
            *status.lock() = next;
            dirty.store(true, Ordering::Release);
        });
    }

    fn trigger_update_install(&self) {
        let info = {
            let mut st = self.update_status.lock();
            let UpdateStatus::Available(info) = st.clone() else {
                return;
            };
            *st = UpdateStatus::Downloading;
            info
        };
        self.update_dirty.store(true, Ordering::Release);
        let status = self.update_status.clone();
        let dirty = self.update_dirty.clone();
        let exit_now = self.update_exit_now.clone();
        std::thread::spawn(move || match updater::download_and_apply_update(&info) {
                Ok(()) => {
                    exit_now.store(true, Ordering::Release);
                }
                Err(e) => {
                    *status.lock() = UpdateStatus::Error(e);
                    dirty.store(true, Ordering::Release);
                }
        });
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
                    size: D2D_SIZE_F {
                        width: r,
                        height: r,
                    },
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
                let tip = D2D_POINT_2F {
                    x: end.x - 3.3,
                    y: end.y,
                };
                let top_v = D2D_POINT_2F {
                    x: end.x + 0.6,
                    y: end.y - 2.3,
                };
                let bot_v = D2D_POINT_2F {
                    x: end.x + 0.6,
                    y: end.y + 2.3,
                };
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

fn draw_mirror_icon(
    rt: &ID2D1HwndRenderTarget,
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let x0 = cx.round() + 0.5;
    unsafe {
        // Dashed vertical center axis snapped to pixel center for crispness
        for (y0, y1) in [(-6.5, -3.5), (-1.5, 1.5), (3.5, 6.5)] {
            rt.DrawLine(
                D2D_POINT_2F { x: x0, y: cy + y0 },
                D2D_POINT_2F { x: x0, y: cy + y1 },
                brush,
                1.2,
                None,
            );
        }
        // Left filled right-angled triangle
        if let Ok(left_geo) = factory.CreatePathGeometry() {
            if let Ok(sink) = left_geo.Open() {
                sink.BeginFigure(
                    D2D_POINT_2F { x: x0 - 2.8, y: cy - 4.8 },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                sink.AddLine(D2D_POINT_2F { x: x0 - 2.8, y: cy + 4.8 });
                sink.AddLine(D2D_POINT_2F { x: x0 - 7.8, y: cy + 4.8 });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.FillGeometry(&left_geo, brush, None);
                }
            }
        }
        // Right outlined right-angled reflection
        if let Ok(right_geo) = factory.CreatePathGeometry() {
            if let Ok(sink) = right_geo.Open() {
                sink.BeginFigure(
                    D2D_POINT_2F { x: x0 + 2.8, y: cy - 4.8 },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                sink.AddLine(D2D_POINT_2F { x: x0 + 2.8, y: cy + 4.8 });
                sink.AddLine(D2D_POINT_2F { x: x0 + 7.8, y: cy + 4.8 });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.DrawGeometry(&right_geo, brush, 1.25, None);
                }
            }
        }
    }
}

fn draw_lock_icon(
    rt: &ID2D1HwndRenderTarget,
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    locked: bool,
    brush: &ID2D1SolidColorBrush,
) {
    let body = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: cx - 5.0,
            top: cy + 0.5,
            right: cx + 5.0,
            bottom: cy + 6.0,
        },
        radiusX: 1.5,
        radiusY: 1.5,
    };
    unsafe {
        rt.FillRoundedRectangle(&body, brush);
        if let Ok(geo) = factory.CreatePathGeometry() {
            if let Ok(sink) = geo.Open() {
                let r = 3.3_f32;
                let arc_y = if locked { cy - 1.0 } else { cy - 2.7 };
                sink.BeginFigure(
                    D2D_POINT_2F {
                        x: cx - r,
                        y: cy + 0.5,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                sink.AddLine(D2D_POINT_2F { x: cx - r, y: arc_y });
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: D2D_POINT_2F { x: cx + r, y: arc_y },
                    size: D2D_SIZE_F {
                        width: r,
                        height: r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                if locked {
                    sink.AddLine(D2D_POINT_2F {
                        x: cx + r,
                        y: cy + 0.5,
                    });
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok() {
                    rt.DrawGeometry(&geo, brush, 1.35, None);
                }
            }
        }
    }
}

fn draw_more_icon(rt: &ID2D1HwndRenderTarget, cx: f32, cy: f32, brush: &ID2D1SolidColorBrush) {
    for dx in [-4.0_f32, 0.0, 4.0] {
        let dot = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx + dx, y: cy },
            radiusX: 1.15,
            radiusY: 1.15,
        };
        unsafe {
            rt.FillEllipse(&dot, brush);
        }
    }
}

fn draw_tooltip(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    anchor: D2D_RECT_F,
    bounds: D2D_RECT_F,
    bg_brush: &ID2D1SolidColorBrush,
    border_brush: &ID2D1SolidColorBrush,
    text_brush: &ID2D1SolidColorBrush,
    fmt: &IDWriteTextFormat,
) {
    let width = (text.chars().count() as f32 * 5.6 + 12.0)
        .min((bounds.right - bounds.left).max(1.0));
    let height = 19.0;
    let center_x = (anchor.left + anchor.right) * 0.5;
    let max_left = (bounds.right - width).max(bounds.left);
    let x = (center_x - width * 0.5).clamp(bounds.left, max_left);
    let mut y = anchor.top - height - 4.0;
    if y < bounds.top {
        y = anchor.bottom + 4.0;
    }
    if y + height > bounds.bottom {
        y = (bounds.bottom - height).max(bounds.top);
    }
    let r = D2D_RECT_F {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    draw_round_fill(rt, r, 4.0, bg_brush);
    draw_round_stroke(rt, r, 4.0, border_brush, 1.0);
    draw_text(rt, text, fmt, r, text_brush);
}

fn ellipsize_preset_name(name: &str, max_chars: usize) -> String {
    if name.chars().count() <= max_chars {
        name.to_string()
    } else {
        let mut out: String = name.chars().take(max_chars.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}

fn active_preset_index(cfg: &UserConfig, main_rot: u32) -> Option<usize> {
    let area_close = |a: &AreaRect, b: &AreaRect| {
        (a.width - b.width).abs() < 0.05
            && (a.height - b.height).abs() < 0.05
            && (a.x - b.x).abs() < 0.05
            && (a.y - b.y).abs() < 0.05
            && (a.rotation - b.rotation).abs() < 0.05
    };
    cfg.presets.iter().rposition(|p| {
        area_close(&p.tablet_area, &cfg.tablet_area)
            && p.display_area
                .as_ref()
                .map(|d| area_close(d, &cfg.display_area))
                .unwrap_or(true)
            && p.lock_aspect_ratio == cfg.lock_aspect_ratio
            && p.monitor_index == cfg.monitor_index
            && p.mirror_x == cfg.mirror_x
            && p.mirror_y == cfg.mirror_y
            && p.monitor_rotation.map(|r| r == main_rot).unwrap_or(true)
    })
}

fn sharp_radius(r: f32) -> f32 {
    if r >= 7.5 {
        3.5
    } else if r >= 5.0 {
        2.5
    } else if r >= 3.5 {
        2.0
    } else {
        r
    }
}

fn draw_section_divider(
    rt: &ID2D1HwndRenderTarget,
    left: f32,
    right: f32,
    y: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let sy = y.round() + 0.5;
    unsafe {
        rt.DrawLine(
            D2D_POINT_2F { x: left, y: sy },
            D2D_POINT_2F { x: right, y: sy },
            brush,
            1.0,
            None,
        );
    }
}

fn draw_round_fill(
    rt: &ID2D1HwndRenderTarget,
    rect: D2D_RECT_F,
    r: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let sr = sharp_radius(r);
    let snapped = D2D_RECT_F {
        left: rect.left.round(),
        top: rect.top.round(),
        right: rect.right.round(),
        bottom: rect.bottom.round(),
    };
    let rr = D2D1_ROUNDED_RECT {
        rect: snapped,
        radiusX: sr,
        radiusY: sr,
    };
    unsafe { rt.FillRoundedRectangle(&rr, brush) };
}

fn draw_round_stroke(
    rt: &ID2D1HwndRenderTarget,
    rect: D2D_RECT_F,
    r: f32,
    brush: &ID2D1SolidColorBrush,
    w: f32,
) {
    let sr = sharp_radius(r);
    let snapped = if w <= 1.5 {
        D2D_RECT_F {
            left: rect.left.round() + 0.5,
            top: rect.top.round() + 0.5,
            right: rect.right.round() - 0.5,
            bottom: rect.bottom.round() - 0.5,
        }
    } else {
        rect
    };
    let rr = D2D1_ROUNDED_RECT {
        rect: snapped,
        radiusX: sr,
        radiusY: sr,
    };
    unsafe { rt.DrawRoundedRectangle(&rr, brush, w, None) };
}

fn draw_close_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let x = cx.round() + 0.5;
    let y = cy.round() + 0.5;
    let r = 3.2_f32;
    unsafe {
        rt.DrawLine(
            D2D_POINT_2F { x: x - r, y: y - r },
            D2D_POINT_2F { x: x + r, y: y + r },
            brush,
            1.25,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: x + r, y: y - r },
            D2D_POINT_2F { x: x - r, y: y + r },
            brush,
            1.25,
            None,
        );
    }
}

fn draw_plus_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let x = cx.round() + 0.5;
    let y = cy.round() + 0.5;
    let r = 3.8_f32;
    unsafe {
        rt.DrawLine(
            D2D_POINT_2F { x: x - r, y },
            D2D_POINT_2F { x: x + r, y },
            brush,
            1.25,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x, y: y - r },
            D2D_POINT_2F { x, y: y + r },
            brush,
            1.25,
            None,
        );
    }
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

fn draw_text_tabular(
    rt: &ID2D1HwndRenderTarget,
    dwrite: &IDWriteFactory,
    typo: Option<&IDWriteTypography>,
    text: &str,
    fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let max_w = (rect.right - rect.left).max(0.0);
    let max_h = (rect.bottom - rect.top).max(0.0);
    if let Some(typo) = typo {
        unsafe {
            if let Ok(layout) = dwrite.CreateTextLayout(&wide, fmt, max_w, max_h) {
                let range = DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                };
                let _ = layout.SetTypography(typo, range);
                rt.DrawTextLayout(
                    D2D_POINT_2F {
                        x: rect.left,
                        y: rect.top,
                    },
                    &layout,
                    brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                return;
            }
        }
    }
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
    let rr = D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: rad,
        radiusY: rad,
    };
    unsafe {
        if on {
            rt.FillRoundedRectangle(&rr, b_accent);
        } else {
            rt.FillRoundedRectangle(&rr, b_surface);
            rt.DrawRoundedRectangle(&rr, b_border, 1.0, None);
        }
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
        point: D2D_POINT_2F {
            x: fill_x,
            y: mid_y,
        },
        radiusX: 5.5,
        radiusY: 5.5,
    };
    unsafe {
        rt.FillEllipse(&knob, b_accent);
        rt.DrawEllipse(&knob, b_border, 1.0, None);
    }
}

fn clip_hit_rects(hits: &mut Vec<HitRect>, start: usize, clip: D2D_RECT_F) {
    if start >= hits.len() {
        return;
    }
    let mut i = start;
    while i < hits.len() {
        let r = hits[i].rect;
        let left = r.left.max(clip.left);
        let top = r.top.max(clip.top);
        let right = r.right.min(clip.right);
        let bottom = r.bottom.min(clip.bottom);
        if right <= left || bottom <= top {
            hits.remove(i);
        } else {
            hits[i].rect = D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            };
            i += 1;
        }
    }
}

fn clip_card_rects(cards: &mut Vec<(D2D_RECT_F, String)>, clip: D2D_RECT_F) {
    let mut i = 0;
    while i < cards.len() {
        let r = cards[i].0;
        let left = r.left.max(clip.left);
        let top = r.top.max(clip.top);
        let right = r.right.min(clip.right);
        let bottom = r.bottom.min(clip.bottom);
        if right <= left || bottom <= top {
            cards.remove(i);
        } else {
            cards[i].0 = D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            };
            i += 1;
        }
    }
}

fn draw_scroll_indicator(
    rt: &ID2D1HwndRenderTarget,
    view: D2D_RECT_F,
    scroll_y: f32,
    max_scroll: f32,
    track_brush: &ID2D1SolidColorBrush,
    thumb_brush: &ID2D1SolidColorBrush,
    target: ScrollTarget,
) -> Option<ScrollbarGeom> {
    if max_scroll <= 0.5 || view.bottom <= view.top {
        return None;
    }
    let track_h = view.bottom - view.top;
    if track_h < 24.0 {
        return None;
    }
    let content_h = track_h + max_scroll;
    let thumb_h = (track_h * track_h / content_h).clamp(24.0, track_h);
    let frac = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let x = view.right + 6.0;
    let track = D2D_RECT_F {
        left: x,
        top: view.top,
        right: x + 3.0,
        bottom: view.bottom,
    };
    draw_round_fill(rt, track, 1.5, track_brush);
    let thumb_top = view.top + (track_h - thumb_h) * frac;
    let thumb = D2D_RECT_F {
        left: x,
        top: thumb_top,
        right: x + 3.0,
        bottom: thumb_top + thumb_h,
    };
    draw_round_fill(rt, thumb, 1.5, thumb_brush);
    Some(ScrollbarGeom {
        target,
        track_top: view.top,
        track_h,
        thumb_h,
        max_scroll,
        hit_rect: D2D_RECT_F {
            left: x - 4.0,
            top: view.top,
            right: x + 5.0,
            bottom: view.bottom,
        },
    })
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
        unsafe {
            if IsZoomed(hwnd).as_bool() {
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
                    if !params.is_null() {
                        (*params).rgrc[0] = info.rcWork;
                    }
                }
            }
        }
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
            if top && left {
                return LRESULT(HTTOPLEFT as isize);
            }
            if top && right {
                return LRESULT(HTTOPRIGHT as isize);
            }
            if bottom && left {
                return LRESULT(HTBOTTOMLEFT as isize);
            }
            if bottom && right {
                return LRESULT(HTBOTTOMRIGHT as isize);
            }
            if left {
                return LRESULT(HTLEFT as isize);
            }
            if right {
                return LRESULT(HTRIGHT as isize);
            }
            if top {
                return LRESULT(HTTOP as isize);
            }
            if bottom {
                return LRESULT(HTBOTTOM as isize);
            }

            let lx = (sx - wr.left) as f32 * 96.0 / app.dpi;
            let ly = (sy - wr.top) as f32 * 96.0 / app.dpi;
            if ly < 38.0 {
                // Allow dragging the window from empty space on the integrated top bar
                let on_control = app.hits.iter().any(|h| pt_in_rect(lx, ly, h.rect));
                if !on_control {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_SIZE => {
            if wparam.0 == SIZE_MINIMIZED as usize {
                return LRESULT(0);
            }
            let pw = (lparam.0 & 0xFFFF) as u32;
            let ph = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let zoom = app.state.config.read().ui_zoom.clamp(0.75, 1.50);
            app.dpi = GetDpiForWindow(hwnd).max(96) as f32 * zoom;
            app.width = (pw as f32 * 96.0 / app.dpi).max(1.0);
            app.height = (ph as f32 * 96.0 / app.dpi).max(1.0);
            if let Some(rt) = &app.rt {
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: pw.max(1),
                    height: ph.max(1),
                });
                rt.SetDpi(app.dpi, app.dpi);
            }
            app.render();
            LRESULT(0)
        }
        WM_PAINT => {
            app.render();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TIMER => {
            if app.update_exit_now.load(Ordering::Acquire) {
                app.state.shutdown.store(true, Ordering::Release);
                PostQuitMessage(0);
                return LRESULT(0);
            }
            if wparam.0 == TIMER_ALERT_CHECK {
                if app.tab == Tab::Diagnostics {
                    app.render();
                }
                return LRESULT(0);
            }
            let update_dirty = app.update_dirty.swap(false, Ordering::AcqRel);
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
            let tooltip_due = !app.tooltip_shown
                && !app.mouse_down
                && app
                    .hover_since
                    .map(|t| t.elapsed().as_millis() >= 550)
                    .unwrap_or(false);
            if tooltip_due {
                app.tooltip_shown = true;
            }
            if update_dirty
                || repo_dirty
                || cal_updated
                || tooltip_due
                || (live_tool_active && sig.1)
                || sig != app.last_draw_sig
            {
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
            let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            if ctrl {
                app.step_ui_zoom(if delta > 0 { 1 } else { -1 });
            } else {
                app.on_mouse_wheel(delta);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                app.on_char(ch);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                if let Ok(cur) = LoadCursorW(None, app.resolve_cursor()) {
                    SetCursor(cur);
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                app.editing_field = None;
                app.editing_text.clear();
                app.naming_preset = false;
                app.preset_menu_open = false;
                app.preset_name_text.clear();
                app.searching_plugins = false;
                app.adding_repo = false;
                app.repo_input_text.clear();
                app.render();
            } else if wparam.0 == VK_TAB.0 as usize && app.editing_field.is_some() {
                let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                app.cycle_numeric_field(shift);
            } else if wparam.0 == 0x5A && (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
                if app.editing_field.is_none()
                    && !app.naming_preset
                    && !app.searching_plugins
                    && !app.adding_repo
                {
                    app.perform_undo();
                }
            } else if (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
                match wparam.0 {
                    0xBB | 0x6B => app.step_ui_zoom(1),  // Ctrl + / Numpad +
                    0xBD | 0x6D => app.step_ui_zoom(-1), // Ctrl - / Numpad -
                    0x30 | 0x60 => app.step_ui_zoom(0),  // Ctrl 0 / Numpad 0
                    _ => {}
                }
            }
            LRESULT(0)
        }
        m if m == crate::WM_SHOW_EXISTING => {
            app.show_from_tray();
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let result = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            unsafe {
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let mmi = lparam.0 as *mut MINMAXINFO;
                if !mmi.is_null() {
                    (*mmi).ptMinTrackSize.x = (720.0 * dpi / 96.0).round() as i32;
                    (*mmi).ptMinTrackSize.y = (420.0 * dpi / 96.0).round() as i32;
                }
            }
            result
        }
        WM_CAPTURECHANGED => {
            let had_drag = app.drag_mode != AreaDragMode::None
                || !matches!(app.active_slider, ActiveSlider::None);
            app.mouse_down = false;
            app.pending_menu = None;
            app.active_slider = ActiveSlider::None;
            app.drag_mode = AreaDragMode::None;
            app.snap_guide_x = None;
            app.snap_guide_y = None;
            if had_drag {
                app.state.save_config();
                app.render();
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
                CMD_CANVAS_GRID_SNAP => {
                    let (tw, th) = app.tablet_dims_mm();
                    {
                        let mut cfg = app.state.config.write();
                        cfg.grid_snap = !cfg.grid_snap;
                        if cfg.grid_snap && !cfg.area_locked {
                            let (step_x, step_y) = tablet_grid_steps_mm(
                                tw,
                                cfg.tablet_area.width,
                                cfg.tablet_area.height,
                            );
                            let hw = cfg.tablet_area.width * 0.5;
                            let hh = cfg.tablet_area.height * 0.5;
                            let (min_x, max_x, min_y, max_y) =
                                if cfg.safe_zone.enabled && cfg.safe_zone.has_margins() {
                                    let lo_x = cfg.safe_zone.margin_left_mm + hw;
                                    let hi_x = (tw - cfg.safe_zone.margin_right_mm - hw).max(lo_x);
                                    let lo_y = cfg.safe_zone.margin_top_mm + hh;
                                    let hi_y = (th - cfg.safe_zone.margin_bottom_mm - hh).max(lo_y);
                                    (lo_x, hi_x, lo_y, hi_y)
                                } else {
                                    (hw, (tw - hw).max(hw), hh, (th - hh).max(hh))
                                };
                            let cx = tw * 0.5;
                            let cy = th * 0.5;
                            let k_min_x = ((min_x - cx) / step_x).ceil();
                            let k_max_x = ((max_x - cx) / step_x).floor();
                            if k_min_x <= k_max_x {
                                let k = ((cfg.tablet_area.x - cx) / step_x)
                                    .round()
                                    .clamp(k_min_x, k_max_x);
                                cfg.tablet_area.x = cx + k * step_x;
                            }
                            let k_min_y = ((min_y - cy) / step_y).ceil();
                            let k_max_y = ((max_y - cy) / step_y).floor();
                            if k_min_y <= k_max_y {
                                let k = ((cfg.tablet_area.y - cy) / step_y)
                                    .round()
                                    .clamp(k_min_y, k_max_y);
                                cfg.tablet_area.y = cy + k * step_y;
                            }
                        }
                    }
                    app.state.update_snapshot();
                    app.state.save_config();
                    app.render();
                }
                CMD_CANVAS_CENTER_AREA => {
                    let (tw, th) = app.tablet_dims_mm();
                    if !app.state.config.read().area_locked {
                        app.push_undo();
                        {
                            let mut cfg = app.state.config.write();
                            cfg.tablet_area.x = tw * 0.5;
                            cfg.tablet_area.y = th * 0.5;
                        }
                        app.state.update_snapshot();
                        app.state.save_config();
                        app.render();
                    }
                }
                CMD_CANVAS_FULL_AREA => {
                    app.handle_action(HitAction::FullArea, 0.0);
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
                CMD_CANVAS_ALSO_FLIP_DISPLAY => {
                    let (area_flipped, also_flip) = {
                        let mut cfg = app.state.config.write();
                        cfg.flip_display_with_area = !cfg.flip_display_with_area;
                        (cfg.mirror_x && cfg.mirror_y, cfg.flip_display_with_area)
                    };
                    if area_flipped {
                        app.rotate_main_monitor(if also_flip { 180 } else { 0 }, true);
                    }
                    app.state.save_config();
                    app.render();
                }
                CMD_DISPLAY_FLIP_180 => {
                    let target = if app.main_monitor_orientation() == 180 {
                        0
                    } else {
                        180
                    };
                    app.rotate_main_monitor(target, true);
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
                CMD_PLUGIN_TOGGLE_HIDE => {
                    if let Some(pid) = app.context_plugin_id.take() {
                        {
                            let mut cfg = app.state.config.write();
                            if let Some(pos) = cfg.hidden_plugins.iter().position(|h| h == &pid) {
                                cfg.hidden_plugins.remove(pos);
                            } else {
                                cfg.hidden_plugins.push(pid);
                            }
                        }
                        app.state.save_config();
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

/// Computes center-symmetric grid cell spacing (step_x, step_y) in mm from both tablet width
/// and current area dimensions so all 4 edges and the center of the area always land exactly on
/// grid intersections (~30 columns across the tablet).
fn tablet_grid_steps_mm(tw_mm: f32, area_w_mm: f32, area_h_mm: f32) -> (f32, f32) {
    let target = (tw_mm / 30.0).clamp(2.5, 10.0);
    let half_w = (area_w_mm * 0.5).max(1.0);
    let half_h = (area_h_mm * 0.5).max(1.0);
    let half_cols = (half_w / target).round().max(1.0);
    let half_rows = (half_h / target).round().max(1.0);
    (half_w / half_cols, half_h / half_rows)
}

/// Resolves the user's selected main monitor (always respects `cfg.monitor_index` when set,
/// otherwise falls back to the Windows primary monitor).
fn resolve_main_monitor_index(
    cfg: &UserConfig,
    mons: &[crate::input::MonitorInfo],
    _vd: crate::input::VirtualDesktop,
) -> usize {
    if cfg.monitor_index >= 0 && (cfg.monitor_index as usize) < mons.len() {
        return cfg.monitor_index as usize;
    }
    mons.iter()
        .find(|m| m.is_primary)
        .map(|m| m.index)
        .unwrap_or(0)
}

fn copy_to_clipboard(text: &str) {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    if let Ok(mut child) = Command::new("clip")
        .stdin(Stdio::piped())
        .creation_flags(0x0800_0000)
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
    }
}
