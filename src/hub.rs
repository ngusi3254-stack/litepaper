use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use windows::core::{w, Result};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1BitmapBrush, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_BRUSH_PROPERTIES,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use crate::config::{eq_path, AmbientPreset, FitMode, ThemeMode};
use crate::discover::{DiscoverError, DiscoverItem, DiscoverSource};
use crate::i18n::{strings, Lang, Strings};
use crate::media::{
    box_blur_bgra, downsample_bgra, is_video_path, preset_palette, render_ambient_bgra, Mode,
};
use crate::thumbs::{ThumbDecoded, ThumbReq};

pub const HUB_LOGICAL_W: i32 = 860;
pub const HUB_LOGICAL_H: i32 = 520;

const HERO_W: u32 = 1080;
const HERO_H: u32 = 654;
const AMB_HERO_W: u32 = 192;
const AMB_HERO_H: u32 = 116;
const SHADER_HERO_W: u32 = 640;
const SHADER_HERO_H: u32 = 388;
const BLUR_W: u32 = 128;
const BLUR_H: u32 = 78;

const DOCK_H: f32 = 128.0;
const DOCK_RAD: f32 = 22.0;

const INSP_Y: f32 = 62.0;
const INSP_W: f32 = 284.0;
const INSP_H: f32 = 308.0;
const INSP_RAD: f32 = 18.0;
const MAX_DISCOVER_QUERY_CHARS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReelMode {
    Media,
    Ambient,
    Discover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerError {
    Missing,
    OpenFailed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HubAction {
    None,
    StartWindowDrag,
    ToggleInspector,
    SetReel(ReelMode),
    OpenGallery,
    CycleFit,
    Minimize,
    ToggleLang,
    SetLang(Lang),
    ToggleTheme,
    SetTheme(ThemeMode),
    OpenFile,
    SelectPreset(AmbientPreset),
    SelectMedia(PathBuf),
    RemoveMedia(PathBuf),
    ReorderMedia { from: usize, to: usize },
    TogglePause,
    ToggleMute,
    SetFit(FitMode),
    SetFps(u32),
    SetSpeed(f64),
    SetVolume(f64),
    CycleMonitor,
    ToggleAutoPause,
    ToggleBatteryPause,
    ToggleAutostart,
    Reattach,
    HideToTray,
    Quit,
    SetDiscoverSource(DiscoverSource),
    FocusDiscoverSearch,
    ClearDiscoverSearch,
    DiscoverSearch,
    DiscoverPage(i32),
    DiscoverRefresh,
    SelectDiscoverItem(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoPauseReason {
    None,
    Fullscreen,
    Battery,
}

#[derive(Clone)]
pub struct HubSnapshot<'a> {
    pub lang: Lang,
    pub theme: ThemeMode,
    pub is_dark: bool,
    pub mode: Mode,
    pub preset: AmbientPreset,
    pub current_path: Option<&'a Path>,
    pub native_size: (u32, u32),
    pub fit_mode: FitMode,
    pub fps_cap: u32,
    pub speed: f64,
    pub volume: f64,
    pub muted: bool,
    pub user_paused: bool,
    pub auto_paused: bool,
    pub auto_pause_reason: AutoPauseReason,
    pub auto_pause_enabled: bool,
    pub battery_pause_enabled: bool,
    pub autostart_enabled: bool,
    pub monitor_count: usize,
    pub monitor_index: Option<usize>,
    pub span_all: bool,
    pub library: &'a [PathBuf],
    pub error_banner: Option<BannerError>,
    pub discover_source: DiscoverSource,
    pub discover_page: u32,
    pub discover_has_more: bool,
    pub discover_loading: bool,
    pub discover_error: Option<DiscoverError>,
    pub discover_items: &'a [DiscoverItem],
    pub discover_downloading_id: Option<&'a str>,
    pub shader_id: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HeroKey {
    Ambient(AmbientPreset),
    Media(PathBuf),
    Shader(String),
}

#[derive(Clone, Debug)]
struct HitRegion {
    rect: D2D_RECT_F,
    action: HubAction,
    is_slider: bool,
    media_idx: Option<usize>,
}

#[derive(Clone, Debug)]
struct MediaDragState {
    from_idx: usize,
    path: PathBuf,
    start_x: f32,
    start_y: f32,
    cur_x: f32,
    grab_offset_x: f32,
    tile_w: f32,
    tile_h: f32,
    strip_x: f32,
    strip_y: f32,
    gap: f32,
    visible_count: usize,
    active: bool,
    insert_slot: usize,
}

struct CachedBrushes {
    is_dark: bool,
    vig_top: ID2D1LinearGradientBrush,
    vig_bot: ID2D1LinearGradientBrush,
    frost: ID2D1LinearGradientBrush,
    popover: ID2D1LinearGradientBrush,
    scrim: ID2D1LinearGradientBrush,
}

impl CachedBrushes {
    fn new(rt: &ID2D1HwndRenderTarget, th: &GlassTheme) -> Result<Self> {
        let mk = |top: D2D1_COLOR_F, bot: D2D1_COLOR_F| -> Result<ID2D1LinearGradientBrush> {
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: top,
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: bot,
                },
            ];
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: D2D_POINT_2F { x: 0.0, y: 0.0 },
                endPoint: D2D_POINT_2F { x: 0.0, y: 1.0 },
            };
            let sc = unsafe {
                rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?
            };
            unsafe { rt.CreateLinearGradientBrush(&props, None, &sc) }
        };

        Ok(Self {
            is_dark: th.is_dark,
            vig_top: mk(th.vig_top, rgba(0, 0, 0, 0.0))?,
            vig_bot: mk(rgba(0, 0, 0, 0.0), th.vig_bot)?,
            frost: mk(th.frost_top, th.frost_bot)?,
            popover: mk(th.popover_top, th.popover_bot)?,
            scrim: mk(rgba(0, 0, 0, 0.0), rgba(8, 9, 14, 0.58))?,
        })
    }
}

struct PaintCtx<'a> {
    rt: &'a ID2D1HwndRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    cb: &'a CachedBrushes,
    w: f32,
    h: f32,
    th: &'a GlassTheme,
    s: &'a Strings,
    snap: &'a HubSnapshot<'a>,
}

struct DockLayout {
    x: f32,
    y: f32,
    w: f32,
    ix: f32,
    ir: f32,
    gap: f32,
    tile_w: f32,
    tile_y: f32,
    tile_h: f32,
}

fn dock_layout(win_w: f32, win_h: f32) -> DockLayout {
    let w = (win_w - 64.0).clamp(320.0, 796.0);
    let x = (win_w - w) * 0.5;
    let y = win_h - 14.0 - DOCK_H;
    let ix = x + 14.0;
    let ir = x + w - 14.0;
    let gap = 8.0;
    let tile_w = (ir - ix - gap * 5.0) / 6.0;
    let tile_y = y + 53.0;
    let tile_h = 64.0;
    DockLayout {
        x,
        y,
        w,
        ix,
        ir,
        gap,
        tile_w,
        tile_y,
        tile_h,
    }
}

fn inspector_origin(win_w: f32) -> (f32, f32) {
    (win_w - 20.0 - INSP_W, INSP_Y)
}

struct StatusPill<'a> {
    dot_col: D2D1_COLOR_F,
    title: &'a str,
    meta: &'a str,
    title_w: f32,
    meta_w: f32,
}

struct ToggleSpec<'a> {
    x: f32,
    y: f32,
    w: f32,
    label: &'a str,
    on: bool,
    action: HubAction,
}

#[derive(Clone, Copy)]
struct GlassTheme {
    frost_top: D2D1_COLOR_F,
    frost_bot: D2D1_COLOR_F,
    popover_top: D2D1_COLOR_F,
    popover_bot: D2D1_COLOR_F,
    rim: D2D1_COLOR_F,
    rim_outer: D2D1_COLOR_F,
    specular_top: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    track: D2D1_COLOR_F,
    toggle_off: D2D1_COLOR_F,
    hover: D2D1_COLOR_F,
    pill_active: D2D1_COLOR_F,
    pill_active_ink: D2D1_COLOR_F,
    ink: D2D1_COLOR_F,
    ink_soft: D2D1_COLOR_F,
    ink_muted: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
    accent_soft: D2D1_COLOR_F,
    primary_bg: D2D1_COLOR_F,
    primary_hover: D2D1_COLOR_F,
    primary_ink: D2D1_COLOR_F,
    danger: D2D1_COLOR_F,
    status_ok: D2D1_COLOR_F,
    status_warn: D2D1_COLOR_F,
    vig_top: D2D1_COLOR_F,
    vig_bot: D2D1_COLOR_F,
    shadow_a: f32,
    shadow_b: f32,
    is_dark: bool,
}

const LIGHT_GLASS: GlassTheme = GlassTheme {
    frost_top: rgba(255, 255, 255, 0.72),
    frost_bot: rgba(242, 244, 248, 0.62),
    popover_top: rgba(255, 255, 255, 0.84),
    popover_bot: rgba(244, 245, 249, 0.76),
    rim: rgba(255, 255, 255, 0.90),
    rim_outer: rgba(18, 20, 26, 0.12),
    specular_top: rgba(255, 255, 255, 0.86),
    divider: rgba(20, 21, 24, 0.09),
    track: rgba(20, 21, 24, 0.09),
    toggle_off: rgba(20, 21, 24, 0.18),
    hover: rgba(20, 21, 24, 0.07),
    pill_active: rgb(0x14, 0x15, 0x18),
    pill_active_ink: rgb(0xFF, 0xFF, 0xFF),
    ink: rgb(0x14, 0x15, 0x18),
    ink_soft: rgb(0x42, 0x46, 0x50),
    ink_muted: rgb(0x64, 0x6A, 0x78),
    accent: rgb(0xB8, 0x6B, 0x1F),
    accent_soft: rgba(0xB8, 0x6B, 0x1F, 0.15),
    primary_bg: rgb(0x14, 0x15, 0x18),
    primary_hover: rgb(0x28, 0x2B, 0x33),
    primary_ink: rgb(0xFF, 0xFF, 0xFF),
    danger: rgb(0xDC, 0x26, 0x26),
    status_ok: rgb(0x16, 0xA3, 0x4A),
    status_warn: rgb(0xD9, 0x77, 0x06),
    vig_top: rgba(255, 255, 255, 0.14),
    vig_bot: rgba(18, 20, 28, 0.22),
    shadow_a: 0.14,
    shadow_b: 0.06,
    is_dark: false,
};

const DARK_GLASS: GlassTheme = GlassTheme {
    frost_top: rgba(24, 26, 34, 0.66),
    frost_bot: rgba(12, 13, 18, 0.58),
    popover_top: rgba(26, 28, 36, 0.80),
    popover_bot: rgba(13, 14, 20, 0.74),
    rim: rgba(255, 255, 255, 0.18),
    rim_outer: rgba(0, 0, 0, 0.36),
    specular_top: rgba(255, 255, 255, 0.28),
    divider: rgba(255, 255, 255, 0.10),
    track: rgba(255, 255, 255, 0.11),
    toggle_off: rgba(255, 255, 255, 0.18),
    hover: rgba(255, 255, 255, 0.10),
    pill_active: rgb(0xF5, 0xF6, 0xF8),
    pill_active_ink: rgb(0x14, 0x15, 0x18),
    ink: rgb(0xF5, 0xF6, 0xF8),
    ink_soft: rgb(0xC6, 0xCB, 0xD5),
    ink_muted: rgb(0x8E, 0x95, 0xA4),
    accent: rgb(0xE6, 0xA1, 0x48),
    accent_soft: rgba(0xE6, 0xA1, 0x48, 0.20),
    primary_bg: rgb(0xF5, 0xF6, 0xF8),
    primary_hover: rgb(0xFF, 0xFF, 0xFF),
    primary_ink: rgb(0x14, 0x15, 0x18),
    danger: rgb(0xEF, 0x53, 0x50),
    status_ok: rgb(0x34, 0xC7, 0x59),
    status_warn: rgb(0xF5, 0x9E, 0x0B),
    vig_top: rgba(8, 9, 14, 0.38),
    vig_bot: rgba(6, 7, 12, 0.48),
    shadow_a: 0.36,
    shadow_b: 0.18,
    is_dark: true,
};

fn theme_for(is_dark: bool) -> GlassTheme {
    if is_dark {
        DARK_GLASS
    } else {
        LIGHT_GLASS
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

const fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

const fn rrect(l: f32, t: f32, r: f32, b: f32, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect(l, t, r, b),
        radiusX: rad,
        radiusY: rad,
    }
}

fn contains(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn with_utf16<R>(text: &str, f: impl FnOnce(&[u16]) -> R) -> R {
    let mut stack = [0u16; 128];
    let mut len = 0;
    for u in text.encode_utf16() {
        if len == stack.len() {
            let wide: Vec<u16> = text.encode_utf16().collect();
            return f(&wide);
        }
        stack[len] = u;
        len += 1;
    }
    f(&stack[..len])
}

/// Applies frameless Windows 11 rounded corners, native drop shadow, and subtle edge rim.
pub fn apply_dwm_chrome(hwnd: HWND, is_dark: bool) {
    unsafe {
        let dark_val: i32 = if is_dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        // COLORREF = 0x00BBGGRR
        let border = if is_dark {
            COLORREF(0x003A3532)
        } else {
            COLORREF(0x00D8D4D0)
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const _,
            std::mem::size_of::<COLORREF>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

struct TextFormats {
    drop_title: IDWriteTextFormat,
    pill_title: IDWriteTextFormat,
    pill_meta: IDWriteTextFormat,
    btn_center: IDWriteTextFormat,
    seg_center: IDWriteTextFormat,
    row_label: IDWriteTextFormat,
    caption_center: IDWriteTextFormat,
    link_center: IDWriteTextFormat,
    micro_center: IDWriteTextFormat,
    tile_label: IDWriteTextFormat,
    tile_label_left: IDWriteTextFormat,
}

impl TextFormats {
    fn new(dw: &IDWriteFactory) -> Result<Self> {
        let mk = |size: f32,
                  weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                  align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT|
         -> Result<IDWriteTextFormat> {
            let fmt = unsafe {
                dw.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?
            };
            unsafe {
                let _ = fmt.SetTextAlignment(align);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            Ok(fmt)
        };

        Ok(Self {
            drop_title: mk(
                20.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            pill_title: mk(
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?,
            pill_meta: mk(
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?,
            btn_center: mk(
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            seg_center: mk(
                11.2,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            row_label: mk(
                11.8,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?,
            caption_center: mk(
                11.2,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            link_center: mk(
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            micro_center: mk(
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            tile_label: mk(
                10.6,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            tile_label_left: mk(
                10.4,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?,
        })
    }
}

fn build_moon_geo(d2d: &ID2D1Factory) -> Option<ID2D1PathGeometry> {
    let geo = unsafe { d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { geo.Open().ok()? };
    unsafe {
        sink.BeginFigure(D2D_POINT_2F { x: 1.4, y: -5.2 }, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: D2D_POINT_2F { x: 5.2, y: 2.4 },
            size: D2D_SIZE_F {
                width: 5.5,
                height: 5.5,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_LARGE,
        });
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: D2D_POINT_2F { x: 1.4, y: -5.2 },
            size: D2D_SIZE_F {
                width: 4.5,
                height: 4.5,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sink.Close();
    }
    Some(geo)
}

fn build_refresh_geo(d2d: &ID2D1Factory) -> Option<ID2D1PathGeometry> {
    let geo = unsafe { d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { geo.Open().ok()? };
    unsafe {
        sink.BeginFigure(D2D_POINT_2F { x: 4.4, y: -2.8 }, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: D2D_POINT_2F { x: 3.6, y: 3.8 },
            size: D2D_SIZE_F {
                width: 5.2,
                height: 5.2,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_LARGE,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sink.Close();
    }
    Some(geo)
}

pub struct HubUi {
    hwnd: HWND,
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    stroke_round: ID2D1StrokeStyle,
    moon_geo: Option<ID2D1PathGeometry>,
    refresh_geo: Option<ID2D1PathGeometry>,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    cached_brushes: Option<CachedBrushes>,
    fonts: TextFormats,
    hero_key: Option<HeroKey>,
    hero_failed: bool,
    hero_bmp: Option<ID2D1Bitmap>,
    blur_bmp: Option<ID2D1Bitmap>,
    blur_brush: Option<ID2D1BitmapBrush>,
    thumbs: HashMap<PathBuf, Option<ID2D1BitmapBrush>>,
    pending_thumbs: HashSet<(String, bool)>,
    queued_requests: Vec<ThumbReq>,
    preset_thumbs: HashMap<AmbientPreset, ID2D1BitmapBrush>,
    reel: ReelMode,
    inspector_open: bool,
    discover_query: String,
    discover_focused: bool,
    pending_surrogate: Option<u16>,
    discover_thumbs: HashMap<String, Option<ID2D1BitmapBrush>>,
    pending_discover_thumbs: Vec<(DiscoverSource, String, String, u32, u32)>,
    queued_discover_thumbs: HashSet<String>,
    hits: Vec<HitRegion>,
    hover_pos: Option<(f32, f32)>,
    hovered_idx: Option<usize>,
    dragging_slider: bool,
    slider_rect: D2D_RECT_F,
    media_drag: Option<MediaDragState>,
    drag_hover_files: bool,
    drag_file_count: usize,
    drag_has_valid_media: bool,
    dpi_scale: f32,
    last_w: f32,
    last_h: f32,
    last_visible_media: usize,
    last_pill_key: String,
    last_pill_w: (f32, f32),
}

impl HubUi {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let d2d: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let sprops = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        };
        let stroke_round = unsafe { d2d.CreateStrokeStyle(&sprops, None)? };
        let moon_geo = build_moon_geo(&d2d);
        let refresh_geo = build_refresh_geo(&d2d);
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let fonts = TextFormats::new(&dw)?;
        let dpi = unsafe { GetDpiForWindow(hwnd).max(96) as f32 };

        Ok(Self {
            hwnd,
            d2d,
            dw,
            stroke_round,
            moon_geo,
            refresh_geo,
            rt: None,
            brush: None,
            cached_brushes: None,
            fonts,
            hero_key: None,
            hero_failed: false,
            hero_bmp: None,
            blur_bmp: None,
            blur_brush: None,
            thumbs: HashMap::new(),
            pending_thumbs: HashSet::new(),
            queued_requests: Vec::new(),
            preset_thumbs: HashMap::new(),
            reel: ReelMode::Media,
            inspector_open: false,
            discover_query: String::new(),
            discover_focused: false,
            pending_surrogate: None,
            discover_thumbs: HashMap::new(),
            pending_discover_thumbs: Vec::new(),
            queued_discover_thumbs: HashSet::new(),
            hits: Vec::with_capacity(64),
            hover_pos: None,
            hovered_idx: None,
            dragging_slider: false,
            slider_rect: rect(0.0, 0.0, 0.0, 0.0),
            media_drag: None,
            drag_hover_files: false,
            drag_file_count: 0,
            drag_has_valid_media: false,
            dpi_scale: dpi / 96.0,
            last_w: HUB_LOGICAL_W as f32,
            last_h: HUB_LOGICAL_H as f32,
            last_visible_media: 0,
            last_pill_key: String::new(),
            last_pill_w: (0.0, 0.0),
        })
    }

    pub fn inspector_open(&self) -> bool {
        self.inspector_open
    }

    pub fn toggle_inspector(&mut self) {
        self.inspector_open = !self.inspector_open;
    }

    pub fn set_inspector_open(&mut self, open: bool) {
        self.inspector_open = open;
    }

    pub fn set_reel(&mut self, reel: ReelMode) {
        self.reel = reel;
        self.media_drag = None;
        if reel != ReelMode::Discover {
            self.discover_focused = false;
            self.pending_surrogate = None;
        }
    }

    pub fn is_search_focused(&self) -> bool {
        self.reel == ReelMode::Discover && self.discover_focused
    }

    pub fn set_search_focused(&mut self, focused: bool) {
        self.discover_focused = focused;
        if !focused {
            self.pending_surrogate = None;
        }
    }

    pub fn discover_query(&self) -> &str {
        &self.discover_query
    }

    pub fn clear_discover_query(&mut self) {
        self.discover_query.clear();
        self.pending_surrogate = None;
    }

    pub fn on_search_backspace(&mut self) -> bool {
        if !self.is_search_focused() {
            return false;
        }
        apply_search_backspace(&mut self.discover_query, &mut self.pending_surrogate)
    }

    pub fn on_char(&mut self, code_unit: u16) -> bool {
        if !self.is_search_focused() {
            return false;
        }
        apply_search_char(
            &mut self.discover_query,
            &mut self.pending_surrogate,
            code_unit,
        )
    }

    pub fn clear_discover_thumbs(&mut self) {
        self.discover_thumbs.clear();
        self.queued_discover_thumbs.clear();
        self.pending_discover_thumbs.clear();
    }

    pub fn apply_discover_thumb(
        &mut self,
        item_id: String,
        source: DiscoverSource,
        w: u32,
        h: u32,
        pixels: Option<Vec<u8>>,
    ) -> bool {
        let key = format!("{}:{}", source.as_str(), item_id);
        self.queued_discover_thumbs.remove(&key);
        let Some(rt) = self.rt.clone() else {
            return false;
        };
        let brush = pixels
            .and_then(|px| Self::create_bgra_bitmap(&rt, &px, w, h))
            .and_then(|bmp| Self::create_bitmap_brush(&rt, &bmp));
        self.discover_thumbs.insert(key, brush);
        self.reel == ReelMode::Discover
    }

    pub fn drain_discover_thumb_requests(
        &mut self,
    ) -> Vec<(DiscoverSource, String, String, u32, u32)> {
        std::mem::take(&mut self.pending_discover_thumbs)
    }

    fn clear_search_focus(&mut self) -> bool {
        self.pending_surrogate = None;
        if self.discover_focused {
            self.discover_focused = false;
            true
        } else {
            false
        }
    }

    pub fn set_drag_hover(&mut self, active: bool, count: usize, has_valid: bool) {
        self.drag_hover_files = active;
        self.drag_file_count = if active { count } else { 0 };
        self.drag_has_valid_media = active && has_valid;
    }

    pub fn release_resources(&mut self) {
        self.hero_key = None;
        self.hero_failed = false;
        self.hero_bmp = None;
        self.blur_bmp = None;
        self.blur_brush = None;
        self.cached_brushes = None;
        self.thumbs.clear();
        self.pending_thumbs.clear();
        self.queued_requests.clear();
        self.preset_thumbs.clear();
        self.discover_focused = false;
        self.pending_surrogate = None;
        self.clear_discover_thumbs();
        self.brush = None;
        self.rt = None;
        self.hits.clear();
        self.hover_pos = None;
        self.hovered_idx = None;
        self.dragging_slider = false;
        self.media_drag = None;
        self.drag_hover_files = false;
        self.drag_file_count = 0;
        self.drag_has_valid_media = false;
        self.last_pill_key.clear();
    }

    pub fn invalidate_thumb(&mut self, path: &Path) {
        self.thumbs.retain(|k, _| !eq_path(k, path));
        let lower = path.to_string_lossy().to_lowercase();
        self.pending_thumbs.retain(|(k, _)| k != &lower);
        self.queued_requests.retain(|r| !eq_path(&r.path, path));
        if self
            .media_drag
            .as_ref()
            .is_some_and(|d| eq_path(&d.path, path))
        {
            self.media_drag = None;
        }
        if let Some(HeroKey::Media(p)) = &self.hero_key {
            if eq_path(p, path) {
                self.hero_key = None;
                self.hero_failed = false;
                self.hero_bmp = None;
                self.blur_bmp = None;
                self.blur_brush = None;
            }
        }
    }

    pub fn drain_thumb_requests(&mut self) -> Vec<ThumbReq> {
        std::mem::take(&mut self.queued_requests)
    }

    pub fn apply_decoded_thumb(&mut self, decoded: ThumbDecoded) -> bool {
        self.pending_thumbs
            .remove(&pending_key(&decoded.path, decoded.for_hero));
        let Some(rt) = self.rt.clone() else {
            return false;
        };

        if decoded.for_hero {
            let matches =
                matches!(&self.hero_key, Some(HeroKey::Media(p)) if eq_path(p, &decoded.path));
            if !matches {
                return false;
            }
            if let Some(pixels) = decoded.pixels {
                self.hero_failed = false;
                if !self.has_thumb(&decoded.path) {
                    let (tw, th) = self.thumb_decode_size();
                    let thumb_raw = downsample_bgra(&pixels, decoded.w, decoded.h, tw, th);
                    let tb = Self::create_bgra_bitmap(&rt, &thumb_raw, tw, th)
                        .and_then(|b| Self::create_bitmap_brush(&rt, &b));
                    self.insert_thumb(decoded.path.clone(), tb);
                }
                let small = downsample_bgra(&pixels, decoded.w, decoded.h, BLUR_W, BLUR_H);
                let blurred = box_blur_bgra(&small, BLUR_W, BLUR_H, 6);
                let hero_bmp = Self::create_bgra_bitmap(&rt, &pixels, decoded.w, decoded.h);
                let blur_bmp = Self::create_bgra_bitmap(&rt, &blurred, BLUR_W, BLUR_H);
                self.blur_brush = blur_bmp
                    .as_ref()
                    .and_then(|b| Self::create_bitmap_brush(&rt, b));
                self.hero_bmp = hero_bmp;
                self.blur_bmp = blur_bmp;
                self.update_blur_transform(self.last_w, self.last_h);
            } else {
                self.hero_failed = true;
                self.hero_bmp = None;
                self.blur_bmp = None;
                self.blur_brush = None;
                self.insert_thumb(decoded.path, None);
            }
            return true;
        }

        let brush = decoded
            .pixels
            .and_then(|pixels| Self::create_bgra_bitmap(&rt, &pixels, decoded.w, decoded.h))
            .and_then(|bmp| Self::create_bitmap_brush(&rt, &bmp));
        self.insert_thumb(decoded.path, brush);
        self.reel == ReelMode::Media
    }

    pub fn px_to_dip(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.dpi_scale, y as f32 / self.dpi_scale)
    }

    pub fn on_resize(&mut self) {
        let dpi = unsafe { GetDpiForWindow(self.hwnd).max(96) as f32 };
        self.dpi_scale = dpi / 96.0;
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let w = (rc.right - rc.left).max(1) as u32;
        let h = (rc.bottom - rc.top).max(1) as u32;
        let mut dip_size = None;
        if let Some(rt) = &self.rt {
            unsafe {
                rt.SetDpi(dpi, dpi);
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: w,
                    height: h,
                });
                dip_size = Some(rt.GetSize());
            }
        }
        if let Some(sz) = dip_size {
            self.last_w = sz.width;
            self.last_h = sz.height;
            self.update_blur_transform(sz.width, sz.height);
        }
    }

    pub fn wants_capture(&self) -> bool {
        self.dragging_slider || self.media_drag.is_some()
    }

    pub fn cancel_drag(&mut self) -> bool {
        let mut dirty = false;
        if self.dragging_slider {
            self.dragging_slider = false;
            dirty = true;
        }
        if let Some(d) = self.media_drag.take() {
            if d.active {
                dirty = true;
            }
        }
        dirty
    }

    pub fn on_mouse_down(&mut self, x_px: i32, y_px: i32) -> (HubAction, bool) {
        let (x, y) = self.px_to_dip(x_px, y_px);
        self.hover_pos = Some((x, y));

        let hit = self
            .hits
            .iter()
            .rev()
            .find(|h| contains(&h.rect, x, y))
            .cloned();
        if let Some(h) = hit {
            if matches!(h.action, HubAction::FocusDiscoverSearch) {
                self.discover_focused = true;
                return (HubAction::None, true);
            }
            let focus_dirty = self.clear_search_focus();
            if h.is_slider {
                self.dragging_slider = true;
                self.slider_rect = h.rect;
                return (self.volume_action_from_x(x), true);
            }
            if let (Some(idx), HubAction::SelectMedia(path)) = (h.media_idx, &h.action) {
                let dock = dock_layout(self.last_w, self.last_h);
                let tile_w = (h.rect.right - h.rect.left).max(1.0);
                let tile_h = (h.rect.bottom - h.rect.top).max(1.0);
                self.media_drag = Some(MediaDragState {
                    from_idx: idx,
                    path: path.clone(),
                    start_x: x,
                    start_y: y,
                    cur_x: x,
                    grab_offset_x: (x - h.rect.left).clamp(0.0, tile_w),
                    tile_w,
                    tile_h,
                    strip_x: dock.ix,
                    strip_y: h.rect.top,
                    gap: dock.gap,
                    visible_count: self.last_visible_media.max(idx + 1),
                    active: false,
                    insert_slot: idx,
                });
                return (HubAction::None, focus_dirty);
            }
            return (h.action, focus_dirty);
        }

        let focus_dirty = self.clear_search_focus();
        // Click outside popover dismisses it cleanly before allowing window drag.
        if self.inspector_open {
            self.inspector_open = false;
            return (HubAction::None, true);
        }
        (HubAction::StartWindowDrag, focus_dirty)
    }

    pub fn on_mouse_move(&mut self, x_px: i32, y_px: i32) -> (HubAction, bool) {
        let (x, y) = self.px_to_dip(x_px, y_px);
        self.hover_pos = Some((x, y));
        if self.dragging_slider {
            return (self.volume_action_from_x(x), false);
        }
        if let Some(d) = self.media_drag.as_mut() {
            let mut dirty = false;
            if !d.active && (x - d.start_x).hypot(y - d.start_y) >= 6.0 {
                d.active = true;
                dirty = true;
            }
            if d.active {
                if (x - d.cur_x).abs() >= 0.5 {
                    dirty = true;
                }
                d.cur_x = x;
                let step = (d.tile_w + d.gap).max(1.0);
                let ins = (((x - d.strip_x + d.gap * 0.5) / step).round() as isize)
                    .clamp(0, d.visible_count as isize) as usize;
                if ins != d.insert_slot {
                    d.insert_slot = ins;
                    dirty = true;
                }
            }
            return (HubAction::None, dirty);
        }
        let new_hov = self.hits.iter().rposition(|h| contains(&h.rect, x, y));
        let dirty = new_hov != self.hovered_idx;
        self.hovered_idx = new_hov;
        (HubAction::None, dirty)
    }

    pub fn on_mouse_leave(&mut self) -> bool {
        self.hover_pos = None;
        // Keep active slider or media drag alive while mouse is captured.
        self.hovered_idx.take().is_some()
    }

    pub fn on_mouse_up(&mut self) -> (HubAction, bool) {
        if self.dragging_slider {
            self.dragging_slider = false;
            return (HubAction::None, true);
        }
        if let Some(d) = self.media_drag.take() {
            if !d.active {
                return (HubAction::SelectMedia(d.path), false);
            }
            let to = if d.insert_slot < d.from_idx {
                d.insert_slot
            } else if d.insert_slot > d.from_idx + 1 {
                d.insert_slot - 1
            } else {
                d.from_idx
            };
            if to != d.from_idx {
                return (
                    HubAction::ReorderMedia {
                        from: d.from_idx,
                        to,
                    },
                    false,
                );
            }
            return (HubAction::None, false);
        }
        (HubAction::None, false)
    }

    fn volume_action_from_x(&self, x: f32) -> HubAction {
        let w = (self.slider_rect.right - self.slider_rect.left).max(1.0);
        let t = ((x - self.slider_rect.left) / w).clamp(0.0, 1.0);
        HubAction::SetVolume(t as f64)
    }

    fn ensure_target(&mut self) -> Result<()> {
        if self.rt.is_some() && self.brush.is_some() {
            return Ok(());
        }
        let dpi = unsafe { GetDpiForWindow(self.hwnd).max(96) as f32 };
        self.dpi_scale = dpi / 96.0;
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let w = (rc.right - rc.left).max(1) as u32;
        let h = (rc.bottom - rc.top).max(1) as u32;

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: self.hwnd,
            pixelSize: D2D_SIZE_U {
                width: w,
                height: h,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let rt = unsafe { self.d2d.CreateHwndRenderTarget(&rt_props, &hwnd_props)? };
        let brush = unsafe { rt.CreateSolidColorBrush(&LIGHT_GLASS.ink, None)? };
        self.rt = Some(rt);
        self.brush = Some(brush);
        self.cached_brushes = None;
        Ok(())
    }

    fn ensure_cached_brushes(&mut self, th: &GlassTheme) -> Result<()> {
        if self
            .cached_brushes
            .as_ref()
            .is_some_and(|c| c.is_dark == th.is_dark)
        {
            return Ok(());
        }
        let Some(rt) = self.rt.as_ref() else {
            return Ok(());
        };
        self.cached_brushes = Some(CachedBrushes::new(rt, th)?);
        Ok(())
    }

    fn create_bgra_bitmap(
        rt: &ID2D1HwndRenderTarget,
        pixels: &[u8],
        w: u32,
        h: u32,
    ) -> Option<ID2D1Bitmap> {
        let needed = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if pixels.len() < needed {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(pixels.as_ptr() as *const _),
                w * 4,
                &props,
            )
            .ok()
        }
    }

    fn create_bitmap_brush(
        rt: &ID2D1HwndRenderTarget,
        bmp: &ID2D1Bitmap,
    ) -> Option<ID2D1BitmapBrush> {
        let props = D2D1_BITMAP_BRUSH_PROPERTIES {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            ..Default::default()
        };
        unsafe { rt.CreateBitmapBrush(bmp, Some(&props), None).ok() }
    }

    fn update_blur_transform(&self, win_w: f32, win_h: f32) {
        if let (Some(bmp), Some(bb)) = (&self.blur_bmp, &self.blur_brush) {
            let bsize = unsafe { bmp.GetSize() };
            let xform = Matrix3x2 {
                M11: win_w / bsize.width.max(1.0),
                M12: 0.0,
                M21: 0.0,
                M22: win_h / bsize.height.max(1.0),
                M31: 0.0,
                M32: 0.0,
            };
            unsafe {
                bb.SetTransform(&xform);
            }
        }
    }

    fn thumb_decode_size(&self) -> (u32, u32) {
        let tw = (122.0 * self.dpi_scale).ceil().clamp(122.0, 280.0) as u32;
        let th = (64.0 * self.dpi_scale).ceil().clamp(64.0, 158.0) as u32;
        (tw, th)
    }

    fn get_thumb(&self, path: &Path) -> Option<&ID2D1BitmapBrush> {
        self.thumbs
            .iter()
            .find(|(k, _)| eq_path(k, path))
            .and_then(|(_, v)| v.as_ref())
    }

    fn has_thumb(&self, path: &Path) -> bool {
        self.thumbs.keys().any(|k| eq_path(k, path))
    }

    fn insert_thumb(&mut self, path: PathBuf, brush: Option<ID2D1BitmapBrush>) {
        self.thumbs.retain(|k, _| !eq_path(k, &path));
        self.thumbs.insert(path, brush);
    }

    fn ensure_hero(&mut self, snap: &HubSnapshot<'_>, win_w: f32, win_h: f32) {
        let wanted = match snap.mode {
            Mode::Ambient => HeroKey::Ambient(snap.preset),
            Mode::Shader => match snap.shader_id {
                Some(id) => HeroKey::Shader(id.to_string()),
                None => match snap.current_path {
                    Some(p) => HeroKey::Media(p.to_path_buf()),
                    None => HeroKey::Ambient(snap.preset),
                },
            },
            Mode::Image | Mode::Video => match snap.current_path {
                Some(p) => HeroKey::Media(p.to_path_buf()),
                None => HeroKey::Ambient(snap.preset),
            },
        };
        let Some(rt) = self.rt.clone() else {
            return;
        };

        match &wanted {
            HeroKey::Ambient(preset) => {
                if self.hero_key.as_ref() == Some(&wanted) && self.hero_bmp.is_some() {
                    return;
                }
                let raw = render_ambient_bgra(*preset, AMB_HERO_W, AMB_HERO_H, 0.20);
                let small = downsample_bgra(&raw, AMB_HERO_W, AMB_HERO_H, BLUR_W, BLUR_H);
                let blurred = box_blur_bgra(&small, BLUR_W, BLUR_H, 6);
                let hero_bmp = Self::create_bgra_bitmap(&rt, &raw, AMB_HERO_W, AMB_HERO_H);
                let blur_bmp = Self::create_bgra_bitmap(&rt, &blurred, BLUR_W, BLUR_H);
                self.blur_brush = blur_bmp
                    .as_ref()
                    .and_then(|b| Self::create_bitmap_brush(&rt, b));
                self.hero_key = Some(wanted);
                self.hero_failed = false;
                self.hero_bmp = hero_bmp;
                self.blur_bmp = blur_bmp;
                self.update_blur_transform(win_w, win_h);
            }
            HeroKey::Shader(id) => {
                if self.hero_key.as_ref() == Some(&wanted) && self.hero_bmp.is_some() {
                    return;
                }
                let raw = crate::shaders_builtin::find_builtin_shader(id)
                    .and_then(|s| {
                        let full = crate::shaders_builtin::build_full_hlsl(s.hlsl);
                        crate::shader::render_shader_frames_bgra(
                            &full,
                            SHADER_HERO_W,
                            SHADER_HERO_H,
                            1,
                            crate::shader::ShaderParams::default(),
                        )
                    })
                    .and_then(|mut fs| fs.pop())
                    .unwrap_or_else(|| {
                        render_ambient_bgra(snap.preset, SHADER_HERO_W, SHADER_HERO_H, 0.2)
                    });
                let small = downsample_bgra(&raw, SHADER_HERO_W, SHADER_HERO_H, BLUR_W, BLUR_H);
                let blurred = box_blur_bgra(&small, BLUR_W, BLUR_H, 6);
                let hero_bmp = Self::create_bgra_bitmap(&rt, &raw, SHADER_HERO_W, SHADER_HERO_H);
                let blur_bmp = Self::create_bgra_bitmap(&rt, &blurred, BLUR_W, BLUR_H);
                self.blur_brush = blur_bmp
                    .as_ref()
                    .and_then(|b| Self::create_bitmap_brush(&rt, b));
                self.hero_key = Some(wanted);
                self.hero_failed = false;
                self.hero_bmp = hero_bmp;
                self.blur_bmp = blur_bmp;
                self.update_blur_transform(win_w, win_h);
            }
            HeroKey::Media(path) => {
                let pkey = pending_key(path, true);
                let is_pending = self.pending_thumbs.contains(&pkey);
                if self.hero_key.as_ref() == Some(&wanted)
                    && (self.hero_bmp.is_some() || is_pending || self.hero_failed)
                {
                    return;
                }

                let mut rc = RECT::default();
                unsafe {
                    let _ = GetClientRect(self.hwnd, &mut rc);
                }
                let hero_w = (rc.right - rc.left).max(1).clamp(320, HERO_W as i32) as u32;
                let hero_h = (rc.bottom - rc.top).max(1).clamp(200, HERO_H as i32) as u32;

                self.hero_key = Some(wanted.clone());
                self.hero_failed = false;
                self.hero_bmp = None;
                self.blur_bmp = None;
                self.blur_brush = None;
                if !is_pending {
                    self.pending_thumbs.insert(pkey);
                    self.queued_requests.push(ThumbReq {
                        path: path.clone(),
                        w: hero_w,
                        h: hero_h,
                        for_hero: true,
                    });
                }
            }
        }
    }

    fn ensure_thumb(&mut self, path: &Path) {
        if self.has_thumb(path) {
            return;
        }
        let pkey = pending_key(path, false);
        if self.pending_thumbs.contains(&pkey) {
            return;
        }
        let (tw, th) = self.thumb_decode_size();
        self.pending_thumbs.insert(pkey);
        self.queued_requests.push(ThumbReq {
            path: path.to_path_buf(),
            w: tw,
            h: th,
            for_hero: false,
        });
    }

    fn ensure_discover_thumbs(&mut self, items: &[DiscoverItem]) {
        let (tw, th) = self.thumb_decode_size();
        for item in items {
            if item.thumb_url.is_empty() {
                continue;
            }
            let needs_fetch = with_discover_key(item.source, &item.id, |key| {
                !self.discover_thumbs.contains_key(key)
                    && !self.queued_discover_thumbs.contains(key)
            });
            if needs_fetch {
                let key = format!("{}:{}", item.source.as_str(), item.id);
                self.queued_discover_thumbs.insert(key);
                self.pending_discover_thumbs.push((
                    item.source,
                    item.id.clone(),
                    item.thumb_url.clone(),
                    tw,
                    th,
                ));
            }
        }
    }

    fn get_discover_thumb(
        &self,
        source: DiscoverSource,
        item_id: &str,
    ) -> Option<&ID2D1BitmapBrush> {
        with_discover_key(source, item_id, |key| {
            self.discover_thumbs.get(key).and_then(|v| v.as_ref())
        })
    }

    fn ensure_preset_thumb(&mut self, preset: AmbientPreset) {
        if self.preset_thumbs.contains_key(&preset) {
            return;
        }
        let Some(rt) = self.rt.clone() else {
            return;
        };
        let raw = render_ambient_bgra(preset, 128, 72, 0.18);
        if let Some(bb) = Self::create_bgra_bitmap(&rt, &raw, 128, 72)
            .and_then(|bmp| Self::create_bitmap_brush(&rt, &bmp))
        {
            self.preset_thumbs.insert(preset, bb);
        }
    }

    fn measure_text_w(&self, text: &str, fmt: &IDWriteTextFormat, max_w: f32) -> f32 {
        with_utf16(text, |wide| {
            let Ok(layout) = (unsafe { self.dw.CreateTextLayout(wide, fmt, max_w, 38.0) }) else {
                return (text.chars().count() as f32 * 6.8).min(max_w);
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                metrics.widthIncludingTrailingWhitespace.min(max_w)
            } else {
                (text.chars().count() as f32 * 6.8).min(max_w)
            }
        })
    }

    fn is_hovered(&self, r: &D2D_RECT_F) -> bool {
        self.hover_pos
            .map(|(x, y)| contains(r, x, y))
            .unwrap_or(false)
    }

    fn resolve_status_pill<'a>(
        &mut self,
        snap: &HubSnapshot<'_>,
        th: &GlassTheme,
        s: &'static Strings,
    ) -> (D2D1_COLOR_F, Cow<'a, str>, Cow<'a, str>, f32, f32) {
        let (dot_col, title, meta): (D2D1_COLOR_F, Cow<'a, str>, Cow<'a, str>) =
            if let Some(err) = snap.error_banner {
                let msg = match err {
                    BannerError::Missing => s.status_missing,
                    BannerError::OpenFailed => s.status_open_err,
                };
                (th.danger, Cow::Borrowed(msg), Cow::Borrowed(""))
            } else {
                let dot = if snap.user_paused {
                    th.status_warn
                } else if snap.auto_paused {
                    th.ink_muted
                } else {
                    th.status_ok
                };
                let name = match snap.mode {
                    Mode::Ambient => Cow::Borrowed(preset_name(snap.preset, s)),
                    Mode::Shader => snap
                        .shader_id
                        .and_then(crate::shaders_builtin::find_builtin_shader)
                        .map(|d| {
                            Cow::Borrowed(if snap.lang == Lang::Vi {
                                d.title_vi
                            } else {
                                d.title_en
                            })
                        })
                        .or_else(|| {
                            snap.current_path
                                .and_then(|p| p.file_name())
                                .map(|n| Cow::Owned(n.to_string_lossy().into_owned()))
                        })
                        .unwrap_or(Cow::Borrowed("Shader")),
                    Mode::Image | Mode::Video => snap
                        .current_path
                        .and_then(|p| p.file_name())
                        .map(|n| Cow::Owned(n.to_string_lossy().into_owned()))
                        .unwrap_or(Cow::Borrowed("LitePaper")),
                };
                let meta = if snap.user_paused {
                    Cow::Borrowed(s.status_paused)
                } else if snap.auto_paused {
                    match snap.auto_pause_reason {
                        AutoPauseReason::Battery => Cow::Borrowed(s.status_auto_bat),
                        _ => Cow::Borrowed(s.status_auto_fs),
                    }
                } else if snap.mode == Mode::Ambient {
                    Cow::Borrowed(s.reel_ambient)
                } else if snap.native_size.0 > 0 && snap.native_size.1 > 0 {
                    Cow::Owned(format!("{} × {}", snap.native_size.0, snap.native_size.1))
                } else {
                    Cow::Borrowed("")
                };
                (dot, name, meta)
            };

        let cached_hit = self
            .last_pill_key
            .split_once('\0')
            .is_some_and(|(lt, lm)| lt == title.as_ref() && lm == meta.as_ref());
        let (title_w, meta_w) = if cached_hit {
            self.last_pill_w
        } else {
            let tw = self.measure_text_w(&title, &self.fonts.pill_title, 260.0);
            let mw = if meta.is_empty() {
                0.0
            } else {
                16.0 + self.measure_text_w(&meta, &self.fonts.pill_meta, 120.0)
            };
            self.last_pill_key.clear();
            self.last_pill_key.push_str(&title);
            self.last_pill_key.push('\0');
            self.last_pill_key.push_str(&meta);
            self.last_pill_w = (tw, mw);
            (tw, mw)
        };
        (dot_col, title, meta, title_w, meta_w)
    }

    pub fn render(&mut self, snap: &HubSnapshot<'_>) -> bool {
        if self.ensure_target().is_err() {
            return false;
        }
        let th = theme_for(snap.is_dark);
        if self.ensure_cached_brushes(&th).is_err() {
            return false;
        }

        let Some(rt_sz) = self.rt.as_ref().map(|rt| unsafe { rt.GetSize() }) else {
            return false;
        };
        let w = rt_sz.width;
        let h = rt_sz.height;
        self.last_w = w;
        self.last_h = h;

        self.ensure_hero(snap, w, h);
        match self.reel {
            ReelMode::Media => {
                let top = &snap.library[..snap.library.len().min(6)];
                self.last_visible_media = top.len();
                self.thumbs.retain(|k, _| top.iter().any(|p| eq_path(k, p)));
                for p in top {
                    self.ensure_thumb(p);
                }
                if self
                    .media_drag
                    .as_ref()
                    .is_some_and(|d| d.from_idx >= top.len() || !eq_path(&top[d.from_idx], &d.path))
                {
                    self.media_drag = None;
                }
            }
            ReelMode::Ambient => {
                self.last_visible_media = 0;
                for p in AmbientPreset::ALL {
                    self.ensure_preset_thumb(p);
                }
            }
            ReelMode::Discover => {
                self.last_visible_media = 0;
                let top = &snap.discover_items[..snap.discover_items.len().min(6)];
                self.ensure_discover_thumbs(top);
            }
        }

        let s = strings(snap.lang);
        let (dot_col, pill_title, pill_meta, title_w, meta_w) =
            self.resolve_status_pill(snap, &th, s);
        let pill = StatusPill {
            dot_col,
            title: &pill_title,
            meta: &pill_meta,
            title_w,
            meta_w,
        };

        let Some(rt) = self.rt.clone() else {
            return false;
        };
        let Some(brush) = self.brush.clone() else {
            return false;
        };
        let Some(cb) = self.cached_brushes.as_ref() else {
            return false;
        };

        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();

        let ctx = PaintCtx {
            rt: &rt,
            brush: &brush,
            cb,
            w,
            h,
            th: &th,
            s,
            snap,
        };

        unsafe {
            rt.BeginDraw();
            if self.hero_bmp.is_none() {
                rt.Clear(Some(&if th.is_dark {
                    rgb(0x0E, 0x0F, 0x14)
                } else {
                    rgb(0xEC, 0xEE, 0xF2)
                }));
            }
        }

        // 1. Full-bleed live wallpaper stage
        self.draw_full_bleed_hero(&ctx);
        self.draw_stage_vignette(&ctx);

        // 2. Top-left floating frosted status pill
        self.draw_status_pill(&ctx, &pill);

        // 3. Top-right floating frosted utility capsule
        self.draw_utility_bar(&ctx, &mut hits);

        // 4. Center stage Play/Pause medallion (Video mode only)
        if snap.mode == Mode::Video {
            self.draw_video_medallion(&ctx, &mut hits);
        }

        // 5. Bottom floating Spatial Glass Dock
        self.draw_dock(&ctx, &mut hits);

        // 5b. Floating frosted Discover bar (below inspector popover)
        if self.reel == ReelMode::Discover {
            self.draw_discover_bar(&ctx, &mut hits);
        }

        // 6. Toggleable floating glass Inspector popover
        if self.inspector_open {
            self.draw_inspector(&ctx, &mut hits);
        }

        // 7. Drag-and-drop overlay
        if self.drag_hover_files {
            self.draw_drag_hover_overlay(&ctx);
        }

        let failed = unsafe { rt.EndDraw(None, None) }.is_err();
        if failed {
            self.release_resources();
        } else {
            self.hovered_idx = self
                .hover_pos
                .and_then(|(x, y)| hits.iter().rposition(|hr| contains(&hr.rect, x, y)));
            self.hits = hits;
        }
        failed
    }

    fn draw_full_bleed_hero(&self, ctx: &PaintCtx<'_>) {
        if let Some(bmp) = &self.hero_bmp {
            let dst = rect(0.0, 0.0, ctx.w, ctx.h);
            unsafe {
                ctx.rt.DrawBitmap(
                    bmp,
                    Some(&dst),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        } else {
            draw_preset_gradient(
                ctx.rt,
                ctx.brush,
                rrect(0.0, 0.0, ctx.w, ctx.h, 0.0),
                ctx.snap.preset,
            );
        }
    }

    fn draw_stage_vignette(&self, ctx: &PaintCtx<'_>) {
        unsafe {
            ctx.cb
                .vig_top
                .SetStartPoint(D2D_POINT_2F { x: 0.0, y: 0.0 });
            ctx.cb.vig_top.SetEndPoint(D2D_POINT_2F { x: 0.0, y: 88.0 });
            ctx.rt
                .FillRectangle(&rect(0.0, 0.0, ctx.w, 88.0), &ctx.cb.vig_top);

            ctx.cb.vig_bot.SetStartPoint(D2D_POINT_2F {
                x: 0.0,
                y: ctx.h - 190.0,
            });
            ctx.cb
                .vig_bot
                .SetEndPoint(D2D_POINT_2F { x: 0.0, y: ctx.h });
            ctx.rt
                .FillRectangle(&rect(0.0, ctx.h - 190.0, ctx.w, ctx.h), &ctx.cb.vig_bot);
        }
    }

    /// Real frosted-glass surface: drop shadow + cached wallpaper blur refraction +
    /// cached directional frost gradient + crisp specular rim.
    fn draw_glass_panel(&self, ctx: &PaintCtx<'_>, rr: D2D1_ROUNDED_RECT, elevated: bool) {
        let s1 = rrect(
            rr.rect.left - 1.0,
            rr.rect.top + 6.0,
            rr.rect.right + 1.0,
            rr.rect.bottom + 12.0,
            rr.radiusX + 2.0,
        );
        let s2 = rrect(
            rr.rect.left,
            rr.rect.top + 2.0,
            rr.rect.right,
            rr.rect.bottom + 5.0,
            rr.radiusX + 0.5,
        );
        fill_rrect(ctx.rt, ctx.brush, s1, rgba(0, 0, 0, ctx.th.shadow_b));
        fill_rrect(ctx.rt, ctx.brush, s2, rgba(0, 0, 0, ctx.th.shadow_a));

        if let Some(bb) = &self.blur_brush {
            unsafe {
                ctx.rt.FillRoundedRectangle(&rr, bb);
            }
        }

        let grad = if elevated {
            &ctx.cb.popover
        } else {
            &ctx.cb.frost
        };
        unsafe {
            grad.SetStartPoint(D2D_POINT_2F {
                x: rr.rect.left,
                y: rr.rect.top,
            });
            grad.SetEndPoint(D2D_POINT_2F {
                x: rr.rect.left,
                y: rr.rect.bottom,
            });
            ctx.rt.FillRoundedRectangle(&rr, grad);
        }

        stroke_rrect(ctx.rt, ctx.brush, rr, ctx.th.rim_outer, 1.0);
        let inner = rrect(
            rr.rect.left + 0.8,
            rr.rect.top + 0.8,
            rr.rect.right - 0.8,
            rr.rect.bottom - 0.8,
            (rr.radiusX - 0.8).max(1.0),
        );
        stroke_rrect(ctx.rt, ctx.brush, inner, ctx.th.rim, 0.9);
        unsafe {
            ctx.brush.SetColor(&ctx.th.specular_top);
            let pad = rr.radiusX.min(18.0);
            if rr.rect.right - rr.rect.left > pad * 2.5 {
                ctx.rt.DrawLine(
                    D2D_POINT_2F {
                        x: rr.rect.left + pad,
                        y: rr.rect.top + 0.9,
                    },
                    D2D_POINT_2F {
                        x: rr.rect.right - pad,
                        y: rr.rect.top + 0.9,
                    },
                    ctx.brush,
                    0.9,
                    &self.stroke_round,
                );
            }
        }
    }

    fn draw_status_pill(&self, ctx: &PaintCtx<'_>, pill: &StatusPill<'_>) {
        let pill_w = (32.0 + pill.title_w + pill.meta_w + 16.0).clamp(112.0, 440.0);
        let pr = rrect(20.0, 18.0, 20.0 + pill_w, 56.0, 19.0);
        self.draw_glass_panel(ctx, pr, false);

        fill_circle(ctx.rt, ctx.brush, 36.0, 37.0, 3.6, pill.dot_col);
        let title_r = rect(47.0, 18.0, 47.0 + pill.title_w + 4.0, 56.0);
        draw_text(
            ctx.rt,
            ctx.brush,
            pill.title,
            &self.fonts.pill_title,
            title_r,
            ctx.th.ink,
        );

        if !pill.meta.is_empty() {
            let dot_x = 47.0 + pill.title_w + 9.0;
            if dot_x + 10.0 < pr.rect.right - 10.0 {
                fill_circle(ctx.rt, ctx.brush, dot_x, 37.0, 1.5, ctx.th.ink_muted);
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    pill.meta,
                    &self.fonts.pill_meta,
                    rect(dot_x + 7.0, 18.0, pr.rect.right - 12.0, 56.0),
                    ctx.th.ink_muted,
                );
            }
        }
    }

    fn draw_utility_bar(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let bar_w = 192.0;
        let bx = ctx.w - 20.0 - bar_w;
        let br = rrect(bx, 18.0, bx + bar_w, 56.0, 19.0);
        self.draw_glass_panel(ctx, br, false);

        // 1. Theme toggle (Sun / Moon)
        let r_theme = rrect(bx + 5.0, 22.0, bx + 40.0, 52.0, 15.0);
        let th_hov = self.is_hovered(&r_theme.rect);
        if th_hov {
            fill_rrect(ctx.rt, ctx.brush, r_theme, ctx.th.hover);
        }
        let tc = if th_hov { ctx.th.accent } else { ctx.th.ink };
        let tcx = (r_theme.rect.left + r_theme.rect.right) * 0.5;
        if ctx.th.is_dark {
            self.draw_moon_icon(ctx, tcx, 37.0, tc);
        } else {
            self.draw_sun_icon(ctx, tcx, 37.0, tc);
        }
        push_hit(hits, r_theme.rect, HubAction::ToggleTheme);

        // 2. Language toggle (VI / EN)
        let r_lang = rrect(bx + 42.0, 22.0, bx + 78.0, 52.0, 15.0);
        if self.is_hovered(&r_lang.rect) {
            fill_rrect(ctx.rt, ctx.brush, r_lang, ctx.th.hover);
        }
        let ltxt = if ctx.snap.lang == Lang::Vi {
            "VI"
        } else {
            "EN"
        };
        draw_text(
            ctx.rt,
            ctx.brush,
            ltxt,
            &self.fonts.micro_center,
            r_lang.rect,
            ctx.th.ink,
        );
        push_hit(hits, r_lang.rect, HubAction::ToggleLang);

        // 3. Inspector toggle (Sliders)
        let r_insp = rrect(bx + 80.0, 22.0, bx + 115.0, 52.0, 15.0);
        let insp_hov = self.is_hovered(&r_insp.rect);
        if self.inspector_open {
            fill_rrect(ctx.rt, ctx.brush, r_insp, ctx.th.pill_active);
        } else if insp_hov {
            fill_rrect(ctx.rt, ctx.brush, r_insp, ctx.th.hover);
        }
        self.draw_sliders_icon(
            ctx,
            (r_insp.rect.left + r_insp.rect.right) * 0.5,
            37.0,
            if self.inspector_open {
                ctx.th.pill_active_ink
            } else {
                ctx.th.ink
            },
        );
        push_hit(hits, r_insp.rect, HubAction::ToggleInspector);

        // Subtle divider before window controls
        fill_rect(
            ctx.rt,
            ctx.brush,
            rect(bx + 120.5, 28.0, bx + 121.5, 46.0),
            ctx.th.divider,
        );

        // 4. Minimize
        let r_min = rrect(bx + 126.0, 22.0, bx + 155.0, 52.0, 14.0);
        if self.is_hovered(&r_min.rect) {
            fill_rrect(ctx.rt, ctx.brush, r_min, ctx.th.hover);
        }
        self.draw_minus_glyph(
            ctx,
            (r_min.rect.left + r_min.rect.right) * 0.5,
            37.5,
            ctx.th.ink_soft,
        );
        push_hit(hits, r_min.rect, HubAction::Minimize);

        // 5. Close (hide to tray)
        let r_cls = rrect(bx + 157.0, 22.0, bx + 187.0, 52.0, 14.0);
        let cls_hov = self.is_hovered(&r_cls.rect);
        if cls_hov {
            fill_rrect(ctx.rt, ctx.brush, r_cls, ctx.th.danger);
        }
        self.draw_x_glyph(
            ctx,
            (r_cls.rect.left + r_cls.rect.right) * 0.5,
            37.0,
            if cls_hov {
                rgb(0xFF, 0xFF, 0xFF)
            } else {
                ctx.th.ink_soft
            },
            3.6,
        );
        push_hit(hits, r_cls.rect, HubAction::HideToTray);
    }

    fn draw_video_medallion(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let cx = ctx.w * 0.5;
        let cy = if self.reel == ReelMode::Discover {
            190.0
        } else {
            ((ctx.h - DOCK_H - 14.0 + 56.0) * 0.5).round()
        };
        let rad = 30.0;
        let rr = rrect(cx - rad, cy - rad, cx + rad, cy + rad, rad);
        let hov = self.is_hovered(&rr.rect);
        let paused = ctx.snap.user_paused || ctx.snap.auto_paused;

        self.draw_glass_panel(ctx, rr, hov || paused);
        if paused {
            stroke_rrect(ctx.rt, ctx.brush, rr, ctx.th.accent, 1.5);
            self.draw_play_glyph(ctx, cx + 1.8, cy, ctx.th.accent);
        } else {
            self.draw_pause_glyph(ctx, cx, cy, ctx.th.ink);
        }
        push_hit(hits, rr.rect, HubAction::TogglePause);
    }

    fn draw_dock(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let dl = dock_layout(ctx.w, ctx.h);
        let drr = rrect(dl.x, dl.y, dl.x + dl.w, dl.y + DOCK_H, DOCK_RAD);
        self.draw_glass_panel(ctx, drr, false);

        let ix = dl.ix;
        let ir = dl.ir;
        let cy = dl.y + 24.0;
        let th = ctx.th;
        let snap = ctx.snap;

        // Primary CTA pill: + Open
        let open_r = rrect(ix, cy - 16.0, ix + 104.0, cy + 16.0, 16.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            open_r,
            if self.is_hovered(&open_r.rect) {
                th.primary_hover
            } else {
                th.primary_bg
            },
        );
        self.draw_plus_glyph(ctx, ix + 20.0, cy, th.primary_ink, (4.6, 1.8));
        draw_text(
            ctx.rt,
            ctx.brush,
            ctx.s.btn_open,
            &self.fonts.btn_center,
            rect(ix + 24.0, cy - 16.0, open_r.rect.right - 8.0, cy + 16.0),
            th.primary_ink,
        );
        push_hit(hits, open_r.rect, HubAction::OpenFile);

        // Play / Pause circular glass button
        let pp_r = rrect(ix + 114.0, cy - 16.0, ix + 146.0, cy + 16.0, 16.0);
        let pp_hov = self.is_hovered(&pp_r.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            pp_r,
            if snap.user_paused {
                th.accent_soft
            } else if pp_hov {
                th.hover
            } else {
                th.track
            },
        );
        if snap.user_paused {
            stroke_rrect(ctx.rt, ctx.brush, pp_r, th.accent, 1.1);
            self.draw_play_glyph(ctx, ix + 131.2, cy, th.accent);
        } else {
            self.draw_pause_glyph(ctx, ix + 130.0, cy, th.ink);
        }
        push_hit(hits, pp_r.rect, HubAction::TogglePause);

        // Mute circular glass button
        let m_r = rrect(ix + 154.0, cy - 16.0, ix + 186.0, cy + 16.0, 16.0);
        let m_hov = self.is_hovered(&m_r.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            m_r,
            if !snap.muted {
                th.accent_soft
            } else if m_hov {
                th.hover
            } else {
                th.track
            },
        );
        if !snap.muted {
            stroke_rrect(ctx.rt, ctx.brush, m_r, th.accent, 1.1);
        }
        self.draw_speaker_glyph(
            ctx,
            ix + 170.0,
            cy,
            snap.muted,
            if snap.muted { th.ink_soft } else { th.accent },
        );
        push_hit(hits, m_r.rect, HubAction::ToggleMute);

        // Inline volume scrubber
        let sl = rect(ix + 198.0, cy - 14.0, ix + 282.0, cy + 14.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            rrect(sl.left, cy - 2.0, sl.right, cy + 2.0, 2.0),
            th.track,
        );
        let fx = sl.left + (sl.right - sl.left) * snap.volume.clamp(0.0, 1.0) as f32;
        fill_rrect(
            ctx.rt,
            ctx.brush,
            rrect(sl.left, cy - 2.0, fx, cy + 2.0, 2.0),
            if snap.muted { th.ink_muted } else { th.accent },
        );
        fill_circle(ctx.rt, ctx.brush, fx, cy + 0.6, 6.2, rgba(0, 0, 0, 0.22));
        fill_circle(
            ctx.rt,
            ctx.brush,
            fx,
            cy,
            if self.dragging_slider { 6.6 } else { 5.8 },
            rgb(0xFF, 0xFF, 0xFF),
        );
        hits.push(HitRegion {
            rect: sl,
            action: HubAction::SetVolume(snap.volume),
            is_slider: true,
            media_idx: None,
        });

        // Fit cycle pill
        let fit_txt = match snap.fit_mode {
            FitMode::Fill => ctx.s.fit_fill,
            FitMode::Fit => ctx.s.fit_fit,
            FitMode::Stretch => ctx.s.fit_stretch,
        };
        let fit_r = rrect(ix + 296.0, cy - 14.0, ix + 368.0, cy + 14.0, 14.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            fit_r,
            if self.is_hovered(&fit_r.rect) {
                th.hover
            } else {
                th.track
            },
        );
        stroke_rrect(ctx.rt, ctx.brush, fit_r, th.divider, 0.8);
        draw_text(
            ctx.rt,
            ctx.brush,
            fit_txt,
            &self.fonts.caption_center,
            fit_r.rect,
            th.ink,
        );
        push_hit(hits, fit_r.rect, HubAction::CycleFit);

        // Right: Re-attach desktop circular icon button
        let re_r = rrect(ir - 32.0, cy - 16.0, ir, cy + 16.0, 16.0);
        let re_hov = self.is_hovered(&re_r.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            re_r,
            if re_hov { th.hover } else { th.track },
        );
        self.draw_refresh_icon(
            ctx,
            ir - 16.0,
            cy,
            if re_hov { th.accent } else { th.ink_soft },
        );
        push_hit(hits, re_r.rect, HubAction::Reattach);

        // Right: Reel mode switcher (Media | Ambient | Discover)
        let sw_r = rrect(ir - 280.0, cy - 15.0, ir - 42.0, cy + 15.0, 15.0);
        fill_rrect(ctx.rt, ctx.brush, sw_r, th.track);
        let third = (sw_r.rect.right - sw_r.rect.left - 4.0) / 3.0;
        let tabs = [
            (ReelMode::Media, ctx.s.reel_media),
            (ReelMode::Ambient, ctx.s.reel_ambient),
            (ReelMode::Discover, ctx.s.reel_discover),
        ];
        for (i, (mode, label)) in tabs.iter().enumerate() {
            let l = sw_r.rect.left + 2.0 + i as f32 * third;
            let tab = rrect(
                l,
                sw_r.rect.top + 2.0,
                l + third,
                sw_r.rect.bottom - 2.0,
                13.0,
            );
            let active = self.reel == *mode;
            if active {
                fill_rrect(ctx.rt, ctx.brush, tab, th.pill_active);
            } else if self.is_hovered(&tab.rect) {
                fill_rrect(ctx.rt, ctx.brush, tab, th.hover);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                label,
                &self.fonts.seg_center,
                tab.rect,
                if active {
                    th.pill_active_ink
                } else {
                    th.ink_soft
                },
            );
            let action = if *mode == ReelMode::Discover {
                HubAction::OpenGallery
            } else {
                HubAction::SetReel(*mode)
            };
            push_hit(hits, tab.rect, action);
        }

        // Hairline divider
        fill_rect(
            ctx.rt,
            ctx.brush,
            rect(ix, dl.y + 46.0, ir, dl.y + 47.0),
            th.divider,
        );

        match self.reel {
            ReelMode::Media => self.draw_media_reel(ctx, &dl, hits),
            ReelMode::Ambient => self.draw_ambient_reel(ctx, &dl, hits),
            ReelMode::Discover => self.draw_discover_reel(ctx, &dl, hits),
        }
    }

    fn draw_discover_bar(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let dl = dock_layout(ctx.w, ctx.h);
        let top = dl.y - 54.0;
        let bot = dl.y - 10.0;
        let cy = (top + bot) * 0.5;
        let rr = rrect(dl.x, top, dl.x + dl.w, bot, 22.0);
        self.draw_glass_panel(ctx, rr, false);

        let th = ctx.th;
        let snap = ctx.snap;
        let bx = dl.x + 10.0;
        let br = dl.x + dl.w - 10.0;
        let usable = br - bx;

        // 1. Source chips capsule (316px: 2px pad + 56 + 58 + 82 + 60 + 56 + 2px pad)
        let chips_w = 316.0;
        let chips_r = rrect(bx, cy - 15.0, bx + chips_w, cy + 15.0, 15.0);
        fill_rrect(ctx.rt, ctx.brush, chips_r, th.track);
        let chips = [
            (DiscoverSource::Bing, 56.0),
            (DiscoverSource::Nasa, 58.0),
            (DiscoverSource::Wallhaven, 82.0),
            (DiscoverSource::Video, 60.0),
            (DiscoverSource::Wiki, 56.0),
        ];
        let mut cx = bx + 2.0;
        for (src, w) in chips {
            let label = discover_source_label(src, ctx.s);
            let cr = rrect(cx, cy - 13.0, cx + w, cy + 13.0, 13.0);
            let active = snap.discover_source == src;
            if active {
                fill_rrect(ctx.rt, ctx.brush, cr, th.pill_active);
            } else if self.is_hovered(&cr.rect) {
                fill_rrect(ctx.rt, ctx.brush, cr, th.hover);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                label,
                &self.fonts.seg_center,
                cr.rect,
                if active {
                    th.pill_active_ink
                } else {
                    th.ink_soft
                },
            );
            push_hit(hits, cr.rect, HubAction::SetDiscoverSource(src));
            cx += w;
        }

        // 2. Search input pill (312px at 860w; scales cleanly if narrower)
        let sx = bx + chips_w + 10.0;
        let search_w = (usable - 464.0).max(120.0);
        let sr = rrect(sx, cy - 15.0, sx + search_w, cy + 15.0, 15.0);
        fill_rrect(ctx.rt, ctx.brush, sr, th.track);
        stroke_rrect(
            ctx.rt,
            ctx.brush,
            sr,
            if self.discover_focused {
                th.accent
            } else {
                th.divider
            },
            if self.discover_focused { 1.2 } else { 0.8 },
        );
        self.draw_magnifier_icon(
            ctx,
            sx + 15.0,
            cy,
            if self.discover_focused {
                th.accent
            } else {
                th.ink_muted
            },
        );
        push_hit(hits, sr.rect, HubAction::FocusDiscoverSearch);

        let text_l = sx + 28.0;
        let text_r = sx + search_w - 26.0;
        let max_text_w = (text_r - text_l - 2.0).max(16.0);
        if self.discover_query.is_empty() {
            draw_text(
                ctx.rt,
                ctx.brush,
                ctx.s.disc_search_ph,
                &self.fonts.row_label,
                rect(text_l, cy - 15.0, text_r, cy + 15.0),
                th.ink_muted,
            );
            if self.discover_focused {
                unsafe {
                    ctx.brush.SetColor(&th.accent);
                    ctx.rt.DrawLine(
                        D2D_POINT_2F {
                            x: text_l,
                            y: cy - 7.5,
                        },
                        D2D_POINT_2F {
                            x: text_l,
                            y: cy + 7.5,
                        },
                        ctx.brush,
                        1.4,
                        None,
                    );
                }
            }
        } else {
            let visible = tail_slice_to_fit(&self.discover_query, max_text_w, |t| {
                self.measure_text_w(t, &self.fonts.row_label, 4096.0)
            });
            draw_text(
                ctx.rt,
                ctx.brush,
                visible,
                &self.fonts.row_label,
                rect(text_l, cy - 15.0, text_r, cy + 15.0),
                th.ink,
            );
            if self.discover_focused {
                let tw = self.measure_text_w(visible, &self.fonts.row_label, max_text_w);
                let caret_x = (text_l + tw + 1.0).min(text_r);
                unsafe {
                    ctx.brush.SetColor(&th.accent);
                    ctx.rt.DrawLine(
                        D2D_POINT_2F {
                            x: caret_x,
                            y: cy - 7.5,
                        },
                        D2D_POINT_2F {
                            x: caret_x,
                            y: cy + 7.5,
                        },
                        ctx.brush,
                        1.4,
                        None,
                    );
                }
            }

            let clr_r = rrect(
                sx + search_w - 24.0,
                cy - 10.0,
                sx + search_w - 4.0,
                cy + 10.0,
                10.0,
            );
            let clr_hov = self.is_hovered(&clr_r.rect);
            fill_rrect(
                ctx.rt,
                ctx.brush,
                clr_r,
                if clr_hov { th.hover } else { th.toggle_off },
            );
            self.draw_x_glyph(
                ctx,
                (clr_r.rect.left + clr_r.rect.right) * 0.5,
                cy,
                if clr_hov { th.ink } else { th.ink_soft },
                2.8,
            );
            push_hit(hits, clr_r.rect, HubAction::ClearDiscoverSearch);
        }

        // 3. Prev / Page / Next (88px)
        let px = sx + search_w + 10.0;
        let prev_enabled = snap.discover_page > 1 && !snap.discover_loading;
        let prev_r = rrect(px, cy - 14.0, px + 28.0, cy + 14.0, 14.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            prev_r,
            if prev_enabled && self.is_hovered(&prev_r.rect) {
                th.hover
            } else {
                th.track
            },
        );
        self.draw_chevron_glyph(
            ctx,
            px + 14.0,
            cy,
            true,
            if prev_enabled { th.ink } else { th.ink_muted },
        );
        if prev_enabled {
            push_hit(hits, prev_r.rect, HubAction::DiscoverPage(-1));
        }

        let mut pbuf = [0u8; 16];
        let ptxt = format_u32_stack(snap.discover_page.max(1), &mut pbuf);
        draw_text(
            ctx.rt,
            ctx.brush,
            ptxt,
            &self.fonts.caption_center,
            rect(px + 28.0, cy - 14.0, px + 60.0, cy + 14.0),
            th.ink_soft,
        );

        let next_enabled = snap.discover_has_more && !snap.discover_loading;
        let next_r = rrect(px + 60.0, cy - 14.0, px + 88.0, cy + 14.0, 14.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            next_r,
            if next_enabled && self.is_hovered(&next_r.rect) {
                th.hover
            } else {
                th.track
            },
        );
        self.draw_chevron_glyph(
            ctx,
            px + 74.0,
            cy,
            false,
            if next_enabled { th.ink } else { th.ink_muted },
        );
        if next_enabled {
            push_hit(hits, next_r.rect, HubAction::DiscoverPage(1));
        }

        // 4. Refresh circle (32x32)
        let rx = px + 96.0;
        let ref_r = rrect(rx, cy - 16.0, rx + 32.0, cy + 16.0, 16.0);
        let ref_hov = self.is_hovered(&ref_r.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            ref_r,
            if snap.discover_loading {
                th.accent_soft
            } else if ref_hov {
                th.hover
            } else {
                th.track
            },
        );
        if snap.discover_loading {
            stroke_rrect(ctx.rt, ctx.brush, ref_r, th.accent, 1.1);
        } else if snap.discover_error.is_some() && !snap.discover_items.is_empty() {
            stroke_rrect(ctx.rt, ctx.brush, ref_r, th.danger, 1.0);
        }
        self.draw_refresh_icon(
            ctx,
            rx + 16.0,
            cy,
            if snap.discover_loading || ref_hov {
                th.accent
            } else {
                th.ink_soft
            },
        );
        push_hit(hits, ref_r.rect, HubAction::DiscoverRefresh);
    }

    fn draw_media_reel(&self, ctx: &PaintCtx<'_>, dl: &DockLayout, hits: &mut Vec<HitRegion>) {
        let count = ctx.snap.library.len().min(6);
        let drag_active = self.media_drag.as_ref().filter(|d| d.active);
        let th = ctx.th;

        for i in 0..count {
            let path = &ctx.snap.library[i];
            let cx = dl.ix + i as f32 * (dl.tile_w + dl.gap);
            let cr = rrect(cx, dl.tile_y, cx + dl.tile_w, dl.tile_y + dl.tile_h, 10.0);
            let active = ctx.snap.mode != Mode::Ambient
                && ctx.snap.current_path.is_some_and(|cur| eq_path(cur, path));
            let is_drag_src = drag_active.is_some_and(|d| i == d.from_idx);
            let hov = drag_active.is_none() && self.is_hovered(&cr.rect);

            let has_bmp = draw_brush_in_rrect(ctx.rt, self.get_thumb(path), cr);
            if !has_bmp {
                fill_rrect(ctx.rt, ctx.brush, cr, th.track);
                if is_video_path(path) {
                    let pcx = cx + dl.tile_w * 0.5;
                    let pcy = dl.tile_y + dl.tile_h * 0.5;
                    fill_circle(ctx.rt, ctx.brush, pcx, pcy, 10.5, rgba(12, 13, 18, 0.42));
                    self.draw_small_play(ctx, pcx + 0.8, pcy, rgba(255, 255, 255, 0.88));
                }
            } else if is_video_path(path) {
                fill_circle(
                    ctx.rt,
                    ctx.brush,
                    cx + 15.0,
                    dl.tile_y + 15.0,
                    8.2,
                    rgba(12, 13, 18, 0.62),
                );
                self.draw_small_play(ctx, cx + 15.7, dl.tile_y + 15.0, rgb(0xFF, 0xFF, 0xFF));
            }
            if is_drag_src {
                fill_rrect(ctx.rt, ctx.brush, cr, rgba(12, 13, 18, 0.52));
                stroke_rrect(ctx.rt, ctx.brush, cr, th.divider, 1.0);
            } else {
                stroke_rrect(
                    ctx.rt,
                    ctx.brush,
                    cr,
                    if active {
                        th.accent
                    } else if hov {
                        th.ink_soft
                    } else {
                        th.rim_outer
                    },
                    if active { 2.0 } else { 0.9 },
                );
            }
            if active && !is_drag_src {
                fill_circle(
                    ctx.rt,
                    ctx.brush,
                    cx + dl.tile_w * 0.5,
                    dl.tile_y + dl.tile_h + 5.6,
                    2.2,
                    th.accent,
                );
            }
            hits.push(HitRegion {
                rect: cr.rect,
                action: HubAction::SelectMedia(path.clone()),
                is_slider: false,
                media_idx: Some(i),
            });

            if hov {
                let rm = rect(
                    cr.rect.right - 22.0,
                    cr.rect.top + 5.0,
                    cr.rect.right - 5.0,
                    cr.rect.top + 22.0,
                );
                let rm_hov = self.is_hovered(&rm);
                let rcx = (rm.left + rm.right) * 0.5;
                let rcy = (rm.top + rm.bottom) * 0.5;
                fill_circle(
                    ctx.rt,
                    ctx.brush,
                    rcx,
                    rcy,
                    8.5,
                    if rm_hov {
                        th.danger
                    } else {
                        rgba(12, 13, 18, 0.72)
                    },
                );
                self.draw_x_glyph(ctx, rcx, rcy, rgb(0xFF, 0xFF, 0xFF), 2.8);
                push_hit(hits, rm, HubAction::RemoveMedia(path.clone()));
            }
        }

        // Trailing "+" quick add slot when library has fewer than 6 items
        if count < 6 {
            let cx = dl.ix + count as f32 * (dl.tile_w + dl.gap);
            let cr = rrect(cx, dl.tile_y, cx + dl.tile_w, dl.tile_y + dl.tile_h, 10.0);
            let hov = drag_active.is_none() && self.is_hovered(&cr.rect);
            fill_rrect(ctx.rt, ctx.brush, cr, if hov { th.hover } else { th.track });
            stroke_rrect(
                ctx.rt,
                ctx.brush,
                cr,
                if hov { th.accent } else { th.divider },
                1.1,
            );
            self.draw_plus_glyph(
                ctx,
                cx + dl.tile_w * 0.5,
                dl.tile_y + dl.tile_h * 0.5,
                if hov { th.accent } else { th.ink_muted },
                (7.0, 1.7),
            );
            push_hit(hits, cr.rect, HubAction::OpenFile);
        }

        if let Some(d) = drag_active {
            self.draw_media_drag_overlay(ctx, d);
        }
    }

    fn draw_media_drag_overlay(&self, ctx: &PaintCtx<'_>, d: &MediaDragState) {
        let ins = d.insert_slot;
        if ins != d.from_idx && ins != d.from_idx + 1 {
            let bar_x = if ins == 0 {
                d.strip_x - 3.0
            } else if ins == d.visible_count {
                d.strip_x + d.visible_count as f32 * (d.tile_w + d.gap) - d.gap + 3.0
            } else {
                d.strip_x + ins as f32 * (d.tile_w + d.gap) - d.gap * 0.5
            };
            let glow = rrect(
                bar_x - 4.0,
                d.strip_y + 1.0,
                bar_x + 4.0,
                d.strip_y + d.tile_h - 1.0,
                4.0,
            );
            fill_rrect(ctx.rt, ctx.brush, glow, ctx.th.accent_soft);
            let bar = rrect(
                bar_x - 1.5,
                d.strip_y + 3.0,
                bar_x + 1.5,
                d.strip_y + d.tile_h - 3.0,
                1.5,
            );
            fill_rrect(ctx.rt, ctx.brush, bar, ctx.th.accent);
        }

        let total_w =
            d.visible_count as f32 * d.tile_w + d.visible_count.saturating_sub(1) as f32 * d.gap;
        let max_x = (d.strip_x + total_w - d.tile_w + 10.0).max(d.strip_x - 10.0);
        let gx = (d.cur_x - d.grab_offset_x).clamp(d.strip_x - 10.0, max_x);
        let gy = d.strip_y - 6.0;
        let gr = rrect(gx, gy, gx + d.tile_w, gy + d.tile_h, 10.0);

        let sh1 = rrect(
            gr.rect.left - 1.0,
            gr.rect.top + 8.0,
            gr.rect.right + 1.0,
            gr.rect.bottom + 14.0,
            12.0,
        );
        let sh2 = rrect(
            gr.rect.left,
            gr.rect.top + 3.0,
            gr.rect.right,
            gr.rect.bottom + 7.0,
            11.0,
        );
        fill_rrect(ctx.rt, ctx.brush, sh1, rgba(0, 0, 0, 0.22));
        fill_rrect(ctx.rt, ctx.brush, sh2, rgba(0, 0, 0, 0.36));

        if !draw_brush_in_rrect(ctx.rt, self.get_thumb(&d.path), gr) {
            fill_rrect(ctx.rt, ctx.brush, gr, ctx.th.track);
        }
        if is_video_path(&d.path) {
            fill_circle(
                ctx.rt,
                ctx.brush,
                gx + 15.0,
                gy + 15.0,
                8.2,
                rgba(12, 13, 18, 0.62),
            );
            self.draw_small_play(ctx, gx + 15.7, gy + 15.0, rgb(0xFF, 0xFF, 0xFF));
        }
        stroke_rrect(ctx.rt, ctx.brush, gr, ctx.th.accent, 2.0);
    }

    fn draw_ambient_reel(&self, ctx: &PaintCtx<'_>, dl: &DockLayout, hits: &mut Vec<HitRegion>) {
        for (i, preset) in AmbientPreset::ALL.iter().enumerate() {
            let cx = dl.ix + i as f32 * (dl.tile_w + dl.gap);
            let cr = rrect(cx, dl.tile_y, cx + dl.tile_w, dl.tile_y + dl.tile_h, 10.0);
            let active = ctx.snap.mode == Mode::Ambient && ctx.snap.preset == *preset;
            let hov = self.is_hovered(&cr.rect);

            if !draw_brush_in_rrect(ctx.rt, self.preset_thumbs.get(preset), cr) {
                draw_preset_gradient(ctx.rt, ctx.brush, cr, *preset);
            }
            let scrim = rrect(
                cx,
                dl.tile_y + dl.tile_h - 24.0,
                cx + dl.tile_w,
                dl.tile_y + dl.tile_h,
                10.0,
            );
            unsafe {
                ctx.cb.scrim.SetStartPoint(D2D_POINT_2F {
                    x: cx,
                    y: dl.tile_y + dl.tile_h - 26.0,
                });
                ctx.cb.scrim.SetEndPoint(D2D_POINT_2F {
                    x: cx,
                    y: dl.tile_y + dl.tile_h,
                });
                ctx.rt.FillRoundedRectangle(&scrim, &ctx.cb.scrim);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                preset_name(*preset, ctx.s),
                &self.fonts.tile_label,
                rect(
                    cx + 4.0,
                    dl.tile_y + dl.tile_h - 22.0,
                    cx + dl.tile_w - 4.0,
                    dl.tile_y + dl.tile_h - 2.0,
                ),
                rgba(255, 255, 255, 0.94),
            );
            stroke_rrect(
                ctx.rt,
                ctx.brush,
                cr,
                if active {
                    ctx.th.accent
                } else if hov {
                    rgba(255, 255, 255, 0.55)
                } else {
                    ctx.th.rim_outer
                },
                if active { 2.0 } else { 0.9 },
            );
            if active {
                fill_circle(
                    ctx.rt,
                    ctx.brush,
                    cx + dl.tile_w * 0.5,
                    dl.tile_y + dl.tile_h + 5.6,
                    2.2,
                    ctx.th.accent,
                );
            }
            push_hit(hits, cr.rect, HubAction::SelectPreset(*preset));
        }
    }

    fn draw_discover_reel(&self, ctx: &PaintCtx<'_>, dl: &DockLayout, hits: &mut Vec<HitRegion>) {
        let th = ctx.th;
        let items = ctx.snap.discover_items;

        if items.is_empty() {
            for i in 0..6 {
                let cx = dl.ix + i as f32 * (dl.tile_w + dl.gap);
                let cr = rrect(cx, dl.tile_y, cx + dl.tile_w, dl.tile_y + dl.tile_h, 10.0);
                fill_rrect(ctx.rt, ctx.brush, cr, th.track);
                stroke_rrect(ctx.rt, ctx.brush, cr, th.divider, 0.7);
            }
            if !ctx.snap.discover_loading {
                if let Some(err) = ctx.snap.discover_error {
                    self.draw_discover_error_pill(ctx, dl, err);
                    return;
                }
            }
            let msg = if ctx.snap.discover_loading {
                ctx.s.disc_loading
            } else {
                ctx.s.disc_empty
            };
            let max_pill_w = (dl.ir - dl.ix - 24.0).max(80.0);
            let tw = self.measure_text_w(msg, &self.fonts.caption_center, max_pill_w - 28.0);
            let pill_w = (tw + 28.0).clamp(92.0, max_pill_w);
            let pcx = (dl.ix + dl.ir) * 0.5;
            let pcy = dl.tile_y + dl.tile_h * 0.5;
            let pr = rrect(
                pcx - pill_w * 0.5,
                pcy - 13.0,
                pcx + pill_w * 0.5,
                pcy + 13.0,
                13.0,
            );
            fill_rrect(ctx.rt, ctx.brush, pr, th.popover_top);
            stroke_rrect(ctx.rt, ctx.brush, pr, th.divider, 0.8);
            draw_text(
                ctx.rt,
                ctx.brush,
                msg,
                &self.fonts.caption_center,
                pr.rect,
                th.ink_muted,
            );
            return;
        }

        let count = items.len().min(6);
        for (i, item) in items.iter().take(count).enumerate() {
            let cx = dl.ix + i as f32 * (dl.tile_w + dl.gap);
            let cr = rrect(cx, dl.tile_y, cx + dl.tile_w, dl.tile_y + dl.tile_h, 10.0);
            let downloading = ctx.snap.discover_downloading_id == Some(item.id.as_str());
            let hov = self.is_hovered(&cr.rect);

            if !draw_brush_in_rrect(ctx.rt, self.get_discover_thumb(item.source, &item.id), cr) {
                fill_rrect(ctx.rt, ctx.brush, cr, th.track);
            }

            let scrim = rrect(
                cx,
                dl.tile_y + dl.tile_h - 24.0,
                cx + dl.tile_w,
                dl.tile_y + dl.tile_h,
                10.0,
            );
            unsafe {
                ctx.cb.scrim.SetStartPoint(D2D_POINT_2F {
                    x: cx,
                    y: dl.tile_y + dl.tile_h - 26.0,
                });
                ctx.cb.scrim.SetEndPoint(D2D_POINT_2F {
                    x: cx,
                    y: dl.tile_y + dl.tile_h,
                });
                ctx.rt.FillRoundedRectangle(&scrim, &ctx.cb.scrim);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                &item.title,
                &self.fonts.tile_label_left,
                rect(
                    cx + 7.0,
                    dl.tile_y + dl.tile_h - 22.0,
                    cx + dl.tile_w - 6.0,
                    dl.tile_y + dl.tile_h - 2.0,
                ),
                rgba(255, 255, 255, 0.94),
            );

            if item.is_video {
                fill_circle(
                    ctx.rt,
                    ctx.brush,
                    cx + 15.0,
                    dl.tile_y + 15.0,
                    8.2,
                    rgba(12, 13, 18, 0.62),
                );
                self.draw_small_play(ctx, cx + 15.7, dl.tile_y + 15.0, rgb(0xFF, 0xFF, 0xFF));
            }

            if downloading {
                fill_rrect(ctx.rt, ctx.brush, cr, rgba(12, 13, 18, 0.56));
                let max_bw = (dl.tile_w - 14.0).max(40.0);
                let bw = (self.measure_text_w(
                    ctx.s.disc_downloading,
                    &self.fonts.micro_center,
                    max_bw - 12.0,
                ) + 16.0)
                    .clamp(44.0, max_bw);
                let pcx = cx + dl.tile_w * 0.5;
                let pcy = dl.tile_y + dl.tile_h * 0.5;
                let badge = rrect(pcx - bw * 0.5, pcy - 10.0, pcx + bw * 0.5, pcy + 10.0, 10.0);
                fill_rrect(ctx.rt, ctx.brush, badge, th.accent_soft);
                stroke_rrect(ctx.rt, ctx.brush, badge, th.accent, 1.2);
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    ctx.s.disc_downloading,
                    &self.fonts.micro_center,
                    badge.rect,
                    rgb(0xFF, 0xFF, 0xFF),
                );
                stroke_rrect(ctx.rt, ctx.brush, cr, th.accent, 2.0);
            } else {
                stroke_rrect(
                    ctx.rt,
                    ctx.brush,
                    cr,
                    if hov { th.accent } else { th.rim_outer },
                    if hov { 1.6 } else { 0.9 },
                );
            }
            push_hit(hits, cr.rect, HubAction::SelectDiscoverItem(i));
        }

        if !ctx.snap.discover_loading {
            if let Some(err) = ctx.snap.discover_error {
                self.draw_discover_error_pill(ctx, dl, err);
            }
        }
    }

    fn draw_discover_error_pill(&self, ctx: &PaintCtx<'_>, dl: &DockLayout, err: DiscoverError) {
        let th = ctx.th;
        let msg = discover_error_text(err, ctx.s);
        let max_pill_w = (dl.ir - dl.ix - 24.0).max(96.0);
        let max_tw = (max_pill_w - 38.0).max(40.0);
        let tw = self.measure_text_w(msg, &self.fonts.caption_center, max_tw);
        let pill_w = (tw + 38.0).clamp(112.0, max_pill_w);
        let pcx = (dl.ix + dl.ir) * 0.5;
        let pcy = dl.tile_y + dl.tile_h * 0.5;
        let pr = rrect(
            pcx - pill_w * 0.5,
            pcy - 12.0,
            pcx + pill_w * 0.5,
            pcy + 12.0,
            12.0,
        );
        let shadow = rrect(
            pr.rect.left,
            pr.rect.top + 2.0,
            pr.rect.right,
            pr.rect.bottom + 3.0,
            12.0,
        );
        let bg = if th.is_dark {
            rgba(38, 16, 18, 0.92)
        } else {
            rgba(255, 245, 245, 0.94)
        };
        fill_rrect(ctx.rt, ctx.brush, shadow, rgba(0, 0, 0, 0.24));
        fill_rrect(ctx.rt, ctx.brush, pr, bg);
        stroke_rrect(ctx.rt, ctx.brush, pr, th.danger, 1.2);
        fill_circle(ctx.rt, ctx.brush, pr.rect.left + 13.0, pcy, 3.0, th.danger);
        draw_text(
            ctx.rt,
            ctx.brush,
            msg,
            &self.fonts.caption_center,
            rect(
                pr.rect.left + 21.0,
                pr.rect.top,
                pr.rect.right - 10.0,
                pr.rect.bottom,
            ),
            th.danger,
        );
    }

    fn draw_inspector(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let (insp_x, insp_y) = inspector_origin(ctx.w);
        let irr = rrect(insp_x, insp_y, insp_x + INSP_W, insp_y + INSP_H, INSP_RAD);
        self.draw_glass_panel(ctx, irr, true);
        // Swallow clicks on empty inspector space so controls underneath never trigger.
        push_hit(hits, irr.rect, HubAction::None);

        let lx = insp_x + 16.0;
        let rx = insp_x + INSP_W - 16.0;
        let mut y = insp_y + 10.0;
        let snap = ctx.snap;
        let s = ctx.s;
        let th = ctx.th;

        // 1. Theme
        draw_text(
            ctx.rt,
            ctx.brush,
            s.lbl_theme,
            &self.fonts.row_label,
            rect(lx, y, rx - 168.0, y + 28.0),
            th.ink,
        );
        self.draw_segmented(
            ctx,
            rect(rx - 166.0, y + 2.0, rx, y + 26.0),
            &[
                (
                    s.theme_system,
                    snap.theme == ThemeMode::System,
                    HubAction::SetTheme(ThemeMode::System),
                ),
                (
                    s.theme_light,
                    snap.theme == ThemeMode::Light,
                    HubAction::SetTheme(ThemeMode::Light),
                ),
                (
                    s.theme_dark,
                    snap.theme == ThemeMode::Dark,
                    HubAction::SetTheme(ThemeMode::Dark),
                ),
            ],
            hits,
        );
        y += 30.0;

        // 2. Language
        draw_text(
            ctx.rt,
            ctx.brush,
            s.lbl_lang,
            &self.fonts.row_label,
            rect(lx, y, rx - 116.0, y + 28.0),
            th.ink,
        );
        self.draw_segmented(
            ctx,
            rect(rx - 110.0, y + 2.0, rx, y + 26.0),
            &[
                ("VI", snap.lang == Lang::Vi, HubAction::SetLang(Lang::Vi)),
                ("EN", snap.lang == Lang::En, HubAction::SetLang(Lang::En)),
            ],
            hits,
        );
        y += 30.0;

        // 3. Scaling
        draw_text(
            ctx.rt,
            ctx.brush,
            s.lbl_fit,
            &self.fonts.row_label,
            rect(lx, y, rx - 168.0, y + 28.0),
            th.ink,
        );
        self.draw_segmented(
            ctx,
            rect(rx - 166.0, y + 2.0, rx, y + 26.0),
            &[
                (
                    s.fit_fill,
                    snap.fit_mode == FitMode::Fill,
                    HubAction::SetFit(FitMode::Fill),
                ),
                (
                    s.fit_fit,
                    snap.fit_mode == FitMode::Fit,
                    HubAction::SetFit(FitMode::Fit),
                ),
                (
                    s.fit_stretch,
                    snap.fit_mode == FitMode::Stretch,
                    HubAction::SetFit(FitMode::Stretch),
                ),
            ],
            hits,
        );
        y += 30.0;

        // 4. FPS
        draw_text(
            ctx.rt,
            ctx.brush,
            s.lbl_fps,
            &self.fonts.row_label,
            rect(lx, y, rx - 116.0, y + 28.0),
            th.ink,
        );
        self.draw_segmented(
            ctx,
            rect(rx - 110.0, y + 2.0, rx, y + 26.0),
            &[
                ("30", snap.fps_cap <= 30, HubAction::SetFps(30)),
                ("60", snap.fps_cap > 30, HubAction::SetFps(60)),
            ],
            hits,
        );
        y += 30.0;

        // 5. Video speed
        draw_text(
            ctx.rt,
            ctx.brush,
            s.lbl_speed,
            &self.fonts.row_label,
            rect(lx, y, rx - 148.0, y + 28.0),
            th.ink,
        );
        self.draw_segmented(
            ctx,
            rect(rx - 144.0, y + 2.0, rx, y + 26.0),
            &[
                (
                    "0.5×",
                    (snap.speed - 0.5).abs() < 0.05,
                    HubAction::SetSpeed(0.5),
                ),
                (
                    "1×",
                    (snap.speed - 1.0).abs() < 0.05,
                    HubAction::SetSpeed(1.0),
                ),
                (
                    "1.5×",
                    (snap.speed - 1.5).abs() < 0.05,
                    HubAction::SetSpeed(1.5),
                ),
            ],
            hits,
        );
        y += 30.0;

        // 6. Display
        draw_text(
            ctx.rt,
            ctx.brush,
            s.lbl_monitor,
            &self.fonts.row_label,
            rect(lx, y, rx - 116.0, y + 26.0),
            th.ink,
        );
        let mon_txt: Cow<'_, str> = if snap.span_all {
            Cow::Borrowed(s.mon_all)
        } else if let Some(i) = snap.monitor_index {
            Cow::Owned(format!("{} {}", s.mon_n, i + 1))
        } else {
            Cow::Borrowed(s.mon_primary)
        };
        let mr = rrect(rx - 110.0, y + 2.0, rx, y + 24.0, 11.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            mr,
            if snap.monitor_count > 1 && self.is_hovered(&mr.rect) {
                th.hover
            } else {
                th.track
            },
        );
        draw_text(
            ctx.rt,
            ctx.brush,
            &mon_txt,
            &self.fonts.caption_center,
            mr.rect,
            if snap.monitor_count > 1 {
                th.ink
            } else {
                th.ink_muted
            },
        );
        if snap.monitor_count > 1 {
            push_hit(hits, mr.rect, HubAction::CycleMonitor);
        }
        y += 30.0;

        fill_rect(ctx.rt, ctx.brush, rect(lx, y, rx, y + 1.0), th.divider);
        y += 8.0;

        // 7-9. Toggles
        let w = rx - lx;
        self.draw_toggle_row(
            ctx,
            ToggleSpec {
                x: lx,
                y,
                w,
                label: s.opt_autopause,
                on: snap.auto_pause_enabled,
                action: HubAction::ToggleAutoPause,
            },
            hits,
        );
        y += 26.0;
        self.draw_toggle_row(
            ctx,
            ToggleSpec {
                x: lx,
                y,
                w,
                label: s.opt_battery,
                on: snap.battery_pause_enabled,
                action: HubAction::ToggleBatteryPause,
            },
            hits,
        );
        y += 26.0;
        self.draw_toggle_row(
            ctx,
            ToggleSpec {
                x: lx,
                y,
                w,
                label: s.opt_autostart,
                on: snap.autostart_enabled,
                action: HubAction::ToggleAutostart,
            },
            hits,
        );
        y += 30.0;

        fill_rect(ctx.rt, ctx.brush, rect(lx, y, rx, y + 1.0), th.divider);
        y += 6.0;

        // Footer quick links
        let fw = w / 3.0;
        let r_re = rect(lx, y, lx + fw, y + 24.0);
        let r_hi = rect(lx + fw, y, lx + fw * 2.0, y + 24.0);
        let r_qu = rect(lx + fw * 2.0, y, rx, y + 24.0);
        draw_text(
            ctx.rt,
            ctx.brush,
            s.btn_reattach_short,
            &self.fonts.link_center,
            r_re,
            if self.is_hovered(&r_re) {
                th.ink
            } else {
                th.accent
            },
        );
        fill_circle(ctx.rt, ctx.brush, lx + fw, y + 12.0, 1.3, th.ink_muted);
        draw_text(
            ctx.rt,
            ctx.brush,
            s.btn_hide_short,
            &self.fonts.link_center,
            r_hi,
            if self.is_hovered(&r_hi) {
                th.ink
            } else {
                th.ink_soft
            },
        );
        fill_circle(
            ctx.rt,
            ctx.brush,
            lx + fw * 2.0,
            y + 12.0,
            1.3,
            th.ink_muted,
        );
        draw_text(
            ctx.rt,
            ctx.brush,
            s.btn_quit,
            &self.fonts.link_center,
            r_qu,
            if self.is_hovered(&r_qu) {
                th.danger
            } else {
                th.ink_muted
            },
        );
        push_hit(hits, r_re, HubAction::Reattach);
        push_hit(hits, r_hi, HubAction::HideToTray);
        push_hit(hits, r_qu, HubAction::Quit);
    }

    fn draw_drag_hover_overlay(&self, ctx: &PaintCtx<'_>) {
        let ov = rrect(16.0, 16.0, ctx.w - 16.0, ctx.h - 16.0, 18.0);
        self.draw_glass_panel(ctx, ov, true);

        let cx = ctx.w * 0.5;
        let cy = ctx.h * 0.5 - 26.0;
        let badge = rrect(cx - 30.0, cy - 30.0, cx + 30.0, cy + 30.0, 30.0);

        if self.drag_has_valid_media {
            fill_rrect(ctx.rt, ctx.brush, ov, ctx.th.accent_soft);
            stroke_rrect(ctx.rt, ctx.brush, ov, ctx.th.accent, 2.0);
            fill_rrect(ctx.rt, ctx.brush, badge, ctx.th.accent_soft);
            stroke_rrect(ctx.rt, ctx.brush, badge, ctx.th.accent, 1.5);
            self.draw_plus_glyph(ctx, cx, cy, ctx.th.accent, (10.0, 2.4));

            let title: Cow<'_, str> = if self.drag_file_count <= 1 {
                Cow::Borrowed(ctx.s.drop_one)
            } else {
                Cow::Owned(format!(
                    "{} {}",
                    self.drag_file_count, ctx.s.drop_many_suffix
                ))
            };
            draw_text(
                ctx.rt,
                ctx.brush,
                &title,
                &self.fonts.drop_title,
                rect(32.0, cy + 40.0, ctx.w - 32.0, cy + 72.0),
                ctx.th.ink,
            );
            draw_text(
                ctx.rt,
                ctx.brush,
                ctx.s.drop_sub,
                &self.fonts.caption_center,
                rect(32.0, cy + 72.0, ctx.w - 32.0, cy + 96.0),
                ctx.th.ink_soft,
            );
        } else {
            fill_rrect(ctx.rt, ctx.brush, ov, rgba(220, 38, 38, 0.14));
            stroke_rrect(ctx.rt, ctx.brush, ov, ctx.th.danger, 2.0);
            fill_rrect(ctx.rt, ctx.brush, badge, rgba(220, 38, 38, 0.18));
            stroke_rrect(ctx.rt, ctx.brush, badge, ctx.th.danger, 1.5);
            self.draw_x_glyph(ctx, cx, cy, ctx.th.danger, 9.0);

            draw_text(
                ctx.rt,
                ctx.brush,
                ctx.s.drop_invalid,
                &self.fonts.drop_title,
                rect(32.0, cy + 40.0, ctx.w - 32.0, cy + 72.0),
                ctx.th.ink,
            );
            draw_text(
                ctx.rt,
                ctx.brush,
                ctx.s.drop_invalid_sub,
                &self.fonts.caption_center,
                rect(32.0, cy + 72.0, ctx.w - 32.0, cy + 96.0),
                ctx.th.ink_soft,
            );
        }
    }

    fn draw_segmented(
        &self,
        ctx: &PaintCtx<'_>,
        track: D2D_RECT_F,
        items: &[(&str, bool, HubAction)],
        hits: &mut Vec<HitRegion>,
    ) {
        let tr = rrect(track.left, track.top, track.right, track.bottom, 12.0);
        fill_rrect(ctx.rt, ctx.brush, tr, ctx.th.track);
        let sw = (track.right - track.left - 4.0) / items.len() as f32;
        for (i, (label, active, action)) in items.iter().enumerate() {
            let l = track.left + 2.0 + i as f32 * sw;
            let r = rrect(l, track.top + 2.0, l + sw, track.bottom - 2.0, 10.0);
            if *active {
                fill_rrect(ctx.rt, ctx.brush, r, ctx.th.pill_active);
            } else if self.is_hovered(&r.rect) {
                fill_rrect(ctx.rt, ctx.brush, r, ctx.th.hover);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                label,
                &self.fonts.seg_center,
                r.rect,
                if *active {
                    ctx.th.pill_active_ink
                } else {
                    ctx.th.ink_soft
                },
            );
            push_hit(hits, r.rect, action.clone());
        }
    }

    fn draw_toggle_row(&self, ctx: &PaintCtx<'_>, spec: ToggleSpec<'_>, hits: &mut Vec<HitRegion>) {
        let row_r = rect(spec.x, spec.y, spec.x + spec.w, spec.y + 24.0);
        draw_text(
            ctx.rt,
            ctx.brush,
            spec.label,
            &self.fonts.row_label,
            rect(spec.x, spec.y, spec.x + spec.w - 42.0, spec.y + 24.0),
            ctx.th.ink,
        );
        let sw = rrect(
            spec.x + spec.w - 34.0,
            spec.y + 3.0,
            spec.x + spec.w,
            spec.y + 21.0,
            9.0,
        );
        fill_rrect(
            ctx.rt,
            ctx.brush,
            sw,
            if spec.on {
                ctx.th.accent
            } else {
                ctx.th.toggle_off
            },
        );
        let kx = if spec.on {
            sw.rect.right - 9.0
        } else {
            sw.rect.left + 9.0
        };
        fill_circle(
            ctx.rt,
            ctx.brush,
            kx,
            spec.y + 12.6,
            6.6,
            rgba(0, 0, 0, 0.16),
        );
        fill_circle(
            ctx.rt,
            ctx.brush,
            kx,
            spec.y + 12.0,
            6.6,
            rgb(0xFF, 0xFF, 0xFF),
        );
        push_hit(hits, row_r, spec.action);
    }

    // ─── Crisp Round-Cap Vector Glyphs ───
    fn draw_sun_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        stroke_circle(ctx.rt, ctx.brush, cx, cy, 3.0, col, 1.4);
        unsafe {
            ctx.brush.SetColor(&col);
            for a in 0..8 {
                let rad = a as f32 * std::f32::consts::FRAC_PI_4;
                ctx.rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + rad.cos() * 4.9,
                        y: cy + rad.sin() * 4.9,
                    },
                    D2D_POINT_2F {
                        x: cx + rad.cos() * 6.5,
                        y: cy + rad.sin() * 6.5,
                    },
                    ctx.brush,
                    1.35,
                    &self.stroke_round,
                );
            }
        }
    }

    fn draw_moon_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        let Some(geo) = &self.moon_geo else {
            stroke_circle(ctx.rt, ctx.brush, cx, cy, 4.8, col, 1.4);
            return;
        };
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.SetTransform(&Matrix3x2::translation(cx, cy));
            ctx.rt.DrawGeometry(geo, ctx.brush, 1.4, &self.stroke_round);
            ctx.rt.SetTransform(&Matrix3x2::identity());
        }
    }

    fn draw_sliders_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 6.0,
                    y: cy - 3.6,
                },
                D2D_POINT_2F {
                    x: cx + 6.0,
                    y: cy - 3.6,
                },
                ctx.brush,
                1.4,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 6.0,
                    y: cy + 3.6,
                },
                D2D_POINT_2F {
                    x: cx + 6.0,
                    y: cy + 3.6,
                },
                ctx.brush,
                1.4,
                &self.stroke_round,
            );
        }
        fill_circle(ctx.rt, ctx.brush, cx - 2.0, cy - 3.6, 2.2, col);
        fill_circle(ctx.rt, ctx.brush, cx + 2.4, cy + 3.6, 2.2, col);
    }

    fn draw_refresh_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        let Some(geo) = &self.refresh_geo else {
            stroke_circle(ctx.rt, ctx.brush, cx, cy, 5.0, col, 1.4);
            return;
        };
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.SetTransform(&Matrix3x2::translation(cx, cy));
            ctx.rt.DrawGeometry(geo, ctx.brush, 1.4, &self.stroke_round);
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: 1.8, y: -3.2 },
                D2D_POINT_2F { x: 4.8, y: -2.4 },
                ctx.brush,
                1.4,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: 4.8, y: -2.4 },
                D2D_POINT_2F { x: 4.4, y: -5.6 },
                ctx.brush,
                1.4,
                &self.stroke_round,
            );
            ctx.rt.SetTransform(&Matrix3x2::identity());
        }
    }

    fn draw_play_glyph(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 4.2,
                    y: cy - 5.2,
                },
                D2D_POINT_2F { x: cx + 4.8, y: cy },
                ctx.brush,
                1.9,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: cx + 4.8, y: cy },
                D2D_POINT_2F {
                    x: cx - 4.2,
                    y: cy + 5.2,
                },
                ctx.brush,
                1.9,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 4.2,
                    y: cy + 5.2,
                },
                D2D_POINT_2F {
                    x: cx - 4.2,
                    y: cy - 5.2,
                },
                ctx.brush,
                1.9,
                &self.stroke_round,
            );
        }
    }

    fn draw_small_play(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 2.2,
                    y: cy - 2.8,
                },
                D2D_POINT_2F { x: cx + 2.6, y: cy },
                ctx.brush,
                1.4,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: cx + 2.6, y: cy },
                D2D_POINT_2F {
                    x: cx - 2.2,
                    y: cy + 2.8,
                },
                ctx.brush,
                1.4,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 2.2,
                    y: cy + 2.8,
                },
                D2D_POINT_2F {
                    x: cx - 2.2,
                    y: cy - 2.8,
                },
                ctx.brush,
                1.4,
                &self.stroke_round,
            );
        }
    }

    fn draw_pause_glyph(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        fill_rrect(
            ctx.rt,
            ctx.brush,
            rrect(cx - 4.2, cy - 5.2, cx - 1.4, cy + 5.2, 1.1),
            col,
        );
        fill_rrect(
            ctx.rt,
            ctx.brush,
            rrect(cx + 1.4, cy - 5.2, cx + 4.2, cy + 5.2, 1.1),
            col,
        );
    }

    fn draw_speaker_glyph(
        &self,
        ctx: &PaintCtx<'_>,
        cx: f32,
        cy: f32,
        muted: bool,
        col: D2D1_COLOR_F,
    ) {
        fill_rrect(
            ctx.rt,
            ctx.brush,
            rrect(cx - 6.0, cy - 2.4, cx - 2.6, cy + 2.4, 0.8),
            col,
        );
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 2.8,
                    y: cy - 2.2,
                },
                D2D_POINT_2F {
                    x: cx + 1.0,
                    y: cy - 5.2,
                },
                ctx.brush,
                1.5,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx + 1.0,
                    y: cy - 5.2,
                },
                D2D_POINT_2F {
                    x: cx + 1.0,
                    y: cy + 5.2,
                },
                ctx.brush,
                1.5,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx + 1.0,
                    y: cy + 5.2,
                },
                D2D_POINT_2F {
                    x: cx - 2.8,
                    y: cy + 2.2,
                },
                ctx.brush,
                1.5,
                &self.stroke_round,
            );
            if muted {
                ctx.rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + 3.6,
                        y: cy - 2.2,
                    },
                    D2D_POINT_2F {
                        x: cx + 6.8,
                        y: cy + 2.2,
                    },
                    ctx.brush,
                    1.4,
                    &self.stroke_round,
                );
                ctx.rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + 6.8,
                        y: cy - 2.2,
                    },
                    D2D_POINT_2F {
                        x: cx + 3.6,
                        y: cy + 2.2,
                    },
                    ctx.brush,
                    1.4,
                    &self.stroke_round,
                );
            } else {
                ctx.rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + 3.8,
                        y: cy - 2.8,
                    },
                    D2D_POINT_2F { x: cx + 5.2, y: cy },
                    ctx.brush,
                    1.4,
                    &self.stroke_round,
                );
                ctx.rt.DrawLine(
                    D2D_POINT_2F { x: cx + 5.2, y: cy },
                    D2D_POINT_2F {
                        x: cx + 3.8,
                        y: cy + 2.8,
                    },
                    ctx.brush,
                    1.4,
                    &self.stroke_round,
                );
            }
        }
    }

    fn draw_minus_glyph(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: cx - 4.4, y: cy },
                D2D_POINT_2F { x: cx + 4.4, y: cy },
                ctx.brush,
                1.5,
                &self.stroke_round,
            );
        }
    }

    fn draw_x_glyph(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F, half: f32) {
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - half,
                    y: cy - half,
                },
                D2D_POINT_2F {
                    x: cx + half,
                    y: cy + half,
                },
                ctx.brush,
                1.5,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx + half,
                    y: cy - half,
                },
                D2D_POINT_2F {
                    x: cx - half,
                    y: cy + half,
                },
                ctx.brush,
                1.5,
                &self.stroke_round,
            );
        }
    }

    fn draw_plus_glyph(
        &self,
        ctx: &PaintCtx<'_>,
        cx: f32,
        cy: f32,
        col: D2D1_COLOR_F,
        size: (f32, f32),
    ) {
        let (half, width) = size;
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - half,
                    y: cy,
                },
                D2D_POINT_2F {
                    x: cx + half,
                    y: cy,
                },
                ctx.brush,
                width,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx,
                    y: cy - half,
                },
                D2D_POINT_2F {
                    x: cx,
                    y: cy + half,
                },
                ctx.brush,
                width,
                &self.stroke_round,
            );
        }
    }

    fn draw_magnifier_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        stroke_circle(ctx.rt, ctx.brush, cx - 1.2, cy - 1.2, 4.1, col, 1.35);
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx + 1.8,
                    y: cy + 1.8,
                },
                D2D_POINT_2F {
                    x: cx + 4.8,
                    y: cy + 4.8,
                },
                ctx.brush,
                1.45,
                &self.stroke_round,
            );
        }
    }

    fn draw_chevron_glyph(
        &self,
        ctx: &PaintCtx<'_>,
        cx: f32,
        cy: f32,
        left: bool,
        col: D2D1_COLOR_F,
    ) {
        let tip = if left { cx - 2.2 } else { cx + 2.2 };
        let tail = if left { cx + 2.0 } else { cx - 2.0 };
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: tail,
                    y: cy - 4.0,
                },
                D2D_POINT_2F { x: tip, y: cy },
                ctx.brush,
                1.5,
                &self.stroke_round,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: tip, y: cy },
                D2D_POINT_2F {
                    x: tail,
                    y: cy + 4.0,
                },
                ctx.brush,
                1.5,
                &self.stroke_round,
            );
        }
    }
}

fn with_discover_key<R>(source: DiscoverSource, item_id: &str, f: impl FnOnce(&str) -> R) -> R {
    let prefix = source.as_str();
    let total = prefix.len() + 1 + item_id.len();
    if total <= 128 {
        let mut buf = [0u8; 128];
        buf[..prefix.len()].copy_from_slice(prefix.as_bytes());
        buf[prefix.len()] = b':';
        buf[prefix.len() + 1..total].copy_from_slice(item_id.as_bytes());
        if let Ok(key) = std::str::from_utf8(&buf[..total]) {
            return f(key);
        }
    }
    let key = format!("{}:{}", prefix, item_id);
    f(&key)
}

fn apply_search_backspace(query: &mut String, pending_surrogate: &mut Option<u16>) -> bool {
    *pending_surrogate = None;
    query.pop().is_some()
}

fn apply_search_char(
    query: &mut String,
    pending_surrogate: &mut Option<u16>,
    code_unit: u16,
) -> bool {
    let scalar = match code_unit {
        0xD800..=0xDBFF => {
            *pending_surrogate = Some(code_unit);
            return false;
        }
        0xDC00..=0xDFFF => {
            let Some(hi) = pending_surrogate.take() else {
                return false;
            };
            0x10000 + (((hi as u32 - 0xD800) << 10) | (code_unit as u32 - 0xDC00))
        }
        _ => {
            *pending_surrogate = None;
            code_unit as u32
        }
    };
    let Some(ch) = char::from_u32(scalar) else {
        return false;
    };
    if ch < ' ' || ch == '\x7f' {
        return false;
    }
    if query.chars().count() >= MAX_DISCOVER_QUERY_CHARS {
        return false;
    }
    query.push(ch);
    true
}

fn tail_slice_to_fit(query: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> &str {
    if measure(query) <= max_w {
        return query;
    }
    let mut starts = [0usize; MAX_DISCOVER_QUERY_CHARS];
    let mut count = 0usize;
    for (idx, _) in query.char_indices() {
        if count < starts.len() {
            starts[count] = idx;
            count += 1;
        } else {
            return tail_slice_to_fit_alloc(query, max_w, measure);
        }
    }
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if measure(&query[starts[mid]..]) <= max_w {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    if lo < count {
        &query[starts[lo]..]
    } else {
        ""
    }
}

fn tail_slice_to_fit_alloc(query: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> &str {
    let starts: Vec<usize> = query.char_indices().map(|(idx, _)| idx).collect();
    let mut lo = 0usize;
    let mut hi = starts.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if measure(&query[starts[mid]..]) <= max_w {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    starts.get(lo).map_or("", |&idx| &query[idx..])
}

fn format_u32_stack(mut val: u32, buf: &mut [u8; 16]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (val % 10) as u8;
        val /= 10;
        if val == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("1")
}

fn discover_source_label(source: DiscoverSource, s: &Strings) -> &'static str {
    match source {
        DiscoverSource::All => s.gal_all,
        DiscoverSource::Wallhaven => s.disc_wallhaven,
        DiscoverSource::Bing => s.disc_bing,
        DiscoverSource::Nasa => s.disc_nasa,
        DiscoverSource::Apod => s.gal_apod,
        DiscoverSource::Video => s.disc_video,
        DiscoverSource::Wiki => s.disc_wiki,
        DiscoverSource::Shader => s.ws_tab_shaders,
        DiscoverSource::Community => "Workshop",
    }
}

fn discover_error_text(err: DiscoverError, s: &Strings) -> &'static str {
    match err {
        DiscoverError::RateLimited => s.disc_err_rate,
        DiscoverError::NeedKey => s.disc_need_key,
        DiscoverError::DownloadFailed => s.disc_err_dl,
        DiscoverError::DecodeFailed => s.gal_err_decode,
        DiscoverError::Network | DiscoverError::BadData => s.disc_err_net,
    }
}

fn pending_key(path: &Path, for_hero: bool) -> (String, bool) {
    (path.to_string_lossy().to_lowercase(), for_hero)
}

fn push_hit(hits: &mut Vec<HitRegion>, rect: D2D_RECT_F, action: HubAction) {
    hits.push(HitRegion {
        rect,
        action,
        is_slider: false,
        media_idx: None,
    });
}

fn draw_brush_in_rrect(
    rt: &ID2D1HwndRenderTarget,
    bb: Option<&ID2D1BitmapBrush>,
    rr: D2D1_ROUNDED_RECT,
) -> bool {
    let Some(bb) = bb else {
        return false;
    };
    let Ok(bmp) = (unsafe { bb.GetBitmap() }) else {
        return false;
    };
    let bsize = unsafe { bmp.GetSize() };
    let rw = (rr.rect.right - rr.rect.left).max(1.0);
    let rh = (rr.rect.bottom - rr.rect.top).max(1.0);
    let xform = Matrix3x2 {
        M11: rw / bsize.width.max(1.0),
        M12: 0.0,
        M21: 0.0,
        M22: rh / bsize.height.max(1.0),
        M31: rr.rect.left,
        M32: rr.rect.top,
    };
    unsafe {
        bb.SetTransform(&xform);
        rt.FillRoundedRectangle(&rr, bb);
    }
    true
}

fn preset_name(p: AmbientPreset, s: &Strings) -> &'static str {
    match p {
        AmbientPreset::Ocean => s.preset_ocean,
        AmbientPreset::Mist => s.preset_mist,
        AmbientPreset::Ember => s.preset_ember,
        AmbientPreset::Pine => s.preset_pine,
        AmbientPreset::Sakura => s.preset_sakura,
        AmbientPreset::Midnight => s.preset_midnight,
    }
}

fn draw_preset_gradient(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    rr: D2D1_ROUNDED_RECT,
    preset: AmbientPreset,
) {
    let (base, ga, gb, _edge) = preset_palette(preset);
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: D2D1_COLOR_F {
                r: ((base[0] + ga[0] * 0.88) / 255.0).clamp(0.0, 1.0),
                g: ((base[1] + ga[1] * 0.88) / 255.0).clamp(0.0, 1.0),
                b: ((base[2] + ga[2] * 0.88) / 255.0).clamp(0.0, 1.0),
                a: 1.0,
            },
        },
        D2D1_GRADIENT_STOP {
            position: 0.55,
            color: D2D1_COLOR_F {
                r: ((base[0] + gb[0] * 0.65) / 255.0).clamp(0.0, 1.0),
                g: ((base[1] + gb[1] * 0.65) / 255.0).clamp(0.0, 1.0),
                b: ((base[2] + gb[2] * 0.65) / 255.0).clamp(0.0, 1.0),
                a: 1.0,
            },
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: D2D1_COLOR_F {
                r: (base[0] / 255.0).clamp(0.0, 1.0),
                g: (base[1] / 255.0).clamp(0.0, 1.0),
                b: (base[2] / 255.0).clamp(0.0, 1.0),
                a: 1.0,
            },
        },
    ];
    let gprops = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F {
            x: rr.rect.left,
            y: rr.rect.top,
        },
        endPoint: D2D_POINT_2F {
            x: rr.rect.right,
            y: rr.rect.bottom,
        },
    };
    if let Ok(sc) =
        unsafe { rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }
    {
        if let Ok(lg) = unsafe { rt.CreateLinearGradientBrush(&gprops, None, &sc) } {
            unsafe {
                rt.FillRoundedRectangle(&rr, &lg);
            }
            return;
        }
    }
    fill_rrect(rt, brush, rr, DARK_GLASS.track);
}

fn fill_rect(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    col: D2D1_COLOR_F,
) {
    unsafe {
        brush.SetColor(&col);
        rt.FillRectangle(&r, brush);
    }
}

fn fill_rrect(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    rr: D2D1_ROUNDED_RECT,
    col: D2D1_COLOR_F,
) {
    unsafe {
        brush.SetColor(&col);
        rt.FillRoundedRectangle(&rr, brush);
    }
}

fn stroke_rrect(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    rr: D2D1_ROUNDED_RECT,
    col: D2D1_COLOR_F,
    width: f32,
) {
    unsafe {
        brush.SetColor(&col);
        rt.DrawRoundedRectangle(&rr, brush, width, None);
    }
}

fn fill_circle(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    rad: f32,
    col: D2D1_COLOR_F,
) {
    unsafe {
        brush.SetColor(&col);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: rad,
                radiusY: rad,
            },
            brush,
        );
    }
}

fn stroke_circle(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    cx: f32,
    cy: f32,
    rad: f32,
    col: D2D1_COLOR_F,
    width: f32,
) {
    unsafe {
        brush.SetColor(&col);
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: rad,
                radiusY: rad,
            },
            brush,
            width,
            None,
        );
    }
}

fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    text: &str,
    fmt: &IDWriteTextFormat,
    r: D2D_RECT_F,
    col: D2D1_COLOR_F,
) {
    with_utf16(text, |wide| unsafe {
        brush.SetColor(&col);
        rt.DrawText(
            wide,
            fmt,
            &r,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_char_accepts_ascii_vietnamese_and_surrogate_pairs() {
        let mut q = String::new();
        let mut pending = None;

        for u in "biển ".encode_utf16() {
            assert!(apply_search_char(&mut q, &mut pending, u));
        }
        assert_eq!(q, "biển ");
        assert_eq!(pending, None);

        // U+1F30A (water wave) = 0xD83C, 0xDF0A
        let mut pair = [0u16; 2];
        '🌊'.encode_utf16(&mut pair);
        assert!(!apply_search_char(&mut q, &mut pending, pair[0]));
        assert_eq!(pending, Some(pair[0]));
        assert!(apply_search_char(&mut q, &mut pending, pair[1]));
        assert_eq!(pending, None);
        assert_eq!(q, "biển 🌊");
    }

    #[test]
    fn on_char_rejects_control_chars_and_orphan_surrogates() {
        let mut q = String::new();
        let mut pending = None;

        assert!(!apply_search_char(&mut q, &mut pending, 0x0008)); // \x08
        assert!(!apply_search_char(&mut q, &mut pending, 0x000D)); // \r
        assert!(!apply_search_char(&mut q, &mut pending, 0x000A)); // \n
        assert!(!apply_search_char(&mut q, &mut pending, 0x007F)); // \x7f
        assert!(!apply_search_char(&mut q, &mut pending, 0xDF0A)); // orphan low
        assert!(q.is_empty());

        // High surrogate followed by normal ASCII drops pending surrogate cleanly.
        assert!(!apply_search_char(&mut q, &mut pending, 0xD83C));
        assert!(apply_search_char(&mut q, &mut pending, b'a' as u16));
        assert_eq!(q, "a");
        assert_eq!(pending, None);
    }

    #[test]
    fn on_char_caps_at_128_chars() {
        let mut q = String::new();
        let mut pending = None;

        for _ in 0..128 {
            assert!(apply_search_char(&mut q, &mut pending, 'ế' as u16));
        }
        assert_eq!(q.chars().count(), 128);
        assert!(!apply_search_char(&mut q, &mut pending, b'x' as u16));
        assert_eq!(q.chars().count(), 128);
    }

    #[test]
    fn search_backspace_pops_chars_and_clears_pending() {
        let mut q = String::from("aế");
        let mut pending = Some(0xD83C);

        assert!(apply_search_backspace(&mut q, &mut pending));
        assert_eq!(q, "a");
        assert_eq!(pending, None);

        assert!(apply_search_backspace(&mut q, &mut pending));
        assert_eq!(q, "");
        assert!(!apply_search_backspace(&mut q, &mut pending));
    }

    #[test]
    fn set_reel_clears_search_focus_when_leaving_discover() {
        let Ok(mut ui) = HubUi::new(HWND::default()) else {
            return;
        };
        ui.set_reel(ReelMode::Discover);
        ui.set_search_focused(true);
        ui.pending_surrogate = Some(0xD83C);
        assert!(ui.is_search_focused());

        ui.set_reel(ReelMode::Discover);
        assert!(ui.is_search_focused());

        ui.set_reel(ReelMode::Media);
        assert!(!ui.is_search_focused());
        assert_eq!(ui.pending_surrogate, None);

        ui.set_reel(ReelMode::Discover);
        ui.set_search_focused(true);
        ui.set_reel(ReelMode::Ambient);
        assert!(!ui.is_search_focused());
    }

    #[test]
    fn tail_slice_and_stack_format_behave_correctly() {
        let s = "abcdef";
        let fitted = tail_slice_to_fit(s, 30.0, |t| t.chars().count() as f32 * 10.0);
        assert_eq!(fitted, "def");
        assert_eq!(
            tail_slice_to_fit("ab", 30.0, |t| t.chars().count() as f32 * 10.0),
            "ab"
        );
        let mut buf = [0u8; 16];
        assert_eq!(format_u32_stack(1, &mut buf), "1");
        assert_eq!(format_u32_stack(42, &mut buf), "42");
        assert_eq!(format_u32_stack(1000, &mut buf), "1000");
    }
}
