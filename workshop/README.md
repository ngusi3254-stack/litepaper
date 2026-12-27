# LitePaper Community Workshop Catalog

This folder is a ready-to-host template for **`ngusi3254-stack/litepaper-workshop`**, the free zero-key Workshop feed fetched by LitePaper:

```text
https://raw.githubusercontent.com/ngusi3254-stack/litepaper-workshop/main/catalog.json
```

## Quick Setup (GitHub)

1. Create a public repo named `litepaper-workshop` under your GitHub account.
2. Copy `catalog.json` into the repo root.
3. Upload static thumbnails (`thumbs/*.jpg`), optional 6-frame horizontal hover strips (`strips/*.jpg`, e.g., `1344×126`), and custom `.hlsl` shaders (`shaders/*.hlsl`).
4. Upload `.mp4`/`.webm` video loops to **GitHub Releases** (supports files up to 2 GB) and compute SHA-256 checksums:
   ```powershell
   (Get-FileHash -Algorithm SHA256 .\my-loop.mp4).Hash.ToLowerInvariant()
   ```
5. Update `catalog.json` with exact HTTPS URLs and SHA-256 hashes (replace the sample placeholders).

## Custom Feed URL

Any user can host their own `catalog.json` on GitHub or Cloudflare R2 and set it in `%APPDATA%\litepaper\config.ini`:

```ini
workshop_feed_url=https://raw.githubusercontent.com/<user>/<repo>/main/catalog.json
```

## Schema Rules (`version: 1`)

- All URLs must use **HTTPS** on port `443` targeting public hostnames.
- `kind`: `"video"`, `"shader"`, or `"image"`.
- `category`: `"anime"`, `"cyberpunk"`, `"space"`, `"nature"`, `"lofi"`, `"minimal"`, or `"abstract"`.
- `sha256` (optional, recommended): 64 lowercase hex characters verified immediately after download.
- Custom `.hlsl` shaders must be valid UTF-8, `<= 64 KB`, compile under `ps_4_0` entry `PSMain`, and use the shared `cbuffer Params : register(b0)` layout documented in `src/shaders_builtin.rs`.
- Only submit original or properly licensed (CC0 / royalty-free) wallpapers.
