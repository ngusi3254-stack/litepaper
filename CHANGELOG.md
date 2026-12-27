# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-27

### Added
- Native Rust Windows 10/11 (incl. 24H2 / 25H2 build 26100/26200+) live wallpaper engine using only `windows = "0.58"` and `windows-core = "0.58"`.
- Classic sibling `WorkerW` and Win11 raised-desktop `Progman` placement with automatic recovery on `explorer.exe` restart (`TaskbarCreated`).
- Hybrid video pipeline: muted `IMFSourceReader` (`NV12`) → `ID3D11VideoProcessorBlt` → `IDXGISwapChain1` (`FLIP_DISCARD`) with native-FPS pacing, plus unmuted `IMFMediaEngine` fallback and background 4K → 1080p H.264 transcode LRU cache (`6` files / `250 MB`).
- GPU Direct2D `AmbientCanvas` (lazy-allocated) with 6 animated presets (*Ocean*, *Mist*, *Ember*, *Pine*, *Sakura*, *Midnight*) and WIC → GDI DIB image fallback.
- Frameless rounded **Spatial Glass Stage Hub** (`860 × 520` DIPs) with real 3-pass separable box-blur glass, Light Frosted & Dark Smoked themes, floating Inspector popover, and native COM OLE `IDropTarget` + filmstrip drag-to-reorder.
- Standalone **Discover Gallery** (`1080 × 700` DIPs) with 4-column scrollable grid, right-side `16:9` preview pane, checkbox / `Ctrl+Click` multi-select, batch downloads, 4-thread thumbnail pool (`240` files / `64 MB` disk cache), and Unicode/IME search (`WM_CHAR`).
- 5 zero-key static 4K sources + `All` aggregator (Wallhaven, Bing 4K, NASA Images, NASA APOD, Wikimedia Commons) plus curated **Video** link-out hub (MoeWalls Anime, MotionBGs, MyLiveWallpapers, Mixkit Videos) and optional in-app Pixabay video search via `pixabay_key`.
- Hardened WinHTTP networking (HTTPS-only port `443`, TLS 1.2/1.3, exact compile-time API/CDN allowlists, manual 5-hop redirects, magic-byte & EBML WebM validation, atomic writes with reparse-point checks, `SecretString` zeroization) and iterative non-recursive JSON parser.
- Zero-polling `SetWinEventHook` + `WM_POWERBROADCAST` auto-pause on fullscreen (incl. UWP) or battery.
- Hidden-by-default system tray startup (`--show` opens Hub), single-instance wake, bilingual `VI`/`EN` UI, Unicode file paths via `MFCreateFile`, and embedded multi-size shield icon (`assets/litepaper.ico`).
- Single stripped release binary: `682,496 B` (`666.5 KB`), `62/62` unit tests passing.
