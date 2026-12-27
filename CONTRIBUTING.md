# Contributing to LitePaper

Thanks for helping keep LitePaper fast, tiny, and rock-solid on Windows!

## Design Constraints

- **Pure Win32 dependencies:** Keep `[dependencies]` limited to `windows` and `windows-core`. Do not add WebView2, Electron, FFmpeg, GUI toolkits, or third-party HTTP/JSON/async runtimes.
- **No scraping / anti-bot bypass:** Only integrate official, public APIs or explicit browser link-outs that respect each site's terms of service.
- **Zero-polling by default:** Prefer Win32 hooks (`SetWinEventHook`, `WM_POWERBROADCAST`) and lazy GPU allocation over background timers.
- **Fail safely:** Avoid `.unwrap()` / `.expect()` in runtime code; use atomic file writes and validate untrusted network/media inputs.

## Prerequisites

- Windows 10 or Windows 11 (x86_64)
- Rust stable toolchain (`x86_64-pc-windows-msvc`)
- Visual Studio 2022 Build Tools with **Desktop development with C++** and a **Windows 10/11 SDK** (provides `link.exe` and `rc.exe` used by `build.rs` to embed `assets/litepaper.ico`)

## Verification Commands

Run these checks before opening a pull request:

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

When changing rendering or UI code, test live behavior on Windows 10 or 11 (both Light and Dark themes, and both `VI` and `EN` languages). Never commit personal `%APPDATA%\litepaper\config.ini` files or API keys.

## Releases

Tagged commits matching `v*.*.*` trigger `.github/workflows/release.yml`, which builds `litepaper.exe`, packages a `.zip` with `LICENSE` and README files, generates a `.sha256` checksum, and publishes a GitHub Release.
