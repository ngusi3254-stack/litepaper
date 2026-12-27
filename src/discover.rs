use std::collections::{HashSet, VecDeque};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::config::{Config, SecretString};
use crate::http::{
    detect_media_ext, encode_url_path_spaces, ensure_safe_dir, http_download_to_file,
    http_download_to_file_custom_https, http_get_bytes, http_get_bytes_custom_https,
    percent_encode, write_bytes_atomic, HttpError, API_HOSTS, CDN_HOSTS, MAX_IMAGE_BYTES,
    MAX_JSON_BYTES, MAX_THUMB_BYTES, MAX_VIDEO_BYTES,
};
use crate::json::{parse_json, JsonValue};
use crate::media::load_media_thumb_bgra;
use crate::shader::{
    compile_hlsl, render_shader_frames_bgra, ShaderParams, MAX_EXTERNAL_HLSL_BYTES,
};
use crate::shaders_builtin::{build_full_hlsl, find_builtin_shader, BUILTIN_SHADERS};
use crate::workshop::{
    parse_workshop_catalog, sha256_file_hex, WorkshopCategory, WorkshopKind,
    DEFAULT_WORKSHOP_CATALOG_URL,
};

const COMMUNITY_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const SUCROSE_STORE_URL: &str =
    "https://raw.githubusercontent.com/Taiizor/Store/develop/src/Store.json";
const SUCROSE_RAW_BASE: &str = "https://raw.githubusercontent.com/Taiizor/Store/develop";
const SUCROSE_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_SUCROSE_MANIFEST_BYTES: u64 = 64 * 1024;
const SHADER_PREVIEW_FRAMES: usize = 6;

const ITEMS_PER_HUB_PAGE: usize = 6;
const HUB_PAGES_PER_API_PAGE: u32 = 4;
const API_PAGE_SIZE: u32 = 24;
const NASA_MAX_API_PAGE: u32 = 100;

const MAX_TITLE_CHARS: usize = 80;
const MAX_QUERY_CHARS: usize = 128;

const MAX_API_CACHE_ENTRIES: usize = 16;
const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const PIXABAY_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

const THUMB_WORKER_THREADS: usize = 4;
const MAX_THUMB_CACHE_FILES: usize = 240;
const MAX_THUMB_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const STALE_PART_AGE: Duration = Duration::from_secs(10 * 60);

const FULL_PAGE_THRESHOLD: usize = 24;
const ALL_MIN_PER_PAGE: usize = 24;
const ALL_MAX_PER_PAGE: usize = 60;
const BING_MAX_ITEMS: usize = 15;
const APOD_MAX_ITEMS: usize = 25;

const JSON_TIMEOUT: Duration = Duration::from_secs(20);
const THUMB_TIMEOUT: Duration = Duration::from_secs(15);
const IMAGE_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(45);
const VIDEO_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const WORKER_EXIT_WAIT: Duration = Duration::from_millis(1500);

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif"];
const VIDEO_EXTS: &[&str] = &["mp4", "webm", "mov"];

const BING_ARCHIVE_URLS: [&str; 2] = [
    "https://www.bing.com/HPImageArchive.aspx?format=js&idx=0&n=8&mkt=en-US",
    "https://www.bing.com/HPImageArchive.aspx?format=js&idx=7&n=8&mkt=en-US",
];
const APOD_API_URL: &str = "https://science.nasa.gov/wp-json/wp/v2/apod-basic?count=25";
const APOD_ALLOWED_PREFIX: &str = "https://assets.science.nasa.gov/";
const NASA_DEFAULT_IMAGE_QUERY: &str = "earth from space";
const PIXABAY_DEFAULT_VIDEO_QUERY: &str = "nature";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiscoverSource {
    All,
    Wallhaven,
    Bing,
    Nasa,
    Apod,
    Video,
    Wiki,
    Shader,
    Community,
}

impl DiscoverSource {
    #[allow(dead_code)]
    pub const ALL: [DiscoverSource; 9] = [
        DiscoverSource::All,
        DiscoverSource::Wallhaven,
        DiscoverSource::Bing,
        DiscoverSource::Nasa,
        DiscoverSource::Apod,
        DiscoverSource::Video,
        DiscoverSource::Wiki,
        DiscoverSource::Shader,
        DiscoverSource::Community,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            DiscoverSource::All => "all",
            DiscoverSource::Wallhaven => "wallhaven",
            DiscoverSource::Bing => "bing",
            DiscoverSource::Nasa => "nasa",
            DiscoverSource::Apod => "apod",
            DiscoverSource::Video => "video",
            DiscoverSource::Wiki => "wiki",
            DiscoverSource::Shader => "shader",
            DiscoverSource::Community => "community",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum WallhavenSort {
    Toplist,
    DateAdded,
    Favorites,
    Random,
}

impl WallhavenSort {
    pub fn as_param(self) -> &'static str {
        match self {
            WallhavenSort::Toplist => "toplist",
            WallhavenSort::DateAdded => "date_added",
            WallhavenSort::Favorites => "favorites",
            WallhavenSort::Random => "random",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum WallhavenCat {
    All,
    General,
    Anime,
}

impl WallhavenCat {
    pub fn as_bits(self) -> &'static str {
        match self {
            WallhavenCat::All => "111",
            WallhavenCat::General => "100",
            WallhavenCat::Anime => "010",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoverError {
    Network,
    RateLimited,
    NeedKey,
    BadData,
    DownloadFailed,
    #[allow(dead_code)]
    DecodeFailed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkshopMeta {
    pub kind: WorkshopKind,
    pub category: WorkshopCategory,
    pub author: String,
    pub tags: Vec<String>,
    pub fps: u32,
    pub size_bytes: u64,
    pub shader_id: Option<String>,
    pub preview_strip_url: Option<String>,
    pub preview_frames: u8,
    pub sha256: Option<String>,
    pub custom_feed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoverItem {
    pub id: String,
    pub source: DiscoverSource,
    pub title: String,
    pub thumb_url: String,
    pub download_url: String,
    pub manifest_url: Option<String>,
    pub is_video: bool,
    pub width: u32,
    pub height: u32,
    pub meta: WorkshopMeta,
}

/// Builds Workshop `DiscoverItem` entries for all 16 built-in interactive HLSL shaders.
pub fn builtin_shader_items(
    cat: WorkshopCategory,
    query: &str,
    lang_vi: bool,
) -> Vec<DiscoverItem> {
    let q = query.trim().to_lowercase();
    BUILTIN_SHADERS
        .iter()
        .filter(|s| cat == WorkshopCategory::All || s.category == cat)
        .filter(|s| {
            if q.is_empty() {
                return true;
            }
            s.id.to_lowercase().contains(&q)
                || s.title_en.to_lowercase().contains(&q)
                || s.title_vi.to_lowercase().contains(&q)
                || s.category.as_str().contains(&q)
                || s.tags.iter().any(|t| t.contains(&q))
        })
        .map(|s| DiscoverItem {
            id: format!("sh-{}", s.id),
            source: DiscoverSource::Shader,
            title: if lang_vi {
                s.title_vi.to_string()
            } else {
                s.title_en.to_string()
            },
            thumb_url: String::new(),
            download_url: String::new(),
            manifest_url: None,
            is_video: false,
            width: 0,
            height: 0,
            meta: WorkshopMeta {
                kind: WorkshopKind::Shader,
                category: s.category,
                author: s.author.to_string(),
                tags: s.tags.iter().map(|t| (*t).to_string()).collect(),
                fps: 60,
                size_bytes: s.hlsl.len() as u64,
                shader_id: Some(s.id.to_string()),
                preview_strip_url: None,
                preview_frames: SHADER_PREVIEW_FRAMES as u8,
                sha256: None,
                custom_feed: false,
            },
        })
        .collect()
}

pub enum DiscoverCmd {
    Search {
        gen: u64,
        source: DiscoverSource,
        query: String,
        page: u32,
        per_page: usize,
        sort: WallhavenSort,
        cat: WallhavenCat,
        category: WorkshopCategory,
        lang_vi: bool,
        workshop_feed_url: String,
        wallhaven_key: SecretString,
        pixabay_key: SecretString,
    },
    FetchThumb {
        gen: u64,
        item_id: String,
        source: DiscoverSource,
        url: String,
        w: u32,
        h: u32,
        shader_id: Option<String>,
        preview_strip_url: Option<String>,
        preview_frames: u8,
        custom_feed: bool,
    },
    Download {
        item: DiscoverItem,
        apply: bool,
    },
}

pub enum DiscoverEvent {
    SearchDone {
        gen: u64,
        source: DiscoverSource,
        page: u32,
        items: Vec<DiscoverItem>,
        has_more: bool,
    },
    SearchError {
        gen: u64,
        source: DiscoverSource,
        page: u32,
        err: DiscoverError,
    },
    ThumbReady {
        gen: u64,
        item_id: String,
        source: DiscoverSource,
        w: u32,
        h: u32,
        pixels: Option<Vec<u8>>,
        frames: Vec<Vec<u8>>,
    },
    DownloadDone {
        item_id: String,
        path: PathBuf,
        apply: bool,
    },
    DownloadError {
        item_id: String,
        err: DiscoverError,
    },
}

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn init() -> Self {
        // SAFETY: Called once on the dedicated background discover worker thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self { uninit: hr.is_ok() }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: Balances the successful `CoInitializeEx` on this exact worker thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct ExitState {
    remaining: AtomicUsize,
    lock: Mutex<()>,
    cvar: Condvar,
}

impl ExitState {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            remaining: AtomicUsize::new(0),
            lock: Mutex::new(()),
            cvar: Condvar::new(),
        })
    }

    fn finish_one(&self) {
        // Hold lock across decrement so `wait_timeout_while` never misses `notify_all`.
        let _guard = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.cvar.notify_all();
        }
    }
}

struct ExitSignal {
    state: Arc<ExitState>,
}

impl Drop for ExitSignal {
    fn drop(&mut self) {
        self.state.finish_one();
    }
}

#[derive(Clone)]
struct EventNotifier {
    events: Arc<Mutex<Vec<DiscoverEvent>>>,
    hwnd_raw: isize,
    notify_msg: u32,
}

impl EventNotifier {
    fn push(&self, ev: DiscoverEvent) {
        let mut guard = self.events.lock().unwrap_or_else(|p| p.into_inner());
        guard.push(ev);
        drop(guard);

        if self.hwnd_raw != 0 {
            // SAFETY: `hwnd_raw` is the UI window handle captured on creation;
            // `PostMessageW` safely fails if the window has been destroyed.
            unsafe {
                let _ = PostMessageW(
                    HWND(self.hwnd_raw as *mut c_void),
                    self.notify_msg,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

struct ThumbJob {
    gen: u64,
    item_id: String,
    source: DiscoverSource,
    url: String,
    w: u32,
    h: u32,
    shader_id: Option<String>,
    preview_strip_url: Option<String>,
    preview_frames: u8,
    custom_feed: bool,
}

type ThumbQueue = Arc<(Mutex<VecDeque<ThumbJob>>, Condvar)>;

fn is_stale_search(latest_search_gen: &AtomicU64, gen: u64) -> bool {
    let latest = latest_search_gen.load(Ordering::Acquire);
    latest != 0 && gen != latest
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CacheKey {
    source: DiscoverSource,
    query: String,
    api_page: u32,
    use_pixabay: bool,
    sort: WallhavenSort,
    cat: WallhavenCat,
}

impl CacheKey {
    fn new(
        source: DiscoverSource,
        query: &str,
        api_page: u32,
        use_pixabay: bool,
        sort: WallhavenSort,
        cat: WallhavenCat,
    ) -> Self {
        let (norm_sort, norm_cat) = if source == DiscoverSource::Wallhaven {
            (sort, cat)
        } else {
            (WallhavenSort::Toplist, WallhavenCat::All)
        };
        Self {
            source,
            query: query.to_lowercase(),
            api_page,
            use_pixabay,
            sort: norm_sort,
            cat: norm_cat,
        }
    }
}

struct CacheEntry {
    items: Vec<DiscoverItem>,
    api_has_more: bool,
    fetched_at: Instant,
    ttl: Duration,
}

struct ApiCache {
    entries: Vec<(CacheKey, CacheEntry)>,
}

impl ApiCache {
    fn new() -> Self {
        Self {
            entries: Vec::with_capacity(MAX_API_CACHE_ENTRIES),
        }
    }

    fn get(&mut self, key: &CacheKey) -> Option<(Vec<DiscoverItem>, bool)> {
        let now = Instant::now();
        self.entries
            .retain(|(_, e)| now.duration_since(e.fetched_at) < e.ttl);
        let idx = self.entries.iter().position(|(k, _)| k == key)?;
        let (k, entry) = self.entries.remove(idx);
        let out = (entry.items.clone(), entry.api_has_more);
        self.entries.push((k, entry));
        Some(out)
    }

    fn insert(
        &mut self,
        key: CacheKey,
        items: Vec<DiscoverItem>,
        api_has_more: bool,
        ttl: Duration,
    ) {
        let now = Instant::now();
        self.entries
            .retain(|(k, e)| k != &key && now.duration_since(e.fetched_at) < e.ttl);
        while self.entries.len() >= MAX_API_CACHE_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push((
            key,
            CacheEntry {
                items,
                api_has_more,
                fetched_at: now,
                ttl,
            },
        ));
    }
}

#[derive(Clone, Debug, PartialEq)]
struct SearchableEntry {
    haystack: String,
    item: DiscoverItem,
}

struct ListCache {
    entries: Vec<SearchableEntry>,
    fetched_at: Instant,
}

impl ListCache {
    fn is_fresh(&self) -> bool {
        self.fetched_at.elapsed() < DEFAULT_CACHE_TTL
    }
}

struct WorkerState {
    api_cache: ApiCache,
    bing_cache: Option<ListCache>,
    apod_cache: Option<ListCache>,
    community_cache: Option<(String, ListCache)>,
    sucrose_cache: Option<ListCache>,
    cancel: Arc<AtomicBool>,
    latest_search_gen: Arc<AtomicU64>,
    notifier: EventNotifier,
}

impl WorkerState {
    fn push_event(&self, ev: DiscoverEvent) {
        self.notifier.push(ev);
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    fn is_stale_search(&self, gen: u64) -> bool {
        is_stale_search(&self.latest_search_gen, gen)
    }

    fn handle_cmd(&mut self, cmd: DiscoverCmd) {
        if self.is_cancelled() {
            return;
        }
        match cmd {
            DiscoverCmd::Search {
                gen,
                source,
                query,
                page,
                per_page,
                sort,
                cat,
                category,
                lang_vi,
                workshop_feed_url,
                wallhaven_key,
                pixabay_key,
            } => {
                if !self.is_stale_search(gen) {
                    self.handle_search(
                        gen,
                        source,
                        &query,
                        page,
                        per_page,
                        sort,
                        cat,
                        category,
                        lang_vi,
                        &workshop_feed_url,
                        wallhaven_key.as_str(),
                        pixabay_key.as_str(),
                    );
                }
            }
            DiscoverCmd::FetchThumb { .. } => {
                // Handled directly by the dedicated 4-thread thumbnail pool.
            }
            DiscoverCmd::Download { item, apply } => {
                // Never forward API keys to CDN downloads.
                self.handle_download(item, apply);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_search(
        &mut self,
        gen: u64,
        source: DiscoverSource,
        raw_query: &str,
        hub_page: u32,
        per_page: usize,
        sort: WallhavenSort,
        cat: WallhavenCat,
        category: WorkshopCategory,
        lang_vi: bool,
        workshop_feed_url: &str,
        wallhaven_key: &str,
        pixabay_key: &str,
    ) {
        let page = hub_page.max(1);
        let clean_query = sanitize_query(raw_query);

        match source {
            DiscoverSource::Shader => {
                let mut items = builtin_shader_items(category, &clean_query, lang_vi);
                if let Some(comm) = self.fetch_community_entries(workshop_feed_url) {
                    let q_lower = clean_query.to_lowercase();
                    for entry in comm {
                        if entry.item.meta.kind == WorkshopKind::Shader
                            && (category == WorkshopCategory::All
                                || entry.item.meta.category == category)
                            && (q_lower.is_empty() || entry.haystack.contains(&q_lower))
                        {
                            items.push(entry.item);
                        }
                    }
                }
                self.push_event(DiscoverEvent::SearchDone {
                    gen,
                    source: DiscoverSource::Shader,
                    page: 1,
                    items,
                    has_more: false,
                });
                return;
            }
            DiscoverSource::Community => {
                let entries = self
                    .fetch_community_entries(workshop_feed_url)
                    .unwrap_or_default();
                let q_lower = clean_query.to_lowercase();
                let items: Vec<DiscoverItem> = entries
                    .into_iter()
                    .filter(|e| {
                        (category == WorkshopCategory::All || e.item.meta.category == category)
                            && (q_lower.is_empty() || e.haystack.contains(&q_lower))
                    })
                    .map(|e| e.item)
                    .collect();
                self.push_event(DiscoverEvent::SearchDone {
                    gen,
                    source: DiscoverSource::Community,
                    page: 1,
                    items,
                    has_more: false,
                });
                return;
            }
            DiscoverSource::All => {
                let eff_query = if clean_query.is_empty() && category != WorkshopCategory::All {
                    category.search_keyword().to_string()
                } else {
                    clean_query.clone()
                };
                self.handle_featured_search(
                    gen,
                    &clean_query,
                    &eff_query,
                    page,
                    per_page,
                    sort,
                    cat,
                    category,
                    lang_vi,
                    workshop_feed_url,
                    wallhaven_key,
                );
                return;
            }
            DiscoverSource::Bing => {
                self.handle_bing_search(gen, &clean_query, page, per_page);
                return;
            }
            DiscoverSource::Apod => {
                self.handle_apod_search(gen, &clean_query, page, per_page);
                return;
            }
            DiscoverSource::Video => {
                let mut all_items: Vec<DiscoverItem> = Vec::new();
                let mut seen_ids: HashSet<String> = HashSet::new();
                let q_lower = clean_query.to_lowercase();
                if let Some(comm) = self.fetch_community_entries(workshop_feed_url) {
                    for entry in comm {
                        if entry.item.is_video
                            && (category == WorkshopCategory::All
                                || entry.item.meta.category == category)
                            && (q_lower.is_empty() || entry.haystack.contains(&q_lower))
                            && seen_ids.insert(entry.item.id.clone())
                        {
                            all_items.push(entry.item);
                        }
                    }
                }
                if let Ok(sucrose) = self.fetch_sucrose_entries() {
                    for entry in sucrose {
                        if (category == WorkshopCategory::All
                            || entry.item.meta.category == category)
                            && (q_lower.is_empty() || entry.haystack.contains(&q_lower))
                            && seen_ids.insert(entry.item.id.clone())
                        {
                            all_items.push(entry.item);
                        }
                    }
                }
                if self.is_cancelled() || self.is_stale_search(gen) {
                    return;
                }
                let page_size = per_page.clamp(6, ALL_MAX_PER_PAGE);
                let total = all_items.len();
                let offset = (page.saturating_sub(1) as usize).saturating_mul(page_size);
                let mut page_items: Vec<DiscoverItem> =
                    all_items.into_iter().skip(offset).take(page_size).collect();
                let mut has_more = offset + page_items.len() < total;
                if !pixabay_key.trim().is_empty() {
                    if let Ok((px_items, px_more)) = fetch_source_page(
                        DiscoverSource::Video,
                        &clean_query,
                        page,
                        sort,
                        cat,
                        "",
                        pixabay_key.trim(),
                        &self.cancel,
                    ) {
                        for it in px_items {
                            if seen_ids.insert(it.id.clone()) {
                                page_items.push(it);
                            }
                        }
                        has_more |= px_more;
                    }
                }
                if !self.is_cancelled() && !self.is_stale_search(gen) {
                    self.push_event(DiscoverEvent::SearchDone {
                        gen,
                        source: DiscoverSource::Video,
                        page,
                        items: page_items,
                        has_more,
                    });
                }
                return;
            }
            _ => {}
        }

        let full_page = per_page >= FULL_PAGE_THRESHOLD;
        let (api_page, slice_idx) = if full_page {
            (page, 0)
        } else {
            hub_page_to_api(page)
        };
        let over_nasa_cap = source == DiscoverSource::Nasa && api_page > NASA_MAX_API_PAGE;
        let over_wiki_cat =
            source == DiscoverSource::Wiki && clean_query.is_empty() && api_page > 1;
        if over_nasa_cap || over_wiki_cat {
            self.push_event(DiscoverEvent::SearchDone {
                gen,
                source,
                page,
                items: Vec::new(),
                has_more: false,
            });
            return;
        }

        let use_pixabay = source == DiscoverSource::Video;
        let cache_key = CacheKey::new(source, &clean_query, api_page, use_pixabay, sort, cat);

        let (all_items, api_has_more) = match self.api_cache.get(&cache_key) {
            Some(hit) => hit,
            None => {
                let res = fetch_source_page(
                    source,
                    &clean_query,
                    api_page,
                    sort,
                    cat,
                    wallhaven_key.trim(),
                    pixabay_key.trim(),
                    &self.cancel,
                );
                if self.is_cancelled() || self.is_stale_search(gen) {
                    return;
                }
                match res {
                    Ok((items, has_more)) => {
                        let ttl = if use_pixabay {
                            PIXABAY_CACHE_TTL
                        } else {
                            DEFAULT_CACHE_TTL
                        };
                        self.api_cache
                            .insert(cache_key, items.clone(), has_more, ttl);
                        (items, has_more)
                    }
                    Err(err) => {
                        self.push_event(DiscoverEvent::SearchError {
                            gen,
                            source,
                            page,
                            err,
                        });
                        return;
                    }
                }
            }
        };

        if self.is_cancelled() || self.is_stale_search(gen) {
            return;
        }
        let (items, has_more) = if full_page {
            let has_more = api_has_more || all_items.len() > per_page;
            (all_items.into_iter().take(per_page).collect(), has_more)
        } else {
            slice_hub_page(&all_items, slice_idx, api_has_more)
        };
        self.push_event(DiscoverEvent::SearchDone {
            gen,
            source,
            page,
            items,
            has_more,
        });
    }

    fn fetch_community_entries(&mut self, feed_url: &str) -> Option<Vec<SearchableEntry>> {
        let custom = !feed_url.trim().is_empty();
        let url = if custom {
            feed_url.trim()
        } else {
            DEFAULT_WORKSHOP_CATALOG_URL
        };
        if let Some((cached_url, cache)) = &self.community_cache {
            if cached_url == url && cache.fetched_at.elapsed() < COMMUNITY_CACHE_TTL {
                return Some(cache.entries.clone());
            }
        }
        let bytes_res = if custom {
            http_get_bytes_custom_https(url, MAX_JSON_BYTES, JSON_TIMEOUT, &self.cancel)
        } else {
            http_get_bytes(
                url,
                API_HOSTS,
                &[],
                MAX_JSON_BYTES,
                JSON_TIMEOUT,
                &self.cancel,
            )
        };
        let bytes = match bytes_res {
            Ok(b) => b,
            Err(_) => {
                // Cache empty silently for TTL so missing/unhosted community repo never spams retries.
                self.community_cache = Some((
                    url.to_string(),
                    ListCache {
                        entries: Vec::new(),
                        fetched_at: Instant::now(),
                    },
                ));
                return Some(Vec::new());
            }
        };
        let parsed = parse_workshop_catalog(&bytes).unwrap_or_default();
        let entries: Vec<SearchableEntry> = parsed
            .into_iter()
            .map(|e| {
                let is_video = e.kind == WorkshopKind::Video;
                let haystack = format!(
                    "{} {} {} {}",
                    e.title,
                    e.author,
                    e.category.as_str(),
                    e.tags.join(" ")
                )
                .to_lowercase();
                SearchableEntry {
                    haystack,
                    item: DiscoverItem {
                        id: format!("ws-{}", e.id),
                        source: DiscoverSource::Community,
                        title: e.title,
                        thumb_url: e.thumb_url,
                        download_url: e.download_url,
                        manifest_url: None,
                        is_video,
                        width: e.width,
                        height: e.height,
                        meta: WorkshopMeta {
                            kind: e.kind,
                            category: e.category,
                            author: e.author,
                            tags: e.tags,
                            fps: e.fps,
                            size_bytes: e.size_bytes,
                            shader_id: None,
                            preview_strip_url: e.preview_strip_url,
                            preview_frames: e.preview_frames,
                            sha256: e.sha256,
                            custom_feed: custom,
                        },
                    },
                }
            })
            .collect();
        self.community_cache = Some((
            url.to_string(),
            ListCache {
                entries: entries.clone(),
                fetched_at: Instant::now(),
            },
        ));
        Some(entries)
    }

    fn fetch_sucrose_entries(&mut self) -> Result<Vec<SearchableEntry>, DiscoverError> {
        if let Some(cache) = &self.sucrose_cache {
            if cache.fetched_at.elapsed() < SUCROSE_CACHE_TTL {
                return Ok(cache.entries.clone());
            }
        }
        let bytes = http_get_bytes(
            SUCROSE_STORE_URL,
            API_HOSTS,
            &[],
            MAX_JSON_BYTES,
            JSON_TIMEOUT,
            &self.cancel,
        )
        .map_err(map_download_error)?;
        let entries = parse_sucrose_store_json(&bytes)?;
        self.sucrose_cache = Some(ListCache {
            entries: entries.clone(),
            fetched_at: Instant::now(),
        });
        Ok(entries)
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_featured_search(
        &mut self,
        gen: u64,
        raw_query: &str,
        _eff_query: &str,
        page: u32,
        per_page: usize,
        _sort: WallhavenSort,
        _cat: WallhavenCat,
        category: WorkshopCategory,
        lang_vi: bool,
        workshop_feed_url: &str,
        _wallhaven_key: &str,
    ) {
        let limit = per_page.clamp(ALL_MIN_PER_PAGE, ALL_MAX_PER_PAGE);
        let q_lower = raw_query.to_lowercase();
        let mut lists: Vec<Vec<DiscoverItem>> = Vec::with_capacity(4);
        let mut any_ok = false;

        if page == 1 {
            if let Some(comm) = self.fetch_community_entries(workshop_feed_url) {
                let comm_items: Vec<DiscoverItem> = comm
                    .into_iter()
                    .filter(|e| {
                        (e.item.is_video || e.item.meta.kind == WorkshopKind::Shader)
                            && (category == WorkshopCategory::All
                                || e.item.meta.category == category)
                            && (q_lower.is_empty() || e.haystack.contains(&q_lower))
                    })
                    .map(|e| e.item)
                    .collect();
                if !comm_items.is_empty() {
                    any_ok = true;
                    lists.push(comm_items);
                }
            }
        }

        // Animated-first: pull live MP4s from Sucrose Store (zero static images in Featured).
        let shaders = if page == 1 {
            builtin_shader_items(category, raw_query, lang_vi)
        } else {
            Vec::new()
        };
        let video_budget = limit.saturating_sub(shaders.len().min(limit / 3)).max(12);
        let offset = if page <= 1 {
            0
        } else {
            let p1_vid = limit.saturating_sub(
                builtin_shader_items(category, raw_query, lang_vi)
                    .len()
                    .min(limit / 3),
            );
            p1_vid.saturating_add((page as usize - 2).saturating_mul(limit))
        };

        let mut has_more = false;
        if let Ok(sucrose) = self.fetch_sucrose_entries() {
            let filtered: Vec<DiscoverItem> = sucrose
                .into_iter()
                .filter(|e| {
                    (category == WorkshopCategory::All || e.item.meta.category == category)
                        && (q_lower.is_empty() || e.haystack.contains(&q_lower))
                })
                .map(|e| e.item)
                .collect();
            let total = filtered.len();
            let vid_slice: Vec<DiscoverItem> = filtered
                .into_iter()
                .skip(offset)
                .take(video_budget)
                .collect();
            if !vid_slice.is_empty() {
                any_ok = true;
            }
            has_more = offset + vid_slice.len() < total;
            let (mut evens, mut odds) = (Vec::new(), Vec::new());
            for (idx, it) in vid_slice.into_iter().enumerate() {
                if idx % 2 == 0 {
                    evens.push(it);
                } else {
                    odds.push(it);
                }
            }
            if !evens.is_empty() {
                lists.push(evens);
            }
            if !shaders.is_empty() {
                any_ok = true;
                lists.push(shaders);
            }
            if !odds.is_empty() {
                lists.push(odds);
            }
        } else if !shaders.is_empty() {
            any_ok = true;
            lists.push(shaders);
        }

        if self.is_cancelled() || self.is_stale_search(gen) {
            return;
        }
        if !any_ok && page == 1 {
            self.push_event(DiscoverEvent::SearchDone {
                gen,
                source: DiscoverSource::All,
                page,
                items: Vec::new(),
                has_more: false,
            });
            return;
        }
        let items = interleave_round_robin(lists, limit);
        self.push_event(DiscoverEvent::SearchDone {
            gen,
            source: DiscoverSource::All,
            page,
            items,
            has_more,
        });
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    fn handle_all_search(
        &mut self,
        gen: u64,
        clean_query: &str,
        page: u32,
        per_page: usize,
        sort: WallhavenSort,
        cat: WallhavenCat,
        wallhaven_key: &str,
    ) {
        let limit = per_page.clamp(ALL_MIN_PER_PAGE, ALL_MAX_PER_PAGE);
        let include_daily = page == 1;
        let query_ref = clean_query;
        let wh_key = wallhaven_key.trim();
        let cancel_ref = &self.cancel;

        let wh_key_cache = CacheKey::new(
            DiscoverSource::Wallhaven,
            clean_query,
            page,
            false,
            sort,
            cat,
        );
        let nasa_key_cache =
            CacheKey::new(DiscoverSource::Nasa, clean_query, page, false, sort, cat);
        let wiki_key_cache =
            CacheKey::new(DiscoverSource::Wiki, clean_query, page, false, sort, cat);

        let wh_cached = self.api_cache.get(&wh_key_cache);
        let nasa_skip = page > NASA_MAX_API_PAGE;
        let nasa_cached = if nasa_skip {
            Some((Vec::new(), false))
        } else {
            self.api_cache.get(&nasa_key_cache)
        };
        let wiki_skip = clean_query.is_empty() && page > 1;
        let wiki_cached = if wiki_skip {
            Some((Vec::new(), false))
        } else {
            self.api_cache.get(&wiki_key_cache)
        };
        let bing_cached = if include_daily {
            self.bing_cache
                .as_ref()
                .filter(|c| c.is_fresh())
                .map(|c| filter_searchable_entries(&c.entries, clean_query))
        } else {
            None
        };
        let apod_cached = if include_daily {
            self.apod_cache
                .as_ref()
                .filter(|c| c.is_fresh())
                .map(|c| filter_searchable_entries(&c.entries, clean_query))
        } else {
            None
        };

        let (wh_fetched, bing_fetched, nasa_fetched, apod_fetched, wiki_fetched) =
            thread::scope(|s| {
                let wh_job = wh_cached.is_none().then(|| {
                    s.spawn(|| {
                        fetch_source_page(
                            DiscoverSource::Wallhaven,
                            query_ref,
                            page,
                            sort,
                            cat,
                            wh_key,
                            "",
                            cancel_ref,
                        )
                    })
                });
                let bing_job = (include_daily && bing_cached.is_none())
                    .then(|| s.spawn(|| fetch_bing_archive(cancel_ref)));
                let nasa_job = nasa_cached.is_none().then(|| {
                    s.spawn(|| {
                        fetch_source_page(
                            DiscoverSource::Nasa,
                            query_ref,
                            page,
                            sort,
                            cat,
                            "",
                            "",
                            cancel_ref,
                        )
                    })
                });
                let apod_job = (include_daily && apod_cached.is_none())
                    .then(|| s.spawn(|| fetch_apod(cancel_ref)));
                let wiki_job = wiki_cached.is_none().then(|| {
                    s.spawn(|| {
                        fetch_source_page(
                            DiscoverSource::Wiki,
                            query_ref,
                            page,
                            sort,
                            cat,
                            "",
                            "",
                            cancel_ref,
                        )
                    })
                });

                let wh_res = wh_job.map(|h| h.join().unwrap_or(Err(DiscoverError::Network)));
                let bing_res = bing_job.map(|h| h.join().unwrap_or(Err(DiscoverError::Network)));
                let nasa_res = nasa_job.map(|h| h.join().unwrap_or(Err(DiscoverError::Network)));
                let apod_res = apod_job.map(|h| h.join().unwrap_or(Err(DiscoverError::Network)));
                let wiki_res = wiki_job.map(|h| h.join().unwrap_or(Err(DiscoverError::Network)));
                (wh_res, bing_res, nasa_res, apod_res, wiki_res)
            });

        if self.is_cancelled() || self.is_stale_search(gen) {
            return;
        }

        let mut any_ok = false;
        let mut first_err = None;
        let mut has_more = false;
        let mut lists: Vec<Vec<DiscoverItem>> = Vec::with_capacity(5);

        apply_paginated_result(
            &mut self.api_cache,
            wh_key_cache,
            wh_cached,
            wh_fetched,
            false,
            &mut any_ok,
            &mut first_err,
            &mut has_more,
            &mut lists,
        );
        if include_daily {
            apply_daily_result(
                &mut self.bing_cache,
                bing_cached,
                bing_fetched,
                clean_query,
                &mut any_ok,
                &mut first_err,
                &mut lists,
            );
        }
        apply_paginated_result(
            &mut self.api_cache,
            nasa_key_cache,
            nasa_cached,
            nasa_fetched,
            nasa_skip,
            &mut any_ok,
            &mut first_err,
            &mut has_more,
            &mut lists,
        );
        if include_daily {
            apply_daily_result(
                &mut self.apod_cache,
                apod_cached,
                apod_fetched,
                clean_query,
                &mut any_ok,
                &mut first_err,
                &mut lists,
            );
        }
        apply_paginated_result(
            &mut self.api_cache,
            wiki_key_cache,
            wiki_cached,
            wiki_fetched,
            wiki_skip,
            &mut any_ok,
            &mut first_err,
            &mut has_more,
            &mut lists,
        );

        if !any_ok {
            self.push_event(DiscoverEvent::SearchError {
                gen,
                source: DiscoverSource::All,
                page,
                err: first_err.unwrap_or(DiscoverError::Network),
            });
            return;
        }

        let items = interleave_round_robin(lists, limit);
        self.push_event(DiscoverEvent::SearchDone {
            gen,
            source: DiscoverSource::All,
            page,
            items,
            has_more,
        });
    }

    fn handle_bing_search(&mut self, gen: u64, clean_query: &str, page: u32, per_page: usize) {
        let fresh = self.bing_cache.as_ref().is_some_and(ListCache::is_fresh);

        if !fresh {
            match fetch_bing_archive(&self.cancel) {
                Ok(entries) => {
                    self.bing_cache = Some(ListCache {
                        entries,
                        fetched_at: Instant::now(),
                    });
                }
                Err(err) => {
                    if !self.is_cancelled() && !self.is_stale_search(gen) {
                        self.push_event(DiscoverEvent::SearchError {
                            gen,
                            source: DiscoverSource::Bing,
                            page,
                            err,
                        });
                    }
                    return;
                }
            }
        }

        if self.is_cancelled() || self.is_stale_search(gen) {
            return;
        }

        let filtered = self
            .bing_cache
            .as_ref()
            .map(|c| filter_searchable_entries(&c.entries, clean_query))
            .unwrap_or_default();
        let page_size = if per_page >= FULL_PAGE_THRESHOLD {
            BING_MAX_ITEMS
        } else {
            ITEMS_PER_HUB_PAGE
        };
        let (items, has_more) = slice_list_page(&filtered, page, page_size);
        self.push_event(DiscoverEvent::SearchDone {
            gen,
            source: DiscoverSource::Bing,
            page,
            items,
            has_more,
        });
    }

    fn handle_apod_search(&mut self, gen: u64, clean_query: &str, page: u32, per_page: usize) {
        let fresh = self.apod_cache.as_ref().is_some_and(ListCache::is_fresh);

        if !fresh {
            match fetch_apod(&self.cancel) {
                Ok(entries) => {
                    self.apod_cache = Some(ListCache {
                        entries,
                        fetched_at: Instant::now(),
                    });
                }
                Err(err) => {
                    if !self.is_cancelled() && !self.is_stale_search(gen) {
                        self.push_event(DiscoverEvent::SearchError {
                            gen,
                            source: DiscoverSource::Apod,
                            page,
                            err,
                        });
                    }
                    return;
                }
            }
        }

        if self.is_cancelled() || self.is_stale_search(gen) {
            return;
        }

        let filtered = self
            .apod_cache
            .as_ref()
            .map(|c| filter_searchable_entries(&c.entries, clean_query))
            .unwrap_or_default();
        let page_size = if per_page >= FULL_PAGE_THRESHOLD {
            APOD_MAX_ITEMS
        } else {
            ITEMS_PER_HUB_PAGE
        };
        let (items, has_more) = slice_list_page(&filtered, page, page_size);
        self.push_event(DiscoverEvent::SearchDone {
            gen,
            source: DiscoverSource::Apod,
            page,
            items,
            has_more,
        });
    }

    fn handle_download(&self, item: DiscoverItem, apply: bool) {
        if item.meta.kind == WorkshopKind::Shader && item.meta.shader_id.is_some() {
            // Built-in shaders require no download.
            return;
        }

        let is_shader_file = item.meta.kind == WorkshopKind::Shader;
        let target_dir = if is_shader_file {
            Config::shaders_dir()
        } else {
            Config::downloads_dir()
        };
        let Some(dir) = target_dir.filter(|d| ensure_safe_dir(d).is_ok()) else {
            self.push_event(DiscoverEvent::DownloadError {
                item_id: item.id,
                err: DiscoverError::DownloadFailed,
            });
            return;
        };

        let key = if !item.id.is_empty() {
            item.id.as_str()
        } else if let Some(m) = item.manifest_url.as_deref() {
            m
        } else {
            item.download_url.as_str()
        };
        let stem = download_stem(item.source, key);

        if is_shader_file {
            let hlsl_path = dir.join(format!("{stem}.hlsl"));
            if non_empty_file(&hlsl_path) {
                self.push_event(DiscoverEvent::DownloadDone {
                    item_id: item.id,
                    path: hlsl_path,
                    apply,
                });
                return;
            }
            let bytes_res = if item.meta.custom_feed {
                http_get_bytes_custom_https(
                    &item.download_url,
                    MAX_EXTERNAL_HLSL_BYTES as u64,
                    IMAGE_DOWNLOAD_TIMEOUT,
                    &self.cancel,
                )
            } else {
                http_get_bytes(
                    &item.download_url,
                    CDN_HOSTS,
                    &[],
                    MAX_EXTERNAL_HLSL_BYTES as u64,
                    IMAGE_DOWNLOAD_TIMEOUT,
                    &self.cancel,
                )
            };
            let res = match bytes_res {
                Ok(bytes) => match std::str::from_utf8(&bytes) {
                    Ok(src) if compile_hlsl(src, "PSMain", "ps_4_0").is_ok() => {
                        if write_bytes_atomic(&hlsl_path, &bytes).is_ok() {
                            Ok(hlsl_path)
                        } else {
                            Err(DiscoverError::DownloadFailed)
                        }
                    }
                    _ => Err(DiscoverError::BadData),
                },
                Err(e) => Err(map_download_error(e)),
            };
            match res {
                Ok(path) => {
                    if !verify_optional_sha256(&path, item.meta.sha256.as_deref()) {
                        let _ = fs::remove_file(&path);
                        self.push_event(DiscoverEvent::DownloadError {
                            item_id: item.id,
                            err: DiscoverError::BadData,
                        });
                    } else {
                        self.push_event(DiscoverEvent::DownloadDone {
                            item_id: item.id,
                            path,
                            apply,
                        });
                    }
                }
                Err(err) => self.push_event(DiscoverEvent::DownloadError {
                    item_id: item.id,
                    err,
                }),
            }
            return;
        }

        if let Some(path) = find_existing_download(&dir, &stem, item.is_video) {
            self.push_event(DiscoverEvent::DownloadDone {
                item_id: item.id,
                path,
                apply,
            });
            return;
        }

        let resolved_url = if item.download_url.is_empty() {
            match item.manifest_url.as_deref() {
                Some(murl) => match http_get_bytes(
                    murl,
                    API_HOSTS,
                    &[],
                    MAX_SUCROSE_MANIFEST_BYTES,
                    JSON_TIMEOUT,
                    &self.cancel,
                ) {
                    Ok(bytes) => resolve_sucrose_download_url(murl, &bytes),
                    Err(e) => Err(map_download_error(e)),
                },
                None => Err(DiscoverError::DownloadFailed),
            }
        } else {
            Ok(item.download_url.clone())
        };

        let res = match resolved_url {
            Ok(url) => {
                let (max_bytes, timeout) = if item.is_video {
                    (MAX_VIDEO_BYTES, VIDEO_DOWNLOAD_TIMEOUT)
                } else {
                    (MAX_IMAGE_BYTES, IMAGE_DOWNLOAD_TIMEOUT)
                };
                let dl = if item.meta.custom_feed {
                    http_download_to_file_custom_https(
                        &url,
                        &dir,
                        &stem,
                        item.is_video,
                        max_bytes,
                        timeout,
                        &self.cancel,
                    )
                } else {
                    http_download_to_file(
                        &url,
                        CDN_HOSTS,
                        &[],
                        &dir,
                        &stem,
                        item.is_video,
                        max_bytes,
                        timeout,
                        &self.cancel,
                    )
                };
                dl.map_err(map_download_error)
            }
            Err(e) => Err(e),
        };

        if self.is_cancelled() {
            return;
        }
        match res {
            Ok(path) => {
                if !verify_optional_sha256(&path, item.meta.sha256.as_deref()) {
                    let _ = fs::remove_file(&path);
                    self.push_event(DiscoverEvent::DownloadError {
                        item_id: item.id,
                        err: DiscoverError::BadData,
                    });
                } else {
                    self.push_event(DiscoverEvent::DownloadDone {
                        item_id: item.id,
                        path,
                        apply,
                    });
                }
            }
            Err(err) => self.push_event(DiscoverEvent::DownloadError {
                item_id: item.id,
                err,
            }),
        }
    }
}

pub struct DiscoverWorker {
    tx: Option<Sender<DiscoverCmd>>,
    thumb_queue: ThumbQueue,
    has_thumb_workers: bool,
    events: Arc<Mutex<Vec<DiscoverEvent>>>,
    cancel: Arc<AtomicBool>,
    latest_search_gen: Arc<AtomicU64>,
    exit_state: Arc<ExitState>,
    handles: Vec<JoinHandle<()>>,
}

impl DiscoverWorker {
    pub fn new(notify_hwnd: HWND, notify_msg: u32) -> Self {
        let hwnd_raw = notify_hwnd.0 as isize;
        let (tx, rx) = mpsc::channel::<DiscoverCmd>();
        let events = Arc::new(Mutex::new(Vec::new()));
        let cancel = Arc::new(AtomicBool::new(false));
        let latest_search_gen = Arc::new(AtomicU64::new(0));
        let thumb_queue: ThumbQueue = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
        let exit_state = ExitState::new();
        let notifier = EventNotifier {
            events: Arc::clone(&events),
            hwnd_raw,
            notify_msg,
        };
        let mut handles = Vec::with_capacity(1 + THUMB_WORKER_THREADS);

        let cancel_bg = Arc::clone(&cancel);
        let gen_bg = Arc::clone(&latest_search_gen);
        let exit_bg = Arc::clone(&exit_state);
        let notifier_bg = notifier.clone();
        exit_state.remaining.fetch_add(1, Ordering::AcqRel);
        let main_handle = thread::Builder::new()
            .name("litepaper-discover".into())
            .spawn(move || {
                let _exit = ExitSignal { state: exit_bg };
                let _com = ComGuard::init();

                if let Some(dir) = Config::downloads_dir() {
                    prune_stale_part_files(&dir, STALE_PART_AGE);
                }
                if let Some(dir) = Config::discover_thumb_cache_dir() {
                    prune_stale_part_files(&dir, STALE_PART_AGE);
                }

                let mut state = WorkerState {
                    api_cache: ApiCache::new(),
                    bing_cache: None,
                    apod_cache: None,
                    community_cache: None,
                    sucrose_cache: None,
                    cancel: cancel_bg,
                    latest_search_gen: gen_bg,
                    notifier: notifier_bg,
                };

                while let Ok(cmd) = rx.recv() {
                    if state.is_cancelled() {
                        break;
                    }
                    state.handle_cmd(cmd);
                }
            });
        let tx = match main_handle {
            Ok(h) => {
                handles.push(h);
                Some(tx)
            }
            Err(_) => {
                exit_state.finish_one();
                None
            }
        };

        let mut has_thumb_workers = false;
        for _ in 0..THUMB_WORKER_THREADS {
            let queue_bg = Arc::clone(&thumb_queue);
            let cancel_bg = Arc::clone(&cancel);
            let gen_bg = Arc::clone(&latest_search_gen);
            let exit_bg = Arc::clone(&exit_state);
            let notifier_bg = notifier.clone();
            exit_state.remaining.fetch_add(1, Ordering::AcqRel);
            match thread::Builder::new()
                .name("litepaper-disc-thumb".into())
                .spawn(move || {
                    let _exit = ExitSignal { state: exit_bg };
                    let _com = ComGuard::init();

                    loop {
                        let job = {
                            let (lock, cvar) = &*queue_bg;
                            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                            loop {
                                if cancel_bg.load(Ordering::Acquire) {
                                    return;
                                }
                                if let Some(job) = guard.pop_front() {
                                    break job;
                                }
                                guard = cvar.wait(guard).unwrap_or_else(|p| p.into_inner());
                            }
                        };

                        if cancel_bg.load(Ordering::Acquire) || is_stale_search(&gen_bg, job.gen) {
                            continue;
                        }

                        let frames = if job.w == 0 || job.h == 0 {
                            Vec::new()
                        } else if let Some(ref sh_id) = job.shader_id {
                            find_builtin_shader(sh_id)
                                .and_then(|s| {
                                    let full = build_full_hlsl(s.hlsl);
                                    let n = (job.preview_frames as usize).clamp(1, 8);
                                    render_shader_frames_bgra(
                                        &full,
                                        job.w,
                                        job.h,
                                        n,
                                        ShaderParams::default(),
                                    )
                                })
                                .unwrap_or_default()
                        } else if let (Some(ref strip_url), n) =
                            (&job.preview_strip_url, job.preview_frames)
                        {
                            if n > 1 {
                                fetch_and_split_strip(
                                    strip_url,
                                    n as usize,
                                    job.w,
                                    job.h,
                                    job.custom_feed,
                                    &cancel_bg,
                                )
                                .or_else(|| {
                                    fetch_and_decode_thumb_policy(
                                        &job.url,
                                        job.w,
                                        job.h,
                                        job.custom_feed,
                                        &cancel_bg,
                                    )
                                    .map(|p| vec![p])
                                })
                                .unwrap_or_default()
                            } else {
                                fetch_and_decode_thumb_policy(
                                    &job.url,
                                    job.w,
                                    job.h,
                                    job.custom_feed,
                                    &cancel_bg,
                                )
                                .into_iter()
                                .collect()
                            }
                        } else if job.url.is_empty() {
                            Vec::new()
                        } else {
                            fetch_and_decode_thumb_policy(
                                &job.url,
                                job.w,
                                job.h,
                                job.custom_feed,
                                &cancel_bg,
                            )
                            .into_iter()
                            .collect()
                        };

                        if cancel_bg.load(Ordering::Acquire) || is_stale_search(&gen_bg, job.gen) {
                            continue;
                        }

                        let pixels = frames.first().cloned();
                        notifier_bg.push(DiscoverEvent::ThumbReady {
                            gen: job.gen,
                            item_id: job.item_id,
                            source: job.source,
                            w: job.w,
                            h: job.h,
                            pixels,
                            frames,
                        });
                    }
                }) {
                Ok(h) => {
                    has_thumb_workers = true;
                    handles.push(h);
                }
                Err(_) => {
                    exit_state.finish_one();
                }
            }
        }

        Self {
            tx,
            thumb_queue,
            has_thumb_workers,
            events,
            cancel,
            latest_search_gen,
            exit_state,
            handles,
        }
    }

    pub fn set_search_gen(&self, gen: u64) {
        self.latest_search_gen.store(gen, Ordering::Release);
        let (lock, _) = &*self.thumb_queue;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        guard.retain(|j| j.gen == gen);
    }

    pub fn send(&self, cmd: DiscoverCmd) {
        match cmd {
            DiscoverCmd::FetchThumb {
                gen,
                item_id,
                source,
                url,
                w,
                h,
                shader_id,
                preview_strip_url,
                preview_frames,
                custom_feed,
            } => {
                if !self.has_thumb_workers || is_stale_search(&self.latest_search_gen, gen) {
                    return;
                }
                let (lock, cvar) = &*self.thumb_queue;
                let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                guard.push_back(ThumbJob {
                    gen,
                    item_id,
                    source,
                    url,
                    w,
                    h,
                    shader_id,
                    preview_strip_url,
                    preview_frames,
                    custom_feed,
                });
                cvar.notify_one();
            }
            DiscoverCmd::Search { gen, .. } => {
                let Some(tx) = &self.tx else {
                    return;
                };
                self.latest_search_gen.store(gen, Ordering::Release);
                {
                    let (lock, _) = &*self.thumb_queue;
                    let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                    guard.retain(|j| j.gen == gen);
                }
                let _ = tx.send(cmd);
            }
            DiscoverCmd::Download { .. } => {
                let Some(tx) = &self.tx else {
                    return;
                };
                let _ = tx.send(cmd);
            }
        }
    }

    pub fn drain_events(&self) -> Vec<DiscoverEvent> {
        let mut guard = self.events.lock().unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *guard)
    }
}

impl Drop for DiscoverWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        {
            let (lock, cvar) = &*self.thumb_queue;
            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            guard.clear();
            cvar.notify_all();
        }
        self.tx.take();

        if !self.handles.is_empty() {
            let guard = self
                .exit_state
                .lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let (guard, _) = self
                .exit_state
                .cvar
                .wait_timeout_while(guard, WORKER_EXIT_WAIT, |_| {
                    self.exit_state.remaining.load(Ordering::Acquire) > 0
                })
                .unwrap_or_else(|p| p.into_inner());
            let all_exited = self.exit_state.remaining.load(Ordering::Acquire) == 0;
            drop(guard);
            if all_exited {
                for handle in self.handles.drain(..) {
                    let _ = handle.join();
                }
            }
        }
    }
}

pub fn fnv64(s: &str) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = FNV_OFFSET;
    for &b in s.as_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn is_hidden_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{FEFF}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

pub fn sanitize_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_TITLE_CHARS * 4));
    let mut pending_space = false;
    let mut count = 0usize;

    for c in raw.chars() {
        if is_hidden_format_char(c) {
            continue;
        }
        if c.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if c.is_control() {
            continue;
        }
        if pending_space {
            if count >= MAX_TITLE_CHARS {
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= MAX_TITLE_CHARS {
            break;
        }
        out.push(c);
        count += 1;
    }

    out.trim_end().to_string()
}

pub fn sanitize_query(raw: &str) -> String {
    let filtered: String = raw.chars().filter(|&c| !c.is_control()).collect();
    filtered
        .trim()
        .chars()
        .take(MAX_QUERY_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn hub_page_to_api(hub_page: u32) -> (u32, usize) {
    let page = hub_page.max(1);
    let api_page = (page - 1) / HUB_PAGES_PER_API_PAGE + 1;
    let slice_idx = ((page - 1) % HUB_PAGES_PER_API_PAGE) as usize;
    (api_page, slice_idx)
}

fn slice_hub_page(
    items: &[DiscoverItem],
    slice_idx: usize,
    api_has_more: bool,
) -> (Vec<DiscoverItem>, bool) {
    let start = slice_idx.saturating_mul(ITEMS_PER_HUB_PAGE);
    if start >= items.len() {
        return (Vec::new(), false);
    }
    let end = start.saturating_add(ITEMS_PER_HUB_PAGE).min(items.len());
    let sliced = items[start..end].to_vec();
    let last_slice = (HUB_PAGES_PER_API_PAGE as usize).saturating_sub(1);
    let has_more = end < items.len() || (slice_idx == last_slice && api_has_more);
    (sliced, has_more)
}

fn download_stem(source: DiscoverSource, id_or_url: &str) -> String {
    format!("{}-{:016x}", source.as_str(), fnv64(id_or_url))
}

fn non_empty_file(path: &Path) -> bool {
    path.is_file() && fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false)
}

fn find_existing_download(dir: &Path, stem: &str, is_video: bool) -> Option<PathBuf> {
    let exts = if is_video { VIDEO_EXTS } else { IMAGE_EXTS };
    exts.iter()
        .map(|ext| dir.join(format!("{stem}.{ext}")))
        .find(|p| non_empty_file(p))
}

/// Returns the local downloaded path for a remote Workshop/Discover item if already installed.
pub fn find_installed_path(item: &DiscoverItem) -> Option<PathBuf> {
    if item.meta.shader_id.is_some() {
        return None;
    }
    let key = if !item.id.is_empty() {
        item.id.as_str()
    } else if let Some(m) = item.manifest_url.as_deref() {
        m
    } else {
        item.download_url.as_str()
    };
    let stem = download_stem(item.source, key);
    if item.meta.kind == WorkshopKind::Shader {
        let dir = Config::shaders_dir()?;
        let p = dir.join(format!("{stem}.hlsl"));
        non_empty_file(&p).then_some(p)
    } else {
        let dir = Config::downloads_dir()?;
        find_existing_download(&dir, &stem, item.is_video)
    }
}

fn prune_stale_part_files(dir: &Path, max_age: Duration) {
    if ensure_safe_dir(dir).is_err() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".part") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .unwrap_or_default();
        if meta.is_file() && age > max_age {
            let _ = fs::remove_file(&path);
        }
    }
}

fn evict_thumb_cache(dir: &Path, incoming_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str())?;
            if !name.to_ascii_lowercase().ends_with(".img") {
                return None;
            }
            let meta = entry.metadata().ok()?;
            meta.is_file()
                .then(|| (path, meta.len(), meta.modified().unwrap_or(UNIX_EPOCH)))
        })
        .collect();

    files.sort_by_key(|(_, _, modified)| *modified);
    let mut count = files.len();
    let mut total_bytes: u64 = files.iter().map(|(_, len, _)| *len).sum();
    let max_files = MAX_THUMB_CACHE_FILES.saturating_sub(1);
    let max_bytes = MAX_THUMB_CACHE_BYTES.saturating_sub(incoming_bytes);

    for (path, len, _) in files {
        if count <= max_files && total_bytes <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            count = count.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
}

fn verify_optional_sha256(path: &Path, expected: Option<&str>) -> bool {
    let Some(exp) = expected else {
        return true;
    };
    sha256_file_hex(path)
        .map(|actual| actual.eq_ignore_ascii_case(exp))
        .unwrap_or(false)
}

fn fetch_and_split_strip(
    url: &str,
    frame_count: usize,
    frame_w: u32,
    frame_h: u32,
    custom_feed: bool,
    cancel: &AtomicBool,
) -> Option<Vec<Vec<u8>>> {
    let n = frame_count.clamp(2, 12);
    let total_w = frame_w.saturating_mul(n as u32);
    let dir = Config::discover_thumb_cache_dir()?;
    ensure_safe_dir(&dir).ok()?;
    let cache_path = dir.join(format!("{:016x}.img", fnv64(url)));
    if !non_empty_file(&cache_path) {
        let bytes = if custom_feed {
            http_get_bytes_custom_https(url, MAX_THUMB_BYTES, THUMB_TIMEOUT, cancel).ok()?
        } else {
            http_get_bytes(url, CDN_HOSTS, &[], MAX_THUMB_BYTES, THUMB_TIMEOUT, cancel).ok()?
        };
        if cancel.load(Ordering::Acquire) || detect_media_ext(&bytes, false).is_none() {
            return None;
        }
        evict_thumb_cache(&dir, bytes.len() as u64);
        write_bytes_atomic(&cache_path, &bytes).ok()?;
    }
    let strip = load_media_thumb_bgra(&cache_path, total_w, frame_h)?;
    let strip_stride = (total_w as usize) * 4;
    let frame_row = (frame_w as usize) * 4;
    let mut frames = Vec::with_capacity(n);
    for fi in 0..n {
        let mut fbuf = vec![0u8; frame_row * frame_h as usize];
        let x_off = fi * frame_row;
        for y in 0..frame_h as usize {
            let src = &strip[y * strip_stride + x_off..y * strip_stride + x_off + frame_row];
            let dst = &mut fbuf[y * frame_row..(y + 1) * frame_row];
            dst.copy_from_slice(src);
        }
        frames.push(fbuf);
    }
    Some(frames)
}

fn fetch_and_decode_thumb_policy(
    url: &str,
    w: u32,
    h: u32,
    custom_feed: bool,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    let dir = Config::discover_thumb_cache_dir()?;
    ensure_safe_dir(&dir).ok()?;
    let cache_path = dir.join(format!("{:016x}.img", fnv64(url)));

    if non_empty_file(&cache_path) {
        if let Some(pixels) = load_media_thumb_bgra(&cache_path, w, h) {
            return Some(pixels);
        }
        let _ = fs::remove_file(&cache_path);
    }
    if cancel.load(Ordering::Acquire) {
        return None;
    }

    let bytes = if custom_feed {
        http_get_bytes_custom_https(url, MAX_THUMB_BYTES, THUMB_TIMEOUT, cancel).ok()?
    } else {
        http_get_bytes(url, CDN_HOSTS, &[], MAX_THUMB_BYTES, THUMB_TIMEOUT, cancel).ok()?
    };
    if cancel.load(Ordering::Acquire) || detect_media_ext(&bytes, false).is_none() {
        return None;
    }

    evict_thumb_cache(&dir, bytes.len() as u64);
    if write_bytes_atomic(&cache_path, &bytes).is_err() {
        return None;
    }

    let pixels = load_media_thumb_bgra(&cache_path, w, h);
    if pixels.is_none() {
        let _ = fs::remove_file(&cache_path);
    }
    pixels
}

fn map_search_error(err: HttpError, has_key: bool) -> DiscoverError {
    match err {
        HttpError::RateLimited | HttpError::HttpStatus(429) => DiscoverError::RateLimited,
        HttpError::HttpStatus(401) => DiscoverError::NeedKey,
        HttpError::HttpStatus(403) if has_key => DiscoverError::NeedKey,
        HttpError::BadContent => DiscoverError::BadData,
        _ => DiscoverError::Network,
    }
}

fn map_download_error(err: HttpError) -> DiscoverError {
    match err {
        HttpError::RateLimited | HttpError::HttpStatus(429) => DiscoverError::RateLimited,
        _ => DiscoverError::DownloadFailed,
    }
}

fn upgrade_https_and_encode(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let upgraded = if without_frag
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
    {
        format!("https://{}", &without_frag[7..])
    } else if without_frag
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
    {
        format!("https://{}", &without_frag[8..])
    } else {
        without_frag.to_string()
    };
    encode_url_path_spaces(&upgraded)
}

fn url_path_without_query_lower(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    url[..end].to_ascii_lowercase()
}

fn is_supported_nasa_image_url(url: &str) -> bool {
    let path = url_path_without_query_lower(url);
    path.ends_with(".jpg") || path.ends_with(".jpeg") || path.ends_with(".png")
}

fn non_empty_str<'a>(obj: &'a JsonValue, key: &str) -> Option<&'a str> {
    obj.get(key)
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn fetch_json(
    url: &str,
    extra_headers: &[(&str, &str)],
    has_key: bool,
    cancel: &AtomicBool,
) -> Result<JsonValue, DiscoverError> {
    let bytes = http_get_bytes(
        url,
        API_HOSTS,
        extra_headers,
        MAX_JSON_BYTES,
        JSON_TIMEOUT,
        cancel,
    )
    .map_err(|e| map_search_error(e, has_key))?;
    parse_json(&bytes).map_err(|_| DiscoverError::BadData)
}

#[allow(clippy::too_many_arguments)]
fn apply_paginated_result(
    api_cache: &mut ApiCache,
    key: CacheKey,
    cached: Option<(Vec<DiscoverItem>, bool)>,
    fetched: Option<Result<(Vec<DiscoverItem>, bool), DiscoverError>>,
    skip: bool,
    any_ok: &mut bool,
    first_err: &mut Option<DiscoverError>,
    has_more: &mut bool,
    lists: &mut Vec<Vec<DiscoverItem>>,
) {
    if let Some((items, more)) = cached {
        if !skip {
            *any_ok = true;
            *has_more |= more;
        }
        if !items.is_empty() {
            lists.push(items);
        }
    } else if let Some(res) = fetched {
        match res {
            Ok((items, more)) => {
                *any_ok = true;
                *has_more |= more;
                api_cache.insert(key, items.clone(), more, DEFAULT_CACHE_TTL);
                if !items.is_empty() {
                    lists.push(items);
                }
            }
            Err(err) if first_err.is_none() => *first_err = Some(err),
            Err(_) => {}
        }
    }
}

fn apply_daily_result(
    cache: &mut Option<ListCache>,
    cached: Option<Vec<DiscoverItem>>,
    fetched: Option<Result<Vec<SearchableEntry>, DiscoverError>>,
    clean_query: &str,
    any_ok: &mut bool,
    first_err: &mut Option<DiscoverError>,
    lists: &mut Vec<Vec<DiscoverItem>>,
) {
    if let Some(items) = cached {
        *any_ok = true;
        if !items.is_empty() {
            lists.push(items);
        }
    } else if let Some(res) = fetched {
        match res {
            Ok(entries) => {
                *any_ok = true;
                let items = filter_searchable_entries(&entries, clean_query);
                *cache = Some(ListCache {
                    entries,
                    fetched_at: Instant::now(),
                });
                if !items.is_empty() {
                    lists.push(items);
                }
            }
            Err(err) if first_err.is_none() => *first_err = Some(err),
            Err(_) => {}
        }
    }
}

fn encode_uri_path_segment(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for b in seg.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(b as char);
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

fn encode_uri_rel_path(rel: &str) -> Option<String> {
    let trimmed = rel.trim().trim_matches('/');
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        parts.push(encode_uri_path_segment(seg));
    }
    Some(parts.join("/"))
}

fn trim_sucrose_suffix(name: &str) -> &str {
    if let Some((prefix, suffix)) = name.rsplit_once('-') {
        if !prefix.is_empty() && !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            return prefix;
        }
    }
    name
}

fn map_sucrose_category(cat: &str) -> WorkshopCategory {
    match cat {
        "Anime" | "Animation" | "Cartoon and Comics" | "Cute" | "Kids and Cartoon" => {
            WorkshopCategory::Anime
        }
        "Game" | "Science Fiction" | "Technology" | "Retro" | "Vehicles" | "Superheroes"
        | "War" | "Horror" => WorkshopCategory::Cyberpunk,
        "Galaxy" | "Space" | "Sky" | "Time" => WorkshopCategory::Space,
        "Nature"
        | "Landscape"
        | "Animals"
        | "Enchanted Forests"
        | "Seasons"
        | "Underwater and Marine" => WorkshopCategory::Nature,
        "Cities and Places"
        | "Architecture and Buildings"
        | "Lifestyle"
        | "Music"
        | "Tavern"
        | "Temple"
        | "Holidays"
        | "Love" => WorkshopCategory::Lofi,
        "Minimalist" | "Black and White" | "System" | "Software" => WorkshopCategory::Minimal,
        "Abstract" | "Artworks" | "Colorful" | "Dynamic" | "Fantasy" | "Geometric Patterns"
        | "Pixel Art" => WorkshopCategory::Abstract,
        _ => WorkshopCategory::All,
    }
}

fn is_safe_single_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 180
        && name != "."
        && name != ".."
        && !name.contains("..")
        && !name
            .bytes()
            .any(|b| matches!(b, b'/' | b'\\' | b':' | b'?' | b'#' | b'\0'..=0x1F | 0x7F))
}

fn parse_sucrose_store_json(bytes: &[u8]) -> Result<Vec<SearchableEntry>, DiscoverError> {
    let root = parse_json(bytes).map_err(|_| DiscoverError::BadData)?;
    let categories = root
        .get("Categories")
        .and_then(|v| v.as_object())
        .ok_or(DiscoverError::BadData)?;

    const PRIORITY: &[&str] = &[
        "Anime",
        "Game",
        "Galaxy",
        "Space",
        "Abstract",
        "Fantasy",
        "Landscape",
        "Nature",
        "Pixel Art",
        "Retro",
        "Science Fiction",
        "Cities and Places",
        "Animals",
        "Underwater and Marine",
    ];

    let mut prio_buckets: Vec<Vec<SearchableEntry>> =
        (0..PRIORITY.len()).map(|_| Vec::new()).collect();
    let mut other_buckets: Vec<Vec<SearchableEntry>> = Vec::new();

    for (cat_name, cat_obj) in categories {
        if cat_name.eq_ignore_ascii_case("Ambience") {
            continue;
        }
        let Some(wps) = cat_obj.get("Wallpapers").and_then(|v| v.as_object()) else {
            continue;
        };
        let mapped_cat = map_sucrose_category(cat_name);
        let mut bucket = Vec::new();
        for (wp_name, wp_obj) in wps {
            if wp_obj
                .get("Adult")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                continue;
            }
            let Some(src_rel) = wp_obj.get("Source").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(enc_src) = encode_uri_rel_path(src_rel) else {
                continue;
            };
            let Some(cover_file) = wp_obj.get("Cover").and_then(|v| v.as_str()) else {
                continue;
            };
            if !is_safe_single_filename(cover_file) || !is_safe_single_filename(wp_name) {
                continue;
            }
            let folder_url = format!(
                "{SUCROSE_RAW_BASE}/{enc_src}/{}",
                encode_uri_path_segment(wp_name)
            );
            let thumb_url = format!("{folder_url}/{}", encode_uri_path_segment(cover_file));
            let manifest_url = format!("{folder_url}/SucroseInfo.json");
            let title = sanitize_title(trim_sucrose_suffix(wp_name));
            if title.is_empty() {
                continue;
            }
            let id = format!("sc-{:016x}", fnv64(&format!("{cat_name}/{wp_name}")));
            let author = sanitize_title(cat_name);
            let haystack = format!(
                "{} {} {} video live animated",
                title.to_lowercase(),
                cat_name.to_lowercase(),
                mapped_cat.as_str()
            );
            bucket.push(SearchableEntry {
                item: DiscoverItem {
                    id,
                    source: DiscoverSource::Video,
                    title,
                    thumb_url,
                    download_url: String::new(),
                    manifest_url: Some(manifest_url),
                    is_video: true,
                    width: 1920,
                    height: 1080,
                    meta: WorkshopMeta {
                        kind: WorkshopKind::Video,
                        category: mapped_cat,
                        author,
                        tags: vec![cat_name.to_lowercase(), "live".into(), "video".into()],
                        fps: 60,
                        size_bytes: 0,
                        shader_id: None,
                        preview_strip_url: None,
                        preview_frames: 0,
                        sha256: None,
                        custom_feed: false,
                    },
                },
                haystack,
            });
        }
        if bucket.is_empty() {
            continue;
        }
        if let Some(pidx) = PRIORITY
            .iter()
            .position(|p| p.eq_ignore_ascii_case(cat_name))
        {
            prio_buckets[pidx].extend(bucket);
        } else {
            other_buckets.push(bucket);
        }
    }

    let mut all_buckets: Vec<Vec<SearchableEntry>> = prio_buckets
        .into_iter()
        .filter(|b| !b.is_empty())
        .chain(other_buckets)
        .collect();

    // Round-robin interleave across categories so page 1 immediately spans Anime, Game, Space, etc.
    let mut out = Vec::new();
    let max_len = all_buckets.iter().map(|b| b.len()).max().unwrap_or(0);
    for idx in 0..max_len {
        for b in &mut all_buckets {
            if idx < b.len() {
                out.push(b[idx].clone());
            }
        }
    }
    Ok(out)
}

fn resolve_sucrose_download_url(manifest_url: &str, bytes: &[u8]) -> Result<String, DiscoverError> {
    let root = parse_json(bytes).map_err(|_| DiscoverError::BadData)?;
    let wp_type = root
        .get("Type")
        .and_then(|v| v.as_u64())
        .ok_or(DiscoverError::BadData)?;
    if wp_type != 3 {
        return Err(DiscoverError::BadData);
    }
    let src_file = root
        .get("Source")
        .and_then(|v| v.as_str())
        .ok_or(DiscoverError::BadData)?
        .trim();
    if !is_safe_single_filename(src_file) {
        return Err(DiscoverError::BadData);
    }
    let lower = src_file.to_ascii_lowercase();
    if !(lower.ends_with(".mp4") || lower.ends_with(".webm") || lower.ends_with(".mov")) {
        return Err(DiscoverError::BadData);
    }
    let (folder, _) = manifest_url
        .rsplit_once('/')
        .ok_or(DiscoverError::BadData)?;
    if !folder.starts_with(SUCROSE_RAW_BASE) {
        return Err(DiscoverError::BadData);
    }
    Ok(format!("{folder}/{}", encode_uri_path_segment(src_file)))
}

fn filter_searchable_entries(entries: &[SearchableEntry], clean_query: &str) -> Vec<DiscoverItem> {
    let needle = clean_query.to_lowercase();
    entries
        .iter()
        .filter(|e| needle.is_empty() || e.haystack.contains(&needle))
        .map(|e| e.item.clone())
        .collect()
}

fn slice_list_page(
    filtered: &[DiscoverItem],
    page: u32,
    page_size: usize,
) -> (Vec<DiscoverItem>, bool) {
    let step = page_size.max(1);
    let start = (page.saturating_sub(1) as usize).saturating_mul(step);
    if start >= filtered.len() {
        return (Vec::new(), false);
    }
    let end = start.saturating_add(step).min(filtered.len());
    (filtered[start..end].to_vec(), end < filtered.len())
}

fn interleave_round_robin(lists: Vec<Vec<DiscoverItem>>, limit: usize) -> Vec<DiscoverItem> {
    let mut iters: Vec<std::vec::IntoIter<DiscoverItem>> =
        lists.into_iter().map(IntoIterator::into_iter).collect();
    let mut out = Vec::with_capacity(limit);
    let mut seen_ids: HashSet<String> = HashSet::new();

    loop {
        if out.len() >= limit {
            break;
        }
        let mut progressed = false;
        for iter in &mut iters {
            for item in iter.by_ref() {
                if seen_ids.insert(item.id.clone()) {
                    out.push(item);
                    progressed = true;
                    break;
                }
            }
            if out.len() >= limit {
                break;
            }
        }
        if !progressed {
            break;
        }
    }

    out
}

fn wallhaven_sorting(query: &str, sort: WallhavenSort) -> &'static str {
    if !query.is_empty() && sort == WallhavenSort::Toplist {
        "relevance"
    } else {
        sort.as_param()
    }
}

fn fetch_bing_archive(cancel: &AtomicBool) -> Result<Vec<SearchableEntry>, DiscoverError> {
    let mut merged: Vec<SearchableEntry> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut any_ok = false;
    let mut first_err = None;

    for url in BING_ARCHIVE_URLS {
        if cancel.load(Ordering::Acquire) {
            return Err(DiscoverError::Network);
        }
        let parsed = fetch_json(url, &[], false, cancel).and_then(|j| parse_bing_images(&j));
        match parsed {
            Ok(entries) => {
                any_ok = true;
                for (dedup_keys, entry) in entries {
                    if dedup_keys.iter().any(|k| seen_keys.contains(k)) {
                        continue;
                    }
                    seen_keys.extend(dedup_keys);
                    merged.push(entry);
                }
            }
            Err(err) if first_err.is_none() => first_err = Some(err),
            Err(_) => {}
        }
    }

    if any_ok {
        Ok(merged)
    } else {
        Err(first_err.unwrap_or(DiscoverError::Network))
    }
}

fn fetch_apod(cancel: &AtomicBool) -> Result<Vec<SearchableEntry>, DiscoverError> {
    parse_apod(&fetch_json(APOD_API_URL, &[], false, cancel)?)
}

fn parse_apod(json: &JsonValue) -> Result<Vec<SearchableEntry>, DiscoverError> {
    let arr = json.as_array().ok_or(DiscoverError::BadData)?;
    let mut out = Vec::with_capacity(arr.len());
    let mut seen: HashSet<String> = HashSet::new();

    for entry in arr {
        let media_type = non_empty_str(entry, "media_type").unwrap_or("");
        if !media_type.eq_ignore_ascii_case("image") {
            continue;
        }
        let Some(hdurl_raw) = non_empty_str(entry, "hdurl") else {
            continue;
        };
        let hdurl = upgrade_https_and_encode(hdurl_raw);
        let allowed_prefix = hdurl
            .get(..APOD_ALLOWED_PREFIX.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(APOD_ALLOWED_PREFIX));
        if !allowed_prefix || !seen.insert(hdurl.clone()) {
            continue;
        }
        let date = non_empty_str(entry, "date").unwrap_or("");
        let id = if !date.is_empty() {
            format!("apod-{date}")
        } else {
            format!("apod-{:016x}", fnv64(&hdurl))
        };
        let title_raw = entry.get("title").and_then(JsonValue::as_str).unwrap_or("");
        let explanation_raw = entry
            .get("explanation")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        let title_fallback = if !date.is_empty() { date } else { "NASA APOD" };
        let title = sanitize_title(if title_raw.trim().is_empty() {
            title_fallback
        } else {
            title_raw
        });
        let haystack = format!("{title_raw} {explanation_raw}").to_lowercase();

        out.push(SearchableEntry {
            haystack,
            item: DiscoverItem {
                id,
                source: DiscoverSource::Apod,
                title,
                thumb_url: hdurl.clone(),
                download_url: hdurl,
                manifest_url: None,
                is_video: false,
                width: 0,
                height: 0,
                meta: WorkshopMeta {
                    kind: WorkshopKind::Image,
                    category: WorkshopCategory::Space,
                    author: "NASA APOD".to_string(),
                    ..Default::default()
                },
            },
        });
    }

    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn fetch_source_page(
    source: DiscoverSource,
    query: &str,
    api_page: u32,
    sort: WallhavenSort,
    cat: WallhavenCat,
    wallhaven_key: &str,
    pixabay_key: &str,
    cancel: &AtomicBool,
) -> Result<(Vec<DiscoverItem>, bool), DiscoverError> {
    match source {
        DiscoverSource::All | DiscoverSource::Bing | DiscoverSource::Apod => {
            Err(DiscoverError::BadData)
        }
        DiscoverSource::Nasa => {
            let q = if query.is_empty() {
                NASA_DEFAULT_IMAGE_QUERY
            } else {
                query
            };
            let url = format!(
                "https://images-api.nasa.gov/search?q={}&media_type=image&page={}&page_size={}",
                percent_encode(q),
                api_page,
                API_PAGE_SIZE
            );
            parse_nasa_images(&fetch_json(&url, &[], false, cancel)?, api_page)
        }
        DiscoverSource::Wallhaven => {
            let sorting = wallhaven_sorting(query, sort);
            let url = format!(
                "https://wallhaven.cc/api/v1/search?q={}&categories={}&purity=100&sorting={}&ratios=16x9,16x10&atleast=1920x1080&page={}",
                percent_encode(query),
                cat.as_bits(),
                sorting,
                api_page
            );
            let has_key = !wallhaven_key.is_empty();
            let header_pair = [("X-API-Key", wallhaven_key)];
            let headers: &[(&str, &str)] = if has_key { &header_pair } else { &[] };
            parse_wallhaven(&fetch_json(&url, headers, has_key, cancel)?)
        }
        DiscoverSource::Video if !pixabay_key.is_empty() => {
            let q = if query.is_empty() {
                PIXABAY_DEFAULT_VIDEO_QUERY
            } else {
                query
            };
            // Never log this URL or include the key in any error value.
            let url = format!(
                "https://pixabay.com/api/videos/?key={}&q={}&per_page={}&page={}&safesearch=true&video_type=all",
                percent_encode(pixabay_key),
                percent_encode(q),
                API_PAGE_SIZE,
                api_page
            );
            parse_pixabay_videos(&fetch_json(&url, &[], true, cancel)?, api_page)
        }
        DiscoverSource::Video => Ok((Vec::new(), false)),
        DiscoverSource::Wiki => {
            let is_search = !query.is_empty();
            let url = if is_search {
                let offset = api_page.saturating_sub(1).saturating_mul(API_PAGE_SIZE);
                let expr = format!("{query} filetype:bitmap filew:>=1920 fileh:>=1080");
                format!(
                    "https://commons.wikimedia.org/w/api.php?action=query&generator=search&gsrnamespace=6&gsrsearch={}&gsrlimit={}&gsroffset={}&prop=imageinfo&iiprop=url|size|mime&iiurlwidth=500&format=json&formatversion=2",
                    percent_encode(&expr),
                    API_PAGE_SIZE,
                    offset
                )
            } else {
                format!(
                    "https://commons.wikimedia.org/w/api.php?action=query&generator=categorymembers&gcmtitle=Category:Commons_featured_widescreen_desktop_backgrounds&gcmtype=file&gcmsort=timestamp&gcmdir=descending&gcmlimit={}&prop=imageinfo&iiprop=url|size|mime&iiurlwidth=500&format=json&formatversion=2",
                    API_PAGE_SIZE
                )
            };
            parse_wiki(&fetch_json(&url, &[], false, cancel)?, is_search)
        }
        DiscoverSource::Shader | DiscoverSource::Community => Ok((Vec::new(), false)),
    }
}

fn is_valid_bing_urlbase(urlbase: &str) -> bool {
    urlbase.starts_with("/th?id=")
        && !urlbase
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '#' | '@'))
}

fn parse_bing_images(
    json: &JsonValue,
) -> Result<Vec<(Vec<String>, SearchableEntry)>, DiscoverError> {
    let images = json
        .get("images")
        .and_then(JsonValue::as_array)
        .ok_or(DiscoverError::BadData)?;

    let mut out = Vec::with_capacity(images.len());
    let mut seen: HashSet<String> = HashSet::new();

    for img in images {
        let Some(urlbase) = img.get("urlbase").and_then(JsonValue::as_str) else {
            continue;
        };
        if !is_valid_bing_urlbase(urlbase) {
            continue;
        }
        let startdate = non_empty_str(img, "startdate").unwrap_or("");
        let hsh = non_empty_str(img, "hsh").unwrap_or("");
        let urlbase_lower = urlbase.to_ascii_lowercase();

        let mut dedup_keys = Vec::with_capacity(3);
        if !startdate.is_empty() {
            dedup_keys.push(format!("d:{startdate}"));
        }
        if !hsh.is_empty() {
            dedup_keys.push(format!("h:{}", hsh.to_ascii_lowercase()));
        }
        dedup_keys.push(format!("u:{urlbase_lower}"));
        if dedup_keys.iter().any(|k| seen.contains(k)) {
            continue;
        }
        seen.extend(dedup_keys.iter().cloned());

        let title_raw = img.get("title").and_then(JsonValue::as_str).unwrap_or("");
        let copyright_raw = img
            .get("copyright")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        let title = sanitize_title(if title_raw.trim().is_empty() {
            copyright_raw
        } else {
            title_raw
        });
        let haystack = format!("{title_raw} {copyright_raw}").to_lowercase();
        let id = if !startdate.is_empty() {
            format!("bing-{startdate}")
        } else if !hsh.is_empty() {
            format!("bing-{}", hsh.to_ascii_lowercase())
        } else {
            format!("bing-{:016x}", fnv64(&urlbase_lower))
        };

        out.push((
            dedup_keys,
            SearchableEntry {
                haystack,
                item: DiscoverItem {
                    id,
                    source: DiscoverSource::Bing,
                    title,
                    thumb_url: format!(
                        "https://www.bing.com{urlbase}_UHD.jpg&w=384&h=216&rs=1&c=4"
                    ),
                    download_url: format!("https://www.bing.com{urlbase}_UHD.jpg"),
                    manifest_url: None,
                    is_video: false,
                    width: 0,
                    height: 0,
                    meta: WorkshopMeta {
                        kind: WorkshopKind::Image,
                        category: WorkshopCategory::Nature,
                        author: "Bing Daily".to_string(),
                        ..Default::default()
                    },
                },
            },
        ));
    }

    Ok(out)
}

fn nasa_has_next_page(collection: &JsonValue, api_page: u32) -> bool {
    api_page < NASA_MAX_API_PAGE
        && collection
            .get("links")
            .and_then(JsonValue::as_array)
            .is_some_and(|links| {
                links
                    .iter()
                    .any(|l| l.get("rel").and_then(JsonValue::as_str) == Some("next"))
            })
}

fn pick_nasa_thumb_url(links: &[JsonValue]) -> Option<String> {
    let preview = links
        .iter()
        .find(|l| l.get("rel").and_then(JsonValue::as_str) == Some("preview"))
        .and_then(|l| non_empty_str(l, "href"));
    let fallback = links
        .iter()
        .find(|l| l.get("render").and_then(JsonValue::as_str) == Some("image"))
        .and_then(|l| non_empty_str(l, "href"));
    preview.or(fallback).map(upgrade_https_and_encode)
}

fn pick_nasa_image_download(links: &[JsonValue]) -> Option<(String, u32, u32)> {
    let find_rel = |rel: &str| {
        links.iter().find(|l| {
            l.get("rel").and_then(JsonValue::as_str) == Some(rel)
                && non_empty_str(l, "href").is_some_and(is_supported_nasa_image_url)
        })
    };
    let chosen = find_rel("canonical").or_else(|| find_rel("alternate"))?;
    let href = non_empty_str(chosen, "href")?;
    let w = chosen.get("width").and_then(JsonValue::as_u32).unwrap_or(0);
    let h = chosen
        .get("height")
        .and_then(JsonValue::as_u32)
        .unwrap_or(0);
    Some((upgrade_https_and_encode(href), w, h))
}

fn parse_nasa_images(
    json: &JsonValue,
    api_page: u32,
) -> Result<(Vec<DiscoverItem>, bool), DiscoverError> {
    let collection = json.get("collection").ok_or(DiscoverError::BadData)?;
    let items_arr = collection
        .get("items")
        .and_then(JsonValue::as_array)
        .ok_or(DiscoverError::BadData)?;
    let has_more = nasa_has_next_page(collection, api_page);

    let mut out = Vec::with_capacity(items_arr.len());
    for entry in items_arr {
        let Some(data0) = entry
            .get("data")
            .and_then(JsonValue::as_array)
            .and_then(|a| a.first())
        else {
            continue;
        };
        let Some(nasa_id) = non_empty_str(data0, "nasa_id") else {
            continue;
        };
        let Some(links) = entry.get("links").and_then(JsonValue::as_array) else {
            continue;
        };
        let Some((download_url, link_w, link_h)) = pick_nasa_image_download(links) else {
            continue;
        };
        let width = if link_w > 0 {
            link_w
        } else {
            data0.get("width").and_then(JsonValue::as_u32).unwrap_or(0)
        };
        let height = if link_h > 0 {
            link_h
        } else {
            data0.get("height").and_then(JsonValue::as_u32).unwrap_or(0)
        };
        if width > 0 && height > 0 && height > width {
            continue;
        }
        let title = sanitize_title(
            data0
                .get("title")
                .and_then(JsonValue::as_str)
                .unwrap_or(nasa_id),
        );

        out.push(DiscoverItem {
            id: format!("nasa-{nasa_id}"),
            source: DiscoverSource::Nasa,
            title,
            thumb_url: pick_nasa_thumb_url(links).unwrap_or_default(),
            download_url,
            manifest_url: None,
            is_video: false,
            width,
            height,
            meta: WorkshopMeta {
                kind: WorkshopKind::Image,
                category: WorkshopCategory::Space,
                author: "NASA".to_string(),
                ..Default::default()
            },
        });
    }

    Ok((out, has_more))
}

fn parse_wallhaven(json: &JsonValue) -> Result<(Vec<DiscoverItem>, bool), DiscoverError> {
    if json.get("error").is_some() {
        return Err(DiscoverError::BadData);
    }
    let data = json
        .get("data")
        .and_then(JsonValue::as_array)
        .ok_or(DiscoverError::BadData)?;

    let mut out = Vec::with_capacity(data.len());
    for entry in data {
        let (Some(id), Some(path)) = (non_empty_str(entry, "id"), non_empty_str(entry, "path"))
        else {
            continue;
        };
        let thumb_url = entry
            .get("thumbs")
            .and_then(|t| non_empty_str(t, "large").or_else(|| non_empty_str(t, "small")))
            .unwrap_or("")
            .to_string();
        let width = entry
            .get("dimension_x")
            .and_then(JsonValue::as_u32)
            .unwrap_or(0);
        let height = entry
            .get("dimension_y")
            .and_then(JsonValue::as_u32)
            .unwrap_or(0);
        let res = non_empty_str(entry, "resolution")
            .map(str::to_string)
            .unwrap_or_else(|| {
                if width > 0 && height > 0 {
                    format!("{width}x{height}")
                } else {
                    String::new()
                }
            });
        let title = if res.is_empty() {
            sanitize_title(id)
        } else {
            sanitize_title(&format!("{id} · {}", res.replace('x', "×")))
        };

        let wh_cat = entry
            .get("category")
            .and_then(JsonValue::as_str)
            .map(|c| {
                if c.eq_ignore_ascii_case("anime") {
                    WorkshopCategory::Anime
                } else {
                    WorkshopCategory::All
                }
            })
            .unwrap_or(WorkshopCategory::All);
        let size_bytes = entry
            .get("file_size")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);

        out.push(DiscoverItem {
            id: format!("wh-{id}"),
            source: DiscoverSource::Wallhaven,
            title,
            thumb_url,
            download_url: path.to_string(),
            manifest_url: None,
            is_video: false,
            width,
            height,
            meta: WorkshopMeta {
                kind: WorkshopKind::Image,
                category: wh_cat,
                author: "Wallhaven".to_string(),
                size_bytes,
                ..Default::default()
            },
        });
    }

    // Intentionally ignore polymorphic `meta.query` (string or object).
    let has_more = json
        .get("meta")
        .map(|meta| {
            let cur = meta
                .get("current_page")
                .and_then(JsonValue::as_u32)
                .unwrap_or(0);
            let last = meta
                .get("last_page")
                .and_then(JsonValue::as_u32)
                .unwrap_or(0);
            cur < last
        })
        .unwrap_or(false);

    Ok((out, has_more))
}

fn pick_pixabay_tier(videos: &JsonValue) -> Option<(String, u32, u32, Option<String>)> {
    for tier_name in ["large", "medium", "small"] {
        let Some(tier) = videos.get(tier_name) else {
            continue;
        };
        let Some(url) = non_empty_str(tier, "url") else {
            continue;
        };
        let size = tier.get("size").and_then(JsonValue::as_u64).unwrap_or(0);
        let width = tier.get("width").and_then(JsonValue::as_u32).unwrap_or(0);
        let height = tier.get("height").and_then(JsonValue::as_u32).unwrap_or(0);
        if size > MAX_VIDEO_BYTES || height > width {
            continue;
        }
        let thumb = non_empty_str(tier, "thumbnail").map(upgrade_https_and_encode);
        return Some((upgrade_https_and_encode(url), width, height, thumb));
    }
    None
}

fn parse_pixabay_videos(
    json: &JsonValue,
    api_page: u32,
) -> Result<(Vec<DiscoverItem>, bool), DiscoverError> {
    let hits = json
        .get("hits")
        .and_then(JsonValue::as_array)
        .ok_or(DiscoverError::BadData)?;

    let mut out = Vec::with_capacity(hits.len());
    for hit in hits {
        let Some(id_raw) = hit
            .get("id")
            .and_then(|v| {
                v.as_u64()
                    .map(|n| n.to_string())
                    .or_else(|| v.as_str().map(|s| s.trim().to_string()))
            })
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some((download_url, width, height, tier_thumb)) =
            hit.get("videos").and_then(pick_pixabay_tier)
        else {
            continue;
        };
        let thumb_url = tier_thumb
            .or_else(|| {
                non_empty_str(hit, "picture_id")
                    .map(|pid| format!("https://i.vimeocdn.com/video/{pid}_640x360.jpg"))
            })
            .unwrap_or_default();
        let title = non_empty_str(hit, "tags")
            .map(sanitize_title)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| sanitize_title(&format!("Pixabay {id_raw}")));

        out.push(DiscoverItem {
            id: format!("px-{id_raw}"),
            source: DiscoverSource::Video,
            title,
            thumb_url,
            download_url,
            manifest_url: None,
            is_video: true,
            width,
            height,
            meta: WorkshopMeta {
                kind: WorkshopKind::Video,
                author: "Pixabay".to_string(),
                ..Default::default()
            },
        });
    }

    let total_hits = json
        .get("totalHits")
        .and_then(JsonValue::as_u64)
        .unwrap_or(0);
    let has_more = total_hits > (api_page as u64).saturating_mul(API_PAGE_SIZE as u64);
    Ok((out, has_more))
}

fn clean_wiki_title(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_prefix = if trimmed
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("File:"))
    {
        &trimmed[5..]
    } else {
        trimmed
    };
    let without_ext = match without_prefix.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && !ext.is_empty()
                && ext.len() <= 5
                && ext.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            stem
        }
        _ => without_prefix,
    };
    sanitize_title(without_ext)
}

fn parse_wiki(
    json: &JsonValue,
    is_search: bool,
) -> Result<(Vec<DiscoverItem>, bool), DiscoverError> {
    if let Some(err_obj) = json.get("error") {
        let code = err_obj
            .get("code")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        return Err(if code.contains("busy") {
            DiscoverError::RateLimited
        } else {
            DiscoverError::BadData
        });
    }

    let has_more = is_search
        && json
            .get("continue")
            .and_then(JsonValue::as_object)
            .is_some();
    let Some(pages) = json
        .get("query")
        .and_then(|q| q.get("pages"))
        .and_then(JsonValue::as_array)
    else {
        return Ok((Vec::new(), false));
    };

    let mut ordered: Vec<(u64, usize, &JsonValue)> = pages
        .iter()
        .enumerate()
        .map(|(pos, p)| {
            let key = if is_search {
                p.get("index")
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(u64::MAX)
            } else {
                pos as u64
            };
            (key, pos, p)
        })
        .collect();
    if is_search {
        ordered.sort_by_key(|(idx, pos, _)| (*idx, *pos));
    }

    let mut out = Vec::with_capacity(ordered.len());
    for (_, _, page) in ordered {
        let Some(info) = page
            .get("imageinfo")
            .and_then(JsonValue::as_array)
            .and_then(|a| a.first())
        else {
            continue;
        };
        let mime = info
            .get("mime")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(mime.as_str(), "image/jpeg" | "image/png" | "image/webp") {
            continue;
        }
        let width = info.get("width").and_then(JsonValue::as_u32).unwrap_or(0);
        let height = info.get("height").and_then(JsonValue::as_u32).unwrap_or(0);
        let size = info.get("size").and_then(JsonValue::as_u64).unwrap_or(0);
        if width <= height || size > MAX_IMAGE_BYTES {
            continue;
        }
        let Some(url) = non_empty_str(info, "url") else {
            continue;
        };
        let thumb_url = non_empty_str(info, "thumburl").unwrap_or(url);
        let id = page
            .get("pageid")
            .and_then(JsonValue::as_u64)
            .map(|pid| format!("wiki-{pid}"))
            .unwrap_or_else(|| format!("wiki-{:016x}", fnv64(url)));
        let title = clean_wiki_title(page.get("title").and_then(JsonValue::as_str).unwrap_or(""));

        out.push(DiscoverItem {
            id,
            source: DiscoverSource::Wiki,
            title,
            thumb_url: upgrade_https_and_encode(thumb_url),
            download_url: upgrade_https_and_encode(url),
            manifest_url: None,
            is_video: false,
            width,
            height,
            meta: WorkshopMeta {
                kind: WorkshopKind::Image,
                author: "Wikimedia".to_string(),
                ..Default::default()
            },
        });
    }

    Ok((out, has_more))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> JsonValue {
        match parse_json(s.as_bytes()) {
            Ok(v) => v,
            Err(e) => panic!("test JSON should parse: {e}"),
        }
    }

    #[test]
    fn fnv64_matches_standard_vectors() {
        assert_eq!(fnv64(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv64("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv64("foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn sanitize_title_strips_controls_zw_bidi_collapses_and_caps() {
        let dirty =
            "  Hello\u{200B}\u{200F}\u{FEFF}\u{202E}\u{2066}\u{2069}\x07\n\t  World   \u{202A}4K  ";
        assert_eq!(sanitize_title(dirty), "Hello World 4K");

        let long_vn = "Ảnh nền phong cảnh thiên nhiên đẹp tuyệt vời với bầu trời xanh ngắt và mây trắng bay lững lờ";
        let capped = sanitize_title(long_vn);
        assert!(capped.chars().count() <= MAX_TITLE_CHARS);
        assert!(!capped.ends_with(' '));
        assert!(capped.starts_with("Ảnh nền"));
    }

    #[test]
    fn sanitize_query_trims_strips_controls_and_caps() {
        assert_eq!(sanitize_query("  earth\x00\n\tspace  "), "earthspace");
        let out = sanitize_query(&"é".repeat(200));
        assert_eq!(out.chars().count(), MAX_QUERY_CHARS);
    }

    #[test]
    fn download_stem_is_safe_and_bounded() {
        for src in DiscoverSource::ALL {
            let stem = download_stem(src, "some/weird:id?with=params&unicode=biển");
            assert!(stem.len() <= 28);
            assert!(stem
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
        }
    }

    #[test]
    fn pagination_and_slicing_math() {
        assert_eq!(hub_page_to_api(0), (1, 0));
        assert_eq!(hub_page_to_api(1), (1, 0));
        assert_eq!(hub_page_to_api(4), (1, 3));
        assert_eq!(hub_page_to_api(5), (2, 0));
        assert_eq!(hub_page_to_api(8), (2, 3));

        let make = |n: usize| -> Vec<DiscoverItem> {
            (0..n)
                .map(|i| DiscoverItem {
                    id: format!("id-{i}"),
                    source: DiscoverSource::Wallhaven,
                    title: format!("t-{i}"),
                    thumb_url: String::new(),
                    download_url: String::new(),
                    manifest_url: None,
                    is_video: false,
                    width: 1920,
                    height: 1080,
                    meta: WorkshopMeta::default(),
                })
                .collect()
        };

        let full = make(24);
        let (s0, m0) = slice_hub_page(&full, 0, true);
        assert_eq!(s0.len(), 6);
        assert!(m0);
        let (s3, m3) = slice_hub_page(&full, 3, true);
        assert_eq!(s3.len(), 6);
        assert_eq!(s3[0].id, "id-18");
        assert!(m3);
        assert!(!slice_hub_page(&full, 3, false).1);

        let partial = make(15);
        let (p2, pm2) = slice_hub_page(&partial, 2, false);
        assert_eq!(p2.len(), 3);
        assert!(!pm2);
        let (p3, pm3) = slice_hub_page(&partial, 3, true);
        assert!(p3.is_empty());
        assert!(!pm3);
    }

    #[test]
    fn bing_parser_validates_urlbase_and_deduplicates() {
        let json = parse(
            r#"{
                "images": [
                    {"startdate": "20261226", "hsh": "ABC123", "urlbase": "/th?id=OHR.Alps_EN-US001", "title": "Snowy Alps", "copyright": "Swiss Alps"},
                    {"startdate": "20261226", "hsh": "DEF456", "urlbase": "/th?id=OHR.Alps_EN-US001", "title": "Dup date", "copyright": "Dup"},
                    {"startdate": "20261225", "hsh": "abc123", "urlbase": "/th?id=OHR.Other", "title": "Dup hash", "copyright": "Dup"},
                    {"startdate": "20261224", "hsh": "GOOD1", "urlbase": "https://evil.example/th?id=x", "title": "Bad prefix", "copyright": ""},
                    {"startdate": "20261223", "hsh": "GOOD2", "urlbase": "/th?id=bad space", "title": "Bad space", "copyright": ""},
                    {"startdate": "20261222", "hsh": "GOOD3", "urlbase": "/th?id=OHR.Ocean_EN-US002", "title": "", "copyright": "Pacific Sunset"}
                ]
            }"#,
        );
        let parsed = match parse_bing_images(&json) {
            Ok(v) => v,
            Err(e) => panic!("expected Ok, got {e:?}"),
        };
        assert_eq!(parsed.len(), 2);
        let first = &parsed[0].1;
        assert_eq!(first.item.title, "Snowy Alps");
        assert_eq!(
            first.item.download_url,
            "https://www.bing.com/th?id=OHR.Alps_EN-US001_UHD.jpg"
        );
        assert_eq!(
            first.item.thumb_url,
            "https://www.bing.com/th?id=OHR.Alps_EN-US001_UHD.jpg&w=384&h=216&rs=1&c=4"
        );
        assert!(first.haystack.contains("swiss alps"));
        assert_eq!(parsed[1].1.item.title, "Pacific Sunset");
    }

    #[test]
    fn nasa_images_parser_prefers_canonical_skips_portrait_and_upgrades_urls() {
        let json = parse(
            r#"{
                "collection": {
                    "items": [
                        {
                            "data": [{"nasa_id": "earth1", "title": "Blue Marble"}],
                            "links": [
                                {"rel": "preview", "href": "http://images-assets.nasa.gov/image/earth 1/thumb.jpg"},
                                {"rel": "alternate", "href": "http://images-assets.nasa.gov/image/earth 1/alt.jpg"},
                                {"rel": "canonical", "href": "http://images-assets.nasa.gov/image/earth 1/orig.png", "width": 3840, "height": 2160}
                            ]
                        },
                        {
                            "data": [{"nasa_id": "earth2", "title": "Fallback Alt"}],
                            "links": [
                                {"render": "image", "href": "https://images-assets.nasa.gov/image/earth2/thumb.jpg"},
                                {"rel": "canonical", "href": "https://images-assets.nasa.gov/image/earth2/orig.tif"},
                                {"rel": "alternate", "href": "https://images-assets.nasa.gov/image/earth2/medium.jpg"}
                            ]
                        },
                        {
                            "data": [{"nasa_id": "portrait1", "title": "Tall Rocket"}],
                            "links": [
                                {"rel": "preview", "href": "https://images-assets.nasa.gov/image/p/t.jpg"},
                                {"rel": "canonical", "href": "https://images-assets.nasa.gov/image/p/orig.jpg", "width": 1080, "height": 1920}
                            ]
                        }
                    ],
                    "links": [{"rel": "next", "href": "https://images-api.nasa.gov/search?page=2"}]
                }
            }"#,
        );
        let (items, has_more) = match parse_nasa_images(&json, 1) {
            Ok(v) => v,
            Err(e) => panic!("expected Ok, got {e:?}"),
        };
        assert!(has_more);
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0].download_url,
            "https://images-assets.nasa.gov/image/earth%201/orig.png"
        );
        assert_eq!(
            items[0].thumb_url,
            "https://images-assets.nasa.gov/image/earth%201/thumb.jpg"
        );
        assert_eq!((items[0].width, items[0].height), (3840, 2160));
        assert_eq!(
            items[1].download_url,
            "https://images-assets.nasa.gov/image/earth2/medium.jpg"
        );
        assert!(!matches!(parse_nasa_images(&json, 100), Ok((_, true))));
    }

    #[test]
    fn wallhaven_parser_handles_polymorphic_meta_query_and_thumb_fallback() {
        let with_obj_query = parse(
            r#"{
                "data": [
                    {
                        "id": "abc123",
                        "path": "https://w.wallhaven.cc/full/ab/wallhaven-abc123.png",
                        "thumbs": {"large": "https://th.wallhaven.cc/lg/ab/abc123.jpg", "small": "https://th.wallhaven.cc/small/ab/abc123.jpg"},
                        "dimension_x": 3840, "dimension_y": 2160, "resolution": "3840x2160"
                    },
                    {
                        "id": "xyz789",
                        "path": "https://w.wallhaven.cc/full/xy/wallhaven-xyz789.jpg",
                        "thumbs": {"large": "", "small": "https://th.wallhaven.cc/small/xy/xyz789.jpg"},
                        "dimension_x": 2560, "dimension_y": 1440, "resolution": "2560x1440"
                    }
                ],
                "meta": {"current_page": 1, "last_page": 3, "query": {"id": 42, "tag": "nature"}}
            }"#,
        );
        let (items, has_more) = match parse_wallhaven(&with_obj_query) {
            Ok(v) => v,
            Err(e) => panic!("expected Ok, got {e:?}"),
        };
        assert!(has_more);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "abc123 · 3840×2160");
        assert_eq!(
            items[0].download_url,
            "https://w.wallhaven.cc/full/ab/wallhaven-abc123.png"
        );
        assert_eq!(
            items[1].thumb_url,
            "https://th.wallhaven.cc/small/xy/xyz789.jpg"
        );

        let with_str_query = parse(
            r#"{"data": [], "meta": {"current_page": 3, "last_page": 3, "query": "mountains"}}"#,
        );
        let (empty, has_more_end) = match parse_wallhaven(&with_str_query) {
            Ok(v) => v,
            Err(e) => panic!("expected Ok, got {e:?}"),
        };
        assert!(empty.is_empty());
        assert!(!has_more_end);
    }

    #[test]
    fn pixabay_videos_parser_filters_size_aspect_and_fallbacks_thumb() {
        let json = parse(
            r#"{
                "totalHits": 50,
                "hits": [
                    {
                        "id": 101, "tags": "ocean, waves", "picture_id": "pic101",
                        "videos": {
                            "large": {"url": "https://cdn.pixabay.com/l.mp4", "width": 3840, "height": 2160, "size": 999999999},
                            "medium": {"url": "https://cdn.pixabay.com/m.mp4", "width": 1920, "height": 1080, "size": 12000000, "thumbnail": "https://cdn.pixabay.com/m.jpg"}
                        }
                    },
                    {
                        "id": 102, "tags": "", "picture_id": "pic102",
                        "videos": {
                            "large": {"url": "https://cdn.pixabay.com/tall.mp4", "width": 1080, "height": 1920, "size": 1000},
                            "small": {"url": "https://cdn.pixabay.com/s.mp4", "width": 1280, "height": 720, "size": 2000}
                        }
                    }
                ]
            }"#,
        );
        let (items, has_more) = match parse_pixabay_videos(&json, 1) {
            Ok(v) => v,
            Err(e) => panic!("expected Ok, got {e:?}"),
        };
        assert!(has_more);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].download_url, "https://cdn.pixabay.com/m.mp4");
        assert_eq!(items[0].thumb_url, "https://cdn.pixabay.com/m.jpg");
        assert_eq!(items[0].title, "ocean, waves");
        assert_eq!(items[1].download_url, "https://cdn.pixabay.com/s.mp4");
        assert_eq!(
            items[1].thumb_url,
            "https://i.vimeocdn.com/video/pic102_640x360.jpg"
        );
        assert_eq!(items[1].title, "Pixabay 102");
        assert!(!matches!(parse_pixabay_videos(&json, 3), Ok((_, true))));
    }

    #[test]
    fn wiki_parser_handles_errors_sorting_and_filtering() {
        let busy = parse(r#"{"error": {"code": "search-busy", "info": "try later"}}"#);
        assert_eq!(parse_wiki(&busy, true), Err(DiscoverError::RateLimited));

        let bad = parse(r#"{"error": {"code": "badquery", "info": "oops"}}"#);
        assert_eq!(parse_wiki(&bad, true), Err(DiscoverError::BadData));

        let ok = parse(
            r#"{
                "continue": {"gsroffset": 24},
                "query": {
                    "pages": [
                        {"pageid": 2, "index": 2, "title": "File:Second Landscape.JPG", "imageinfo": [{"url": "https://upload.wikimedia.org/second.jpg", "thumburl": "https://upload.wikimedia.org/t2.jpg", "width": 3840, "height": 2160, "size": 500000, "mime": "image/jpeg"}]},
                        {"pageid": 3, "index": 1, "title": "File:First Mountain.webp", "imageinfo": [{"url": "https://upload.wikimedia.org/first.webp", "width": 2560, "height": 1440, "size": 400000, "mime": "image/webp"}]},
                        {"pageid": 4, "index": 3, "title": "File:Portrait.jpg", "imageinfo": [{"url": "https://upload.wikimedia.org/p.jpg", "width": 1000, "height": 2000, "size": 1000, "mime": "image/jpeg"}]},
                        {"pageid": 5, "index": 4, "title": "File:Vector.tiff", "imageinfo": [{"url": "https://upload.wikimedia.org/v.tiff", "width": 3840, "height": 2160, "size": 1000, "mime": "image/tiff"}]},
                        {"pageid": 6, "index": 5, "title": "File:Huge.png", "imageinfo": [{"url": "https://upload.wikimedia.org/h.png", "width": 3840, "height": 2160, "size": 999999999, "mime": "image/png"}]}
                    ]
                }
            }"#,
        );
        let (items, has_more) = match parse_wiki(&ok, true) {
            Ok(v) => v,
            Err(e) => panic!("expected Ok, got {e:?}"),
        };
        assert!(has_more);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "wiki-3");
        assert_eq!(items[0].title, "First Mountain");
        assert_eq!(
            items[0].thumb_url,
            "https://upload.wikimedia.org/first.webp"
        );
        assert_eq!(items[1].id, "wiki-2");
        assert_eq!(items[1].title, "Second Landscape");

        // Category mode never advertises continue pagination beyond the single 24-item slice.
        let (_, cat_has_more) = match parse_wiki(&ok, false) {
            Ok(v) => v,
            Err(e) => panic!("expected Ok, got {e:?}"),
        };
        assert!(!cat_has_more);
    }

    #[test]
    fn utf8_prefix_boundaries_never_panic() {
        // Multi-byte chars straddling byte indices 5, 7, 8, and 32.
        assert_eq!(clean_wiki_title("abđefg.jpg"), "abđefg");
        assert_eq!(clean_wiki_title("Ảnh biển.png"), "Ảnh biển");
        assert_eq!(upgrade_https_and_encode("abcdéfg hi"), "abcdéfg%20hi");
        assert_eq!(
            upgrade_https_and_encode("https://a/b c#frag"),
            "https://a/b%20c"
        );
    }

    #[test]
    fn v2_enums_wallhaven_params_and_command_contract() {
        assert_eq!(
            DiscoverSource::ALL,
            [
                DiscoverSource::All,
                DiscoverSource::Wallhaven,
                DiscoverSource::Bing,
                DiscoverSource::Nasa,
                DiscoverSource::Apod,
                DiscoverSource::Video,
                DiscoverSource::Wiki,
                DiscoverSource::Shader,
                DiscoverSource::Community,
            ]
        );
        let strs: Vec<&str> = DiscoverSource::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            strs,
            [
                "all",
                "wallhaven",
                "bing",
                "nasa",
                "apod",
                "video",
                "wiki",
                "shader",
                "community"
            ]
        );

        assert_eq!(WallhavenSort::Toplist.as_param(), "toplist");
        assert_eq!(WallhavenSort::DateAdded.as_param(), "date_added");
        assert_eq!(WallhavenSort::Favorites.as_param(), "favorites");
        assert_eq!(WallhavenSort::Random.as_param(), "random");

        assert_eq!(WallhavenCat::All.as_bits(), "111");
        assert_eq!(WallhavenCat::General.as_bits(), "100");
        assert_eq!(WallhavenCat::Anime.as_bits(), "010");

        assert_eq!(wallhaven_sorting("", WallhavenSort::Toplist), "toplist");
        assert_eq!(
            wallhaven_sorting("nebula", WallhavenSort::Toplist),
            "relevance"
        );
        assert_eq!(
            wallhaven_sorting("nebula", WallhavenSort::DateAdded),
            "date_added"
        );
        assert_eq!(
            wallhaven_sorting("nebula", WallhavenSort::Favorites),
            "favorites"
        );
        assert_eq!(wallhaven_sorting("nebula", WallhavenSort::Random), "random");

        let _decode_err = DiscoverError::DecodeFailed;
        let _cmd = DiscoverCmd::Search {
            gen: 1,
            source: DiscoverSource::All,
            query: String::new(),
            page: 1,
            per_page: 24,
            sort: WallhavenSort::Toplist,
            cat: WallhavenCat::All,
            category: WorkshopCategory::All,
            lang_vi: false,
            workshop_feed_url: String::new(),
            wallhaven_key: SecretString::new(""),
            pixabay_key: SecretString::new(""),
        };
        let _ev = DiscoverEvent::DownloadDone {
            item_id: "id".into(),
            path: PathBuf::from("wallpaper.jpg"),
            apply: true,
        };
    }

    #[test]
    fn apod_parser_validates_host_filters_and_deduplicates() {
        assert_eq!(
            parse_apod(&parse(r#"{"not":"array"}"#)),
            Err(DiscoverError::BadData)
        );

        let json = parse(
            r#"[
                {
                    "date": "2026-12-26",
                    "media_type": "image",
                    "title": "  Carina\u200B Nebula  ",
                    "explanation": "A deep star-forming region captured by Webb.",
                    "hdurl": "http://assets.science.nasa.gov/content/dam/science/carina 4k.jpg"
                },
                {
                    "date": "2026-12-25",
                    "media_type": "image",
                    "title": "Duplicate URL",
                    "explanation": "Should be skipped.",
                    "hdurl": "https://assets.science.nasa.gov/content/dam/science/carina 4k.jpg"
                },
                {
                    "date": "2026-12-24",
                    "media_type": "video",
                    "title": "Skipped Video",
                    "hdurl": "https://assets.science.nasa.gov/content/dam/science/vid.jpg"
                },
                {
                    "date": "2026-12-23",
                    "media_type": "image",
                    "title": "Bad Host",
                    "hdurl": "https://evil.example/a.jpg"
                },
                {
                    "date": "2026-12-22",
                    "media_type": "image",
                    "title": "Empty URL",
                    "hdurl": "   "
                },
                {
                    "media_type": "image",
                    "title": "",
                    "explanation": "Andromeda galaxy core",
                    "hdurl": "https://assets.science.nasa.gov/content/dam/science/m31.png"
                },
                {
                    "date": "2026-12-20",
                    "media_type": "image",
                    "title": "UTF8 boundary valid",
                    "hdurl": "https://assets.science.nasa.gov/ađb.jpg"
                },
                {
                    "date": "2026-12-19",
                    "media_type": "image",
                    "title": "UTF8 boundary reject",
                    "hdurl": "https://assets.science.nasa.gođ/a.jpg"
                }
            ]"#,
        );
        let entries = match parse_apod(&json) {
            Ok(v) => v,
            Err(e) => panic!("expected Ok, got {e:?}"),
        };
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].item.id, "apod-2026-12-26");
        assert_eq!(entries[0].item.source, DiscoverSource::Apod);
        assert_eq!(entries[0].item.title, "Carina Nebula");
        assert_eq!(
            entries[0].item.download_url,
            "https://assets.science.nasa.gov/content/dam/science/carina%204k.jpg"
        );
        assert_eq!(entries[0].item.thumb_url, entries[0].item.download_url);
        assert!(!entries[0].item.is_video);

        assert!(entries[1].item.id.starts_with("apod-"));
        assert_eq!(entries[1].item.id.len(), "apod-".len() + 16);
        assert_eq!(entries[1].item.title, "NASA APOD");

        assert_eq!(filter_searchable_entries(&entries, "WEBB").len(), 1);
        assert_eq!(filter_searchable_entries(&entries, "andromeda").len(), 1);
        assert_eq!(filter_searchable_entries(&entries, "carina").len(), 1);
        assert_eq!(filter_searchable_entries(&entries, "").len(), 3);
    }

    #[test]
    fn interleave_round_robin_mixes_dedups_and_caps() {
        let item = |id: &str, source: DiscoverSource| DiscoverItem {
            id: id.to_string(),
            source,
            title: id.to_string(),
            thumb_url: String::new(),
            download_url: String::new(),
            manifest_url: None,
            is_video: false,
            width: 1920,
            height: 1080,
            meta: WorkshopMeta::default(),
        };

        let lists = vec![
            vec![
                item("wh-1", DiscoverSource::Wallhaven),
                item("wh-2", DiscoverSource::Wallhaven),
            ],
            vec![item("bing-1", DiscoverSource::Bing)],
            vec![
                item("wh-1", DiscoverSource::Nasa),
                item("nasa-1", DiscoverSource::Nasa),
            ],
            vec![],
            vec![
                item("wiki-1", DiscoverSource::Wiki),
                item("wiki-2", DiscoverSource::Wiki),
                item("wiki-3", DiscoverSource::Wiki),
            ],
        ];
        let mixed = interleave_round_robin(lists, 5);
        let ids: Vec<&str> = mixed.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["wh-1", "bing-1", "nasa-1", "wiki-1", "wh-2"]);

        let (p1, m1) = slice_list_page(&mixed, 1, 25);
        assert_eq!(p1.len(), 5);
        assert!(!m1);
        let (p2, m2) = slice_list_page(&mixed, u32::MAX, 6);
        assert!(p2.is_empty());
        assert!(!m2);
    }

    #[test]
    fn sucrose_store_parser_filters_adult_ambience_encodes_urls_and_interleaves() {
        let json = br#"{
          "Categories": {
            "Ambience": {
              "Wallpapers": {
                "YT Only-1": { "Source": "src/Ambience", "Cover": "thumbnail.jpg", "Adult": false }
              }
            },
            "Game": {
              "Wallpapers": {
                "2B Ancient Ruins-1": { "Source": "src/Game", "Cover": "thumbnail.jpg", "Adult": false },
                "Bad Traversal-1": { "Source": "src/../evil", "Cover": "thumbnail.jpg", "Adult": false }
              }
            },
            "Anime": {
              "Wallpapers": {
                "Sukuna Flames-2": { "Source": "src/Anime", "Cover": "thumbnail.jpg", "Adult": false },
                "NSFW Item-1": { "Source": "src/Anime", "Cover": "thumbnail.jpg", "Adult": true }
              }
            }
          }
        }"#;
        let entries = parse_sucrose_store_json(json).expect("valid store json");
        assert_eq!(entries.len(), 2);
        // Priority order interleaves Anime before Game.
        assert_eq!(entries[0].item.title, "Sukuna Flames");
        assert_eq!(entries[0].item.meta.category, WorkshopCategory::Anime);
        assert!(entries[0].item.is_video);
        assert!(entries[0]
            .item
            .thumb_url
            .ends_with("/src/Anime/Sukuna%20Flames-2/thumbnail.jpg"));
        assert!(entries[0]
            .item
            .manifest_url
            .as_deref()
            .unwrap()
            .ends_with("/src/Anime/Sukuna%20Flames-2/SucroseInfo.json"));
        assert_eq!(entries[1].item.title, "2B Ancient Ruins");
        assert_eq!(entries[1].item.meta.category, WorkshopCategory::Cyberpunk);
    }

    #[test]
    fn resolve_sucrose_download_url_validates_type_and_rejects_traversal() {
        let murl = "https://raw.githubusercontent.com/Taiizor/Store/develop/src/Anime/Test%20Clip-1/SucroseInfo.json";
        let ok_json = br#"{"Type":3,"Source":"clip file.mp4"}"#;
        let resolved = resolve_sucrose_download_url(murl, ok_json).expect("valid mp4");
        assert_eq!(
            resolved,
            "https://raw.githubusercontent.com/Taiizor/Store/develop/src/Anime/Test%20Clip-1/clip%20file.mp4"
        );
        assert!(resolve_sucrose_download_url(
            murl,
            br#"{"Type":4,"Source":"https://youtube.com/watch?v=abc"}"#
        )
        .is_err());
        assert!(
            resolve_sucrose_download_url(murl, br#"{"Type":3,"Source":"../evil.mp4"}"#).is_err()
        );
        assert!(
            resolve_sucrose_download_url(murl, br#"{"Type":3,"Source":"script.exe"}"#).is_err()
        );
        assert!(
            resolve_sucrose_download_url("https://evil.example/SucroseInfo.json", ok_json).is_err()
        );
    }
}
