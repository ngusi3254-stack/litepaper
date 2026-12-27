use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::media::{is_video_path, load_media_thumb_bgra, trim_working_set};

#[derive(Clone, Debug)]
pub struct ThumbReq {
    pub path: PathBuf,
    pub w: u32,
    pub h: u32,
    pub for_hero: bool,
}

pub struct ThumbDecoded {
    pub path: PathBuf,
    pub w: u32,
    pub h: u32,
    pub pixels: Option<Vec<u8>>,
    pub for_hero: bool,
}

struct ComGuard {
    active: bool,
}

impl ComGuard {
    fn init() -> Self {
        // SAFETY: Called once on the background worker thread before any WIC/MF call.
        let active = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        Self { active }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.active {
            // SAFETY: Balances the successful `CoInitializeEx` on this exact worker thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub struct ThumbWorker {
    tx: Option<Sender<ThumbReq>>,
    results: Arc<Mutex<Vec<ThumbDecoded>>>,
    handle: Option<JoinHandle<()>>,
}

impl ThumbWorker {
    pub fn new(notify_hwnd: HWND, notify_msg: u32) -> Self {
        let hwnd_raw = notify_hwnd.0 as isize;
        let (tx, rx) = mpsc::channel::<ThumbReq>();
        let results = Arc::new(Mutex::new(Vec::new()));
        let results_bg = Arc::clone(&results);

        let handle = thread::Builder::new()
            .name("litepaper-thumbs".into())
            .spawn(move || {
                let _com = ComGuard::init();
                let mut did_video = false;

                while let Ok(first) = rx.recv() {
                    let mut next = Some(first);
                    while let Some(req) = next {
                        if is_video_path(&req.path) {
                            did_video = true;
                        }
                        let pixels = load_media_thumb_bgra(&req.path, req.w, req.h);
                        let decoded = ThumbDecoded {
                            path: req.path,
                            w: req.w,
                            h: req.h,
                            pixels,
                            for_hero: req.for_hero,
                        };
                        let mut guard = match results_bg.lock() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        guard.push(decoded);
                        drop(guard);

                        if hwnd_raw != 0 {
                            // SAFETY: `hwnd_raw` is the UI window handle captured on creation;
                            // `PostMessageW` safely fails if the window has been destroyed.
                            unsafe {
                                let _ = PostMessageW(
                                    HWND(hwnd_raw as *mut std::ffi::c_void),
                                    notify_msg,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                        next = rx.try_recv().ok();
                    }

                    if did_video {
                        trim_working_set();
                        did_video = false;
                    }
                }
            })
            .ok();

        let tx = handle.as_ref().map(|_| tx);
        Self {
            tx,
            results,
            handle,
        }
    }

    pub fn enqueue(&self, reqs: Vec<ThumbReq>) {
        let Some(tx) = &self.tx else {
            return;
        };
        for req in reqs {
            if tx.send(req).is_err() {
                break;
            }
        }
    }

    pub fn drain_results(&self) -> Vec<ThumbDecoded> {
        let mut guard = match self.results.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        std::mem::take(&mut *guard)
    }
}

impl Drop for ThumbWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn worker_handles_missing_file_and_shuts_down_cleanly() {
        let worker = ThumbWorker::new(HWND(std::ptr::null_mut()), 0x8000);
        worker.enqueue(vec![ThumbReq {
            path: PathBuf::from(r"Z:\definitely_missing_litepaper_test_file.png"),
            w: 64,
            h: 36,
            for_hero: false,
        }]);

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut got = Vec::new();
        while Instant::now() < deadline {
            got.extend(worker.drain_results());
            if !got.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }

        assert_eq!(got.len(), 1);
        assert_eq!(got[0].w, 64);
        assert_eq!(got[0].h, 36);
        assert!(!got[0].for_hero);
        assert!(got[0].pixels.is_none());
        drop(worker);
    }
}
