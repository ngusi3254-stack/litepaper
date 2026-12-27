# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-12-27

### Added
- **LitePaper Workshop** overhaul (`1080 × 700` DIPs): 7 tabs (`Featured`, `Shaders`, `Video`, `Anime 4K`, `Photos 4K`, `Favorites`, `More`), category filter pills, 6-frame animated hover previews (horizontal sprite strips & offscreen shader frames), `★` Favorites persisted to `%APPDATA%\litepaper\favorites.txt`, `✓` Installed badge & Uninstall action, and `Import…` button.
- **16 built-in interactive D3D11 HLSL `ps_4_0` shaders** (`src/shaders_builtin.rs`, `src/shader.rs`) compiled via Windows' `d3dcompiler_47.dll` with zero new crates (`Cargo.lock` unchanged; added `Win32_Graphics_Direct3D_Fxc` feature to `windows = "0.58"`).
- Live right-pane Shader tuning sliders (`Speed`, `Intensity`, `Hue`, `Mouse reactive`), `--shader <id>` CLI flag, and custom `.hlsl` drag-and-drop / file picker (64 KB UTF-8 cap + compile validation).
- **Community Catalog JSON** support (`src/workshop.rs`, `workshop/catalog.json`, `workshop/README.md`): pure-Rust FIPS 180-4 SHA-256 verification on download, `.lpwall` manifest parsing with path-traversal guards, custom HTTPS feeds via `workshop_feed_url` in `config.ini` (with private/localhost URL rejection).
- **2,400+ zero-key animated MP4 live wallpapers** via MIT-licensed [`Taiizor/Store`](https://github.com/Taiizor/Store) (`raw.githubusercontent.com`): SFW-filtered, round-robin interleaved across Anime, Game, Galaxy, Space, Abstract, Fantasy, Landscape, Nature, Pixel Art, Retro & more, skipping YouTube-only `Ambience` entries. Lazily resolves `SucroseInfo.json` (`Type == 3` direct video only) with strict path-traversal, extension, and magic-byte validation on download.
- Animated-first Workshop tab layout: `Featured` (100% live videos + HLSL shaders, zero static images), `Live Video`, `Shaders`, `Anime Live`, `Gaming`, `Favorites`, and `More` (Wallhaven, Bing, NASA, APOD, Wikimedia).
- Added curated full-resolution Workshop screenshots (`docs/screenshots/workshop-live-video.png`, `docs/screenshots/workshop-shaders.png`, `docs/screenshots/hub-shader.png`).

### Fixed
- Fixed blank `Shaders` tab cards caused by `DiscoverWorker::latest_search_gen` staying out of sync on UI-thread short-circuit.
- Fixed preview-panel layout spacing and removed duplicate `Open downloads` button on built-in shader cards.
- Replaced blocky square stars in `black-hole` (`Event Horizon`) with dual-layer smooth circular point-distance stars and raised Hub shader hero resolution to `640×388`.
- Guarded `recreate_wallpaper_surface_if_needed` so HWND is recreated only when leaving `Video | Shader` into `Image | Ambient`.

### Verified
- Single stripped release binary: `784,384 B` (`766.0 KB`), `72/72` unit tests passing, `cargo clippy --all-targets --locked -- -D warnings` clean.
- Verified live E2E Sucrose Store MP4 download & playback (`video-92b33361b2bf3776.mp4`, `44,059,742 B`, `23.6 MB` WS with Hub + Workshop open).
- Hidden live shader RAM: `11.2–15.3 MB` WS (`black-hole` / `cyber-grid`; trims to `5.2 MB` WS while idle).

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
