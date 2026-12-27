use std::collections::{HashMap, HashSet};

use windows::core::{w, Result};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1BitmapBrush, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1RadialGradientBrush, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
    D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use crate::discover::{DiscoverError, DiscoverItem, DiscoverSource, WallhavenCat, WallhavenSort};
use crate::i18n::{strings, Lang, Strings};
use crate::shader::ShaderParams;
use crate::workshop::{format_size_compact, WorkshopCategory, WorkshopKind};

pub const GALLERY_LOGICAL_W: i32 = 1080;
pub const GALLERY_LOGICAL_H: i32 = 700;

const MARGIN_X: f32 = 18.0;
const TOP_Y: f32 = 14.0;
const TOP_H: f32 = 44.0;
const FILTER_Y: f32 = 66.0;
const FILTER_H: f32 = 38.0;
const MAIN_Y: f32 = 114.0;
const BOTTOM_H: f32 = 46.0;
const BOTTOM_MARGIN: f32 = 12.0;
const PANEL_GAP: f32 = 12.0;
const PREVIEW_W: f32 = 258.0;

const GRID_COLS: usize = 4;
const GRID_PAD: f32 = 12.0;
const GRID_GAP: f32 = 12.0;
const CARD_H: f32 = 108.0;
const PREVIEW_IMG_W: u32 = 468;
const PREVIEW_IMG_H: u32 = 264;
const MAX_QUERY_CHARS: usize = 128;

pub const LIVE_VIDEO_SITES: &[(&str, &str)] = &[
    ("MoeWalls Anime ↗", "https://moewalls.com/category/anime/"),
    ("MotionBGs ↗", "https://motionbgs.com/"),
    ("MyLiveWallpapers ↗", "https://mylivewallpapers.com/"),
    ("Mixkit Videos ↗", "https://mixkit.co/free-stock-video/"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkshopTab {
    Featured,
    Shaders,
    Video,
    Anime,
    Photos,
    Favorites,
    More,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MoreSubSource {
    Wallhaven,
    Bing,
    Nasa,
    Apod,
    Wiki,
}

impl MoreSubSource {
    pub fn as_source(self) -> DiscoverSource {
        match self {
            Self::Wallhaven => DiscoverSource::Wallhaven,
            Self::Bing => DiscoverSource::Bing,
            Self::Nasa => DiscoverSource::Nasa,
            Self::Apod => DiscoverSource::Apod,
            Self::Wiki => DiscoverSource::Wiki,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShaderSliderKind {
    Speed,
    Intensity,
    Hue,
}

#[derive(Clone, Debug)]
pub struct ThumbReq {
    pub source: DiscoverSource,
    pub item_id: String,
    pub url: String,
    pub w: u32,
    pub h: u32,
    pub shader_id: Option<String>,
    pub preview_strip_url: Option<String>,
    pub preview_frames: u8,
    pub custom_feed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GalleryAction {
    None,
    StartWindowDrag,
    Minimize,
    Close,
    ToggleTheme,
    ToggleLang,
    SetTab(WorkshopTab),
    SetCategory(WorkshopCategory),
    SetMoreSub(MoreSubSource),
    #[allow(dead_code)]
    SetSource(DiscoverSource),
    #[allow(dead_code)]
    SetSort(WallhavenSort),
    #[allow(dead_code)]
    SetCat(WallhavenCat),
    SetQueryAndSearch(String),
    FocusSearch,
    ClearSearch,
    Search,
    Refresh,
    Page(i32),
    LoadMore,
    SelectAll,
    ClearSelection,
    DownloadSelected,
    SetWallpaperSelected,
    SaveSelectedToLib,
    UninstallSelected,
    ImportLocalFile,
    ToggleFavorite(usize),
    SetShaderParams {
        params: ShaderParams,
        commit: bool,
    },
    OpenDownloadsDir,
    OpenExternalUrl(&'static str),
    SelectItem(usize),
    ToggleCheckItem(usize),
    ApplyItemNow(usize),
}

pub struct GallerySnapshot<'a> {
    pub lang: Lang,
    pub is_dark: bool,
    pub tab: WorkshopTab,
    pub category: WorkshopCategory,
    pub more_sub: MoreSubSource,
    pub source: DiscoverSource,
    #[allow(dead_code)]
    pub sort: WallhavenSort,
    #[allow(dead_code)]
    pub cat: WallhavenCat,
    pub page: u32,
    pub has_more: bool,
    pub loading: bool,
    pub error: Option<DiscoverError>,
    pub status_msg: Option<&'a str>,
    pub items: &'a [DiscoverItem],
    pub downloading_id: Option<&'a str>,
    pub batch_done: usize,
    pub batch_total: usize,
    pub favorites: &'a HashSet<String>,
    pub installed: &'a HashSet<String>,
    pub shader_params: ShaderParams,
}

#[derive(Clone, Copy)]
struct GalleryTheme {
    bg_top: D2D1_COLOR_F,
    bg_bot: D2D1_COLOR_F,
    glow_warm: D2D1_COLOR_F,
    glow_cool: D2D1_COLOR_F,
    panel_top: D2D1_COLOR_F,
    panel_bot: D2D1_COLOR_F,
    rim_outer: D2D1_COLOR_F,
    rim_inner: D2D1_COLOR_F,
    specular: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    track: D2D1_COLOR_F,
    card_empty: D2D1_COLOR_F,
    hover: D2D1_COLOR_F,
    pill_active: D2D1_COLOR_F,
    pill_active_ink: D2D1_COLOR_F,
    ink: D2D1_COLOR_F,
    ink_soft: D2D1_COLOR_F,
    ink_muted: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
    accent_ink: D2D1_COLOR_F,
    accent_soft: D2D1_COLOR_F,
    danger: D2D1_COLOR_F,
    danger_soft: D2D1_COLOR_F,
    status_ok: D2D1_COLOR_F,
    status_ok_soft: D2D1_COLOR_F,
    shadow_a: f32,
    shadow_b: f32,
    is_dark: bool,
}

const DARK_THEME: GalleryTheme = GalleryTheme {
    bg_top: rgb(0x14, 0x17, 0x20),
    bg_bot: rgb(0x0D, 0x0F, 0x15),
    glow_warm: rgba(0xE6, 0xA1, 0x48, 0.10),
    glow_cool: rgba(0x52, 0x7A, 0xC6, 0.09),
    panel_top: rgba(0x1E, 0x22, 0x2D, 0.88),
    panel_bot: rgba(0x16, 0x19, 0x22, 0.84),
    rim_outer: rgba(0x00, 0x00, 0x00, 0.44),
    rim_inner: rgba(0xFF, 0xFF, 0xFF, 0.10),
    specular: rgba(0xFF, 0xFF, 0xFF, 0.22),
    divider: rgba(0xFF, 0xFF, 0xFF, 0.09),
    track: rgba(0xFF, 0xFF, 0xFF, 0.08),
    card_empty: rgb(0x1A, 0x1D, 0x26),
    hover: rgba(0xFF, 0xFF, 0xFF, 0.11),
    pill_active: rgb(0xF5, 0xF6, 0xF8),
    pill_active_ink: rgb(0x14, 0x15, 0x18),
    ink: rgb(0xF5, 0xF6, 0xF8),
    ink_soft: rgb(0xC2, 0xC7, 0xD2),
    ink_muted: rgb(0x88, 0x90, 0xA0),
    accent: rgb(0xE6, 0xA1, 0x48),
    accent_ink: rgb(0x14, 0x12, 0x0E),
    accent_soft: rgba(0xE6, 0xA1, 0x48, 0.18),
    danger: rgb(0xEF, 0x53, 0x50),
    danger_soft: rgba(0xEF, 0x53, 0x50, 0.15),
    status_ok: rgb(0x34, 0xC7, 0x59),
    status_ok_soft: rgba(0x34, 0xC7, 0x59, 0.14),
    shadow_a: 0.34,
    shadow_b: 0.16,
    is_dark: true,
};

const LIGHT_THEME: GalleryTheme = GalleryTheme {
    bg_top: rgb(0xF4, 0xF6, 0xFA),
    bg_bot: rgb(0xE5, 0xE9, 0xF1),
    glow_warm: rgba(0xB8, 0x6B, 0x1F, 0.07),
    glow_cool: rgba(0x4E, 0x7A, 0xC7, 0.06),
    panel_top: rgba(0xFF, 0xFF, 0xFF, 0.86),
    panel_bot: rgba(0xF6, 0xF8, 0xFB, 0.80),
    rim_outer: rgba(0x14, 0x16, 0x1C, 0.11),
    rim_inner: rgba(0xFF, 0xFF, 0xFF, 0.90),
    specular: rgba(0xFF, 0xFF, 0xFF, 0.92),
    divider: rgba(0x14, 0x15, 0x18, 0.09),
    track: rgba(0x14, 0x15, 0x18, 0.07),
    card_empty: rgb(0xE7, 0xEB, 0xF2),
    hover: rgba(0x14, 0x15, 0x18, 0.07),
    pill_active: rgb(0x14, 0x15, 0x18),
    pill_active_ink: rgb(0xFF, 0xFF, 0xFF),
    ink: rgb(0x14, 0x15, 0x18),
    ink_soft: rgb(0x3F, 0x44, 0x50),
    ink_muted: rgb(0x64, 0x6B, 0x7A),
    accent: rgb(0xB8, 0x6B, 0x1F),
    accent_ink: rgb(0xFF, 0xFF, 0xFF),
    accent_soft: rgba(0xB8, 0x6B, 0x1F, 0.14),
    danger: rgb(0xDC, 0x26, 0x26),
    danger_soft: rgba(0xDC, 0x26, 0x26, 0.11),
    status_ok: rgb(0x16, 0xA3, 0x4A),
    status_ok_soft: rgba(0x16, 0xA3, 0x4A, 0.11),
    shadow_a: 0.11,
    shadow_b: 0.05,
    is_dark: false,
};

fn theme_for(is_dark: bool) -> &'static GalleryTheme {
    if is_dark {
        &DARK_THEME
    } else {
        &LIGHT_THEME
    }
}

struct CachedBrushes {
    is_dark: bool,
    backdrop: ID2D1LinearGradientBrush,
    glow_warm: ID2D1RadialGradientBrush,
    glow_cool: ID2D1RadialGradientBrush,
    panel: ID2D1LinearGradientBrush,
    scrim: ID2D1LinearGradientBrush,
}

impl CachedBrushes {
    fn new(rt: &ID2D1HwndRenderTarget, th: &GalleryTheme) -> Result<Self> {
        let mk_lin = |top: D2D1_COLOR_F, bot: D2D1_COLOR_F| -> Result<ID2D1LinearGradientBrush> {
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
        let mk_rad = |col: D2D1_COLOR_F| -> Result<ID2D1RadialGradientBrush> {
            let clear = D2D1_COLOR_F {
                r: col.r,
                g: col.g,
                b: col.b,
                a: 0.0,
            };
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: col,
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: clear,
                },
            ];
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: D2D_POINT_2F { x: 0.0, y: 0.0 },
                gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                radiusX: 400.0,
                radiusY: 400.0,
            };
            let sc = unsafe {
                rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?
            };
            unsafe { rt.CreateRadialGradientBrush(&props, None, &sc) }
        };

        Ok(Self {
            is_dark: th.is_dark,
            backdrop: mk_lin(th.bg_top, th.bg_bot)?,
            glow_warm: mk_rad(th.glow_warm)?,
            glow_cool: mk_rad(th.glow_cool)?,
            panel: mk_lin(th.panel_top, th.panel_bot)?,
            scrim: mk_lin(rgba(0, 0, 0, 0.0), rgba(6, 8, 12, 0.78))?,
        })
    }
}

struct TextFormats {
    title: IDWriteTextFormat,
    preview_title: IDWriteTextFormat,
    body: IDWriteTextFormat,
    body_wrap: IDWriteTextFormat,
    center_wrap: IDWriteTextFormat,
    btn: IDWriteTextFormat,
    seg: IDWriteTextFormat,
    caption: IDWriteTextFormat,
    micro: IDWriteTextFormat,
    card_title: IDWriteTextFormat,
}

impl TextFormats {
    fn new(dw: &IDWriteFactory) -> Result<Self> {
        let mk = |size: f32,
                  weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                  align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                  wrap: bool|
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
                let _ = fmt.SetParagraphAlignment(if wrap {
                    DWRITE_PARAGRAPH_ALIGNMENT_NEAR
                } else {
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER
                });
                let _ = fmt.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                });
            }
            Ok(fmt)
        };

        Ok(Self {
            title: mk(
                14.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?,
            preview_title: mk(
                12.8,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?,
            body: mk(
                11.6,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?,
            body_wrap: mk(
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?,
            center_wrap: mk(
                11.2,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                true,
            )?,
            btn: mk(
                11.8,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            seg: mk(
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            caption: mk(
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            micro: mk(
                9.8,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?,
            card_title: mk(
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?,
        })
    }
}

#[derive(Clone, Debug)]
struct HitRegion {
    rect: D2D_RECT_F,
    action: GalleryAction,
    shader_slider: Option<ShaderSliderKind>,
    card_key: Option<String>,
}

struct ThumbEntry {
    brushes: Vec<ID2D1BitmapBrush>,
    w: u32,
    h: u32,
    attempted_area: u32,
}

impl ThumbEntry {
    fn brush_at(&self, frame_idx: usize) -> Option<&ID2D1BitmapBrush> {
        if self.brushes.is_empty() {
            None
        } else {
            self.brushes.get(frame_idx % self.brushes.len())
        }
    }

    fn is_animated(&self) -> bool {
        self.brushes.len() > 1
    }
}

struct GalleryLayout {
    top_bar: D2D_RECT_F,
    filter_bar: D2D_RECT_F,
    grid_panel: D2D_RECT_F,
    preview_panel: D2D_RECT_F,
    bottom_bar: D2D_RECT_F,
    card_w: f32,
    card_h: f32,
}

fn compute_layout(win_w: f32, win_h: f32) -> GalleryLayout {
    let right = (win_w - MARGIN_X).max(MARGIN_X + 400.0);
    let bottom_bot = (win_h - BOTTOM_MARGIN).max(MAIN_Y + 200.0);
    let bottom_top = bottom_bot - BOTTOM_H;
    let main_bot = (bottom_top - 10.0).max(MAIN_Y + 120.0);
    let prev_l = (right - PREVIEW_W).max(MARGIN_X + 300.0);
    let grid_r = (prev_l - PANEL_GAP).max(MARGIN_X + 260.0);
    let grid_w = grid_r - MARGIN_X;
    let card_w = ((grid_w - GRID_PAD * 2.0 - GRID_GAP * (GRID_COLS - 1) as f32) / GRID_COLS as f32)
        .max(60.0);

    GalleryLayout {
        top_bar: rect(MARGIN_X, TOP_Y, right, TOP_Y + TOP_H),
        filter_bar: rect(MARGIN_X, FILTER_Y, right, FILTER_Y + FILTER_H),
        grid_panel: rect(MARGIN_X, MAIN_Y, grid_r, main_bot),
        preview_panel: rect(prev_l, MAIN_Y, right, main_bot),
        bottom_bar: rect(MARGIN_X, bottom_top, right, bottom_bot),
        card_w,
        card_h: CARD_H,
    }
}

struct PaintCtx<'a> {
    rt: &'a ID2D1HwndRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    cb: &'a CachedBrushes,
    fonts: &'a TextFormats,
    th: &'a GalleryTheme,
    s: &'a Strings,
    snap: &'a GallerySnapshot<'a>,
    layout: &'a GalleryLayout,
    win_w: f32,
    win_h: f32,
}

pub struct GalleryUi {
    hwnd: HWND,
    d2d: Option<ID2D1Factory>,
    dw: Option<IDWriteFactory>,
    stroke_round: Option<ID2D1StrokeStyle>,
    moon_geo: Option<ID2D1PathGeometry>,
    refresh_geo: Option<ID2D1PathGeometry>,
    fonts: Option<TextFormats>,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    cached_brushes: Option<CachedBrushes>,
    dpi_scale: f32,
    last_w: f32,
    last_h: f32,
    query: String,
    search_focused: bool,
    pending_surrogate: Option<u16>,
    scroll_y: f32,
    max_scroll: f32,
    selected_idx: Option<usize>,
    pending_select_first: bool,
    item_keys: Vec<String>,
    checked_ids: HashSet<String>,
    checked_indices_cache: Vec<usize>,
    thumbs: HashMap<String, ThumbEntry>,
    queued_thumbs: HashMap<String, (u32, u32)>,
    failed_thumbs: HashSet<String>,
    pending_thumb_reqs: Vec<ThumbReq>,
    hits: Vec<HitRegion>,
    hover_pos: Option<(f32, f32)>,
    hovered_idx: Option<usize>,
    hovered_card_key: Option<String>,
    anim_tick: u32,
    drag_slider: Option<(ShaderSliderKind, D2D_RECT_F)>,
    last_shader_params: ShaderParams,
}

impl GalleryUi {
    pub fn new(hwnd: HWND) -> Self {
        let d2d: Option<ID2D1Factory> =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok() };
        let stroke_round = d2d.as_ref().and_then(|f| {
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            };
            unsafe { f.CreateStrokeStyle(&props, None).ok() }
        });
        let moon_geo = d2d.as_ref().and_then(build_moon_geo);
        let refresh_geo = d2d.as_ref().and_then(build_refresh_geo);
        let dw: Option<IDWriteFactory> =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok() };
        let fonts = dw.as_ref().and_then(|f| TextFormats::new(f).ok());
        let dpi = if hwnd.0.is_null() {
            96.0
        } else {
            unsafe { GetDpiForWindow(hwnd).max(96) as f32 }
        };

        Self {
            hwnd,
            d2d,
            dw,
            stroke_round,
            moon_geo,
            refresh_geo,
            fonts,
            rt: None,
            brush: None,
            cached_brushes: None,
            dpi_scale: dpi / 96.0,
            last_w: GALLERY_LOGICAL_W as f32,
            last_h: GALLERY_LOGICAL_H as f32,
            query: String::new(),
            search_focused: false,
            pending_surrogate: None,
            scroll_y: 0.0,
            max_scroll: 0.0,
            selected_idx: None,
            pending_select_first: true,
            item_keys: Vec::new(),
            checked_ids: HashSet::new(),
            checked_indices_cache: Vec::new(),
            thumbs: HashMap::new(),
            queued_thumbs: HashMap::new(),
            failed_thumbs: HashSet::new(),
            pending_thumb_reqs: Vec::new(),
            hits: Vec::with_capacity(128),
            hover_pos: None,
            hovered_idx: None,
            hovered_card_key: None,
            anim_tick: 0,
            drag_slider: None,
            last_shader_params: ShaderParams::default(),
        }
    }

    pub fn needs_anim_timer(&self) -> bool {
        let hov_anim = self
            .hovered_card_key
            .as_deref()
            .and_then(|k| self.thumbs.get(k))
            .is_some_and(ThumbEntry::is_animated);
        if hov_anim {
            return true;
        }
        self.selected_idx
            .and_then(|i| self.item_keys.get(i))
            .and_then(|k| self.thumbs.get(k))
            .is_some_and(ThumbEntry::is_animated)
    }

    pub fn advance_anim(&mut self) -> bool {
        if !self.needs_anim_timer() {
            return false;
        }
        self.anim_tick = self.anim_tick.wrapping_add(1);
        true
    }

    pub fn is_search_focused(&self) -> bool {
        self.search_focused
    }

    pub fn set_search_focused(&mut self, focused: bool) {
        self.search_focused = focused;
        if !focused {
            self.pending_surrogate = None;
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_query(&mut self, q: &str) {
        self.pending_surrogate = None;
        self.query = q
            .chars()
            .filter(|&c| c >= ' ' && c != '\x7f')
            .take(MAX_QUERY_CHARS)
            .collect();
    }

    pub fn clear_query(&mut self) {
        self.query.clear();
        self.pending_surrogate = None;
    }

    pub fn on_char(&mut self, code_unit: u16) -> bool {
        if !self.search_focused {
            return false;
        }
        apply_search_char(&mut self.query, &mut self.pending_surrogate, code_unit)
    }

    pub fn on_search_backspace(&mut self) -> bool {
        if !self.search_focused {
            return false;
        }
        apply_search_backspace(&mut self.query, &mut self.pending_surrogate)
    }

    pub fn selected_idx(&self) -> Option<usize> {
        self.selected_idx
    }

    pub fn selected_indices(&self) -> Vec<usize> {
        self.checked_indices_cache.clone()
    }

    pub fn clear_selection(&mut self) {
        self.checked_ids.clear();
        self.checked_indices_cache.clear();
    }

    pub fn select_all(&mut self, count: usize) {
        if self.item_keys.is_empty() {
            self.checked_indices_cache = (0..count).collect();
            return;
        }
        let limit = count.min(self.item_keys.len());
        self.checked_ids.clear();
        for key in &self.item_keys[..limit] {
            self.checked_ids.insert(key.clone());
        }
        self.rebuild_checked_indices();
    }

    fn toggle_check_idx(&mut self, idx: usize) {
        if let Some(key) = self.item_keys.get(idx) {
            if !self.checked_ids.remove(key) {
                self.checked_ids.insert(key.clone());
            }
            self.rebuild_checked_indices();
        } else if let Some(pos) = self.checked_indices_cache.iter().position(|&v| v == idx) {
            self.checked_indices_cache.remove(pos);
        } else {
            self.checked_indices_cache.push(idx);
            self.checked_indices_cache.sort_unstable();
        }
    }

    fn rebuild_checked_indices(&mut self) {
        self.checked_indices_cache.clear();
        for (idx, key) in self.item_keys.iter().enumerate() {
            if self.checked_ids.contains(key) {
                self.checked_indices_cache.push(idx);
            }
        }
    }

    pub fn reset_for_new_results(&mut self) {
        let had_items = !self.item_keys.is_empty();
        self.scroll_y = 0.0;
        self.max_scroll = 0.0;
        self.clear_thumbs();
        self.clear_selection();
        self.item_keys.clear();
        self.selected_idx = if had_items { Some(0) } else { None };
        self.pending_select_first = true;
    }

    pub fn clear_thumbs(&mut self) {
        self.thumbs.clear();
        self.queued_thumbs.clear();
        self.failed_thumbs.clear();
        self.pending_thumb_reqs.clear();
    }

    pub fn apply_thumb(
        &mut self,
        item_id: String,
        source: DiscoverSource,
        w: u32,
        h: u32,
        pixels: Option<Vec<u8>>,
        frames: Vec<Vec<u8>>,
    ) -> bool {
        let key = item_key(source, &item_id);
        let req_area = self
            .queued_thumbs
            .remove(&key)
            .map_or(w.saturating_mul(h), |(rw, rh)| rw.saturating_mul(rh));
        let Some(rt) = self.rt.clone() else {
            return false;
        };

        let mut brushes = Vec::new();
        if !frames.is_empty() {
            for px in &frames {
                if let Some(bb) =
                    create_bgra_bitmap(&rt, px, w, h).and_then(|bmp| create_bitmap_brush(&rt, &bmp))
                {
                    brushes.push(bb);
                }
            }
        } else if let Some(px) = pixels {
            if let Some(bb) =
                create_bgra_bitmap(&rt, &px, w, h).and_then(|bmp| create_bitmap_brush(&rt, &bmp))
            {
                brushes.push(bb);
            }
        }

        let prev_attempted = self.thumbs.get(&key).map_or(0, |old| old.attempted_area);
        let attempted_area = prev_attempted.max(req_area).max(w.saturating_mul(h));

        if !brushes.is_empty() {
            self.failed_thumbs.remove(&key);
            let replace = self.thumbs.get(&key).is_none_or(|old| {
                old.brushes.is_empty()
                    || brushes.len() > old.brushes.len()
                    || w.saturating_mul(h) >= old.w.saturating_mul(old.h)
            });
            if replace {
                self.thumbs.insert(
                    key,
                    ThumbEntry {
                        brushes,
                        w,
                        h,
                        attempted_area,
                    },
                );
            } else if let Some(entry) = self.thumbs.get_mut(&key) {
                entry.attempted_area = attempted_area;
            }
        } else {
            if let Some(entry) = self.thumbs.get_mut(&key) {
                entry.attempted_area = attempted_area;
            } else {
                self.thumbs.insert(
                    key.clone(),
                    ThumbEntry {
                        brushes: Vec::new(),
                        w,
                        h,
                        attempted_area,
                    },
                );
            }
            self.failed_thumbs.insert(key);
        }
        true
    }

    pub fn drain_thumb_requests(&mut self) -> Vec<ThumbReq> {
        std::mem::take(&mut self.pending_thumb_reqs)
    }

    pub fn resize(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        let dpi = unsafe { GetDpiForWindow(self.hwnd).max(96) as f32 };
        self.dpi_scale = dpi / 96.0;
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let w = (rc.right - rc.left).max(1) as u32;
        let h = (rc.bottom - rc.top).max(1) as u32;
        let mut dip_sz = None;
        if let Some(rt) = &self.rt {
            unsafe {
                rt.SetDpi(dpi, dpi);
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: w,
                    height: h,
                });
                dip_sz = Some(rt.GetSize());
            }
        }
        if let Some(sz) = dip_sz {
            self.last_w = sz.width;
            self.last_h = sz.height;
        }
        let layout = compute_layout(self.last_w, self.last_h);
        self.update_max_scroll(&layout, self.item_keys.len());
    }

    pub fn release_resources(&mut self) {
        self.clear_thumbs();
        self.cached_brushes = None;
        self.brush = None;
        self.rt = None;
        self.hits.clear();
        self.hover_pos = None;
        self.hovered_idx = None;
        self.hovered_card_key = None;
        self.drag_slider = None;
        self.search_focused = false;
        self.pending_surrogate = None;
    }

    fn apply_shader_slider_at(
        &mut self,
        kind: ShaderSliderKind,
        r: &D2D_RECT_F,
        x: f32,
    ) -> ShaderParams {
        let w = (r.right - r.left).max(1.0);
        let frac = ((x - r.left) / w).clamp(0.0, 1.0);
        let mut p = self.last_shader_params;
        match kind {
            ShaderSliderKind::Speed => p.speed = 0.25 + frac * (2.5 - 0.25),
            ShaderSliderKind::Intensity => p.intensity = 0.4 + frac * (1.8 - 0.4),
            ShaderSliderKind::Hue => p.hue_deg = frac * 360.0,
        }
        p = p.clamped();
        self.last_shader_params = p;
        p
    }

    pub fn on_mouse_move(&mut self, x_px: i32, y_px: i32) -> (Option<GalleryAction>, bool) {
        let (x, y) = self.px_to_dip(x_px, y_px);
        self.hover_pos = Some((x, y));
        if let Some((kind, r)) = self.drag_slider {
            let params = self.apply_shader_slider_at(kind, &r, x);
            return (
                Some(GalleryAction::SetShaderParams {
                    params,
                    commit: false,
                }),
                true,
            );
        }
        let new_hov = self.hits.iter().rposition(|h| contains(&h.rect, x, y));
        let new_card = self
            .hits
            .iter()
            .rev()
            .find(|h| h.card_key.is_some() && contains(&h.rect, x, y))
            .and_then(|h| h.card_key.clone());
        let dirty = new_hov != self.hovered_idx || new_card != self.hovered_card_key;
        self.hovered_idx = new_hov;
        self.hovered_card_key = new_card;
        (None, dirty)
    }

    pub fn on_mouse_up(&mut self, x_px: i32, y_px: i32) -> Option<GalleryAction> {
        let (kind, r) = self.drag_slider.take()?;
        let (x, _) = self.px_to_dip(x_px, y_px);
        let params = self.apply_shader_slider_at(kind, &r, x);
        Some(GalleryAction::SetShaderParams {
            params,
            commit: true,
        })
    }

    pub fn on_mouse_leave(&mut self) -> bool {
        self.hover_pos = None;
        let a = self.hovered_idx.take().is_some();
        let b = self.hovered_card_key.take().is_some();
        a || b
    }

    pub fn on_mouse_wheel(&mut self, delta: i32) -> bool {
        let next = (self.scroll_y - (delta as f32) * 0.5).clamp(0.0, self.max_scroll);
        let changed = (next - self.scroll_y).abs() > 0.01;
        self.scroll_y = next;
        changed
    }

    pub fn on_mouse_down(&mut self, x_px: i32, y_px: i32, ctrl: bool) -> (GalleryAction, bool) {
        let (x, y) = self.px_to_dip(x_px, y_px);
        self.hover_pos = Some((x, y));

        let hit = self
            .hits
            .iter()
            .rev()
            .find(|h| contains(&h.rect, x, y))
            .map(|h| (h.action.clone(), h.shader_slider, h.rect));

        let Some((action, slider_kind, hit_rect)) = hit else {
            let focus_dirty = self.clear_search_focus();
            return (GalleryAction::StartWindowDrag, focus_dirty);
        };

        if let Some(kind) = slider_kind {
            self.clear_search_focus();
            self.drag_slider = Some((kind, hit_rect));
            let params = self.apply_shader_slider_at(kind, &hit_rect, x);
            return (
                GalleryAction::SetShaderParams {
                    params,
                    commit: false,
                },
                true,
            );
        }

        if matches!(action, GalleryAction::FocusSearch) {
            let dirty = !self.search_focused;
            self.search_focused = true;
            return (GalleryAction::FocusSearch, dirty);
        }

        let focus_dirty = self.clear_search_focus();
        match action {
            GalleryAction::ToggleCheckItem(idx) => {
                self.toggle_check_idx(idx);
                (GalleryAction::ToggleCheckItem(idx), true)
            }
            GalleryAction::SelectItem(idx) if ctrl => {
                self.toggle_check_idx(idx);
                (GalleryAction::ToggleCheckItem(idx), true)
            }
            GalleryAction::SelectItem(idx) => {
                let dirty = focus_dirty || self.selected_idx != Some(idx);
                self.selected_idx = Some(idx);
                (GalleryAction::SelectItem(idx), dirty)
            }
            GalleryAction::SelectAll => {
                self.select_all(self.item_keys.len());
                (GalleryAction::SelectAll, true)
            }
            GalleryAction::ClearSelection => {
                self.clear_selection();
                (GalleryAction::ClearSelection, true)
            }
            GalleryAction::ClearSearch => {
                self.clear_query();
                (GalleryAction::ClearSearch, true)
            }
            GalleryAction::SetQueryAndSearch(q) => {
                self.set_query(&q);
                (GalleryAction::SetQueryAndSearch(q), true)
            }
            other => (other, focus_dirty),
        }
    }

    pub fn on_double_click(&mut self, x_px: i32, y_px: i32) -> GalleryAction {
        let (x, y) = self.px_to_dip(x_px, y_px);
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|h| contains(&h.rect, x, y))
            .map(|h| h.action.clone());
        match hit {
            Some(GalleryAction::SelectItem(idx)) => {
                self.selected_idx = Some(idx);
                GalleryAction::ApplyItemNow(idx)
            }
            _ => GalleryAction::None,
        }
    }

    pub fn render(&mut self, snap: &GallerySnapshot<'_>) -> bool {
        if self.ensure_target().is_err() {
            return false;
        }
        let th = theme_for(snap.is_dark);
        if self.ensure_cached_brushes(th).is_err() {
            return false;
        }
        let (Some(rt), Some(brush)) = (self.rt.clone(), self.brush.clone()) else {
            return false;
        };

        let sz = unsafe { rt.GetSize() };
        self.last_w = sz.width;
        self.last_h = sz.height;
        self.last_shader_params = snap.shader_params;
        let layout = compute_layout(sz.width, sz.height);

        self.sync_items(snap.items, &layout);
        self.queue_visible_thumbs(snap.items, &layout);

        let (Some(fonts), Some(cb)) = (self.fonts.as_ref(), self.cached_brushes.as_ref()) else {
            return false;
        };
        let s = strings(snap.lang);
        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();

        let ctx = PaintCtx {
            rt: &rt,
            brush: &brush,
            cb,
            fonts,
            th,
            s,
            snap,
            layout: &layout,
            win_w: sz.width,
            win_h: sz.height,
        };

        unsafe {
            rt.BeginDraw();
        }
        self.draw_backdrop(&ctx);
        self.draw_top_bar(&ctx, &mut hits);
        self.draw_filter_strip(&ctx, &mut hits);
        self.draw_grid_panel(&ctx, &mut hits);
        self.draw_preview_panel(&ctx, &mut hits);
        self.draw_bottom_bar(&ctx, &mut hits);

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

    fn px_to_dip(&self, x: i32, y: i32) -> (f32, f32) {
        (
            x as f32 / self.dpi_scale.max(0.5),
            y as f32 / self.dpi_scale.max(0.5),
        )
    }

    fn clear_search_focus(&mut self) -> bool {
        self.pending_surrogate = None;
        if self.search_focused {
            self.search_focused = false;
            true
        } else {
            false
        }
    }

    fn sync_items(&mut self, items: &[DiscoverItem], layout: &GalleryLayout) {
        let same_len = self.item_keys.len() == items.len();
        let unchanged = same_len
            && items
                .iter()
                .zip(self.item_keys.iter())
                .all(|(it, k)| key_matches(k, it.source, &it.id));
        if !unchanged {
            self.item_keys.clear();
            self.item_keys
                .extend(items.iter().map(|it| item_key(it.source, &it.id)));
            self.rebuild_checked_indices();
        }

        if items.is_empty() {
            self.selected_idx = None;
        } else if self.pending_select_first {
            self.selected_idx = Some(0);
            self.pending_select_first = false;
        } else if let Some(idx) = self.selected_idx {
            if idx >= items.len() {
                self.selected_idx = Some(0);
            }
        } else {
            self.selected_idx = Some(0);
        }

        self.update_max_scroll(layout, items.len());
    }

    fn update_max_scroll(&mut self, layout: &GalleryLayout, item_count: usize) {
        let rows = if item_count == 0 {
            0
        } else {
            item_count.div_ceil(GRID_COLS)
        };
        let content_h = if rows == 0 {
            0.0
        } else {
            GRID_PAD * 2.0 + rows as f32 * layout.card_h + (rows - 1) as f32 * GRID_GAP
        };
        let view_h = (layout.grid_panel.bottom - layout.grid_panel.top).max(1.0);
        self.max_scroll = (content_h - view_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll);
    }

    fn queue_visible_thumbs(&mut self, items: &[DiscoverItem], layout: &GalleryLayout) {
        if items.is_empty() {
            return;
        }
        let pitch = layout.card_h + GRID_GAP;
        let view_h = (layout.grid_panel.bottom - layout.grid_panel.top).max(1.0);
        let first_row = (self.scroll_y / pitch).floor().max(0.0) as usize;
        let last_row = ((self.scroll_y + view_h) / pitch).ceil().max(0.0) as usize;
        let start = first_row.saturating_mul(GRID_COLS);
        let end = last_row
            .saturating_add(2)
            .saturating_mul(GRID_COLS)
            .min(items.len());

        let gw = (layout.card_w * self.dpi_scale).ceil().clamp(200.0, 384.0) as u32;
        let gh = (layout.card_h * self.dpi_scale).ceil().clamp(112.0, 216.0) as u32;

        for item in &items[start..end] {
            self.maybe_queue_thumb(item, gw, gh);
        }
        if let Some(sel) = self.selected_idx.and_then(|i| items.get(i)) {
            self.maybe_queue_thumb(sel, PREVIEW_IMG_W, PREVIEW_IMG_H);
        }
    }

    fn maybe_queue_thumb(&mut self, item: &DiscoverItem, req_w: u32, req_h: u32) {
        let has_shader = item.meta.shader_id.is_some();
        if item.thumb_url.is_empty() && !has_shader {
            return;
        }
        let key = item_key(item.source, &item.id);
        if self.failed_thumbs.contains(&key) {
            return;
        }
        let req_area = req_w.saturating_mul(req_h);
        if let Some(entry) = self.thumbs.get(&key) {
            if entry.brushes.is_empty() || entry.attempted_area >= req_area {
                return;
            }
        }
        if let Some(&(qw, qh)) = self.queued_thumbs.get(&key) {
            if qw.saturating_mul(qh) >= req_area {
                return;
            }
        }
        self.queued_thumbs.insert(key, (req_w, req_h));
        self.pending_thumb_reqs.push(ThumbReq {
            source: item.source,
            item_id: item.id.clone(),
            url: item.thumb_url.clone(),
            w: req_w,
            h: req_h,
            shader_id: item.meta.shader_id.clone(),
            preview_strip_url: item.meta.preview_strip_url.clone(),
            preview_frames: item.meta.preview_frames,
            custom_feed: item.meta.custom_feed,
        });
    }

    fn ensure_target(&mut self) -> Result<()> {
        if self.rt.is_some() && self.brush.is_some() {
            return Ok(());
        }
        let Some(d2d) = &self.d2d else {
            return Err(windows::core::Error::from_win32());
        };
        let dpi = if self.hwnd.0.is_null() {
            96.0
        } else {
            unsafe { GetDpiForWindow(self.hwnd).max(96) as f32 }
        };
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
        let rt = unsafe { d2d.CreateHwndRenderTarget(&rt_props, &hwnd_props)? };
        let brush = unsafe { rt.CreateSolidColorBrush(&DARK_THEME.ink, None)? };
        self.rt = Some(rt);
        self.brush = Some(brush);
        self.cached_brushes = None;
        Ok(())
    }

    fn ensure_cached_brushes(&mut self, th: &GalleryTheme) -> Result<()> {
        if self
            .cached_brushes
            .as_ref()
            .is_some_and(|c| c.is_dark == th.is_dark)
        {
            return Ok(());
        }
        let Some(rt) = &self.rt else {
            return Ok(());
        };
        self.cached_brushes = Some(CachedBrushes::new(rt, th)?);
        Ok(())
    }

    fn is_hovered(&self, r: &D2D_RECT_F) -> bool {
        self.hover_pos.is_some_and(|(x, y)| contains(r, x, y))
    }

    fn measure_text_w(&self, text: &str, fmt: &IDWriteTextFormat, max_w: f32) -> f32 {
        let Some(dw) = &self.dw else {
            return (text.chars().count() as f32 * 6.5).min(max_w);
        };
        with_utf16(text, |wide| {
            let Ok(layout) = (unsafe { dw.CreateTextLayout(wide, fmt, max_w, 36.0) }) else {
                return (text.chars().count() as f32 * 6.5).min(max_w);
            };
            let mut m = DWRITE_TEXT_METRICS::default();
            if unsafe { layout.GetMetrics(&mut m) }.is_ok() {
                m.widthIncludingTrailingWhitespace.min(max_w)
            } else {
                (text.chars().count() as f32 * 6.5).min(max_w)
            }
        })
    }

    fn draw_backdrop(&self, ctx: &PaintCtx<'_>) {
        let full = rect(0.0, 0.0, ctx.win_w, ctx.win_h);
        unsafe {
            ctx.cb
                .backdrop
                .SetStartPoint(D2D_POINT_2F { x: 0.0, y: 0.0 });
            ctx.cb.backdrop.SetEndPoint(D2D_POINT_2F {
                x: ctx.win_w * 0.2,
                y: ctx.win_h,
            });
            ctx.rt.FillRectangle(&full, &ctx.cb.backdrop);

            ctx.cb.glow_warm.SetCenter(D2D_POINT_2F {
                x: ctx.win_w * 0.88,
                y: ctx.win_h * 0.12,
            });
            ctx.cb.glow_warm.SetRadiusX(ctx.win_w * 0.42);
            ctx.cb.glow_warm.SetRadiusY(ctx.win_h * 0.55);
            ctx.rt.FillRectangle(&full, &ctx.cb.glow_warm);

            ctx.cb.glow_cool.SetCenter(D2D_POINT_2F {
                x: ctx.win_w * 0.14,
                y: ctx.win_h * 0.90,
            });
            ctx.cb.glow_cool.SetRadiusX(ctx.win_w * 0.45);
            ctx.cb.glow_cool.SetRadiusY(ctx.win_h * 0.48);
            ctx.rt.FillRectangle(&full, &ctx.cb.glow_cool);
        }
    }

    fn draw_glass_panel(&self, ctx: &PaintCtx<'_>, rr: D2D1_ROUNDED_RECT) {
        let s1 = rrect(
            rr.rect.left,
            rr.rect.top + 5.0,
            rr.rect.right,
            rr.rect.bottom + 8.0,
            rr.radiusX + 1.0,
        );
        let s2 = rrect(
            rr.rect.left,
            rr.rect.top + 2.0,
            rr.rect.right,
            rr.rect.bottom + 4.0,
            rr.radiusX,
        );
        fill_rrect(ctx.rt, ctx.brush, s1, rgba(0, 0, 0, ctx.th.shadow_b));
        fill_rrect(ctx.rt, ctx.brush, s2, rgba(0, 0, 0, ctx.th.shadow_a));

        unsafe {
            ctx.cb.panel.SetStartPoint(D2D_POINT_2F {
                x: rr.rect.left,
                y: rr.rect.top,
            });
            ctx.cb.panel.SetEndPoint(D2D_POINT_2F {
                x: rr.rect.left,
                y: rr.rect.bottom,
            });
            ctx.rt.FillRoundedRectangle(&rr, &ctx.cb.panel);
        }
        stroke_rrect(ctx.rt, ctx.brush, rr, ctx.th.rim_outer, 1.0);
        let inner = rrect(
            rr.rect.left + 0.8,
            rr.rect.top + 0.8,
            rr.rect.right - 0.8,
            rr.rect.bottom - 0.8,
            (rr.radiusX - 0.8).max(1.0),
        );
        stroke_rrect(ctx.rt, ctx.brush, inner, ctx.th.rim_inner, 0.8);
        if let Some(stroke) = &self.stroke_round {
            let pad = rr.radiusX.min(16.0);
            if rr.rect.right - rr.rect.left > pad * 2.5 {
                unsafe {
                    ctx.brush.SetColor(&ctx.th.specular);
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
                        stroke,
                    );
                }
            }
        }
    }

    fn draw_top_bar(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let bar = ctx.layout.top_bar;
        self.draw_glass_panel(ctx, rrect_of(bar, 14.0));
        let cy = (bar.top + bar.bottom) * 0.5;
        let th = ctx.th;

        // Left: amber accent dot + title + count pill
        fill_circle(ctx.rt, ctx.brush, bar.left + 18.0, cy, 4.0, th.accent);
        let title_w = self.measure_text_w(ctx.s.gal_title, &ctx.fonts.title, 220.0);
        draw_text(
            ctx.rt,
            ctx.brush,
            ctx.s.gal_title,
            &ctx.fonts.title,
            rect(
                bar.left + 29.0,
                bar.top,
                bar.left + 32.0 + title_w,
                bar.bottom,
            ),
            th.ink,
        );
        let mut cbuf = [0u8; 16];
        let ctxt = format_u32_stack(ctx.snap.items.len() as u32, &mut cbuf);
        let cw = (self.measure_text_w(ctxt, &ctx.fonts.micro, 64.0) + 14.0).max(26.0);
        let cx0 = bar.left + 38.0 + title_w;
        let count_rr = rrect(cx0, cy - 10.0, cx0 + cw, cy + 10.0, 10.0);
        fill_rrect(ctx.rt, ctx.brush, count_rr, th.accent_soft);
        draw_text(
            ctx.rt,
            ctx.brush,
            ctxt,
            &ctx.fonts.micro,
            count_rr.rect,
            th.accent,
        );

        // Right controls: Import | Theme | Lang | divider | Min | Close
        let r_cls = rrect(bar.right - 38.0, cy - 15.0, bar.right - 8.0, cy + 15.0, 9.0);
        let r_min = rrect(
            bar.right - 72.0,
            cy - 15.0,
            bar.right - 42.0,
            cy + 15.0,
            9.0,
        );
        let div_x = bar.right - 79.0;
        let r_lang = rrect(
            bar.right - 122.0,
            cy - 15.0,
            bar.right - 86.0,
            cy + 15.0,
            9.0,
        );
        let r_theme = rrect(
            bar.right - 158.0,
            cy - 15.0,
            bar.right - 126.0,
            cy + 15.0,
            9.0,
        );
        let imp_w = (self.measure_text_w(ctx.s.ws_import, &ctx.fonts.seg, 96.0) + 18.0).max(58.0);
        let r_imp = rrect(
            r_theme.rect.left - 8.0 - imp_w,
            cy - 15.0,
            r_theme.rect.left - 8.0,
            cy + 15.0,
            9.0,
        );
        let imp_hov = self.is_hovered(&r_imp.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            r_imp,
            if imp_hov { th.accent_soft } else { th.track },
        );
        stroke_rrect(
            ctx.rt,
            ctx.brush,
            r_imp,
            if imp_hov { th.accent } else { th.divider },
            0.9,
        );
        draw_text(
            ctx.rt,
            ctx.brush,
            ctx.s.ws_import,
            &ctx.fonts.seg,
            r_imp.rect,
            if imp_hov { th.accent } else { th.ink_soft },
        );
        push_hit(hits, r_imp.rect, GalleryAction::ImportLocalFile);

        let th_hov = self.is_hovered(&r_theme.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            r_theme,
            if th_hov { th.hover } else { th.track },
        );
        let tcx = (r_theme.rect.left + r_theme.rect.right) * 0.5;
        if th.is_dark {
            self.draw_moon_icon(ctx, tcx, cy, if th_hov { th.accent } else { th.ink });
        } else {
            self.draw_sun_icon(ctx, tcx, cy, if th_hov { th.accent } else { th.ink });
        }
        push_hit(hits, r_theme.rect, GalleryAction::ToggleTheme);

        let lang_hov = self.is_hovered(&r_lang.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            r_lang,
            if lang_hov { th.hover } else { th.track },
        );
        let ltxt = if ctx.snap.lang == Lang::Vi {
            "VI"
        } else {
            "EN"
        };
        draw_text(
            ctx.rt,
            ctx.brush,
            ltxt,
            &ctx.fonts.micro,
            r_lang.rect,
            th.ink,
        );
        push_hit(hits, r_lang.rect, GalleryAction::ToggleLang);

        fill_rect(
            ctx.rt,
            ctx.brush,
            rect(div_x, cy - 9.0, div_x + 1.0, cy + 9.0),
            th.divider,
        );

        if self.is_hovered(&r_min.rect) {
            fill_rrect(ctx.rt, ctx.brush, r_min, th.hover);
        }
        self.draw_minus_glyph(
            ctx,
            (r_min.rect.left + r_min.rect.right) * 0.5,
            cy + 0.5,
            th.ink_soft,
        );
        push_hit(hits, r_min.rect, GalleryAction::Minimize);

        let cls_hov = self.is_hovered(&r_cls.rect);
        if cls_hov {
            fill_rrect(ctx.rt, ctx.brush, r_cls, th.danger);
        }
        self.draw_x_glyph(
            ctx,
            (r_cls.rect.left + r_cls.rect.right) * 0.5,
            cy,
            if cls_hov {
                rgb(0xFF, 0xFF, 0xFF)
            } else {
                th.ink_soft
            },
            3.8,
        );
        push_hit(hits, r_cls.rect, GalleryAction::Close);

        // Search input (370 DIPs target, clamped cleanly between title and right controls)
        let left_limit = count_rr.rect.right + 16.0;
        let right_limit = r_imp.rect.left - 16.0;
        let avail = (right_limit - left_limit).max(160.0);
        let search_w = avail.min(370.0);
        let sx = left_limit + (avail - search_w) * 0.5;
        let sr = rrect(sx, cy - 16.0, sx + search_w, cy + 16.0, 16.0);
        fill_rrect(ctx.rt, ctx.brush, sr, th.track);
        stroke_rrect(
            ctx.rt,
            ctx.brush,
            sr,
            if self.search_focused {
                th.accent
            } else {
                th.divider
            },
            if self.search_focused { 1.3 } else { 0.8 },
        );
        self.draw_magnifier_icon(
            ctx,
            sx + 16.0,
            cy,
            if self.search_focused {
                th.accent
            } else {
                th.ink_muted
            },
        );
        push_hit(hits, sr.rect, GalleryAction::FocusSearch);

        let text_l = sx + 30.0;
        let text_r = sx + search_w - 28.0;
        let max_tw = (text_r - text_l - 2.0).max(20.0);
        if self.query.is_empty() {
            draw_text(
                ctx.rt,
                ctx.brush,
                ctx.s.disc_search_ph,
                &ctx.fonts.body,
                rect(text_l, sr.rect.top, text_r, sr.rect.bottom),
                th.ink_muted,
            );
            if self.search_focused {
                draw_caret(ctx.rt, ctx.brush, text_l, cy, th.accent);
            }
        } else {
            let visible = tail_slice_to_fit(&self.query, max_tw, |t| {
                self.measure_text_w(t, &ctx.fonts.body, 4096.0)
            });
            draw_text(
                ctx.rt,
                ctx.brush,
                visible,
                &ctx.fonts.body,
                rect(text_l, sr.rect.top, text_r, sr.rect.bottom),
                th.ink,
            );
            if self.search_focused {
                let tw = self.measure_text_w(visible, &ctx.fonts.body, max_tw);
                draw_caret(
                    ctx.rt,
                    ctx.brush,
                    (text_l + tw + 1.5).min(text_r),
                    cy,
                    th.accent,
                );
            }
            let clr = rrect(
                sx + search_w - 25.0,
                cy - 10.0,
                sx + search_w - 5.0,
                cy + 10.0,
                10.0,
            );
            let chov = self.is_hovered(&clr.rect);
            fill_rrect(
                ctx.rt,
                ctx.brush,
                clr,
                if chov { th.hover } else { th.divider },
            );
            self.draw_x_glyph(
                ctx,
                (clr.rect.left + clr.rect.right) * 0.5,
                cy,
                if chov { th.ink } else { th.ink_soft },
                2.8,
            );
            push_hit(hits, clr.rect, GalleryAction::ClearSearch);
        }
    }

    fn draw_filter_strip(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let bar = ctx.layout.filter_bar;
        self.draw_glass_panel(ctx, rrect_of(bar, 12.0));
        push_hit(hits, bar, GalleryAction::None);

        let cy = (bar.top + bar.bottom) * 0.5;
        let th = ctx.th;
        let s = ctx.s;

        // Left: 7 Workshop tabs inside capsule (animated-first)
        let tabs = [
            (WorkshopTab::Featured, s.ws_tab_featured),
            (WorkshopTab::Video, s.ws_tab_video),
            (WorkshopTab::Shaders, s.ws_tab_shaders),
            (WorkshopTab::Anime, s.ws_tab_anime),
            (WorkshopTab::Photos, s.ws_tab_photos),
            (WorkshopTab::Favorites, s.ws_tab_favorites),
            (WorkshopTab::More, s.ws_tab_more),
        ];
        let mut widths = [0.0f32; 7];
        let mut total_w = 4.0f32;
        for (i, (_, label)) in tabs.iter().enumerate() {
            let w = (self.measure_text_w(label, &ctx.fonts.seg, 120.0) + 16.0).max(44.0);
            widths[i] = w;
            total_w += w;
        }
        let sx0 = bar.left + 8.0;
        fill_rrect(
            ctx.rt,
            ctx.brush,
            rrect(sx0, cy - 14.0, sx0 + total_w, cy + 14.0, 14.0),
            th.track,
        );
        let mut x = sx0 + 2.0;
        for (i, (tab, label)) in tabs.iter().enumerate() {
            let cr = rrect(x, cy - 12.0, x + widths[i], cy + 12.0, 12.0);
            let active = ctx.snap.tab == *tab;
            if active {
                fill_rrect(ctx.rt, ctx.brush, cr, th.pill_active);
            } else if self.is_hovered(&cr.rect) {
                fill_rrect(ctx.rt, ctx.brush, cr, th.hover);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                label,
                &ctx.fonts.seg,
                cr.rect,
                if active {
                    th.pill_active_ink
                } else {
                    th.ink_soft
                },
            );
            push_hit(hits, cr.rect, GalleryAction::SetTab(*tab));
            x += widths[i];
        }

        // Right: context-aware pills (Categories / Sort / More sub-sources)
        let right_min_x = sx0 + total_w + 10.0;
        match ctx.snap.tab {
            WorkshopTab::Featured | WorkshopTab::Video | WorkshopTab::Shaders => {
                let cats = [
                    (WorkshopCategory::All, s.ws_cat_all),
                    (WorkshopCategory::Anime, s.ws_cat_anime),
                    (WorkshopCategory::Cyberpunk, s.ws_cat_cyber),
                    (WorkshopCategory::Space, s.ws_cat_space),
                    (WorkshopCategory::Nature, s.ws_cat_nature),
                    (WorkshopCategory::Lofi, s.ws_cat_lofi),
                    (WorkshopCategory::Minimal, s.ws_cat_minimal),
                    (WorkshopCategory::Abstract, s.ws_cat_abstract),
                ];
                let mut cx_r = bar.right - 8.0;
                for &(cat, label) in cats.iter().rev() {
                    let cw = (self.measure_text_w(label, &ctx.fonts.seg, 96.0) + 14.0).max(38.0);
                    let cl = cx_r - cw;
                    if cl < right_min_x {
                        break;
                    }
                    let cr = rrect(cl, cy - 12.0, cx_r, cy + 12.0, 12.0);
                    let active = ctx.snap.category == cat;
                    fill_rrect(
                        ctx.rt,
                        ctx.brush,
                        cr,
                        if active {
                            th.accent_soft
                        } else if self.is_hovered(&cr.rect) {
                            th.hover
                        } else {
                            th.track
                        },
                    );
                    if active {
                        stroke_rrect(ctx.rt, ctx.brush, cr, th.accent, 1.0);
                    }
                    draw_text(
                        ctx.rt,
                        ctx.brush,
                        label,
                        &ctx.fonts.seg,
                        cr.rect,
                        if active { th.accent } else { th.ink_soft },
                    );
                    push_hit(hits, cr.rect, GalleryAction::SetCategory(cat));
                    cx_r = cl - 4.0;
                }
            }
            WorkshopTab::More => {
                let subs = [
                    (MoreSubSource::Wallhaven, s.disc_wallhaven),
                    (MoreSubSource::Bing, s.disc_bing),
                    (MoreSubSource::Nasa, s.disc_nasa),
                    (MoreSubSource::Apod, s.gal_apod),
                    (MoreSubSource::Wiki, s.disc_wiki),
                ];
                self.draw_chip_capsule_right(
                    ctx,
                    bar.right - 8.0,
                    cy,
                    right_min_x,
                    &subs.map(|(sub, l)| {
                        (l, ctx.snap.more_sub == sub, GalleryAction::SetMoreSub(sub))
                    }),
                    hits,
                );
            }
            WorkshopTab::Anime | WorkshopTab::Photos | WorkshopTab::Favorites => {
                let tags = quick_search_tags(ctx.snap.source, ctx.snap.lang);
                let mut tx = bar.right - 8.0;
                for &(label, kw) in tags.iter().rev() {
                    let tw = (self.measure_text_w(label, &ctx.fonts.seg, 120.0) + 18.0).max(48.0);
                    let l = tx - tw;
                    if l < right_min_x {
                        break;
                    }
                    let tr = rrect(l, cy - 12.0, tx, cy + 12.0, 12.0);
                    let active = self.query.trim().eq_ignore_ascii_case(kw);
                    fill_rrect(
                        ctx.rt,
                        ctx.brush,
                        tr,
                        if active {
                            th.accent_soft
                        } else if self.is_hovered(&tr.rect) {
                            th.hover
                        } else {
                            th.track
                        },
                    );
                    if active {
                        stroke_rrect(ctx.rt, ctx.brush, tr, th.accent, 1.0);
                    }
                    draw_text(
                        ctx.rt,
                        ctx.brush,
                        label,
                        &ctx.fonts.seg,
                        tr.rect,
                        if active { th.accent } else { th.ink_soft },
                    );
                    push_hit(
                        hits,
                        tr.rect,
                        GalleryAction::SetQueryAndSearch(kw.to_string()),
                    );
                    tx = l - 6.0;
                }
            }
        }
    }

    fn draw_chip_capsule_right(
        &self,
        ctx: &PaintCtx<'_>,
        right_edge: f32,
        cy: f32,
        min_x: f32,
        items: &[(&str, bool, GalleryAction)],
        hits: &mut Vec<HitRegion>,
    ) -> f32 {
        let mut widths = Vec::with_capacity(items.len());
        let mut total = 4.0f32;
        for (label, _, _) in items {
            let w = (self.measure_text_w(label, &ctx.fonts.seg, 96.0) + 14.0).max(38.0);
            widths.push(w);
            total += w;
        }
        let start_x = (right_edge - total).max(min_x);
        if start_x + total > right_edge + 2.0 {
            return right_edge;
        }
        fill_rrect(
            ctx.rt,
            ctx.brush,
            rrect(start_x, cy - 14.0, start_x + total, cy + 14.0, 14.0),
            ctx.th.track,
        );
        let mut x = start_x + 2.0;
        for (i, (label, active, action)) in items.iter().enumerate() {
            let cr = rrect(x, cy - 12.0, x + widths[i], cy + 12.0, 12.0);
            if *active {
                fill_rrect(ctx.rt, ctx.brush, cr, ctx.th.accent_soft);
                stroke_rrect(ctx.rt, ctx.brush, cr, ctx.th.accent, 1.0);
            } else if self.is_hovered(&cr.rect) {
                fill_rrect(ctx.rt, ctx.brush, cr, ctx.th.hover);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                label,
                &ctx.fonts.seg,
                cr.rect,
                if *active {
                    ctx.th.accent
                } else {
                    ctx.th.ink_soft
                },
            );
            push_hit(hits, cr.rect, action.clone());
            x += widths[i];
        }
        start_x
    }

    fn draw_grid_panel(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let gp = ctx.layout.grid_panel;
        self.draw_glass_panel(ctx, rrect_of(gp, 14.0));
        push_hit(hits, gp, GalleryAction::None);

        let clip = rect(gp.left + 1.0, gp.top + 1.0, gp.right - 1.0, gp.bottom - 1.0);
        unsafe {
            ctx.rt
                .PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        if ctx.snap.items.is_empty() {
            if !ctx.snap.loading
                && ctx.snap.source == DiscoverSource::Video
                && ctx.snap.error.is_none()
            {
                self.draw_video_sites_hub(ctx, gp, clip, hits);
            } else {
                self.draw_grid_empty(ctx, gp);
            }
        } else {
            self.draw_grid_cards(ctx, gp, clip, hits);
        }

        unsafe {
            ctx.rt.PopAxisAlignedClip();
        }

        // Thin rounded scrollbar on right edge
        if self.max_scroll > 0.5 {
            let view_h = (gp.bottom - gp.top - 16.0).max(20.0);
            let total_h = view_h + self.max_scroll;
            let thumb_h = (view_h * (view_h / total_h)).clamp(28.0, view_h);
            let frac = (self.scroll_y / self.max_scroll).clamp(0.0, 1.0);
            let ty = gp.top + 8.0 + (view_h - thumb_h) * frac;
            let track_r = rrect(
                gp.right - 7.5,
                gp.top + 8.0,
                gp.right - 3.5,
                gp.bottom - 8.0,
                2.0,
            );
            fill_rrect(ctx.rt, ctx.brush, track_r, ctx.th.track);
            let thumb_r = rrect(gp.right - 7.5, ty, gp.right - 3.5, ty + thumb_h, 2.0);
            fill_rrect(ctx.rt, ctx.brush, thumb_r, ctx.th.accent);
        }
    }

    fn draw_grid_empty(&self, ctx: &PaintCtx<'_>, gp: D2D_RECT_F) {
        let th = ctx.th;
        for row in 0..2 {
            for col in 0..GRID_COLS {
                let x = gp.left + GRID_PAD + col as f32 * (ctx.layout.card_w + GRID_GAP);
                let y = gp.top + GRID_PAD + row as f32 * (ctx.layout.card_h + GRID_GAP);
                let cr = rrect(x, y, x + ctx.layout.card_w, y + ctx.layout.card_h, 10.0);
                fill_rrect(ctx.rt, ctx.brush, cr, th.card_empty);
                stroke_rrect(ctx.rt, ctx.brush, cr, th.divider, 0.7);
            }
        }
        let (msg, is_err) = if ctx.snap.loading {
            (ctx.s.disc_loading, false)
        } else if let Some(err) = ctx.snap.error {
            (discover_error_text(err, ctx.s), true)
        } else if ctx.snap.tab == WorkshopTab::Favorites {
            (ctx.s.ws_fav_empty, false)
        } else {
            (ctx.s.disc_empty, false)
        };
        let max_w = (gp.right - gp.left - 48.0).max(120.0);
        let tw = self.measure_text_w(msg, &ctx.fonts.caption, max_w - 28.0);
        let pw = (tw + 32.0).clamp(112.0, max_w);
        let pcx = (gp.left + gp.right) * 0.5;
        let pcy = (gp.top + gp.bottom) * 0.5;
        let pr = rrect(pcx - pw * 0.5, pcy - 16.0, pcx + pw * 0.5, pcy + 16.0, 16.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            pr,
            if is_err { th.danger_soft } else { th.panel_top },
        );
        stroke_rrect(
            ctx.rt,
            ctx.brush,
            pr,
            if is_err { th.danger } else { th.divider },
            1.0,
        );
        draw_text(
            ctx.rt,
            ctx.brush,
            msg,
            &ctx.fonts.caption,
            pr.rect,
            if is_err { th.danger } else { th.ink_soft },
        );
    }

    fn draw_video_sites_hub(
        &self,
        ctx: &PaintCtx<'_>,
        gp: D2D_RECT_F,
        clip: D2D_RECT_F,
        hits: &mut Vec<HitRegion>,
    ) {
        let th = ctx.th;
        let gp_w = (gp.right - gp.left).max(1.0);
        let gp_h = (gp.bottom - gp.top).max(1.0);
        let card_w = (gp_w - 48.0).clamp(260.0, 560.0);
        let card_h = (gp_h - 40.0).clamp(280.0, 338.0);
        let cx = (gp.left + gp.right) * 0.5;
        let cy = (gp.top + gp.bottom) * 0.5;
        let card_l = cx - card_w * 0.5;
        let card_t = cy - card_h * 0.5;
        let card_rr = rrect(card_l, card_t, card_l + card_w, card_t + card_h, 16.0);
        self.draw_glass_panel(ctx, card_rr);

        let pad_x = 28.0;
        let inner_l = card_l + pad_x;
        let inner_r = card_l + card_w - pad_x;
        let inner_w = (inner_r - inner_l).max(180.0);

        let badge_y = card_t + 40.0;
        fill_circle(ctx.rt, ctx.brush, cx, badge_y, 20.0, th.accent_soft);
        stroke_circle(ctx.rt, ctx.brush, cx, badge_y, 20.0, th.accent, 1.1);
        self.draw_play_glyph(ctx, cx + 1.0, badge_y, 6.0, th.accent);

        let (title, subtitle, footnote) = video_hub_copy(ctx.snap.lang);
        let title_y = card_t + 72.0;
        let tw = self.measure_text_w(title, &ctx.fonts.title, inner_w);
        let tl = (cx - tw * 0.5).max(inner_l);
        draw_text(
            ctx.rt,
            ctx.brush,
            title,
            &ctx.fonts.title,
            rect(tl, title_y, (tl + tw + 2.0).min(inner_r), title_y + 24.0),
            th.ink,
        );

        let sub_y = title_y + 30.0;
        draw_text(
            ctx.rt,
            ctx.brush,
            subtitle,
            &ctx.fonts.center_wrap,
            rect(inner_l, sub_y, inner_r, sub_y + 42.0),
            th.ink_soft,
        );

        let btn_gap_x = 12.0;
        let btn_gap_y = 12.0;
        let btn_h = 44.0;
        let btn_w = ((inner_w - btn_gap_x) * 0.5).max(90.0);
        let grid_y = sub_y + 54.0;

        for (idx, &(label, url)) in LIVE_VIDEO_SITES.iter().enumerate() {
            let col = (idx % 2) as f32;
            let row = (idx / 2) as f32;
            let bx = inner_l + col * (btn_w + btn_gap_x);
            let by = grid_y + row * (btn_h + btn_gap_y);
            let br = rrect(bx, by, bx + btn_w, by + btn_h, 11.0);
            let hov = self.is_hovered(&br.rect);

            let (bg, border, border_w, text_col) = if idx == 0 {
                let fill = if hov {
                    brighten(th.accent, 0.08)
                } else {
                    th.accent
                };
                let ring = if hov {
                    brighten(th.accent, 0.20)
                } else {
                    th.rim_inner
                };
                (fill, ring, if hov { 1.3 } else { 0.8 }, th.accent_ink)
            } else {
                let fill = if hov { th.hover } else { th.track };
                let ring = if hov { th.accent } else { th.rim_inner };
                let fg = if hov { th.accent } else { th.ink };
                (fill, ring, if hov { 1.3 } else { 0.9 }, fg)
            };

            fill_rrect(ctx.rt, ctx.brush, br, bg);
            stroke_rrect(ctx.rt, ctx.brush, br, border, border_w);
            draw_text(ctx.rt, ctx.brush, label, &ctx.fonts.btn, br.rect, text_col);
            if let Some(hit_r) = intersect_rect(br.rect, clip) {
                push_hit(hits, hit_r, GalleryAction::OpenExternalUrl(url));
            }
        }

        let div_y = grid_y + btn_h * 2.0 + btn_gap_y + 16.0;
        fill_rect(
            ctx.rt,
            ctx.brush,
            rect(inner_l + 12.0, div_y, inner_r - 12.0, div_y + 1.0),
            th.divider,
        );
        let note_y = div_y + 10.0;
        draw_text(
            ctx.rt,
            ctx.brush,
            footnote,
            &ctx.fonts.center_wrap,
            rect(
                inner_l,
                note_y,
                inner_r,
                (card_t + card_h - 10.0).max(note_y + 22.0),
            ),
            th.ink_muted,
        );
    }

    fn draw_grid_cards(
        &self,
        ctx: &PaintCtx<'_>,
        gp: D2D_RECT_F,
        clip: D2D_RECT_F,
        hits: &mut Vec<HitRegion>,
    ) {
        let th = ctx.th;
        let cw = ctx.layout.card_w;
        let ch = ctx.layout.card_h;
        let pitch = ch + GRID_GAP;

        for (i, item) in ctx.snap.items.iter().enumerate() {
            let row = i / GRID_COLS;
            let col = i % GRID_COLS;
            let y = gp.top + GRID_PAD + row as f32 * pitch - self.scroll_y;
            if y + ch < gp.top || y > gp.bottom {
                continue;
            }
            let x = gp.left + GRID_PAD + col as f32 * (cw + GRID_GAP);
            let cr = rrect(x, y, x + cw, y + ch, 10.0);

            let key = item_key(item.source, &item.id);
            let is_hov_card = self.hovered_card_key.as_deref() == Some(key.as_str());
            let frame_idx = if is_hov_card {
                self.anim_tick as usize
            } else {
                0
            };
            let thumb_brush = self.thumbs.get(&key).and_then(|e| e.brush_at(frame_idx));
            let selected = self.selected_idx == Some(i);
            let checked = self.checked_ids.contains(&key);
            let favorited = ctx.snap.favorites.contains(&key);
            let is_builtin_shader = item.meta.shader_id.is_some();
            let is_installed = is_builtin_shader || ctx.snap.installed.contains(&key);
            let downloading = ctx.snap.downloading_id == Some(item.id.as_str());
            let hov = self.is_hovered(&cr.rect);

            if !draw_brush_cover_in_rrect(ctx.rt, thumb_brush, cr) {
                fill_rrect(ctx.rt, ctx.brush, cr, th.card_empty);
                let icx = x + cw * 0.5;
                let icy = y + ch * 0.44;
                if item.is_video {
                    self.draw_small_play(ctx, icx + 1.0, icy, th.ink_muted);
                } else {
                    stroke_rrect(
                        ctx.rt,
                        ctx.brush,
                        rrect(icx - 10.0, icy - 7.0, icx + 10.0, icy + 7.0, 2.0),
                        th.ink_muted,
                        1.1,
                    );
                }
            }

            // Bottom scrim + 1-line title
            let scrim = rrect(x, y + ch - 30.0, x + cw, y + ch, 10.0);
            unsafe {
                ctx.cb.scrim.SetStartPoint(D2D_POINT_2F {
                    x,
                    y: y + ch - 34.0,
                });
                ctx.cb.scrim.SetEndPoint(D2D_POINT_2F { x, y: y + ch });
                ctx.rt.FillRoundedRectangle(&scrim, &ctx.cb.scrim);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                &item.title,
                &ctx.fonts.card_title,
                rect(x + 8.0, y + ch - 23.0, x + cw - 8.0, y + ch - 4.0),
                rgba(0xFF, 0xFF, 0xFF, 0.96),
            );

            // Top-left type / resolution badge + optional Installed ✓ pill
            let mut badge_right = x + 6.0;
            if item.meta.kind == WorkshopKind::Shader {
                let br = rrect(x + 6.0, y + 6.0, x + 56.0, y + 23.0, 8.5);
                fill_rrect(ctx.rt, ctx.brush, br, rgba(16, 108, 128, 0.86));
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    "SHADER",
                    &ctx.fonts.micro,
                    br.rect,
                    rgb(0xFF, 0xFF, 0xFF),
                );
                badge_right = br.rect.right;
            } else if item.is_video {
                let br = rrect(x + 6.0, y + 6.0, x + 54.0, y + 23.0, 8.5);
                fill_rrect(ctx.rt, ctx.brush, br, rgba(10, 12, 18, 0.72));
                self.draw_small_play(ctx, x + 15.0, y + 14.5, th.accent);
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    "VIDEO",
                    &ctx.fonts.micro,
                    rect(x + 19.0, y + 6.0, x + 52.0, y + 23.0),
                    rgb(0xFF, 0xFF, 0xFF),
                );
                badge_right = br.rect.right;
            } else if item.width > 0 && item.height > 0 {
                let res = compact_res_badge(item.width, item.height);
                let bw = (self.measure_text_w(&res, &ctx.fonts.micro, 80.0) + 12.0).max(34.0);
                let br = rrect(x + 6.0, y + 6.0, x + 6.0 + bw, y + 23.0, 8.5);
                fill_rrect(ctx.rt, ctx.brush, br, rgba(10, 12, 18, 0.64));
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    &res,
                    &ctx.fonts.micro,
                    br.rect,
                    rgba(0xFF, 0xFF, 0xFF, 0.92),
                );
                badge_right = br.rect.right;
            }
            if is_installed && !is_builtin_shader {
                let ir_b = rrect(
                    badge_right + 4.0,
                    y + 6.0,
                    badge_right + 22.0,
                    y + 23.0,
                    8.5,
                );
                fill_rrect(ctx.rt, ctx.brush, ir_b, th.status_ok_soft);
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    "✓",
                    &ctx.fonts.micro,
                    ir_b.rect,
                    th.status_ok,
                );
            }

            if downloading {
                fill_rrect(ctx.rt, ctx.brush, cr, rgba(10, 12, 18, 0.58));
                let pcx = x + cw * 0.5;
                let pcy = y + ch * 0.48;
                fill_circle(ctx.rt, ctx.brush, pcx, pcy, 12.0, th.accent_soft);
                stroke_circle(ctx.rt, ctx.brush, pcx, pcy, 12.0, th.accent, 1.5);
                fill_circle(ctx.rt, ctx.brush, pcx, pcy, 4.0, th.accent);
                let prog_bar = rrect(x + 12.0, y + ch - 30.0, x + cw - 12.0, y + ch - 26.0, 2.0);
                fill_rrect(ctx.rt, ctx.brush, prog_bar, rgba(0xFF, 0xFF, 0xFF, 0.2));
                let pulse = 0.25 + ((self.anim_tick % 6) as f32) * 0.14;
                let prog_fill = rrect(
                    prog_bar.rect.left,
                    prog_bar.rect.top,
                    prog_bar.rect.left
                        + (prog_bar.rect.right - prog_bar.rect.left) * pulse.min(0.95),
                    prog_bar.rect.bottom,
                    2.0,
                );
                fill_rrect(ctx.rt, ctx.brush, prog_fill, th.accent);
            }

            let (bcol, bw) = if downloading || selected {
                (th.accent, 2.2)
            } else if checked {
                (th.accent, 1.6)
            } else if hov {
                (rgba(0xFF, 0xFF, 0xFF, 0.62), 1.3)
            } else {
                (th.rim_outer, 0.85)
            };
            stroke_rrect(ctx.rt, ctx.brush, cr, bcol, bw);

            if let Some(hit_r) = intersect_rect(cr.rect, clip) {
                hits.push(HitRegion {
                    rect: hit_r,
                    action: GalleryAction::SelectItem(i),
                    shader_slider: None,
                    card_key: Some(key.clone()),
                });
            }

            // Top-right ★ Favorite star toggle
            let star_right = if is_builtin_shader {
                x + cw - 5.0
            } else {
                x + cw - 28.0
            };
            let fav_hit = rect(star_right - 22.0, y + 4.0, star_right, y + 26.0);
            let fav_hov = self.is_hovered(&fav_hit);
            let fcx = (fav_hit.left + fav_hit.right) * 0.5;
            let fcy = (fav_hit.top + fav_hit.bottom) * 0.5;
            if favorited || hov || fav_hov {
                let fvis = rrect(fcx - 9.0, fcy - 9.0, fcx + 9.0, fcy + 9.0, 5.5);
                fill_rrect(
                    ctx.rt,
                    ctx.brush,
                    fvis,
                    if fav_hov {
                        rgba(10, 12, 18, 0.78)
                    } else {
                        rgba(10, 12, 18, 0.44)
                    },
                );
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    if favorited { "★" } else { "☆" },
                    &ctx.fonts.micro,
                    fvis.rect,
                    if favorited {
                        th.accent
                    } else {
                        rgba(0xFF, 0xFF, 0xFF, 0.88)
                    },
                );
            }
            if let Some(hit_f) = intersect_rect(fav_hit, clip) {
                hits.push(HitRegion {
                    rect: hit_f,
                    action: GalleryAction::ToggleFavorite(i),
                    shader_slider: None,
                    card_key: Some(key.clone()),
                });
            }

            if !is_builtin_shader {
                // Top-right 24x24 checkbox hit target (pushed after tile hit so it wins clicks)
                let cb_hit = rect(x + cw - 28.0, y + 4.0, x + cw - 4.0, y + 28.0);
                let cb_hov = self.is_hovered(&cb_hit);
                let ccx = (cb_hit.left + cb_hit.right) * 0.5;
                let ccy = (cb_hit.top + cb_hit.bottom) * 0.5;
                let vis = rrect(ccx - 9.0, ccy - 9.0, ccx + 9.0, ccy + 9.0, 5.5);
                if checked {
                    fill_rrect(ctx.rt, ctx.brush, vis, th.accent);
                    self.draw_check_glyph(ctx, ccx, ccy, rgb(0xFF, 0xFF, 0xFF));
                } else {
                    fill_rrect(
                        ctx.rt,
                        ctx.brush,
                        vis,
                        if cb_hov {
                            rgba(10, 12, 18, 0.72)
                        } else if hov {
                            rgba(10, 12, 18, 0.52)
                        } else {
                            rgba(10, 12, 18, 0.30)
                        },
                    );
                    stroke_rrect(
                        ctx.rt,
                        ctx.brush,
                        vis,
                        if cb_hov {
                            th.accent
                        } else if hov {
                            rgba(0xFF, 0xFF, 0xFF, 0.88)
                        } else {
                            rgba(0xFF, 0xFF, 0xFF, 0.45)
                        },
                        1.2,
                    );
                }
                if let Some(hit_cb) = intersect_rect(cb_hit, clip) {
                    hits.push(HitRegion {
                        rect: hit_cb,
                        action: GalleryAction::ToggleCheckItem(i),
                        shader_slider: None,
                        card_key: Some(key),
                    });
                }
            }
        }
    }

    fn draw_preview_panel(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let pp = ctx.layout.preview_panel;
        self.draw_glass_panel(ctx, rrect_of(pp, 14.0));
        push_hit(hits, pp, GalleryAction::None);

        let th = ctx.th;
        let ix = pp.left + 12.0;
        let ir = pp.right - 12.0;
        let iw = ir - ix;
        let img_h = (iw * 9.0 / 16.0).round();
        let img_rr = rrect(ix, pp.top + 12.0, ir, pp.top + 12.0 + img_h, 10.0);

        let selected_item = self.selected_idx.and_then(|i| ctx.snap.items.get(i));
        if let Some(item) = selected_item {
            let key = item_key(item.source, &item.id);
            let thumb = self
                .thumbs
                .get(&key)
                .and_then(|e| e.brush_at(self.anim_tick as usize));
            let is_shader = item.meta.kind == WorkshopKind::Shader;
            let is_builtin_shader = item.meta.shader_id.is_some();
            let favorited = ctx.snap.favorites.contains(&key);
            let installed_local = !is_builtin_shader && ctx.snap.installed.contains(&key);

            if !draw_brush_cover_in_rrect(ctx.rt, thumb, img_rr) {
                fill_rrect(ctx.rt, ctx.brush, img_rr, th.card_empty);
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    if ctx.snap.loading {
                        ctx.s.disc_loading
                    } else {
                        source_label(item.source, ctx.s)
                    },
                    &ctx.fonts.caption,
                    img_rr.rect,
                    th.ink_muted,
                );
            }
            stroke_rrect(ctx.rt, ctx.brush, img_rr, th.rim_outer, 1.0);
            if is_shader {
                let badge = rrect(ix + 8.0, pp.top + 20.0, ix + 60.0, pp.top + 38.0, 9.0);
                fill_rrect(ctx.rt, ctx.brush, badge, rgba(16, 108, 128, 0.88));
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    "SHADER",
                    &ctx.fonts.micro,
                    badge.rect,
                    rgb(0xFF, 0xFF, 0xFF),
                );
            } else if item.is_video {
                let badge = rrect(ix + 8.0, pp.top + 20.0, ix + 58.0, pp.top + 38.0, 9.0);
                fill_rrect(ctx.rt, ctx.brush, badge, rgba(10, 12, 18, 0.72));
                self.draw_small_play(ctx, ix + 17.5, pp.top + 29.0, th.accent);
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    "VIDEO",
                    &ctx.fonts.micro,
                    rect(ix + 21.0, pp.top + 20.0, ix + 56.0, pp.top + 38.0),
                    rgb(0xFF, 0xFF, 0xFF),
                );
            }

            let mut y = img_rr.rect.bottom + 8.0;
            draw_text(
                ctx.rt,
                ctx.brush,
                &item.title,
                &ctx.fonts.preview_title,
                rect(ix, y, ir, y + (if is_shader { 20.0 } else { 34.0 })),
                th.ink,
            );
            y += if is_shader { 22.0 } else { 36.0 };

            let author_txt = if !item.meta.author.is_empty() {
                format!("by {}", item.meta.author)
            } else {
                source_label(item.source, ctx.s).to_string()
            };
            draw_text(
                ctx.rt,
                ctx.brush,
                &author_txt,
                &ctx.fonts.body,
                rect(ix, y, ir, y + 14.0),
                th.ink_muted,
            );
            y += 17.0;

            let src_txt = source_label(item.source, ctx.s);
            let sw = (self.measure_text_w(src_txt, &ctx.fonts.micro, 120.0) + 14.0).max(44.0);
            let src_rr = rrect(ix, y, ix + sw, y + 18.0, 9.0);
            fill_rrect(ctx.rt, ctx.brush, src_rr, th.accent_soft);
            draw_text(
                ctx.rt,
                ctx.brush,
                src_txt,
                &ctx.fonts.micro,
                src_rr.rect,
                th.accent,
            );

            let mut chip_x = ix + sw + 6.0;
            if item.meta.category != WorkshopCategory::All {
                let ct = category_label(item.meta.category, ctx.s);
                let cw = (self.measure_text_w(ct, &ctx.fonts.micro, 90.0) + 12.0).max(40.0);
                let c_rr = rrect(chip_x, y, (chip_x + cw).min(ir), y + 18.0, 9.0);
                fill_rrect(ctx.rt, ctx.brush, c_rr, th.track);
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    ct,
                    &ctx.fonts.micro,
                    c_rr.rect,
                    th.ink_soft,
                );
                chip_x = c_rr.rect.right + 6.0;
            }
            if is_builtin_shader || installed_local {
                let inst_w = (self.measure_text_w(ctx.s.ws_installed, &ctx.fonts.micro, 72.0)
                    + 12.0)
                    .max(40.0);
                if chip_x + inst_w <= ir {
                    let i_rr = rrect(chip_x, y, chip_x + inst_w, y + 18.0, 9.0);
                    fill_rrect(ctx.rt, ctx.brush, i_rr, th.status_ok_soft);
                    draw_text(
                        ctx.rt,
                        ctx.brush,
                        ctx.s.ws_installed,
                        &ctx.fonts.micro,
                        i_rr.rect,
                        th.status_ok,
                    );
                }
            }
            y += 21.0;

            let meta_line = if is_shader {
                let sz = format_size_compact(item.meta.size_bytes);
                if sz.is_empty() {
                    "HLSL · 60 FPS".to_string()
                } else {
                    format!("HLSL · 60 FPS · {sz}")
                }
            } else {
                let res = if item.width > 0 && item.height > 0 {
                    format!("{} × {}", item.width, item.height)
                } else {
                    media_type_label(item.is_video, ctx.snap.lang).to_string()
                };
                let sz = format_size_compact(item.meta.size_bytes);
                if sz.is_empty() {
                    res
                } else {
                    format!("{res} · {sz}")
                }
            };
            draw_text(
                ctx.rt,
                ctx.brush,
                &meta_line,
                &ctx.fonts.body,
                rect(ix, y, ir, y + 15.0),
                th.ink_muted,
            );
            y += 18.0;

            // Live interactive Shader sliders (shown for Shader items)
            if is_shader {
                fill_rect(ctx.rt, ctx.brush, rect(ix, y, ir, y + 1.0), th.divider);
                y += 6.0;
                let sp = ctx.snap.shader_params;
                let speed_frac = ((sp.speed - 0.25) / (2.5 - 0.25)).clamp(0.0, 1.0);
                let int_frac = ((sp.intensity - 0.4) / (1.8 - 0.4)).clamp(0.0, 1.0);
                let hue_frac = (sp.hue_deg / 360.0).clamp(0.0, 1.0);

                for (kind, label, val_txt, frac) in [
                    (
                        ShaderSliderKind::Speed,
                        ctx.s.ws_shader_speed,
                        format!("{:.2}×", sp.speed),
                        speed_frac,
                    ),
                    (
                        ShaderSliderKind::Intensity,
                        ctx.s.ws_shader_intensity,
                        format!("{:.2}", sp.intensity),
                        int_frac,
                    ),
                    (
                        ShaderSliderKind::Hue,
                        ctx.s.ws_shader_hue,
                        format!("{:.0}°", sp.hue_deg),
                        hue_frac,
                    ),
                ] {
                    draw_text(
                        ctx.rt,
                        ctx.brush,
                        label,
                        &ctx.fonts.card_title,
                        rect(ix, y, ix + 96.0, y + 13.0),
                        th.ink_soft,
                    );
                    draw_text(
                        ctx.rt,
                        ctx.brush,
                        &val_txt,
                        &ctx.fonts.micro,
                        rect(ir - 54.0, y, ir, y + 13.0),
                        th.accent,
                    );
                    y += 13.0;
                    let tr = rect(ix, y, ir, y + 10.0);
                    let bar_r = rrect(ix, y + 3.0, ir, y + 7.0, 2.0);
                    fill_rrect(ctx.rt, ctx.brush, bar_r, th.track);
                    let fill_x = ix + (ir - ix) * frac;
                    fill_rrect(
                        ctx.rt,
                        ctx.brush,
                        rrect(ix, y + 3.0, fill_x.max(ix + 2.0), y + 7.0, 2.0),
                        th.accent,
                    );
                    fill_circle(ctx.rt, ctx.brush, fill_x, y + 5.0, 4.5, th.pill_active);
                    stroke_circle(ctx.rt, ctx.brush, fill_x, y + 5.0, 4.5, th.accent, 1.3);
                    hits.push(HitRegion {
                        rect: tr,
                        action: GalleryAction::None,
                        shader_slider: Some(kind),
                        card_key: None,
                    });
                    y += 13.0;
                }

                let m_btn = rrect(ix, y + 1.0, ir, y + 21.0, 7.5);
                fill_rrect(
                    ctx.rt,
                    ctx.brush,
                    m_btn,
                    if sp.mouse_reactive {
                        th.accent_soft
                    } else {
                        th.track
                    },
                );
                if sp.mouse_reactive {
                    stroke_rrect(ctx.rt, ctx.brush, m_btn, th.accent, 0.9);
                }
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    ctx.s.ws_shader_mouse,
                    &ctx.fonts.micro,
                    m_btn.rect,
                    if sp.mouse_reactive {
                        th.accent
                    } else {
                        th.ink_soft
                    },
                );
                let toggled = ShaderParams {
                    mouse_reactive: !sp.mouse_reactive,
                    ..sp
                };
                push_hit(
                    hits,
                    m_btn.rect,
                    GalleryAction::SetShaderParams {
                        params: toggled,
                        commit: true,
                    },
                );
                y += 26.0;
            }

            fill_rect(ctx.rt, ctx.brush, rect(ix, y, ir, y + 1.0), th.divider);
            y += 7.0;

            let b1 = rrect(ix, y, ir, y + 29.0, 9.0);
            let b1_hov = self.is_hovered(&b1.rect);
            fill_rrect(
                ctx.rt,
                ctx.brush,
                b1,
                if b1_hov {
                    brighten(th.accent, 0.08)
                } else {
                    th.accent
                },
            );
            draw_text(
                ctx.rt,
                ctx.brush,
                if is_builtin_shader || installed_local {
                    ctx.s.ws_apply_now
                } else {
                    ctx.s.gal_set_wall
                },
                &ctx.fonts.btn,
                b1.rect,
                th.accent_ink,
            );
            push_hit(hits, b1.rect, GalleryAction::SetWallpaperSelected);
            y += 35.0;

            // Secondary row: Favorite ★ + Save/Uninstall
            let half = (iw - 6.0) * 0.5;
            let fav_btn = rrect(ix, y, ix + half, y + 26.0, 8.0);
            fill_rrect(
                ctx.rt,
                ctx.brush,
                fav_btn,
                if favorited {
                    th.accent_soft
                } else if self.is_hovered(&fav_btn.rect) {
                    th.hover
                } else {
                    th.track
                },
            );
            if favorited {
                stroke_rrect(ctx.rt, ctx.brush, fav_btn, th.accent, 0.9);
            }
            draw_text(
                ctx.rt,
                ctx.brush,
                if favorited {
                    ctx.s.ws_favorited
                } else {
                    ctx.s.ws_favorite
                },
                &ctx.fonts.caption,
                fav_btn.rect,
                if favorited { th.accent } else { th.ink_soft },
            );
            if let Some(sel_i) = self.selected_idx {
                push_hit(hits, fav_btn.rect, GalleryAction::ToggleFavorite(sel_i));
            }

            let act2 = rrect(ix + half + 6.0, y, ir, y + 26.0, 8.0);
            let act2_hov = self.is_hovered(&act2.rect);
            fill_rrect(
                ctx.rt,
                ctx.brush,
                act2,
                if act2_hov { th.hover } else { th.track },
            );
            stroke_rrect(ctx.rt, ctx.brush, act2, th.divider, 0.85);
            if installed_local {
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    ctx.s.ws_uninstall,
                    &ctx.fonts.caption,
                    act2.rect,
                    th.danger,
                );
                push_hit(hits, act2.rect, GalleryAction::UninstallSelected);
            } else {
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    if is_builtin_shader {
                        ctx.s.gal_open_dir
                    } else {
                        ctx.s.gal_save_lib
                    },
                    &ctx.fonts.caption,
                    act2.rect,
                    th.ink_soft,
                );
                push_hit(
                    hits,
                    act2.rect,
                    if is_builtin_shader {
                        GalleryAction::OpenDownloadsDir
                    } else {
                        GalleryAction::SaveSelectedToLib
                    },
                );
            }
            y += 34.0;

            let bottom_cap = pp.bottom - 58.0;
            if !is_builtin_shader && y + 26.0 <= bottom_cap {
                let b3 = rrect(ix, y, ir, y + 26.0, 8.0);
                if self.is_hovered(&b3.rect) {
                    fill_rrect(ctx.rt, ctx.brush, b3, th.hover);
                }
                stroke_rrect(ctx.rt, ctx.brush, b3, th.divider, 0.8);
                draw_text(
                    ctx.rt,
                    ctx.brush,
                    ctx.s.gal_open_dir,
                    &ctx.fonts.caption,
                    b3.rect,
                    th.ink_soft,
                );
                push_hit(hits, b3.rect, GalleryAction::OpenDownloadsDir);
            }
        } else {
            fill_rrect(ctx.rt, ctx.brush, img_rr, th.card_empty);
            stroke_rrect(ctx.rt, ctx.brush, img_rr, th.divider, 0.8);
            draw_text(
                ctx.rt,
                ctx.brush,
                ctx.s.gal_preview_hint,
                &ctx.fonts.body_wrap,
                rect(
                    ix + 12.0,
                    img_rr.rect.top + 38.0,
                    ir - 12.0,
                    img_rr.rect.bottom - 12.0,
                ),
                th.ink_muted,
            );
            let b3 = rrect(
                ix,
                img_rr.rect.bottom + 18.0,
                ir,
                img_rr.rect.bottom + 48.0,
                9.0,
            );
            if self.is_hovered(&b3.rect) {
                fill_rrect(ctx.rt, ctx.brush, b3, th.hover);
            }
            stroke_rrect(ctx.rt, ctx.brush, b3, th.divider, 0.9);
            draw_text(
                ctx.rt,
                ctx.brush,
                ctx.s.gal_open_dir,
                &ctx.fonts.caption,
                b3.rect,
                th.ink_soft,
            );
            push_hit(hits, b3.rect, GalleryAction::OpenDownloadsDir);
        }

        let box_rr = rrect(ix, pp.bottom - 50.0, ir, pp.bottom - 10.0, 9.0);
        self.draw_status_box(ctx, box_rr);
    }

    fn draw_status_box(&self, ctx: &PaintCtx<'_>, rr: D2D1_ROUNDED_RECT) {
        let th = ctx.th;
        let snap = ctx.snap;

        let (bg, border, text_col, msg_owned): (D2D1_COLOR_F, D2D1_COLOR_F, D2D1_COLOR_F, String) =
            if let Some(err) = snap.error {
                (
                    th.danger_soft,
                    th.danger,
                    th.danger,
                    discover_error_text(err, ctx.s).to_string(),
                )
            } else if snap.batch_total > 0 {
                let txt = if let Some(st) = snap.status_msg {
                    format!("{}/{} · {}", snap.batch_done, snap.batch_total, st)
                } else {
                    format!(
                        "{} {}/{}",
                        ctx.s.disc_downloading, snap.batch_done, snap.batch_total
                    )
                };
                (th.accent_soft, th.accent, th.ink, txt)
            } else if let Some(st) = snap.status_msg {
                (th.status_ok_soft, th.status_ok, th.ink, st.to_string())
            } else if snap.downloading_id.is_some() {
                (
                    th.accent_soft,
                    th.accent,
                    th.accent,
                    ctx.s.disc_downloading.to_string(),
                )
            } else {
                let has_selected = self.selected_idx().is_some_and(|i| i < snap.items.len());
                (
                    th.track,
                    th.divider,
                    th.ink_muted,
                    idle_status_hint(has_selected, snap.lang, ctx.s).to_string(),
                )
            };

        fill_rrect(ctx.rt, ctx.brush, rr, bg);
        stroke_rrect(ctx.rt, ctx.brush, rr, border, 0.9);
        let top_pad = if snap.batch_total > 0 { 6.0 } else { 9.0 };
        let bot_pad = if snap.batch_total > 0 { 16.0 } else { 8.0 };
        draw_text(
            ctx.rt,
            ctx.brush,
            &msg_owned,
            &ctx.fonts.body_wrap,
            rect(
                rr.rect.left + 10.0,
                rr.rect.top + top_pad,
                rr.rect.right - 10.0,
                rr.rect.bottom - bot_pad,
            ),
            text_col,
        );
        if snap.batch_total > 0 {
            let frac = (snap.batch_done as f32 / snap.batch_total as f32).clamp(0.0, 1.0);
            let bar_l = rr.rect.left + 10.0;
            let bar_r = rr.rect.right - 10.0;
            let bar_y = rr.rect.bottom - 10.0;
            fill_rrect(
                ctx.rt,
                ctx.brush,
                rrect(bar_l, bar_y, bar_r, bar_y + 4.0, 2.0),
                th.track,
            );
            fill_rrect(
                ctx.rt,
                ctx.brush,
                rrect(
                    bar_l,
                    bar_y,
                    bar_l + (bar_r - bar_l) * frac,
                    bar_y + 4.0,
                    2.0,
                ),
                th.accent,
            );
        }
    }

    fn draw_bottom_bar(&self, ctx: &PaintCtx<'_>, hits: &mut Vec<HitRegion>) {
        let bar = ctx.layout.bottom_bar;
        self.draw_glass_panel(ctx, rrect_of(bar, 14.0));
        push_hit(hits, bar, GalleryAction::None);

        let cy = (bar.top + bar.bottom) * 0.5;
        let th = ctx.th;
        let s = ctx.s;
        let sel_count = self.checked_indices_cache.len();

        let mut lx = bar.left + 10.0;
        let has_items = !ctx.snap.items.is_empty();
        let sa_w =
            (self.measure_text_w(s.gal_select_all, &ctx.fonts.caption, 120.0) + 22.0).max(74.0);
        let sa = rrect(lx, cy - 14.0, lx + sa_w, cy + 14.0, 10.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            sa,
            if has_items && self.is_hovered(&sa.rect) {
                th.hover
            } else {
                th.track
            },
        );
        draw_text(
            ctx.rt,
            ctx.brush,
            s.gal_select_all,
            &ctx.fonts.caption,
            sa.rect,
            if has_items { th.ink } else { th.ink_muted },
        );
        if has_items {
            push_hit(hits, sa.rect, GalleryAction::SelectAll);
        }
        lx = sa.rect.right + 8.0;

        let cl_w =
            (self.measure_text_w(s.gal_clear_sel, &ctx.fonts.caption, 120.0) + 22.0).max(66.0);
        let cl = rrect(lx, cy - 14.0, lx + cl_w, cy + 14.0, 10.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            cl,
            if sel_count > 0 && self.is_hovered(&cl.rect) {
                th.hover
            } else {
                th.track
            },
        );
        draw_text(
            ctx.rt,
            ctx.brush,
            s.gal_clear_sel,
            &ctx.fonts.caption,
            cl.rect,
            if sel_count > 0 { th.ink } else { th.ink_muted },
        );
        if sel_count > 0 {
            push_hit(hits, cl.rect, GalleryAction::ClearSelection);
        }
        lx = cl.rect.right + 8.0;

        let dl_txt = format!("{} ({})", s.gal_dl_selected, sel_count);
        let dl_w = (self.measure_text_w(&dl_txt, &ctx.fonts.btn, 180.0) + 26.0).max(112.0);
        let dl_rr = rrect(lx, cy - 15.0, lx + dl_w, cy + 15.0, 10.0);
        let dl_hov = sel_count > 0 && self.is_hovered(&dl_rr.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            dl_rr,
            if sel_count > 0 {
                if dl_hov {
                    brighten(th.accent, 0.08)
                } else {
                    th.accent
                }
            } else {
                th.track
            },
        );
        draw_text(
            ctx.rt,
            ctx.brush,
            &dl_txt,
            &ctx.fonts.btn,
            dl_rr.rect,
            if sel_count > 0 {
                th.accent_ink
            } else {
                th.ink_muted
            },
        );
        if sel_count > 0 {
            push_hit(hits, dl_rr.rect, GalleryAction::DownloadSelected);
        }

        // Right: Refresh button
        let ref_txt = refresh_label(ctx.snap.lang);
        let ref_w = (self.measure_text_w(ref_txt, &ctx.fonts.caption, 110.0) + 38.0).max(86.0);
        let ref_rr = rrect(
            bar.right - 10.0 - ref_w,
            cy - 14.0,
            bar.right - 10.0,
            cy + 14.0,
            10.0,
        );
        let ref_hov = self.is_hovered(&ref_rr.rect);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            ref_rr,
            if ctx.snap.loading {
                th.accent_soft
            } else if ref_hov {
                th.hover
            } else {
                th.track
            },
        );
        if ctx.snap.loading {
            stroke_rrect(ctx.rt, ctx.brush, ref_rr, th.accent, 1.0);
        }
        let icon_col = if ctx.snap.loading || ref_hov {
            th.accent
        } else {
            th.ink_soft
        };
        self.draw_refresh_icon(ctx, ref_rr.rect.left + 15.0, cy, icon_col);
        draw_text(
            ctx.rt,
            ctx.brush,
            ref_txt,
            &ctx.fonts.caption,
            rect(
                ref_rr.rect.left + 24.0,
                ref_rr.rect.top,
                ref_rr.rect.right - 6.0,
                ref_rr.rect.bottom,
            ),
            if ctx.snap.loading { th.accent } else { th.ink },
        );
        push_hit(hits, ref_rr.rect, GalleryAction::Refresh);

        // Center: < page > + Load more
        let lm_w =
            (self.measure_text_w(s.gal_load_more, &ctx.fonts.caption, 130.0) + 24.0).max(88.0);
        let cluster_w = 28.0 + 36.0 + 28.0 + 10.0 + lm_w;
        let center_space_l = dl_rr.rect.right + 16.0;
        let center_space_r = ref_rr.rect.left - 16.0;
        let cx0 = ((bar.left + bar.right - cluster_w) * 0.5).clamp(
            center_space_l,
            (center_space_r - cluster_w).max(center_space_l),
        );

        let prev_ok = ctx.snap.page > 1 && !ctx.snap.loading;
        let prev = rrect(cx0, cy - 14.0, cx0 + 28.0, cy + 14.0, 14.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            prev,
            if prev_ok && self.is_hovered(&prev.rect) {
                th.hover
            } else {
                th.track
            },
        );
        self.draw_chevron_glyph(
            ctx,
            cx0 + 14.0,
            cy,
            true,
            if prev_ok { th.ink } else { th.ink_muted },
        );
        if prev_ok {
            push_hit(hits, prev.rect, GalleryAction::Page(-1));
        }

        let mut pbuf = [0u8; 16];
        let ptxt = format_u32_stack(ctx.snap.page.max(1), &mut pbuf);
        draw_text(
            ctx.rt,
            ctx.brush,
            ptxt,
            &ctx.fonts.caption,
            rect(cx0 + 28.0, cy - 14.0, cx0 + 64.0, cy + 14.0),
            th.ink,
        );

        let next_ok = ctx.snap.has_more && !ctx.snap.loading;
        let next = rrect(cx0 + 64.0, cy - 14.0, cx0 + 92.0, cy + 14.0, 14.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            next,
            if next_ok && self.is_hovered(&next.rect) {
                th.hover
            } else {
                th.track
            },
        );
        self.draw_chevron_glyph(
            ctx,
            cx0 + 78.0,
            cy,
            false,
            if next_ok { th.ink } else { th.ink_muted },
        );
        if next_ok {
            push_hit(hits, next.rect, GalleryAction::Page(1));
        }

        let lm = rrect(cx0 + 102.0, cy - 14.0, cx0 + 102.0 + lm_w, cy + 14.0, 10.0);
        fill_rrect(
            ctx.rt,
            ctx.brush,
            lm,
            if next_ok && self.is_hovered(&lm.rect) {
                th.accent_soft
            } else {
                th.track
            },
        );
        if next_ok {
            stroke_rrect(ctx.rt, ctx.brush, lm, th.accent, 0.9);
        }
        draw_text(
            ctx.rt,
            ctx.brush,
            s.gal_load_more,
            &ctx.fonts.caption,
            lm.rect,
            if next_ok { th.accent } else { th.ink_muted },
        );
        if next_ok {
            push_hit(hits, lm.rect, GalleryAction::LoadMore);
        }
    }

    // ─── Vector Glyphs ───
    fn draw_sun_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        stroke_circle(ctx.rt, ctx.brush, cx, cy, 3.0, col, 1.35);
        let Some(stroke) = &self.stroke_round else {
            return;
        };
        unsafe {
            ctx.brush.SetColor(&col);
            for a in 0..8 {
                let rad = a as f32 * std::f32::consts::FRAC_PI_4;
                ctx.rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + rad.cos() * 4.8,
                        y: cy + rad.sin() * 4.8,
                    },
                    D2D_POINT_2F {
                        x: cx + rad.cos() * 6.4,
                        y: cy + rad.sin() * 6.4,
                    },
                    ctx.brush,
                    1.3,
                    stroke,
                );
            }
        }
    }

    fn draw_moon_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        let (Some(geo), Some(stroke)) = (&self.moon_geo, &self.stroke_round) else {
            stroke_circle(ctx.rt, ctx.brush, cx, cy, 4.6, col, 1.35);
            return;
        };
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.SetTransform(&Matrix3x2::translation(cx, cy));
            ctx.rt.DrawGeometry(geo, ctx.brush, 1.35, stroke);
            ctx.rt.SetTransform(&Matrix3x2::identity());
        }
    }

    fn draw_refresh_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        let (Some(geo), Some(stroke)) = (&self.refresh_geo, &self.stroke_round) else {
            stroke_circle(ctx.rt, ctx.brush, cx, cy, 4.6, col, 1.35);
            return;
        };
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.SetTransform(&Matrix3x2::translation(cx, cy));
            ctx.rt.DrawGeometry(geo, ctx.brush, 1.35, stroke);
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: 1.6, y: -3.0 },
                D2D_POINT_2F { x: 4.5, y: -2.3 },
                ctx.brush,
                1.35,
                stroke,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: 4.5, y: -2.3 },
                D2D_POINT_2F { x: 4.1, y: -5.3 },
                ctx.brush,
                1.35,
                stroke,
            );
            ctx.rt.SetTransform(&Matrix3x2::identity());
        }
    }

    fn draw_magnifier_icon(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        stroke_circle(ctx.rt, ctx.brush, cx - 1.2, cy - 1.2, 4.0, col, 1.35);
        let Some(stroke) = &self.stroke_round else {
            return;
        };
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
                1.4,
                stroke,
            );
        }
    }

    fn draw_minus_glyph(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        let Some(stroke) = &self.stroke_round else {
            return;
        };
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: cx - 4.4, y: cy },
                D2D_POINT_2F { x: cx + 4.4, y: cy },
                ctx.brush,
                1.5,
                stroke,
            );
        }
    }

    fn draw_x_glyph(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F, half: f32) {
        let Some(stroke) = &self.stroke_round else {
            return;
        };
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
                stroke,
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
                stroke,
            );
        }
    }

    fn draw_check_glyph(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        let Some(stroke) = &self.stroke_round else {
            return;
        };
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 3.6,
                    y: cy + 0.2,
                },
                D2D_POINT_2F {
                    x: cx - 1.0,
                    y: cy + 2.8,
                },
                ctx.brush,
                1.85,
                stroke,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - 1.0,
                    y: cy + 2.8,
                },
                D2D_POINT_2F {
                    x: cx + 3.8,
                    y: cy - 2.6,
                },
                ctx.brush,
                1.85,
                stroke,
            );
        }
    }

    fn draw_small_play(&self, ctx: &PaintCtx<'_>, cx: f32, cy: f32, col: D2D1_COLOR_F) {
        self.draw_play_glyph(ctx, cx, cy, 2.6, col);
    }

    fn draw_play_glyph(
        &self,
        ctx: &PaintCtx<'_>,
        cx: f32,
        cy: f32,
        half_h: f32,
        col: D2D1_COLOR_F,
    ) {
        let Some(stroke) = &self.stroke_round else {
            return;
        };
        let x0 = cx - half_h * 0.77;
        let x1 = cx + half_h * 0.96;
        let stroke_w = (half_h * 0.30).clamp(1.4, 2.0);
        unsafe {
            ctx.brush.SetColor(&col);
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: x0,
                    y: cy - half_h,
                },
                D2D_POINT_2F { x: x1, y: cy },
                ctx.brush,
                stroke_w,
                stroke,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: x1, y: cy },
                D2D_POINT_2F {
                    x: x0,
                    y: cy + half_h,
                },
                ctx.brush,
                stroke_w,
                stroke,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F {
                    x: x0,
                    y: cy + half_h,
                },
                D2D_POINT_2F {
                    x: x0,
                    y: cy - half_h,
                },
                ctx.brush,
                stroke_w,
                stroke,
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
        let Some(stroke) = &self.stroke_round else {
            return;
        };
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
                stroke,
            );
            ctx.rt.DrawLine(
                D2D_POINT_2F { x: tip, y: cy },
                D2D_POINT_2F {
                    x: tail,
                    y: cy + 4.0,
                },
                ctx.brush,
                1.5,
                stroke,
            );
        }
    }
}

fn build_moon_geo(d2d: &ID2D1Factory) -> Option<ID2D1PathGeometry> {
    let geo = unsafe { d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { geo.Open().ok()? };
    unsafe {
        sink.BeginFigure(D2D_POINT_2F { x: 1.4, y: -5.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: D2D_POINT_2F { x: 5.0, y: 2.3 },
            size: D2D_SIZE_F {
                width: 5.2,
                height: 5.2,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_LARGE,
        });
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: D2D_POINT_2F { x: 1.4, y: -5.0 },
            size: D2D_SIZE_F {
                width: 4.3,
                height: 4.3,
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
        sink.BeginFigure(D2D_POINT_2F { x: 4.1, y: -2.6 }, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: D2D_POINT_2F { x: 3.4, y: 3.6 },
            size: D2D_SIZE_F {
                width: 4.9,
                height: 4.9,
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

pub fn item_key(source: DiscoverSource, id: &str) -> String {
    format!("{}:{}", source.as_str(), id)
}

fn category_label(cat: WorkshopCategory, s: &Strings) -> &'static str {
    match cat {
        WorkshopCategory::All => s.ws_cat_all,
        WorkshopCategory::Anime => s.ws_cat_anime,
        WorkshopCategory::Cyberpunk => s.ws_cat_cyber,
        WorkshopCategory::Space => s.ws_cat_space,
        WorkshopCategory::Nature => s.ws_cat_nature,
        WorkshopCategory::Lofi => s.ws_cat_lofi,
        WorkshopCategory::Minimal => s.ws_cat_minimal,
        WorkshopCategory::Abstract => s.ws_cat_abstract,
    }
}

fn key_matches(key: &str, source: DiscoverSource, id: &str) -> bool {
    let prefix = source.as_str();
    key.strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix(':'))
        .is_some_and(|rest| rest == id)
}

fn source_label(src: DiscoverSource, s: &Strings) -> &'static str {
    match src {
        DiscoverSource::All => s.ws_tab_featured,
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

fn refresh_label(lang: Lang) -> &'static str {
    match lang {
        Lang::Vi => "Làm mới",
        Lang::En => "Refresh",
    }
}

fn media_type_label(is_video: bool, lang: Lang) -> &'static str {
    match (is_video, lang) {
        (true, _) => "Video",
        (false, Lang::Vi) => "Ảnh",
        (false, Lang::En) => "Image",
    }
}

fn idle_status_hint(has_selected: bool, lang: Lang, s: &Strings) -> &'static str {
    if has_selected {
        match lang {
            Lang::Vi => "Nhấp đúp để áp ngay",
            Lang::En => "Double-click to apply",
        }
    } else {
        s.gal_preview_hint
    }
}

fn video_hub_copy(lang: Lang) -> (&'static str, &'static str, &'static str) {
    match lang {
        Lang::Vi => (
            "Kho Video Anime & Nền Động",
            "MoeWalls chặn API tự động (Cloudflare). Bấm mở web bên dưới để chọn & tải MP4 đẹp, rồi kéo thả thẳng vào cửa sổ LitePaper:",
            "Mẹo: thêm pixabay_key=... vào config.ini để tìm video trực tiếp trong app.",
        ),
        Lang::En => (
            "Anime & Live Video Wallpapers",
            "MoeWalls has no public API (Cloudflare). Open a site below to download an MP4, then drag & drop it into LitePaper:",
            "Tip: add pixabay_key=... to config.ini to search videos in-app.",
        ),
    }
}

fn quick_search_tags(
    source: DiscoverSource,
    lang: Lang,
) -> &'static [(&'static str, &'static str); 5] {
    if source == DiscoverSource::Video {
        return match lang {
            Lang::Vi => &[
                ("Cực quang", "aurora"),
                ("Timelapse", "timelapse"),
                ("Đại dương", "ocean"),
                ("Vũ trụ", "galaxy"),
                ("VJ Loop", "vj loop"),
            ],
            Lang::En => &[
                ("Aurora", "aurora"),
                ("Timelapse", "timelapse"),
                ("Ocean", "ocean"),
                ("Galaxy", "galaxy"),
                ("VJ Loop", "vj loop"),
            ],
        };
    }
    match lang {
        Lang::Vi => &[
            ("Thiên nhiên", "nature"),
            ("Vũ trụ", "space"),
            ("Thành phố", "city"),
            ("Tối giản", "minimal"),
            ("Anime", "anime"),
        ],
        Lang::En => &[
            ("Nature", "nature"),
            ("Space", "space"),
            ("City", "city"),
            ("Minimal", "minimal"),
            ("Anime", "anime"),
        ],
    }
}

fn compact_res_badge(w: u32, h: u32) -> String {
    if w >= 3800 && h >= 2100 {
        "4K".to_string()
    } else if w >= 2500 && h >= 1400 {
        "2K".to_string()
    } else if w >= 1900 && h >= 1060 {
        "FHD".to_string()
    } else {
        format!("{}×{}", w, h)
    }
}

fn create_bgra_bitmap(
    rt: &ID2D1HwndRenderTarget,
    pixels: &[u8],
    w: u32,
    h: u32,
) -> Option<ID2D1Bitmap> {
    let needed = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if w == 0 || h == 0 || pixels.len() < needed {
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

fn create_bitmap_brush(rt: &ID2D1HwndRenderTarget, bmp: &ID2D1Bitmap) -> Option<ID2D1BitmapBrush> {
    let props = D2D1_BITMAP_BRUSH_PROPERTIES {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        ..Default::default()
    };
    unsafe { rt.CreateBitmapBrush(bmp, Some(&props), None).ok() }
}

fn draw_brush_cover_in_rrect(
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
    let bw = bsize.width.max(1.0);
    let bh = bsize.height.max(1.0);
    let rw = (rr.rect.right - rr.rect.left).max(1.0);
    let rh = (rr.rect.bottom - rr.rect.top).max(1.0);
    let scale = (rw / bw).max(rh / bh);
    let ox = rr.rect.left + (rw - bw * scale) * 0.5;
    let oy = rr.rect.top + (rh - bh * scale) * 0.5;
    let xform = Matrix3x2 {
        M11: scale,
        M12: 0.0,
        M21: 0.0,
        M22: scale,
        M31: ox,
        M32: oy,
    };
    unsafe {
        bb.SetTransform(&xform);
        rt.FillRoundedRectangle(&rr, bb);
    }
    true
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
    if ch < ' ' || ch == '\x7f' || query.chars().count() >= MAX_QUERY_CHARS {
        return false;
    }
    query.push(ch);
    true
}

fn tail_slice_to_fit(query: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> &str {
    if measure(query) <= max_w {
        return query;
    }
    let starts: Vec<usize> = query.char_indices().map(|(i, _)| i).collect();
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
    starts.get(lo).map_or("", |&i| &query[i..])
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

fn brighten(c: D2D1_COLOR_F, amt: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (c.r + amt).clamp(0.0, 1.0),
        g: (c.g + amt).clamp(0.0, 1.0),
        b: (c.b + amt).clamp(0.0, 1.0),
        a: c.a,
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

const fn rrect_of(r: D2D_RECT_F, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: rad,
        radiusY: rad,
    }
}

fn contains(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn intersect_rect(a: D2D_RECT_F, b: D2D_RECT_F) -> Option<D2D_RECT_F> {
    let l = a.left.max(b.left);
    let t = a.top.max(b.top);
    let r = a.right.min(b.right);
    let bo = a.bottom.min(b.bottom);
    if r > l && bo > t {
        Some(rect(l, t, r, bo))
    } else {
        None
    }
}

fn push_hit(hits: &mut Vec<HitRegion>, rect: D2D_RECT_F, action: GalleryAction) {
    hits.push(HitRegion {
        rect,
        action,
        shader_slider: None,
        card_key: None,
    });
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

fn draw_caret(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    x: f32,
    cy: f32,
    col: D2D1_COLOR_F,
) {
    unsafe {
        brush.SetColor(&col);
        rt.DrawLine(
            D2D_POINT_2F { x, y: cy - 7.5 },
            D2D_POINT_2F { x, y: cy + 7.5 },
            brush,
            1.5,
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

    fn mk_item(id: &str, source: DiscoverSource) -> DiscoverItem {
        DiscoverItem {
            id: id.to_string(),
            source,
            title: format!("Item {id}"),
            thumb_url: format!("https://th.wallhaven.cc/{id}.jpg"),
            download_url: format!("https://w.wallhaven.cc/{id}.jpg"),
            manifest_url: None,
            is_video: false,
            width: 3840,
            height: 2160,
            meta: crate::discover::WorkshopMeta::default(),
        }
    }

    #[test]
    fn on_char_is_focus_gated_and_handles_backspace() {
        let mut ui = GalleryUi::new(HWND::default());
        assert!(!ui.is_search_focused());
        assert!(!ui.on_char(b'a' as u16));
        assert!(!ui.on_search_backspace());
        assert_eq!(ui.query(), "");

        ui.set_search_focused(true);
        assert!(ui.on_char(b'a' as u16));
        assert!(ui.on_char(b'b' as u16));
        assert_eq!(ui.query(), "ab");
        assert!(ui.on_search_backspace());
        assert_eq!(ui.query(), "a");

        ui.set_search_focused(false);
        assert!(!ui.on_char(b'z' as u16));
        assert_eq!(ui.query(), "a");
    }

    #[test]
    fn on_char_supports_vietnamese_surrogates_and_filters_controls() {
        let mut ui = GalleryUi::new(HWND::default());
        ui.set_search_focused(true);

        for u in "biển đêm ".encode_utf16() {
            assert!(ui.on_char(u));
        }
        assert_eq!(ui.query(), "biển đêm ");

        assert!(!ui.on_char(0x0008));
        assert!(!ui.on_char(0x000D));
        assert!(!ui.on_char(0x007F));
        assert!(!ui.on_char(0xDF0A));

        let mut pair = [0u16; 2];
        '🌌'.encode_utf16(&mut pair);
        assert!(!ui.on_char(pair[0]));
        assert!(ui.on_char(pair[1]));
        assert_eq!(ui.query(), "biển đêm 🌌");

        assert!(!ui.on_char(0xD83C));
        assert!(ui.on_char(b'!' as u16));
        assert_eq!(ui.query(), "biển đêm 🌌!");
        assert_eq!(ui.pending_surrogate, None);
    }

    #[test]
    fn on_char_caps_query_at_128_chars() {
        let mut ui = GalleryUi::new(HWND::default());
        ui.set_search_focused(true);
        for _ in 0..128 {
            assert!(ui.on_char('ế' as u16));
        }
        assert_eq!(ui.query().chars().count(), 128);
        assert!(!ui.on_char(b'x' as u16));
        assert_eq!(ui.query().chars().count(), 128);
    }

    #[test]
    fn scroll_clamps_to_zero_and_max_scroll() {
        let mut ui = GalleryUi::new(HWND::default());
        let layout = compute_layout(GALLERY_LOGICAL_W as f32, GALLERY_LOGICAL_H as f32);
        ui.update_max_scroll(&layout, 40);
        assert!(ui.max_scroll > 100.0);

        assert!(!ui.on_mouse_wheel(120));
        assert_eq!(ui.scroll_y, 0.0);

        assert!(ui.on_mouse_wheel(-120));
        assert!((ui.scroll_y - 60.0).abs() < 0.01);

        assert!(ui.on_mouse_wheel(-10_000));
        assert!((ui.scroll_y - ui.max_scroll).abs() < 0.01);
        assert!(!ui.on_mouse_wheel(-120));

        assert!(ui.on_mouse_wheel(10_000));
        assert_eq!(ui.scroll_y, 0.0);
    }

    #[test]
    fn multi_select_toggle_select_all_clear_and_reset() {
        let mut ui = GalleryUi::new(HWND::default());
        let items: Vec<DiscoverItem> = (0..5)
            .map(|i| mk_item(&format!("w{i}"), DiscoverSource::Wallhaven))
            .collect();
        let layout = compute_layout(GALLERY_LOGICAL_W as f32, GALLERY_LOGICAL_H as f32);
        ui.sync_items(&items, &layout);
        assert_eq!(ui.selected_idx(), Some(0));

        ui.toggle_check_idx(3);
        ui.toggle_check_idx(1);
        assert_eq!(ui.selected_indices(), vec![1, 3]);

        ui.toggle_check_idx(1);
        assert_eq!(ui.selected_indices(), vec![3]);

        ui.select_all(5);
        assert_eq!(ui.selected_indices(), vec![0, 1, 2, 3, 4]);

        ui.clear_selection();
        assert!(ui.selected_indices().is_empty());

        ui.select_all(3);
        assert_eq!(ui.selected_indices(), vec![0, 1, 2]);

        ui.reset_for_new_results();
        assert!(ui.selected_indices().is_empty());
        assert_eq!(ui.scroll_y, 0.0);
        assert_eq!(ui.selected_idx(), Some(0));

        ui.sync_items(&[], &layout);
        assert_eq!(ui.selected_idx(), None);
    }

    #[test]
    fn select_all_works_before_first_render() {
        let mut ui = GalleryUi::new(HWND::default());
        ui.select_all(4);
        assert_eq!(ui.selected_indices(), vec![0, 1, 2, 3]);
        ui.clear_selection();
        assert!(ui.selected_indices().is_empty());
    }

    #[test]
    fn compact_res_and_layout_dimensions_match_spec() {
        let layout = compute_layout(GALLERY_LOGICAL_W as f32, GALLERY_LOGICAL_H as f32);
        assert!((layout.card_w - 178.5).abs() < 0.01);
        assert!((layout.grid_panel.right - layout.grid_panel.left - 774.0).abs() < 0.01);
        assert!((layout.preview_panel.right - layout.preview_panel.left - 258.0).abs() < 0.01);
        assert_eq!(compact_res_badge(3840, 2160), "4K");
        assert_eq!(compact_res_badge(2560, 1440), "2K");
        assert_eq!(compact_res_badge(1920, 1080), "FHD");
        assert_eq!(compact_res_badge(1600, 900), "1600×900");
    }

    #[test]
    fn hit_test_ctrl_click_and_double_click() {
        let mut ui = GalleryUi::new(HWND::default());
        let items = vec![
            mk_item("a", DiscoverSource::Bing),
            mk_item("b", DiscoverSource::Bing),
        ];
        let layout = compute_layout(GALLERY_LOGICAL_W as f32, GALLERY_LOGICAL_H as f32);
        ui.sync_items(&items, &layout);
        ui.hits.push(HitRegion {
            rect: rect(30.0, 130.0, 200.0, 230.0),
            action: GalleryAction::SelectItem(1),
            shader_slider: None,
            card_key: None,
        });
        ui.hits.push(HitRegion {
            rect: rect(170.0, 134.0, 194.0, 158.0),
            action: GalleryAction::ToggleCheckItem(1),
            shader_slider: None,
            card_key: None,
        });

        let (a_chk, _) = ui.on_mouse_down(180, 145, false);
        assert_eq!(a_chk, GalleryAction::ToggleCheckItem(1));
        assert_eq!(ui.selected_indices(), vec![1]);

        let (a_ctrl, _) = ui.on_mouse_down(60, 180, true);
        assert_eq!(a_ctrl, GalleryAction::ToggleCheckItem(1));
        assert!(ui.selected_indices().is_empty());

        let (a_sel, _) = ui.on_mouse_down(60, 180, false);
        assert_eq!(a_sel, GalleryAction::SelectItem(1));
        assert_eq!(ui.selected_idx(), Some(1));

        assert_eq!(ui.on_double_click(60, 180), GalleryAction::ApplyItemNow(1));
        assert_eq!(ui.on_double_click(180, 145), GalleryAction::None);
    }

    #[test]
    fn quick_search_tags_and_idle_status_hint_match_context() {
        assert_eq!(
            quick_search_tags(DiscoverSource::Video, Lang::Vi),
            &[
                ("Cực quang", "aurora"),
                ("Timelapse", "timelapse"),
                ("Đại dương", "ocean"),
                ("Vũ trụ", "galaxy"),
                ("VJ Loop", "vj loop"),
            ]
        );
        assert_eq!(
            quick_search_tags(DiscoverSource::Video, Lang::En),
            &[
                ("Aurora", "aurora"),
                ("Timelapse", "timelapse"),
                ("Ocean", "ocean"),
                ("Galaxy", "galaxy"),
                ("VJ Loop", "vj loop"),
            ]
        );
        for src in [
            DiscoverSource::Bing,
            DiscoverSource::Nasa,
            DiscoverSource::Apod,
            DiscoverSource::Wiki,
        ] {
            assert_eq!(
                quick_search_tags(src, Lang::Vi)[0],
                ("Thiên nhiên", "nature")
            );
            assert_eq!(quick_search_tags(src, Lang::En)[0], ("Nature", "nature"));
        }

        let s_vi = strings(Lang::Vi);
        let s_en = strings(Lang::En);
        assert_eq!(
            idle_status_hint(false, Lang::Vi, s_vi),
            s_vi.gal_preview_hint
        );
        assert_eq!(
            idle_status_hint(false, Lang::En, s_en),
            s_en.gal_preview_hint
        );
        assert_eq!(
            idle_status_hint(true, Lang::Vi, s_vi),
            "Nhấp đúp để áp ngay"
        );
        assert_eq!(
            idle_status_hint(true, Lang::En, s_en),
            "Double-click to apply"
        );
    }

    #[test]
    fn video_sites_hub_links_copy_and_click_action() {
        assert_eq!(LIVE_VIDEO_SITES.len(), 4);
        assert_eq!(
            LIVE_VIDEO_SITES[0],
            ("MoeWalls Anime ↗", "https://moewalls.com/category/anime/")
        );
        for &(_, url) in LIVE_VIDEO_SITES {
            assert!(url.starts_with("https://"));
        }

        let (t_vi, sub_vi, note_vi) = video_hub_copy(Lang::Vi);
        assert_eq!(t_vi, "Kho Video Anime & Nền Động");
        assert!(sub_vi.contains("Cloudflare"));
        assert!(note_vi.contains("pixabay_key="));

        let (t_en, sub_en, note_en) = video_hub_copy(Lang::En);
        assert_eq!(t_en, "Anime & Live Video Wallpapers");
        assert!(sub_en.contains("Cloudflare"));
        assert!(note_en.contains("pixabay_key="));

        let mut ui = GalleryUi::new(HWND::default());
        ui.hits.push(HitRegion {
            rect: rect(100.0, 200.0, 320.0, 244.0),
            action: GalleryAction::OpenExternalUrl(LIVE_VIDEO_SITES[0].1),
            shader_slider: None,
            card_key: None,
        });
        let (act, _) = ui.on_mouse_down(150, 220, false);
        assert_eq!(
            act,
            GalleryAction::OpenExternalUrl("https://moewalls.com/category/anime/")
        );
    }

    #[test]
    fn shader_slider_drag_clamps_and_commits() {
        let mut ui = GalleryUi::new(HWND::default());
        let sr = rect(100.0, 200.0, 300.0, 210.0);
        ui.hits.push(HitRegion {
            rect: sr,
            action: GalleryAction::None,
            shader_slider: Some(ShaderSliderKind::Speed),
            card_key: None,
        });
        let (down_act, dirty) = ui.on_mouse_down(200, 205, false);
        assert!(dirty);
        match down_act {
            GalleryAction::SetShaderParams { params, commit } => {
                assert!(!commit);
                assert!((params.speed - 1.375).abs() < 0.01);
            }
            _ => panic!("expected SetShaderParams on slider down"),
        }
        let up_act = ui.on_mouse_up(350, 205);
        match up_act {
            Some(GalleryAction::SetShaderParams { params, commit }) => {
                assert!(commit);
                assert!((params.speed - 2.5).abs() < 0.01);
            }
            _ => panic!("expected commit on slider up"),
        }
    }

    #[test]
    fn anim_timer_is_false_without_animated_thumbs() {
        let ui = GalleryUi::new(HWND::default());
        assert!(!ui.needs_anim_timer());
    }
}
