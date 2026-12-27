use windows::core::w;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, ScreenToClient, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    SendMessageTimeoutW, SetLayeredWindowAttributes, SetParent, SetWindowLongW, SetWindowPos,
    GWL_EXSTYLE, GWL_STYLE, HWND_BOTTOM, HWND_TOP, LWA_ALPHA, SMTO_NORMAL, SM_CXSCREEN,
    SM_CYSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, WS_CHILD, WS_EX_LAYERED,
    WS_EX_NOREDIRECTIONBITMAP, WS_POPUP,
};

const MONITORINFOF_PRIMARY: u32 = 1;
const WM_SPAWN_WORKER: u32 = 0x052C;

#[derive(Clone, Copy, Debug)]
struct MonitorInfo {
    rect: RECT,
    primary: bool,
}

fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut list: Vec<MonitorInfo> = Vec::new();
    // SAFETY: `list` outlives the synchronous `EnumDisplayMonitors` call on this thread.
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(monitor_enum_proc),
            LPARAM(&mut list as *mut Vec<MonitorInfo> as isize),
        );
    }
    if list.is_empty() {
        // SAFETY: Querying primary display metrics has no preconditions.
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        list.push(MonitorInfo {
            rect: RECT {
                left: 0,
                top: 0,
                right: w.max(1),
                bottom: h.max(1),
            },
            primary: true,
        });
    }
    list
}

unsafe extern "system" fn monitor_enum_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _lprect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut info).as_bool() {
        list.push(MonitorInfo {
            rect: info.rcMonitor,
            primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
        });
    }
    BOOL(1)
}

/// Returns the target monitor rectangle and total monitor count from a single enumeration.
pub fn target_monitor_rect_and_count(
    monitor_index: Option<usize>,
    span_all: bool,
) -> (RECT, usize) {
    let monitors = enumerate_monitors();
    let count = monitors.len().max(1);
    if span_all {
        let mut union = monitors[0].rect;
        for m in &monitors[1..] {
            union.left = union.left.min(m.rect.left);
            union.top = union.top.min(m.rect.top);
            union.right = union.right.max(m.rect.right);
            union.bottom = union.bottom.max(m.rect.bottom);
        }
        return (union, count);
    }
    if let Some(idx) = monitor_index {
        if let Some(m) = monitors.get(idx) {
            return (m.rect, count);
        }
    }
    let rect = monitors
        .iter()
        .find(|m| m.primary)
        .unwrap_or(&monitors[0])
        .rect;
    (rect, count)
}

/// Attaches `wallpaper_hwnd` behind the desktop icons (`SHELLDLL_DefView`) on both:
/// - Windows 11 24H2 / 25H2 ("raised desktop" where `Progman` owns both `SHELLDLL_DefView`
///   and the backing `WorkerW` as direct children, using `WS_EX_NOREDIRECTIONBITMAP`)
/// - Windows 10 and Windows 11 <= 23H2 (classic top-level sibling `WorkerW`)
pub fn attach_behind_desktop_icons(wallpaper_hwnd: HWND, rect: RECT) -> bool {
    // SAFETY: Standard Shell desktop window discovery and parenting on Windows.
    let progman = unsafe { FindWindowW(w!("Progman"), None).unwrap_or_default() };
    if progman.0.is_null() {
        return false;
    }

    // Ask Progman to spawn the backing WorkerW if not already present.
    let mut msg_res: usize = 0;
    // SAFETY: `progman` is a valid top-level window handle; timeout prevents hangs.
    unsafe {
        let _ = SendMessageTimeoutW(
            progman,
            WM_SPAWN_WORKER,
            WPARAM(0x0D),
            LPARAM(0x01),
            SMTO_NORMAL,
            1000,
            Some(&mut msg_res),
        );
    }

    // SAFETY: Reading extended window style on valid `progman` handle.
    let progman_ex = unsafe { GetWindowLongW(progman, GWL_EXSTYLE) as u32 };
    let is_raised = (progman_ex & WS_EX_NOREDIRECTIONBITMAP.0) != 0;

    // Path A: Windows 11 24H2 / 25H2 raised desktop (child of Progman behind SHELLDLL_DefView).
    if is_raised {
        // SAFETY: Looking up direct child `SHELLDLL_DefView` under `progman`.
        let def_view =
            unsafe { FindWindowExW(progman, HWND::default(), w!("SHELLDLL_DefView"), None) }
                .unwrap_or_default();
        if attach_as_child(wallpaper_hwnd, progman, def_view, rect, true) {
            return true;
        }
    }

    // Path B: Classic Windows 10 / 11 <= 23H2 sibling WorkerW behind SHELLDLL_DefView host.
    let sibling_workerw = find_classic_workerw();
    if !sibling_workerw.0.is_null()
        && attach_as_child(wallpaper_hwnd, sibling_workerw, HWND_TOP, rect, false)
    {
        return true;
    }

    // Fallback: Direct child of Progman at bottom of Z-order.
    attach_as_child(wallpaper_hwnd, progman, HWND_BOTTOM, rect, is_raised)
}

fn attach_as_child(
    hwnd: HWND,
    parent: HWND,
    insert_after: HWND,
    screen_rect: RECT,
    layered_alpha: bool,
) -> bool {
    if hwnd.0.is_null() || parent.0.is_null() {
        return false;
    }
    // SAFETY: Validating/saving window styles before changing parent.
    let orig_style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
    let orig_ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };

    let mut new_style = (orig_style as u32) & !WS_POPUP.0;
    new_style |= WS_CHILD.0;
    let mut new_ex = orig_ex as u32;
    if layered_alpha {
        new_ex |= WS_EX_LAYERED.0;
    }

    // SAFETY: Converting window style before parenting; restored below if `SetParent` fails.
    unsafe {
        let _ = SetWindowLongW(hwnd, GWL_STYLE, new_style as i32);
        let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);
        if SetParent(hwnd, parent).is_err() {
            let _ = SetWindowLongW(hwnd, GWL_STYLE, orig_style);
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, orig_ex);
            return false;
        }
        // On Windows 11 24H2/25H2 raised desktop, child layered windows must set explicit
        // LWA_ALPHA = 255 *after* SetParent or they remain invisible.
        if layered_alpha {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }

        let (x, y, w, h) = to_parent_client_rect(parent, screen_rect);
        let z_after = if insert_after.0.is_null() {
            HWND_BOTTOM
        } else {
            insert_after
        };
        let _ = SetWindowPos(hwnd, z_after, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    true
}

fn to_parent_client_rect(parent: HWND, screen_rect: RECT) -> (i32, i32, i32, i32) {
    let w = (screen_rect.right - screen_rect.left).max(1);
    let h = (screen_rect.bottom - screen_rect.top).max(1);
    let mut pt = POINT {
        x: screen_rect.left,
        y: screen_rect.top,
    };
    // SAFETY: Valid `parent` handle and local `POINT`.
    if unsafe { ScreenToClient(parent, &mut pt) }.as_bool() {
        return (pt.x, pt.y, w, h);
    }
    let mut pr = RECT::default();
    // SAFETY: Valid `parent` handle and local `RECT`.
    if unsafe { GetWindowRect(parent, &mut pr) }.is_ok() {
        return (screen_rect.left - pr.left, screen_rect.top - pr.top, w, h);
    }
    (screen_rect.left, screen_rect.top, w, h)
}

fn find_classic_workerw() -> HWND {
    let mut found = HWND::default();
    // SAFETY: `found` lives on stack across synchronous `EnumWindows`.
    unsafe {
        let _ = EnumWindows(
            Some(workerw_enum_proc),
            LPARAM(&mut found as *mut HWND as isize),
        );
    }
    found
}

unsafe extern "system" fn workerw_enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let shell_view =
        FindWindowExW(hwnd, HWND::default(), w!("SHELLDLL_DefView"), None).unwrap_or_default();
    if !shell_view.0.is_null() {
        let worker = FindWindowExW(HWND::default(), hwnd, w!("WorkerW"), None).unwrap_or_default();
        if !worker.0.is_null() {
            let out = &mut *(lparam.0 as *mut HWND);
            *out = worker;
            return BOOL(0);
        }
    }
    BOOL(1)
}
