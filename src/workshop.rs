//! Pure-Rust Workshop core: SHA-256 verification, catalog v1 schema parsing,
//! local `.lpwall` manifest parsing, taxonomy enums, and atomic favorites storage.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use crate::config::Config;
use crate::http::{is_valid_public_https_url, write_bytes_atomic};
use crate::json::{parse_json, JsonValue};

pub const DEFAULT_WORKSHOP_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/ngusi3254-stack/litepaper-workshop/main/catalog.json";

const MAX_CATALOG_ENTRIES: usize = 256;
const MAX_FAVORITES: usize = 256;
const MAX_TAGS_PER_ENTRY: usize = 8;
const MAX_TAG_CHARS: usize = 24;
const MAX_AUTHOR_CHARS: usize = 48;
const MAX_TITLE_CHARS: usize = 80;
const MAX_ID_CHARS: usize = 64;
const MAX_PREVIEW_FRAMES: u8 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorkshopKind {
    #[default]
    All,
    Shader,
    Video,
    Image,
}

impl WorkshopKind {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "shader" | "hlsl" => Some(Self::Shader),
            "video" | "mp4" | "webm" => Some(Self::Video),
            "image" | "photo" | "static" => Some(Self::Image),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Shader => "shader",
            Self::Video => "video",
            Self::Image => "image",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorkshopCategory {
    #[default]
    All,
    Anime,
    Cyberpunk,
    Space,
    Nature,
    Lofi,
    Minimal,
    Abstract,
}

impl WorkshopCategory {
    #[allow(dead_code)]
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Anime,
        Self::Cyberpunk,
        Self::Space,
        Self::Nature,
        Self::Lofi,
        Self::Minimal,
        Self::Abstract,
    ];

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "anime" => Self::Anime,
            "cyberpunk" | "neon" | "synthwave" => Self::Cyberpunk,
            "space" | "scifi" | "sci-fi" | "galaxy" => Self::Space,
            "nature" | "landscape" | "scenery" => Self::Nature,
            "lofi" | "lo-fi" | "cozy" | "rain" => Self::Lofi,
            "minimal" | "minimalist" | "dark" => Self::Minimal,
            "abstract" | "geometric" => Self::Abstract,
            _ => Self::All,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Anime => "anime",
            Self::Cyberpunk => "cyberpunk",
            Self::Space => "space",
            Self::Nature => "nature",
            Self::Lofi => "lofi",
            Self::Minimal => "minimal",
            Self::Abstract => "abstract",
        }
    }

    pub fn search_keyword(self) -> &'static str {
        match self {
            Self::All => "",
            Self::Anime => "anime",
            Self::Cyberpunk => "cyberpunk",
            Self::Space => "space nebula",
            Self::Nature => "landscape nature",
            Self::Lofi => "lofi night rain",
            Self::Minimal => "minimalist",
            Self::Abstract => "abstract",
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkshopSort {
    Featured,
    Newest,
    Top4k,
    Lightest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogEntry {
    pub id: String,
    pub title: String,
    pub author: String,
    pub kind: WorkshopKind,
    pub category: WorkshopCategory,
    pub tags: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub size_bytes: u64,
    pub thumb_url: String,
    pub preview_strip_url: Option<String>,
    pub preview_frames: u8,
    pub download_url: String,
    pub sha256: Option<String>,
    pub featured: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LpwallManifest {
    pub id: String,
    pub title: String,
    pub author: String,
    pub kind: WorkshopKind,
    pub category: WorkshopCategory,
    pub entry_file: String,
    pub thumb_file: Option<String>,
    pub fps: u32,
}

/// Sanitizes display strings from untrusted JSON manifests.
pub fn sanitize_label(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_space = true;
    let mut count = 0usize;
    for ch in raw.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
            )
        {
            continue;
        }
        let is_sp = ch.is_whitespace();
        if is_sp {
            if prev_space {
                continue;
            }
            if count >= max_chars {
                break;
            }
            out.push(' ');
            count += 1;
            prev_space = true;
        } else {
            if count >= max_chars {
                break;
            }
            out.push(ch);
            count += 1;
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_CHARS
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[allow(dead_code)]
fn validate_safe_rel_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains(':')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn parse_workshop_catalog(raw: &[u8]) -> Result<Vec<CatalogEntry>, &'static str> {
    let root = parse_json(raw).map_err(|_| "invalid json")?;
    let version = root.get("version").and_then(JsonValue::as_u64);
    if version != Some(1) {
        return Err("unsupported catalog version");
    }
    let arr = root
        .get("items")
        .and_then(JsonValue::as_array)
        .ok_or("missing items array")?;

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for item in arr.iter().take(MAX_CATALOG_ENTRIES) {
        let Some(id_raw) = item.get("id").and_then(JsonValue::as_str) else {
            continue;
        };
        let id = id_raw.trim().to_ascii_lowercase();
        if !is_valid_id(&id) || !seen.insert(id.clone()) {
            continue;
        }
        let Some(kind) = item
            .get("kind")
            .and_then(JsonValue::as_str)
            .and_then(WorkshopKind::from_str)
        else {
            continue;
        };
        let Some(download_url_raw) = item.get("download_url").and_then(JsonValue::as_str) else {
            continue;
        };
        let download_url = download_url_raw.trim();
        if !is_valid_public_https_url(download_url) {
            continue;
        }
        let thumb_url = item
            .get("thumb_url")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|u| is_valid_public_https_url(u))
            .unwrap_or("")
            .to_string();
        if thumb_url.is_empty() && kind != WorkshopKind::Shader {
            continue;
        }

        let sha256 = match item.get("sha256").and_then(JsonValue::as_str) {
            Some(s) if !s.trim().is_empty() => {
                let norm = s.trim().to_ascii_lowercase();
                if !is_valid_sha256_hex(&norm) {
                    continue;
                }
                Some(norm)
            }
            _ => None,
        };

        let preview_strip_url = item
            .get("preview_strip_url")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|u| is_valid_public_https_url(u))
            .map(str::to_string);
        let preview_frames = item
            .get("preview_frames")
            .and_then(JsonValue::as_u64)
            .map(|n| n.min(u64::from(MAX_PREVIEW_FRAMES)) as u8)
            .unwrap_or(if preview_strip_url.is_some() { 6 } else { 1 });

        let title = item
            .get("title")
            .and_then(JsonValue::as_str)
            .map(|t| sanitize_label(t, MAX_TITLE_CHARS))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| id.clone());
        let author = item
            .get("author")
            .and_then(JsonValue::as_str)
            .map(|a| sanitize_label(a, MAX_AUTHOR_CHARS))
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "Community".to_string());
        let category = item
            .get("category")
            .and_then(JsonValue::as_str)
            .map(WorkshopCategory::from_str)
            .unwrap_or(WorkshopCategory::All);

        let mut tags = Vec::new();
        if let Some(tag_arr) = item.get("tags").and_then(JsonValue::as_array) {
            for t in tag_arr.iter().take(MAX_TAGS_PER_ENTRY) {
                if let Some(ts) = t.as_str() {
                    let clean = sanitize_label(ts, MAX_TAG_CHARS).to_ascii_lowercase();
                    if !clean.is_empty() {
                        tags.push(clean);
                    }
                }
            }
        }

        let width = item
            .get("width")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32;
        let height = item
            .get("height")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32;
        let fps = item
            .get("fps")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0)
            .min(240) as u32;
        let size_bytes = item
            .get("size_bytes")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        let featured = item
            .get("featured")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);

        out.push(CatalogEntry {
            id,
            title,
            author,
            kind,
            category,
            tags,
            width,
            height,
            fps,
            size_bytes,
            thumb_url,
            preview_strip_url,
            preview_frames,
            download_url: download_url.to_string(),
            sha256,
            featured,
        });
    }

    Ok(out)
}

#[allow(dead_code)]
pub fn parse_lpwall_manifest(raw: &[u8]) -> Result<LpwallManifest, &'static str> {
    let root = parse_json(raw).map_err(|_| "invalid json")?;
    let id = root
        .get("id")
        .and_then(JsonValue::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_valid_id(s))
        .ok_or("invalid manifest id")?;
    let title = root
        .get("title")
        .and_then(JsonValue::as_str)
        .map(|t| sanitize_label(t, MAX_TITLE_CHARS))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| id.clone());
    let author = root
        .get("author")
        .and_then(JsonValue::as_str)
        .map(|a| sanitize_label(a, MAX_AUTHOR_CHARS))
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| "Local".to_string());
    let kind = root
        .get("kind")
        .and_then(JsonValue::as_str)
        .and_then(WorkshopKind::from_str)
        .ok_or("invalid manifest kind")?;
    let category = root
        .get("category")
        .and_then(JsonValue::as_str)
        .map(WorkshopCategory::from_str)
        .unwrap_or(WorkshopCategory::All);
    let entry_file = root
        .get("entry")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|f| validate_safe_rel_filename(f))
        .ok_or("invalid entry filename")?
        .to_string();
    let thumb_file = root
        .get("thumb")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|f| validate_safe_rel_filename(f))
        .map(str::to_string);
    let fps = root
        .get("fps")
        .and_then(JsonValue::as_u64)
        .unwrap_or(30)
        .clamp(1, 240) as u32;

    Ok(LpwallManifest {
        id,
        title,
        author,
        kind,
        category,
        entry_file,
        thumb_file,
        fps,
    })
}

pub fn load_favorites() -> HashSet<String> {
    let mut set = HashSet::new();
    if let Ok(text) = fs::read_to_string(Config::favorites_path()) {
        for line in text.lines() {
            if set.len() >= MAX_FAVORITES {
                break;
            }
            let key = line.trim();
            if !key.is_empty() && key.len() <= 96 && !key.chars().any(char::is_control) {
                set.insert(key.to_string());
            }
        }
    }
    set
}

pub fn save_favorites(favs: &HashSet<String>) {
    let mut keys: Vec<&str> = favs.iter().map(String::as_str).collect();
    keys.sort_unstable();
    let mut out = String::new();
    for k in keys.into_iter().take(MAX_FAVORITES) {
        out.push_str(k);
        out.push('\n');
    }
    let path = Config::favorites_path();
    if let Some(parent) = path.parent() {
        let _ = crate::http::ensure_safe_dir(parent);
    }
    let _ = write_bytes_atomic(&path, out.as_bytes());
}

pub fn format_size_compact(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{bytes} B")
    }
}

// ============================================================================
// Pure-Rust FIPS 180-4 SHA-256
// ============================================================================

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            h: [
                0x6a09_e667,
                0xbb67_ae85,
                0x3c6e_f372,
                0xa54f_f53a,
                0x510e_527f,
                0x9b05_688c,
                0x1f83_d9ab,
                0x5be0_cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    fn compress(h: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, slot) in w.iter_mut().enumerate().take(16) {
            let b = i * 4;
            *slot = u32::from_be_bytes([block[b], block[b + 1], block[b + 2], block[b + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress(&mut self.h, &self.buf);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            Self::compress(&mut self.h, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_bytes.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for slot in &mut self.buf[self.buf_len..64] {
                *slot = 0;
            }
            Self::compress(&mut self.h, &self.buf);
            self.buf_len = 0;
        }
        for slot in &mut self.buf[self.buf_len..56] {
            *slot = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        Self::compress(&mut self.h, &self.buf);

        let mut out = [0u8; 32];
        for (i, word) in self.h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0F) as usize] as char);
    }
    s
}

#[cfg(test)]
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    to_hex(&hasher.finalize())
}

pub fn sha256_file_hex(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(to_hex(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn parse_catalog_validates_entries_and_rejects_bad_urls_or_hashes() {
        let raw = br#"{
            "version": 1,
            "items": [
                {
                    "id": "neon-rain",
                    "title": "Neon Rain Loop",
                    "author": "LitePaper",
                    "kind": "video",
                    "category": "cyberpunk",
                    "tags": ["rain", "city", "4k"],
                    "width": 1920,
                    "height": 1080,
                    "fps": 60,
                    "size_bytes": 4194304,
                    "thumb_url": "https://cdn.example.org/neon.jpg",
                    "preview_strip_url": "https://cdn.example.org/neon_strip.jpg",
                    "preview_frames": 6,
                    "download_url": "https://cdn.example.org/neon.mp4",
                    "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                    "featured": true
                },
                {
                    "id": "bad-http",
                    "kind": "image",
                    "thumb_url": "http://cdn.example.org/a.jpg",
                    "download_url": "http://cdn.example.org/a.jpg"
                },
                {
                    "id": "bad-local",
                    "kind": "image",
                    "thumb_url": "https://127.0.0.1/a.jpg",
                    "download_url": "https://127.0.0.1/a.jpg"
                },
                {
                    "id": "bad-sha",
                    "kind": "image",
                    "thumb_url": "https://cdn.example.org/b.jpg",
                    "download_url": "https://cdn.example.org/b.jpg",
                    "sha256": "not-hex"
                },
                {
                    "id": "neon-rain",
                    "kind": "video",
                    "thumb_url": "https://cdn.example.org/dup.jpg",
                    "download_url": "https://cdn.example.org/dup.mp4"
                }
            ]
        }"#;

        let items = parse_workshop_catalog(raw).ok().unwrap_or_default();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "neon-rain");
        assert_eq!(items[0].kind, WorkshopKind::Video);
        assert_eq!(items[0].category, WorkshopCategory::Cyberpunk);
        assert_eq!(items[0].preview_frames, 6);
        assert!(items[0].featured);
        assert!(parse_workshop_catalog(br#"{"version":2,"items":[]}"#).is_err());
    }

    #[test]
    fn parse_lpwall_manifest_rejects_traversal() {
        let good = br#"{
            "id": "my_shader",
            "title": "My Shader",
            "kind": "shader",
            "category": "space",
            "entry": "main.hlsl",
            "thumb": "thumb.png"
        }"#;
        assert!(parse_lpwall_manifest(good).is_ok());

        let bad = br#"{
            "id": "evil",
            "kind": "shader",
            "entry": "../evil.hlsl"
        }"#;
        assert!(parse_lpwall_manifest(bad).is_err());
    }

    #[test]
    fn public_https_url_helper_rejects_private_targets() {
        assert!(is_valid_public_https_url(
            "https://raw.githubusercontent.com/org/repo/main/catalog.json"
        ));
        assert!(!is_valid_public_https_url("http://example.com/a.json"));
        assert!(!is_valid_public_https_url("https://localhost/a.json"));
        assert!(!is_valid_public_https_url("https://nas.local/a.json"));
        assert!(!is_valid_public_https_url("https://192.168.1.1/a.json"));
        assert!(!is_valid_public_https_url("https://intranet/a.json"));
    }
}
