use std::mem::ManuallyDrop;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{Error, Interface, Result, GUID, PROPVARIANT};
use windows::Win32::Foundation::{BOOL, E_FAIL, HWND, RECT};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Multithread, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice,
    ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_VIDEO_COLOR,
    D3D11_VIDEO_COLOR_0, D3D11_VIDEO_COLOR_RGBA, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_PLAYBACK_NORMAL, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_RATIONAL};
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain1, DXGI_PRESENT, DXGI_SWAP_CHAIN_FLAG};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaType, IMFSample, IMFSourceReader,
    MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateMediaType,
    MFCreateSourceReaderFromByteStream, MFMediaType_Video, MFVideoFormat_NV12, MF_LOW_LATENCY,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_D3D_MANAGER,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};

use crate::config::FitMode;
use crate::media::{
    create_d3d11_device, create_swap_chain, open_video_byte_stream, write_debug_log, MfGuard,
};

const MAX_READ_SKIP_SAMPLES: usize = 8;
const HNS_PER_SEC: f64 = 10_000_000.0;

/// Ultra-lean muted video player backed by hardware `IMFSourceReader` (NV12) +
/// `ID3D11VideoProcessorBlt` directly into the DXGI swap chain back buffer.
/// Bypasses `IMFMediaEngine`'s internal topology/clock/audio graph (~50–90 MB savings).
pub struct SourceReaderVideo {
    reader: IMFSourceReader,
    vp: ID3D11VideoProcessor,
    vp_enum: ID3D11VideoProcessorEnumerator,
    vp_out: Option<ID3D11VideoProcessorOutputView>,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    back_buffer: Option<ID3D11Texture2D>,
    swap_chain: IDXGISwapChain1,
    using_flip: bool,
    _device: ID3D11Device,
    _dxgi_manager: IMFDXGIDeviceManager,

    width: u32,
    height: u32,
    video_size: (u32, u32),
    frame_rate: (u32, u32),
    frames_presented: u64,
    last_pos_hns: i64,
    clock_origin_inst: Option<Instant>,
    clock_origin_ts_hns: i64,
    last_speed: f64,
    next_due: Instant,
    debug_log: bool,
    // CRITICAL: Must remain the LAST field so all MF/DXGI objects drop before `MFShutdown()`.
    _mf_guard: MfGuard,
}

impl SourceReaderVideo {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        hwnd: HWND,
        path: &Path,
        width: u32,
        height: u32,
        fit_mode: FitMode,
        speed: f64,
        allow_flip: bool,
        initial_seek_secs: Option<f64>,
        debug_log: bool,
    ) -> Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        let speed = if speed.is_finite() {
            speed.clamp(0.25, 2.0)
        } else {
            1.0
        };

        let mf_guard = MfGuard::init()?;
        let byte_stream = open_video_byte_stream(path)?;

        let (device, context, has_video_support) = create_d3d11_device()?;
        if !has_video_support {
            return Err(Error::from(E_FAIL));
        }
        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            // SAFETY: Device was just created on this thread.
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }

        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext = context.cast()?;

        let mut reset_token: u32 = 0;
        let mut dxgi_manager: Option<IMFDXGIDeviceManager> = None;
        // SAFETY: `MFStartup` succeeded via `mf_guard`.
        unsafe {
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_manager)?;
        }
        let dxgi_manager = dxgi_manager.ok_or_else(|| Error::from(E_FAIL))?;
        // SAFETY: Valid D3D11 device and matching reset token.
        unsafe {
            dxgi_manager.ResetDevice(&device, reset_token)?;
        }

        let mut attrs: Option<IMFAttributes> = None;
        // SAFETY: `MFStartup` succeeded via `mf_guard`.
        unsafe {
            MFCreateAttributes(&mut attrs, 4)?;
        }
        let attrs = attrs.ok_or_else(|| Error::from(E_FAIL))?;
        // SAFETY: `dxgi_manager` is a live COM object implementing `IUnknown`.
        unsafe {
            attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &dxgi_manager)?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 0)?;
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
        }

        // SAFETY: `byte_stream` and `attrs` are valid MF objects.
        let reader: IMFSourceReader =
            unsafe { MFCreateSourceReaderFromByteStream(&byte_stream, &attrs)? };

        let video_stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        // Disable every stream (especially audio) before enabling video only.
        // SAFETY: `reader` is a freshly created `IMFSourceReader`.
        unsafe {
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(video_stream, true)?;
        }

        // Request native hardware NV12 output (zero CPU conversion).
        let out_type: IMFMediaType = unsafe { MFCreateMediaType()? };
        // SAFETY: Setting standard NV12 video subtype on fresh media type.
        unsafe {
            out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader.SetCurrentMediaType(video_stream, None, &out_type)?;
        }

        let cur_type: IMFMediaType = unsafe { reader.GetCurrentMediaType(video_stream)? };
        // SAFETY: Querying standard video frame size & frame rate metadata.
        let packed_size = unsafe { cur_type.GetUINT64(&MF_MT_FRAME_SIZE)? };
        let vw = (packed_size >> 32) as u32;
        let vh = (packed_size & 0xFFFF_FFFF) as u32;
        if vw == 0 || vh == 0 {
            return Err(Error::from(E_FAIL));
        }
        let frame_rate = unsafe { cur_type.GetUINT64(&MF_MT_FRAME_RATE) }
            .ok()
            .map(|p| {
                let n = (p >> 32) as u32;
                let d = (p & 0xFFFF_FFFF) as u32;
                if n > 0 && d > 0 {
                    (n, d)
                } else {
                    (30, 1)
                }
            })
            .unwrap_or((30, 1));

        let mut start_pos_hns: i64 = 0;
        if let Some(secs) = initial_seek_secs.filter(|t| t.is_finite() && *t > 0.0) {
            let hns = (secs * HNS_PER_SEC) as i64;
            let pos = PROPVARIANT::from(hns);
            let guid_null = GUID::zeroed();
            // SAFETY: Seeking to `VT_I8` position in 100ns units; ignore error if non-seekable.
            if unsafe { reader.SetCurrentPosition(&guid_null, &pos) }.is_ok() {
                start_pos_hns = hns;
            }
        }

        let (swap_chain, using_flip) = create_swap_chain(&device, hwnd, width, height, allow_flip)?;
        // SAFETY: Swap chain was just created with non-zero dimensions.
        let back_buffer: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0)? };

        let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: frame_rate.0,
                Denominator: frame_rate.1,
            },
            InputWidth: vw,
            InputHeight: vh,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: frame_rate.0,
                Denominator: frame_rate.1,
            },
            OutputWidth: width,
            OutputHeight: height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        // SAFETY: Creating D3D11 Video Processor objects on the owning device.
        let vp_enum = unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc)? };
        let vp = unsafe { video_device.CreateVideoProcessor(&vp_enum, 0)? };
        let vp_out = create_output_view(&video_device, &vp_enum, &back_buffer)?;

        let black = D3D11_VIDEO_COLOR {
            Anonymous: D3D11_VIDEO_COLOR_0 {
                RGBA: D3D11_VIDEO_COLOR_RGBA {
                    R: 0.0,
                    G: 0.0,
                    B: 0.0,
                    A: 1.0,
                },
            },
        };
        // SAFETY: Configuring progressive, zero-post-processing blitter with opaque black border.
        unsafe {
            video_context.VideoProcessorSetStreamFrameFormat(
                &vp,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            video_context.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            video_context.VideoProcessorSetOutputBackgroundColor(&vp, false, &black);
        }

        let mut sr = Self {
            reader,
            vp,
            vp_enum,
            vp_out: Some(vp_out),
            video_device,
            video_context,
            back_buffer: Some(back_buffer),
            swap_chain,
            using_flip,
            _device: device,
            _dxgi_manager: dxgi_manager,
            width,
            height,
            video_size: (vw, vh),
            frame_rate,
            frames_presented: 0,
            last_pos_hns: start_pos_hns,
            clock_origin_inst: None,
            clock_origin_ts_hns: 0,
            last_speed: speed,
            next_due: Instant::now(),
            debug_log,
            _mf_guard: mf_guard,
        };

        if debug_log {
            write_debug_log(
                true,
                &format!(
                    "sr_video open: {}x{} fps={}/{} flip={} seek={:.2}s path={}",
                    vw,
                    vh,
                    frame_rate.0,
                    frame_rate.1,
                    using_flip,
                    start_pos_hns as f64 / HNS_PER_SEC,
                    path.display()
                ),
            );
        }

        // Decode & blit frame #1 synchronously to prove DXGI textures + VideoProcessorBlt work;
        // otherwise return `Err` so `Renderer` falls back cleanly to `IMFMediaEngine`.
        sr.present_next_frame(fit_mode, speed)?;
        Ok(sr)
    }

    pub fn video_size(&self) -> (u32, u32) {
        self.video_size
    }

    pub fn native_fps(&self) -> f64 {
        if self.frame_rate.0 > 0 && self.frame_rate.1 > 0 {
            let fps = self.frame_rate.0 as f64 / self.frame_rate.1 as f64;
            if fps.is_finite() {
                return fps.clamp(10.0, 120.0);
            }
        }
        30.0
    }

    pub fn position_secs(&self) -> Option<f64> {
        let s = self.last_pos_hns as f64 / HNS_PER_SEC;
        if s.is_finite() && s > 0.0 {
            Some(s)
        } else {
            None
        }
    }

    pub fn reset_clock(&mut self) {
        self.clock_origin_inst = None;
        self.next_due = Instant::now();
    }

    pub fn resize(&mut self, width: u32, height: u32, fit_mode: FitMode) -> Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        self.vp_out = None;
        self.back_buffer = None;
        // SAFETY: Output view and back buffer references are dropped before `ResizeBuffers`.
        unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        // SAFETY: Swap chain was just resized successfully.
        let bb: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(0)? };
        let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: self.frame_rate.0,
                Denominator: self.frame_rate.1,
            },
            InputWidth: self.video_size.0,
            InputHeight: self.video_size.1,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: self.frame_rate.0,
                Denominator: self.frame_rate.1,
            },
            OutputWidth: width,
            OutputHeight: height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        // SAFETY: Rebuilding enumerator/processor/output view for the new output dimensions.
        let vp_enum = unsafe {
            self.video_device
                .CreateVideoProcessorEnumerator(&content_desc)?
        };
        let vp = unsafe { self.video_device.CreateVideoProcessor(&vp_enum, 0)? };
        let vp_out = create_output_view(&self.video_device, &vp_enum, &bb)?;
        unsafe {
            self.video_context.VideoProcessorSetStreamFrameFormat(
                &vp,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            self.video_context
                .VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
        }
        self.width = width;
        self.height = height;
        self.vp_enum = vp_enum;
        self.vp = vp;
        self.vp_out = Some(vp_out);
        self.back_buffer = Some(bb);
        let _ = fit_mode;
        Ok(())
    }

    pub fn tick(&mut self, fit_mode: FitMode, speed: f64) -> Result<()> {
        let now = Instant::now();
        if now < self.next_due {
            return Ok(());
        }
        self.present_next_frame(fit_mode, speed)
    }

    /// Reads the next video frame (looping cleanly at EOF), blits NV12 -> BGRA on GPU,
    /// and presents to the swap chain.
    pub fn present_next_frame(&mut self, fit_mode: FitMode, speed: f64) -> Result<()> {
        let speed = if speed.is_finite() {
            speed.clamp(0.25, 2.0)
        } else {
            1.0
        };
        if (speed - self.last_speed).abs() > 0.01 {
            self.last_speed = speed;
            self.clock_origin_inst = None;
        }

        let (sample, ts_hns) = self.read_next_sample_looped()?;
        self.blit_sample(&sample, fit_mode)?;

        self.last_pos_hns = ts_hns.max(0);
        self.frames_presented += 1;

        if self.debug_log && (self.frames_presented == 1 || self.frames_presented % 60 == 0) {
            write_debug_log(
                true,
                &format!(
                    "sr_video frame #{} pts={} size={}x{} flip={}",
                    self.frames_presented,
                    ts_hns,
                    self.video_size.0,
                    self.video_size.1,
                    self.using_flip
                ),
            );
        }

        self.schedule_next_due(ts_hns, speed);
        Ok(())
    }

    fn read_next_sample_looped(&mut self) -> Result<(IMFSample, i64)> {
        let video_stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mut looped = false;

        for _ in 0..MAX_READ_SKIP_SAMPLES {
            let mut flags: u32 = 0;
            let mut ts: i64 = 0;
            let mut sample: Option<IMFSample> = None;
            // SAFETY: Valid `IMFSourceReader` configured for first video stream.
            unsafe {
                self.reader.ReadSample(
                    video_stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                )?;
            }
            if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                if looped {
                    return Err(Error::from(E_FAIL));
                }
                looped = true;
                self.clock_origin_inst = None;
                let zero = PROPVARIANT::from(0i64);
                let guid_null = GUID::zeroed();
                // SAFETY: Rewinding video stream back to 0 for seamless looping.
                unsafe {
                    self.reader.SetCurrentPosition(&guid_null, &zero)?;
                }
                continue;
            }
            if let Some(s) = sample {
                return Ok((s, ts));
            }
        }
        Err(Error::from(E_FAIL))
    }

    fn blit_sample(&mut self, sample: &IMFSample, fit_mode: FitMode) -> Result<()> {
        let vp_out = self.vp_out.as_ref().ok_or_else(|| Error::from(E_FAIL))?;
        // SAFETY: Reading buffer 0 from the freshly decoded video sample.
        let buffer = unsafe { sample.GetBufferByIndex(0)? };
        let dxgi_buf: IMFDXGIBuffer = buffer.cast()?;
        let sub_idx = unsafe { dxgi_buf.GetSubresourceIndex()? };

        let mut raw_tex: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: Requesting `ID3D11Texture2D` interface pointer from `IMFDXGIBuffer`.
        unsafe {
            dxgi_buf.GetResource(&ID3D11Texture2D::IID, &mut raw_tex)?;
        }
        if raw_tex.is_null() {
            return Err(Error::from(E_FAIL));
        }
        // SAFETY: `GetResource` returned an owning COM refcount for `ID3D11Texture2D`.
        let tex: ID3D11Texture2D = unsafe { ID3D11Texture2D::from_raw(raw_tex) };

        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: sub_idx,
                },
            },
        };
        let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
        // SAFETY: Creating transient input view over the decoded NV12 texture array slice.
        unsafe {
            self.video_device.CreateVideoProcessorInputView(
                &tex,
                &self.vp_enum,
                &in_desc,
                Some(&mut in_view),
            )?;
        }
        let in_view = in_view.ok_or_else(|| Error::from(E_FAIL))?;

        let (src_rect, dst_rect) =
            compute_pixel_rects(self.video_size, (self.width, self.height), fit_mode);
        let full_dst = RECT {
            left: 0,
            top: 0,
            right: self.width as i32,
            bottom: self.height as i32,
        };

        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: BOOL(1),
            OutputIndex: 0,
            InputFrameOrField: 0,
            PastFrames: 0,
            FutureFrames: 0,
            ppPastSurfaces: std::ptr::null_mut(),
            pInputSurface: ManuallyDrop::new(Some(in_view)),
            ppFutureSurfaces: std::ptr::null_mut(),
            ppPastSurfacesRight: std::ptr::null_mut(),
            pInputSurfaceRight: ManuallyDrop::new(None),
            ppFutureSurfacesRight: std::ptr::null_mut(),
        };

        // SAFETY: Valid input/output views and processor state; `pInputSurface` is dropped
        // explicitly right after `VideoProcessorBlt` so DXVA reclaims the NV12 surface immediately.
        let blt_res = unsafe {
            self.video_context.VideoProcessorSetStreamSourceRect(
                &self.vp,
                0,
                true,
                Some(&src_rect),
            );
            self.video_context
                .VideoProcessorSetStreamDestRect(&self.vp, 0, true, Some(&dst_rect));
            self.video_context
                .VideoProcessorSetOutputTargetRect(&self.vp, true, Some(&full_dst));
            self.video_context
                .VideoProcessorBlt(&self.vp, vp_out, 0, std::slice::from_ref(&stream))
        };
        unsafe {
            ManuallyDrop::drop(&mut stream.pInputSurface);
        }
        blt_res?;

        // SAFETY: Presents the freshly blitted swap chain back buffer.
        let phr = unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) };
        if phr.is_err() {
            return Err(Error::from(phr));
        }
        Ok(())
    }

    fn schedule_next_due(&mut self, ts_hns: i64, speed: f64) {
        let now = Instant::now();
        let default_frame = Duration::from_secs_f64(
            (self.frame_rate.1 as f64 / self.frame_rate.0.max(1) as f64 / speed)
                .clamp(1.0 / 120.0, 0.25),
        );
        match self.clock_origin_inst {
            None => {
                self.clock_origin_inst = Some(now);
                self.clock_origin_ts_hns = ts_hns;
                self.next_due = now + default_frame;
            }
            Some(origin) => {
                let dt_hns = ts_hns.saturating_sub(self.clock_origin_ts_hns);
                if dt_hns <= 0 {
                    self.clock_origin_inst = Some(now);
                    self.clock_origin_ts_hns = ts_hns;
                    self.next_due = now + default_frame;
                    return;
                }
                let target_elapsed = dt_hns as f64 / HNS_PER_SEC / speed;
                let due = origin + Duration::from_secs_f64(target_elapsed.max(0.0));
                if now > due + Duration::from_millis(250) {
                    // Re-anchor after sleep/pause/occlusion gap.
                    self.clock_origin_inst = Some(now);
                    self.clock_origin_ts_hns = ts_hns;
                    self.next_due = now + default_frame;
                } else {
                    self.next_due = due + default_frame;
                }
            }
        }
    }
}

fn create_output_view(
    video_device: &ID3D11VideoDevice,
    vp_enum: &ID3D11VideoProcessorEnumerator,
    back_buffer: &ID3D11Texture2D,
) -> Result<ID3D11VideoProcessorOutputView> {
    let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
        },
    };
    let mut out_view: Option<ID3D11VideoProcessorOutputView> = None;
    // SAFETY: Creating output view on the swap chain's BGRA back buffer.
    unsafe {
        video_device.CreateVideoProcessorOutputView(
            back_buffer,
            vp_enum,
            &out_desc,
            Some(&mut out_view),
        )?;
    }
    out_view.ok_or_else(|| Error::from(E_FAIL))
}

pub(crate) fn compute_pixel_rects(
    src_size: (u32, u32),
    dst_size: (u32, u32),
    fit: FitMode,
) -> (RECT, RECT) {
    let (sw, sh) = (src_size.0.max(1) as i32, src_size.1.max(1) as i32);
    let (dw, dh) = (dst_size.0.max(1) as i32, dst_size.1.max(1) as i32);
    let full_src = RECT {
        left: 0,
        top: 0,
        right: sw,
        bottom: sh,
    };
    let full_dst = RECT {
        left: 0,
        top: 0,
        right: dw,
        bottom: dh,
    };
    if fit == FitMode::Stretch {
        return (full_src, full_dst);
    }
    let sa = sw as f32 / sh as f32;
    let da = dw as f32 / dh as f32;
    match fit {
        FitMode::Fill => {
            if sa > da {
                let cw = ((sh as f32) * da).round().clamp(1.0, sw as f32) as i32;
                let left = (sw - cw) / 2;
                (
                    RECT {
                        left,
                        top: 0,
                        right: left + cw,
                        bottom: sh,
                    },
                    full_dst,
                )
            } else {
                let ch = ((sw as f32) / da).round().clamp(1.0, sh as f32) as i32;
                let top = (sh - ch) / 2;
                (
                    RECT {
                        left: 0,
                        top,
                        right: sw,
                        bottom: top + ch,
                    },
                    full_dst,
                )
            }
        }
        FitMode::Fit => {
            if sa > da {
                let dh_fit = ((dw as f32) / sa).round().clamp(1.0, dh as f32) as i32;
                let top = (dh - dh_fit) / 2;
                (
                    full_src,
                    RECT {
                        left: 0,
                        top,
                        right: dw,
                        bottom: top + dh_fit,
                    },
                )
            } else {
                let dw_fit = ((dh as f32) * sa).round().clamp(1.0, dw as f32) as i32;
                let left = (dw - dw_fit) / 2;
                (
                    full_src,
                    RECT {
                        left,
                        top: 0,
                        right: left + dw_fit,
                        bottom: dh,
                    },
                )
            }
        }
        FitMode::Stretch => (full_src, full_dst),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_pixel_rects_handles_fill_fit_stretch() {
        let (s, d) = compute_pixel_rects((1920, 1080), (1920, 1080), FitMode::Fill);
        assert_eq!((s.left, s.top, s.right, s.bottom), (0, 0, 1920, 1080));
        assert_eq!((d.left, d.top, d.right, d.bottom), (0, 0, 1920, 1080));

        let (s_fill, d_fill) = compute_pixel_rects((1600, 1200), (1920, 1080), FitMode::Fill);
        assert_eq!(s_fill.left, 0);
        assert_eq!(s_fill.right, 1600);
        assert!(s_fill.top > 0 && s_fill.bottom < 1200);
        assert_eq!((d_fill.left, d_fill.right), (0, 1920));

        let (s_fit, d_fit) = compute_pixel_rects((1600, 1200), (1920, 1080), FitMode::Fit);
        assert_eq!((s_fit.left, s_fit.right), (0, 1600));
        assert!(d_fit.left > 0 && d_fit.right < 1920);
        assert_eq!((d_fit.top, d_fit.bottom), (0, 1080));

        let (s_str, d_str) = compute_pixel_rects((1000, 500), (1920, 1080), FitMode::Stretch);
        assert_eq!((s_str.right, s_str.bottom), (1000, 500));
        assert_eq!((d_str.right, d_str.bottom), (1920, 1080));
    }
}
