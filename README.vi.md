<p align="center">
  <img src="docs/logo.png" alt="Logo LitePaper" width="112" />
</p>

<h1 align="center">LitePaper</h1>

<p align="center">
  <strong>Wallpaper Engine siêu nhẹ viết bằng Rust thuần cho Windows 10 & Windows 11 (kể cả 24H2 / 25H2).</strong><br/>
  Chỉ dùng <code>windows</code> + <code>windows-core</code> · Không Electron · Không WebView2 · Không FFmpeg · ~766 KB
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>Tiếng Việt</strong>
</p>

---

## Ảnh chụp màn hình

| LitePaper Workshop (2.400+ Video động & Shader) | 16 Shader HLSL tích hợp |
| :---: | :---: |
| ![LitePaper Workshop Live Videos](docs/screenshots/workshop-live-video.png) | ![LitePaper Workshop Shaders](docs/screenshots/workshop-shaders.png) |

| Event Horizon Shader Hub | Spatial Glass Stage Hub |
| :---: | :---: |
| ![Event Horizon Shader Hub](docs/screenshots/hub-shader.png) | ![Spatial Glass Stage Hub](docs/screenshots/hub-files.png) |

<details>
  <summary>Xem thêm</summary>

  ![Ambient Presets](docs/screenshots/hub-ambient.png)
  ![Discover Gallery Dark](docs/screenshots/gallery-dark.png)
  ![Video Hub Light](docs/screenshots/video-hub-light.png)
  ![Video Hub Dark](docs/screenshots/video-hub-dark.png)

</details>

---

## Kiến trúc siêu nhẹ

Chỉ dùng **2 crate gốc của Microsoft** (`windows = "0.58"` bật thêm feature `Win32_Graphics_Direct3D_Fxc`, `windows-core = "0.58"`, **`Cargo.lock` không đổi**), không Electron, không WebView2, không FFmpeg, không `reqwest`/`serde`/`tokio`:

| Thành phần | Công nghệ gốc | Chi phí / Ghi chú |
| --- | --- | --- |
| Render Desktop (ảnh / ambient) | GPU Direct2D (`48×27` upscaled) + WIC → GDI DIB fallback | Lazy init, 0 wakeup/giây cho ảnh tĩnh, tự dừng Ambient khi fullscreen/pin |
| Render Desktop (shader) | D3D11 `ps_4_0` (`d3dcompiler_47.dll`) + `IDXGISwapChain1` (`FLIP_DISCARD`) | 16 shader HLSL tích hợp + tệp `.hlsl` ngoài, fallback HW/WARP, tương tác chuột |
| Render Desktop (video) | Hybrid: `IMFSourceReader` (`NV12`) + `ID3D11VideoProcessorBlt` (tắt tiếng) / `IMFMediaEngine` (bật tiếng) + `FLIP_DISCARD` | Tự transcode nền 4K → 1080p (LRU `6` tệp / `250 MB`), **~13–17 MB WS** (tắt tiếng), tự nhịp theo FPS gốc (`42 ms` @ 24fps) |
| Spatial Glass Stage Hub & Workshop | Direct2D + DirectWrite + DWM Rounded Frameless + 3-pass Box-Blur Glass | Hero shader **`640×388`** sắc nét; đổi Video/Shader → Ảnh/Ambient tự tạo lại HWND để xóa frame cũ |
| Tự động tiết kiệm | `SetWinEventHook` + `WM_POWERBROADCAST` (debounce 150ms) | **0 polling định kỳ**, dừng tức thì khi fullscreen/UWP hoặc dùng pin |
| Kéo thả gốc | COM OLE `IDropTarget` + Filmstrip Drag-to-Reorder | Hover thời gian thực, thả đa tệp/thư mục 1 cấp (`.hlsl`, ảnh, video), kéo đổi thứ tự trong Dock |
| Song ngữ | `src/i18n.rs` (`VI` ↔ `EN`), tự nhận diện ngôn ngữ Windows | Chuyển tức thì 1 click hoặc phím `L` |
| Workshop trực tuyến | `WinHTTP` HTTPS-only + pool keep-alive + parser JSON lặp + SHA-256 thuần Rust | 16 shader + `catalog.json` cộng đồng + 5 nguồn tĩnh 4K **không cần key** + tab Video |
| Config & Kho nền | `%APPDATA%\litepaper\config.ini`, `library.txt`, `favorites.txt`, `downloads/`, `shaders/` | Ghi nguyên tử (`create_new` `.part` + `MoveFileExW`), `SecretString`, chặn reparse point |

- **Kích thước bản release:** **`784,384 B` (`766.0 KB`)** (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`, `/OPT:REF /OPT:ICF /RELEASE`), nhúng sẵn logo khiên 8 cánh 6 kích thước (`assets/litepaper.ico`) và Windows manifest (`supportedOS`, Common Controls v6, `PerMonitorV2` DPI).
- **RAM đo thực tế:**
  - Ảnh tĩnh (ẩn ở tray): **`10.5 MB` WS** (giảm còn **`8.7 MB` WS** sau khi mở rồi đóng cả Hub & Gallery).
  - Shader D3D11 HLSL trực tiếp (ẩn ở tray): **`11.2–15.3 MB` WS** (`black-hole` / `cyber-grid`, có thể giảm về **`5.2 MB` WS** khi nhàn rỗi sau khi đóng Hub & Workshop).

## Tính năng nổi bật

- **16 Shader D3D11 HLSL tương tác tích hợp sẵn (`ps_4_0`)**: Biên dịch bằng `d3dcompiler_47.dll` có sẵn trên Windows (*Aurora Borealis*, *Cyberpunk Synth Grid*, *Event Horizon*, *Sakura Night Drift*, *Rain on Glass*, *Liquid Obsidian*, *Hyperspace Warp*, *Tokyo Neon Rain*, *Plasma Nebula*, *Digital Stream*, *Ocean Caustics*, *Velvet Sunset*, *Chromatic Ring*, *Forest Fireflies*, *Lofi Cloud Moon*, *Crystal Prism*). Chỉnh trực tiếp **Tốc độ**, **Cường độ**, **Tông màu (Hue)**, **Phản hồi chuột**, hỗ trợ cờ `--shader <id>` và kéo thả/chọn file `.hlsl` ngoài (giới hạn 64 KB UTF-8 + kiểm tra biên dịch).
- **Tương thích Windows 10 & Windows 11 24H2 / 25H2 (build 26100/26200+)** — tự xử lý cả *raised desktop* (`Progman`) lẫn `WorkerW` cổ điển và tự hồi phục khi `explorer.exe` khởi động lại (`TaskbarCreated`).
- **Spatial Glass Stage Hub (`860 × 520` DIPs)**: 2 chất liệu kính **Light Frosted** & **Dark Smoked** (hoặc theo Windows), hero shader **`640×388`**, 6 nền động Ambient (*Biển sâu*, *Sương xám*, *Hoàng hôn*, *Thông xanh*, *Hồng sương*, *Đêm vàng*), Floating Inspector Popover.
- **LitePaper Workshop (`1080 × 700` DIPs — ưu tiên ảnh chuyển động):**
  - **7 tab chuyên biệt**: `Nổi bật` (`Featured`), `Video động` (`Live Video`), `Shader`, `Anime động` (`Anime Live`), `Game động` (`Gaming`), `Yêu thích` (`Favorites`), `Khác` (`More`).
  - **Hơn 2.400 video `.mp4` động miễn phí không cần API key (`Sucrose Store`, MIT):** lấy trực tiếp từ [`Taiizor/Store`](https://github.com/Taiizor/Store) (`raw.githubusercontent.com`), tự lọc nội dung SFW, bỏ mục YouTube-only, trộn đều nhiều chủ đề (Anime, Game, Vũ trụ, Trừu tượng, Thiên nhiên, Cyberpunk…). Giải mã `SucroseInfo.json` (`Type == 3`) khi tải về với kiểm tra tên file, đuôi video và magic bytes.
  - **Quản lý tiện lợi**: đánh dấu **`★` Yêu thích** (lưu `favorites.txt`), huy hiệu **`✓` Đã cài** & nút **Gỡ cài đặt**, nút **`Nhập…`** (`Import…`), chọn nhiều bằng checkbox / `Ctrl+Click`, tải hàng loạt, cache thumbnail **4 luồng** (`240` tệp / `64 MB`), tìm kiếm hỗ trợ Unicode/Unikey (`WM_CHAR`).
  - **Hỗ trợ Community Catalog JSON (`workshop/catalog.json`)**: kiểm tra mã băm **SHA-256 thuần Rust**, đọc manifest `.lpwall` (chặn path traversal), và gắn nguồn riêng qua `workshop_feed_url` trong `config.ini` (xem [workshop/README.md](workshop/README.md)).
  - **5 nguồn ảnh tĩnh 4K (nằm gọn trong tab `Khác`):** Wallhaven, Bing 4K hằng ngày, NASA Images, NASA APOD, Wikimedia Commons.
  - **Dự phòng ngoại tuyến:** bảng mở nhanh bằng trình duyệt (**MoeWalls Anime**, **MotionBGs**, **MyLiveWallpapers**, **Mixkit Videos**) tự hiện khi không có mạng. Thêm `pixabay_key=...` vào `config.ini` sẽ gộp thêm video Pixabay trong app.
- **Bảo mật & an toàn dữ liệu**: Chỉ HTTPS cổng `443`, TLS 1.2/1.3, allowlist host cố định, redirect thủ công tối đa 5 hop (gỡ header nhạy cảm khi đổi host), kiểm tra magic bytes (JPEG/PNG/WebP/GIF/MP4/MOV/WebM EBML DocType), chặn pixel-bomb WIC (`16,384 px` / `64 MP`), giới hạn JSON (`MAX_DEPTH = 32`, `MAX_TOKENS = 100,000`).
- **Kéo thả hoàn chỉnh** (COM OLE `IDropTarget` + kéo đổi thứ tự trong Dock), **đường dẫn Unicode/tiếng Việt** (`MFCreateFile`), **single-instance thông minh**, **khởi động ẩn mặc định dưới khay hệ thống**.
- **Phím tắt trong Hub**: `Ctrl+O` (mở tệp) · `Space` (tạm dừng/tiếp tục) · `M` (tắt/bật tiếng) · `L` (đổi ngôn ngữ `VI`/`EN`) · `Esc` (hủy kéo / đóng Inspector / ẩn xuống tray).

## Cấu trúc mã nguồn

```text
litepaper/
├── assets/          # Logo khiên 8 cánh đa kích thước (litepaper.ico) & litepaper.rc
├── docs/            # Logo & ảnh chụp màn hình dùng cho README
├── workshop/        # Mẫu catalog.json cộng đồng & hướng dẫn tự host
├── src/
│   ├── main.rs      # Entrypoint, vòng lặp tray ẩn, điều phối Hub & Workshop
│   ├── hub.rs       # Spatial Glass Stage Hub (860×520 DIPs, hero shader 640×388)
│   ├── gallery.rs   # LitePaper Workshop (1080×700 DIPs, 7 tab, thanh trượt shader)
│   ├── discover.rs  # Shader tích hợp, catalog cộng đồng, 5 nguồn tĩnh & pool 4 luồng
│   ├── workshop.rs  # SHA-256 FIPS 180-4 thuần Rust, catalog.json, .lpwall & favorites
│   ├── shader.rs    # Biên dịch HLSL D3D11, swapchain & render preview offscreen
│   ├── shaders_builtin.rs # 16 shader HLSL ps_4_0 tương tác tích hợp sẵn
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
& ".\target\release\litepaper.exe" --shader black-hole --theme dark --lang vi --show
& ".\target\release\litepaper.exe" --preset midnight --lang vi --theme dark --show
& ".\target\release\litepaper.exe" --hidden --pause-on-battery
& ".\target\release\litepaper.exe" --monitor 1      # hoặc --all để trải đều tất cả màn hình
```

### Nguồn Workshop & API key tùy chọn (`%APPDATA%\litepaper\config.ini`)

```ini
workshop_feed_url=https://raw.githubusercontent.com/your-org/litepaper-workshop/main/catalog.json
wallhaven_key=your_wallhaven_api_key
pixabay_key=your_pixabay_api_key
```

> Xem [workshop/README.md](workshop/README.md) để tự host kho `catalog.json` có kiểm tra SHA-256.

> API key trong `config.ini` hiện được lưu dạng plaintext trên máy cá nhân (trong RAM đã bọc `SecretString` tự xóa khi hủy). Xem thêm [SECURITY.md](SECURITY.md).

## Kiểm tra mã nguồn

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked       # 72/72 passed
cargo build --release --locked
```

## Giới hạn hiện tại

- Chưa stress-test kỹ trên hệ thống **2 màn hình vật lý** ngoài chế độ cơ bản `--monitor` / `--all`.
- API key tùy chọn trong `config.ini` lưu plaintext (dự kiến bổ sung mã hóa DPAPI sau).
- File `.exe` chưa ký số.

## Giấy phép

[MIT](LICENSE) · Xem thêm [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), [CHANGELOG.md](CHANGELOG.md).
