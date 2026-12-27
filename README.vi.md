<p align="center">
  <img src="docs/logo.png" alt="Logo LitePaper" width="112" />
</p>

<h1 align="center">LitePaper</h1>

<p align="center">
  <strong>Wallpaper Engine siêu nhẹ viết bằng Rust thuần cho Windows 10 & Windows 11 (kể cả 24H2 / 25H2).</strong><br/>
  Chỉ dùng <code>windows</code> + <code>windows-core</code> · Không Electron · Không WebView2 · Không FFmpeg · ~666 KB
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>Tiếng Việt</strong>
</p>

---

## Ảnh chụp màn hình

| Spatial Glass Stage Hub | Bộ nền động Ambient |
| :---: | :---: |
| ![Spatial Glass Stage Hub](docs/screenshots/hub-files.png) | ![Ambient Presets](docs/screenshots/hub-ambient.png) |

| Thư viện Khám phá (Dark Smoked Glass) | Bảng mở nhanh Video (Sáng) |
| :---: | :---: |
| ![Discover Gallery Dark](docs/screenshots/gallery-dark.png) | ![Video Hub Light](docs/screenshots/video-hub-light.png) |

<details>
  <summary>Xem thêm</summary>

  ![Video Hub Dark](docs/screenshots/video-hub-dark.png)

</details>

---

## Kiến trúc siêu nhẹ

Chỉ dùng **2 crate gốc của Microsoft** (`windows = "0.58"`, `windows-core = "0.58"`), không Electron, không WebView2, không FFmpeg, không `reqwest`/`serde`/`tokio`:

| Thành phần | Công nghệ gốc | Chi phí / Ghi chú |
| --- | --- | --- |
| Render Desktop (ảnh / ambient) | GPU Direct2D (`48×27` upscaled) + WIC → GDI DIB fallback | Lazy init, 0 wakeup/giây cho ảnh tĩnh, tự dừng Ambient khi fullscreen/pin |
| Render Desktop (video) | Hybrid: `IMFSourceReader` (`NV12`) + `ID3D11VideoProcessorBlt` (tắt tiếng) / `IMFMediaEngine` (bật tiếng) + `FLIP_DISCARD` | Tự transcode nền 4K → 1080p (LRU `6` tệp / `250 MB`), **~13–17 MB WS** (tắt tiếng), tự nhịp theo FPS gốc (`42 ms` @ 24fps) |
| Spatial Glass Stage Hub & Gallery | Direct2D + DirectWrite + DWM Rounded Frameless + 3-pass Box-Blur Glass | Giải phóng worker nền khi ẩn/thu nhỏ; đổi Video → Ảnh/Ambient tự tạo lại HWND để xóa frame cũ |
| Tự động tiết kiệm | `SetWinEventHook` + `WM_POWERBROADCAST` (debounce 150ms) | **0 polling định kỳ**, dừng tức thì khi fullscreen/UWP hoặc dùng pin |
| Kéo thả gốc | COM OLE `IDropTarget` + Filmstrip Drag-to-Reorder | Hover thời gian thực, thả đa tệp/thư mục 1 cấp, kéo đổi thứ tự trong Dock |
| Song ngữ | `src/i18n.rs` (`VI` ↔ `EN`), tự nhận diện ngôn ngữ Windows | Chuyển tức thì 1 click hoặc phím `L` |
| Khám phá trực tuyến | `WinHTTP` HTTPS-only + pool keep-alive + parser JSON lặp | 5 nguồn tĩnh 4K **không cần key** + tab Video mở nhanh web anime (không scrape) |
| Config & Kho nền | `%APPDATA%\litepaper\config.ini`, `library.txt`, `downloads/` | Ghi nguyên tử (`create_new` `.part` + `MoveFileExW`), `SecretString`, chặn reparse point |

- **Kích thước bản release:** **`682,496 B` (`666.5 KB`)** (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`, `/OPT:REF /OPT:ICF /RELEASE`), nhúng sẵn logo khiên 8 cánh 6 kích thước (`assets/litepaper.ico`) và Windows manifest (`supportedOS`, Common Controls v6, `PerMonitorV2` DPI).
- **RAM đo thực tế (ảnh tĩnh):** **`10.5 MB` WS** khi ẩn ở tray (giảm còn **`8.7 MB` WS** sau khi mở rồi đóng cả Hub & Gallery).

## Tính năng nổi bật

- **Tương thích Windows 10 & Windows 11 24H2 / 25H2 (build 26100/26200+)** — tự xử lý cả *raised desktop* (`Progman`) lẫn `WorkerW` cổ điển và tự hồi phục khi `explorer.exe` khởi động lại (`TaskbarCreated`).
- **Spatial Glass Stage Hub (`860 × 520` DIPs)**: 2 chất liệu kính **Light Frosted** & **Dark Smoked** (hoặc theo Windows), 6 nền động Ambient (*Biển sâu*, *Sương xám*, *Hoàng hôn*, *Thông xanh*, *Hồng sương*, *Đêm vàng*), Floating Inspector Popover.
- **Cửa sổ Thư viện Khám phá riêng biệt (`1080 × 700` DIPs)**:
  - Lưới 4 cột có thanh cuộn, khung xem trước `16:9`, chọn nhiều bằng checkbox / `Ctrl+Click`, tải hàng loạt, cache thumbnail **4 luồng** (`240` tệp / `64 MB`), tìm kiếm hỗ trợ Unicode/Unikey (`WM_CHAR`).
  - **5 nguồn ảnh tĩnh 4K miễn phí không cần API key + tab `Tất cả`**: Wallhaven (lọc Top/Mới/Thích/Ngẫu, Chung/Cảnh/Anime), Bing 4K hằng ngày, NASA Images, NASA APOD, Wikimedia Commons.
  - **Tab `Video`**: bảng mở nhanh bằng trình duyệt (**MoeWalls Anime**, **MotionBGs**, **MyLiveWallpapers**, **Mixkit Videos** — tôn trọng Cloudflare/ToS, không scrape). Nếu thêm `pixabay_key=...` vào `config.ini` sẽ bật tìm video Pixabay trong app.
- **Bảo mật & an toàn dữ liệu**: Chỉ HTTPS cổng `443`, TLS 1.2/1.3, allowlist host cố định, redirect thủ công tối đa 5 hop (gỡ header nhạy cảm khi đổi host), kiểm tra magic bytes (JPEG/PNG/WebP/GIF/MP4/MOV/WebM EBML DocType), chặn pixel-bomb WIC (`16,384 px` / `64 MP`), giới hạn JSON (`MAX_DEPTH = 32`, `MAX_TOKENS = 100,000`).
- **Kéo thả hoàn chỉnh** (COM OLE `IDropTarget` + kéo đổi thứ tự trong Dock), **đường dẫn Unicode/tiếng Việt** (`MFCreateFile`), **single-instance thông minh**, **khởi động ẩn mặc định dưới khay hệ thống**.
- **Phím tắt trong Hub**: `Ctrl+O` (mở tệp) · `Space` (tạm dừng/tiếp tục) · `M` (tắt/bật tiếng) · `L` (đổi ngôn ngữ `VI`/`EN`) · `Esc` (hủy kéo / đóng Inspector / ẩn xuống tray).

## Cấu trúc mã nguồn

```text
litepaper/
├── assets/          # Logo khiên 8 cánh đa kích thước (litepaper.ico) & litepaper.rc
├── docs/            # Logo & ảnh chụp màn hình dùng cho README
├── src/
│   ├── main.rs      # Entrypoint, vòng lặp tray ẩn, điều phối Hub & Gallery
│   ├── hub.rs       # Spatial Glass Stage Hub (860×520 DIPs)
│   ├── gallery.rs   # Cửa sổ Thư viện Khám phá riêng (1080×700 DIPs)
│   ├── discover.rs  # 5 nguồn ảnh tĩnh + bảng Video + pool 4 luồng thumbnail
│   ├── http.rs      # WinHTTP HTTPS-only, allowlist, magic bytes, ghi nguyên tử
│   ├── json.rs      # Parser JSON lặp giới hạn độ sâu/token, kiểm tra UTF-8
│   ├── media.rs     # GPU D2D Ambient, WIC guard, swap chain & IMFMediaEngine
│   ├── video_sr.rs  # Video tắt tiếng siêu nhẹ (SourceReader + D3D11 VP)
│   ├── cache.rs     # Transcode nền 4K → 1080p + LRU cache 6 tệp / 250 MB
│   ├── desktop.rs   # Gắn sau icon desktop (Win10 & Win11 24H2/25H2)
│   ├── detect.rs    # SetWinEventHook zero-polling fullscreen (UWP) & pin
│   ├── dnd.rs       # Native COM OLE IDropTarget
│   ├── thumbs.rs    # Worker giải mã thumbnail nền
│   ├── config.rs    # config.ini, library.txt, CLI flags, SecretString
│   ├── i18n.rs      # Song ngữ Việt (VI) / Anh (EN)
│   └── icon.rs      # Nạp icon nhúng PE resource #1
├── app.manifest     # supportedOS Win8/10/11 + Common Controls v6 + PerMonitorV2
├── build.rs         # Nhúng manifest, litepaper.res & cờ tối ưu linker MSVC
└── Cargo.toml       # Chỉ windows + windows-core (0.58)
```

## Build & sử dụng

Cần Windows 10/11 (`x86_64`), Rust stable (`x86_64-pc-windows-msvc`), và Visual Studio 2022 Build Tools (**Desktop development with C++** + **Windows 10/11 SDK** để có `link.exe` và `rc.exe`).

```powershell
cargo build --release --locked
& ".\target\release\litepaper.exe" --show
```

> **Lưu ý SmartScreen:** Bản `.exe` trên GitHub Releases hiện chưa ký số nên Windows Defender SmartScreen có thể hiện cảnh báo nhà phát hành không xác định. Hãy đối chiếu file `.sha256` kèm theo hoặc tự build từ mã nguồn.

### CLI flags

```powershell
& ".\target\release\litepaper.exe" "D:\Videos\loop.mp4" --fit fill --fps 30 --speed 1.0 --unmute
& ".\target\release\litepaper.exe" --preset midnight --lang vi --theme dark --show
& ".\target\release\litepaper.exe" --hidden --pause-on-battery
& ".\target\release\litepaper.exe" --monitor 1      # hoặc --all để trải đều tất cả màn hình
```

### API key tùy chọn (`%APPDATA%\litepaper\config.ini`)

```ini
wallhaven_key=your_wallhaven_api_key
pixabay_key=your_pixabay_api_key
```

> API key trong `config.ini` hiện được lưu dạng plaintext trên máy cá nhân (trong RAM đã bọc `SecretString` tự xóa khi hủy). Xem thêm [SECURITY.md](SECURITY.md).

## Kiểm tra mã nguồn

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked       # 62/62 passed
cargo build --release --locked
```

## Giới hạn hiện tại

- Chưa stress-test kỹ trên hệ thống **2 màn hình vật lý** ngoài chế độ cơ bản `--monitor` / `--all`.
- API key tùy chọn trong `config.ini` lưu plaintext (dự kiến bổ sung mã hóa DPAPI sau).
- File `.exe` chưa ký số.

## Giấy phép

[MIT](LICENSE) · Xem thêm [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), [CHANGELOG.md](CHANGELOG.md).
