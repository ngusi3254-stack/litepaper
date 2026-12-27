<p align="center">
  <img src="docs/logo.png" alt="LitePaper logo" width="112" />
</p>

<h1 align="center">LitePaper</h1>

<p align="center">
  <strong>Ultra-lightweight native Windows 10/11 live wallpaper engine written in pure Rust.</strong><br/>
  Only <code>windows</code> + <code>windows-core</code> · No Electron · No WebView2 · No FFmpeg · ~666 KB executable
</p>

<p align="center">
  <strong>English</strong> · <a href="README.vi.md">Tiếng Việt</a>
</p>

---

## Screenshots

| Spatial Glass Stage Hub | Ambient Presets |
| :---: | :---: |
| ![Spatial Glass Stage Hub](docs/screenshots/hub-files.png) | ![Ambient Presets](docs/screenshots/hub-ambient.png) |

| Discover Gallery (Dark Smoked Glass) | Video Hub (Light) |
| :---: | :---: |
| ![Discover Gallery Dark](docs/screenshots/gallery-dark.png) | ![Video Hub Light](docs/screenshots/video-hub-light.png) |

<details>
  <summary>More screenshots</summary>

  ![Video Hub Dark](docs/screenshots/video-hub-dark.png)

</details>

---

## Highlights

- **Single tiny binary:** **`682,496 bytes` (`666.5 KB`)** release executable (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`, `/OPT:REF /OPT:ICF /RELEASE`), embedding a 6-size PNG-in-ICO shield logo (`assets/litepaper.ico`) and Win10/11 manifest (`supportedOS`, Common Controls v6, `PerMonitorV2` DPI).
- **Minimal dependencies:** Only Microsoft's `windows = "0.58"` and `windows-core = "0.58"` — zero Electron, WebView2, FFmpeg, GUI toolkits, or HTTP/JSON/async crates.
- **Windows 10 & Windows 11 24H2 / 25H2 compatible:** Handles both classic sibling `WorkerW` and Win11 raised desktop (`Progman` + `WS_EX_NOREDIRECTIONBITMAP` + layered child between `SHELLDLL_DefView` and `WorkerW`), and recovers automatically when `explorer.exe` restarts (`TaskbarCreated`).
- **Low measured footprint (static wallpaper):**
  - Hidden in tray: **`10.5 MB` working set** (drops to **`8.7 MB`** 3 seconds after closing Hub + Gallery).
  - Muted video (`IMFSourceReader` + `ID3D11VideoProcessorBlt`): **~13–17 MB WS**, native-FPS tick pacing (`42 ms` at 24 fps), ~0.35% CPU on typical hardware.
  - Background `4K → 1080p` H.264 transcode LRU cache (`6` files / `250 MB`).
- **Spatial Glass Stage Hub (`860 × 520` DIPs):** Frameless DWM-rounded window with real 3-pass separable box-blur glass, **Light Frosted** & **Dark Smoked** themes (or follow Windows), floating Inspector popover, and lazy GPU init (hidden startup skips Direct2D/DirectWrite completely).
- **Standalone Discover Gallery (`1080 × 700` DIPs):** 4-column scrollable grid, `16:9` preview pane, checkbox / `Ctrl+Click` multi-select, batch download queue, 4-thread thumbnail worker (`240` files / `64 MB` disk cache), and Unicode/IME search (`WM_CHAR`).
  - **5 zero-key 4K static sources + `All` aggregator:** Wallhaven (sort/category filters, optional `wallhaven_key`), Bing 4K daily, NASA Images, NASA APOD, Wikimedia Commons.
  - **Video tab:** Curated 1-click browser link-out hub (**MoeWalls Anime**, **MotionBGs**, **MyLiveWallpapers**, **Mixkit Videos** — no scraping or Cloudflare bypasses). Adding `pixabay_key=...` to `config.ini` enables in-app Pixabay video search.
- **Native drag-and-drop:** COM OLE `IDropTarget` (multi-file & single-level folder drop with live glass overlay) + in-dock drag-to-reorder filmstrip persisted to `library.txt`.
- **Zero-polling power savings:** `SetWinEventHook` + `WM_POWERBROADCAST` pause videos and ambient animations on fullscreen apps (including UWP) or battery power.
- **Bilingual (`VI` / `EN`)** with OS language auto-detection, instant toggle (`L` key or toolbar button), and Unicode path support (`MFCreateFile`).

---

## Architecture

| Component | Native Windows API | Notes |
| --- | --- | --- |
| Desktop Image / Ambient | Direct2D (`48×27` upscaled) + WIC → GDI DIB fallback | Lazy-allocated; 0 wakeups/s on static images |
| Desktop Video | `IMFSourceReader` (`NV12`) + `ID3D11VideoProcessorBlt` (muted) / `IMFMediaEngine` (unmuted) + `FLIP_DISCARD` | Re-creates render HWND when switching Video → Image/Ambient to clear stale DWM frames |
| Hub & Gallery UI | Direct2D + DirectWrite + DWM rounded frameless | Cached glass/brushes; idle workers auto-reclaimed on hide/minimize |
| Online Discover | WinHTTP (thread-local keep-alive pool) + iterative JSON parser | HTTPS-only port `443`, TLS 1.2/1.3, exact host allowlists, `SecretString` API keys |
| Auto-Pause | `SetWinEventHook` + `WM_POWERBROADCAST` | 150 ms debounce, zero polling |
| Storage | `%APPDATA%\litepaper\config.ini`, `library.txt`, `downloads/` | Atomic `create_new` `.part` + `MoveFileExW` writes, reparse-point checks |

```text
litepaper/
├── assets/          # Multi-size shield logo (litepaper.ico) & Win32 resource script
├── docs/            # README logo & curated screenshots
├── src/
│   ├── main.rs      # Entrypoint, hidden tray loop, lazy Hub & Gallery orchestration
│   ├── hub.rs       # Spatial Glass Stage Hub (860×520 DIPs)
│   ├── gallery.rs   # Standalone Discover Gallery window (1080×700 DIPs)
│   ├── discover.rs  # 5 static sources + Video hub + 4-thread thumb pool & disk cache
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
& ".\target\release\litepaper.exe" --preset midnight --lang en --theme dark --show
& ".\target\release\litepaper.exe" --hidden --pause-on-battery
& ".\target\release\litepaper.exe" --monitor 1      # or --all to span every monitor
```

Available flags: `--fit <fill|fit|stretch>`, `--preset <ocean|mist|ember|pine|sakura|midnight>`, `--lang <vi|en>`, `--theme <system|light|dark>`, `--fps <10..120>`, `--speed <0.25..2.0>`, `--mute` / `--unmute`, `--auto-pause` / `--no-auto-pause`, `--pause-on-battery`, `--monitor <idx>` / `--all`, `--show`, `--hidden` / `--silent`, `--debug`.

### Optional API Keys

Discover works without any keys. Optionally add keys to `%APPDATA%\litepaper\config.ini`:

```ini
wallhaven_key=your_wallhaven_api_key
pixabay_key=your_pixabay_api_key
```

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
cargo test --locked       # 62/62 passing
cargo build --release --locked
```

## Known Limitations

- Multi-monitor edge cases beyond primary display and basic `--monitor`/`--all` modes have not yet been stress-tested on physical dual-monitor rigs.
- Optional API keys in `config.ini` are stored in plaintext (DPAPI encryption is planned).
- Release binaries are currently unsigned.

## License

[MIT](LICENSE) · See also [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), and [CHANGELOG.md](CHANGELOG.md).
