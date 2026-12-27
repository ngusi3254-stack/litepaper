#![windows_subsystem = "windows"]

mod cache;
mod config;
mod desktop;
mod detect;
mod discover;
mod dnd;
mod gallery;
mod http;
mod hub;
mod i18n;
mod icon;
mod json;
mod media;
mod shader;
mod shaders_builtin;
mod thumbs;
mod video_sr;
mod workshop;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, HBRUSH, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK,
    VK_CONTROL, VK_ESCAPE, VK_L, VK_M, VK_O, VK_RETURN, VK_SPACE,
};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, ShellExecuteW, Shell_NotifyIconW, HDROP, NIF_ICON, NIF_MESSAGE,
    NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetSystemMetrics,
    IsIconic, IsWindowVisible, KillTimer, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SendMessageW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, CS_DBLCLKS, CW_USEDEFAULT, HICON, HMENU, HTCAPTION,
    MENU_ITEM_FLAGS, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    PBT_APMPOWERSTATUSCHANGE, SIZE_MINIMIZED, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    WM_APP, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_DROPFILES,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_NULL, WM_PAINT, WM_POWERBROADCAST, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
};

use cache::TranscodeWorker;
use config::{
    detect_windows_light_theme, is_autostart_enabled, set_autostart, AmbientPreset, Config,
    FitMode, ThemeMode,
};
use desktop::{attach_behind_desktop_icons, target_monitor_rect_and_count};
use detect::{is_occluded_by_foreground, is_on_battery, OcclusionHooks};
use discover::{
    builtin_shader_items, find_installed_path, DiscoverCmd, DiscoverError, DiscoverEvent,
    DiscoverItem, DiscoverSource, DiscoverWorker, WallhavenCat, WallhavenSort,
};
use dnd::{collect_media_paths_from_hdrop, register_hub_drop_target, revoke_hub_drop_target};
use gallery::{
    item_key, GalleryAction, GallerySnapshot, GalleryUi, MoreSubSource, WorkshopTab,
    GALLERY_LOGICAL_H, GALLERY_LOGICAL_W,
};
use hub::{
    apply_dwm_chrome, AutoPauseReason, BannerError, HubAction, HubSnapshot, HubUi, ReelMode,
    HUB_LOGICAL_H, HUB_LOGICAL_W,
};
use i18n::{strings, Lang};
use icon::create_app_icon;
use media::{trim_working_set, ComRuntime, Mode, Renderer};
use shader::ShaderParams;
use thumbs::ThumbWorker;
use workshop::{load_favorites, save_favorites, WorkshopCategory};

const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;

const TIMER_FRAME: usize = 1;
const TIMER_STATUS: usize = 2;
const TIMER_OCCLUSION_DEBOUNCE: usize = 3;
const TIMER_GALLERY_HOVER: usize = 4;
const AMBIENT_FRAME_INTERVAL_MS: u32 = 130;
const GALLERY_ANIM_INTERVAL_MS: u32 = 150;
const STATUS_TIMER_INTERVAL_MS: u32 = 1000;
const OCCLUSION_DEBOUNCE_MS: u32 = 150;
const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_PANEL: u32 = WM_APP + 2;
const WM_DND_DROP_DEFERRED: u32 = WM_APP + 3;
const WM_THUMB_READY: u32 = WM_APP + 4;
const WM_CACHE_READY: u32 = WM_APP + 5;
const WM_OCCLUSION_CHECK: u32 = WM_APP + 6;
const WM_DISCOVER_READY: u32 = WM_APP + 7;

static PENDING_DND_DROP: Mutex<Vec<Vec<PathBuf>>> = Mutex::new(Vec::new());

const CONTROL_CLASS: PCWSTR = w!("LitePaperControlClass");
const RENDER_CLASS: PCWSTR = w!("LitePaperRenderClass");
const GALLERY_CLASS: PCWSTR = w!("LitePaperGalleryClass");

const IDM_SHOW: usize = 1000;
const IDM_OPEN: usize = 1001;
const IDM_GALLERY: usize = 1002;
const IDM_PAUSE: usize = 1003;
const IDM_MUTE: usize = 1004;
const IDM_PRESET_OCEAN: usize = 1005;
const IDM_PRESET_MIST: usize = 1006;
const IDM_PRESET_EMBER: usize = 1007;
const IDM_PRESET_PINE: usize = 1008;
const IDM_PRESET_SAKURA: usize = 1009;
const IDM_PRESET_MIDNIGHT: usize = 1010;
const IDM_THEME: usize = 1024;
const IDM_LANG: usize = 1025;
const IDM_REATTACH: usize = 1032;
const IDM_EXIT: usize = 1099;

struct MutexGuard(HANDLE);

impl Drop for MutexGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            // SAFETY: `self.0` is an owned mutex handle returned by `CreateMutexW`.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct IconGuard(HICON);

impl IconGuard {
    fn get(&self) -> HICON {
        self.0
    }
}

impl Drop for IconGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            // SAFETY: `self.0` is owned by this guard and destroyed exactly once.
            unsafe {
                let _ = DestroyIcon(self.0);
            }
        }
    }
}

struct WindowGuard(HWND);

impl WindowGuard {
    fn get(&self) -> HWND {
        self.0
    }

    fn release(mut self) -> HWND {
        let hwnd = self.0;
        self.0 = HWND::default();
        hwnd
    }
}

impl Drop for WindowGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            // SAFETY: `self.0` is a live window that has not been handed off to `AppState`.
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

struct AppState {
    control_hwnd: HWND,
    wallpaper_hwnd: HWND,
    gallery_hwnd: HWND,
    config: Config,
    library: Vec<PathBuf>,
    monitor_rect: RECT,
    monitor_count: usize,
    renderer: Option<Renderer>,
    hub: Option<HubUi>,
    hub_taken: bool,
    hub_reel: ReelMode,
    gallery: Option<GalleryUi>,
    gallery_taken: bool,
    gallery_sort: WallhavenSort,
    gallery_cat: WallhavenCat,
    gallery_status: Option<String>,
    gallery_batch_queue: VecDeque<DiscoverItem>,
    gallery_batch_done: usize,
    gallery_batch_total: usize,
    gallery_append_mode: bool,
    gallery_tracking_mouse: bool,
    gallery_render_retry_done: bool,
    gallery_pending_release: bool,
    gallery_pending_resize: bool,
    workshop_tab: WorkshopTab,
    workshop_cat: WorkshopCategory,
    more_sub: MoreSubSource,
    favorites: HashSet<String>,
    favorite_items_cache: HashMap<String, DiscoverItem>,
    installed_keys: HashSet<String>,
    gallery_anim_timer_on: bool,
    thumb_worker: Option<ThumbWorker>,
    discover_worker: Option<DiscoverWorker>,
    discover_gen: u64,
    discover_source: DiscoverSource,
    discover_page: u32,
    discover_has_more: bool,
    discover_loading: bool,
    discover_error: Option<DiscoverError>,
    discover_items: Vec<DiscoverItem>,
    discover_downloading_id: Option<String>,
    transcode_worker: TranscodeWorker,
    use_occlusion_polling: bool,
    user_paused: bool,
    auto_paused: bool,
    auto_pause_reason: AutoPauseReason,
    error_banner: Option<BannerError>,
    autostart_enabled: bool,
    system_is_dark: bool,
    slider_dirty: bool,
    taskbar_created_msg: u32,
    icon: HICON,
    tracking_mouse: bool,
    pending_release_hub: bool,
    pending_resize_hub: bool,
    pending_invalidate_thumbs: Vec<PathBuf>,
    pending_dnd_hover: Option<(bool, usize, bool)>,
    render_retry_done: bool,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn effective_is_dark(theme: ThemeMode, system_is_dark: bool) -> bool {
    match theme {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => system_is_dark,
    }
}

fn normalize_monitor_selection(cfg: &mut Config, monitor_count: usize) -> bool {
    if monitor_count <= 1 {
        if cfg.monitor_index.is_some() || cfg.span_all {
            cfg.monitor_index = None;
            cfg.span_all = false;
            return true;
        }
        return false;
    }
    if let Some(i) = cfg.monitor_index {
        if i >= monitor_count {
            cfg.monitor_index = None;
            return true;
        }
    }
    false
}

/// Runs `f` with exclusive access to `Renderer` outside any `APP` borrow,
/// avoiding `BorrowMutError` if COM/MF/D3D re-entrantly pumps window messages.
fn with_renderer<R>(f: impl FnOnce(&mut Renderer) -> R) -> Option<R> {
    let mut renderer = APP.with(|cell| cell.borrow_mut().as_mut()?.renderer.take())?;
    let result = f(&mut renderer);
    let dropped = APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.renderer = Some(renderer);
            None
        } else {
            Some(renderer)
        }
    });
    drop(dropped);
    Some(result)
}

/// Runs `f` with exclusive access to `HubUi` outside any `APP` borrow,
/// then replays any deferred resize, thumbnail, hover, or release requests.
fn with_hub<R>(f: impl FnOnce(&mut HubUi) -> R) -> Option<R> {
    let mut hub = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        let hub = app.hub.take()?;
        app.hub_taken = true;
        Some(hub)
    })?;
    let result = f(&mut hub);
    restore_hub_with_pending(hub);
    Some(result)
}

fn restore_hub_with_pending(hub: HubUi) {
    let mut hub_slot = Some(hub);
    loop {
        let pending = APP.with(|cell| {
            let mut guard = cell.borrow_mut();
            let app = guard.as_mut()?;
            let release = std::mem::take(&mut app.pending_release_hub);
            let resize = std::mem::take(&mut app.pending_resize_hub);
            let thumbs = std::mem::take(&mut app.pending_invalidate_thumbs);
            let hover = app.pending_dnd_hover.take();
            if !release && !resize && thumbs.is_empty() && hover.is_none() {
                app.hub = hub_slot.take();
                app.hub_taken = false;
                return None;
            }
            Some((release, resize, thumbs, hover))
        });

        let Some((release, resize, thumbs, hover)) = pending else {
            break;
        };

        if let Some(h) = hub_slot.as_mut() {
            for path in thumbs {
                h.invalidate_thumb(&path);
            }
            if let Some((active, count, has_valid)) = hover {
                h.set_drag_hover(active, count, has_valid);
            }
            if resize {
                h.on_resize();
            }
            if release {
                h.release_resources();
            }
        }
    }
    drop(hub_slot);
}

fn invalidate_thumb_or_queue(path: &Path) {
    let taken = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if let Some(hub) = app.hub.take() {
            app.hub_taken = true;
            Some(hub)
        } else if app.hub_taken {
            app.pending_invalidate_thumbs.push(path.to_path_buf());
            None
        } else {
            None
        }
    });
    if let Some(mut hub) = taken {
        hub.invalidate_thumb(path);
        restore_hub_with_pending(hub);
    }
}

fn release_hub_or_queue() {
    let taken = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if let Some(hub) = app.hub.take() {
            app.hub_taken = true;
            Some(hub)
        } else if app.hub_taken {
            app.pending_release_hub = true;
            None
        } else {
            None
        }
    });
    if let Some(mut hub) = taken {
        hub.release_resources();
        restore_hub_with_pending(hub);
    }
}

fn resize_hub_or_queue() {
    let taken = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if let Some(hub) = app.hub.take() {
            app.hub_taken = true;
            Some(hub)
        } else if app.hub_taken {
            app.pending_resize_hub = true;
            None
        } else {
            None
        }
    });
    if let Some(mut hub) = taken {
        hub.on_resize();
        restore_hub_with_pending(hub);
    }
}

fn set_dnd_hover_or_queue(active: bool, count: usize, has_valid: bool) {
    let taken = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if let Some(hub) = app.hub.take() {
            app.hub_taken = true;
            Some(hub)
        } else if app.hub_taken {
            app.pending_dnd_hover = Some((active, count, has_valid));
            None
        } else {
            None
        }
    });
    if let Some(mut hub) = taken {
        hub.set_drag_hover(active, count, has_valid);
        restore_hub_with_pending(hub);
    }
}

/// Runs `f` with exclusive access to `GalleryUi` outside any `APP` borrow,
/// then replays any deferred resize or release requests.
fn with_gallery<R>(f: impl FnOnce(&mut GalleryUi) -> R) -> Option<R> {
    let mut gallery = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        let gallery = app.gallery.take()?;
        app.gallery_taken = true;
        Some(gallery)
    })?;
    let result = f(&mut gallery);
    restore_gallery_with_pending(gallery);
    Some(result)
}

fn restore_gallery_with_pending(gallery: GalleryUi) {
    let mut slot = Some(gallery);
    loop {
        let pending = APP.with(|cell| {
            let mut guard = cell.borrow_mut();
            let app = guard.as_mut()?;
            let release = std::mem::take(&mut app.gallery_pending_release);
            let resize = std::mem::take(&mut app.gallery_pending_resize);
            if !release && !resize {
                app.gallery = slot.take();
                app.gallery_taken = false;
                return None;
            }
            Some((release, resize))
        });
        let Some((release, resize)) = pending else {
            break;
        };
        if let Some(g) = slot.as_mut() {
            if resize {
                g.resize();
            }
            if release {
                g.release_resources();
            }
        }
    }
    drop(slot);
}

fn release_gallery_or_queue() {
    let taken = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if let Some(gallery) = app.gallery.take() {
            app.gallery_taken = true;
            Some(gallery)
        } else if app.gallery_taken {
            app.gallery_pending_release = true;
            None
        } else {
            None
        }
    });
    if let Some(mut gallery) = taken {
        gallery.release_resources();
        restore_gallery_with_pending(gallery);
    }
}

fn resize_gallery_or_queue() {
    let taken = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if let Some(gallery) = app.gallery.take() {
            app.gallery_taken = true;
            Some(gallery)
        } else if app.gallery_taken {
            app.gallery_pending_resize = true;
            None
        } else {
            None
        }
    });
    if let Some(mut gallery) = taken {
        gallery.resize();
        restore_gallery_with_pending(gallery);
    }
}

fn invalidate_gallery() {
    let ghwnd = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|a| a.gallery_hwnd)
            .unwrap_or_default()
    });
    if !ghwnd.0.is_null() {
        // SAFETY: `ghwnd` is a live Gallery window owned by this thread.
        unsafe {
            if IsWindowVisible(ghwnd).as_bool() {
                let _ = InvalidateRect(ghwnd, None, false);
            }
        }
    }
}

fn control_hwnd_of() -> HWND {
    APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|a| a.control_hwnd)
            .unwrap_or_default()
    })
}

fn discover_error_msg(s: &'static i18n::Strings, err: DiscoverError) -> &'static str {
    match err {
        DiscoverError::Network | DiscoverError::BadData => s.disc_err_net,
        DiscoverError::RateLimited => s.disc_err_rate,
        DiscoverError::NeedKey => s.disc_need_key,
        DiscoverError::DownloadFailed => s.disc_err_dl,
        DiscoverError::DecodeFailed => s.gal_err_decode,
    }
}

fn save_config_if_slider_dirty() {
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if app.slider_dirty {
                app.slider_dirty = false;
                app.config.save();
            }
        }
    });
}

fn is_theme_setting_change(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return true;
    }
    const MAX_LEN: usize = 64;
    let ptr = lparam.0 as *const u16;
    let mut len = 0usize;
    // SAFETY: `WM_SETTINGCHANGE` supplies a NUL-terminated UTF-16 string pointer in `lparam`.
    // Scanning is bounded to `MAX_LEN` code units to prevent unbounded reads.
    unsafe {
        while len < MAX_LEN && *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        String::from_utf16_lossy(slice).eq_ignore_ascii_case("ImmersiveColorSet")
    }
}

pub(crate) fn on_dnd_hover(hwnd: HWND, active: bool, count: usize, has_valid: bool) {
    set_dnd_hover_or_queue(active, count, has_valid);
    invalidate_hub(hwnd);
}

pub(crate) fn enqueue_dnd_drop(hwnd: HWND, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let mut guard = PENDING_DND_DROP.lock().unwrap_or_else(|e| e.into_inner());
    guard.push(paths);
    drop(guard);
    // SAFETY: Posts a deferred drop message to the live Hub window so Explorer unblocks immediately.
    unsafe {
        let _ = PostMessageW(hwnd, WM_DND_DROP_DEFERRED, WPARAM(0), LPARAM(0));
    }
}

fn drain_pending_dnd_drops() -> Vec<Vec<PathBuf>> {
    let mut guard = PENDING_DND_DROP.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *guard)
}

fn main() {
    // SAFETY: Standard per-monitor DPI awareness setup called before creating any windows.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Acquire single-instance mutex BEFORE loading/saving config so a second instance
    // never overwrites `config.ini` behind the running instance.
    let _single_instance = {
        // SAFETY: Valid static UTF-16 mutex name.
        let mutex = unsafe { CreateMutexW(None, true, w!("Local\\LitePaperSingleInstanceMutex")) };
        match mutex {
            Ok(handle) => {
                let guard = MutexGuard(handle);
                // SAFETY: Immediately checks `GetLastError` after `CreateMutexW`.
                if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                    // SAFETY: Notifies existing Hub window if present.
                    unsafe {
                        if let Ok(existing) = FindWindowW(CONTROL_CLASS, None) {
                            if !existing.0.is_null() {
                                let _ = PostMessageW(existing, WM_SHOW_PANEL, WPARAM(0), LPARAM(0));
                            }
                        }
                    }
                    return;
                }
                Some(guard)
            }
            Err(_) => None,
        }
    };

    let mut cfg = Config::load();
    let opts = cfg.apply_cli_args();
    if opts.config_changed {
        cfg.save();
    }

    let _com_runtime = ComRuntime::init();

    // SAFETY: `None` requests the current executable module handle.
    let hmodule = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let hinstance = HINSTANCE(hmodule.0);
    let app_icon = IconGuard(create_app_icon());

    let render_wc = WNDCLASSW {
        lpfnWndProc: Some(render_wnd_proc),
        hInstance: hinstance,
        lpszClassName: RENDER_CLASS,
        hbrBackground: HBRUSH::default(),
        ..Default::default()
    };
    let control_wc = WNDCLASSW {
        lpfnWndProc: Some(control_wnd_proc),
        hInstance: hinstance,
        lpszClassName: CONTROL_CLASS,
        hIcon: app_icon.get(),
        hbrBackground: HBRUSH::default(),
        ..Default::default()
    };
    let gallery_wc = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(gallery_wnd_proc),
        hInstance: hinstance,
        lpszClassName: GALLERY_CLASS,
        hIcon: app_icon.get(),
        hbrBackground: HBRUSH::default(),
        ..Default::default()
    };
    // SAFETY: Class structs contain valid static names and window procedure pointers.
    unsafe {
        RegisterClassW(&render_wc);
        RegisterClassW(&control_wc);
        RegisterClassW(&gallery_wc);
    }

    let (mut monitor_rect, monitor_count) =
        target_monitor_rect_and_count(cfg.monitor_index, cfg.span_all);
    if normalize_monitor_selection(&mut cfg, monitor_count) {
        cfg.save();
        monitor_rect = target_monitor_rect_and_count(cfg.monitor_index, cfg.span_all).0;
    }
    let width = (monitor_rect.right - monitor_rect.left).max(1) as u32;
    let height = (monitor_rect.bottom - monitor_rect.top).max(1) as u32;

    // SAFETY: Registered class name and valid module instance.
    let wallpaper_res = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
            RENDER_CLASS,
            w!("LitePaper Surface"),
            WS_POPUP,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            width as i32,
            height as i32,
            HWND::default(),
            HMENU::default(),
            hinstance,
            None,
        )
    };
    let Ok(wallpaper_hwnd_raw) = wallpaper_res else {
        return;
    };
    let wallpaper_guard = WindowGuard(wallpaper_hwnd_raw);

    attach_behind_desktop_icons(wallpaper_guard.get(), monitor_rect);

    // Frameless rounded Spatial Glass Stage window; query per-monitor DPI after creation
    // so client area matches HUB_LOGICAL_W x HUB_LOGICAL_H DIPs with no caption border offset.
    let style = WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU;
    // SAFETY: Registered class name and valid module instance.
    let control_res = unsafe {
        CreateWindowExW(
            Default::default(),
            CONTROL_CLASS,
            w!("LitePaper"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            HUB_LOGICAL_W,
            HUB_LOGICAL_H,
            HWND::default(),
            HMENU::default(),
            hinstance,
            None,
        )
    };
    let Ok(control_hwnd_raw) = control_res else {
        return;
    };
    let control_guard = WindowGuard(control_hwnd_raw);
    let control_hwnd = control_guard.get();

    // SAFETY: `control_hwnd` is a freshly created live window.
    let dpi = unsafe { GetDpiForWindow(control_hwnd).max(96) as i32 };
    let win_w = (HUB_LOGICAL_W * dpi + 48) / 96;
    let win_h = (HUB_LOGICAL_H * dpi + 48) / 96;
    // SAFETY: Moves and sizes the newly created Hub window centered on the primary screen.
    unsafe {
        let cx = (GetSystemMetrics(SM_CXSCREEN) - win_w) / 2;
        let cy = (GetSystemMetrics(SM_CYSCREEN) - win_h) / 2;
        let _ = SetWindowPos(
            control_hwnd,
            HWND::default(),
            cx.max(20),
            cy.max(20),
            win_w,
            win_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }

    let system_is_dark = !detect_windows_light_theme();
    apply_dwm_chrome(control_hwnd, effective_is_dark(cfg.theme, system_is_dark));

    // Prefer native OLE IDropTarget; fall back to WM_DROPFILES only if RegisterDragDrop fails.
    if !register_hub_drop_target(control_hwnd) {
        // SAFETY: `control_hwnd` is a live window owned by the calling thread.
        unsafe {
            DragAcceptFiles(control_hwnd, true);
        }
    }

    let occlusion_hooks = OcclusionHooks::install(control_hwnd, WM_OCCLUSION_CHECK);
    let use_occlusion_polling = occlusion_hooks.is_none();

    let mut renderer = Renderer::new(
        wallpaper_guard.get(),
        width,
        height,
        cfg.preset,
        opts.debug_log,
    );
    renderer.set_fit_mode(cfg.fit_mode);
    renderer.set_muted(cfg.muted);
    renderer.set_volume(cfg.volume);
    renderer.set_speed(cfg.speed);
    renderer.set_monitor_rect(monitor_rect);
    renderer.set_shader_params(ShaderParams {
        speed: cfg.shader_speed,
        intensity: cfg.shader_intensity,
        hue_deg: cfg.shader_hue,
        mouse_reactive: cfg.shader_mouse,
    });

    let library = Config::load_library(cfg.wallpaper_path.as_deref());
    let favorites = load_favorites();

    let mut error_banner = None;
    if let Some(sh_id) = cfg.shader_id.clone() {
        if renderer.load_builtin_shader(&sh_id).is_err() {
            error_banner = Some(BannerError::OpenFailed);
            renderer.set_ambient_preset(cfg.preset);
        }
    } else if let Some(path) = cfg.wallpaper_path.clone() {
        if path.exists() {
            if renderer.load_wallpaper(&path).is_err() {
                error_banner = Some(BannerError::OpenFailed);
                renderer.set_ambient_preset(cfg.preset);
            }
        } else {
            error_banner = Some(BannerError::Missing);
            renderer.repaint();
        }
    } else {
        renderer.repaint();
    }

    let autostart_enabled = is_autostart_enabled();
    // SAFETY: Valid static UTF-16 message name.
    let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    add_tray_icon(control_hwnd, app_icon.get(), cfg.lang, false);

    let wallpaper_hwnd = wallpaper_guard.release();
    let _ = control_guard.release();

    APP.with(|cell| {
        *cell.borrow_mut() = Some(AppState {
            control_hwnd,
            wallpaper_hwnd,
            gallery_hwnd: HWND::default(),
            config: cfg,
            library,
            monitor_rect,
            monitor_count,
            renderer: Some(renderer),
            hub: None, // Lazily created in `show_hub` to keep `--hidden` RAM minimal.
            hub_taken: false,
            hub_reel: ReelMode::Media,
            gallery: None, // Lazily created in `open_gallery` so closed Gallery uses 0 RAM.
            gallery_taken: false,
            gallery_sort: WallhavenSort::Toplist,
            gallery_cat: WallhavenCat::All,
            gallery_status: None,
            gallery_batch_queue: VecDeque::new(),
            gallery_batch_done: 0,
            gallery_batch_total: 0,
            gallery_append_mode: false,
            gallery_tracking_mouse: false,
            gallery_render_retry_done: false,
            gallery_pending_release: false,
            gallery_pending_resize: false,
            workshop_tab: WorkshopTab::Featured,
            workshop_cat: WorkshopCategory::All,
            more_sub: MoreSubSource::Wallhaven,
            favorites,
            favorite_items_cache: HashMap::new(),
            installed_keys: HashSet::new(),
            gallery_anim_timer_on: false,
            thumb_worker: None,
            discover_worker: None,
            discover_gen: 0,
            discover_source: DiscoverSource::All,
            discover_page: 1,
            discover_has_more: false,
            discover_loading: false,
            discover_error: None,
            discover_items: Vec::new(),
            discover_downloading_id: None,
            transcode_worker: TranscodeWorker::new(),
            use_occlusion_polling,
            user_paused: false,
            auto_paused: false,
            auto_pause_reason: AutoPauseReason::None,
            error_banner,
            autostart_enabled,
            system_is_dark,
            slider_dirty: false,
            taskbar_created_msg,
            icon: app_icon.get(),
            tracking_mouse: false,
            pending_release_hub: false,
            pending_resize_hub: false,
            pending_invalidate_thumbs: Vec::new(),
            pending_dnd_hover: None,
            render_retry_done: false,
        });
    });

    update_timers(control_hwnd);
    evaluate_auto_pause(control_hwnd);
    maybe_request_transcode(control_hwnd);

    // Start hidden in the system tray by default (zero Hub/Direct2D RAM on launch).
    // Open the Hub with `--show`, by clicking the tray icon, or by launching again.
    if opts.force_show {
        show_hub(control_hwnd);
    }

    // SAFETY: Standard Win32 UI message loop on the owning STA thread.
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Unhook WinEvent hooks and revoke OLE drop target before tearing down AppState and `_com_runtime`.
    drop(occlusion_hooks);
    revoke_hub_drop_target(control_hwnd);
    remove_tray_icon(control_hwnd);

    // Take `AppState` out before dropping so workers join and COM/D3D/D2D destructors run outside `RefCell`.
    let app = APP.with(|cell| cell.borrow_mut().take());
    drop(app);
    drop(app_icon);
}

fn ensure_thumb_worker(hwnd: HWND) {
    let need_worker = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|app| app.thumb_worker.is_none())
            .unwrap_or(false)
    });
    if !need_worker {
        return;
    }
    let worker = ThumbWorker::new(hwnd, WM_THUMB_READY);
    let dropped = APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if app.thumb_worker.is_none() {
                app.thumb_worker = Some(worker);
                None
            } else {
                Some(worker)
            }
        } else {
            Some(worker)
        }
    });
    drop(dropped);
}

fn ensure_hub_initialized(hwnd: HWND) {
    let need_hub = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|app| app.hub.is_none() && !app.hub_taken)
            .unwrap_or(false)
    });
    if need_hub {
        let created = HubUi::new(hwnd).ok();
        let dropped = APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                if app.hub.is_none() && !app.hub_taken {
                    app.hub = created;
                    None
                } else {
                    created
                }
            } else {
                created
            }
        });
        drop(dropped);
    }
    ensure_thumb_worker(hwnd);
}

fn maybe_drop_idle_thumb_worker() {
    let control_hwnd = APP.with(|cell| {
        let guard = cell.borrow();
        let app = guard.as_ref()?;
        app.thumb_worker.as_ref()?;
        Some(app.control_hwnd)
    });
    let Some(control_hwnd) = control_hwnd else {
        return;
    };
    // SAFETY: Queries visibility/iconic flags on the live Hub window owned by this thread.
    let hub_hidden_or_minimized = control_hwnd.0.is_null()
        || unsafe { !IsWindowVisible(control_hwnd).as_bool() || IsIconic(control_hwnd).as_bool() };
    let dropped = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        let hub_absent = app.hub.is_none() && !app.hub_taken;
        if hub_hidden_or_minimized || hub_absent {
            app.thumb_worker.take()
        } else {
            None
        }
    });
    drop(dropped);
}

fn maybe_drop_idle_discover_worker() {
    let info = APP.with(|cell| {
        let guard = cell.borrow();
        let app = guard.as_ref()?;
        app.discover_worker.as_ref()?;
        Some((app.control_hwnd, app.gallery_hwnd))
    });
    let Some((control_hwnd, gallery_hwnd)) = info else {
        return;
    };
    // SAFETY: Queries visibility/iconic flags on live windows owned by this thread.
    let gallery_visible =
        !gallery_hwnd.0.is_null() && unsafe { IsWindowVisible(gallery_hwnd).as_bool() };
    if gallery_visible {
        return;
    }
    // SAFETY: Queries visibility/iconic flags on the live Hub window owned by this thread.
    let hub_visible = !control_hwnd.0.is_null()
        && unsafe { IsWindowVisible(control_hwnd).as_bool() && !IsIconic(control_hwnd).as_bool() };
    let dropped = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        let hub_using_discover = hub_visible
            && (app.hub.is_some() || app.hub_taken)
            && app.hub_reel == ReelMode::Discover;
        if app.discover_downloading_id.is_some()
            || !app.gallery_batch_queue.is_empty()
            || app.discover_loading
            || hub_using_discover
        {
            return None;
        }
        app.discover_worker.take()
    });
    drop(dropped);
}

fn ensure_discover_worker(hwnd: HWND) {
    let need_worker = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|app| app.discover_worker.is_none())
            .unwrap_or(false)
    });
    if !need_worker {
        return;
    }
    let worker = DiscoverWorker::new(hwnd, WM_DISCOVER_READY);
    let dropped = APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if app.discover_worker.is_none() {
                app.discover_worker = Some(worker);
                None
            } else {
                Some(worker)
            }
        } else {
            Some(worker)
        }
    });
    drop(dropped);
}

fn start_discover_search(hwnd: HWND, reset_page: bool, append: bool) {
    ensure_discover_worker(hwnd);
    let ghwnd = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|a| a.gallery_hwnd)
            .unwrap_or_default()
    });
    // SAFETY: Checks visibility of the live Gallery window if created.
    let gallery_visible = !ghwnd.0.is_null() && unsafe { IsWindowVisible(ghwnd).as_bool() };
    let query = if gallery_visible {
        with_gallery(|g| g.query().to_string())
            .or_else(|| with_hub(|h| h.discover_query().to_string()))
            .unwrap_or_default()
    } else {
        with_hub(|h| h.discover_query().to_string()).unwrap_or_default()
    };

    if !append {
        let _ = with_hub(|h| h.clear_discover_thumbs());
        let _ = with_gallery(|g| g.reset_for_new_results());
    }

    let cmd = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        app.discover_gen = app.discover_gen.wrapping_add(1);
        app.gallery_append_mode = append;
        if reset_page {
            app.discover_page = 1;
        }
        app.discover_error = None;
        if !append {
            app.discover_items.clear();
            app.gallery_status = None;
        }
        // Short-circuit offline tabs (Shaders / Favorites / empty-key Video) on UI thread.
        if app.workshop_tab == WorkshopTab::Favorites {
            let lang_vi = app.config.lang == Lang::Vi;
            let q_lower = query.trim().to_lowercase();
            let mut seen = HashSet::new();
            let mut fav_items: Vec<DiscoverItem> =
                builtin_shader_items(WorkshopCategory::All, &query, lang_vi)
                    .into_iter()
                    .filter(|it| app.favorites.contains(&item_key(it.source, &it.id)))
                    .filter(|it| seen.insert(item_key(it.source, &it.id)))
                    .collect();
            for (k, item) in &app.favorite_items_cache {
                if !app.favorites.contains(k) || !seen.insert(k.clone()) {
                    continue;
                }
                if !q_lower.is_empty()
                    && !item.title.to_lowercase().contains(&q_lower)
                    && !item.meta.author.to_lowercase().contains(&q_lower)
                    && !item.meta.category.as_str().contains(&q_lower)
                {
                    continue;
                }
                fav_items.push(item.clone());
            }
            app.discover_items = fav_items;
            app.discover_loading = false;
            app.discover_has_more = false;
            return None;
        }
        if app.workshop_tab == WorkshopTab::Shaders && app.config.workshop_feed_url.is_empty() {
            let lang_vi = app.config.lang == Lang::Vi;
            app.discover_items = builtin_shader_items(app.workshop_cat, &query, lang_vi);
            app.discover_loading = false;
            app.discover_has_more = false;
            return None;
        }
        app.discover_loading = true;
        let per_page = if app.discover_source == DiscoverSource::All {
            48
        } else {
            24
        };
        let cat_filter =
            if app.workshop_tab == WorkshopTab::More && app.more_sub == MoreSubSource::Wallhaven {
                WallhavenCat::All
            } else {
                app.gallery_cat
            };
        Some(DiscoverCmd::Search {
            gen: app.discover_gen,
            source: app.discover_source,
            query,
            page: app.discover_page,
            per_page,
            sort: app.gallery_sort,
            cat: cat_filter,
            category: app.workshop_cat,
            lang_vi: app.config.lang == Lang::Vi,
            workshop_feed_url: app.config.workshop_feed_url.clone(),
            wallhaven_key: app.config.wallhaven_key.clone(),
            pixabay_key: app.config.pixabay_key.clone(),
        })
    });

    if let Some(cmd) = cmd {
        APP.with(|cell| {
            if let Some(worker) = cell
                .borrow()
                .as_ref()
                .and_then(|app| app.discover_worker.as_ref())
            {
                worker.send(cmd);
            }
        });
    } else {
        // Keep worker's `latest_search_gen` in sync when a tab short-circuits on the UI thread,
        // otherwise `FetchThumb` requests for the new generation get dropped as stale.
        let new_gen = APP.with(|cell| cell.borrow().as_ref().map(|a| a.discover_gen));
        if let Some(gen) = new_gen {
            APP.with(|cell| {
                if let Some(worker) = cell
                    .borrow()
                    .as_ref()
                    .and_then(|app| app.discover_worker.as_ref())
                {
                    worker.set_search_gen(gen);
                }
            });
        }
    }
    invalidate_gallery();
    invalidate_hub(hwnd);
}

fn open_gallery(control_hwnd: HWND) {
    let existing = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|a| a.gallery_hwnd)
            .unwrap_or_default()
    });
    let ghwnd = if !existing.0.is_null() {
        existing
    } else {
        // SAFETY: `None` requests the current executable module handle.
        let hmodule = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let hinstance = HINSTANCE(hmodule.0);
        // SAFETY: `GALLERY_CLASS` is registered in `main()` before the message loop starts.
        let created = unsafe {
            CreateWindowExW(
                Default::default(),
                GALLERY_CLASS,
                w!("LitePaper Gallery"),
                WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                GALLERY_LOGICAL_W,
                GALLERY_LOGICAL_H,
                HWND::default(),
                HMENU::default(),
                hinstance,
                None,
            )
        };
        let Ok(ghwnd) = created else {
            return;
        };
        // SAFETY: `ghwnd` is a freshly created live window owned by this thread.
        let dpi = unsafe { GetDpiForWindow(ghwnd).max(96) as i32 };
        let win_w = (GALLERY_LOGICAL_W * dpi + 48) / 96;
        let win_h = (GALLERY_LOGICAL_H * dpi + 48) / 96;
        let mon = APP.with(|cell| cell.borrow().as_ref().map(|a| a.monitor_rect));
        let (cx, cy) = if let Some(r) = mon.filter(|r| r.right > r.left && r.bottom > r.top) {
            (
                (r.left + ((r.right - r.left) - win_w) / 2).max(r.left),
                (r.top + ((r.bottom - r.top) - win_h) / 2).max(r.top),
            )
        } else {
            // SAFETY: Queries primary monitor dimensions for centering fallback.
            unsafe {
                (
                    ((GetSystemMetrics(SM_CXSCREEN) - win_w) / 2).max(20),
                    ((GetSystemMetrics(SM_CYSCREEN) - win_h) / 2).max(20),
                )
            }
        };
        // SAFETY: Centers and DPI-scales the newly created Gallery window.
        unsafe {
            let _ = SetWindowPos(
                ghwnd,
                HWND::default(),
                cx,
                cy,
                win_w,
                win_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                app.gallery_hwnd = ghwnd;
            }
        });
        ghwnd
    };

    let (need_ui, is_dark) = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|a| {
                (
                    a.gallery.is_none() && !a.gallery_taken,
                    effective_is_dark(a.config.theme, a.system_is_dark),
                )
            })
            .unwrap_or((false, true))
    });
    if need_ui {
        let ui = GalleryUi::new(ghwnd);
        let dropped = APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                if app.gallery.is_none() && !app.gallery_taken {
                    app.gallery = Some(ui);
                    None
                } else {
                    Some(ui)
                }
            } else {
                Some(ui)
            }
        });
        drop(dropped);
    }

    apply_dwm_chrome(ghwnd, is_dark);
    // SAFETY: `ghwnd` is the live Gallery window.
    unsafe {
        if IsIconic(ghwnd).as_bool() {
            let _ = ShowWindow(ghwnd, SW_RESTORE);
        }
        let _ = ShowWindow(ghwnd, SW_SHOW);
        let _ = SetForegroundWindow(ghwnd);
        let _ = InvalidateRect(ghwnd, None, false);
    }

    ensure_discover_worker(control_hwnd);
    let should_search = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|a| a.discover_items.is_empty() && !a.discover_loading)
            .unwrap_or(false)
    });
    if should_search {
        start_discover_search(control_hwnd, true, false);
    }
}

fn hide_gallery(ghwnd: HWND) {
    if !ghwnd.0.is_null() {
        // SAFETY: `ghwnd` is the live Gallery window.
        unsafe {
            let _ = KillTimer(ghwnd, TIMER_GALLERY_HOVER);
            let _ = ShowWindow(ghwnd, SW_HIDE);
        }
    }
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.gallery_tracking_mouse = false;
            app.gallery_anim_timer_on = false;
        }
    });
    release_gallery_or_queue();
    maybe_drop_idle_discover_worker();
    trim_working_set();
}

fn sync_gallery_anim_timer(ghwnd: HWND) {
    if ghwnd.0.is_null() {
        return;
    }
    let want = with_gallery(|g| g.needs_anim_timer()).unwrap_or(false);
    let action = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if want && !app.gallery_anim_timer_on {
            app.gallery_anim_timer_on = true;
            Some(true)
        } else if !want && app.gallery_anim_timer_on {
            app.gallery_anim_timer_on = false;
            Some(false)
        } else {
            None
        }
    });
    match action {
        Some(true) => unsafe {
            SetTimer(ghwnd, TIMER_GALLERY_HOVER, GALLERY_ANIM_INTERVAL_MS, None);
        },
        Some(false) => unsafe {
            let _ = KillTimer(ghwnd, TIMER_GALLERY_HOVER);
        },
        None => {}
    }
}

fn refresh_installed_keys() {
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.installed_keys.clear();
            for item in &app.discover_items {
                if find_installed_path(item).is_some() {
                    app.installed_keys.insert(item_key(item.source, &item.id));
                }
            }
        }
    });
}

fn apply_builtin_shader(control_hwnd: HWND, id: &str) -> bool {
    let was_dxgi =
        with_renderer(|r| matches!(r.mode(), Mode::Video | Mode::Shader)).unwrap_or(false);
    let ok = matches!(with_renderer(|r| r.load_builtin_shader(id)), Some(Ok(())));
    if ok {
        recreate_wallpaper_surface_if_needed(was_dxgi);
    }
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if ok {
                app.config.shader_id = Some(id.to_string());
                app.config.wallpaper_path = None;
                app.config.save();
                app.auto_paused = false;
                app.auto_pause_reason = AutoPauseReason::None;
                app.error_banner = None;
                let s = strings(app.config.lang);
                app.gallery_status = Some(s.gal_applied_ok.to_string());
            } else {
                app.error_banner = Some(BannerError::OpenFailed);
            }
        }
    });
    apply_pause_state(control_hwnd);
    evaluate_auto_pause(control_hwnd);
    invalidate_gallery();
    ok
}

fn start_single_discover_download(control_hwnd: HWND, idx: usize, apply: bool) {
    let shader_id = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|a| a.discover_items.get(idx))
            .and_then(|it| it.meta.shader_id.clone())
    });
    if let Some(id) = shader_id {
        apply_builtin_shader(control_hwnd, &id);
        return;
    }
    if apply {
        let existing = APP.with(|cell| {
            cell.borrow()
                .as_ref()
                .and_then(|a| a.discover_items.get(idx))
                .and_then(find_installed_path)
        });
        if let Some(path) = existing {
            let ok = apply_wallpaper_path(control_hwnd, path, true);
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let s = strings(app.config.lang);
                    app.gallery_status = Some(
                        if ok {
                            s.gal_applied_ok
                        } else {
                            s.gal_err_decode
                        }
                        .to_string(),
                    );
                }
            });
            invalidate_gallery();
            return;
        }
    }
    let req = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if app.discover_downloading_id.is_some() {
            return None;
        }
        let item = app.discover_items.get(idx)?.clone();
        app.discover_downloading_id = Some(item.id.clone());
        app.discover_error = None;
        app.gallery_status = None;
        Some(DiscoverCmd::Download { item, apply })
    });
    if let Some(cmd) = req {
        ensure_discover_worker(control_hwnd);
        APP.with(|cell| {
            if let Some(worker) = cell
                .borrow()
                .as_ref()
                .and_then(|app| app.discover_worker.as_ref())
            {
                worker.send(cmd);
            }
        });
        invalidate_hub(control_hwnd);
        invalidate_gallery();
    }
}

fn pump_next_batch_download(control_hwnd: HWND) {
    let cmd = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        if app.discover_downloading_id.is_some() {
            return None;
        }
        let item = app.gallery_batch_queue.pop_front()?;
        app.discover_downloading_id = Some(item.id.clone());
        app.discover_error = None;
        Some(DiscoverCmd::Download { item, apply: false })
    });
    if let Some(cmd) = cmd {
        ensure_discover_worker(control_hwnd);
        APP.with(|cell| {
            if let Some(worker) = cell
                .borrow()
                .as_ref()
                .and_then(|app| app.discover_worker.as_ref())
            {
                worker.send(cmd);
            }
        });
        invalidate_hub(control_hwnd);
        invalidate_gallery();
    }
}

fn show_hub(hwnd: HWND) {
    ensure_hub_initialized(hwnd);
    let autostart = is_autostart_enabled();
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.autostart_enabled = autostart;
        }
    });
    // SAFETY: `hwnd` is the live Hub window.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn hide_hub(hwnd: HWND) {
    // SAFETY: `hwnd` is the live Hub window.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    // Release Direct2D target & cached thumbnails so background RAM drops back down.
    release_hub_or_queue();
    maybe_drop_idle_thumb_worker();
    maybe_drop_idle_discover_worker();
    trim_working_set();
}

fn invalidate_hub(hwnd: HWND) {
    // SAFETY: `hwnd` is the live Hub window.
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn update_timers(control_hwnd: HWND) {
    let params = APP.with(|cell| {
        let guard = cell.borrow();
        let app = guard.as_ref()?;
        let renderer = app.renderer.as_ref()?;
        let mode = renderer.mode();
        let needs_frame = renderer.needs_frame_timer();
        let video_interval_ms = if mode == Mode::Video {
            renderer.video_frame_interval_ms(app.config.fps_cap)
        } else {
            None
        };
        Some((
            mode,
            needs_frame,
            video_interval_ms,
            app.use_occlusion_polling,
            app.config.auto_pause,
            app.config.pause_on_battery,
            app.config.fps_cap,
        ))
    });
    let Some((
        mode,
        needs_frame,
        video_interval_ms,
        use_occlusion_polling,
        auto_pause,
        pause_on_battery,
        fps_cap,
    )) = params
    else {
        return;
    };

    // SAFETY: Valid timer IDs on the live Hub window.
    unsafe {
        let _ = KillTimer(control_hwnd, TIMER_FRAME);
        let _ = KillTimer(control_hwnd, TIMER_STATUS);
    }

    let need_status = use_occlusion_polling
        && matches!(mode, Mode::Video | Mode::Ambient | Mode::Shader)
        && (auto_pause || pause_on_battery);
    if need_status {
        // SAFETY: Valid timer ID and interval on the live Hub window.
        unsafe {
            SetTimer(control_hwnd, TIMER_STATUS, STATUS_TIMER_INTERVAL_MS, None);
        }
    }

    if needs_frame {
        let interval_ms = match mode {
            Mode::Video => {
                video_interval_ms.unwrap_or_else(|| (1000 / fps_cap.clamp(10, 120)).max(8))
            }
            Mode::Shader => (1000 / fps_cap.clamp(10, 120)).max(8),
            Mode::Ambient => AMBIENT_FRAME_INTERVAL_MS,
            Mode::Image => return,
        };
        // SAFETY: Valid timer ID and interval on the live Hub window.
        unsafe {
            SetTimer(control_hwnd, TIMER_FRAME, interval_ms, None);
        }
    }
}

fn apply_pause_state(control_hwnd: HWND) {
    let should_pause = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|app| app.user_paused || app.auto_paused)
    });
    if let Some(paused) = should_pause {
        with_renderer(|r| r.set_paused(paused));
    }
    update_timers(control_hwnd);
    invalidate_hub(control_hwnd);
}

fn reattach_and_resize() {
    let target = APP.with(|cell| {
        cell.borrow().as_ref().map(|app| {
            (
                app.wallpaper_hwnd,
                app.config.monitor_index,
                app.config.span_all,
            )
        })
    });
    let Some((wallpaper_hwnd, monitor_index, span_all)) = target else {
        return;
    };

    let (mut rect, mon_count) = target_monitor_rect_and_count(monitor_index, span_all);
    let normalized = APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if normalize_monitor_selection(&mut app.config, mon_count) {
                app.config.save();
                return Some((app.config.monitor_index, app.config.span_all));
            }
        }
        None
    });
    if let Some((idx, span)) = normalized {
        rect = target_monitor_rect_and_count(idx, span).0;
    }

    attach_behind_desktop_icons(wallpaper_hwnd, rect);

    let w = (rect.right - rect.left).max(1) as u32;
    let h = (rect.bottom - rect.top).max(1) as u32;
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.monitor_rect = rect;
            app.monitor_count = mon_count;
        }
    });
    with_renderer(|r| {
        r.set_monitor_rect(rect);
        let _ = r.resize(w, h);
    });
}

fn maybe_request_transcode(hwnd: HWND) {
    let req = with_renderer(|r| r.needs_transcode_cache()).flatten();
    if let Some((orig, w, h)) = req {
        APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                app.transcode_worker
                    .request(orig, w, h, hwnd, WM_CACHE_READY);
            }
        });
    }
}

/// Replaces the wallpaper surface HWND when leaving `Mode::Video`, because Windows DWM
/// retains a dropped DXGI flip-model swap-chain surface over subsequent GDI/D2D paints
/// on the same HWND.
fn recreate_wallpaper_surface_if_needed(was_dxgi: bool) {
    if !was_dxgi {
        return;
    }
    let cur_mode = with_renderer(|r| r.mode());
    if matches!(cur_mode, Some(Mode::Video | Mode::Shader)) || cur_mode.is_none() {
        return;
    }
    let info = APP.with(|cell| {
        let guard = cell.borrow();
        let app = guard.as_ref()?;
        Some((app.wallpaper_hwnd, app.monitor_rect))
    });
    let Some((old_hwnd, rect)) = info else {
        return;
    };
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    // SAFETY: `RENDER_CLASS` is already registered on this thread and module.
    let new_hwnd = unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return;
        };
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
            RENDER_CLASS,
            w!("LitePaper Surface"),
            WS_POPUP,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            w,
            h,
            HWND::default(),
            HMENU::default(),
            HINSTANCE(hmod.0),
            None,
        ) else {
            return;
        };
        hwnd
    };
    attach_behind_desktop_icons(new_hwnd, rect);
    with_renderer(|r| {
        r.replace_hwnd(new_hwnd);
        r.repaint();
    });
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.wallpaper_hwnd = new_hwnd;
        }
    });
    // SAFETY: Destroy the old surface only after the new surface is attached and painted,
    // immediately releasing any DWM-latched DXGI swap-chain frame without desktop flicker.
    unsafe {
        if !old_hwnd.0.is_null() {
            let _ = DestroyWindow(old_hwnd);
        }
    }
}

fn apply_wallpaper_path(control_hwnd: HWND, path: PathBuf, push_front: bool) -> bool {
    let was_dxgi =
        with_renderer(|r| matches!(r.mode(), Mode::Video | Mode::Shader)).unwrap_or(false);
    let load_res = with_renderer(|r| r.load_wallpaper(&path));
    let succeeded = matches!(load_res, Some(Ok(())));
    if succeeded {
        recreate_wallpaper_surface_if_needed(was_dxgi);
    }
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if succeeded {
                if push_front {
                    Config::push_library_item(&mut app.library, &path);
                } else {
                    Config::ensure_library_item(&mut app.library, &path);
                }
                app.config.wallpaper_path = Some(path.clone());
                app.config.shader_id = None;
                app.config.save();
                app.auto_paused = false;
                app.auto_pause_reason = AutoPauseReason::None;
                app.error_banner = None;
            } else {
                app.error_banner = Some(BannerError::OpenFailed);
            }
        }
    });
    if succeeded && push_front {
        invalidate_thumb_or_queue(&path);
    }
    apply_pause_state(control_hwnd);
    evaluate_auto_pause(control_hwnd);
    if succeeded {
        maybe_request_transcode(control_hwnd);
    }
    succeeded
}

fn apply_dropped_media(hwnd: HWND, paths: Vec<PathBuf>) {
    let Some(first) = paths.first().cloned() else {
        return;
    };
    let was_dxgi =
        with_renderer(|r| matches!(r.mode(), Mode::Video | Mode::Shader)).unwrap_or(false);
    let load_res = with_renderer(|r| r.load_wallpaper(&first));
    let succeeded = matches!(load_res, Some(Ok(())));
    if succeeded {
        recreate_wallpaper_surface_if_needed(was_dxgi);
    }
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            Config::push_library_items(&mut app.library, &paths);
            if succeeded {
                app.config.wallpaper_path = Some(first);
                app.config.shader_id = None;
                app.config.save();
                app.auto_paused = false;
                app.auto_pause_reason = AutoPauseReason::None;
                app.error_banner = None;
            } else {
                app.error_banner = Some(BannerError::OpenFailed);
            }
        }
    });
    for p in &paths {
        invalidate_thumb_or_queue(p);
    }
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.hub_reel = ReelMode::Media;
        }
    });
    let _ = with_hub(|hub| hub.set_reel(ReelMode::Media));
    apply_pause_state(hwnd);
    evaluate_auto_pause(hwnd);
    if succeeded {
        maybe_request_transcode(hwnd);
    }
}

fn update_theme_and_chrome(hwnd: HWND, new_theme: ThemeMode) {
    let res = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        app.config.theme = new_theme;
        app.config.save();
        Some((
            effective_is_dark(new_theme, app.system_is_dark),
            app.gallery_hwnd,
        ))
    });
    if let Some((dark, ghwnd)) = res {
        apply_dwm_chrome(hwnd, dark);
        if !ghwnd.0.is_null() {
            apply_dwm_chrome(ghwnd, dark);
        }
    }
    invalidate_hub(hwnd);
    invalidate_gallery();
}

fn update_lang(hwnd: HWND, lang: Lang) {
    let icon = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        app.config.lang = lang;
        app.config.save();
        Some(app.icon)
    });
    if let Some(icon) = icon {
        add_tray_icon(hwnd, icon, lang, true);
    }
    invalidate_hub(hwnd);
    invalidate_gallery();
}

fn dispatch_action(hwnd: HWND, action: HubAction) {
    match action {
        HubAction::None => {}
        HubAction::StartWindowDrag => {
            // SAFETY: Initiates standard caption drag on the live Hub window.
            unsafe {
                let _ = ReleaseCapture();
                let _ = SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    WPARAM(HTCAPTION as usize),
                    LPARAM(0),
                );
            }
        }
        HubAction::ToggleInspector => {
            let _ = with_hub(|hub| hub.toggle_inspector());
            invalidate_hub(hwnd);
        }
        HubAction::SetReel(reel) => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.hub_reel = reel;
                }
            });
            if reel == ReelMode::Discover {
                let _ = with_hub(|hub| {
                    hub.set_inspector_open(false);
                    hub.set_reel(ReelMode::Discover);
                });
                ensure_discover_worker(hwnd);
                let should_search = APP.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|a| a.discover_items.is_empty() && !a.discover_loading)
                        .unwrap_or(false)
                });
                if should_search {
                    start_discover_search(hwnd, false, false);
                } else {
                    invalidate_hub(hwnd);
                }
            } else {
                let _ = with_hub(|hub| hub.set_reel(reel));
                invalidate_hub(hwnd);
            }
        }
        HubAction::OpenGallery => open_gallery(hwnd),
        HubAction::SetDiscoverSource(src) => {
            let should_search = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                if app.discover_source != src {
                    app.discover_source = src;
                    app.discover_items.clear();
                    Some(true)
                } else if app.discover_items.is_empty() && !app.discover_loading {
                    Some(true)
                } else {
                    Some(false)
                }
            });
            if should_search == Some(true) {
                start_discover_search(hwnd, true, false);
            }
        }
        HubAction::FocusDiscoverSearch => {}
        HubAction::ClearDiscoverSearch => {
            let _ = with_hub(|h| h.clear_discover_query());
            start_discover_search(hwnd, true, false);
        }
        HubAction::DiscoverSearch => {
            start_discover_search(hwnd, true, false);
        }
        HubAction::DiscoverPage(delta) => {
            let can_turn = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                if app.discover_loading || (delta > 0 && !app.discover_has_more) {
                    return None;
                }
                let next =
                    (app.discover_page as i64 + delta as i64).clamp(1, u32::MAX as i64) as u32;
                if next == app.discover_page {
                    return None;
                }
                app.discover_page = next;
                app.discover_items.clear();
                Some(())
            });
            if can_turn.is_some() {
                start_discover_search(hwnd, false, false);
            }
        }
        HubAction::DiscoverRefresh => {
            start_discover_search(hwnd, false, false);
        }
        HubAction::SelectDiscoverItem(idx) => {
            start_single_discover_download(hwnd, idx, true);
        }
        HubAction::CycleFit => {
            let next = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                let next = match app.config.fit_mode {
                    FitMode::Fill => FitMode::Fit,
                    FitMode::Fit => FitMode::Stretch,
                    FitMode::Stretch => FitMode::Fill,
                };
                app.config.fit_mode = next;
                app.config.save();
                Some(next)
            });
            if let Some(fit) = next {
                with_renderer(|r| r.set_fit_mode(fit));
            }
            invalidate_hub(hwnd);
        }
        HubAction::Minimize => {
            // SAFETY: `hwnd` is the live Hub window.
            unsafe {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
            release_hub_or_queue();
            trim_working_set();
        }
        HubAction::ToggleLang => {
            let next = APP.with(|cell| cell.borrow().as_ref().map(|a| a.config.lang.toggle()));
            if let Some(lang) = next {
                update_lang(hwnd, lang);
            }
        }
        HubAction::SetLang(lang) => update_lang(hwnd, lang),
        HubAction::ToggleTheme => {
            let next = APP.with(|cell| cell.borrow().as_ref().map(|a| a.config.theme.toggle()));
            if let Some(theme) = next {
                update_theme_and_chrome(hwnd, theme);
            }
        }
        HubAction::SetTheme(theme) => update_theme_and_chrome(hwnd, theme),
        HubAction::OpenFile => {
            if let Some(path) = pick_media_file(hwnd) {
                apply_wallpaper_path(hwnd, path, true);
            }
        }
        HubAction::SelectPreset(preset) => {
            let was_dxgi =
                with_renderer(|r| matches!(r.mode(), Mode::Video | Mode::Shader)).unwrap_or(false);
            with_renderer(|r| r.set_ambient_preset(preset));
            recreate_wallpaper_surface_if_needed(was_dxgi);
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.config.preset = preset;
                    app.config.wallpaper_path = None;
                    app.config.shader_id = None;
                    app.config.save();
                    app.auto_paused = false;
                    app.auto_pause_reason = AutoPauseReason::None;
                    app.error_banner = None;
                }
            });
            apply_pause_state(hwnd);
            evaluate_auto_pause(hwnd);
        }
        HubAction::SelectMedia(path) => {
            if path.exists() {
                apply_wallpaper_path(hwnd, path, false);
            } else {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.error_banner = Some(BannerError::Missing);
                    }
                });
                invalidate_hub(hwnd);
            }
        }
        HubAction::RemoveMedia(path) => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.library.retain(|p| p != &path);
                    Config::save_library(&app.library);
                }
            });
            invalidate_thumb_or_queue(&path);
            invalidate_hub(hwnd);
        }
        HubAction::ReorderMedia { from, to } => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let len = app.library.len();
                    if from < len && to < len && from != to {
                        let item = app.library.remove(from);
                        app.library.insert(to, item);
                        Config::save_library(&app.library);
                    }
                }
            });
            invalidate_hub(hwnd);
        }
        HubAction::TogglePause => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.user_paused = !app.user_paused;
                }
            });
            apply_pause_state(hwnd);
        }
        HubAction::ToggleMute => {
            let muted = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                app.config.muted = !app.config.muted;
                app.config.save();
                Some(app.config.muted)
            });
            if let Some(muted) = muted {
                with_renderer(|r| r.set_muted(muted));
            }
            invalidate_hub(hwnd);
        }
        HubAction::SetFit(fit) => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.config.fit_mode = fit;
                    app.config.save();
                }
            });
            with_renderer(|r| r.set_fit_mode(fit));
            invalidate_hub(hwnd);
        }
        HubAction::SetFps(fps) => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.config.fps_cap = fps;
                    app.config.save();
                }
            });
            update_timers(hwnd);
            invalidate_hub(hwnd);
        }
        HubAction::SetSpeed(speed) => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.config.speed = speed;
                    app.config.save();
                }
            });
            with_renderer(|r| r.set_speed(speed));
            invalidate_hub(hwnd);
        }
        HubAction::SetVolume(vol) => {
            let clamped = vol.clamp(0.0, 1.0);
            let unmute = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                app.config.volume = clamped;
                app.slider_dirty = true;
                if app.config.muted && clamped > 0.01 {
                    app.config.muted = false;
                    Some(true)
                } else {
                    Some(false)
                }
            });
            if let Some(should_unmute) = unmute {
                with_renderer(|r| {
                    if should_unmute {
                        r.set_muted(false);
                    }
                    r.set_volume(clamped);
                });
            }
            // Config save is deferred to WM_LBUTTONUP / WM_CAPTURECHANGED.
            invalidate_hub(hwnd);
        }
        HubAction::CycleMonitor => {
            let count =
                APP.with(|cell| cell.borrow().as_ref().map(|a| a.monitor_count).unwrap_or(1));
            if count <= 1 {
                return;
            }
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if app.config.span_all {
                        app.config.span_all = false;
                        app.config.monitor_index = None;
                    } else if let Some(i) = app.config.monitor_index {
                        if i + 1 < count {
                            app.config.monitor_index = Some(i + 1);
                        } else {
                            app.config.monitor_index = None;
                            app.config.span_all = true;
                        }
                    } else {
                        app.config.monitor_index = Some(1.min(count - 1));
                    }
                    app.config.save();
                }
            });
            reattach_and_resize();
            invalidate_hub(hwnd);
        }
        HubAction::ToggleAutoPause => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.config.auto_pause = !app.config.auto_pause;
                    if !app.config.auto_pause
                        && app.auto_pause_reason == AutoPauseReason::Fullscreen
                    {
                        app.auto_paused = false;
                        app.auto_pause_reason = AutoPauseReason::None;
                    }
                    app.config.save();
                }
            });
            apply_pause_state(hwnd);
            evaluate_auto_pause(hwnd);
        }
        HubAction::ToggleBatteryPause => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.config.pause_on_battery = !app.config.pause_on_battery;
                    if !app.config.pause_on_battery
                        && app.auto_pause_reason == AutoPauseReason::Battery
                    {
                        app.auto_paused = false;
                        app.auto_pause_reason = AutoPauseReason::None;
                    }
                    app.config.save();
                }
            });
            apply_pause_state(hwnd);
            evaluate_auto_pause(hwnd);
        }
        HubAction::ToggleAutostart => {
            let current = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|a| a.autostart_enabled)
                    .unwrap_or_else(is_autostart_enabled)
            });
            set_autostart(!current);
            let actual = is_autostart_enabled();
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.autostart_enabled = actual;
                }
            });
            invalidate_hub(hwnd);
        }
        HubAction::Reattach => {
            reattach_and_resize();
            invalidate_hub(hwnd);
        }
        HubAction::HideToTray => hide_hub(hwnd),
        HubAction::Quit => {
            // DestroyWindow triggers WM_DESTROY so timers and OLE drop target clean up cleanly.
            // SAFETY: `hwnd` is the live Hub window.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

fn handle_hub_paint(hwnd: HWND) {
    // SAFETY: Standard BeginPaint/EndPaint pair for `WM_PAINT`.
    let mut ps = PAINTSTRUCT::default();
    unsafe {
        let _ = BeginPaint(hwnd, &mut ps);
    }

    // Take hub and snapshot data OUT of the RefCell borrow before Direct2D / MF calls
    // (which can pump messages re-entrantly into wnd_proc).
    let taken = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        let renderer = app.renderer.as_ref()?;
        let hub = app.hub.take()?;
        app.hub_taken = true;
        Some((
            hub,
            app.config.lang,
            app.config.theme,
            effective_is_dark(app.config.theme, app.system_is_dark),
            renderer.mode(),
            renderer.preset(),
            renderer.current_path().map(PathBuf::from),
            renderer.native_size(),
            app.config.fit_mode,
            app.config.fps_cap,
            app.config.speed,
            app.config.volume,
            app.config.muted,
            app.user_paused,
            app.auto_paused,
            app.auto_pause_reason,
            app.config.auto_pause,
            app.config.pause_on_battery,
            app.autostart_enabled,
            app.monitor_count,
            app.config.monitor_index,
            app.config.span_all,
            app.library.clone(),
            app.error_banner,
            app.discover_gen,
            app.discover_source,
            app.discover_page,
            app.discover_has_more,
            app.discover_loading,
            app.discover_error,
            app.discover_items.clone(),
            app.discover_downloading_id.clone(),
            renderer.shader_id().map(str::to_string),
        ))
    });

    if let Some((
        mut hub,
        lang,
        theme,
        is_dark,
        mode,
        preset,
        current_path,
        native_size,
        fit_mode,
        fps_cap,
        speed,
        volume,
        muted,
        user_paused,
        auto_paused,
        auto_pause_reason,
        auto_pause_enabled,
        battery_pause_enabled,
        autostart_enabled,
        monitor_count,
        monitor_index,
        span_all,
        library,
        error_banner,
        discover_gen,
        discover_source,
        discover_page,
        discover_has_more,
        discover_loading,
        discover_error,
        discover_items,
        discover_downloading_id,
        shader_id,
    )) = taken
    {
        let snap = HubSnapshot {
            lang,
            theme,
            is_dark,
            mode,
            preset,
            current_path: current_path.as_deref(),
            native_size,
            fit_mode,
            fps_cap,
            speed,
            volume,
            muted,
            user_paused,
            auto_paused,
            auto_pause_reason,
            auto_pause_enabled,
            battery_pause_enabled,
            autostart_enabled,
            monitor_count,
            monitor_index,
            span_all,
            library: &library,
            error_banner,
            discover_source,
            discover_page,
            discover_has_more,
            discover_loading,
            discover_error,
            discover_items: &discover_items,
            discover_downloading_id: discover_downloading_id.as_deref(),
            shader_id: shader_id.as_deref(),
        };
        let end_draw_failed = hub.render(&snap);
        let thumb_reqs = hub.drain_thumb_requests();
        let disc_reqs = hub.drain_discover_thumb_requests();
        restore_hub_with_pending(hub);

        if !thumb_reqs.is_empty() {
            ensure_thumb_worker(hwnd);
            APP.with(|cell| {
                if let Some(worker) = cell.borrow().as_ref().and_then(|a| a.thumb_worker.as_ref()) {
                    worker.enqueue(thumb_reqs);
                }
            });
        }
        if !disc_reqs.is_empty() {
            ensure_discover_worker(hwnd);
            APP.with(|cell| {
                if let Some(worker) = cell
                    .borrow()
                    .as_ref()
                    .and_then(|a| a.discover_worker.as_ref())
                {
                    for (source, item_id, url, w, h) in disc_reqs {
                        worker.send(DiscoverCmd::FetchThumb {
                            gen: discover_gen,
                            item_id,
                            source,
                            url,
                            w,
                            h,
                            shader_id: None,
                            preview_strip_url: None,
                            preview_frames: 1,
                            custom_feed: false,
                        });
                    }
                }
            });
        }

        let should_retry = APP.with(|cell| {
            let mut guard = cell.borrow_mut();
            let app = guard.as_mut()?;
            if end_draw_failed {
                if !app.render_retry_done {
                    app.render_retry_done = true;
                    return Some(true);
                }
            } else {
                app.render_retry_done = false;
            }
            Some(false)
        });
        if should_retry == Some(true) {
            // SAFETY: Bounded single retry after transient Direct2D `EndDraw` failure.
            unsafe {
                let _ = InvalidateRect(hwnd, None, false);
            }
        }
    }

    // SAFETY: Matches `BeginPaint` above.
    unsafe {
        let _ = EndPaint(hwnd, &ps);
    }
}

fn evaluate_auto_pause(hwnd: HWND) {
    let snap = APP.with(|cell| {
        let guard = cell.borrow();
        let app = guard.as_ref()?;
        let mode = app.renderer.as_ref()?.mode();
        if !matches!(mode, Mode::Video | Mode::Ambient) {
            return None;
        }
        Some((
            app.monitor_rect,
            app.config.pause_on_battery,
            app.config.auto_pause,
            app.auto_paused,
            app.auto_pause_reason,
        ))
    });
    let Some((monitor_rect, pause_on_battery, auto_pause, old_paused, old_reason)) = snap else {
        return;
    };

    let (paused, reason) = if pause_on_battery && is_on_battery() {
        (true, AutoPauseReason::Battery)
    } else if auto_pause && is_occluded_by_foreground(monitor_rect) {
        (true, AutoPauseReason::Fullscreen)
    } else {
        (false, AutoPauseReason::None)
    };

    if paused == old_paused && reason == old_reason {
        return;
    }

    let changed = APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if app.auto_paused != paused || app.auto_pause_reason != reason {
                app.auto_paused = paused;
                app.auto_pause_reason = reason;
                return true;
            }
        }
        false
    });
    if changed {
        apply_pause_state(hwnd);
    }
}

fn handle_keydown(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let is_repeat = (lparam.0 & (1 << 30)) != 0;
    let vk = wparam.0 as u16;

    if with_hub(|h| h.is_search_focused()).unwrap_or(false) {
        if vk == VK_ESCAPE.0 {
            let _ = with_hub(|h| h.set_search_focused(false));
            invalidate_hub(hwnd);
        } else if vk == VK_RETURN.0 && !is_repeat {
            dispatch_action(hwnd, HubAction::DiscoverSearch);
        } else if vk == VK_BACK.0 && with_hub(|h| h.on_search_backspace()).unwrap_or(false) {
            invalidate_hub(hwnd);
        }
        return;
    }

    // SAFETY: Queries current CTRL modifier state on the UI thread.
    let ctrl = (unsafe { GetKeyState(VK_CONTROL.0 as i32) } as u16 & 0x8000) != 0;

    if ctrl && vk == VK_O.0 {
        dispatch_action(hwnd, HubAction::OpenFile);
    } else if vk == VK_SPACE.0 && !is_repeat {
        dispatch_action(hwnd, HubAction::TogglePause);
    } else if vk == VK_M.0 && !is_repeat {
        dispatch_action(hwnd, HubAction::ToggleMute);
    } else if vk == VK_L.0 && !is_repeat {
        dispatch_action(hwnd, HubAction::ToggleLang);
    } else if vk == VK_ESCAPE.0 {
        // Priority: (1) cancel active drag, (2) close inspector, (3) hide to tray.
        let drag_cancelled = with_hub(|hub| hub.cancel_drag()).unwrap_or(false);
        let slider_was_dirty = APP.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|a| a.slider_dirty)
                .unwrap_or(false)
        });
        if drag_cancelled || slider_was_dirty {
            // SAFETY: Releases capture if a drag was active when Escape was pressed.
            unsafe {
                let _ = ReleaseCapture();
            }
            save_config_if_slider_dirty();
            invalidate_hub(hwnd);
            return;
        }
        let closed_inspector = with_hub(|hub| {
            if hub.inspector_open() {
                hub.set_inspector_open(false);
                true
            } else {
                false
            }
        })
        .unwrap_or(false);
        if closed_inspector {
            invalidate_hub(hwnd);
        } else {
            dispatch_action(hwnd, HubAction::HideToTray);
        }
    }
}

fn handle_discover_ready(hwnd: HWND) {
    let any_taken = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|app| app.hub_taken || app.gallery_taken)
            .unwrap_or(false)
    });
    if any_taken {
        // Re-entrant dispatch while `hub` or `gallery` is taken; re-post so events are never lost.
        // SAFETY: `hwnd` is the live control window.
        unsafe {
            let _ = PostMessageW(hwnd, WM_DISCOVER_READY, WPARAM(0), LPARAM(0));
        }
        return;
    }

    let events = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|app| app.discover_worker.as_ref())
            .map(DiscoverWorker::drain_events)
            .unwrap_or_default()
    });
    if events.is_empty() {
        return;
    }

    let mut dirty = false;
    let mut need_reset_gallery = false;
    let mut should_pump_batch = false;
    let mut download_finished = false;
    let mut thumbs = Vec::new();
    let mut downloads = Vec::new();

    APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(app) = guard.as_mut() else {
            return;
        };
        for ev in events {
            match ev {
                DiscoverEvent::SearchDone {
                    gen,
                    source,
                    page,
                    items,
                    has_more,
                } => {
                    if gen == app.discover_gen
                        && source == app.discover_source
                        && page == app.discover_page
                    {
                        app.discover_loading = false;
                        app.discover_error = None;
                        app.discover_has_more = has_more;
                        if app.gallery_append_mode {
                            app.gallery_append_mode = false;
                            for item in items {
                                let dup = app
                                    .discover_items
                                    .iter()
                                    .any(|e| e.source == item.source && e.id == item.id);
                                if !dup {
                                    app.discover_items.push(item);
                                }
                            }
                        } else {
                            app.discover_items = items;
                            need_reset_gallery = true;
                        }
                        dirty = true;
                    }
                }
                DiscoverEvent::SearchError {
                    gen,
                    source,
                    page,
                    err,
                } => {
                    if gen == app.discover_gen
                        && source == app.discover_source
                        && page == app.discover_page
                    {
                        app.discover_loading = false;
                        app.discover_error = Some(err);
                        app.discover_has_more = false;
                        app.gallery_append_mode = false;
                        dirty = true;
                    }
                }
                DiscoverEvent::ThumbReady {
                    gen,
                    item_id,
                    source,
                    w,
                    h,
                    pixels,
                    frames,
                } => {
                    if gen == app.discover_gen {
                        thumbs.push((item_id, source, w, h, pixels, frames));
                    }
                }
                DiscoverEvent::DownloadDone {
                    item_id,
                    path,
                    apply,
                } => {
                    if app.discover_downloading_id.as_deref() == Some(item_id.as_str()) {
                        app.discover_downloading_id = None;
                    }
                    if !apply && app.gallery_batch_total > 0 {
                        app.gallery_batch_done = app
                            .gallery_batch_done
                            .saturating_add(1)
                            .min(app.gallery_batch_total);
                    }
                    downloads.push((path, apply));
                    download_finished = true;
                    dirty = true;
                }
                DiscoverEvent::DownloadError { item_id, err, .. } => {
                    if app.discover_downloading_id.as_deref() == Some(item_id.as_str()) {
                        app.discover_downloading_id = None;
                    }
                    app.discover_error = Some(err);
                    let s = strings(app.config.lang);
                    app.gallery_status = Some(discover_error_msg(s, err).to_string());
                    if app.gallery_batch_total > 0 {
                        app.gallery_batch_done = app
                            .gallery_batch_done
                            .saturating_add(1)
                            .min(app.gallery_batch_total);
                        should_pump_batch = true;
                    }
                    download_finished = true;
                    dirty = true;
                }
            }
        }
    });

    if need_reset_gallery {
        refresh_installed_keys();
        let _ = with_gallery(|g| g.reset_for_new_results());
    }

    if !thumbs.is_empty() {
        let (has_hub, has_gallery) = APP.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|a| (a.hub.is_some(), a.gallery.is_some()))
                .unwrap_or((false, false))
        });
        if has_hub && has_gallery {
            let hub_thumbs = thumbs.clone();
            let hub_dirty = with_hub(|h| {
                let mut any = false;
                for (item_id, source, w, h_px, pixels, _) in hub_thumbs {
                    any |= h.apply_discover_thumb(item_id, source, w, h_px, pixels);
                }
                any
            })
            .unwrap_or(false);
            let gal_dirty = with_gallery(|g| {
                let mut any = false;
                for (item_id, source, w, h_px, pixels, frames) in thumbs {
                    any |= g.apply_thumb(item_id, source, w, h_px, pixels, frames);
                }
                any
            })
            .unwrap_or(false);
            dirty |= hub_dirty || gal_dirty;
        } else if has_hub {
            let hub_dirty = with_hub(|h| {
                let mut any = false;
                for (item_id, source, w, h_px, pixels, _) in thumbs {
                    any |= h.apply_discover_thumb(item_id, source, w, h_px, pixels);
                }
                any
            })
            .unwrap_or(false);
            dirty |= hub_dirty;
        } else if has_gallery {
            let gal_dirty = with_gallery(|g| {
                let mut any = false;
                for (item_id, source, w, h_px, pixels, frames) in thumbs {
                    any |= g.apply_thumb(item_id, source, w, h_px, pixels, frames);
                }
                any
            })
            .unwrap_or(false);
            dirty |= gal_dirty;
        }
        let ghwnd_anim = APP.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|a| a.gallery_hwnd)
                .unwrap_or_default()
        });
        sync_gallery_anim_timer(ghwnd_anim);
    }

    for (path, apply) in downloads {
        if apply {
            let ok = apply_wallpaper_path(hwnd, path, true);
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let s = strings(app.config.lang);
                    app.gallery_status = Some(
                        if ok {
                            s.gal_applied_ok
                        } else {
                            s.gal_err_decode
                        }
                        .to_string(),
                    );
                }
            });
        } else {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    Config::push_library_item(&mut app.library, &path);
                    let s = strings(app.config.lang);
                    app.gallery_status = Some(s.gal_saved_ok.to_string());
                }
            });
            invalidate_thumb_or_queue(&path);
        }
        refresh_installed_keys();
        should_pump_batch = true;
        dirty = true;
    }

    if should_pump_batch {
        let queue_empty = APP.with(|cell| {
            let mut guard = cell.borrow_mut();
            let Some(app) = guard.as_mut() else {
                return true;
            };
            if app.gallery_batch_queue.is_empty() {
                app.gallery_batch_done = 0;
                app.gallery_batch_total = 0;
                true
            } else {
                false
            }
        });
        if !queue_empty {
            pump_next_batch_download(hwnd);
        }
    }

    if download_finished {
        maybe_drop_idle_discover_worker();
    }

    if dirty {
        invalidate_hub(hwnd);
        invalidate_gallery();
    }
}

fn handle_gallery_paint(ghwnd: HWND) {
    // SAFETY: Standard BeginPaint/EndPaint pair for `WM_PAINT`.
    let mut ps = PAINTSTRUCT::default();
    unsafe {
        let _ = BeginPaint(ghwnd, &mut ps);
    }

    let taken = APP.with(|cell| {
        let mut guard = cell.borrow_mut();
        let app = guard.as_mut()?;
        let gallery = app.gallery.take()?;
        app.gallery_taken = true;
        Some((
            gallery,
            app.config.lang,
            effective_is_dark(app.config.theme, app.system_is_dark),
            app.discover_gen,
            app.discover_source,
            app.gallery_sort,
            app.gallery_cat,
            app.discover_page,
            app.discover_has_more,
            app.discover_loading,
            app.discover_error,
            app.gallery_status.clone(),
            app.discover_items.clone(),
            app.discover_downloading_id.clone(),
            app.gallery_batch_done,
            app.gallery_batch_total,
            app.workshop_tab,
            app.workshop_cat,
            app.more_sub,
            app.favorites.clone(),
            app.installed_keys.clone(),
            ShaderParams {
                speed: app.config.shader_speed,
                intensity: app.config.shader_intensity,
                hue_deg: app.config.shader_hue,
                mouse_reactive: app.config.shader_mouse,
            },
        ))
    });

    if let Some((
        mut gallery,
        lang,
        is_dark,
        discover_gen,
        source,
        sort,
        cat,
        page,
        has_more,
        loading,
        error,
        status_msg,
        items,
        downloading_id,
        batch_done,
        batch_total,
        tab,
        category,
        more_sub,
        favorites,
        installed,
        shader_params,
    )) = taken
    {
        let snap = GallerySnapshot {
            lang,
            is_dark,
            tab,
            category,
            more_sub,
            source,
            sort,
            cat,
            page,
            has_more,
            loading,
            error,
            status_msg: status_msg.as_deref(),
            items: &items,
            downloading_id: downloading_id.as_deref(),
            batch_done,
            batch_total,
            favorites: &favorites,
            installed: &installed,
            shader_params,
        };
        let end_draw_failed = gallery.render(&snap);
        let thumb_reqs = gallery.drain_thumb_requests();
        restore_gallery_with_pending(gallery);

        if !thumb_reqs.is_empty() {
            APP.with(|cell| {
                if let Some(worker) = cell
                    .borrow()
                    .as_ref()
                    .and_then(|a| a.discover_worker.as_ref())
                {
                    for req in thumb_reqs {
                        worker.send(DiscoverCmd::FetchThumb {
                            gen: discover_gen,
                            item_id: req.item_id,
                            source: req.source,
                            url: req.url,
                            w: req.w,
                            h: req.h,
                            shader_id: req.shader_id,
                            preview_strip_url: req.preview_strip_url,
                            preview_frames: req.preview_frames,
                            custom_feed: req.custom_feed,
                        });
                    }
                }
            });
        }

        let should_retry = APP.with(|cell| {
            let mut guard = cell.borrow_mut();
            let app = guard.as_mut()?;
            if end_draw_failed {
                if !app.gallery_render_retry_done {
                    app.gallery_render_retry_done = true;
                    return Some(true);
                }
            } else {
                app.gallery_render_retry_done = false;
            }
            Some(false)
        });
        if should_retry == Some(true) {
            // SAFETY: Bounded single retry after transient Direct2D `EndDraw` failure.
            unsafe {
                let _ = InvalidateRect(ghwnd, None, false);
            }
        }
    }

    // SAFETY: Matches `BeginPaint` above.
    unsafe {
        let _ = EndPaint(ghwnd, &ps);
    }
}

fn dispatch_gallery_action(control_hwnd: HWND, ghwnd: HWND, action: GalleryAction) {
    match action {
        GalleryAction::None => {}
        GalleryAction::StartWindowDrag => {
            // SAFETY: Initiates standard caption drag on the live Gallery window.
            unsafe {
                let _ = ReleaseCapture();
                let _ = SendMessageW(
                    ghwnd,
                    WM_NCLBUTTONDOWN,
                    WPARAM(HTCAPTION as usize),
                    LPARAM(0),
                );
            }
        }
        GalleryAction::Minimize => {
            // SAFETY: `ghwnd` is the live Gallery window.
            unsafe {
                let _ = ShowWindow(ghwnd, SW_MINIMIZE);
            }
            release_gallery_or_queue();
            trim_working_set();
        }
        GalleryAction::Close => hide_gallery(ghwnd),
        GalleryAction::ToggleTheme => {
            let next = APP.with(|cell| cell.borrow().as_ref().map(|a| a.config.theme.toggle()));
            if let Some(theme) = next {
                update_theme_and_chrome(control_hwnd, theme);
            }
        }
        GalleryAction::ToggleLang => {
            let next = APP.with(|cell| cell.borrow().as_ref().map(|a| a.config.lang.toggle()));
            if let Some(lang) = next {
                update_lang(control_hwnd, lang);
            }
        }
        GalleryAction::SetTab(tab) => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let prev = app.workshop_tab;
                    app.workshop_tab = tab;
                    app.discover_source = match tab {
                        WorkshopTab::Featured => {
                            if matches!(prev, WorkshopTab::Anime | WorkshopTab::Photos) {
                                app.workshop_cat = WorkshopCategory::All;
                            }
                            DiscoverSource::All
                        }
                        WorkshopTab::Video => {
                            if matches!(prev, WorkshopTab::Anime | WorkshopTab::Photos) {
                                app.workshop_cat = WorkshopCategory::All;
                            }
                            DiscoverSource::Video
                        }
                        WorkshopTab::Shaders => {
                            if matches!(prev, WorkshopTab::Anime | WorkshopTab::Photos) {
                                app.workshop_cat = WorkshopCategory::All;
                            }
                            DiscoverSource::Shader
                        }
                        WorkshopTab::Anime => {
                            app.workshop_cat = WorkshopCategory::Anime;
                            DiscoverSource::Video
                        }
                        WorkshopTab::Photos => {
                            app.workshop_cat = WorkshopCategory::Cyberpunk;
                            DiscoverSource::Video
                        }
                        WorkshopTab::Favorites => DiscoverSource::Shader,
                        WorkshopTab::More => app.more_sub.as_source(),
                    };
                    app.discover_items.clear();
                }
            });
            start_discover_search(control_hwnd, true, false);
            sync_gallery_anim_timer(ghwnd);
        }
        GalleryAction::SetCategory(cat) => {
            let changed = APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if app.workshop_cat != cat {
                        app.workshop_cat = cat;
                        return true;
                    }
                }
                false
            });
            if changed {
                start_discover_search(control_hwnd, true, false);
            }
        }
        GalleryAction::SetMoreSub(sub) => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.more_sub = sub;
                    app.discover_source = sub.as_source();
                    app.discover_items.clear();
                }
            });
            start_discover_search(control_hwnd, true, false);
        }
        GalleryAction::ToggleFavorite(idx) => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if let Some(item) = app.discover_items.get(idx) {
                        let k = item_key(item.source, &item.id);
                        if app.favorites.remove(&k) {
                            app.favorite_items_cache.remove(&k);
                        } else {
                            app.favorites.insert(k.clone());
                            app.favorite_items_cache.insert(k, item.clone());
                        }
                        save_favorites(&app.favorites);
                    }
                }
            });
            if APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .is_some_and(|a| a.workshop_tab == WorkshopTab::Favorites)
            }) {
                start_discover_search(control_hwnd, true, false);
            } else {
                invalidate_gallery();
            }
        }
        GalleryAction::UninstallSelected => {
            let idx = with_gallery(|g| g.selected_idx()).flatten();
            if let Some(i) = idx {
                let removed = APP.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let app = guard.as_mut()?;
                    let item = app.discover_items.get(i)?.clone();
                    let path = find_installed_path(&item)?;
                    std::fs::remove_file(&path).ok()?;
                    app.installed_keys.remove(&item_key(item.source, &item.id));
                    app.library.retain(|p| !config::eq_path(p, &path));
                    Config::save_library(&app.library);
                    let s = strings(app.config.lang);
                    app.gallery_status = Some(s.ws_uninstalled_ok.to_string());
                    Some(())
                });
                if removed.is_some() {
                    invalidate_gallery();
                    invalidate_hub(control_hwnd);
                }
            }
        }
        GalleryAction::ImportLocalFile => {
            if let Some(path) = pick_media_file(ghwnd) {
                let ok = apply_wallpaper_path(control_hwnd, path, true);
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        let s = strings(app.config.lang);
                        app.gallery_status = Some(
                            if ok {
                                s.ws_imported_ok
                            } else {
                                s.gal_err_decode
                            }
                            .to_string(),
                        );
                    }
                });
                invalidate_gallery();
                invalidate_hub(control_hwnd);
            }
        }
        GalleryAction::SetShaderParams { params, commit } => {
            let p = params.clamped();
            with_renderer(|r| r.set_shader_params(p));
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.config.shader_speed = p.speed;
                    app.config.shader_intensity = p.intensity;
                    app.config.shader_hue = p.hue_deg;
                    app.config.shader_mouse = p.mouse_reactive;
                    if commit {
                        app.config.save();
                    }
                }
            });
            invalidate_gallery();
        }
        GalleryAction::SetSource(src) => {
            let should_search = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                if app.discover_source != src {
                    app.discover_source = src;
                    app.discover_items.clear();
                    Some(true)
                } else if app.discover_items.is_empty() && !app.discover_loading {
                    Some(true)
                } else {
                    Some(false)
                }
            });
            if should_search == Some(true) {
                start_discover_search(control_hwnd, true, false);
            }
        }
        GalleryAction::SetSort(sort) => {
            let should_search = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                if app.gallery_sort != sort {
                    app.gallery_sort = sort;
                    Some(true)
                } else if app.discover_items.is_empty() && !app.discover_loading {
                    Some(true)
                } else {
                    Some(false)
                }
            });
            if should_search == Some(true) {
                start_discover_search(control_hwnd, true, false);
            }
        }
        GalleryAction::SetCat(cat) => {
            let should_search = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                if app.gallery_cat != cat {
                    app.gallery_cat = cat;
                    Some(true)
                } else if app.discover_items.is_empty() && !app.discover_loading {
                    Some(true)
                } else {
                    Some(false)
                }
            });
            if should_search == Some(true) {
                start_discover_search(control_hwnd, true, false);
            }
        }
        GalleryAction::SetQueryAndSearch(q) => {
            let _ = with_gallery(|g| g.set_query(&q));
            start_discover_search(control_hwnd, true, false);
        }
        GalleryAction::FocusSearch => {
            let _ = with_gallery(|g| g.set_search_focused(true));
            invalidate_gallery();
        }
        GalleryAction::ClearSearch => {
            let _ = with_gallery(|g| g.clear_query());
            start_discover_search(control_hwnd, true, false);
        }
        GalleryAction::Search => {
            start_discover_search(control_hwnd, true, false);
        }
        GalleryAction::Refresh => {
            start_discover_search(control_hwnd, false, false);
        }
        GalleryAction::Page(delta) => {
            let can_turn = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                if app.discover_loading || (delta > 0 && !app.discover_has_more) {
                    return None;
                }
                let next =
                    (app.discover_page as i64 + delta as i64).clamp(1, u32::MAX as i64) as u32;
                if next == app.discover_page {
                    return None;
                }
                app.discover_page = next;
                app.discover_items.clear();
                Some(())
            });
            if can_turn.is_some() {
                start_discover_search(control_hwnd, false, false);
            }
        }
        GalleryAction::LoadMore => {
            let can_more = APP.with(|cell| {
                let mut guard = cell.borrow_mut();
                let app = guard.as_mut()?;
                if app.discover_loading || !app.discover_has_more {
                    return None;
                }
                app.discover_page = app.discover_page.saturating_add(1);
                Some(())
            });
            if can_more.is_some() {
                start_discover_search(control_hwnd, false, true);
            }
        }
        GalleryAction::SelectAll => {
            let count = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|a| a.discover_items.len())
                    .unwrap_or(0)
            });
            let _ = with_gallery(|g| g.select_all(count));
            invalidate_gallery();
        }
        GalleryAction::ClearSelection => {
            let _ = with_gallery(|g| g.clear_selection());
            invalidate_gallery();
        }
        GalleryAction::DownloadSelected => {
            let indices = with_gallery(|g| {
                let mut sel = g.selected_indices();
                if sel.is_empty() {
                    if let Some(one) = g.selected_idx() {
                        sel.push(one);
                    }
                }
                sel
            })
            .unwrap_or_default();
            let items: Vec<DiscoverItem> = APP.with(|cell| {
                let guard = cell.borrow();
                let Some(app) = guard.as_ref() else {
                    return Vec::new();
                };
                indices
                    .into_iter()
                    .filter_map(|i| app.discover_items.get(i).cloned())
                    .collect()
            });
            if items.is_empty() {
                return;
            }
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if app.gallery_batch_queue.is_empty() && app.discover_downloading_id.is_none() {
                        app.gallery_batch_done = 0;
                        app.gallery_batch_total = 0;
                    }
                    let added = items.len();
                    app.gallery_batch_queue.extend(items);
                    app.gallery_batch_total += added;
                    app.gallery_status = None;
                    app.discover_error = None;
                }
            });
            pump_next_batch_download(control_hwnd);
        }
        GalleryAction::SetWallpaperSelected => {
            let idx = with_gallery(|g| {
                g.selected_idx()
                    .or_else(|| g.selected_indices().into_iter().next())
            })
            .flatten();
            if let Some(i) = idx {
                start_single_discover_download(control_hwnd, i, true);
            }
        }
        GalleryAction::SaveSelectedToLib => {
            let idx = with_gallery(|g| {
                g.selected_idx()
                    .or_else(|| g.selected_indices().into_iter().next())
            })
            .flatten();
            if let Some(i) = idx {
                start_single_discover_download(control_hwnd, i, false);
            }
        }
        GalleryAction::OpenDownloadsDir => {
            if let Some(dir) = Config::downloads_dir() {
                let _ = std::fs::create_dir_all(&dir);
                let mut dir_w: Vec<u16> = dir.as_os_str().encode_wide().collect();
                dir_w.push(0);
                // SAFETY: `dir_w` is NUL-terminated UTF-16 and `ghwnd` is the live Gallery window.
                unsafe {
                    let _ = ShellExecuteW(
                        ghwnd,
                        w!("open"),
                        PCWSTR(dir_w.as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOW,
                    );
                }
            }
        }
        GalleryAction::OpenExternalUrl(url) => {
            if matches!(
                url,
                "https://moewalls.com/category/anime/"
                    | "https://motionbgs.com/"
                    | "https://mylivewallpapers.com/"
                    | "https://mixkit.co/free-stock-video/"
            ) {
                let mut wide: Vec<u16> = url.encode_utf16().collect();
                wide.push(0);
                // SAFETY: `url` is strictly validated against the hardcoded HTTPS allowlist,
                // `wide` is NUL-terminated UTF-16, and `ghwnd` is the live Gallery window.
                unsafe {
                    let _ = ShellExecuteW(
                        ghwnd,
                        w!("open"),
                        PCWSTR(wide.as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOW,
                    );
                }
            }
        }
        GalleryAction::SelectItem(_) | GalleryAction::ToggleCheckItem(_) => {
            invalidate_gallery();
            sync_gallery_anim_timer(ghwnd);
        }
        GalleryAction::ApplyItemNow(idx) => {
            start_single_discover_download(control_hwnd, idx, true);
        }
    }
}

fn handle_gallery_keydown(control_hwnd: HWND, ghwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let is_repeat = (lparam.0 & (1 << 30)) != 0;
    let vk = wparam.0 as u16;
    if with_gallery(|g| g.is_search_focused()).unwrap_or(false) {
        if vk == VK_ESCAPE.0 {
            let _ = with_gallery(|g| g.set_search_focused(false));
            invalidate_gallery();
        } else if vk == VK_RETURN.0 && !is_repeat {
            dispatch_gallery_action(control_hwnd, ghwnd, GalleryAction::Search);
        } else if vk == VK_BACK.0 && with_gallery(|g| g.on_search_backspace()).unwrap_or(false) {
            invalidate_gallery();
        }
        return;
    }
    if vk == VK_ESCAPE.0 {
        hide_gallery(ghwnd);
    }
}

unsafe extern "system" fn gallery_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let control_hwnd = control_hwnd_of();
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            handle_gallery_paint(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            // SAFETY: Queries current CTRL modifier state on the UI thread.
            let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            let (action, dirty) = with_gallery(|g| g.on_mouse_down(x, y, ctrl))
                .unwrap_or((GalleryAction::None, false));
            if matches!(action, GalleryAction::SetShaderParams { .. }) {
                let _ = SetCapture(hwnd);
            }
            if dirty {
                invalidate_gallery();
            }
            if action != GalleryAction::None {
                dispatch_gallery_action(control_hwnd, hwnd, action);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(action) = with_gallery(|g| g.on_mouse_up(x, y)).flatten() {
                let _ = ReleaseCapture();
                dispatch_gallery_action(control_hwnd, hwnd, action);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_GALLERY_HOVER {
                if with_gallery(|g| g.advance_anim()).unwrap_or(false) {
                    invalidate_gallery();
                } else {
                    sync_gallery_anim_timer(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let action = with_gallery(|g| g.on_double_click(x, y)).unwrap_or(GalleryAction::None);
            if action != GalleryAction::None {
                dispatch_gallery_action(control_hwnd, hwnd, action);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let need_track = APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if !app.gallery_tracking_mouse {
                        app.gallery_tracking_mouse = true;
                        return true;
                    }
                }
                false
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: `tme` is initialized with the correct struct size and live `hwnd`.
                let _ = TrackMouseEvent(&mut tme);
            }
            let (move_action, dirty) =
                with_gallery(|g| g.on_mouse_move(x, y)).unwrap_or((None, false));
            if let Some(act) = move_action {
                dispatch_gallery_action(control_hwnd, hwnd, act);
            } else if dirty {
                invalidate_gallery();
                sync_gallery_anim_timer(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.gallery_tracking_mouse = false;
                }
            });
            if with_gallery(|g| g.on_mouse_leave()).unwrap_or(false) {
                invalidate_gallery();
            }
            sync_gallery_anim_timer(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = (wparam.0 >> 16) as i16 as i32;
            if with_gallery(|g| g.on_mouse_wheel(delta)).unwrap_or(false) {
                invalidate_gallery();
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            handle_gallery_keydown(control_hwnd, hwnd, wparam, lparam);
            LRESULT(0)
        }
        WM_CHAR => {
            let dirty = with_gallery(|g| g.is_search_focused() && g.on_char(wparam.0 as u16))
                .unwrap_or(false);
            if dirty {
                invalidate_gallery();
            }
            LRESULT(0)
        }
        WM_SIZE => {
            if wparam.0 == SIZE_MINIMIZED as usize {
                release_gallery_or_queue();
                trim_working_set();
            } else {
                resize_gallery_or_queue();
                invalidate_gallery();
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = lparam.0 as *const RECT;
            if !suggested.is_null() {
                // SAFETY: `WM_DPICHANGED` supplies a valid suggested `RECT` in `lparam`.
                let r = *suggested;
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            resize_gallery_or_queue();
            invalidate_gallery();
            LRESULT(0)
        }
        WM_CLOSE => {
            hide_gallery(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.gallery_hwnd = HWND::default();
                    app.gallery_tracking_mouse = false;
                }
            });
            LRESULT(0)
        }
        // SAFETY: Forwards unhandled messages to the default window procedure.
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn render_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: Standard BeginPaint/EndPaint pair for `render_wnd_proc`.
            let hdc = BeginPaint(hwnd, &mut ps);
            with_renderer(|r| r.repaint_hdc(Some(hdc)));
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        // SAFETY: Forwards unhandled messages to the default window procedure.
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn control_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let is_taskbar_created = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|a| a.taskbar_created_msg != 0 && msg == a.taskbar_created_msg)
            .unwrap_or(false)
    });
    if is_taskbar_created {
        reattach_and_resize();
        let tray = APP.with(|cell| cell.borrow().as_ref().map(|a| (a.icon, a.config.lang)));
        if let Some((icon, lang)) = tray {
            add_tray_icon(hwnd, icon, lang, false);
        }
        return LRESULT(0);
    }

    match msg {
        WM_SHOW_PANEL => {
            show_hub(hwnd);
            LRESULT(0)
        }
        WM_DND_DROP_DEFERRED => {
            for batch in drain_pending_dnd_drops() {
                if !batch.is_empty() {
                    apply_dropped_media(hwnd, batch);
                }
            }
            LRESULT(0)
        }
        WM_THUMB_READY => {
            let can_apply = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|app| !app.hub_taken && app.hub.is_some())
                    .unwrap_or(false)
            });
            if !can_apply {
                let has_hub = APP.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|app| app.hub_taken)
                        .unwrap_or(false)
                });
                if has_hub {
                    // Re-entrant dispatch while `hub` is taken; re-post so results are never lost.
                    // SAFETY: `hwnd` is the live Hub window.
                    unsafe {
                        let _ = PostMessageW(hwnd, WM_THUMB_READY, WPARAM(0), LPARAM(0));
                    }
                }
                return LRESULT(0);
            }
            let results = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|app| app.thumb_worker.as_ref())
                    .map(ThumbWorker::drain_results)
                    .unwrap_or_default()
            });
            if !results.is_empty() {
                let dirty = with_hub(|h| {
                    let mut any = false;
                    for d in results {
                        any |= h.apply_decoded_thumb(d);
                    }
                    any
                })
                .unwrap_or(false);
                if dirty {
                    invalidate_hub(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DISCOVER_READY => {
            handle_discover_ready(hwnd);
            LRESULT(0)
        }
        WM_CACHE_READY => {
            let renderer_ready = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|app| app.renderer.is_some())
                    .unwrap_or(false)
            });
            if !renderer_ready {
                // Renderer temporarily taken on this thread; re-post so hot-swap is never dropped.
                // SAFETY: `hwnd` is the live Hub window.
                unsafe {
                    let _ = PostMessageW(hwnd, WM_CACHE_READY, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            let ready = APP.with(|cell| {
                cell.borrow_mut()
                    .as_mut()
                    .and_then(|app| app.transcode_worker.take_ready())
            });
            if let Some((orig, cached)) = ready {
                let swapped =
                    with_renderer(|r| r.swap_to_cached_video(&orig, &cached)).unwrap_or(false);
                if swapped {
                    update_timers(hwnd);
                    invalidate_hub(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_OCCLUSION_CHECK => {
            OcclusionHooks::clear_pending_signal();
            // SAFETY: Valid timer ID and interval on the live Hub window.
            SetTimer(hwnd, TIMER_OCCLUSION_DEBOUNCE, OCCLUSION_DEBOUNCE_MS, None);
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wparam.0 == PBT_APMPOWERSTATUSCHANGE as usize {
                evaluate_auto_pause(hwnd);
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            hide_hub(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            if wparam.0 == SIZE_MINIMIZED as usize {
                release_hub_or_queue();
                maybe_drop_idle_thumb_worker();
                trim_working_set();
            } else {
                resize_hub_or_queue();
                invalidate_hub(hwnd);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = lparam.0 as *const RECT;
            if !suggested.is_null() {
                // SAFETY: `WM_DPICHANGED` supplies a valid suggested `RECT` in `lparam`.
                let r = *suggested;
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            resize_hub_or_queue();
            invalidate_hub(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            handle_hub_paint(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let need_track = APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if !app.tracking_mouse {
                        app.tracking_mouse = true;
                        return true;
                    }
                }
                false
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: `tme` is initialized with the correct struct size and live `hwnd`.
                let _ = TrackMouseEvent(&mut tme);
            }
            let (action, dirty) =
                with_hub(|hub| hub.on_mouse_move(x, y)).unwrap_or((HubAction::None, false));
            if action != HubAction::None {
                if dirty {
                    invalidate_hub(hwnd);
                }
                dispatch_action(hwnd, action);
            } else if dirty {
                invalidate_hub(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.tracking_mouse = false;
                }
            });
            if with_hub(|hub| hub.on_mouse_leave()).unwrap_or(false) {
                invalidate_hub(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let (action, dirty, wants_capture) = with_hub(|hub| {
                let (action, dirty) = hub.on_mouse_down(x, y);
                (action, dirty, hub.wants_capture())
            })
            .unwrap_or((HubAction::None, false, false));
            if wants_capture {
                // SAFETY: Captures mouse input for slider or filmstrip drag on the live window.
                let _ = SetCapture(hwnd);
            }
            if action != HubAction::None {
                if dirty {
                    invalidate_hub(hwnd);
                }
                dispatch_action(hwnd, action);
            } else if dirty {
                invalidate_hub(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (action, slider_done) =
                with_hub(|hub| hub.on_mouse_up()).unwrap_or((HubAction::None, false));
            // SAFETY: Releases any active mouse capture.
            let _ = ReleaseCapture();
            if slider_done {
                save_config_if_slider_dirty();
            }
            if action != HubAction::None {
                dispatch_action(hwnd, action);
            } else if slider_done {
                invalidate_hub(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            let dirty = with_hub(|hub| hub.cancel_drag()).unwrap_or(false);
            save_config_if_slider_dirty();
            if dirty {
                invalidate_hub(hwnd);
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            let paths = collect_media_paths_from_hdrop(hdrop);
            // SAFETY: `WM_DROPFILES` transfers ownership of `hdrop` to this window procedure.
            DragFinish(hdrop);
            if !paths.is_empty() {
                enqueue_dnd_drop(hwnd, paths);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            handle_keydown(hwnd, wparam, lparam);
            LRESULT(0)
        }
        WM_CHAR => {
            let dirty =
                with_hub(|h| h.is_search_focused() && h.on_char(wparam.0 as u16)).unwrap_or(false);
            if dirty {
                invalidate_hub(hwnd);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_FRAME {
                with_renderer(|r| r.tick());
            } else if wparam.0 == TIMER_STATUS {
                evaluate_auto_pause(hwnd);
            } else if wparam.0 == TIMER_OCCLUSION_DEBOUNCE {
                let _ = KillTimer(hwnd, TIMER_OCCLUSION_DEBOUNCE);
                evaluate_auto_pause(hwnd);
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if is_theme_setting_change(lparam) {
                let new_sys_dark = !detect_windows_light_theme();
                let changed_to = APP.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let app = guard.as_mut()?;
                    let old_eff = effective_is_dark(app.config.theme, app.system_is_dark);
                    app.system_is_dark = new_sys_dark;
                    let new_eff = effective_is_dark(app.config.theme, app.system_is_dark);
                    if new_eff != old_eff {
                        Some((new_eff, app.gallery_hwnd))
                    } else {
                        None
                    }
                });
                if let Some((dark, ghwnd)) = changed_to {
                    apply_dwm_chrome(hwnd, dark);
                    if !ghwnd.0.is_null() {
                        apply_dwm_chrome(ghwnd, dark);
                    }
                    invalidate_hub(hwnd);
                    invalidate_gallery();
                }
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            reattach_and_resize();
            invalidate_hub(hwnd);
            LRESULT(0)
        }
        WM_TRAY => {
            let event = lparam.0 as u32;
            if event == WM_LBUTTONUP {
                // SAFETY: `hwnd` is the live Hub window.
                if IsWindowVisible(hwnd).as_bool() {
                    hide_hub(hwnd);
                } else {
                    show_hub(hwnd);
                }
            } else if event == WM_RBUTTONUP {
                show_tray_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 & 0xFFFF {
                IDM_SHOW => show_hub(hwnd),
                IDM_GALLERY => open_gallery(hwnd),
                IDM_OPEN => dispatch_action(hwnd, HubAction::OpenFile),
                IDM_PAUSE => dispatch_action(hwnd, HubAction::TogglePause),
                IDM_MUTE => dispatch_action(hwnd, HubAction::ToggleMute),
                IDM_PRESET_OCEAN => {
                    dispatch_action(hwnd, HubAction::SelectPreset(AmbientPreset::Ocean))
                }
                IDM_PRESET_MIST => {
                    dispatch_action(hwnd, HubAction::SelectPreset(AmbientPreset::Mist))
                }
                IDM_PRESET_EMBER => {
                    dispatch_action(hwnd, HubAction::SelectPreset(AmbientPreset::Ember))
                }
                IDM_PRESET_PINE => {
                    dispatch_action(hwnd, HubAction::SelectPreset(AmbientPreset::Pine))
                }
                IDM_PRESET_SAKURA => {
                    dispatch_action(hwnd, HubAction::SelectPreset(AmbientPreset::Sakura))
                }
                IDM_PRESET_MIDNIGHT => {
                    dispatch_action(hwnd, HubAction::SelectPreset(AmbientPreset::Midnight))
                }
                IDM_THEME => dispatch_action(hwnd, HubAction::ToggleTheme),
                IDM_LANG => dispatch_action(hwnd, HubAction::ToggleLang),
                IDM_REATTACH => dispatch_action(hwnd, HubAction::Reattach),
                IDM_EXIT => dispatch_action(hwnd, HubAction::Quit),
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: Kills timers owned by `hwnd`, destroys owned Gallery window,
            // revokes OLE drop target, and posts quit.
            let _ = KillTimer(hwnd, TIMER_FRAME);
            let _ = KillTimer(hwnd, TIMER_STATUS);
            let _ = KillTimer(hwnd, TIMER_OCCLUSION_DEBOUNCE);
            let ghwnd = APP.with(|cell| {
                cell.borrow_mut()
                    .as_mut()
                    .map(|a| std::mem::take(&mut a.gallery_hwnd))
                    .unwrap_or_default()
            });
            if !ghwnd.0.is_null() {
                let _ = DestroyWindow(ghwnd);
            }
            revoke_hub_drop_target(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        // SAFETY: Forwards unhandled messages to the default window procedure.
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn show_tray_menu(hwnd: HWND) {
    let snapshot = APP.with(|cell| {
        let guard = cell.borrow();
        let app = guard.as_ref()?;
        let renderer = app.renderer.as_ref()?;
        Some((
            app.config.lang,
            effective_is_dark(app.config.theme, app.system_is_dark),
            renderer.mode(),
            renderer.preset(),
            app.user_paused,
            app.config.muted,
        ))
    });
    let Some((lang, is_dark, mode, preset, paused, muted)) = snapshot else {
        return;
    };
    let s = strings(lang);

    // SAFETY: Standard Win32 popup menu creation, population, tracking, and destruction.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let Ok(presets_menu) = CreatePopupMenu() else {
            let _ = DestroyMenu(menu);
            return;
        };

        let append = |m: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
            let wide = HSTRING::from(text);
            let _ = AppendMenuW(m, flags, id, &wide);
        };

        for (p, id, name) in [
            (AmbientPreset::Ocean, IDM_PRESET_OCEAN, s.preset_ocean),
            (AmbientPreset::Mist, IDM_PRESET_MIST, s.preset_mist),
            (AmbientPreset::Ember, IDM_PRESET_EMBER, s.preset_ember),
            (AmbientPreset::Pine, IDM_PRESET_PINE, s.preset_pine),
            (AmbientPreset::Sakura, IDM_PRESET_SAKURA, s.preset_sakura),
            (
                AmbientPreset::Midnight,
                IDM_PRESET_MIDNIGHT,
                s.preset_midnight,
            ),
        ] {
            let ck = if mode == Mode::Ambient && preset == p {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            append(presets_menu, MF_STRING | ck, id, name);
        }

        append(menu, MF_STRING, IDM_SHOW, s.tray_open_hub);
        append(menu, MF_STRING, IDM_GALLERY, s.tray_gallery);
        append(menu, MF_STRING, IDM_OPEN, s.tray_pick_file);
        let presets_label = HSTRING::from(s.tray_presets);
        if AppendMenuW(menu, MF_POPUP, presets_menu.0 as usize, &presets_label).is_err() {
            let _ = DestroyMenu(presets_menu);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        append(
            menu,
            MF_STRING | if paused { MF_CHECKED } else { MF_UNCHECKED },
            IDM_PAUSE,
            s.tray_pause,
        );
        append(
            menu,
            MF_STRING | if muted { MF_CHECKED } else { MF_UNCHECKED },
            IDM_MUTE,
            s.tray_mute,
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append(
            menu,
            MF_STRING,
            IDM_THEME,
            if is_dark {
                s.tray_theme_light
            } else {
                s.tray_theme_dark
            },
        );
        append(menu, MF_STRING, IDM_LANG, s.tray_lang);
        append(menu, MF_STRING, IDM_REATTACH, s.tray_reattach);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append(menu, MF_STRING, IDM_EXIT, s.tray_exit);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

fn pick_media_file(hwnd: HWND) -> Option<PathBuf> {
    let filter: Vec<u16> =
        "Media & Shaders\0*.mp4;*.mkv;*.mov;*.wmv;*.avi;*.webm;*.m4v;*.png;*.jpg;*.jpeg;*.bmp;*.webp;*.gif;*.tif;*.tiff;*.hlsl\0HLSL Shaders\0*.hlsl\0Video Files\0*.mp4;*.mkv;*.mov;*.wmv;*.avi;*.webm;*.m4v\0Image Files\0*.png;*.jpg;*.jpeg;*.bmp;*.webp;*.gif;*.tif;*.tiff\0All Files\0*.*\0\0"
            .encode_utf16()
            .collect();

    let mut buf = vec![0u16; 1024];
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    // SAFETY: `ofn`, `filter`, and `buf` all live for the duration of `GetOpenFileNameW`.
    if unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if end > 0 {
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])));
        }
    }
    None
}

fn add_tray_icon(hwnd: HWND, icon: HICON, lang: Lang, modify: bool) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    let tip: Vec<u16> = strings(lang).tray_tip.encode_utf16().collect();
    let max_chars = nid.szTip.len().saturating_sub(1);
    for (dst, src) in nid.szTip[..max_chars].iter_mut().zip(tip.iter()) {
        *dst = *src;
    }
    nid.szTip[max_chars] = 0;
    // SAFETY: `nid` is properly sized and references the live Hub window and icon.
    unsafe {
        let _ = Shell_NotifyIconW(if modify { NIM_MODIFY } else { NIM_ADD }, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    // SAFETY: `nid` identifies the tray icon previously added for `hwnd`.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}
