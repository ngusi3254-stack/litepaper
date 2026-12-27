use std::env;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{Read as _, Write as _};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

use crate::i18n::Lang;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitMode {
    Fill,
    Fit,
    Stretch,
}

impl FitMode {
    pub fn as_str(self) -> &'static str {
        match self {
            FitMode::Fill => "fill",
            FitMode::Fit => "fit",
            FitMode::Stretch => "stretch",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "fit" => FitMode::Fit,
            "stretch" => FitMode::Stretch,
            _ => FitMode::Fill,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AmbientPreset {
    Ocean,
    Mist,
    Ember,
    Pine,
    Sakura,
    Midnight,
}

impl AmbientPreset {
    pub const ALL: [AmbientPreset; 6] = [
        AmbientPreset::Ocean,
        AmbientPreset::Mist,
        AmbientPreset::Ember,
        AmbientPreset::Pine,
        AmbientPreset::Sakura,
        AmbientPreset::Midnight,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            AmbientPreset::Ocean => "ocean",
            AmbientPreset::Mist => "mist",
            AmbientPreset::Ember => "ember",
            AmbientPreset::Pine => "pine",
            AmbientPreset::Sakura => "sakura",
            AmbientPreset::Midnight => "midnight",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "mist" => AmbientPreset::Mist,
            "ember" => AmbientPreset::Ember,
            "pine" => AmbientPreset::Pine,
            "sakura" => AmbientPreset::Sakura,
            "midnight" => AmbientPreset::Midnight,
            _ => AmbientPreset::Ocean,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" => ThemeMode::Light,
            "dark" => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }

    pub fn is_dark(self) -> bool {
        match self {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => !detect_windows_light_theme(),
        }
    }

    pub fn toggle(self) -> Self {
        if self.is_dark() {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        }
    }
}

pub fn detect_windows_light_theme() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return true;
        }
        let mut val: u32 = 1;
        let mut len = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            w!("AppsUseLightTheme"),
            None,
            None,
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok {
            val != 0
        } else {
            true
        }
    }
}

const MAX_SECRET_LEN: usize = 256;
const MAX_CONFIG_BYTES: u64 = 64 * 1024;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(raw: &str) -> Self {
        if raw.len() > MAX_SECRET_LEN || !raw.bytes().all(|b| b.is_ascii_graphic()) {
            return Self(String::new());
        }
        Self(raw.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_empty() {
            f.write_str("\"\"")
        } else {
            f.write_str("\"***\"")
        }
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        // SAFETY: Zeroes valid UTF-8 bytes in place with `0u8` before `String` frees storage.
        unsafe {
            let v = self.0.as_mut_vec();
            for b in v.iter_mut() {
                std::ptr::write_volatile(b, 0);
            }
            std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub wallpaper_path: Option<PathBuf>,
    pub preset: AmbientPreset,
    pub fit_mode: FitMode,
    pub muted: bool,
    pub volume: f64,
    pub speed: f64,
    pub fps_cap: u32,
    pub auto_pause: bool,
    pub pause_on_battery: bool,
    pub monitor_index: Option<usize>,
    pub span_all: bool,
    pub lang: Lang,
    pub theme: ThemeMode,
    pub wallhaven_key: SecretString,
    pub pixabay_key: SecretString,
    pub shader_id: Option<String>,
    pub shader_speed: f32,
    pub shader_intensity: f32,
    pub shader_hue: f32,
    pub shader_mouse: bool,
    pub workshop_feed_url: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LaunchOptions {
    pub config_changed: bool,
    pub passed_file: bool,
    pub force_show: bool,
    pub force_hidden: bool,
    pub debug_log: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wallpaper_path: None,
            preset: AmbientPreset::Ocean,
            fit_mode: FitMode::Fill,
            muted: true,
            volume: 0.5,
            speed: 1.0,
            fps_cap: 30,
            auto_pause: true,
            pause_on_battery: false,
            monitor_index: None,
            span_all: false,
            lang: Lang::detect_system(),
            theme: ThemeMode::System,
            wallhaven_key: SecretString::default(),
            pixabay_key: SecretString::default(),
            shader_id: None,
            shader_speed: 1.0,
            shader_intensity: 1.0,
            shader_hue: 0.0,
            shader_mouse: true,
            workshop_feed_url: String::new(),
        }
    }
}

const MAX_LIBRARY_ITEMS: usize = 64;

#[cfg(test)]
fn parse_config_into(cfg: &mut Config, text: &str) {
    parse_config_into_with_secrets(cfg, text, true);
}

fn parse_config_into_with_secrets(cfg: &mut Config, text: &str, allow_secrets: bool) {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "path" if !val.is_empty() => cfg.wallpaper_path = Some(PathBuf::from(val)),
            "preset" => cfg.preset = AmbientPreset::from_str(val),
            "fit" => cfg.fit_mode = FitMode::from_str(val),
            "muted" => cfg.muted = parse_bool(val, true),
            "volume" => {
                if let Ok(v) = val.parse::<f64>() {
                    if v.is_finite() {
                        cfg.volume = v.clamp(0.0, 1.0);
                    }
                }
            }
            "speed" => {
                if let Ok(s) = val.parse::<f64>() {
                    if s.is_finite() {
                        cfg.speed = s.clamp(0.25, 2.0);
                    }
                }
            }
            "fps" => {
                if let Ok(f) = val.parse::<u32>() {
                    cfg.fps_cap = f.clamp(10, 120);
                }
            }
            "auto_pause" => cfg.auto_pause = parse_bool(val, true),
            "pause_on_battery" => cfg.pause_on_battery = parse_bool(val, false),
            "span_all" => cfg.span_all = parse_bool(val, false),
            "monitor" => {
                if let Ok(i) = val.parse::<usize>() {
                    cfg.monitor_index = Some(i);
                }
            }
            "lang" => cfg.lang = Lang::from_str(val),
            "theme" => cfg.theme = ThemeMode::from_str(val),
            "wallhaven_key" if allow_secrets => cfg.wallhaven_key = SecretString::new(val),
            "pixabay_key" if allow_secrets => cfg.pixabay_key = SecretString::new(val),
            "shader_id" => {
                if val.is_empty() {
                    cfg.shader_id = None;
                } else {
                    cfg.shader_id = Some(val.to_string());
                }
            }
            "shader_speed" => {
                if let Ok(v) = val.parse::<f32>() {
                    if v.is_finite() {
                        cfg.shader_speed = v.clamp(0.25, 2.5);
                    }
                }
            }
            "shader_intensity" => {
                if let Ok(v) = val.parse::<f32>() {
                    if v.is_finite() {
                        cfg.shader_intensity = v.clamp(0.4, 1.8);
                    }
                }
            }
            "shader_hue" => {
                if let Ok(v) = val.parse::<f32>() {
                    if v.is_finite() {
                        cfg.shader_hue = v.rem_euclid(360.0);
                    }
                }
            }
            "shader_mouse" => cfg.shader_mouse = parse_bool(val, true),
            "workshop_feed_url"
                if val.is_empty() || crate::http::is_valid_public_https_url(val) =>
            {
                cfg.workshop_feed_url = val.to_string();
            }
            _ => {}
        }
    }
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn checked_appdata_root() -> Option<PathBuf> {
    let val = env::var_os("APPDATA")?;
    if val.is_empty() {
        return None;
    }
    let path = PathBuf::from(val);
    path.is_absolute().then_some(path)
}

fn ensure_dir_no_reparse(dir: &Path) -> bool {
    let mut cur = PathBuf::new();
    for comp in dir.components() {
        cur.push(comp);
        if cur.as_os_str().is_empty() {
            continue;
        }
        match comp {
            Component::Prefix(_) | Component::RootDir => continue,
            _ => {}
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if !meta.is_dir() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
                {
                    return false;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if fs::create_dir(&cur).is_err() {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    fs::symlink_metadata(dir)
        .map(|m| m.is_dir() && (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) == 0)
        .unwrap_or(false)
}

fn path_has_reparse_point(path: &Path) -> bool {
    let mut cur = PathBuf::new();
    for comp in path.components() {
        cur.push(comp);
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        if let Ok(meta) = fs::symlink_metadata(&cur) {
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
                return true;
            }
        }
    }
    false
}

fn write_file_atomic(path: &Path, content: &str) {
    let Some(parent) = path.parent() else {
        return;
    };
    if !ensure_dir_no_reparse(parent) {
        return;
    }
    if let Ok(meta) = fs::symlink_metadata(path) {
        if !meta.is_file() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            return;
        }
    }
    let pid = std::process::id();
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut tmp_file = None;
    let mut tmp_path = PathBuf::new();
    for attempt in 0..8u32 {
        let candidate = parent.join(format!(".litepaper.{pid}.{seq}.{attempt}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(f) => {
                tmp_file = Some(f);
                tmp_path = candidate;
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return,
        }
    }
    let Some(mut file) = tmp_file else {
        return;
    };
    let ok = file
        .write_all(content.as_bytes())
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all())
        .is_ok();
    drop(file);
    if !ok {
        let _ = fs::remove_file(&tmp_path);
        return;
    }
    let mut tmp_w: Vec<u16> = tmp_path.as_os_str().encode_wide().collect();
    tmp_w.push(0);
    let mut dst_w: Vec<u16> = path.as_os_str().encode_wide().collect();
    dst_w.push(0);
    // SAFETY: both paths are NUL-terminated UTF-16 inside a validated directory.
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(tmp_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
        .is_ok()
    };
    if !moved {
        let _ = fs::remove_file(&tmp_path);
    }
}

fn ensure_library_item_in_memory(items: &mut Vec<PathBuf>, path: &Path) -> bool {
    if items.iter().any(|x| eq_path(x, path)) {
        return false;
    }
    items.insert(0, path.to_path_buf());
    items.truncate(MAX_LIBRARY_ITEMS);
    true
}

fn push_library_items_in_memory(items: &mut Vec<PathBuf>, paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let mut next: Vec<PathBuf> = Vec::with_capacity(MAX_LIBRARY_ITEMS);
    for p in paths {
        if next.len() >= MAX_LIBRARY_ITEMS {
            break;
        }
        if !next.iter().any(|x| eq_path(x, p)) {
            next.push(p.clone());
        }
    }
    for existing in items.drain(..) {
        if next.len() >= MAX_LIBRARY_ITEMS {
            break;
        }
        if !next.iter().any(|x| eq_path(x, &existing)) {
            next.push(existing);
        }
    }
    *items = next;
}

impl Config {
    pub fn app_dir() -> PathBuf {
        let base = env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("litepaper")
    }

    pub fn app_dir_checked() -> Option<PathBuf> {
        checked_appdata_root().map(|b| b.join("litepaper"))
    }

    pub fn downloads_dir() -> Option<PathBuf> {
        Self::app_dir_checked().map(|d| d.join("downloads"))
    }

    pub fn shaders_dir() -> Option<PathBuf> {
        Self::app_dir_checked().map(|d| d.join("shaders"))
    }

    pub fn discover_thumb_cache_dir() -> Option<PathBuf> {
        Self::app_dir_checked().map(|d| d.join("cache").join("discover_thumbs"))
    }

    pub fn favorites_path() -> PathBuf {
        Self::app_dir().join("favorites.txt")
    }

    pub fn config_path() -> PathBuf {
        Self::app_dir().join("config.ini")
    }

    pub fn library_path() -> PathBuf {
        Self::app_dir().join("library.txt")
    }

    pub fn load() -> Self {
        let mut cfg = Self::default();
        let path = Self::config_path();
        if path_has_reparse_point(&path) {
            return cfg;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return cfg;
        };
        if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
            return cfg;
        }
        let Ok(file) = fs::File::open(&path) else {
            return cfg;
        };
        let mut text = String::new();
        if file
            .take(MAX_CONFIG_BYTES + 1)
            .read_to_string(&mut text)
            .is_err()
            || text.len() as u64 > MAX_CONFIG_BYTES
        {
            return cfg;
        }
        let allow_secrets = checked_appdata_root().is_some();
        parse_config_into_with_secrets(&mut cfg, &text, allow_secrets);
        cfg
    }

    fn format_config(&self, include_secrets: bool) -> String {
        let mut out = String::with_capacity(256);
        if let Some(p) = &self.wallpaper_path {
            let _ = writeln!(out, "path={}", p.to_string_lossy());
        }
        let _ = writeln!(out, "preset={}", self.preset.as_str());
        let _ = writeln!(out, "fit={}", self.fit_mode.as_str());
        let _ = writeln!(out, "muted={}", if self.muted { "true" } else { "false" });
        let _ = writeln!(out, "volume={:.2}", self.volume);
        let _ = writeln!(out, "speed={:.2}", self.speed);
        let _ = writeln!(out, "fps={}", self.fps_cap);
        let _ = writeln!(
            out,
            "auto_pause={}",
            if self.auto_pause { "true" } else { "false" }
        );
        let _ = writeln!(
            out,
            "pause_on_battery={}",
            if self.pause_on_battery {
                "true"
            } else {
                "false"
            }
        );
        let _ = writeln!(
            out,
            "span_all={}",
            if self.span_all { "true" } else { "false" }
        );
        if let Some(i) = self.monitor_index {
            let _ = writeln!(out, "monitor={i}");
        }
        let _ = writeln!(out, "lang={}", self.lang.as_str());
        let _ = writeln!(out, "theme={}", self.theme.as_str());
        if let Some(id) = &self.shader_id {
            if !id.is_empty() {
                let _ = writeln!(out, "shader_id={id}");
            }
        }
        let _ = writeln!(out, "shader_speed={:.2}", self.shader_speed);
        let _ = writeln!(out, "shader_intensity={:.2}", self.shader_intensity);
        let _ = writeln!(out, "shader_hue={:.1}", self.shader_hue);
        let _ = writeln!(
            out,
            "shader_mouse={}",
            if self.shader_mouse { "true" } else { "false" }
        );
        if !self.workshop_feed_url.is_empty() {
            let _ = writeln!(out, "workshop_feed_url={}", self.workshop_feed_url);
        }
        if include_secrets {
            if !self.wallhaven_key.is_empty() {
                let _ = writeln!(out, "wallhaven_key={}", self.wallhaven_key.as_str());
            }
            if !self.pixabay_key.is_empty() {
                let _ = writeln!(out, "pixabay_key={}", self.pixabay_key.as_str());
            }
        }
        out
    }

    pub fn save(&self) {
        let include_secrets = checked_appdata_root().is_some();
        write_file_atomic(&Self::config_path(), &self.format_config(include_secrets));
    }

    pub fn load_library(current: Option<&Path>) -> Vec<PathBuf> {
        let mut items: Vec<PathBuf> = Vec::new();
        if let Ok(text) = fs::read_to_string(Self::library_path()) {
            for line in text.lines() {
                if items.len() >= MAX_LIBRARY_ITEMS {
                    break;
                }
                let s = line.trim();
                if s.is_empty() {
                    continue;
                }
                let p = PathBuf::from(s);
                if p.exists() && !items.iter().any(|x| eq_path(x, &p)) {
                    items.push(p);
                }
            }
        }
        if let Some(cur) = current {
            if cur.exists() && !items.iter().any(|x| eq_path(x, cur)) {
                items.insert(0, cur.to_path_buf());
            }
        }
        items.truncate(MAX_LIBRARY_ITEMS);
        items
    }

    pub fn save_library(items: &[PathBuf]) {
        let mut out = String::with_capacity(items.len() * 64);
        for p in items.iter().take(MAX_LIBRARY_ITEMS) {
            let _ = writeln!(out, "{}", p.to_string_lossy());
        }
        write_file_atomic(&Self::library_path(), &out);
    }

    pub fn push_library_item(items: &mut Vec<PathBuf>, path: &Path) {
        items.retain(|x| !eq_path(x, path));
        items.insert(0, path.to_path_buf());
        items.truncate(MAX_LIBRARY_ITEMS);
        Self::save_library(items);
    }

    pub fn ensure_library_item(items: &mut Vec<PathBuf>, path: &Path) {
        if ensure_library_item_in_memory(items, path) {
            Self::save_library(items);
        }
    }

    pub fn push_library_items(items: &mut Vec<PathBuf>, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        push_library_items_in_memory(items, paths);
        Self::save_library(items);
    }

    pub fn apply_cli_args(&mut self) -> LaunchOptions {
        let mut opts = LaunchOptions::default();
        let mut args = env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--fit" => {
                    if let Some(v) = args.next() {
                        self.fit_mode = FitMode::from_str(&v);
                        opts.config_changed = true;
                    }
                }
                "--preset" => {
                    if let Some(v) = args.next() {
                        self.preset = AmbientPreset::from_str(&v);
                        self.wallpaper_path = None;
                        self.shader_id = None;
                        opts.config_changed = true;
                    }
                }
                "--shader" => {
                    if let Some(v) = args.next() {
                        if !v.trim().is_empty() {
                            self.shader_id = Some(v.trim().to_string());
                            self.wallpaper_path = None;
                            opts.config_changed = true;
                        }
                    }
                }
                "--lang" => {
                    if let Some(v) = args.next() {
                        self.lang = Lang::from_str(&v);
                        opts.config_changed = true;
                    }
                }
                "--theme" => {
                    if let Some(v) = args.next() {
                        self.theme = ThemeMode::from_str(&v);
                        opts.config_changed = true;
                    }
                }
                "--fps" => {
                    if let Some(v) = args.next() {
                        if let Ok(f) = v.parse::<u32>() {
                            self.fps_cap = f.clamp(10, 120);
                            opts.config_changed = true;
                        }
                    }
                }
                "--speed" => {
                    if let Some(v) = args.next() {
                        if let Ok(s) = v.parse::<f64>() {
                            if s.is_finite() {
                                self.speed = s.clamp(0.25, 2.0);
                                opts.config_changed = true;
                            }
                        }
                    }
                }
                "--mute" => {
                    self.muted = true;
                    opts.config_changed = true;
                }
                "--unmute" => {
                    self.muted = false;
                    opts.config_changed = true;
                }
                "--no-auto-pause" => {
                    self.auto_pause = false;
                    opts.config_changed = true;
                }
                "--auto-pause" => {
                    self.auto_pause = true;
                    opts.config_changed = true;
                }
                "--pause-on-battery" => {
                    self.pause_on_battery = true;
                    opts.config_changed = true;
                }
                "--all" => {
                    self.span_all = true;
                    self.monitor_index = None;
                    opts.config_changed = true;
                }
                "--monitor" => {
                    if let Some(v) = args.next() {
                        if let Ok(i) = v.parse::<usize>() {
                            self.monitor_index = Some(i);
                            self.span_all = false;
                            opts.config_changed = true;
                        }
                    }
                }
                "--show" => opts.force_show = true,
                "--hidden" | "--silent" => opts.force_hidden = true,
                "--debug" => opts.debug_log = true,
                other if !other.starts_with('-') => {
                    let p = Path::new(other);
                    if p.exists() {
                        self.wallpaper_path = Some(p.to_path_buf());
                        self.shader_id = None;
                        opts.config_changed = true;
                        opts.passed_file = true;
                    }
                }
                _ => {}
            }
        }
        opts
    }
}

pub fn eq_path(a: &Path, b: &Path) -> bool {
    let sa = a.to_string_lossy();
    let sb = b.to_string_lossy();
    if sa.is_ascii() && sb.is_ascii() {
        sa.eq_ignore_ascii_case(&sb)
    } else {
        sa.to_lowercase() == sb.to_lowercase()
    }
}

fn parse_bool(s: &str, default: bool) -> bool {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => default,
    }
}

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APP_NAME: windows::core::PCWSTR = w!("LitePaper");

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let exists = RegQueryValueExW(hkey, APP_NAME, None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart(enabled: bool) -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_SET_VALUE, &mut hkey).is_err() {
            return false;
        }

        let ok = if enabled {
            if let Ok(exe) = env::current_exe() {
                let mut value: Vec<u16> = format!("\"{}\" --hidden", exe.to_string_lossy())
                    .encode_utf16()
                    .collect();
                value.push(0);
                let bytes = std::slice::from_raw_parts(
                    value.as_ptr() as *const u8,
                    value.len() * std::mem::size_of::<u16>(),
                );
                RegSetValueExW(hkey, APP_NAME, 0, REG_SZ, Some(bytes)).is_ok()
            } else {
                false
            }
        } else {
            RegDeleteValueW(hkey, APP_NAME).is_ok()
        };

        let _ = RegCloseKey(hkey);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_path_is_case_insensitive_ascii_and_unicode() {
        assert!(eq_path(
            Path::new(r"C:\Wallpapers\Ocean.MP4"),
            Path::new(r"c:\wallpapers\ocean.mp4")
        ));
        assert!(eq_path(
            Path::new(r"C:\Ảnh\Biển.png"),
            Path::new(r"c:\ảnh\biển.PNG")
        ));
        assert!(!eq_path(Path::new("a.png"), Path::new("b.png")));
    }

    #[test]
    fn ensure_library_item_inserts_only_if_absent_and_truncates() {
        let mut items = vec![PathBuf::from("a.png"), PathBuf::from("b.png")];
        assert!(!ensure_library_item_in_memory(
            &mut items,
            Path::new("A.PNG")
        ));
        assert_eq!(items, vec![PathBuf::from("a.png"), PathBuf::from("b.png")]);

        assert!(ensure_library_item_in_memory(
            &mut items,
            Path::new("c.png")
        ));
        assert_eq!(items[0], PathBuf::from("c.png"));
        assert_eq!(items.len(), 3);

        let total = MAX_LIBRARY_ITEMS + 4;
        for i in 0..total {
            ensure_library_item_in_memory(&mut items, Path::new(&format!("w{i}.jpg")));
        }
        assert_eq!(items.len(), MAX_LIBRARY_ITEMS);
        assert_eq!(items[0], PathBuf::from(format!("w{}.jpg", total - 1)));
    }

    #[test]
    fn push_library_items_preserves_order_dedups_and_truncates() {
        let mut items = vec![
            PathBuf::from("a.png"),
            PathBuf::from("b.png"),
            PathBuf::from("c.png"),
        ];
        let dropped = vec![
            PathBuf::from("d.mp4"),
            PathBuf::from("B.PNG"),
            PathBuf::from("D.mp4"),
            PathBuf::from("e.webp"),
        ];
        push_library_items_in_memory(&mut items, &dropped);
        assert_eq!(
            items,
            vec![
                PathBuf::from("d.mp4"),
                PathBuf::from("B.PNG"),
                PathBuf::from("e.webp"),
                PathBuf::from("a.png"),
                PathBuf::from("c.png"),
            ]
        );

        let many: Vec<PathBuf> = (0..(MAX_LIBRARY_ITEMS + 9))
            .map(|i| PathBuf::from(format!("n{i}.png")))
            .collect();
        push_library_items_in_memory(&mut items, &many);
        assert_eq!(items.len(), MAX_LIBRARY_ITEMS);
        assert_eq!(items[0], PathBuf::from("n0.png"));
        let last = MAX_LIBRARY_ITEMS - 1;
        assert_eq!(items[last], PathBuf::from(format!("n{last}.png")));
    }

    #[test]
    fn parse_config_ignores_nan_and_inf_for_volume_and_speed() {
        let mut cfg = Config {
            volume: 0.42,
            speed: 1.25,
            ..Default::default()
        };
        parse_config_into(&mut cfg, "volume=NaN\nspeed=inf\n");
        assert!((cfg.volume - 0.42).abs() < f64::EPSILON);
        assert!((cfg.speed - 1.25).abs() < f64::EPSILON);

        parse_config_into(&mut cfg, "volume=-inf\nspeed=-NaN\n");
        assert!((cfg.volume - 0.42).abs() < f64::EPSILON);
        assert!((cfg.speed - 1.25).abs() < f64::EPSILON);

        parse_config_into(&mut cfg, "volume=2.5\nspeed=0.1\n");
        assert!((cfg.volume - 1.0).abs() < f64::EPSILON);
        assert!((cfg.speed - 0.25).abs() < f64::EPSILON);
    }

    #[test]
    fn secret_string_redacts_debug_and_rejects_invalid_chars() {
        let empty = SecretString::default();
        assert!(empty.is_empty());
        assert_eq!(format!("{empty:?}"), "\"\"");

        let valid = SecretString::new("abc_123-XYZ");
        assert!(!valid.is_empty());
        assert_eq!(valid.as_str(), "abc_123-XYZ");
        assert_eq!(format!("{valid:?}"), "\"***\"");
        assert!(!format!("{valid:?}").contains("abc_123-XYZ"));

        assert!(SecretString::new("bad\nkey").is_empty());
        assert!(SecretString::new("bad\rkey").is_empty());
        assert!(SecretString::new("bad\0key").is_empty());
        assert!(SecretString::new("bad key").is_empty());
        assert!(SecretString::new("bad\tkey").is_empty());
        assert!(SecretString::new("khóa").is_empty());
        assert!(SecretString::new(&"a".repeat(MAX_SECRET_LEN + 1)).is_empty());
        assert_eq!(
            SecretString::new(&"a".repeat(MAX_SECRET_LEN))
                .as_str()
                .len(),
            MAX_SECRET_LEN
        );
    }

    #[test]
    fn parse_config_secrets_respects_allow_secrets_flag() {
        let raw = "wallhaven_key=wh_123\npixabay_key=pb_789\n";

        let mut blocked = Config::default();
        parse_config_into_with_secrets(&mut blocked, raw, false);
        assert!(blocked.wallhaven_key.is_empty());
        assert!(blocked.pixabay_key.is_empty());

        let mut allowed = Config::default();
        parse_config_into(&mut allowed, raw);
        assert_eq!(allowed.wallhaven_key.as_str(), "wh_123");
        assert_eq!(allowed.pixabay_key.as_str(), "pb_789");
    }

    #[test]
    fn format_config_skips_empty_and_disallowed_keys() {
        let mut cfg = Config {
            wallhaven_key: SecretString::new("wh_secret"),
            pixabay_key: SecretString::new("pb_secret"),
            ..Default::default()
        };

        let with_secrets = cfg.format_config(true);
        assert!(with_secrets.contains("wallhaven_key=wh_secret\n"));
        assert!(with_secrets.contains("pixabay_key=pb_secret\n"));

        let without_secrets = cfg.format_config(false);
        assert!(!without_secrets.contains("wallhaven_key="));
        assert!(!without_secrets.contains("pixabay_key="));

        cfg.wallhaven_key = SecretString::default();
        cfg.pixabay_key = SecretString::default();
        let all_empty = cfg.format_config(true);
        assert!(!all_empty.contains("wallhaven_key="));
        assert!(!all_empty.contains("pixabay_key="));
    }
}
