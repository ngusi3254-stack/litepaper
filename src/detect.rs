use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowLongW,
    GetWindowRect, IsIconic, IsWindowVisible, PostMessageW, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, GWL_EXSTYLE, GWL_STYLE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_EX_TOOLWINDOW, WS_MAXIMIZE,
};

static HOOK_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_MSG: AtomicU32 = AtomicU32::new(0);
static HOOK_PENDING: AtomicBool = AtomicBool::new(false);

/// Out-of-context WinEvent hooks for zero-polling foreground/occlusion notifications.
pub struct OcclusionHooks {
    hooks: Vec<HWINEVENTHOOK>,
}

impl OcclusionHooks {
    /// Installs foreground, minimize-end, and window location-change hooks that post
    /// `notify_msg` to `notify_hwnd` coalesced via `HOOK_PENDING`.
    pub fn install(notify_hwnd: HWND, notify_msg: u32) -> Option<Self> {
        HOOK_HWND.store(notify_hwnd.0 as isize, Ordering::Release);
        HOOK_MSG.store(notify_msg, Ordering::Release);
        HOOK_PENDING.store(false, Ordering::Release);

        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let events = [
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_MINIMIZEEND,
            EVENT_OBJECT_LOCATIONCHANGE,
        ];
        let mut hooks = Vec::with_capacity(events.len());
        for ev in events {
            // SAFETY: Out-of-context hook (`hmod = NULL`) running on the installing UI thread's
            // message pump with a valid `extern "system"` callback.
            let h = unsafe {
                SetWinEventHook(
                    ev,
                    ev,
                    HMODULE::default(),
                    Some(win_event_proc),
                    0,
                    0,
                    flags,
                )
            };
            if !h.is_invalid() {
                hooks.push(h);
            }
        }

        if hooks.is_empty() {
            HOOK_HWND.store(0, Ordering::Release);
            HOOK_MSG.store(0, Ordering::Release);
            HOOK_PENDING.store(false, Ordering::Release);
            return None;
        }
        Some(Self { hooks })
    }

    /// Clears the coalescing flag after the UI thread consumes `notify_msg`.
    pub fn clear_pending_signal() {
        HOOK_PENDING.store(false, Ordering::Release);
    }
}

impl Drop for OcclusionHooks {
    fn drop(&mut self) {
        for hook in self.hooks.drain(..) {
            if !hook.is_invalid() {
                // SAFETY: Each handle was returned by `SetWinEventHook` and is unhooked once.
                unsafe {
                    let _ = UnhookWinEvent(hook);
                }
            }
        }
        HOOK_HWND.store(0, Ordering::Release);
        HOOK_MSG.store(0, Ordering::Release);
        HOOK_PENDING.store(false, Ordering::Release);
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Ignore child controls and text cursors (`OBJID_WINDOW == 0`, `CHILDID_SELF == 0`).
    if event == EVENT_OBJECT_LOCATIONCHANGE && (id_object != 0 || id_child != 0) {
        return;
    }
    if HOOK_PENDING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let raw = HOOK_HWND.load(Ordering::Acquire);
        let msg = HOOK_MSG.load(Ordering::Acquire);
        if raw != 0 && msg != 0 {
            let posted = PostMessageW(HWND(raw as *mut _), msg, WPARAM(0), LPARAM(0)).is_ok();
            if !posted {
                HOOK_PENDING.store(false, Ordering::Release);
            }
        } else {
            HOOK_PENDING.store(false, Ordering::Release);
        }
    }
}

/// Returns true when running on battery power (ACLineStatus == 0).
pub fn is_on_battery() -> bool {
    let mut sps = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut sps) }.is_ok() {
        sps.ACLineStatus == 0
    } else {
        false
    }
}

/// Returns true when a fullscreen or maximized app covers the target monitor.
pub fn is_occluded_by_foreground(target_rect: RECT) -> bool {
    unsafe {
        if let Ok(state) = SHQueryUserNotificationState() {
            if state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE {
                return true;
            }
        }

        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        if fg == GetDesktopWindow() || fg == GetShellWindow() {
            return false;
        }
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }

        let ex_style = GetWindowLongW(fg, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return false;
        }
        if is_shell_class(fg) {
            return false;
        }

        let mut fg_rect = RECT::default();
        if GetWindowRect(fg, &mut fg_rect).is_err() {
            return false;
        }

        let covers_target = fg_rect.left <= target_rect.left + 2
            && fg_rect.top <= target_rect.top + 2
            && fg_rect.right >= target_rect.right - 2
            && fg_rect.bottom >= target_rect.bottom - 2;
        if covers_target {
            return true;
        }

        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        if (style & WS_MAXIMIZE.0) != 0 {
            let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
                return intersects(info.rcMonitor, target_rect);
            }
        }
        false
    }
}

fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn is_shell_class(hwnd: HWND) -> bool {
    const SHELL_CLASSES: &[&str] = &[
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "Windows.UI.Core.CoreWindow",
    ];

    let mut buf = [0u16; 64];
    // SAFETY: `buf` is valid writable storage for 64 UTF-16 code units.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    let slice = &buf[..len as usize];
    SHELL_CLASSES.iter().any(|&cls| {
        slice.len() == cls.len() && slice.iter().zip(cls.bytes()).all(|(&w, b)| w == b as u16)
    })
}
