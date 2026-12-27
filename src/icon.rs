use windows::core::PCWSTR;
use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, LoadImageW, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, SM_CXICON,
};

/// Resource ID matching `1 ICON "litepaper.ico"` in `assets/litepaper.rc`.
const APP_ICON_RESOURCE_ID: usize = 1;

/// Loads the embedded obsidian shield + 8-spoke starburst icon from the executable
/// resource table (used for Hub, Gallery, Alt-Tab, taskbar, and system tray).
pub fn create_app_icon() -> HICON {
    // SAFETY: `GetModuleHandleW(None)` returns the current executable module; `LoadImageW`
    // loads the embedded PE icon resource ID 1 at the system standard icon size.
    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return HICON::default();
        };
        let size = GetSystemMetrics(SM_CXICON).max(32);
        let Ok(handle) = LoadImageW(
            HINSTANCE(hmod.0),
            PCWSTR(APP_ICON_RESOURCE_ID as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        ) else {
            return HICON::default();
        };
        HICON(handle.0)
    }
}
