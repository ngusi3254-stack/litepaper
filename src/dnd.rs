use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use windows::core::{implement, Result};
use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, CF_HDROP,
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

use crate::config::eq_path;
use crate::media::is_supported_media_path;

/// Cap 1-level directory scans so dropping a massive folder (e.g. `C:\Windows\System32`)
/// never stalls Windows Explorer during `DragEnter`.
const MAX_DIR_ENTRIES: usize = 256;

#[implement(IDropTarget)]
struct HubDropTarget {
    hwnd: HWND,
    cached_effect: Cell<DROPEFFECT>,
}

impl HubDropTarget {
    fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            cached_effect: Cell::new(DROPEFFECT_NONE),
        }
    }
}

impl IDropTarget_Impl for HubDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let valid = pdataobj.map(extract_media_paths).unwrap_or_default();
        let has_valid = !valid.is_empty();
        let effect = if has_valid {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        self.cached_effect.set(effect);
        write_drop_effect(pdweffect, effect);
        crate::on_dnd_hover(self.hwnd, true, valid.len(), has_valid);
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        // Zero COM/FS I/O on DragOver: reuse the effect cached in DragEnter.
        write_drop_effect(pdweffect, self.cached_effect.get());
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.cached_effect.set(DROPEFFECT_NONE);
        crate::on_dnd_hover(self.hwnd, false, 0, false);
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let valid = pdataobj.map(extract_media_paths).unwrap_or_default();
        let effect = if !valid.is_empty() {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        self.cached_effect.set(DROPEFFECT_NONE);
        crate::on_dnd_hover(self.hwnd, false, 0, false);
        write_drop_effect(pdweffect, effect);
        if !valid.is_empty() {
            crate::enqueue_dnd_drop(self.hwnd, valid);
        }
        Ok(())
    }
}

/// Registers an OLE `IDropTarget` for `hwnd`. Returns `true` on success.
pub fn register_hub_drop_target(hwnd: HWND) -> bool {
    let target: IDropTarget = HubDropTarget::new(hwnd).into();
    // SAFETY: `hwnd` is a live window owned by the calling STA thread and `target`
    // is a freshly created COM object implementing `IDropTarget`.
    unsafe { RegisterDragDrop(hwnd, &target) }.is_ok()
}

/// Revokes any previously registered OLE `IDropTarget` for `hwnd`.
pub fn revoke_hub_drop_target(hwnd: HWND) {
    // SAFETY: `RevokeDragDrop` safely returns an error HRESULT if `hwnd` has no
    // registered drop target or was already revoked.
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}

/// Collects supported media file paths from an `HDROP` handle.
/// Directories are scanned one level deep (capped at `MAX_DIR_ENTRIES` entries per folder)
/// and sorted by lowercase filename.
pub fn collect_media_paths_from_hdrop(hdrop: HDROP) -> Vec<PathBuf> {
    if hdrop.0.is_null() {
        return Vec::new();
    }
    // SAFETY: Caller supplies a non-null `HDROP` from `WM_DROPFILES` or `CF_HDROP` `STGMEDIUM`.
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    let mut out = Vec::new();

    for i in 0..count {
        let Some(path) = query_drop_path(hdrop, i) else {
            continue;
        };
        if path.is_dir() {
            collect_dir_media(&path, &mut out);
        } else if path.is_file() && is_supported_media_path(&path) {
            push_unique_path(&mut out, path);
        }
    }

    out
}

fn query_drop_path(hdrop: HDROP, index: u32) -> Option<PathBuf> {
    // SAFETY: Passing `None` returns the character count excluding the NUL terminator.
    let len = unsafe { DragQueryFileW(hdrop, index, None) };
    if len == 0 {
        return None;
    }
    let cap = (len as usize).checked_add(1)?;
    let mut buf = vec![0u16; cap];
    // SAFETY: `buf` has space for `len + 1` UTF-16 code units, including the trailing NUL.
    let got = unsafe { DragQueryFileW(hdrop, index, Some(&mut buf)) };
    if got == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(
        &buf[..got as usize],
    )))
}

fn collect_dir_media(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .take(MAX_DIR_ENTRIES)
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|child| child.is_file() && is_supported_media_path(child))
        .collect();

    children.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    });

    for child in children {
        push_unique_path(out, child);
    }
}

fn push_unique_path(out: &mut Vec<PathBuf>, path: PathBuf) {
    if !out.iter().any(|existing| eq_path(existing, &path)) {
        out.push(path);
    }
}

fn extract_media_paths(data_obj: &IDataObject) -> Vec<PathBuf> {
    let fmt = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };

    // SAFETY: `fmt` is initialized for `CF_HDROP` over `TYMED_HGLOBAL`.
    let Ok(mut medium) = (unsafe { data_obj.GetData(&fmt) }) else {
        return Vec::new();
    };

    let paths = if medium.tymed == (TYMED_HGLOBAL.0 as u32) {
        // SAFETY: `tymed` confirms the active union variant is `hGlobal`.
        // We never call `DragFinish` on an `IDataObject`-owned `STGMEDIUM`;
        // `ReleaseStgMedium` below frees it per OLE contract.
        let hglobal = unsafe { medium.u.hGlobal };
        if !hglobal.0.is_null() {
            collect_media_paths_from_hdrop(HDROP(hglobal.0))
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    // SAFETY: `medium` was returned by `IDataObject::GetData` and must always be released.
    unsafe {
        ReleaseStgMedium(&mut medium);
    }
    paths
}

fn write_drop_effect(pdweffect: *mut DROPEFFECT, effect: DROPEFFECT) {
    if !pdweffect.is_null() {
        // SAFETY: Caller passed a non-null `pdweffect` out-pointer per `IDropTarget` contract.
        unsafe {
            *pdweffect = effect;
        }
    }
}
