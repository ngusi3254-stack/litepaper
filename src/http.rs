//! Hardened HTTPS-only WinHTTP client with strict host allowlisting,
//! manual redirect validation, streaming size caps, magic-byte inspection,
//! and atomic file replacement.

use std::cell::RefCell;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{Error as WinError, PCWSTR};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_TIMEOUT};
use windows::Win32::Networking::WinHttp::{
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, ERROR_WINHTTP_HEADER_NOT_FOUND, ERROR_WINHTTP_TIMEOUT,
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD,
    WINHTTP_ADDREQ_FLAG_REPLACE, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
    WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES, WINHTTP_FLAG_REFRESH,
    WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_AUTOLOGON_POLICY, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_CONTENT_TYPE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_FLAG_NUMBER64, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

pub const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_THUMB_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_IMAGE_BYTES: u64 = 60 * 1024 * 1024;
pub const MAX_VIDEO_BYTES: u64 = 150 * 1024 * 1024;
pub const USER_AGENT: &str = "LitePaper/0.1.0 (desktop-wallpaper-app; Windows WinHTTP)";

pub const API_HOSTS: &[&str] = &[
    "www.bing.com",
    "images-api.nasa.gov",
    "images-assets.nasa.gov",
    "science.nasa.gov",
    "wallhaven.cc",
    "pixabay.com",
    "commons.wikimedia.org",
    "raw.githubusercontent.com",
    "cdn.jsdelivr.net",
];

pub const CDN_HOSTS: &[&str] = &[
    "www.bing.com",
    "images-assets.nasa.gov",
    "assets.science.nasa.gov",
    "w.wallhaven.cc",
    "th.wallhaven.cc",
    "cdn.pixabay.com",
    "i.vimeocdn.com",
    "upload.wikimedia.org",
    "thumb.wikimedia.org",
    "raw.githubusercontent.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "cdn.jsdelivr.net",
];

const MAX_URL_BYTES: usize = 2048;
const MAX_REDIRECTS: usize = 5;
const MAX_HEADER_VALUE_BYTES: u32 = 512;
const STREAM_CHUNK_BYTES: usize = 32 * 1024;
const MEDIA_PROBE_BYTES: usize = 64;
const MAX_PART_ATTEMPTS: u32 = 16;

const TIMEOUT_RESOLVE_MS: i32 = 4000;
const TIMEOUT_CONNECT_MS: i32 = 4000;
const TIMEOUT_SEND_MS: i32 = 5000;
const TIMEOUT_RECEIVE_MS: i32 = 10000;

const BLOCKED_MEDIA_CONTENT_TYPES: &[&str] = &[
    "text/html",
    "image/svg+xml",
    "application/json",
    "text/xml",
    "application/xml",
];

static PART_COUNTER: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static HTTP_SESSION: RefCell<Option<WinHttpHandle>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpError {
    InvalidUrl,
    HostBlocked,
    Timeout,
    RateLimited,
    HttpStatus(u32),
    TooLarge,
    BadContent,
    Cancelled,
    Io,
    Network,
}

struct WinHttpHandle(*mut c_void);

impl WinHttpHandle {
    fn new(ptr: *mut c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    fn as_raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: handle is uniquely owned and non-null.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct PartGuard {
    path: PathBuf,
    disarm: bool,
}

impl PartGuard {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            disarm: false,
        }
    }
}

impl Drop for PartGuard {
    fn drop(&mut self) {
        if !self.disarm {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Percent-encodes all bytes outside RFC 3986 unreserved characters using uppercase hex.
pub fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[usize::from(b >> 4)] as char);
            out.push(HEX[usize::from(b & 0x0F)] as char);
        }
    }
    out
}

/// Upgrades a leading `http://` scheme to `https://` and replaces spaces with `%20`.
pub fn encode_url_path_spaces(raw: &str) -> String {
    let upgraded = if let Some(rest) = raw.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        raw.to_string()
    };
    upgraded.replace(' ', "%20")
}

fn parse_https_host_and_target(raw: &str) -> Result<(String, String), HttpError> {
    if raw.is_empty() || raw.len() > MAX_URL_BYTES {
        return Err(HttpError::InvalidUrl);
    }
    if raw
        .bytes()
        .any(|b| b <= 0x20 || b == 0x7F || matches!(b, b'@' | b'\\' | b'#'))
        || raw.chars().any(char::is_whitespace)
    {
        return Err(HttpError::InvalidUrl);
    }

    let after_scheme = raw.strip_prefix("https://").ok_or(HttpError::InvalidUrl)?;

    let split_slash = after_scheme.find('/');
    let split_query = after_scheme.find('?');
    let (authority, object_name) = match (split_slash, split_query) {
        (Some(s), Some(q)) if q < s => (
            after_scheme.get(..q).ok_or(HttpError::InvalidUrl)?,
            format!("/{}", after_scheme.get(q..).ok_or(HttpError::InvalidUrl)?),
        ),
        (Some(s), _) => (
            after_scheme.get(..s).ok_or(HttpError::InvalidUrl)?,
            after_scheme
                .get(s..)
                .ok_or(HttpError::InvalidUrl)?
                .to_string(),
        ),
        (None, Some(q)) => (
            after_scheme.get(..q).ok_or(HttpError::InvalidUrl)?,
            format!("/{}", after_scheme.get(q..).ok_or(HttpError::InvalidUrl)?),
        ),
        (None, None) => (after_scheme, "/".to_string()),
    };

    if authority.is_empty() || !authority.is_ascii() {
        return Err(HttpError::InvalidUrl);
    }
    if authority.bytes().any(|b| matches!(b, b'%' | b'[' | b']')) {
        return Err(HttpError::InvalidUrl);
    }

    let host_raw = match authority.split_once(':') {
        Some((h, port)) => {
            if port != "443" || port.contains(':') {
                return Err(HttpError::InvalidUrl);
            }
            h
        }
        None => authority,
    };

    if host_raw.is_empty()
        || host_raw.starts_with('.')
        || host_raw.ends_with('.')
        || host_raw.contains("..")
        || !host_raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return Err(HttpError::InvalidUrl);
    }

    if host_raw.parse::<Ipv4Addr>().is_ok() || host_raw.parse::<IpAddr>().is_ok() {
        return Err(HttpError::InvalidUrl);
    }
    if let Some(last_label) = host_raw.rsplit('.').next() {
        if !last_label.is_empty() && last_label.bytes().all(|b| b.is_ascii_digit()) {
            return Err(HttpError::InvalidUrl);
        }
    }

    if object_name.is_empty() || !object_name.starts_with('/') {
        return Err(HttpError::InvalidUrl);
    }

    Ok((host_raw.to_ascii_lowercase(), object_name))
}

enum HostPolicy<'a> {
    AllowList(&'a [&'a str]),
    AnyPublicHttps,
}

fn is_public_hostname(host_lower: &str) -> bool {
    if !host_lower.contains('.') {
        return false;
    }
    if host_lower == "localhost"
        || host_lower.ends_with(".localhost")
        || host_lower.ends_with(".local")
        || host_lower.ends_with(".internal")
        || host_lower.ends_with(".lan")
        || host_lower.ends_with(".home.arpa")
    {
        return false;
    }
    true
}

/// Returns true if `raw` is a well-formed HTTPS URL targeting a public hostname on port 443.
pub fn is_valid_public_https_url(raw: &str) -> bool {
    parse_https_host_and_target(raw).is_ok_and(|(host, _)| is_public_hostname(&host))
}

fn validate_url_with_policy(
    raw: &str,
    policy: &HostPolicy<'_>,
) -> Result<(String, String), HttpError> {
    let (host_lower, object_name) = parse_https_host_and_target(raw)?;
    match policy {
        HostPolicy::AllowList(allowed) => {
            let canonical = allowed
                .iter()
                .copied()
                .find(|&h| h == host_lower.as_str())
                .ok_or(HttpError::HostBlocked)?;
            Ok((canonical.to_string(), object_name))
        }
        HostPolicy::AnyPublicHttps => {
            if !is_public_hostname(&host_lower) {
                return Err(HttpError::HostBlocked);
            }
            Ok((host_lower, object_name))
        }
    }
}

/// Validates an HTTPS URL strictly against `allowed_hosts`.
///
/// Returns the compile-time canonical host slice from `allowed_hosts` and the
/// request target (`object_name`) starting with `'/'`.
#[cfg(test)]
pub fn validate_https_url<'a>(
    raw: &str,
    allowed_hosts: &[&'a str],
) -> Result<(&'a str, String), HttpError> {
    let (host_lower, object_name) = parse_https_host_and_target(raw)?;
    let canonical = allowed_hosts
        .iter()
        .copied()
        .find(|&h| h == host_lower.as_str())
        .ok_or(HttpError::HostBlocked)?;

    Ok((canonical, object_name))
}

/// Detects safe image or video formats strictly from leading magic bytes.
pub fn detect_media_ext(header: &[u8], is_video: bool) -> Option<&'static str> {
    if !is_video {
        if header.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Some("jpg");
        }
        if header.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
            return Some("png");
        }
        if header.len() >= 12
            && header.get(0..4) == Some(b"RIFF")
            && header.get(8..12) == Some(b"WEBP")
        {
            return Some("webp");
        }
        if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
            return Some("gif");
        }
        return None;
    }

    if header.len() >= 12 && header.get(4..8) == Some(b"ftyp") {
        return match header.get(8..12) {
            Some(
                b"isom" | b"iso2" | b"iso4" | b"iso5" | b"iso6" | b"mp41" | b"mp42" | b"avc1"
                | b"M4V ",
            ) => Some("mp4"),
            Some(b"qt  ") => Some("mov"),
            _ => None,
        };
    }

    if header.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) && is_webm_ebml_header(header) {
        return Some("webm");
    }

    None
}

fn read_ebml_vint(bytes: &[u8], pos: usize) -> Option<(u64, usize)> {
    let first = *bytes.get(pos)?;
    if first == 0 {
        return None;
    }
    let width = first.leading_zeros() as usize + 1;
    if width > 8 || pos.checked_add(width)? > bytes.len() {
        return None;
    }
    let mask = if width == 8 { 0 } else { 0xFFu8 >> width };
    let mut val = (first & mask) as u64;
    for &b in bytes.get(pos + 1..pos + width)? {
        val = (val << 8) | b as u64;
    }
    Some((val, pos + width))
}

fn is_webm_ebml_header(header: &[u8]) -> bool {
    if !header.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return false;
    }
    let Some((hdr_size, mut pos)) = read_ebml_vint(header, 4) else {
        return false;
    };
    let end = (pos as u64)
        .saturating_add(hdr_size)
        .min(header.len() as u64) as usize;
    while pos < end {
        let Some(&id0) = header.get(pos) else {
            return false;
        };
        let id_len = id0.leading_zeros() as usize + 1;
        if id_len > 4 || pos.checked_add(id_len).is_none_or(|n| n > end) {
            return false;
        }
        let id = &header[pos..pos + id_len];
        let Some((elem_size, data_start)) = read_ebml_vint(header, pos + id_len) else {
            return false;
        };
        let Some(data_end_u64) = (data_start as u64).checked_add(elem_size) else {
            return false;
        };
        if data_end_u64 > end as u64 {
            return false;
        }
        let data_end = data_end_u64 as usize;
        if id == [0x42, 0x82] {
            return &header[data_start..data_end] == b"webm";
        }
        pos = data_end;
    }
    false
}

fn validate_stem(stem: &str) -> Result<(), HttpError> {
    if stem.is_empty() || stem.len() > 64 {
        return Err(HttpError::Io);
    }
    if !stem
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err(HttpError::Io);
    }
    Ok(())
}

/// Verifies every existing ancestor component has no reparse point before creating `dir`.
pub fn ensure_safe_dir(dir: &Path) -> Result<(), HttpError> {
    let mut cur = PathBuf::new();
    for comp in dir.components() {
        cur.push(comp);
        if cur.as_os_str().is_empty() {
            continue;
        }
        match comp {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => continue,
            _ => {}
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if !meta.is_dir() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
                {
                    return Err(HttpError::Io);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&cur).map_err(|_| HttpError::Io)?;
            }
            Err(_) => return Err(HttpError::Io),
        }
    }
    let meta = std::fs::symlink_metadata(dir).map_err(|_| HttpError::Io)?;
    if !meta.is_dir() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
        return Err(HttpError::Io);
    }
    Ok(())
}

fn validate_dst_dir(dst_dir: &Path) -> Result<(), HttpError> {
    ensure_safe_dir(dst_dir)
}

/// Atomically writes `bytes` into `dst` using a unique `create_new` `.part` sibling and
/// `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`.
pub fn write_bytes_atomic(dst: &Path, bytes: &[u8]) -> Result<(), HttpError> {
    let dst_dir = dst.parent().ok_or(HttpError::Io)?;
    ensure_safe_dir(dst_dir)?;
    if let Ok(meta) = std::fs::symlink_metadata(dst) {
        if !meta.is_file() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            return Err(HttpError::Io);
        }
    }
    let (mut file, part_path) = open_unique_part_file(dst_dir, "cache")?;
    let mut guard = PartGuard {
        path: part_path,
        disarm: false,
    };
    file.write_all(bytes).map_err(|_| HttpError::Io)?;
    file.flush().map_err(|_| HttpError::Io)?;
    file.sync_all().map_err(|_| HttpError::Io)?;
    drop(file);

    let part_wide = path_to_wide_null(&guard.path);
    let final_wide = path_to_wide_null(dst);
    // SAFETY: both paths are NUL-terminated UTF-16 in a validated directory without reparse points.
    unsafe {
        MoveFileExW(
            PCWSTR(part_wide.as_ptr()),
            PCWSTR(final_wide.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
        .map_err(|_| HttpError::Io)?;
    }
    guard.disarm = true;
    Ok(())
}

fn open_unique_part_file(dst_dir: &Path, stem: &str) -> Result<(File, PathBuf), HttpError> {
    let pid = std::process::id();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    for _ in 0..MAX_PART_ATTEMPTS {
        let seq = PART_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!(".{stem}.{pid}.{ts}.{seq}.part");
        let path = dst_dir.join(name);
        if path.parent() != Some(dst_dir) {
            return Err(HttpError::Io);
        }
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(HttpError::Io),
        }
    }

    Err(HttpError::Io)
}

fn to_wide_null(s: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    wide.push(0);
    wide
}

fn path_to_wide_null(path: &Path) -> Vec<u16> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    wide
}

fn extract_win32_code(err: &WinError) -> u32 {
    let hr = err.code().0 as u32;
    if (hr & 0xFFFF_0000) == 0x8007_0000 {
        hr & 0xFFFF
    } else {
        hr
    }
}

fn map_winhttp_error(err: WinError) -> HttpError {
    let code = extract_win32_code(&err);
    if code == ERROR_WINHTTP_TIMEOUT || code == ERROR_TIMEOUT.0 {
        HttpError::Timeout
    } else {
        HttpError::Network
    }
}

fn check_budget(start: Instant, deadline: Duration, cancel: &AtomicBool) -> Result<(), HttpError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(HttpError::Cancelled);
    }
    if start.elapsed() > deadline {
        return Err(HttpError::Timeout);
    }
    Ok(())
}

fn is_valid_header_pair(name: &str, value: &str) -> bool {
    if name.is_empty() || name.len() > 128 || value.len() > 4096 {
        return false;
    }
    let name_ok = name.bytes().all(|b| b > 0x20 && b < 0x7F && b != b':');
    let value_ok = value
        .bytes()
        .all(|b| (0x20..0x7F).contains(&b) || b == b'\t');
    name_ok && value_ok
}

fn add_single_header(req: *mut c_void, name: &str, value: &str) -> Result<(), HttpError> {
    if !is_valid_header_pair(name, value) {
        return Err(HttpError::BadContent);
    }
    let line = format!("{name}: {value}\r\n");
    let wide: Vec<u16> = line.encode_utf16().collect();
    // SAFETY: `req` is a valid open request handle and `wide` is a non-empty UTF-16 slice.
    unsafe {
        WinHttpAddRequestHeaders(
            req,
            &wide,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        )
        .map_err(map_winhttp_error)
    }
}

fn query_status_code(req: *mut c_void) -> Result<u32, HttpError> {
    let mut status: u32 = 0;
    let mut buf_len = core::mem::size_of::<u32>() as u32;
    let mut index: u32 = 0;
    // SAFETY: `req` is valid, buffer points to a writable `u32` of length `buf_len`.
    unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut buf_len,
            &mut index,
        )
        .map_err(map_winhttp_error)?;
    }
    Ok(status)
}

fn query_content_length(req: *mut c_void) -> Option<u64> {
    let mut length: u64 = 0;
    let mut buf_len = core::mem::size_of::<u64>() as u32;
    let mut index: u32 = 0;
    // SAFETY: `req` is valid, buffer points to a writable `u64` of length `buf_len`.
    unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER64,
            PCWSTR::null(),
            Some((&mut length as *mut u64).cast()),
            &mut buf_len,
            &mut index,
        )
        .ok()?;
    }
    Some(length)
}

fn query_string_header(
    req: *mut c_void,
    info_level: u32,
    max_bytes: u32,
) -> Result<Option<String>, HttpError> {
    let mut buf_len: u32 = 0;
    let mut index: u32 = 0;
    // SAFETY: sizing probe passes `None` buffer so WinHTTP writes the required byte length.
    let first = unsafe {
        WinHttpQueryHeaders(
            req,
            info_level,
            PCWSTR::null(),
            None,
            &mut buf_len,
            &mut index,
        )
    };
    if let Err(err) = first {
        let code = extract_win32_code(&err);
        if code == ERROR_WINHTTP_HEADER_NOT_FOUND {
            return Ok(None);
        }
        if code != ERROR_INSUFFICIENT_BUFFER.0 {
            return Err(map_winhttp_error(err));
        }
    }
    if buf_len == 0 || buf_len > max_bytes {
        return Err(HttpError::InvalidUrl);
    }

    let u16_cap = (buf_len as usize).saturating_add(1) / 2;
    let mut buf = vec![0u16; u16_cap];
    index = 0;
    // SAFETY: `buf` holds at least `buf_len` bytes for the second header query call.
    unsafe {
        WinHttpQueryHeaders(
            req,
            info_level,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut buf_len,
            &mut index,
        )
        .map_err(map_winhttp_error)?;
    }
    let u16_len = (buf_len as usize) / 2;
    let slice = buf.get(..u16_len).ok_or(HttpError::Network)?;
    let trimmed = slice
        .iter()
        .position(|&c| c == 0)
        .and_then(|end| slice.get(..end))
        .unwrap_or(slice);
    let value = String::from_utf16(trimmed).map_err(|_| HttpError::InvalidUrl)?;
    Ok(Some(value))
}

fn check_media_content_type(req: *mut c_void) -> Result<(), HttpError> {
    let header = match query_string_header(req, WINHTTP_QUERY_CONTENT_TYPE, MAX_HEADER_VALUE_BYTES)
    {
        Ok(val) => val,
        Err(HttpError::InvalidUrl) => return Err(HttpError::BadContent),
        Err(e) => return Err(e),
    };
    if let Some(ct) = header {
        let normalized = ct.trim().to_ascii_lowercase();
        if BLOCKED_MEDIA_CONTENT_TYPES
            .iter()
            .any(|blocked| normalized.starts_with(blocked))
        {
            return Err(HttpError::BadContent);
        }
    }
    Ok(())
}

fn resolve_redirect_location(
    current_host: &str,
    current_object_name: &str,
    location: &str,
) -> Result<String, HttpError> {
    if location.is_empty() || location.len() > MAX_URL_BYTES {
        return Err(HttpError::InvalidUrl);
    }
    if location
        .bytes()
        .any(|b| b <= 0x20 || b == 0x7F || matches!(b, b'\\' | b'#' | b'@'))
        || location.chars().any(char::is_whitespace)
    {
        return Err(HttpError::InvalidUrl);
    }

    if location.starts_with("https://") {
        return Ok(location.to_string());
    }
    if location.starts_with("http://") {
        return Err(HttpError::InvalidUrl);
    }
    if location.starts_with("//") {
        return Ok(format!("https:{location}"));
    }
    if location.starts_with('/') {
        return Ok(format!("https://{current_host}{location}"));
    }

    // Reject arbitrary schemes such as `ftp:`, `file:`, or `javascript:`.
    let path_end = location.find(['/', '?']).unwrap_or(location.len());
    if location
        .get(..path_end)
        .is_some_and(|prefix| prefix.contains(':'))
    {
        return Err(HttpError::InvalidUrl);
    }

    let current_path = current_object_name
        .split_once('?')
        .map_or(current_object_name, |(p, _)| p);

    if location.starts_with('?') {
        return Ok(format!("https://{current_host}{current_path}{location}"));
    }

    let dir = match current_path.rfind('/') {
        Some(idx) => current_path.get(..=idx).unwrap_or("/"),
        None => "/",
    };
    Ok(format!("https://{current_host}{dir}{location}"))
}

fn create_session() -> Result<WinHttpHandle, HttpError> {
    let ua_wide = to_wide_null(USER_AGENT);
    // SAFETY: `ua_wide` is NUL-terminated UTF-16; proxy strings are null for automatic proxy.
    let session_ptr = unsafe {
        WinHttpOpen(
            PCWSTR(ua_wide.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    let session = WinHttpHandle::new(session_ptr).ok_or(HttpError::Network)?;

    // SAFETY: `session` is valid and timeouts are strictly positive (non-zero DNS resolve).
    unsafe {
        WinHttpSetTimeouts(
            session.as_raw(),
            TIMEOUT_RESOLVE_MS,
            TIMEOUT_CONNECT_MS,
            TIMEOUT_SEND_MS,
            TIMEOUT_RECEIVE_MS,
        )
        .map_err(map_winhttp_error)?;
    }

    let redirect_never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
    // SAFETY: `session` is valid and `redirect_never` is a 4-byte DWORD option buffer.
    unsafe {
        WinHttpSetOption(
            Some(session.as_raw().cast_const()),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_never),
        )
        .map_err(map_winhttp_error)?;
    }

    let tls12_13 =
        (WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3).to_ne_bytes();
    // SAFETY: `session` is valid and `tls12_13` is a 4-byte DWORD bitmask.
    let tls_res = unsafe {
        WinHttpSetOption(
            Some(session.as_raw().cast_const()),
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            Some(&tls12_13),
        )
    };
    if tls_res.is_err() {
        let tls12_only = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2.to_ne_bytes();
        // SAFETY: fallback strictly to TLS 1.2; fail closed if unsupported.
        unsafe {
            WinHttpSetOption(
                Some(session.as_raw().cast_const()),
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                Some(&tls12_only),
            )
            .map_err(map_winhttp_error)?;
        }
    }

    Ok(session)
}

fn with_session<R>(f: impl FnOnce(*mut c_void) -> Result<R, HttpError>) -> Result<R, HttpError> {
    let session = match HTTP_SESSION.with(|slot| slot.borrow_mut().take()) {
        Some(existing) => existing,
        None => create_session()?,
    };
    // Temporarily take ownership so no RefCell borrow is held across WinHTTP calls.
    let res = f(session.as_raw());
    HTTP_SESSION.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.is_none() {
            *guard = Some(session);
        }
    });
    res
}

fn configure_request_handle(req: *mut c_void) -> Result<(), HttpError> {
    let redirect_never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
    // SAFETY: `req` is valid and buffer is a 4-byte DWORD.
    unsafe {
        WinHttpSetOption(
            Some(req.cast_const()),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_never),
        )
        .map_err(map_winhttp_error)?;
    }

    let disable_flags = (WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION).to_ne_bytes();
    // SAFETY: `req` is valid and buffer is a 4-byte DWORD.
    unsafe {
        WinHttpSetOption(
            Some(req.cast_const()),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disable_flags),
        )
        .map_err(map_winhttp_error)?;
    }

    let autologon_high = WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH.to_ne_bytes();
    // SAFETY: `req` is valid and buffer is a 4-byte DWORD.
    unsafe {
        WinHttpSetOption(
            Some(req.cast_const()),
            WINHTTP_OPTION_AUTOLOGON_POLICY,
            Some(&autologon_high),
        )
        .map_err(map_winhttp_error)?;
    }

    Ok(())
}

fn should_skip_caller_header(name: &str, force_identity: bool) -> bool {
    if name.eq_ignore_ascii_case("host")
        || name.eq_ignore_ascii_case("content-length")
        || name.eq_ignore_ascii_case("transfer-encoding")
        || name.eq_ignore_ascii_case("connection")
    {
        return true;
    }
    force_identity && name.eq_ignore_ascii_case("accept-encoding")
}

#[allow(clippy::too_many_arguments)]
fn perform_streaming_get<F>(
    url: &str,
    policy: HostPolicy<'_>,
    extra_headers: &[(&str, &str)],
    force_identity: bool,
    reject_non_media_ct: bool,
    max_bytes: u64,
    deadline: Duration,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<(), HttpError>
where
    F: FnMut(&[u8]) -> Result<(), HttpError>,
{
    let start = Instant::now();
    check_budget(start, deadline, cancel)?;

    let (mut current_host, mut current_obj) = validate_url_with_policy(url, &policy)?;
    let verb_wide = to_wide_null("GET");
    let mut send_extra_headers = true;

    with_session(|session| {
        for hop in 0..=MAX_REDIRECTS {
            check_budget(start, deadline, cancel)?;

            let host_wide = to_wide_null(&current_host);
            // SAFETY: `session` is valid, `host_wide` is NUL-terminated allowlisted host.
            let conn_ptr = unsafe {
                WinHttpConnect(
                    session,
                    PCWSTR(host_wide.as_ptr()),
                    INTERNET_DEFAULT_HTTPS_PORT,
                    0,
                )
            };
            let conn = WinHttpHandle::new(conn_ptr).ok_or(HttpError::Network)?;

            let obj_wide = to_wide_null(&current_obj);
            // SAFETY: `conn` is valid, `verb_wide` and `obj_wide` are NUL-terminated UTF-16.
            // Certificate validation flags are intentionally never relaxed.
            let req_ptr = unsafe {
                WinHttpOpenRequest(
                    conn.as_raw(),
                    PCWSTR(verb_wide.as_ptr()),
                    PCWSTR(obj_wide.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    core::ptr::null(),
                    WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
                )
            };
            let req = WinHttpHandle::new(req_ptr).ok_or(HttpError::Network)?;

            configure_request_handle(req.as_raw())?;

            if send_extra_headers {
                for &(name, value) in extra_headers {
                    if !should_skip_caller_header(name, force_identity) {
                        add_single_header(req.as_raw(), name, value)?;
                    }
                }
            }
            if force_identity {
                add_single_header(req.as_raw(), "Accept-Encoding", "identity")?;
            }

            // SAFETY: `req` is a valid configured request handle.
            unsafe {
                WinHttpSendRequest(req.as_raw(), None, None, 0, 0, 0).map_err(map_winhttp_error)?;
            }
            check_budget(start, deadline, cancel)?;

            // SAFETY: `WinHttpSendRequest` succeeded on `req`.
            unsafe {
                WinHttpReceiveResponse(req.as_raw(), core::ptr::null_mut())
                    .map_err(map_winhttp_error)?;
            }
            check_budget(start, deadline, cancel)?;

            let status = query_status_code(req.as_raw())?;
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if hop >= MAX_REDIRECTS {
                    return Err(HttpError::Network);
                }
                let max_loc_bytes = (MAX_URL_BYTES as u32).saturating_add(2).saturating_mul(2);
                let location =
                    query_string_header(req.as_raw(), WINHTTP_QUERY_LOCATION, max_loc_bytes)?
                        .ok_or(HttpError::HttpStatus(status))?;
                let resolved = resolve_redirect_location(&current_host, &current_obj, &location)?;
                let (next_host, next_obj) = validate_url_with_policy(&resolved, &policy)?;
                if next_host != current_host {
                    // Permanently strip caller headers after any cross-host redirect.
                    send_extra_headers = false;
                }
                current_host = next_host;
                current_obj = next_obj;
                continue;
            }

            if status == 429 {
                return Err(HttpError::RateLimited);
            }
            if status != 200 {
                return Err(HttpError::HttpStatus(status));
            }

            if let Some(cl) = query_content_length(req.as_raw()) {
                if cl > max_bytes {
                    return Err(HttpError::TooLarge);
                }
            }
            if reject_non_media_ct {
                check_media_content_type(req.as_raw())?;
            }

            let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
            let mut total: u64 = 0;

            loop {
                check_budget(start, deadline, cancel)?;
                let mut bytes_read: u32 = 0;
                // SAFETY: `req` has received response headers and `buf` is writable for `buf.len()`.
                unsafe {
                    WinHttpReadData(
                        req.as_raw(),
                        buf.as_mut_ptr().cast(),
                        buf.len() as u32,
                        &mut bytes_read,
                    )
                    .map_err(map_winhttp_error)?;
                }
                if bytes_read == 0 {
                    return Ok(());
                }
                total = total
                    .checked_add(u64::from(bytes_read))
                    .ok_or(HttpError::TooLarge)?;
                if total > max_bytes {
                    return Err(HttpError::TooLarge);
                }
                let chunk = buf.get(..bytes_read as usize).ok_or(HttpError::Network)?;
                on_chunk(chunk)?;
            }
        }

        Err(HttpError::Network)
    })
}

/// Fetches an HTTPS resource into memory with strict allowlisting and byte/time limits.
pub fn http_get_bytes(
    url: &str,
    allowed_hosts: &[&str],
    extra_headers: &[(&str, &str)],
    max_bytes: u64,
    deadline: Duration,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, HttpError> {
    http_get_bytes_policy(
        url,
        HostPolicy::AllowList(allowed_hosts),
        extra_headers,
        max_bytes,
        deadline,
        cancel,
    )
}

/// Fetches a user-configured public HTTPS Workshop feed resource (blocking IPs/local hosts).
pub fn http_get_bytes_custom_https(
    url: &str,
    max_bytes: u64,
    deadline: Duration,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, HttpError> {
    http_get_bytes_policy(
        url,
        HostPolicy::AnyPublicHttps,
        &[],
        max_bytes,
        deadline,
        cancel,
    )
}

fn http_get_bytes_policy(
    url: &str,
    policy: HostPolicy<'_>,
    extra_headers: &[(&str, &str)],
    max_bytes: u64,
    deadline: Duration,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, HttpError> {
    let mut out = Vec::new();
    perform_streaming_get(
        url,
        policy,
        extra_headers,
        false,
        false,
        max_bytes,
        deadline,
        cancel,
        |chunk| {
            out.try_reserve(chunk.len())
                .map_err(|_| HttpError::TooLarge)?;
            out.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    Ok(out)
}

/// Downloads an HTTPS image or video into `dst_dir/<stem>.<ext>` atomically.
///
/// `stem` must be `1..=64` bytes matching `[a-z0-9_-]` (returns `HttpError::Io` otherwise).
#[allow(clippy::too_many_arguments)]
pub fn http_download_to_file(
    url: &str,
    allowed_hosts: &[&str],
    extra_headers: &[(&str, &str)],
    dst_dir: &Path,
    stem: &str,
    is_video: bool,
    max_bytes: u64,
    deadline: Duration,
    cancel: &AtomicBool,
) -> Result<PathBuf, HttpError> {
    http_download_to_file_policy(
        url,
        HostPolicy::AllowList(allowed_hosts),
        extra_headers,
        dst_dir,
        stem,
        is_video,
        max_bytes,
        deadline,
        cancel,
    )
}

/// Downloads an image or video from a user-configured public HTTPS Workshop feed atomically.
#[allow(clippy::too_many_arguments)]
pub fn http_download_to_file_custom_https(
    url: &str,
    dst_dir: &Path,
    stem: &str,
    is_video: bool,
    max_bytes: u64,
    deadline: Duration,
    cancel: &AtomicBool,
) -> Result<PathBuf, HttpError> {
    http_download_to_file_policy(
        url,
        HostPolicy::AnyPublicHttps,
        &[],
        dst_dir,
        stem,
        is_video,
        max_bytes,
        deadline,
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
fn http_download_to_file_policy(
    url: &str,
    policy: HostPolicy<'_>,
    extra_headers: &[(&str, &str)],
    dst_dir: &Path,
    stem: &str,
    is_video: bool,
    max_bytes: u64,
    deadline: Duration,
    cancel: &AtomicBool,
) -> Result<PathBuf, HttpError> {
    validate_stem(stem)?;
    validate_dst_dir(dst_dir)?;

    let mut file_and_guard: Option<(File, PartGuard)> = None;
    let mut probe = Vec::with_capacity(MEDIA_PROBE_BYTES);
    let mut detected_ext: Option<&'static str> = None;

    perform_streaming_get(
        url,
        policy,
        extra_headers,
        true,
        true,
        max_bytes,
        deadline,
        cancel,
        |chunk| {
            if file_and_guard.is_none() {
                let (file, part_path) = open_unique_part_file(dst_dir, stem)?;
                file_and_guard = Some((file, PartGuard::new(part_path)));
            }

            if detected_ext.is_none() {
                let remaining = MEDIA_PROBE_BYTES.saturating_sub(probe.len());
                if remaining > 0 {
                    let take = remaining.min(chunk.len());
                    if let Some(prefix) = chunk.get(..take) {
                        probe.extend_from_slice(prefix);
                    }
                }
                if let Some(ext) = detect_media_ext(&probe, is_video) {
                    detected_ext = Some(ext);
                } else if probe.len() >= MEDIA_PROBE_BYTES {
                    return Err(HttpError::BadContent);
                }
            }

            let Some((file, _)) = file_and_guard.as_mut() else {
                return Err(HttpError::Io);
            };
            file.write_all(chunk).map_err(|_| HttpError::Io)?;
            Ok(())
        },
    )?;

    let (mut file, mut guard) = file_and_guard.ok_or(HttpError::BadContent)?;
    let ext = match detected_ext.or_else(|| detect_media_ext(&probe, is_video)) {
        Some(ext) => ext,
        None => return Err(HttpError::BadContent),
    };

    file.flush().map_err(|_| HttpError::Io)?;
    file.sync_all().map_err(|_| HttpError::Io)?;
    // Close file handle before atomic rename on Windows.
    drop(file);

    let final_path = dst_dir.join(format!("{stem}.{ext}"));
    if final_path.parent() != Some(dst_dir) {
        return Err(HttpError::Io);
    }

    let part_wide = path_to_wide_null(&guard.path);
    let final_wide = path_to_wide_null(&final_path);
    // SAFETY: both paths are NUL-terminated UTF-16; existing destination is atomically replaced
    // without deleting it first.
    unsafe {
        MoveFileExW(
            PCWSTR(part_wide.as_ptr()),
            PCWSTR(final_wide.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
        .map_err(|_| HttpError::Io)?;
    }

    guard.disarm = true;
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_https_urls_strictly() {
        let ok = validate_https_url(
            "https://www.bing.com/HPImageArchive.aspx?format=js",
            API_HOSTS,
        );
        assert_eq!(
            ok,
            Ok(("www.bing.com", "/HPImageArchive.aspx?format=js".to_string()))
        );

        let ok_port = validate_https_url("https://Wallhaven.CC:443/api/v1/search", API_HOSTS);
        assert_eq!(ok_port, Ok(("wallhaven.cc", "/api/v1/search".to_string())));

        let ok_root = validate_https_url("https://pixabay.com", API_HOSTS);
        assert_eq!(ok_root, Ok(("pixabay.com", "/".to_string())));

        let ok_query = validate_https_url("https://pixabay.com?k=1", API_HOSTS);
        assert_eq!(ok_query, Ok(("pixabay.com", "/?k=1".to_string())));

        assert_eq!(
            validate_https_url("http://www.bing.com/a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("HTTPS://www.bing.com/a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://www.bing.com:8443/a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://user@www.bing.com/a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://www.bing.com\\evil/a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://www.bing.com/a\r\nX: y", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://127.0.0.1/a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://[::1]/a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://evilwallhaven.cc/a", API_HOSTS),
            Err(HttpError::HostBlocked)
        );
        assert_eq!(
            validate_https_url("https://www.bing.com/a#frag", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://www.bing.com./a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
        assert_eq!(
            validate_https_url("https://www%2ebing.com/a", API_HOSTS),
            Err(HttpError::InvalidUrl)
        );
    }

    #[test]
    fn detects_media_magic_and_rejects_unsafe_containers() {
        assert_eq!(
            detect_media_ext(&[0xFF, 0xD8, 0xFF, 0xE0], false),
            Some("jpg")
        );
        assert_eq!(
            detect_media_ext(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A], false),
            Some("png")
        );
        assert_eq!(
            detect_media_ext(b"RIFF\x10\x00\x00\x00WEBP", false),
            Some("webp")
        );
        assert_eq!(detect_media_ext(b"GIF87a", false), Some("gif"));
        assert_eq!(detect_media_ext(b"GIF89a", false), Some("gif"));
        assert_eq!(detect_media_ext(b"<svg xmlns=", false), None);

        assert_eq!(
            detect_media_ext(b"\x00\x00\x00\x18ftypisom", true),
            Some("mp4")
        );
        assert_eq!(
            detect_media_ext(b"\x00\x00\x00\x18ftypmp42", true),
            Some("mp4")
        );
        assert_eq!(
            detect_media_ext(b"\x00\x00\x00\x18ftypM4V ", true),
            Some("mp4")
        );
        assert_eq!(
            detect_media_ext(b"\x00\x00\x00\x14ftypqt  ", true),
            Some("mov")
        );
        assert_eq!(detect_media_ext(b"\x00\x00\x00\x18ftypheic", true), None);
        assert_eq!(detect_media_ext(b"\x00\x00\x00\x18ftypavif", true), None);

        let mut webm = vec![0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x82, 0x84];
        webm.extend_from_slice(b"webm");
        assert_eq!(detect_media_ext(&webm, true), Some("webm"));

        let mut mkv = vec![0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x82, 0x88];
        mkv.extend_from_slice(b"matroska");
        assert_eq!(detect_media_ext(&mkv, true), None);

        // Reject spoofed DocType prefix and non-DocType "webm" substring.
        let mut fake_doctype = vec![0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x82, 0x8B];
        fake_doctype.extend_from_slice(b"webmatroska");
        assert_eq!(detect_media_ext(&fake_doctype, true), None);

        let mut wrong_elem = vec![0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x84];
        wrong_elem.extend_from_slice(b"webm");
        assert_eq!(detect_media_ext(&wrong_elem, true), None);
    }

    #[test]
    fn percent_encodes_and_upgrades_spaces() {
        assert_eq!(percent_encode("azAZ09-_.~"), "azAZ09-_.~");
        assert_eq!(percent_encode("a b/é?"), "a%20b%2F%C3%A9%3F");
        assert_eq!(
            encode_url_path_spaces("http://images-assets.nasa.gov/a b c.jpg"),
            "https://images-assets.nasa.gov/a%20b%20c.jpg"
        );
        assert_eq!(
            encode_url_path_spaces("https://www.bing.com/x y"),
            "https://www.bing.com/x%20y"
        );
    }

    #[test]
    fn validates_file_stems() {
        assert!(validate_stem("bing_2026-01").is_ok());
        assert!(validate_stem(&"a".repeat(64)).is_ok());
        assert!(validate_stem("").is_err());
        assert!(validate_stem(&"a".repeat(65)).is_err());
        assert!(validate_stem("Upper").is_err());
        assert!(validate_stem("../evil").is_err());
        assert!(validate_stem("a.jpg").is_err());
        assert!(validate_stem("a b").is_err());
    }
}
