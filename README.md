<p align="center">
  <img src="docs/logo.png" alt="LitePaper logo" width="112" />
</p>

<h1 align="center">LitePaper</h1>

<p align="center">
  <strong>Ultra-lightweight native Windows 10/11 live wallpaper engine written in pure Rust.</strong><br/>
  Only <code>windows</code> + <code>windows-core</code> · No Electron · No WebView2 · No FFmpeg · ~766 KB executable
</p>

<p align="center">
  <strong>English</strong> · <a href="README.vi.md">Tiếng Việt</a>
</p>

---

## Screenshots

| LitePaper Workshop (2,400+ Live Videos & Shaders) | 16 Built-in HLSL Shaders |
| :---: | :---: |
| ![LitePaper Workshop Live Videos](docs/screenshots/workshop-live-video.png) | ![LitePaper Workshop Shaders](docs/screenshots/workshop-shaders.png) |

| Event Horizon Shader Hub | Spatial Glass Stage Hub |
| :---: | :---: |
| ![Event Horizon Shader Hub](docs/screenshots/hub-shader.png) | ![Spatial Glass Stage Hub](docs/screenshots/hub-files.png) |

<details>
  <summary>More screenshots</summary>

  ![Ambient Presets](docs/screenshots/hub-ambient.png)
  ![Discover Gallery Dark](docs/screenshots/gallery-dark.png)
  ![Video Hub Light](docs/screenshots/video-hub-light.png)
  ![Video Hub Dark](docs/screenshots/video-hub-dark.png)

</details>

---

## Highlights

- **Single tiny binary:** **`784,384 bytes` (`766.0 KB`)** release executable (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`, `/OPT:REF /OPT:ICF /RELEASE`), embedding a 6-size PNG-in-ICO shield logo (`assets/litepaper.ico`) and Win10/11 manifest (`supportedOS`, Common Controls v6, `PerMonitorV2` DPI).
- **Minimal dependencies:** Only Microsoft's `windows = "0.58"` (incl. `Win32_Graphics_Direct3D_Fxc` for `D3DCompile`) and `windows-core = "0.58"` — zero new crates (`Cargo.lock` unchanged), zero Electron, WebView2, FFmpeg, GUI toolkits, or HTTP/JSON/async crates.
- **Windows 10 & Windows 11 24H2 / 25H2 compatible:** Handles both classic sibling `WorkerW` and Win11 raised desktop (`Progman` + `WS_EX_NOREDIRECTIONBITMAP` + layered child between `SHELLDLL_DefView` and `WorkerW`), and recovers automatically when `explorer.exe` restarts (`TaskbarCreated`).
- **Low measured footprint:**
  - Hidden in tray (static wallpaper): **`10.5 MB` working set** (drops to **`8.7 MB`** 3 seconds after closing Hub + Gallery).
  - Hidden in tray (live D3D11 HLSL shader): **`11.2–15.3 MB` WS** (measured across `black-hole` and `cyber-grid`; trimmed down to **`5.2 MB` WS** while idle after closing Hub + Workshop).
  - Muted video (`IMFSourceReader` + `ID3D11VideoProcessorBlt`): **~13–17 MB WS**, native-FPS tick pacing (`42 ms` at 24 fps), ~0.35% CPU on typical hardware.
  - Background `4K → 1080p` H.264 transcode LRU cache (`6` files / `250 MB`).
- **16 Built-in Interactive D3D11 HLSL Shaders (`ps_4_0`):** Compiled via Windows' built-in `d3dcompiler_47.dll` with zero external runtime (`aurora-borealis`, `cyber-grid`, `black-hole`, `sakura-drift`, `rain-glass`, `liquid-obsidian`, `starfield-warp`, `tokyo-neon`, `plasma-nebula`, `matrix-stream`, `ocean-caustics`, `sunset-horizon`, `vapor-ring`, `forest-fireflies`, `lofi-moon`, `crystal-prism`). Supports live **Speed**, **Intensity**, **Hue**, and **Mouse reactive** tuning, `--shader <id>` launch flag, and custom `.hlsl` drag-and-drop / file picker (64 KB UTF-8 cap + compile validation).
- **Spatial Glass Stage Hub (`860 × 520` DIPs):** Frameless DWM-rounded window with real 3-pass separable box-blur glass, crisp **`640×388` shader hero** previews, **Light Frosted** & **Dark Smoked** themes (or follow Windows), floating Inspector popover, and lazy GPU init (hidden startup skips Direct2D/DirectWrite completely).
- **LitePaper Workshop (`1080 × 700` DIPs — Animated-First):** 7 tabs (**Featured**, **Live Video**, **Shaders**, **Anime Live**, **Gaming**, **Favorites**, **More**), category filter chips, 4-column scrollable grid, `16:9` preview pane with live shader controls, **6-frame animated hover previews**, **`★` Favorites** (persisted to `favorites.txt`), **`✓` Installed** badge & **Uninstall**, **`Import…`** button, checkbox / `Ctrl+Click` multi-select, batch download queue, 4-thread thumbnail worker (`240` files / `64 MB` disk cache), and Unicode/IME search (`WM_CHAR`).
  - **2,400+ Zero-Key Live MP4 Wallpapers (`Sucrose Store`, MIT):** Streamed via [`Taiizor/Store`](https://github.com/Taiizor/Store) (`raw.githubusercontent.com`), SFW-filtered, round-robin interleaved across Anime, Gaming, Space, Abstract, Nature, Cyberpunk, Pixel Art & more. Resolves `SucroseInfo.json` (`Type == 3` direct video only) lazily on download with strict path/extension/magic-byte guards.
  - **5 zero-key static 4K sources (under `More`):** Wallhaven, Bing 4K daily, NASA Images, NASA APOD, Wikimedia Commons.
  - **Community Catalog JSON (`workshop/catalog.json`):** Ready-to-host template (see [workshop/README.md](workshop/README.md)) supporting SHA-256 verification, `.lpwall` manifests (with path-traversal guards), and custom HTTPS feeds via `workshop_feed_url` in `config.ini`.
  - **Offline Video fallback:** Curated 1-click browser link-out hub (**MoeWalls Anime**, **MotionBGs**, **MyLiveWallpapers**, **Mixkit Videos** — no scraping or Cloudflare bypasses) shown automatically when offline/empty. Adding `pixabay_key=...` to `config.ini` also merges Pixabay video search.
- **Native drag-and-drop:** COM OLE `IDropTarget` (multi-file & single-level folder drop with live glass overlay) + in-dock drag-to-reorder filmstrip persisted to `library.txt`.
- **Zero-polling power savings:** `SetWinEventHook` + `WM_POWERBROADCAST` pause videos and ambient animations on fullscreen apps (including UWP) or battery power.
- **Bilingual (`VI` / `EN`)** with OS language auto-detection, instant toggle (`L` key or toolbar button), and Unicode path support (`MFCreateFile`).

---

## Architecture

| Component | Native Windows API | Notes |
| --- | --- | --- |
| Desktop Image / Ambient | Direct2D (`48×27` upscaled) + WIC → GDI DIB fallback | Lazy-allocated; 0 wakeups/s on static images |
| Desktop Shader | D3D11 `ps_4_0` (`d3dcompiler_47.dll`) + `IDXGISwapChain1` (`FLIP_DISCARD`) | 16 built-in shaders + custom `.hlsl`, HW/WARP fallback, live mouse & parameter cbuffer |
| Desktop Video | `IMFSourceReader` (`NV12`) + `ID3D11VideoProcessorBlt` (muted) / `IMFMediaEngine` (unmuted) + `FLIP_DISCARD` | Re-creates render HWND when switching Video/Shader → Image/Ambient to clear stale DWM frames |
| Hub & Workshop UI | Direct2D + DirectWrite + DWM rounded frameless | Cached glass/brushes; `640×388` shader hero; 6-frame animated hover previews |
| Online Workshop | WinHTTP (thread-local keep-alive pool) + iterative JSON parser + pure-Rust SHA-256 | HTTPS-only port `443`, TLS 1.2/1.3, exact host allowlists, `.lpwall` manifests, `SecretString` API keys |
| Auto-Pause | `SetWinEventHook` + `WM_POWERBROADCAST` | 150 ms debounce, zero polling |
| Storage | `%APPDATA%\litepaper\config.ini`, `library.txt`, `favorites.txt`, `downloads/`, `shaders/` | Atomic `create_new` `.part` + `MoveFileExW` writes, reparse-point checks |

```text
litepaper/
├── assets/          # Multi-size shield logo (litepaper.ico) & Win32 resource script
├── docs/            # README logo & curated screenshots
├── workshop/        # Ready-to-host community catalog.json template & README
├── src/
│   ├── main.rs      # Entrypoint, hidden tray loop, lazy Hub & Workshop orchestration
│   ├── hub.rs       # Spatial Glass Stage Hub (860×520 DIPs, 640×388 shader hero)
│   ├── gallery.rs   # LitePaper Workshop window (1080×700 DIPs, 7 tabs, live sliders)
│   ├── discover.rs  # Built-in shaders, community catalog, 5 static sources & thumb pool
│   ├── workshop.rs  # Pure-Rust FIPS 180-4 SHA-256, catalog.json, .lpwall & favorites
│   ├── shader.rs    # D3D11 HLSL compiler, swapchain renderer & offscreen preview frames
│   ├── shaders_builtin.rs # 16 built-in interactive ps_4_0 HLSL shaders
│   ├── http.rs      # Hardened WinHTTP client, allowlists, magic bytes, atomic writer
│   ├── json.rs      # Iterative non-recursive JSON parser (depth/token/UTF-8 guarded)
│   ├── media.rs     # Ambient D2D canvas, WIC pixel-bomb guard, swap chain & MediaEngine
│   ├── video_sr.rs  # Lightweight muted video player (SourceReader + D3D11 VP)
│   ├── cache.rs     # Background 4K → 1080p H.264 transcode LRU cache
│   ├── desktop.rs   # Win10 WorkerW & Win11 24H2/25H2 Progman attachment & monitors
│   ├── detect.rs    # Zero-polling fullscreen (incl. UWP) & battery detection
│   ├── dnd.rs       # Native COM OLE IDropTarget
│   ├── thumbs.rs    # Background thumbnail decoder
│   ├── config.rs    # config.ini, library.txt, CLI parser, SecretString, autostart
│   ├── i18n.rs      # Vietnamese (VI) / English (EN) strings
│   └── icon.rs      # Embedded PE icon loader (resource #1)
├── app.manifest     # Win8/10/11 supportedOS, Common Controls v6, PerMonitorV2 DPI
├── build.rs         # Embeds manifest, litepaper.res, and MSVC linker flags
└── Cargo.toml       # Only windows + windows-core (0.58)
```

---

## Build & Run

### Prerequisites
- Windows 10 or Windows 11 (`x86_64`)
- Rust stable toolchain (`x86_64-pc-windows-msvc`)
- Visual Studio 2022 Build Tools with **Desktop development with C++** and a **Windows 10/11 SDK** (provides `link.exe` and `rc.exe`)

```powershell
cargo build --release --locked
& ".\target\release\litepaper.exe" --show
```

> **Startup behavior:** Running `litepaper.exe` with no flags starts hidden in the system tray and applies your last wallpaper immediately. Click the tray icon, launch `litepaper.exe` again, or pass `--show` to open the Hub.

> **Windows SmartScreen note:** Prebuilt release `.exe` binaries are not yet code-signed, so Windows Defender SmartScreen may show an "Unknown publisher" warning. Verify the `.sha256` checksum on GitHub Releases or build from source.

### CLI Flags

```powershell
& ".\target\release\litepaper.exe" "D:\Videos\loop.mp4" --fit fill --fps 30 --speed 1.0 --unmute
& ".\target\release\litepaper.exe" --shader black-hole --theme dark --lang en --show
& ".\target\release\litepaper.exe" --preset midnight --lang en --theme dark --show
& ".\target\release\litepaper.exe" --hidden --pause-on-battery
& ".\target\release\litepaper.exe" --monitor 1      # or --all to span every monitor
```

Available flags: `--shader <id>`, `--fit <fill|fit|stretch>`, `--preset <ocean|mist|ember|pine|sakura|midnight>`, `--lang <vi|en>`, `--theme <system|light|dark>`, `--fps <10..120>`, `--speed <0.25..2.0>`, `--mute` / `--unmute`, `--auto-pause` / `--no-auto-pause`, `--pause-on-battery`, `--monitor <idx>` / `--all`, `--show`, `--hidden` / `--silent`, `--debug`.

### Optional API Keys & Community Workshop Feed

Workshop works out of the box with no keys. Optionally configure `%APPDATA%\litepaper\config.ini`:

```ini
workshop_feed_url=https://raw.githubusercontent.com/your-org/litepaper-workshop/main/catalog.json
wallhaven_key=your_wallhaven_api_key
pixabay_key=your_pixabay_api_key
```

> See [workshop/README.md](workshop/README.md) for the `catalog.json` v1 schema and SHA-256 hosting guide.

> Note: Optional API keys are wrapped in `SecretString` in memory (zeroized on drop, redacted in `Debug`), but are currently stored in plaintext in `config.ini` under your Windows user profile. See [SECURITY.md](SECURITY.md) for details.

### Keyboard Shortcuts (Hub)

| Key | Action |
| --- | --- |
| `Ctrl+O` | Open image or video file |
| `Space` | Pause / resume playback |
| `M` | Mute / unmute |
| `L` | Toggle language (`VI` ↔ `EN`) |
| `Esc` | Cancel drag / close Inspector / hide to tray |

---

## Verification

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked       # 72/72 passing
cargo build --release --locked
```

## Known Limitations

- Multi-monitor edge cases beyond primary display and basic `--monitor`/`--all` modes have not yet been stress-tested on physical dual-monitor rigs.
- Optional API keys in `config.ini` are stored in plaintext (DPAPI encryption is planned).
- Release binaries are currently unsigned.

## License

[MIT](LICENSE) · See also [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), and [CHANGELOG.md](CHANGELOG.md).
