use std::cell::{Cell, RefCell};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Instant;

use windows::core::{implement, Error, Interface, Result, BSTR, HSTRING};
use windows::Win32::Foundation::{E_FAIL, GENERIC_READ, HMODULE, HWND, RECT, S_OK};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_ALPHA_MODE_UNSPECIFIED, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_NV12, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_DISCARD,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY, STRETCH_HALFTONE,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad, WICRect,
};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMF2DBuffer, IMFAttributes, IMFByteStream,
    IMFDXGIDeviceManager, IMFMediaEngine, IMFMediaEngineClassFactory, IMFMediaEngineEx,
    IMFMediaEngineNotify, IMFMediaEngineNotify_Impl, IMFMediaType, IMFSample, IMFSourceReader,
    MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateFile, MFCreateMediaType,
    MFCreateSourceReaderFromByteStream, MFMediaType_Video, MFShutdown, MFStartup,
    MFVideoFormat_RGB32, MFVideoNormalizedRect, MFARGB, MF_ACCESSMODE_READ, MF_FILEFLAGS_NONE,
    MF_LOW_LATENCY, MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER,
    MF_MEDIA_ENGINE_EVENT_CANPLAY, MF_MEDIA_ENGINE_EVENT_ENDED, MF_MEDIA_ENGINE_EVENT_ERROR,
    MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA, MF_MEDIA_ENGINE_FORCEMUTE,
    MF_MEDIA_ENGINE_PRELOAD_METADATA, MF_MEDIA_ENGINE_REAL_TIME_MODE,
    MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

/// Asks Windows to trim unused pages from the process working set (safe, non-blocking hint).
pub fn trim_working_set() {
    // SAFETY: `GetCurrentProcess()` returns the pseudo-handle for this process;
    // passing `(usize::MAX, usize::MAX)` is the documented Win32 working-set trim call.
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

use crate::config::{AmbientPreset, FitMode};

const MAX_VIDEO_THUMB_DIM: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 64_000_000;

fn is_safe_image_dims(w: u32, h: u32) -> bool {
    w > 0
        && h > 0
        && w <= MAX_VIDEO_THUMB_DIM
        && h <= MAX_VIDEO_THUMB_DIM
        && (w as u64) * (h as u64) <= MAX_IMAGE_PIXELS
}

thread_local! {
    static WIC_FACTORY: RefCell<Option<IWICImagingFactory>> = const { RefCell::new(None) };
    // Only cache `IWICImagingFactory` on threads guarded by `ComRuntime`, which clears
    // the TLS slot before calling `CoUninitialize`/`OleUninitialize`.
    static WIC_CACHE_ENABLED: Cell<bool> = const { Cell::new(false) };
}

fn get_wic_factory() -> Result<IWICImagingFactory> {
    if !WIC_CACHE_ENABLED.with(Cell::get) {
        // SAFETY: Caller has initialized COM on this thread; factory is dropped before return.
        return unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) };
    }
    WIC_FACTORY.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(f) = slot.as_ref() {
            return Ok(f.clone());
        }
        // SAFETY: COM/OLE is initialized as STA on this thread by `ComRuntime`.
        let factory: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        *slot = Some(factory.clone());
        Ok(factory)
    })
}

fn clear_wic_factory() {
    WIC_FACTORY.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Ambient,
    Image,
    Video,
    Shader,
}

/// Shared RGB palette `(base, glow_a, glow_b, edge)` for each built-in Ambient preset.
pub fn preset_palette(preset: AmbientPreset) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
    match preset {
        AmbientPreset::Ocean => (
            [9.0, 20.0, 44.0],
            [24.0, 96.0, 152.0],
            [18.0, 134.0, 132.0],
            [10.0, 24.0, 42.0],
        ),
        AmbientPreset::Mist => (
            [24.0, 28.0, 36.0],
            [82.0, 96.0, 118.0],
            [58.0, 72.0, 92.0],
            [18.0, 22.0, 30.0],
        ),
        AmbientPreset::Ember => (
            [28.0, 18.0, 22.0],
            [162.0, 78.0, 46.0],
            [108.0, 52.0, 68.0],
            [22.0, 16.0, 24.0],
        ),
        AmbientPreset::Pine => (
            [11.0, 24.0, 22.0],
            [34.0, 108.0, 88.0],
            [62.0, 94.0, 64.0],
            [12.0, 22.0, 20.0],
        ),
        AmbientPreset::Sakura => (
            [34.0, 20.0, 32.0],
            [154.0, 76.0, 104.0],
            [118.0, 84.0, 96.0],
            [24.0, 16.0, 26.0],
        ),
        AmbientPreset::Midnight => (
            [11.0, 12.0, 18.0],
            [156.0, 104.0, 42.0],
            [38.0, 58.0, 90.0],
            [8.0, 10.0, 16.0],
        ),
    }
}

/// Renders an ambient aurora scene into a BGRA pixel slice (`w * h * 4`).
/// Uses soft exponential tone-compression so overlapping glow orbs stay velvety and never clip white.
pub fn render_ambient_bgra_into(out: &mut [u8], preset: AmbientPreset, w: u32, h: u32, t: f32) {
    if w == 0 || h == 0 {
        return;
    }
    let Some(needed) = (w as usize)
        .checked_mul(h as usize)
        .and_then(|p| p.checked_mul(4))
    else {
        return;
    };
    if out.len() < needed {
        return;
    }

    let (base, ga, gb, edge) = preset_palette(preset);
    let s1 = t.sin();
    let c1 = (t * 0.72).cos();
    let wm = (w.saturating_sub(1)).max(1) as f32;
    let hm = (h.saturating_sub(1)).max(1) as f32;

    let ax = 0.26 + 0.12 * s1;
    let ay = 0.30 + 0.10 * c1;
    let bx = 0.76 - 0.12 * c1;
    let by = 0.68 - 0.10 * s1;

    // Factor separable 2D Gaussians into 1D LUTs to eliminate O(w*h) `exp()` calls.
    let wi = w as usize;
    let hi = h as usize;
    let mut ga_x = Vec::with_capacity(wi);
    let mut gb_x = Vec::with_capacity(wi);
    let mut u_vals = Vec::with_capacity(wi);
    for x in 0..w {
        let u = x as f32 / wm;
        u_vals.push(u);
        ga_x.push((-(u - ax).powi(2) * 3.8).exp());
        gb_x.push((-(u - bx).powi(2) * 3.6).exp());
    }
    let mut ga_y = Vec::with_capacity(hi);
    let mut gb_y = Vec::with_capacity(hi);
    for y in 0..h {
        let v = y as f32 / hm;
        ga_y.push((-(v - ay).powi(2) * 3.2).exp());
        gb_y.push((-(v - by).powi(2) * 3.1).exp());
    }

    const SOFT_K: f32 = 0.34 / 255.0;
    let soft = |v: f32| -> u8 {
        let v = v.max(0.0);
        // Gentle filmic shoulder above ~0.68 preserves rich saturation without harsh clipping.
        (v * 1.18 / (1.0 + SOFT_K * v)).clamp(0.0, 255.0) as u8
    };

    for y in 0..hi {
        let v = y as f32 / hm;
        let gay = ga_y[y];
        let gby = gb_y[y];
        let base_r = base[0] + edge[0] * (1.0 - v);
        let base_g = base[1] + edge[1] * v;
        let row = y * wi * 4;
        for x in 0..wi {
            let glow_a = ga_x[x] * gay;
            let glow_b = gb_x[x] * gby;

            let r = base_r + ga[0] * glow_a + gb[0] * glow_b;
            let g = base_g + ga[1] * glow_a + gb[1] * glow_b;
            let b = base[2] + ga[2] * glow_a + gb[2] * glow_b + edge[2] * u_vals[x];

            let idx = row + x * 4;
            out[idx] = soft(b);
            out[idx + 1] = soft(g);
            out[idx + 2] = soft(r);
            out[idx + 3] = 255;
        }
    }
}

/// Allocates and renders an ambient aurora scene as a BGRA buffer (`w * h * 4`).
pub fn render_ambient_bgra(preset: AmbientPreset, w: u32, h: u32, t: f32) -> Vec<u8> {
    let Some(len) = (w as usize)
        .checked_mul(h as usize)
        .and_then(|p| p.checked_mul(4))
    else {
        return Vec::new();
    };
    let mut out = vec![255u8; len];
    render_ambient_bgra_into(&mut out, preset, w, h, t);
    out
}

/// Fast 3-pass separable box blur on an opaque BGRA buffer for frosted-glass refraction.
pub fn box_blur_bgra(src: &[u8], w: u32, h: u32, radius: usize) -> Vec<u8> {
    let wi = w as usize;
    let hi = h as usize;
    let Some(total) = wi.checked_mul(hi).and_then(|p| p.checked_mul(4)) else {
        return src.to_vec();
    };
    if wi == 0 || hi == 0 || radius == 0 || src.len() < total {
        return src.to_vec();
    }
    let radius = radius.min(wi.max(hi)).min(16_384);
    let mut a = src[..total].to_vec();
    let mut b = vec![255u8; total];
    let diam = (radius as u64) * 2 + 1;
    // Fixed-point reciprocal multiply-shift avoids per-pixel integer division.
    // For diam <= 32_769 and sum <= 255 * diam, `sum * recip` fits safely in u64.
    const SHIFT: u32 = 24;
    let recip = (1u64 << SHIFT).div_ceil(diam);
    let div = |s: u32| -> u8 { (((s as u64 * recip) >> SHIFT).min(255)) as u8 };

    for _ in 0..3 {
        // Horizontal pass: a -> b
        for y in 0..hi {
            let row = y * wi * 4;
            let mut sum = [
                a[row] as u32 * radius as u32,
                a[row + 1] as u32 * radius as u32,
                a[row + 2] as u32 * radius as u32,
            ];
            for k in 0..=radius {
                let idx = row + k.min(wi - 1) * 4;
                sum[0] += a[idx] as u32;
                sum[1] += a[idx + 1] as u32;
                sum[2] += a[idx + 2] as u32;
            }
            for x in 0..wi {
                let di = row + x * 4;
                b[di] = div(sum[0]);
                b[di + 1] = div(sum[1]);
                b[di + 2] = div(sum[2]);
                b[di + 3] = 255;

                let rm = x.saturating_sub(radius);
                let add = (x + radius + 1).min(wi - 1);
                let rmi = row + rm * 4;
                let addi = row + add * 4;
                for c in 0..3 {
                    sum[c] = sum[c] + a[addi + c] as u32 - a[rmi + c] as u32;
                }
            }
        }
        // Vertical pass: b -> a
        for x in 0..wi {
            let base = x * 4;
            let mut sum = [
                b[base] as u32 * radius as u32,
                b[base + 1] as u32 * radius as u32,
                b[base + 2] as u32 * radius as u32,
            ];
            for k in 0..=radius {
                let idx = (k.min(hi - 1) * wi + x) * 4;
                sum[0] += b[idx] as u32;
                sum[1] += b[idx + 1] as u32;
                sum[2] += b[idx + 2] as u32;
            }
            for y in 0..hi {
                let di = (y * wi + x) * 4;
                a[di] = div(sum[0]);
                a[di + 1] = div(sum[1]);
                a[di + 2] = div(sum[2]);
                a[di + 3] = 255;

                let rm = y.saturating_sub(radius);
                let add = (y + radius + 1).min(hi - 1);
                let rmi = (rm * wi + x) * 4;
                let addi = (add * wi + x) * 4;
                for c in 0..3 {
                    sum[c] = sum[c] + b[addi + c] as u32 - b[rmi + c] as u32;
                }
            }
        }
    }
    a
}

/// Fast bilinear downsample of an opaque BGRA buffer (used to build glass blur texture).
pub fn downsample_bgra(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let Some(stride) = (sw as usize)
        .checked_mul(4)
        .and_then(|v| isize::try_from(v).ok())
    else {
        return Vec::new();
    };
    scale_crop_bgra(src, sw, sh, stride, dw, dh)
}

#[derive(Default)]
struct EngineEvents {
    ready: AtomicBool,
    ended: AtomicBool,
    error: AtomicBool,
    error_param: AtomicU32,
}

#[implement(IMFMediaEngineNotify)]
struct MediaNotify {
    events: Arc<EngineEvents>,
}

impl IMFMediaEngineNotify_Impl for MediaNotify_Impl {
    fn EventNotify(&self, event: u32, _param1: usize, param2: u32) -> Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32
            || event == MF_MEDIA_ENGINE_EVENT_CANPLAY.0 as u32
        {
            self.events.ready.store(true, Ordering::Release);
        } else if event == MF_MEDIA_ENGINE_EVENT_ENDED.0 as u32 {
            self.events.ended.store(true, Ordering::Release);
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            self.events.error_param.store(param2, Ordering::Release);
            self.events.error.store(true, Ordering::Release);
        }
        Ok(())
    }
}

/// Initializes OLE (for COM + drag-and-drop) at startup, falling back to STA COM
/// if `OleInitialize` fails. Media Foundation (`MFStartup`) is loaded lazily inside
/// `VideoBackend` so image & ambient modes stay ultra-lightweight.
pub struct ComRuntime {
    ole: bool,
    active: bool,
}

impl ComRuntime {
    pub fn init() -> Self {
        // SAFETY: Called once on the UI STA thread before COM, WIC, or OLE DnD calls.
        let rt = unsafe {
            if OleInitialize(None).is_ok() {
                Self {
                    ole: true,
                    active: true,
                }
            } else if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() {
                Self {
                    ole: false,
                    active: true,
                }
            } else {
                Self {
                    ole: false,
                    active: false,
                }
            }
        };
        if rt.active {
            WIC_CACHE_ENABLED.with(|c| c.set(true));
        }
        rt
    }
}

impl Drop for ComRuntime {
    fn drop(&mut self) {
        // Release thread-local WIC factory before shutting down COM/OLE.
        clear_wic_factory();
        WIC_CACHE_ENABLED.with(|c| c.set(false));
        if !self.active {
            return;
        }
        // SAFETY: Balances the exact init call that succeeded in `ComRuntime::init`.
        unsafe {
            if self.ole {
                OleUninitialize();
            } else {
                CoUninitialize();
            }
        }
    }
}

struct ImageBitmap {
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    width: i32,
    height: i32,
    native_size: (u32, u32),
}

impl Drop for ImageBitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

struct GdiAmbient {
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl GdiAmbient {
    fn new(hwnd: HWND, w: i32, h: i32) -> Option<Self> {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: Releases `screen_dc` immediately after CreateDIBSection, checks `mem_dc`
        // and `bits` for null before use, and deletes `mem_dc`/`bitmap` on error.
        unsafe {
            let screen_dc = GetDC(hwnd);
            if screen_dc.0.is_null() {
                return None;
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.0.is_null() {
                ReleaseDC(hwnd, screen_dc);
                return None;
            }
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let res = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
            ReleaseDC(hwnd, screen_dc);
            let Ok(bitmap) = res else {
                let _ = DeleteDC(mem_dc);
                return None;
            };
            if bits.is_null() {
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(mem_dc);
                return None;
            }
            let old_obj = SelectObject(mem_dc, bitmap);
            Some(Self {
                mem_dc,
                bitmap,
                old_obj,
                bits: bits as *mut u8,
                w,
                h,
            })
        }
    }

    fn draw(&mut self, hdc: HDC, dst_w: i32, dst_h: i32, px: &[u8]) {
        let len = (self.w * self.h * 4) as usize;
        if px.len() < len {
            return;
        }
        // SAFETY: `self.bits` points to a valid `w * h * 4` DIB pixel buffer owned by `self.bitmap`.
        unsafe {
            std::ptr::copy_nonoverlapping(px.as_ptr(), self.bits, len);
            let _ = SetStretchBltMode(hdc, STRETCH_HALFTONE);
            let _ = StretchBlt(
                hdc,
                0,
                0,
                dst_w,
                dst_h,
                self.mem_dc,
                0,
                0,
                self.w,
                self.h,
                SRCCOPY,
            );
        }
    }
}

impl Drop for GdiAmbient {
    fn drop(&mut self) {
        // SAFETY: Restores the original GDI object before deleting owned bitmap and DC.
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

struct D2dAmbient {
    _factory: ID2D1Factory,
    rt: ID2D1HwndRenderTarget,
    bitmap: ID2D1Bitmap,
}

impl D2dAmbient {
    fn new(hwnd: HWND, width: u32, height: u32, bmp_w: u32, bmp_h: u32) -> Option<Self> {
        // SAFETY: Single-threaded D2D factory on the UI thread; render target targets `hwnd`.
        unsafe {
            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let pixel_format = D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            };
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: pixel_format,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: width.max(1),
                    height: height.max(1),
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)
                .ok()?;
            let bmp_props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: pixel_format,
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let bitmap = rt
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: bmp_w,
                        height: bmp_h,
                    },
                    None,
                    0,
                    &bmp_props,
                )
                .ok()?;
            Some(Self {
                _factory: factory,
                rt,
                bitmap,
            })
        }
    }
}

struct AmbientCanvas {
    hwnd: HWND,
    d2d: Option<D2dAmbient>,
    gdi: Option<GdiAmbient>,
    px: Vec<u8>,
    width: u32,
    height: u32,
}

impl AmbientCanvas {
    const W: u32 = 48;
    const H: u32 = 27;

    fn new_lazy(hwnd: HWND, width: u32, height: u32) -> Self {
        Self {
            hwnd,
            d2d: None,
            gdi: None,
            px: Vec::new(),
            width: width.max(1),
            height: height.max(1),
        }
    }

    fn new(hwnd: HWND, width: u32, height: u32) -> Self {
        let mut canvas = Self::new_lazy(hwnd, width, height);
        canvas.ensure_initialized();
        canvas
    }

    fn ensure_initialized(&mut self) {
        if self.d2d.is_none() && self.gdi.is_none() {
            self.d2d = D2dAmbient::new(self.hwnd, self.width, self.height, Self::W, Self::H);
            if self.d2d.is_none() {
                self.gdi = GdiAmbient::new(self.hwnd, Self::W as i32, Self::H as i32);
            }
        }
        let needed = (Self::W * Self::H * 4) as usize;
        if self.px.len() < needed {
            self.px.resize(needed, 255);
        }
    }

    fn release(&mut self) {
        self.d2d = None;
        self.gdi = None;
        self.px.clear();
        self.px.shrink_to_fit();
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
        if let Some(d2d) = &self.d2d {
            let size = D2D_SIZE_U {
                width: self.width,
                height: self.height,
            };
            // SAFETY: `d2d.rt` is a live `ID2D1HwndRenderTarget` with non-zero size.
            if unsafe { d2d.rt.Resize(&size) }.is_err() {
                self.d2d = None;
            }
        }
    }

    fn draw_to(&mut self, paint_dc: Option<HDC>, preset: AmbientPreset, t: f32) {
        self.ensure_initialized();
        render_ambient_bgra_into(&mut self.px, preset, Self::W, Self::H, t);

        if let Some(d2d) = &self.d2d {
            let pitch = Self::W * 4;
            let dst = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: self.width as f32,
                bottom: self.height as f32,
            };
            // SAFETY: `self.px` holds `Self::W * Self::H * 4` bytes matching `d2d.bitmap`.
            let copy_ok = unsafe {
                d2d.bitmap
                    .CopyFromMemory(None, self.px.as_ptr() as *const core::ffi::c_void, pitch)
            };
            if copy_ok.is_ok() {
                // SAFETY: Paired `BeginDraw`/`EndDraw` on the owning UI thread.
                let end_ok = unsafe {
                    d2d.rt.BeginDraw();
                    d2d.rt.DrawBitmap(
                        &d2d.bitmap,
                        Some(&dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                    d2d.rt.EndDraw(None, None)
                };
                if end_ok.is_ok() {
                    return;
                }
            }
            // Drop failed Direct2D target and fall back cleanly to GDI DIB.
            self.d2d = None;
        }

        if self.gdi.is_none() {
            self.gdi = GdiAmbient::new(self.hwnd, Self::W as i32, Self::H as i32);
        }
        let Some(gdi) = self.gdi.as_mut() else {
            return;
        };
        // SAFETY: Releases `hdc` only when acquired via `GetDC`.
        unsafe {
            let (hdc, should_release) = match paint_dc {
                Some(dc) => (dc, false),
                None => (GetDC(self.hwnd), true),
            };
            if !hdc.0.is_null() {
                gdi.draw(hdc, self.width as i32, self.height as i32, &self.px);
                if should_release {
                    ReleaseDC(self.hwnd, hdc);
                }
            }
        }
    }
}

struct VideoBackend {
    engine: IMFMediaEngine,
    _notify_keepalive: IMFMediaEngineNotify,
    back_buffer: Option<ID3D11Texture2D>,
    swap_chain: IDXGISwapChain1,
    _device: ID3D11Device,
    events: Arc<EngineEvents>,
    video_size: (u32, u32),
    frames_presented: u64,
    using_nv12: bool,
    using_flip: bool,
    force_muted: bool,
    pending_seek: Option<f64>,
    // CRITICAL: Must remain the LAST field so all Media Foundation / DXGI objects
    // drop before `MFShutdown()` runs.
    _mf_guard: MfGuard,
}

/// Ensures `IMFMediaEngine::Shutdown()` always runs on early error returns before
/// `MfGuard` invokes `MFShutdown()`.
struct EngineGuard(Option<IMFMediaEngine>);

impl Drop for EngineGuard {
    fn drop(&mut self) {
        if let Some(engine) = self.0.take() {
            // SAFETY: `MfGuard` outlives `EngineGuard` on the owning thread.
            unsafe {
                let _ = engine.Pause();
                let _ = engine.Shutdown();
            }
        }
    }
}

pub(crate) struct MfGuard;

impl MfGuard {
    pub(crate) fn init() -> Result<Self> {
        unsafe {
            MFStartup(MF_VERSION, 0)?;
        }
        Ok(Self)
    }
}

impl Drop for MfGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

impl Drop for VideoBackend {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Pause();
            let _ = self.engine.Shutdown();
        }
    }
}

pub struct Renderer {
    hwnd: HWND,
    width: u32,
    height: u32,

    mode: Mode,
    preset: AmbientPreset,
    current_path: Option<PathBuf>,
    playback_path: Option<PathBuf>,
    fit_mode: FitMode,
    muted: bool,
    volume: f64,
    speed: f64,
    paused: bool,
    debug_log: bool,

    image_bmp: Option<ImageBitmap>,
    ambient: AmbientCanvas,
    video: Option<VideoBackend>,
    sr_video: Option<crate::video_sr::SourceReaderVideo>,
    shader: Option<crate::shader::ShaderBackend>,
    shader_id: Option<String>,
    shader_params: crate::shader::ShaderParams,
    monitor_rect: RECT,

    start_time: Instant,
}

impl Renderer {
    pub fn new(
        hwnd: HWND,
        width: u32,
        height: u32,
        preset: AmbientPreset,
        debug_log: bool,
    ) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        Self {
            hwnd,
            width,
            height,
            mode: Mode::Ambient,
            preset,
            current_path: None,
            playback_path: None,
            fit_mode: FitMode::Fill,
            muted: true,
            volume: 0.5,
            speed: 1.0,
            paused: false,
            debug_log,
            image_bmp: None,
            ambient: AmbientCanvas::new_lazy(hwnd, width, height),
            video: None,
            sr_video: None,
            shader: None,
            shader_id: None,
            shader_params: crate::shader::ShaderParams::default(),
            monitor_rect: RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            },
            start_time: Instant::now(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn shader_id(&self) -> Option<&str> {
        self.shader_id.as_deref()
    }

    pub fn set_shader_params(&mut self, params: crate::shader::ShaderParams) {
        self.shader_params = params.clamped();
        if self.mode == Mode::Shader {
            if let Some(sh) = self.shader.as_mut() {
                let _ = sh.repaint(self.shader_params);
            }
        }
    }

    pub fn set_monitor_rect(&mut self, rect: RECT) {
        self.monitor_rect = rect;
    }

    pub fn replace_hwnd(&mut self, new_hwnd: HWND) {
        self.hwnd = new_hwnd;
        if self.mode == Mode::Ambient {
            self.ambient = AmbientCanvas::new(new_hwnd, self.width, self.height);
        } else {
            self.ambient.hwnd = new_hwnd;
            self.ambient.d2d = None;
            self.ambient.gdi = None;
        }
    }

    pub fn preset(&self) -> AmbientPreset {
        self.preset
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.current_path.as_deref()
    }

    pub fn native_size(&self) -> (u32, u32) {
        match self.mode {
            Mode::Image => self
                .image_bmp
                .as_ref()
                .map(|b| b.native_size)
                .unwrap_or((0, 0)),
            Mode::Video => self
                .sr_video
                .as_ref()
                .map(|s| s.video_size())
                .or_else(|| self.video.as_ref().map(|v| v.video_size))
                .unwrap_or((0, 0)),
            Mode::Shader => self
                .shader
                .as_ref()
                .map(|s| s.size())
                .unwrap_or((self.width, self.height)),
            Mode::Ambient => (self.width, self.height),
        }
    }

    fn current_video_pos(&self) -> Option<f64> {
        if let Some(sr) = &self.sr_video {
            return sr.position_secs();
        }
        self.video
            .as_ref()
            .map(|v| {
                // SAFETY: `v.engine` is a live Media Engine instance on the owning thread.
                unsafe { v.engine.GetCurrentTime() }
            })
            .filter(|t| t.is_finite() && *t > 0.0)
    }

    pub fn needs_frame_timer(&self) -> bool {
        !self.paused && matches!(self.mode, Mode::Video | Mode::Ambient | Mode::Shader)
    }

    pub fn video_frame_interval_ms(&self, fps_cap: u32) -> Option<u32> {
        if self.mode != Mode::Video {
            return None;
        }
        if let Some(sr) = &self.sr_video {
            Some(compute_video_interval_ms(
                sr.native_fps(),
                self.speed,
                fps_cap,
            ))
        } else {
            Some((1000 / fps_cap.clamp(10, 120)).max(8))
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        if width == self.width && height == self.height {
            return Ok(());
        }
        self.width = width;
        self.height = height;

        match self.mode {
            Mode::Image => {
                if let Some(p) = self.current_path.clone() {
                    let _ = self.load_image(&p);
                }
            }
            Mode::Video => {
                if let Some(sr) = self.sr_video.as_mut() {
                    let fit = self.fit_mode;
                    let speed = self.speed;
                    if sr.resize(width, height, fit).is_ok() {
                        let _ = sr.present_next_frame(fit, speed);
                        return Ok(());
                    }
                    if let Some(orig) = self.current_path.clone() {
                        let play = self.playback_path.clone().unwrap_or_else(|| orig.clone());
                        let _ = self.load_video_inner(&orig, &play, true, self.muted, true, None);
                    }
                    return Ok(());
                }
                let resized = if let Some(v) = self.video.as_mut() {
                    // Release all references to swap chain back buffers before ResizeBuffers.
                    v.back_buffer = None;
                    // SAFETY: `back_buffer` has been dropped; `width`/`height` are >= 1.
                    let ok = unsafe {
                        v.swap_chain.ResizeBuffers(
                            0,
                            width,
                            height,
                            DXGI_FORMAT_UNKNOWN,
                            DXGI_SWAP_CHAIN_FLAG(0),
                        )
                    }
                    .and_then(|()| {
                        // SAFETY: Swap chain was just resized successfully.
                        unsafe { v.swap_chain.GetBuffer::<ID3D11Texture2D>(0) }
                    });
                    match ok {
                        Ok(bb) => {
                            v.back_buffer = Some(bb);
                            true
                        }
                        Err(_) => false,
                    }
                } else {
                    false
                };

                if resized {
                    self.present_current_video_frame(true);
                } else if let Some(orig) = self.current_path.clone() {
                    let play = self.playback_path.clone().unwrap_or_else(|| orig.clone());
                    let _ = self.load_video_inner(&orig, &play, true, self.muted, true, None);
                }
            }
            Mode::Ambient => {
                self.ambient.resize(width, height);
                self.repaint();
            }
            Mode::Shader => {
                if let Some(sh) = self.shader.as_mut() {
                    let _ = sh.resize(width, height);
                    let _ = sh.repaint(self.shader_params);
                }
            }
        }
        Ok(())
    }

    pub fn set_fit_mode(&mut self, fit: FitMode) {
        if self.fit_mode == fit {
            return;
        }
        self.fit_mode = fit;
        match self.mode {
            Mode::Image => {
                if let Some(p) = self.current_path.clone() {
                    let _ = self.load_image(&p);
                }
            }
            Mode::Video => {
                if let Some(sr) = self.sr_video.as_mut() {
                    let _ = sr.present_next_frame(fit, self.speed);
                } else {
                    self.present_current_video_frame(true);
                }
            }
            Mode::Ambient | Mode::Shader => {}
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        // Switching mute state swaps between ultra-lean SourceReader (muted) and
        // IMFMediaEngine (unmuted with audio), preserving playback position.
        let need_swap = (!muted && self.sr_video.is_some())
            || (muted && self.video.is_some() && self.sr_video.is_none())
            || self.video.as_ref().is_some_and(|v| !muted && v.force_muted);
        if need_swap {
            let seek = self.current_video_pos();
            if let (Some(orig), Some(play)) =
                (self.current_path.clone(), self.playback_path.clone())
            {
                if self
                    .load_video_inner(&orig, &play, true, muted, true, seek)
                    .is_err()
                {
                    let _ = self.load_video_inner(&orig, &play, true, !muted, true, seek);
                } else if self.paused && self.sr_video.is_none() {
                    self.present_current_video_frame(true);
                }
            }
            trim_working_set();
            return;
        }
        if let Some(v) = &self.video {
            // SAFETY: `v.engine` is a live Media Engine instance on the owning thread.
            unsafe {
                let _ = v.engine.SetMuted(muted);
            }
        }
    }

    pub fn set_volume(&mut self, volume: f64) {
        if !volume.is_finite() {
            return;
        }
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(v) = &self.video {
            // SAFETY: `v.engine` is a live Media Engine instance on the owning thread.
            unsafe {
                let _ = v.engine.SetVolume(self.volume);
            }
        }
    }

    pub fn set_speed(&mut self, speed: f64) {
        if !speed.is_finite() {
            return;
        }
        self.speed = speed.clamp(0.25, 2.0);
        if let Some(v) = &self.video {
            // SAFETY: `v.engine` is a live Media Engine instance on the owning thread.
            unsafe {
                let _ = v.engine.SetDefaultPlaybackRate(self.speed);
                let _ = v.engine.SetPlaybackRate(self.speed);
            }
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if let Some(sr) = self.sr_video.as_mut() {
            if !paused {
                sr.reset_clock();
            }
        }
        if let Some(v) = &self.video {
            unsafe {
                if paused {
                    let _ = v.engine.Pause();
                } else {
                    let _ = v.engine.Play();
                }
            }
        }
    }

    pub fn set_ambient_preset(&mut self, preset: AmbientPreset) {
        let need_canvas = self.ambient.d2d.is_none() && self.ambient.gdi.is_none();
        self.sr_video = None;
        self.video = None;
        self.shader = None;
        self.shader_id = None;
        self.image_bmp = None;
        self.current_path = None;
        self.playback_path = None;
        self.preset = preset;
        self.mode = Mode::Ambient;
        if need_canvas {
            self.ambient = AmbientCanvas::new(self.hwnd, self.width, self.height);
        }
        self.repaint();
        trim_working_set();
    }

    pub fn load_builtin_shader(&mut self, id: &str) -> Result<()> {
        let Some(def) = crate::shaders_builtin::find_builtin_shader(id) else {
            return Err(Error::from(E_FAIL));
        };
        let full = crate::shaders_builtin::build_full_hlsl(def.hlsl);
        self.load_shader_source(&full, Some(def.id.to_string()), None)
    }

    fn load_shader_file(&mut self, path: &Path) -> Result<()> {
        let src = crate::shader::load_hlsl_source_from_file(path).map_err(|e| {
            self.log(&format!("shader load error: {e}"));
            Error::from(E_FAIL)
        })?;
        self.load_shader_source(&src, None, Some(path.to_path_buf()))
    }

    fn load_shader_source(
        &mut self,
        source: &str,
        builtin_id: Option<String>,
        file_path: Option<PathBuf>,
    ) -> Result<()> {
        // Release previous DXGI swap chains before creating the new shader swap chain.
        self.sr_video = None;
        self.video = None;
        self.shader = None;
        self.ambient.release();
        self.image_bmp = None;

        let mut backend =
            crate::shader::ShaderBackend::new(self.hwnd, self.width, self.height, source).map_err(
                |e| {
                    self.log(&format!("ShaderBackend::new error: {e}"));
                    Error::from(E_FAIL)
                },
            )?;
        let _ = backend.repaint(self.shader_params);
        self.shader = Some(backend);
        self.shader_id = builtin_id;
        self.current_path = file_path;
        self.playback_path = None;
        self.mode = Mode::Shader;
        trim_working_set();
        Ok(())
    }

    pub fn load_wallpaper(&mut self, path: &Path) -> Result<()> {
        if self.debug_log {
            self.log(&format!("load_wallpaper: {}", path.display()));
        }
        let res = if is_shader_path(path) {
            self.load_shader_file(path)
        } else if is_video_path(path) {
            self.load_video(path)
        } else {
            self.load_image(path)
        };
        if let Err(ref e) = res {
            if self.debug_log {
                self.log(&format!("load_wallpaper ERROR: {e:?}"));
            }
        }
        res
    }

    pub fn load_image(&mut self, path: &Path) -> Result<()> {
        // Construct the new bitmap BEFORE tearing down the active wallpaper so errors
        // keep the previous wallpaper visible.
        let bmp = load_image_dib(self.hwnd, path, self.width, self.height, self.fit_mode)?;
        self.sr_video = None;
        self.video = None;
        self.shader = None;
        self.shader_id = None;
        self.ambient.release();
        self.image_bmp = Some(bmp);
        self.current_path = Some(path.to_path_buf());
        self.playback_path = None;
        self.mode = Mode::Image;
        self.repaint();
        trim_working_set();
        Ok(())
    }

    pub fn load_video(&mut self, path: &Path) -> Result<()> {
        let play_path = crate::cache::existing_cached_video(path, self.width, self.height)
            .unwrap_or_else(|| path.to_path_buf());
        self.load_video_inner(path, &play_path, true, self.muted, true, None)
    }

    pub fn swap_to_cached_video(&mut self, orig_path: &Path, cached_path: &Path) -> bool {
        if self.mode != Mode::Video {
            return false;
        }
        let matches = self
            .current_path
            .as_deref()
            .is_some_and(|p| crate::config::eq_path(p, orig_path));
        if !matches || !cached_path.is_file() {
            return false;
        }
        let seek = self.current_video_pos();
        if self
            .load_video_inner(orig_path, cached_path, true, self.muted, true, seek)
            .is_ok()
        {
            if self.paused && self.sr_video.is_none() {
                self.present_current_video_frame(true);
            }
            trim_working_set();
            true
        } else {
            // Cached clip failed to load; restore original source so desktop never stays blank.
            let _ = self.load_video_inner(orig_path, orig_path, true, self.muted, true, seek);
            false
        }
    }

    pub fn needs_transcode_cache(&self) -> Option<(PathBuf, u32, u32)> {
        if self.mode != Mode::Video {
            return None;
        }
        let orig = self.current_path.as_ref()?;
        let play = self.playback_path.as_ref()?;
        if !crate::config::eq_path(orig, play) {
            return None;
        }
        if crate::cache::existing_cached_video(orig, self.width, self.height).is_some() {
            return None;
        }
        Some((orig.clone(), self.width, self.height))
    }

    fn load_video_inner(
        &mut self,
        orig_path: &Path,
        play_path: &Path,
        prefer_nv12: bool,
        force_mute: bool,
        allow_flip: bool,
        pending_seek: Option<f64>,
    ) -> Result<()> {
        // DXGI forbids two swap chains on the same HWND, so drop the previous video/shader
        // backends before creating the new swap chain.
        self.sr_video = None;
        self.video = None;
        self.shader = None;
        self.shader_id = None;

        // Fast path: when muted, use ultra-lean hardware IMFSourceReader + D3D11 VideoProcessorBlt
        // (~50–90 MB lower RAM than IMFMediaEngine, zero audio graph/WASAPI).
        if force_mute && prefer_nv12 {
            if let Ok(sr) = crate::video_sr::SourceReaderVideo::open(
                self.hwnd,
                play_path,
                self.width,
                self.height,
                self.fit_mode,
                self.speed,
                allow_flip,
                pending_seek,
                self.debug_log,
            ) {
                self.image_bmp = None;
                self.ambient.release();
                self.sr_video = Some(sr);
                self.current_path = Some(orig_path.to_path_buf());
                self.playback_path = Some(play_path.to_path_buf());
                self.mode = Mode::Video;
                trim_working_set();
                return Ok(());
            } else if self.debug_log {
                self.log("sr_video unavailable; falling back to IMFMediaEngine");
            }
        }

        let mf_guard = MfGuard::init()?;

        // Open the file byte stream directly (Windows OS page cache keeps hot clips in RAM
        // without duplicating private commit via `SHCreateMemStream`).
        let ext = play_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp4")
            .to_ascii_lowercase();
        let mime_hint = format!("media.{ext}");
        let byte_stream = open_video_byte_stream(play_path)?;

        let (device, _context, has_video_support) = create_d3d11_device()?;

        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            // SAFETY: Device was just created on this thread.
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }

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

        let (swap_chain, using_flip) =
            create_swap_chain(&device, self.hwnd, self.width, self.height, allow_flip)?;
        // SAFETY: Swap chain was just created with valid dimensions.
        let back_buffer: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0)? };

        let events = Arc::new(EngineEvents::default());
        let notify: IMFMediaEngineNotify = MediaNotify {
            events: Arc::clone(&events),
        }
        .into();

        // Only attempt NV12 when D3D11 video support is confirmed; fall back cleanly to BGRA.
        let try_nv12 = prefer_nv12 && has_video_support;
        let (engine, using_nv12) = if try_nv12 {
            match create_media_engine(&dxgi_manager, &notify, true, force_mute) {
                Ok(e) => (e, true),
                Err(_) => (
                    create_media_engine(&dxgi_manager, &notify, false, force_mute)?,
                    false,
                ),
            }
        } else {
            (
                create_media_engine(&dxgi_manager, &notify, false, force_mute)?,
                false,
            )
        };
        // Wrap immediately so any `?` below calls `Shutdown()` before `mf_guard` drops.
        let mut engine_guard = EngineGuard(Some(engine));
        let engine = engine_guard.0.as_ref().ok_or_else(|| Error::from(E_FAIL))?;

        if self.debug_log {
            self.log(&format!(
                "video load: nv12={using_nv12} flip={using_flip} force_mute={force_mute} play_path={} (hint={mime_hint})",
                play_path.display()
            ));
        }

        // SAFETY: `engine` is freshly created and guarded by `engine_guard`.
        unsafe {
            let _ = engine.SetPreload(MF_MEDIA_ENGINE_PRELOAD_METADATA);
            engine.SetLoop(true)?;
            engine.SetMuted(self.muted)?;
            engine.SetVolume(self.volume)?;
            let _ = engine.SetDefaultPlaybackRate(self.speed);

            let engine_ex: IMFMediaEngineEx = engine.cast()?;
            engine_ex.SetSourceFromByteStream(&byte_stream, &BSTR::from(mime_hint.as_str()))?;
            let _ = engine.SetPlaybackRate(self.speed);

            if let Some(t) = pending_seek.filter(|t| t.is_finite() && *t > 0.0) {
                let _ = engine.SetCurrentTime(t);
            }

            if !self.paused {
                let play_res = engine.Play();
                if self.debug_log {
                    self.log(&format!("video Play(): {play_res:?}"));
                }
            }
        }

        let engine = engine_guard.0.take().ok_or_else(|| Error::from(E_FAIL))?;
        self.image_bmp = None;
        self.ambient.release();
        self.video = Some(VideoBackend {
            engine,
            _notify_keepalive: notify,
            back_buffer: Some(back_buffer),
            swap_chain,
            _device: device,
            events,
            video_size: (0, 0),
            frames_presented: 0,
            using_nv12,
            using_flip,
            force_muted: force_mute,
            pending_seek: pending_seek.filter(|t| t.is_finite() && *t > 0.0),
            _mf_guard: mf_guard,
        });
        self.current_path = Some(orig_path.to_path_buf());
        self.playback_path = Some(play_path.to_path_buf());
        self.mode = Mode::Video;
        trim_working_set();
        Ok(())
    }

    pub fn tick(&mut self) {
        if self.paused {
            return;
        }
        match self.mode {
            Mode::Video => {
                if let Some(sr) = self.sr_video.as_mut() {
                    if let Err(e) = sr.tick(self.fit_mode, self.speed) {
                        if self.debug_log {
                            write_debug_log(
                                true,
                                &format!("sr_video tick err: {e:?}, falling back to MediaEngine"),
                            );
                        }
                        let seek = sr.position_secs();
                        if let Some(orig) = self.current_path.clone() {
                            let play = self.playback_path.clone().unwrap_or_else(|| orig.clone());
                            let _ =
                                self.load_video_inner(&orig, &play, false, self.muted, true, seek);
                        }
                    }
                } else {
                    self.present_current_video_frame(false);
                }
            }
            Mode::Ambient => self.render_ambient_hdc(None),
            Mode::Shader => {
                if let Some(sh) = self.shader.as_mut() {
                    let _ = sh.tick(self.monitor_rect, self.shader_params);
                }
            }
            Mode::Image => {}
        }
    }

    pub fn repaint(&mut self) {
        self.repaint_hdc(None);
    }

    pub fn repaint_hdc(&mut self, paint_dc: Option<HDC>) {
        match self.mode {
            Mode::Image => {
                if let Some(bmp) = &self.image_bmp {
                    unsafe {
                        let (hdc, should_release) = match paint_dc {
                            Some(dc) => (dc, false),
                            None => (GetDC(self.hwnd), true),
                        };
                        if !hdc.0.is_null() {
                            let _ =
                                BitBlt(hdc, 0, 0, bmp.width, bmp.height, bmp.mem_dc, 0, 0, SRCCOPY);
                            if should_release {
                                ReleaseDC(self.hwnd, hdc);
                            }
                        }
                    }
                }
            }
            Mode::Ambient => self.render_ambient_hdc(paint_dc),
            Mode::Shader => {
                if let Some(sh) = self.shader.as_mut() {
                    let _ = sh.repaint(self.shader_params);
                }
            }
            Mode::Video => {}
        }
    }

    fn present_current_video_frame(&mut self, force: bool) {
        let debug_log = self.debug_log;
        let width = self.width;
        let height = self.height;
        let fit_mode = self.fit_mode;
        let paused = self.paused;
        let mut log_msg: Option<String> = None;

        let mut need_bgra_fallback = false;
        let mut need_discard_fallback = false;
        let fallback_force_mute;
        let fallback_allow_flip;
        {
            let Some(v) = self.video.as_mut() else {
                return;
            };
            fallback_force_mute = v.force_muted;
            fallback_allow_flip = v.using_flip;

            let became_ready = v.events.ready.swap(false, Ordering::AcqRel);
            if became_ready {
                if let Some(t) = v.pending_seek.take() {
                    if t.is_finite() && t > 0.0 {
                        // SAFETY: Media Engine metadata/canplay has fired so seek applies reliably.
                        unsafe {
                            let _ = v.engine.SetCurrentTime(t);
                        }
                    }
                }
            }
            if became_ready || v.video_size == (0, 0) {
                let mut vw = 0u32;
                let mut vh = 0u32;
                if unsafe { v.engine.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)) }.is_ok()
                    && vw > 0
                    && vh > 0
                {
                    if v.video_size != (vw, vh) {
                        log_msg = Some(format!("video native size: {vw}x{vh}"));
                    }
                    v.video_size = (vw, vh);
                }
            }

            if v.events.ended.swap(false, Ordering::AcqRel) && !paused {
                unsafe {
                    let _ = v.engine.SetCurrentTime(0.0);
                    let _ = v.engine.Play();
                }
            }

            if v.events.error.swap(false, Ordering::AcqRel) {
                let p2 = v.events.error_param.load(Ordering::Acquire);
                log_msg = Some(format!("video ERROR event param2=0x{p2:08X}"));
            }

            let mut pts: i64 = 0;
            // SAFETY: Direct vtable call checks exact `S_OK` vs `S_FALSE` (`windows-rs` maps both to `Ok`).
            let hr = unsafe {
                (Interface::vtable(&v.engine).OnVideoStreamTick)(
                    Interface::as_raw(&v.engine),
                    &mut pts,
                )
            };
            let has_new_frame = hr == S_OK;
            if !has_new_frame && !force {
                if let Some(m) = log_msg {
                    write_debug_log(debug_log, &m);
                }
                return;
            }

            let (src_norm, dst_rect) = compute_video_rects(v.video_size, (width, height), fit_mode);
            let border = MFARGB {
                rgbBlue: 0,
                rgbGreen: 0,
                rgbRed: 0,
                rgbAlpha: 255,
            };

            let Some(back_buffer) = v.back_buffer.as_ref() else {
                return;
            };
            let transferred = unsafe {
                v.engine
                    .TransferVideoFrame(back_buffer, Some(&src_norm), &dst_rect, Some(&border))
            };
            if transferred.is_ok() {
                let phr = unsafe { v.swap_chain.Present(0, DXGI_PRESENT(0)) };
                if phr.is_err() && v.frames_presented == 0 && v.using_flip {
                    need_discard_fallback = true;
                    if debug_log {
                        log_msg = Some(format!(
                            "FLIP_DISCARD Present err 0x{:08X}, falling back to DISCARD",
                            phr.0
                        ));
                    }
                } else {
                    v.frames_presented += 1;
                    if debug_log && (v.frames_presented == 1 || v.frames_presented % 60 == 0) {
                        log_msg = Some(format!(
                            "video frame #{} pts={} present=0x{:08X} size={}x{} nv12={} flip={} force_mute={}",
                            v.frames_presented,
                            pts,
                            phr.0,
                            v.video_size.0,
                            v.video_size.1,
                            v.using_nv12,
                            v.using_flip,
                            v.force_muted
                        ));
                    }
                }
            } else if v.frames_presented == 0 && v.using_nv12 {
                // Runtime fallback if driver refuses NV12 -> BGRA TransferVideoFrame.
                need_bgra_fallback = true;
                if debug_log {
                    log_msg = Some(format!(
                        "NV12 TransferVideoFrame err, falling back to BGRA: {transferred:?}"
                    ));
                }
            } else if debug_log {
                log_msg = Some(format!("TransferVideoFrame err: {transferred:?}"));
            }
        }

        if let Some(m) = log_msg {
            write_debug_log(debug_log, &m);
        }
        if need_discard_fallback {
            if let Some(orig) = self.current_path.clone() {
                let play = self.playback_path.clone().unwrap_or_else(|| orig.clone());
                let _ = self.load_video_inner(&orig, &play, true, fallback_force_mute, false, None);
            }
        } else if need_bgra_fallback {
            if let Some(orig) = self.current_path.clone() {
                let play = self.playback_path.clone().unwrap_or_else(|| orig.clone());
                let _ = self.load_video_inner(
                    &orig,
                    &play,
                    false,
                    fallback_force_mute,
                    fallback_allow_flip,
                    None,
                );
            }
        }
    }

    fn render_ambient_hdc(&mut self, paint_dc: Option<HDC>) {
        let t = self.start_time.elapsed().as_secs_f32() * 0.35;
        let preset = self.preset;
        self.ambient.draw_to(paint_dc, preset, t);
    }

    fn log(&self, msg: &str) {
        write_debug_log(self.debug_log, msg);
    }
}

pub(crate) fn write_debug_log(enabled: bool, msg: &str) {
    if !enabled {
        return;
    }
    let path = std::env::temp_dir().join("litepaper_debug.log");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{msg}");
    }
}

pub fn is_shader_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("hlsl"))
}

pub fn is_video_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "mkv" | "mov" | "wmv" | "avi" | "webm" | "m4v" | "mpg" | "mpeg"
    )
}

pub fn is_supported_media_path(path: &Path) -> bool {
    if is_video_path(path) || is_shader_path(path) {
        return true;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "tif" | "tiff" | "ico"
    )
}

/// Decodes a center-cropped BGRA thumbnail for images (WIC), videos (MF), or shaders (D3D11).
pub fn load_media_thumb_bgra(path: &Path, dst_w: u32, dst_h: u32) -> Option<Vec<u8>> {
    if is_shader_path(path) {
        let src = crate::shader::load_hlsl_source_from_file(path).ok()?;
        let mut frames = crate::shader::render_shader_frames_bgra(
            &src,
            dst_w,
            dst_h,
            1,
            crate::shader::ShaderParams::default(),
        )?;
        frames.pop()
    } else if is_video_path(path) {
        extract_video_thumb_bgra(path, dst_w, dst_h)
    } else {
        load_image_bgra_thumb(path, dst_w, dst_h)
    }
}

pub(crate) fn open_video_byte_stream(play_path: &Path) -> Result<IMFByteStream> {
    let clean_path = canonical_win_path(play_path);
    let wide_path = HSTRING::from(clean_path.as_str());
    // SAFETY: `MFStartup` is active in caller; `wide_path` stays live for the call.
    unsafe {
        MFCreateFile(
            MF_ACCESSMODE_READ,
            MF_OPENMODE_FAIL_IF_NOT_EXIST,
            MF_FILEFLAGS_NONE,
            &wide_path,
        )
    }
}

fn create_media_engine(
    dxgi_manager: &IMFDXGIDeviceManager,
    notify: &IMFMediaEngineNotify,
    low_mem_nv12: bool,
    force_mute: bool,
) -> Result<IMFMediaEngine> {
    let mut attrs: Option<IMFAttributes> = None;
    // SAFETY: Caller keeps `MfGuard` alive while creating the engine.
    unsafe {
        MFCreateAttributes(&mut attrs, 4)?;
    }
    let attrs = attrs.ok_or_else(|| Error::from(E_FAIL))?;
    let fmt = if low_mem_nv12 {
        DXGI_FORMAT_NV12
    } else {
        DXGI_FORMAT_B8G8R8A8_UNORM
    };
    // SAFETY: `attrs`, `dxgi_manager`, and `notify` are live COM objects.
    unsafe {
        attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, dxgi_manager)?;
        attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, notify)?;
        attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, fmt.0 as u32)?;
        let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
    }
    // SAFETY: COM/OLE and MF are initialized on this thread.
    let factory: IMFMediaEngineClassFactory =
        unsafe { CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)? };
    // Real-time mode keeps the decode queue shallow for looping 4K wallpaper videos.
    let mute_flag = if force_mute {
        MF_MEDIA_ENGINE_FORCEMUTE.0 as u32
    } else {
        0
    };
    let flags = MF_MEDIA_ENGINE_REAL_TIME_MODE.0 as u32 | mute_flag;
    // SAFETY: `attrs` is valid; fallback drops real-time flag while preserving `FORCEMUTE`.
    unsafe {
        factory
            .CreateInstance(flags, &attrs)
            .or_else(|_| factory.CreateInstance(mute_flag, &attrs))
    }
}

fn mean_luma_bgra(bgra: &[u8]) -> u32 {
    let pixel_count = bgra.len() / 4;
    if pixel_count == 0 {
        return 0;
    }
    let mut sum = 0u64;
    let mut samples = 0u64;
    let mut i = 0usize;
    while i < pixel_count {
        let base = i * 4;
        let b = bgra[base] as u64;
        let g = bgra[base + 1] as u64;
        let r = bgra[base + 2] as u64;
        sum += (b + 2 * g + r) >> 2;
        samples += 1;
        i += 16;
    }
    (sum / samples) as u32
}

unsafe fn decode_video_sample_bgra(
    sample: &IMFSample,
    src_w: u32,
    src_h: u32,
    row_bytes: usize,
    dst_w: u32,
    dst_h: u32,
) -> Option<Vec<u8>> {
    // Use GetBufferByIndex(0) first so IMF2DBuffer::Lock2D preserves the true hardware pitch
    // (ConvertToContiguousBuffer strips 2D pitch info on odd-width H.264 frames like 1918x1074).
    let buffer = sample
        .GetBufferByIndex(0)
        .or_else(|_| sample.ConvertToContiguousBuffer())
        .ok()?;

    // Prefer IMF2DBuffer::Lock2D for exact hardware-aligned row pitch (fixes odd widths
    // like 1918px H.264 where pitch is padded to 1920*4 bytes).
    if let Ok(buf2d) = buffer.cast::<IMF2DBuffer>() {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut pitch: i32 = 0;
        if buf2d.Lock2D(&mut ptr, &mut pitch).is_ok() && !ptr.is_null() && pitch != 0 {
            let abs_stride = pitch.unsigned_abs() as usize;
            let res = (|| -> Option<Vec<u8>> {
                if abs_stride < row_bytes {
                    return None;
                }
                let last_row = (src_h as usize - 1).checked_mul(abs_stride)?;
                let total = last_row.checked_add(row_bytes)?;
                // SAFETY: `Lock2D` guarantees `ptr` points to row 0 and stepping by
                // `pitch` for `src_h - 1` rows remains within the locked 2D surface.
                // For negative pitch, `ptr - last_row` is the lowest valid byte address.
                let base = if pitch > 0 { ptr } else { ptr.sub(last_row) };
                let src = std::slice::from_raw_parts(base, total);
                let scaled = scale_crop_bgra(src, src_w, src_h, pitch as isize, dst_w, dst_h);
                if scaled.is_empty() {
                    None
                } else {
                    Some(scaled)
                }
            })();
            let _ = buf2d.Unlock2D();
            return res;
        }
    }

    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len: u32 = 0;
    buffer.Lock(&mut ptr, None, Some(&mut len)).ok()?;
    let len_usize = len as usize;
    // Hardware H.264/HEVC decoders align BOTH width and height up to 16px macroblocks
    // (e.g. 1918x1074 is stored inside a 1920x1088 buffer: 8,355,840 bytes).
    let aligned_stride = ((src_w + 15) & !15) as usize * 4;
    let aligned_h = ((src_h + 15) & !15) as usize;
    let is_aligned = aligned_stride
        .checked_mul(aligned_h)
        .is_some_and(|n| len_usize == n)
        || aligned_stride
            .checked_mul(src_h as usize)
            .is_some_and(|n| len_usize == n);
    let stride = if is_aligned {
        aligned_stride
    } else {
        row_bytes
    };
    let expected = (src_h as usize - 1)
        .checked_mul(stride)
        .and_then(|v| v.checked_add(row_bytes));
    let res = match (expected, isize::try_from(stride).ok()) {
        (Some(exp), Some(stride_isize)) if len_usize >= exp && !ptr.is_null() => {
            // SAFETY: `Lock` succeeded with `len_usize >= exp` and non-null `ptr`.
            let src = std::slice::from_raw_parts(ptr, exp);
            let scaled = scale_crop_bgra(src, src_w, src_h, stride_isize, dst_w, dst_h);
            if scaled.is_empty() {
                None
            } else {
                Some(scaled)
            }
        }
        _ => None,
    };
    let _ = buffer.Unlock();
    res
}

/// Extracts a real decoded frame from a video file (supports Vietnamese/Unicode paths).
fn extract_video_thumb_bgra(path: &Path, dst_w: u32, dst_h: u32) -> Option<Vec<u8>> {
    let _mf = MfGuard::init().ok()?;
    let clean = canonical_win_path(path);
    let wide = HSTRING::from(clean.as_str());

    unsafe {
        let byte_stream: IMFByteStream = MFCreateFile(
            MF_ACCESSMODE_READ,
            MF_OPENMODE_FAIL_IF_NOT_EXIST,
            MF_FILEFLAGS_NONE,
            &wide,
        )
        .ok()?;

        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1).ok()?;
        let attrs = attrs?;
        attrs
            .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
            .ok()?;

        let reader: IMFSourceReader =
            MFCreateSourceReaderFromByteStream(&byte_stream, &attrs).ok()?;

        let out_type: IMFMediaType = MFCreateMediaType().ok()?;
        out_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .ok()?;
        out_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .ok()?;
        reader
            .SetCurrentMediaType(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                None,
                &out_type,
            )
            .ok()?;

        let current_type: IMFMediaType = reader
            .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
            .ok()?;
        let packed = current_type.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
        let src_w = (packed >> 32) as u32;
        let src_h = (packed & 0xFFFF_FFFF) as u32;
        if !is_safe_image_dims(src_w, src_h) {
            return None;
        }
        let row_bytes = (src_w as usize).checked_mul(4)?;

        const MAX_THUMB_FRAMES: usize = 20;
        const MAX_EMPTY_SAMPLES: usize = 8;
        const DARK_FRAME_LUMA_THRESHOLD: u32 = 10;

        let dw = dst_w.max(1);
        let dh = dst_h.max(1);
        let mut fallback: Option<Vec<u8>> = None;
        let mut decoded = 0usize;
        let mut empty_samples = 0usize;

        // Decode up to 20 frames, skipping nearly-black fade-in intro frames.
        while decoded < MAX_THUMB_FRAMES && empty_samples < MAX_EMPTY_SAMPLES {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut s: Option<IMFSample> = None;
            if reader
                .ReadSample(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut s),
                )
                .is_err()
            {
                break;
            }
            let Some(sample) = s else {
                empty_samples += 1;
                continue;
            };
            decoded += 1;
            let Some(scaled) = decode_video_sample_bgra(&sample, src_w, src_h, row_bytes, dw, dh)
            else {
                continue;
            };
            if mean_luma_bgra(&scaled) >= DARK_FRAME_LUMA_THRESHOLD {
                return Some(scaled);
            }
            if fallback.is_none() {
                fallback = Some(scaled);
            }
        }
        fallback
    }
}

/// Fast bilinear center-crop scaler from BGRA source (with signed row stride) to BGRA thumbnail.
/// Negative `src_stride` reads bottom-up buffers in place where row 0 lives at the end of `src`.
fn scale_crop_bgra(src: &[u8], sw: u32, sh: u32, src_stride: isize, dw: u32, dh: u32) -> Vec<u8> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src_stride == 0 {
        return Vec::new();
    }
    let Some(row_bytes) = (sw as usize).checked_mul(4) else {
        return Vec::new();
    };
    let abs_stride = src_stride.unsigned_abs();
    if abs_stride < row_bytes {
        return Vec::new();
    }
    let Some(last_row) = (sh as usize - 1).checked_mul(abs_stride) else {
        return Vec::new();
    };
    let Some(min_src_len) = last_row.checked_add(row_bytes) else {
        return Vec::new();
    };
    if src.len() < min_src_len {
        return Vec::new();
    }
    let Some(out_len) = (dw as usize)
        .checked_mul(dh as usize)
        .and_then(|p| p.checked_mul(4))
    else {
        return Vec::new();
    };

    let sa = sw as f32 / sh as f32;
    let da = dw as f32 / dh as f32;
    let (cw, ch, cx, cy) = if sa > da {
        let cw = sh as f32 * da;
        (cw, sh as f32, (sw as f32 - cw) * 0.5, 0.0)
    } else {
        let ch = sw as f32 / da;
        (sw as f32, ch, 0.0, (sh as f32 - ch) * 0.5)
    };

    let dwi = dw as usize;
    let max_x = (sw - 1) as usize;
    let max_y = (sh - 1) as usize;

    // Precompute horizontal sampling coordinates & weights once outside the `y` loop.
    let mut x0s = Vec::with_capacity(dwi);
    let mut x1s = Vec::with_capacity(dwi);
    let mut fxs = Vec::with_capacity(dwi);
    let inv_dw = 1.0 / dw as f32;
    for x in 0..dw {
        let sx = (cx + (x as f32 + 0.5) * inv_dw * cw).clamp(0.0, max_x as f32);
        let x0 = sx.floor() as usize;
        x0s.push(x0 * 4);
        x1s.push((x0 + 1).min(max_x) * 4);
        fxs.push(sx - x0 as f32);
    }

    let row_offset = |y: usize| -> usize {
        if src_stride > 0 {
            y * abs_stride
        } else {
            last_row - y * abs_stride
        }
    };

    let mut out = vec![0u8; out_len];
    let inv_dh = 1.0 / dh as f32;
    for y in 0..dh {
        let sy = (cy + (y as f32 + 0.5) * inv_dh * ch).clamp(0.0, max_y as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(max_y);
        let fy = sy - y0 as f32;
        let inv_fy = 1.0 - fy;
        let r0 = row_offset(y0);
        let r1 = row_offset(y1);
        let dst_row = y as usize * dwi * 4;

        for x in 0..dwi {
            let ox0 = x0s[x];
            let ox1 = x1s[x];
            let fx = fxs[x];
            let inv_fx = 1.0 - fx;

            let i00 = r0 + ox0;
            let i10 = r0 + ox1;
            let i01 = r1 + ox0;
            let i11 = r1 + ox1;
            let di = dst_row + x * 4;

            for c in 0..3 {
                let top = src[i00 + c] as f32 * inv_fx + src[i10 + c] as f32 * fx;
                let bot = src[i01 + c] as f32 * inv_fx + src[i11 + c] as f32 * fx;
                out[di + c] = (top * inv_fy + bot * fy).clamp(0.0, 255.0) as u8;
            }
            out[di + 3] = 255;
        }
    }
    out
}

/// Decodes a center-cropped BGRA thumbnail using WIC for the Hub preview & Library grid.
fn load_image_bgra_thumb(path: &Path, dst_w: u32, dst_h: u32) -> Option<Vec<u8>> {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    let dst_stride = dst_w.checked_mul(4)?;
    let out_len = (dst_stride as usize).checked_mul(dst_h as usize)?;

    let factory = get_wic_factory().ok()?;
    let wide_path = HSTRING::from(path.as_os_str());
    // SAFETY: COM/OLE initialized by `ComRuntime`; `wide_path` stays alive during the call.
    let decoder = unsafe {
        factory
            .CreateDecoderFromFilename(&wide_path, None, GENERIC_READ, WICDecodeMetadataCacheOnLoad)
            .ok()?
    };
    let frame = unsafe { decoder.GetFrame(0).ok()? };
    let mut src_w = 0u32;
    let mut src_h = 0u32;
    unsafe {
        frame.GetSize(&mut src_w, &mut src_h).ok()?;
    }
    if !is_safe_image_dims(src_w, src_h) {
        return None;
    }
    let src_w = src_w.max(1);
    let src_h = src_h.max(1);

    let (clip_rect, scale_w, scale_h, _, _) =
        compute_source_crop_and_dest(src_w, src_h, dst_w, dst_h, FitMode::Fill);

    let converter =
        build_wic_bgra_converter(&factory, &frame, src_w, src_h, clip_rect, scale_w, scale_h)
            .ok()?;

    let mut out = vec![0u8; out_len];
    // SAFETY: `out` holds `dst_stride * dst_h` writable bytes matching `scale_w x scale_h`.
    unsafe {
        converter
            .CopyPixels(std::ptr::null(), dst_stride, &mut out)
            .ok()?;
    }
    // Ensure opaque alpha for Direct2D premultiplied bitmap creation.
    let mut i = 3;
    while i < out.len() {
        out[i] = 255;
        i += 4;
    }
    Some(out)
}

fn canonical_win_path(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        s.into_owned()
    }
}

pub(crate) fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext, bool)> {
    let flags_list = [
        (
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            true,
        ),
        (D3D11_CREATE_DEVICE_BGRA_SUPPORT, false),
    ];
    let mut last_err = None;
    for (flags, has_video_support) in flags_list {
        let mut device = None;
        let mut context = None;
        let res = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        match res {
            Ok(()) => {
                if let (Some(d), Some(c)) = (device, context) {
                    return Ok((d, c, has_video_support));
                }
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| Error::from(E_FAIL)))
}

pub(crate) fn create_swap_chain(
    device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
    allow_flip: bool,
) -> Result<(IDXGISwapChain1, bool)> {
    let dxgi_device: IDXGIDevice = device.cast()?;
    let adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter()? };
    let factory: IDXGIFactory2 = unsafe { adapter.GetParent()? };

    if allow_flip {
        let flip_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        // SAFETY: Valid D3D11 device, live HWND, and non-zero swap chain dimensions.
        if let Ok(sc) =
            unsafe { factory.CreateSwapChainForHwnd(device, hwnd, &flip_desc, None, None) }
        {
            return Ok((sc, true));
        }
    }

    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_UNSPECIFIED,
        Flags: 0,
    };

    // SAFETY: Fallback to `DISCARD` swap effect when `FLIP_DISCARD` is unsupported.
    let sc = unsafe { factory.CreateSwapChainForHwnd(device, hwnd, &desc, None, None)? };
    Ok((sc, false))
}

fn compute_video_rects(
    src_size: (u32, u32),
    dst_size: (u32, u32),
    fit: FitMode,
) -> (MFVideoNormalizedRect, RECT) {
    let (sw, sh) = src_size;
    let (dw, dh) = (dst_size.0.max(1) as i32, dst_size.1.max(1) as i32);
    let full_dst = RECT {
        left: 0,
        top: 0,
        right: dw,
        bottom: dh,
    };
    let full_src = MFVideoNormalizedRect {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
    };

    if sw == 0 || sh == 0 || fit == FitMode::Stretch {
        return (full_src, full_dst);
    }

    let src_aspect = sw as f32 / sh as f32;
    let dst_aspect = dw as f32 / dh as f32;

    match fit {
        FitMode::Fill => {
            if src_aspect > dst_aspect {
                let norm_w = dst_aspect / src_aspect;
                let left = (1.0 - norm_w) * 0.5;
                (
                    MFVideoNormalizedRect {
                        left,
                        top: 0.0,
                        right: left + norm_w,
                        bottom: 1.0,
                    },
                    full_dst,
                )
            } else {
                let norm_h = src_aspect / dst_aspect;
                let top = (1.0 - norm_h) * 0.5;
                (
                    MFVideoNormalizedRect {
                        left: 0.0,
                        top,
                        right: 1.0,
                        bottom: top + norm_h,
                    },
                    full_dst,
                )
            }
        }
        FitMode::Fit => {
            if src_aspect > dst_aspect {
                let draw_h = ((dw as f32) / src_aspect).round() as i32;
                let top = (dh - draw_h) / 2;
                (
                    full_src,
                    RECT {
                        left: 0,
                        top,
                        right: dw,
                        bottom: top + draw_h,
                    },
                )
            } else {
                let draw_w = ((dh as f32) * src_aspect).round() as i32;
                let left = (dw - draw_w) / 2;
                (
                    full_src,
                    RECT {
                        left,
                        top: 0,
                        right: left + draw_w,
                        bottom: dh,
                    },
                )
            }
        }
        FitMode::Stretch => (full_src, full_dst),
    }
}

fn compute_source_crop_and_dest(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    fit: FitMode,
) -> (WICRect, u32, u32, u32, u32) {
    match fit {
        FitMode::Fill => {
            let src_aspect = src_w as f64 / src_h as f64;
            let dst_aspect = dst_w as f64 / dst_h as f64;
            let rect = if src_aspect > dst_aspect {
                let cw = ((src_h as f64 * dst_aspect).round() as u32).clamp(1, src_w);
                WICRect {
                    X: ((src_w - cw) / 2) as i32,
                    Y: 0,
                    Width: cw as i32,
                    Height: src_h as i32,
                }
            } else {
                let ch = ((src_w as f64 / dst_aspect).round() as u32).clamp(1, src_h);
                WICRect {
                    X: 0,
                    Y: ((src_h - ch) / 2) as i32,
                    Width: src_w as i32,
                    Height: ch as i32,
                }
            };
            (rect, dst_w, dst_h, 0, 0)
        }
        FitMode::Fit | FitMode::Stretch => {
            let (scale_w, scale_h, offset_x, offset_y, _, _) =
                compute_image_layout(src_w, src_h, dst_w, dst_h, fit);
            (
                WICRect {
                    X: 0,
                    Y: 0,
                    Width: src_w as i32,
                    Height: src_h as i32,
                },
                scale_w,
                scale_h,
                offset_x,
                offset_y,
            )
        }
    }
}

fn build_wic_bgra_converter(
    factory: &IWICImagingFactory,
    frame: &windows::Win32::Graphics::Imaging::IWICBitmapFrameDecode,
    src_w: u32,
    src_h: u32,
    clip_rect: WICRect,
    scale_w: u32,
    scale_h: u32,
) -> Result<windows::Win32::Graphics::Imaging::IWICFormatConverter> {
    let needs_clip = clip_rect.X != 0
        || clip_rect.Y != 0
        || clip_rect.Width as u32 != src_w
        || clip_rect.Height as u32 != src_h;

    // Crop source frame BEFORE scaling so extreme aspect-ratio images never allocate
    // huge intermediate scaled bitmaps.
    let source: IWICBitmapSource = if needs_clip {
        // SAFETY: `factory` and `frame` are live WIC objects on the STA thread.
        let clipper = unsafe { factory.CreateBitmapClipper()? };
        unsafe { clipper.Initialize(frame, &clip_rect)? };
        clipper.cast()?
    } else {
        frame.cast()?
    };

    // SAFETY: `source` is a valid bitmap source; target dimensions are >= 1.
    let scaler = unsafe { factory.CreateBitmapScaler()? };
    unsafe {
        scaler.Initialize(&source, scale_w, scale_h, WICBitmapInterpolationModeFant)?;
    }

    let converter = unsafe { factory.CreateFormatConverter()? };
    unsafe {
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
    }
    Ok(converter)
}

fn load_image_dib(
    hwnd: HWND,
    path: &Path,
    dst_w: u32,
    dst_h: u32,
    fit: FitMode,
) -> Result<ImageBitmap> {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    let dst_stride_u32 = dst_w.checked_mul(4).ok_or_else(|| Error::from(E_FAIL))?;
    let dst_len = (dst_stride_u32 as usize)
        .checked_mul(dst_h as usize)
        .ok_or_else(|| Error::from(E_FAIL))?;

    let factory = get_wic_factory()?;

    let wide_path = HSTRING::from(path.as_os_str());
    // SAFETY: COM/OLE initialized by `ComRuntime`; `wide_path` stays alive during the call.
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            &wide_path,
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )?
    };
    let frame = unsafe { decoder.GetFrame(0)? };

    let mut src_w = 0u32;
    let mut src_h = 0u32;
    unsafe {
        frame.GetSize(&mut src_w, &mut src_h)?;
    }
    if !is_safe_image_dims(src_w, src_h) {
        return Err(Error::from(E_FAIL));
    }
    let src_w = src_w.max(1);
    let src_h = src_h.max(1);

    let (clip_rect, scale_w, scale_h, offset_x, offset_y) =
        compute_source_crop_and_dest(src_w, src_h, dst_w, dst_h, fit);
    let converter =
        build_wic_bgra_converter(&factory, &frame, src_w, src_h, clip_rect, scale_w, scale_h)?;

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: dst_w as i32,
            biHeight: -(dst_h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    // SAFETY: Releases `screen_dc` immediately after CreateDIBSection, validates `mem_dc`
    // and `bits` before forming the slice, and cleans up GDI objects on any error.
    unsafe {
        let screen_dc = GetDC(hwnd);
        if screen_dc.0.is_null() {
            return Err(Error::from(E_FAIL));
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.0.is_null() {
            ReleaseDC(hwnd, screen_dc);
            return Err(Error::from(E_FAIL));
        }
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib_res = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(hwnd, screen_dc);
        let bitmap = match dib_res {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(mem_dc);
                return Err(e);
            }
        };
        if bits.is_null() {
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(mem_dc);
            return Err(Error::from(E_FAIL));
        }

        let dst_stride = dst_stride_u32 as usize;
        let final_pixels = std::slice::from_raw_parts_mut(bits as *mut u8, dst_len);

        let copy_res = if fit == FitMode::Fit {
            // Clear letterbox margins only in Fit mode.
            let mut i = 0;
            while i < final_pixels.len() {
                final_pixels[i] = 0;
                final_pixels[i + 1] = 0;
                final_pixels[i + 2] = 0;
                final_pixels[i + 3] = 255;
                i += 4;
            }
            let start = (offset_y as usize) * dst_stride + (offset_x as usize) * 4;
            converter.CopyPixels(std::ptr::null(), dst_stride_u32, &mut final_pixels[start..])
        } else {
            // Fill and Stretch cover the entire DIB; copy straight in with zero clear.
            converter.CopyPixels(std::ptr::null(), dst_stride_u32, final_pixels)
        };

        if let Err(e) = copy_res {
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(mem_dc);
            return Err(e);
        }

        let old_obj = SelectObject(mem_dc, bitmap);
        Ok(ImageBitmap {
            mem_dc,
            bitmap,
            old_obj,
            width: dst_w as i32,
            height: dst_h as i32,
            native_size: (src_w, src_h),
        })
    }
}

fn compute_image_layout(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    fit: FitMode,
) -> (u32, u32, u32, u32, u32, u32) {
    match fit {
        FitMode::Stretch => (dst_w, dst_h, 0, 0, 0, 0),
        FitMode::Fill => {
            let sx = dst_w as f64 / src_w as f64;
            let sy = dst_h as f64 / src_h as f64;
            let s = sx.max(sy);
            let sw = ((src_w as f64 * s).round() as u32).max(dst_w);
            let sh = ((src_h as f64 * s).round() as u32).max(dst_h);
            (sw, sh, 0, 0, (sw - dst_w) / 2, (sh - dst_h) / 2)
        }
        FitMode::Fit => {
            let sx = dst_w as f64 / src_w as f64;
            let sy = dst_h as f64 / src_h as f64;
            let s = sx.min(sy);
            let sw = ((src_w as f64 * s).round() as u32).clamp(1, dst_w);
            let sh = ((src_h as f64 * s).round() as u32).clamp(1, dst_h);
            (sw, sh, (dst_w - sw) / 2, (dst_h - sh) / 2, 0, 0)
        }
    }
}

fn compute_video_interval_ms(native_fps: f64, speed: f64, fps_cap: u32) -> u32 {
    let cap = fps_cap.clamp(10, 120) as f64;
    let eff = (native_fps * speed.clamp(0.25, 2.0)).clamp(10.0, cap);
    (1000.0 / eff).round().clamp(8.0, 100.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_video_interval_ms_tracks_fps_speed_and_cap() {
        assert_eq!(compute_video_interval_ms(24.0, 1.0, 60), 42);
        assert_eq!(compute_video_interval_ms(24.0, 2.0, 60), 21);
        assert_eq!(compute_video_interval_ms(60.0, 1.0, 30), 33);
        assert_eq!(compute_video_interval_ms(120.0, 2.0, 120), 8);
        assert_eq!(compute_video_interval_ms(10.0, 0.25, 60), 100);
    }

    #[test]
    fn scale_crop_bgra_handles_top_down_and_bottom_up_strides() {
        // 2x2 image: top row red/green, bottom row blue/white (BGRA).
        let top_row = [0, 0, 255, 255, 0, 255, 0, 255];
        let bot_row = [255, 0, 0, 255, 255, 255, 255, 255];

        let mut top_down = Vec::new();
        top_down.extend_from_slice(&top_row);
        top_down.extend_from_slice(&bot_row);

        let mut bottom_up = Vec::new();
        bottom_up.extend_from_slice(&bot_row);
        bottom_up.extend_from_slice(&top_row);

        let out_td = scale_crop_bgra(&top_down, 2, 2, 8, 2, 2);
        let out_bu = scale_crop_bgra(&bottom_up, 2, 2, -8, 2, 2);
        assert_eq!(out_td, out_bu);
        assert_eq!(out_td.len(), 16);

        // Guard invalid inputs.
        assert!(scale_crop_bgra(&top_down, 0, 2, 8, 2, 2).is_empty());
        assert!(scale_crop_bgra(&top_down[..4], 2, 2, 8, 2, 2).is_empty());
        assert!(scale_crop_bgra(&top_down, 2, 2, 0, 2, 2).is_empty());
    }

    #[test]
    fn box_blur_bgra_preserves_solid_color_and_bounds() {
        let solid = [42, 128, 210, 255].repeat(8 * 8);
        let blurred = box_blur_bgra(&solid, 8, 8, 2);
        assert_eq!(blurred.len(), solid.len());
        for px in blurred.as_chunks::<4>().0 {
            assert_eq!(px, &[42, 128, 210, 255]);
        }

        // Radius 0 returns unchanged copy.
        assert_eq!(box_blur_bgra(&solid, 8, 8, 0), solid);
    }

    #[test]
    fn render_ambient_bgra_into_matches_reference_formula_and_is_opaque() {
        let (base, ga, gb, edge) = preset_palette(AmbientPreset::Ocean);
        let w = 16u32;
        let h = 9u32;
        let t = 0.7f32;
        let out = render_ambient_bgra(AmbientPreset::Ocean, w, h, t);
        assert_eq!(out.len(), (w * h * 4) as usize);

        let s1 = t.sin();
        let c1 = (t * 0.72).cos();
        let soft = |v: f32| -> u8 {
            let n = (v / 255.0).max(0.0);
            let m = n / (1.0 + 0.34 * n) * 1.18;
            (m.clamp(0.0, 1.0) * 255.0) as u8
        };

        for y in 0..h {
            let v = y as f32 / (h - 1) as f32;
            for x in 0..w {
                let u = x as f32 / (w - 1) as f32;
                let glow_a = (-(u - (0.26 + 0.12 * s1)).powi(2) * 3.8
                    - (v - (0.30 + 0.10 * c1)).powi(2) * 3.2)
                    .exp();
                let glow_b = (-(u - (0.76 - 0.12 * c1)).powi(2) * 3.6
                    - (v - (0.68 - 0.10 * s1)).powi(2) * 3.1)
                    .exp();
                let r = soft(base[0] + ga[0] * glow_a + gb[0] * glow_b + edge[0] * (1.0 - v));
                let g = soft(base[1] + ga[1] * glow_a + gb[1] * glow_b + edge[1] * v);
                let b = soft(base[2] + ga[2] * glow_a + gb[2] * glow_b + edge[2] * u);
                let idx = ((y * w + x) * 4) as usize;
                assert!((out[idx] as i32 - b as i32).abs() <= 1);
                assert!((out[idx + 1] as i32 - g as i32).abs() <= 1);
                assert!((out[idx + 2] as i32 - r as i32).abs() <= 1);
                assert_eq!(out[idx + 3], 255);
            }
        }
    }

    #[test]
    fn compute_image_layout_covers_all_fit_modes() {
        assert_eq!(
            compute_image_layout(1000, 500, 800, 600, FitMode::Stretch),
            (800, 600, 0, 0, 0, 0)
        );
        // Fill 2:1 into 4:3 scales height to 600, width to 1200, crops 200 each side.
        assert_eq!(
            compute_image_layout(1000, 500, 800, 600, FitMode::Fill),
            (1200, 600, 0, 0, 200, 0)
        );
        // Fit 2:1 into 4:3 scales width to 800, height to 400, offsets y by 100.
        assert_eq!(
            compute_image_layout(1000, 500, 800, 600, FitMode::Fit),
            (800, 400, 0, 100, 0, 0)
        );
    }

    #[test]
    fn compute_video_rects_covers_all_fit_modes() {
        let (src, dst) = compute_video_rects((1920, 1080), (1920, 1080), FitMode::Fill);
        assert!((src.left - 0.0).abs() < 1e-4);
        assert!((src.right - 1.0).abs() < 1e-4);
        assert_eq!(
            (dst.left, dst.top, dst.right, dst.bottom),
            (0, 0, 1920, 1080)
        );

        // Fit 16:9 inside 4:3 letterboxes vertically.
        let (src_fit, dst_fit) = compute_video_rects((1920, 1080), (1600, 1200), FitMode::Fit);
        assert!((src_fit.left - 0.0).abs() < 1e-4);
        assert!((src_fit.bottom - 1.0).abs() < 1e-4);
        assert_eq!(dst_fit.left, 0);
        assert_eq!(dst_fit.right, 1600);
        assert_eq!(dst_fit.top, 150);
        assert_eq!(dst_fit.bottom, 1050);

        // Fill wide 2:1 inside 1:1 crops horizontally.
        let (src_fill, dst_fill) = compute_video_rects((2000, 1000), (1000, 1000), FitMode::Fill);
        assert!((src_fill.left - 0.25).abs() < 1e-4);
        assert!((src_fill.right - 0.75).abs() < 1e-4);
        assert_eq!((dst_fill.right, dst_fill.bottom), (1000, 1000));

        let (src_st, dst_st) = compute_video_rects((800, 600), (1920, 1080), FitMode::Stretch);
        assert!((src_st.right - 1.0).abs() < 1e-4);
        assert_eq!((dst_st.right, dst_st.bottom), (1920, 1080));
    }

    #[test]
    fn mean_luma_bgra_samples_every_16th_pixel() {
        assert_eq!(mean_luma_bgra(&[]), 0);
        let black = vec![0u8; 32 * 4];
        assert_eq!(mean_luma_bgra(&black), 0);
        let white = vec![255u8; 32 * 4];
        assert_eq!(mean_luma_bgra(&white), 255);
        // Set only pixel 0 and pixel 16 (B=40, G=60, R=80 -> luma = (40 + 120 + 80) >> 2 = 60).
        let mut buf = vec![0u8; 32 * 4];
        for px in [0usize, 16usize] {
            buf[px * 4] = 40;
            buf[px * 4 + 1] = 60;
            buf[px * 4 + 2] = 80;
            buf[px * 4 + 3] = 255;
        }
        assert_eq!(mean_luma_bgra(&buf), 60);
    }

    #[test]
    fn is_safe_image_dims_guards_pixel_bombs() {
        assert!(is_safe_image_dims(3840, 2160));
        assert!(is_safe_image_dims(7680, 4320));
        assert!(!is_safe_image_dims(0, 100));
        assert!(!is_safe_image_dims(100, 0));
        assert!(!is_safe_image_dims(16_385, 100));
        assert!(!is_safe_image_dims(100, 16_385));
        assert!(!is_safe_image_dims(10_000, 10_000));
    }
}
