//! D3D11 HLSL pixel shader runtime & offscreen multi-frame preview generator.
//!
//! Uses `d3dcompiler_47.dll` (`D3DCompile`) shipped with Windows 10/11 — zero extra crates.

use std::cell::RefCell;
use std::ffi::CString;
use std::fs;
use std::path::Path;
use std::time::Instant;

use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_MAP_WRITE_DISCARD, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DYNAMIC, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_ALPHA_MODE_UNSPECIFIED, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_DISCARD,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

pub const MAX_EXTERNAL_HLSL_BYTES: usize = 64 * 1024;
const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;

const VS_HLSL: &str = r#"
struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 2) ? 3.0 : -1.0, (id == 1) ? 3.0 : -1.0);
    o.pos = float4(p, 0.0, 1.0);
    o.uv  = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return o;
}
"#;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShaderParams {
    pub speed: f32,
    pub intensity: f32,
    pub hue_deg: f32,
    pub mouse_reactive: bool,
}

impl Default for ShaderParams {
    fn default() -> Self {
        Self {
            speed: 1.0,
            intensity: 1.0,
            hue_deg: 0.0,
            mouse_reactive: true,
        }
    }
}

impl ShaderParams {
    pub fn clamped(self) -> Self {
        Self {
            speed: if self.speed.is_finite() {
                self.speed.clamp(0.25, 2.5)
            } else {
                1.0
            },
            intensity: if self.intensity.is_finite() {
                self.intensity.clamp(0.4, 1.8)
            } else {
                1.0
            },
            hue_deg: if self.hue_deg.is_finite() {
                self.hue_deg.rem_euclid(360.0)
            } else {
                0.0
            },
            mouse_reactive: self.mouse_reactive,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ShaderConstants {
    res_time: [f32; 4],
    mouse: [f32; 4],
    tuning: [f32; 4],
}

pub fn load_hlsl_source_from_file(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| format!("metadata error: {e}"))?;
    if meta.len() > MAX_EXTERNAL_HLSL_BYTES as u64 {
        return Err("HLSL file exceeds 64 KB limit".to_string());
    }
    let bytes = fs::read(path).map_err(|e| format!("read error: {e}"))?;
    if bytes.len() > MAX_EXTERNAL_HLSL_BYTES {
        return Err("HLSL file exceeds 64 KB limit".to_string());
    }
    String::from_utf8(bytes).map_err(|_| "HLSL file must be valid UTF-8".to_string())
}

pub fn compile_hlsl(source: &str, entry: &str, target: &str) -> Result<Vec<u8>, String> {
    let entry_c = CString::new(entry).map_err(|_| "invalid entry name".to_string())?;
    let target_c = CString::new(target).map_err(|_| "invalid target profile".to_string())?;
    let src_bytes = source.as_bytes();
    let mut code_blob: Option<ID3DBlob> = None;
    let mut err_blob: Option<ID3DBlob> = None;

    // SAFETY: `src_bytes` is valid for its length, C strings are NUL-terminated,
    // and output blobs are returned by COM ref-counting.
    let hr = unsafe {
        D3DCompile(
            src_bytes.as_ptr().cast(),
            src_bytes.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry_c.as_ptr().cast()),
            PCSTR(target_c.as_ptr().cast()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code_blob,
            Some(&mut err_blob),
        )
    };

    if let Err(e) = hr {
        let msg = err_blob
            .as_ref()
            .map(blob_to_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("D3DCompile failed: {e}"));
        return Err(msg);
    }
    let Some(blob) = code_blob else {
        return Err("D3DCompile produced no bytecode".to_string());
    };
    Ok(blob_to_bytes(&blob))
}

fn blob_to_bytes(blob: &ID3DBlob) -> Vec<u8> {
    // SAFETY: `blob` is a live `ID3DBlob`; buffer pointer and size stay valid while held.
    unsafe {
        let ptr = blob.GetBufferPointer() as *const u8;
        let len = blob.GetBufferSize();
        if ptr.is_null() || len == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(ptr, len).to_vec()
        }
    }
}

fn blob_to_string(blob: &ID3DBlob) -> String {
    let bytes = blob_to_bytes(blob);
    let trimmed = bytes
        .iter()
        .copied()
        .take_while(|&b| b != 0)
        .collect::<Vec<_>>();
    String::from_utf8_lossy(&trimmed).trim().to_string()
}

fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut device: Option<ID3D11Device> = None;
        let mut ctx: Option<ID3D11DeviceContext> = None;
        // SAFETY: Output pointers are valid; falls back from hardware to WARP cleanly.
        let res = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                None,
                Default::default(),
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
        };
        if res.is_ok() {
            if let (Some(d), Some(c)) = (device, ctx) {
                return Ok((d, c));
            }
        }
    }
    Err("D3D11CreateDevice failed on hardware and WARP".to_string())
}

fn create_shader_swap_chain(
    device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> Result<(IDXGISwapChain1, bool), String> {
    // SAFETY: `device` is a valid D3D11 device; query DXGI factory for HWND swapchain creation.
    let dxgi_device: IDXGIDevice = device.cast().map_err(|e| format!("dxgi cast: {e}"))?;
    let adapter: IDXGIAdapter =
        unsafe { dxgi_device.GetAdapter() }.map_err(|e| format!("GetAdapter: {e}"))?;
    let factory: IDXGIFactory2 =
        unsafe { adapter.GetParent() }.map_err(|e| format!("GetParent: {e}"))?;

    for (effect, alpha, is_flip) in [
        (DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_ALPHA_MODE_IGNORE, true),
        (DXGI_SWAP_EFFECT_DISCARD, DXGI_ALPHA_MODE_UNSPECIFIED, false),
    ] {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width.max(1),
            Height: height.max(1),
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: effect,
            AlphaMode: alpha,
            Flags: 0,
        };
        // SAFETY: `hwnd` is a live window owned by the caller thread.
        if let Ok(sc) = unsafe { factory.CreateSwapChainForHwnd(device, hwnd, &desc, None, None) } {
            return Ok((sc, is_flip));
        }
    }
    Err("CreateSwapChainForHwnd failed".to_string())
}

fn create_constant_buffer(device: &ID3D11Device) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of::<ShaderConstants>() as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buf: Option<ID3D11Buffer> = None;
    // SAFETY: `desc` has 16-byte aligned size (48 bytes).
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buf)) }
        .map_err(|e| format!("CreateBuffer: {e}"))?;
    buf.ok_or_else(|| "CreateBuffer returned null".to_string())
}

fn write_constants(
    ctx: &ID3D11DeviceContext,
    buf: &ID3D11Buffer,
    consts: &ShaderConstants,
) -> Result<(), String> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: `buf` is created with `D3D11_USAGE_DYNAMIC` + `D3D11_CPU_ACCESS_WRITE`.
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
            .map_err(|e| format!("Map cbuffer: {e}"))?;
        if !mapped.pData.is_null() {
            std::ptr::copy_nonoverlapping(consts as *const ShaderConstants, mapped.pData.cast(), 1);
        }
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

pub struct ShaderBackend {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain1,
    rtv: Option<ID3D11RenderTargetView>,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cbuffer: ID3D11Buffer,
    width: u32,
    height: u32,
    elapsed_secs: f32,
    last_tick: Instant,
    smooth_mouse: (f32, f32),
    using_flip: bool,
}

impl ShaderBackend {
    pub fn new(hwnd: HWND, width: u32, height: u32, ps_hlsl: &str) -> Result<Self, String> {
        let width = width.max(1);
        let height = height.max(1);
        let vs_bytes = compile_hlsl(VS_HLSL, "VSMain", "vs_4_0")?;
        let ps_bytes = compile_hlsl(ps_hlsl, "PSMain", "ps_4_0")?;

        let (device, ctx) = create_d3d11_device()?;
        let (swap_chain, using_flip) = create_shader_swap_chain(&device, hwnd, width, height)?;

        let mut vs: Option<ID3D11VertexShader> = None;
        let mut ps: Option<ID3D11PixelShader> = None;
        // SAFETY: Bytecode buffers come directly from `D3DCompile`.
        unsafe {
            device
                .CreateVertexShader(&vs_bytes, None, Some(&mut vs))
                .map_err(|e| format!("CreateVertexShader: {e}"))?;
            device
                .CreatePixelShader(&ps_bytes, None, Some(&mut ps))
                .map_err(|e| format!("CreatePixelShader: {e}"))?;
        }
        let vs = vs.ok_or_else(|| "null vertex shader".to_string())?;
        let ps = ps.ok_or_else(|| "null pixel shader".to_string())?;
        let cbuffer = create_constant_buffer(&device)?;
        let rtv = Self::make_rtv(&device, &swap_chain)?;

        Ok(Self {
            device,
            ctx,
            swap_chain,
            rtv: Some(rtv),
            vs,
            ps,
            cbuffer,
            width,
            height,
            elapsed_secs: 0.0,
            last_tick: Instant::now(),
            smooth_mouse: (0.5, 0.5),
            using_flip,
        })
    }

    fn make_rtv(
        device: &ID3D11Device,
        swap_chain: &IDXGISwapChain1,
    ) -> Result<ID3D11RenderTargetView, String> {
        // SAFETY: Swap chain owns buffer 0 with `DXGI_USAGE_RENDER_TARGET_OUTPUT`.
        let bb: ID3D11Texture2D =
            unsafe { swap_chain.GetBuffer(0) }.map_err(|e| format!("GetBuffer(0): {e}"))?;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        unsafe {
            device
                .CreateRenderTargetView(&bb, None, Some(&mut rtv))
                .map_err(|e| format!("CreateRTV: {e}"))?;
        }
        rtv.ok_or_else(|| "null RTV".to_string())
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let width = width.max(1);
        let height = height.max(1);
        if width == self.width && height == self.height {
            return Ok(());
        }
        self.rtv = None;
        // SAFETY: All outstanding RTV references to the back buffer were dropped above.
        unsafe {
            self.swap_chain
                .ResizeBuffers(
                    2,
                    width,
                    height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
                .map_err(|e| format!("ResizeBuffers: {e}"))?;
        }
        self.rtv = Some(Self::make_rtv(&self.device, &self.swap_chain)?);
        self.width = width;
        self.height = height;
        Ok(())
    }

    pub fn tick(&mut self, monitor_rect: RECT, params: ShaderParams) -> Result<(), String> {
        let p = params.clamped();
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.0, 0.25);
        self.last_tick = now;
        self.elapsed_secs += dt * p.speed;

        if p.mouse_reactive {
            let mut pt = POINT::default();
            // SAFETY: Valid stack pointer for cursor position query.
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let rw = (monitor_rect.right - monitor_rect.left).max(1) as f32;
                let rh = (monitor_rect.bottom - monitor_rect.top).max(1) as f32;
                let tx = ((pt.x - monitor_rect.left) as f32 / rw).clamp(0.0, 1.0);
                let ty = ((pt.y - monitor_rect.top) as f32 / rh).clamp(0.0, 1.0);
                self.smooth_mouse.0 += (tx - self.smooth_mouse.0) * 0.15;
                self.smooth_mouse.1 += (ty - self.smooth_mouse.1) * 0.15;
            }
        }

        let consts = ShaderConstants {
            res_time: [
                self.width as f32,
                self.height as f32,
                self.elapsed_secs,
                p.intensity,
            ],
            mouse: [
                self.smooth_mouse.0,
                self.smooth_mouse.1,
                if p.mouse_reactive { 1.0 } else { 0.0 },
                p.hue_deg,
            ],
            tuning: [p.speed, 0.0, 0.0, 0.0],
        };
        self.render_frame(&consts)
    }

    pub fn repaint(&mut self, params: ShaderParams) -> Result<(), String> {
        let p = params.clamped();
        self.last_tick = Instant::now();
        let consts = ShaderConstants {
            res_time: [
                self.width as f32,
                self.height as f32,
                self.elapsed_secs,
                p.intensity,
            ],
            mouse: [
                self.smooth_mouse.0,
                self.smooth_mouse.1,
                if p.mouse_reactive { 1.0 } else { 0.0 },
                p.hue_deg,
            ],
            tuning: [p.speed, 0.0, 0.0, 0.0],
        };
        self.render_frame(&consts)
    }

    fn render_frame(&mut self, consts: &ShaderConstants) -> Result<(), String> {
        let Some(rtv) = self.rtv.as_ref() else {
            return Err("missing RTV".to_string());
        };
        write_constants(&self.ctx, &self.cbuffer, consts)?;

        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.width as f32,
            Height: self.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let rtvs = [Some(rtv.clone())];
        let cbs = [Some(self.cbuffer.clone())];

        // SAFETY: All D3D11 pipeline objects belong to `self.device` and match the viewport.
        unsafe {
            self.ctx.OMSetRenderTargets(Some(&rtvs), None);
            self.ctx.RSSetViewports(Some(&[vp]));
            self.ctx.IASetInputLayout(None);
            self.ctx
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetShader(&self.ps, None);
            self.ctx.PSSetConstantBuffers(0, Some(&cbs));
            self.ctx.Draw(3, 0);
            let _ = self.swap_chain.Present(0, DXGI_PRESENT(0));
        }
        let _ = self.using_flip;
        Ok(())
    }
}

struct OffscreenDevice {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    cbuffer: ID3D11Buffer,
}

impl OffscreenDevice {
    fn new() -> Result<Self, String> {
        let (device, ctx) = create_d3d11_device()?;
        let vs_bytes = compile_hlsl(VS_HLSL, "VSMain", "vs_4_0")?;
        let mut vs: Option<ID3D11VertexShader> = None;
        unsafe {
            device
                .CreateVertexShader(&vs_bytes, None, Some(&mut vs))
                .map_err(|e| format!("offscreen VS: {e}"))?;
        }
        let vs = vs.ok_or_else(|| "null offscreen VS".to_string())?;
        let cbuffer = create_constant_buffer(&device)?;
        Ok(Self {
            device,
            ctx,
            vs,
            cbuffer,
        })
    }
}

thread_local! {
    static OFFSCREEN_D3D: RefCell<Option<OffscreenDevice>> = const { RefCell::new(None) };
}

/// Renders `frame_count` BGRA preview frames of `ps_hlsl` offscreen (`width × height`).
/// Safe to invoke from background thumbnail worker threads (uses thread-local D3D11 device).
pub fn render_shader_frames_bgra(
    ps_hlsl: &str,
    width: u32,
    height: u32,
    frame_count: usize,
    params: ShaderParams,
) -> Option<Vec<Vec<u8>>> {
    let width = width.clamp(16, 1024);
    let height = height.clamp(16, 1024);
    let frames = frame_count.clamp(1, 12);
    let p = params.clamped();
    let ps_bytes = compile_hlsl(ps_hlsl, "PSMain", "ps_4_0").ok()?;

    OFFSCREEN_D3D.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some(OffscreenDevice::new().ok()?);
        }
        let od = slot.as_ref()?;

        let mut ps: Option<ID3D11PixelShader> = None;
        unsafe {
            od.device
                .CreatePixelShader(&ps_bytes, None, Some(&mut ps))
                .ok()?;
        }
        let ps = ps?;

        let rt_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: Default::default(),
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut rt_tex: Option<ID3D11Texture2D> = None;
        unsafe {
            od.device
                .CreateTexture2D(&rt_desc, None, Some(&mut rt_tex))
                .ok()?;
        }
        let rt_tex = rt_tex?;

        let st_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..rt_desc
        };
        let mut st_tex: Option<ID3D11Texture2D> = None;
        unsafe {
            od.device
                .CreateTexture2D(&st_desc, None, Some(&mut st_tex))
                .ok()?;
        }
        let st_tex = st_tex?;

        let mut rtv: Option<ID3D11RenderTargetView> = None;
        unsafe {
            od.device
                .CreateRenderTargetView(&rt_tex, None, Some(&mut rtv))
                .ok()?;
        }
        let rtv = rtv?;

        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: width as f32,
            Height: height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let rtvs = [Some(rtv)];
        let cbs = [Some(od.cbuffer.clone())];
        let row_bytes = (width as usize) * 4;
        let mut out_frames = Vec::with_capacity(frames);

        for fi in 0..frames {
            let t = 1.2 + fi as f32 * 0.9;
            let consts = ShaderConstants {
                res_time: [width as f32, height as f32, t * p.speed, p.intensity],
                mouse: [0.5, 0.5, 1.0, p.hue_deg],
                tuning: [p.speed, 0.0, 0.0, 0.0],
            };
            write_constants(&od.ctx, &od.cbuffer, &consts).ok()?;
            unsafe {
                od.ctx.OMSetRenderTargets(Some(&rtvs), None);
                od.ctx.RSSetViewports(Some(&[vp]));
                od.ctx.IASetInputLayout(None);
                od.ctx
                    .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                od.ctx.VSSetShader(&od.vs, None);
                od.ctx.PSSetShader(&ps, None);
                od.ctx.PSSetConstantBuffers(0, Some(&cbs));
                od.ctx.Draw(3, 0);
                od.ctx.CopyResource(&st_tex, &rt_tex);

                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                od.ctx
                    .Map(&st_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .ok()?;
                let mut bgra = vec![0u8; row_bytes * height as usize];
                if !mapped.pData.is_null() {
                    let src_pitch = mapped.RowPitch as usize;
                    let src_base = mapped.pData as *const u8;
                    for y in 0..height as usize {
                        let src_row =
                            std::slice::from_raw_parts(src_base.add(y * src_pitch), row_bytes);
                        let dst_row = &mut bgra[y * row_bytes..(y + 1) * row_bytes];
                        dst_row.copy_from_slice(src_row);
                    }
                }
                od.ctx.Unmap(&st_tex, 0);
                out_frames.push(bgra);
            }
        }
        Some(out_frames)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders_builtin::{build_full_hlsl, find_builtin_shader, BUILTIN_SHADERS};

    #[test]
    fn all_16_builtin_shaders_compile_cleanly() {
        assert_eq!(BUILTIN_SHADERS.len(), 16);
        let vs = compile_hlsl(VS_HLSL, "VSMain", "vs_4_0");
        assert!(vs.is_ok(), "VS failed: {:?}", vs.err());

        for s in BUILTIN_SHADERS {
            let full = build_full_hlsl(s.hlsl);
            let ps = compile_hlsl(&full, "PSMain", "ps_4_0");
            assert!(ps.is_ok(), "Shader '{}' failed: {:?}", s.id, ps.err());
        }
    }

    #[test]
    fn offscreen_shader_preview_renders_non_black_frames() {
        for id in ["aurora-borealis", "cyber-grid", "black-hole"] {
            let shader = find_builtin_shader(id);
            assert!(shader.is_some());
            if let Some(s) = shader {
                let full = build_full_hlsl(s.hlsl);
                let frames = render_shader_frames_bgra(&full, 64, 36, 2, ShaderParams::default());
                assert!(frames.is_some(), "offscreen render failed for {id}");
                if let Some(fs) = frames {
                    assert_eq!(fs.len(), 2);
                    assert_eq!(fs[0].len(), 64 * 36 * 4);
                    let sum: u64 = fs[0].iter().step_by(4).map(|&b| u64::from(b)).sum();
                    assert!(sum > 1000, "rendered frame for {id} was unexpectedly dark");
                }
            }
        }
    }
}
