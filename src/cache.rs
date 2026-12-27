use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::{Error, Result, HSTRING};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, RPC_E_CHANGED_MODE, WPARAM};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFByteStream, IMFMediaType, IMFSample, IMFSinkWriter, IMFSourceReader,
    MFAudioFormat_AAC, MFAudioFormat_PCM, MFCreateAttributes, MFCreateFile, MFCreateMediaType,
    MFCreateSinkWriterFromURL, MFCreateSourceReaderFromByteStream, MFMediaType_Audio,
    MFMediaType_Video, MFShutdown, MFStartup, MFVideoFormat_H264, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive, MF_ACCESSMODE_READ, MF_FILEFLAGS_NONE,
    MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_STREAMTICK, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_ANY_STREAM, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const MAX_CACHE_FILES: usize = 6;
const MAX_CACHE_BYTES: u64 = 250 * 1024 * 1024;
const TARGET_AVG_BITRATE: u32 = 4_800_000;
const DEFAULT_FRAME_RATE_NUM: u32 = 30;
const DEFAULT_FRAME_RATE_DEN: u32 = 1;
const MAX_PROBE_STREAMS: u32 = 16;

pub fn cache_dir() -> PathBuf {
    crate::config::Config::app_dir().join("cache")
}

fn pack_u32_pair(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}

fn canonical_win_path_and_lower(path: &Path) -> (String, String) {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy();
    let clean = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
    let lower = if clean.is_ascii() {
        clean.to_ascii_lowercase()
    } else {
        clean.to_lowercase()
    };
    (clean, lower)
}

pub(crate) fn cache_hash(
    canonical_lower_path: &str,
    file_len: u64,
    modified_secs: u64,
    max_w: u32,
    max_h: u32,
) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = FNV_OFFSET;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    };

    feed(canonical_lower_path.as_bytes());
    feed(&[0]);
    feed(&file_len.to_le_bytes());
    feed(&modified_secs.to_le_bytes());
    feed(&max_w.to_le_bytes());
    feed(&max_h.to_le_bytes());
    hash
}

fn cache_key_hash(src: &Path, max_w: u32, max_h: u32) -> Option<u64> {
    let meta = fs::metadata(src).ok()?;
    let file_len = meta.len();
    let modified_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (_, lower) = canonical_win_path_and_lower(src);
    Some(cache_hash(&lower, file_len, modified_secs, max_w, max_h))
}

pub fn existing_cached_video(src: &Path, max_w: u32, max_h: u32) -> Option<PathBuf> {
    let hash = cache_key_hash(src, max_w, max_h)?;
    let path = cache_dir().join(format!("{hash:016x}.mp4"));
    if path.is_file() && fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false) {
        Some(path)
    } else {
        None
    }
}

pub fn fit_even_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> Option<(u32, u32)> {
    if src_w == 0 || src_h == 0 || max_w == 0 || max_h == 0 {
        return None;
    }
    if src_w <= max_w && src_h <= max_h {
        return None;
    }
    let scale = (max_w as f64 / src_w as f64).min(max_h as f64 / src_h as f64);
    let out_w = (((src_w as f64 * scale).round() as u32).min(max_w) & !1).max(2);
    let out_h = (((src_h as f64 * scale).round() as u32).min(max_h) & !1).max(2);
    Some((out_w, out_h))
}

struct TranscodeJob {
    src: PathBuf,
    max_w: u32,
    max_h: u32,
    notify_hwnd: usize,
    notify_msg: u32,
    gen: u64,
}

pub struct TranscodeWorker {
    tx: Option<mpsc::Sender<TranscodeJob>>,
    ready: Arc<Mutex<Option<(PathBuf, PathBuf)>>>,
    gen: Arc<AtomicU64>,
    join: Option<JoinHandle<()>>,
}

impl Default for TranscodeWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl TranscodeWorker {
    pub fn new() -> Self {
        Self {
            tx: None,
            ready: Arc::new(Mutex::new(None)),
            gen: Arc::new(AtomicU64::new(0)),
            join: None,
        }
    }

    pub fn request(
        &mut self,
        src: PathBuf,
        max_w: u32,
        max_h: u32,
        notify_hwnd: HWND,
        notify_msg: u32,
    ) {
        let my_gen = self.gen.fetch_add(1, Ordering::AcqRel) + 1;
        if max_w == 0 || max_h == 0 || !src.is_file() {
            return;
        }
        if existing_cached_video(&src, max_w, max_h).is_some() {
            return;
        }
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<TranscodeJob>();
            let ready = Arc::clone(&self.ready);
            let gen = Arc::clone(&self.gen);
            let handle = thread::Builder::new()
                .name("litepaper-transcode".to_string())
                .spawn(move || worker_loop(rx, ready, gen));
            match handle {
                Ok(join) => {
                    self.tx = Some(tx);
                    self.join = Some(join);
                }
                Err(_) => return,
            }
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(TranscodeJob {
                src,
                max_w,
                max_h,
                notify_hwnd: notify_hwnd.0 as usize,
                notify_msg,
                gen: my_gen,
            });
        }
    }

    pub fn take_ready(&self) -> Option<(PathBuf, PathBuf)> {
        self.ready.lock().ok().and_then(|mut slot| slot.take())
    }
}

impl Drop for TranscodeWorker {
    fn drop(&mut self) {
        self.gen.fetch_add(1, Ordering::AcqRel);
        self.tx = None;
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn init() -> Option<Self> {
        // SAFETY: Called once on our dedicated transcode worker thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Some(Self { uninit: true })
        } else if hr == RPC_E_CHANGED_MODE {
            Some(Self { uninit: false })
        } else {
            None
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: Balances the `CoInitializeEx` call that succeeded on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

struct MfGuard;

impl MfGuard {
    fn init() -> Result<Self> {
        // SAFETY: COM is initialized on this thread by `ComGuard`.
        unsafe { MFStartup(MF_VERSION, 0)? };
        Ok(Self)
    }
}

impl Drop for MfGuard {
    fn drop(&mut self) {
        // SAFETY: All MF COM objects are dropped before `MfGuard` leaves scope.
        unsafe {
            let _ = MFShutdown();
        }
    }
}

struct TmpFileGuard(Option<PathBuf>);

impl TmpFileGuard {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TmpFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

fn worker_loop(
    rx: mpsc::Receiver<TranscodeJob>,
    ready: Arc<Mutex<Option<(PathBuf, PathBuf)>>>,
    gen: Arc<AtomicU64>,
) {
    // SAFETY: `GetCurrentThread()` returns the pseudo-handle for this worker thread;
    // lowering priority keeps desktop rendering and UI responsive during transcoding.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }

    let Some(_com) = ComGuard::init() else {
        return;
    };

    while let Ok(job) = rx.recv() {
        if job.gen != gen.load(Ordering::Acquire) {
            continue;
        }
        let Ok(Some(final_path)) = transcode_job(&job, &gen) else {
            continue;
        };
        if job.gen != gen.load(Ordering::Acquire) {
            continue;
        }
        if let Ok(mut slot) = ready.lock() {
            *slot = Some((job.src, final_path));
        }
        if job.notify_hwnd != 0 {
            // SAFETY: Posts a notification message to the app HWND; `PostMessageW` safely
            // fails if the window has already been destroyed.
            unsafe {
                let _ = PostMessageW(
                    HWND(job.notify_hwnd as *mut c_void),
                    job.notify_msg,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

fn transcode_job(job: &TranscodeJob, gen: &AtomicU64) -> Result<Option<PathBuf>> {
    let Some(hash) = cache_key_hash(&job.src, job.max_w, job.max_h) else {
        return Ok(None);
    };
    let dir = cache_dir();
    if fs::create_dir_all(&dir).is_err() {
        return Ok(None);
    }

    let final_path = dir.join(format!("{hash:016x}.mp4"));
    if final_path.is_file()
        && fs::metadata(&final_path)
            .map(|m| m.len() > 0)
            .unwrap_or(false)
    {
        return Ok(Some(final_path));
    }

    let tmp_path = dir.join(format!("{hash:016x}.tmp.mp4"));
    let _ = fs::remove_file(&tmp_path);
    let mut tmp_guard = TmpFileGuard(Some(tmp_path.clone()));

    let (clean_src, _) = canonical_win_path_and_lower(&job.src);

    let ok = {
        let _mf = MfGuard::init()?;
        let hw_res = run_transcode_attempt(&clean_src, &tmp_path, job, gen, true, true);
        match hw_res {
            Ok(Some(true)) => true,
            Ok(None) => return Ok(None),
            Ok(Some(false)) | Err(_) => {
                if job.gen != gen.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let _ = fs::remove_file(&tmp_path);
                let sw_res = run_transcode_attempt(&clean_src, &tmp_path, job, gen, false, true);
                match sw_res {
                    Ok(Some(true)) => true,
                    Ok(None) => return Ok(None),
                    Ok(Some(false)) | Err(_) => {
                        if job.gen != gen.load(Ordering::Acquire) {
                            return Ok(None);
                        }
                        let _ = fs::remove_file(&tmp_path);
                        matches!(
                            run_transcode_attempt(&clean_src, &tmp_path, job, gen, false, false),
                            Ok(Some(true))
                        )
                    }
                }
            }
        }
    };

    if !ok || job.gen != gen.load(Ordering::Acquire) {
        return Ok(None);
    }
    if fs::metadata(&tmp_path)
        .map(|m| m.len() == 0)
        .unwrap_or(true)
    {
        return Ok(None);
    }

    if fs::rename(&tmp_path, &final_path).is_err() {
        let _ = fs::remove_file(&final_path);
        if fs::rename(&tmp_path, &final_path).is_err() {
            return Ok(None);
        }
    }
    tmp_guard.disarm();

    prune_cache(&dir, &final_path);
    crate::media::trim_working_set();
    Ok(Some(final_path))
}

fn find_stream_indices(reader: &IMFSourceReader) -> (Option<u32>, Option<u32>) {
    let mut video_idx = None;
    let mut audio_idx = None;
    for idx in 0..MAX_PROBE_STREAMS {
        // SAFETY: `reader` is a live Media Foundation source reader.
        let Ok(mt) = (unsafe { reader.GetNativeMediaType(idx, 0) }) else {
            break;
        };
        // SAFETY: `mt` is a valid media type returned by `GetNativeMediaType`.
        let Ok(major) = (unsafe { mt.GetGUID(&MF_MT_MAJOR_TYPE) }) else {
            continue;
        };
        if video_idx.is_none() && major == MFMediaType_Video {
            video_idx = Some(idx);
        } else if audio_idx.is_none() && major == MFMediaType_Audio {
            audio_idx = Some(idx);
        }
        if video_idx.is_some() && audio_idx.is_some() {
            break;
        }
    }
    (video_idx, audio_idx)
}

fn configure_reader_video_nv12(
    reader: &IMFSourceReader,
    video_idx: u32,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
) -> Result<(u32, u32)> {
    // SAFETY: `MFStartup` is active via `_mf` in caller.
    let scaled_type: IMFMediaType = unsafe { MFCreateMediaType()? };
    unsafe {
        scaled_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        scaled_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        scaled_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(out_w, out_h))?;
    }
    // Prefer letting IMFSourceReader's video processor scale directly to target NV12 size.
    // SAFETY: `reader` and `scaled_type` are valid COM objects.
    if unsafe { reader.SetCurrentMediaType(video_idx, None, &scaled_type) }.is_ok() {
        return Ok((out_w, out_h));
    }

    // Fallback: decode to native-size NV12 and let IMFSinkWriter scale.
    // SAFETY: `MFStartup` is active via `_mf` in caller.
    let native_type: IMFMediaType = unsafe { MFCreateMediaType()? };
    unsafe {
        native_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        native_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(video_idx, None, &native_type)?;
    }
    Ok((src_w, src_h))
}

fn setup_audio_stream(
    reader: &IMFSourceReader,
    writer: &IMFSinkWriter,
    audio_idx: u32,
) -> Option<u32> {
    // SAFETY: `reader` and `writer` are live COM objects with active MF runtime.
    let native: IMFMediaType = unsafe { reader.GetNativeMediaType(audio_idx, 0) }.ok()?;
    let subtype = unsafe { native.GetGUID(&MF_MT_SUBTYPE) }.ok()?;

    if subtype == MFAudioFormat_AAC {
        let out_idx = unsafe { writer.AddStream(&native) }.ok()?;
        unsafe { writer.SetInputMediaType(out_idx, &native, None) }.ok()?;
        unsafe { reader.SetStreamSelection(audio_idx, true) }.ok()?;
        return Some(out_idx);
    }

    let src_rate = unsafe { native.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) }.unwrap_or(48_000);
    let out_rate = if src_rate == 44_100 { 44_100 } else { 48_000 };
    let channels = unsafe { native.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }
        .unwrap_or(2)
        .clamp(1, 2);
    let bits_per_sample = 16u32;
    let block_align = channels * (bits_per_sample / 8);
    let pcm_bytes_per_sec = out_rate * block_align;

    let pcm_type: IMFMediaType = unsafe { MFCreateMediaType() }.ok()?;
    unsafe {
        pcm_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .ok()?;
        pcm_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).ok()?;
        pcm_type
            .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, out_rate)
            .ok()?;
        pcm_type
            .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)
            .ok()?;
        pcm_type
            .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, bits_per_sample)
            .ok()?;
        pcm_type
            .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block_align)
            .ok()?;
        pcm_type
            .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, pcm_bytes_per_sec)
            .ok()?;
        reader
            .SetCurrentMediaType(audio_idx, None, &pcm_type)
            .ok()?;
    }

    let aac_type: IMFMediaType = unsafe { MFCreateMediaType() }.ok()?;
    unsafe {
        aac_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .ok()?;
        aac_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC).ok()?;
        aac_type
            .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, out_rate)
            .ok()?;
        aac_type
            .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)
            .ok()?;
        aac_type
            .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, bits_per_sample)
            .ok()?;
        aac_type
            .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)
            .ok()?;
    }

    let out_idx = unsafe { writer.AddStream(&aac_type) }.ok()?;
    unsafe { writer.SetInputMediaType(out_idx, &pcm_type, None) }.ok()?;
    unsafe { reader.SetStreamSelection(audio_idx, true) }.ok()?;
    Some(out_idx)
}

/// Returns:
/// - `Ok(Some(true))` when transcode succeeded and produced video frames
/// - `Ok(Some(false))` when transcode ran but produced no frames
/// - `Ok(None)` when cancelled or no downscale is needed
fn run_transcode_attempt(
    clean_src: &str,
    tmp_path: &Path,
    job: &TranscodeJob,
    gen: &AtomicU64,
    use_hw: bool,
    include_audio: bool,
) -> Result<Option<bool>> {
    let wide_src = HSTRING::from(clean_src);
    // SAFETY: MF is active in caller; `wide_src` lives for the call.
    let byte_stream: IMFByteStream = unsafe {
        MFCreateFile(
            MF_ACCESSMODE_READ,
            MF_OPENMODE_FAIL_IF_NOT_EXIST,
            MF_FILEFLAGS_NONE,
            &wide_src,
        )?
    };

    let mut sr_attrs: Option<IMFAttributes> = None;
    // SAFETY: MF is active in caller.
    unsafe { MFCreateAttributes(&mut sr_attrs, 2)? };
    let sr_attrs = sr_attrs.ok_or_else(|| Error::from(E_FAIL))?;
    // SAFETY: `sr_attrs` is a valid attribute store.
    unsafe {
        sr_attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        if use_hw {
            let _ = sr_attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        }
    }

    // SAFETY: `byte_stream` and `sr_attrs` are live COM objects.
    let reader: IMFSourceReader =
        unsafe { MFCreateSourceReaderFromByteStream(&byte_stream, &sr_attrs)? };

    let (Some(video_idx), audio_idx_opt) = find_stream_indices(&reader) else {
        return Ok(Some(false));
    };

    // SAFETY: `reader` is valid and `video_idx` came from `find_stream_indices`.
    let native_video: IMFMediaType = unsafe { reader.GetNativeMediaType(video_idx, 0)? };
    let packed_size = unsafe { native_video.GetUINT64(&MF_MT_FRAME_SIZE)? };
    let src_w = (packed_size >> 32) as u32;
    let src_h = (packed_size & 0xFFFF_FFFF) as u32;

    let Some((out_w, out_h)) = fit_even_dimensions(src_w, src_h, job.max_w, job.max_h) else {
        return Ok(None);
    };

    let frame_rate = unsafe { native_video.GetUINT64(&MF_MT_FRAME_RATE) }
        .ok()
        .filter(|&r| (r >> 32) > 0 && (r & 0xFFFF_FFFF) > 0)
        .unwrap_or_else(|| pack_u32_pair(DEFAULT_FRAME_RATE_NUM, DEFAULT_FRAME_RATE_DEN));

    // Disable all streams first, then re-enable only video (and audio if configured).
    // SAFETY: `reader` is live.
    unsafe {
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(video_idx, true)?;
    }

    let (in_w, in_h) = configure_reader_video_nv12(&reader, video_idx, src_w, src_h, out_w, out_h)?;

    let mut sw_attrs: Option<IMFAttributes> = None;
    // SAFETY: MF is active in caller.
    unsafe { MFCreateAttributes(&mut sw_attrs, 2)? };
    let sw_attrs = sw_attrs.ok_or_else(|| Error::from(E_FAIL))?;
    // SAFETY: `sw_attrs` is a valid attribute store; leave throttling enabled so
    // background transcode stays gentle on peak RAM and GPU headroom.
    unsafe {
        if use_hw {
            let _ = sw_attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        }
    }

    let wide_tmp = HSTRING::from(tmp_path.as_os_str());
    // SAFETY: `wide_tmp` ends in `.mp4` so MF selects the MPEG-4 sink.
    let writer: IMFSinkWriter = unsafe { MFCreateSinkWriterFromURL(&wide_tmp, None, &sw_attrs)? };

    let out_video: IMFMediaType = unsafe { MFCreateMediaType()? };
    unsafe {
        out_video.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        out_video.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        out_video.SetUINT32(&MF_MT_AVG_BITRATE, TARGET_AVG_BITRATE)?;
        out_video.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        out_video.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(out_w, out_h))?;
        out_video.SetUINT64(&MF_MT_FRAME_RATE, frame_rate)?;
        out_video.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
    }
    let out_video_idx = unsafe { writer.AddStream(&out_video)? };

    let in_video: IMFMediaType = unsafe { MFCreateMediaType()? };
    unsafe {
        in_video.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        in_video.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        in_video.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        in_video.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(in_w, in_h))?;
        in_video.SetUINT64(&MF_MT_FRAME_RATE, frame_rate)?;
        in_video.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
        writer.SetInputMediaType(out_video_idx, &in_video, None)?;
    }

    let audio_map = if include_audio {
        if let Some(a_in) = audio_idx_opt {
            if let Some(a_out) = setup_audio_stream(&reader, &writer, a_in) {
                Some((a_in, a_out))
            } else {
                // SAFETY: Ensure audio stream stays deselected when audio setup fails.
                unsafe {
                    let _ = reader.SetStreamSelection(a_in, false);
                }
                return Err(Error::from(E_FAIL));
            }
        } else {
            None
        }
    } else {
        None
    };

    // SAFETY: All configured streams have valid input/output media types.
    unsafe { writer.BeginWriting()? };

    let mut video_eos = false;
    let mut audio_eos = audio_map.is_none();
    let mut saw_video_sample = false;

    loop {
        if job.gen != gen.load(Ordering::Acquire) {
            return Ok(None);
        }

        let mut stream_idx = 0u32;
        let mut flags = 0u32;
        let mut timestamp = 0i64;
        let mut sample: Option<IMFSample> = None;

        // SAFETY: `reader` is live; output pointers are valid local stack variables.
        unsafe {
            reader.ReadSample(
                MF_SOURCE_READER_ANY_STREAM.0 as u32,
                0,
                Some(&mut stream_idx),
                Some(&mut flags),
                Some(&mut timestamp),
                Some(&mut sample),
            )?;
        }

        let target_idx = if stream_idx == video_idx {
            Some(out_video_idx)
        } else if let Some((a_in, a_out)) = audio_map {
            if stream_idx == a_in {
                Some(a_out)
            } else {
                None
            }
        } else {
            None
        };

        if (flags & MF_SOURCE_READERF_STREAMTICK.0 as u32) != 0 {
            if let Some(t_idx) = target_idx {
                // SAFETY: `writer` is in writing state with valid `t_idx`.
                unsafe {
                    let _ = writer.SendStreamTick(t_idx, timestamp);
                }
            }
        }

        if let Some(s) = sample {
            if let Some(t_idx) = target_idx {
                if t_idx == out_video_idx {
                    saw_video_sample = true;
                }
                // SAFETY: `writer` is in writing state with valid `t_idx` and `s`.
                unsafe { writer.WriteSample(t_idx, &s)? };
            }
        }

        if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            if stream_idx == video_idx {
                video_eos = true;
            } else if let Some((a_in, _)) = audio_map {
                if stream_idx == a_in {
                    audio_eos = true;
                }
            }
            if video_eos && audio_eos {
                break;
            }
        }
    }

    if job.gen != gen.load(Ordering::Acquire) {
        return Ok(None);
    }
    if !saw_video_sample {
        return Ok(Some(false));
    }

    // SAFETY: `writer` has written at least one video sample and is ready to finalize.
    unsafe { writer.Finalize()? };
    drop(writer);
    drop(reader);
    drop(byte_stream);

    Ok(Some(true))
}

fn prune_cache(dir: &Path, keep_path: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".tmp.mp4") {
            if let Ok(meta) = entry.metadata() {
                let age = SystemTime::now()
                    .duration_since(meta.modified().unwrap_or(UNIX_EPOCH))
                    .unwrap_or_default();
                if meta.is_file() && age.as_secs() > 600 {
                    let _ = fs::remove_file(&path);
                }
            }
            continue;
        }
        if !lower.ends_with(".mp4") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        files.push((path, meta.len(), modified));
    }

    files.sort_by_key(|(_, _, modified)| *modified);

    let mut count = files.len();
    let mut total_bytes: u64 = files.iter().map(|(_, len, _)| *len).sum();

    for (path, len, _) in files {
        if count <= MAX_CACHE_FILES && total_bytes <= MAX_CACHE_BYTES {
            break;
        }
        if crate::config::eq_path(&path, keep_path) {
            continue;
        }
        if fs::remove_file(&path).is_ok() {
            count = count.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_even_dimensions_never_upscales_or_accepts_zero() {
        assert_eq!(fit_even_dimensions(0, 1080, 1920, 1080), None);
        assert_eq!(fit_even_dimensions(1920, 0, 1920, 1080), None);
        assert_eq!(fit_even_dimensions(1920, 1080, 0, 1080), None);
        assert_eq!(fit_even_dimensions(1920, 1080, 1920, 0), None);

        assert_eq!(fit_even_dimensions(1920, 1080, 1920, 1080), None);
        assert_eq!(fit_even_dimensions(1280, 720, 1920, 1080), None);
    }

    #[test]
    fn fit_even_dimensions_scales_4k_and_odd_aspect_ratios() {
        assert_eq!(
            fit_even_dimensions(3840, 2160, 1920, 1080),
            Some((1920, 1080))
        );
        assert_eq!(
            fit_even_dimensions(5120, 1440, 1920, 1080),
            Some((1920, 540))
        );

        let (w, h) = fit_even_dimensions(3841, 2161, 1920, 1080).unwrap_or((0, 0));
        assert!(w >= 2 && h >= 2);
        assert!(w <= 1920 && h <= 1080);
        assert_eq!(w % 2, 0);
        assert_eq!(h % 2, 0);

        let (pw, ph) = fit_even_dimensions(2160, 3840, 1920, 1080).unwrap_or((0, 0));
        assert!(pw >= 2 && ph >= 2);
        assert!(pw <= 1920 && ph <= 1080);
        assert_eq!(pw % 2, 0);
        assert_eq!(ph % 2, 0);
    }

    #[test]
    fn cache_hash_is_stable_and_sensitive_to_all_inputs() {
        let h1 = cache_hash(
            r"c:\wallpapers\ocean.mp4",
            42_000_000,
            1_700_000_000,
            1920,
            1080,
        );
        let h2 = cache_hash(
            r"c:\wallpapers\ocean.mp4",
            42_000_000,
            1_700_000_000,
            1920,
            1080,
        );
        assert_eq!(h1, h2);

        assert_ne!(
            h1,
            cache_hash(
                r"c:\wallpapers\ocean2.mp4",
                42_000_000,
                1_700_000_000,
                1920,
                1080
            )
        );
        assert_ne!(
            h1,
            cache_hash(
                r"c:\wallpapers\ocean.mp4",
                42_000_001,
                1_700_000_000,
                1920,
                1080
            )
        );
        assert_ne!(
            h1,
            cache_hash(
                r"c:\wallpapers\ocean.mp4",
                42_000_000,
                1_700_000_001,
                1920,
                1080
            )
        );
        assert_ne!(
            h1,
            cache_hash(
                r"c:\wallpapers\ocean.mp4",
                42_000_000,
                1_700_000_000,
                2560,
                1080
            )
        );
        assert_ne!(
            h1,
            cache_hash(
                r"c:\wallpapers\ocean.mp4",
                42_000_000,
                1_700_000_000,
                1920,
                1440
            )
        );
    }
}
