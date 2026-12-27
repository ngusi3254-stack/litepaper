# Security Policy

## Supported Versions

| Version | Supported |
| ------- | --------- |
| `0.1.x` | Yes       |

## Security Design

LitePaper downloads media over the internet only when you open the Discover Gallery or explicitly select a wallpaper. Defenses built into `src/http.rs`, `src/json.rs`, `src/media.rs`, and `src/config.rs` include:

- **HTTPS-only networking:** WinHTTP pinned to port `443` and TLS 1.2/1.3, exact compile-time API & CDN host allowlists, manual redirect handling (max 5 hops, stripping sensitive headers cross-host), and strict byte caps (`2 MB` JSON/thumbs, `60 MB` images, `150 MB` videos).
- **Safe parsing & decoding:** Iterative non-recursive JSON parser (`MAX_DEPTH = 32`, `MAX_TOKENS = 100,000`, strict UTF-8 & surrogate validation, rejects `\u0000`), magic-byte checks (incl. EBML DocType check for WebM), and WIC pixel-bomb limits (`16,384 px` max edge / `64 MP`).
- **Safe filesystem writes:** Rejects reparse points on every ancestor directory, creates unique `.part` temp files with `create_new`, and replaces targets atomically with `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`.
- **Secret handling:** Optional API keys (`wallhaven_key`, `pixabay_key`) are wrapped in `SecretString` (zeroized on drop, redacted in `Debug`).

## Known Limitations

- Optional API keys in `%APPDATA%\litepaper\config.ini` are currently stored in plaintext on disk under your Windows user profile (DPAPI encryption is planned for a future release).
- Release executables are currently **unsigned**, so Windows Defender SmartScreen may display an "Unknown publisher" prompt until a code-signing certificate is configured. Always verify the SHA-256 checksum on GitHub Releases or build from source.

## Reporting a Vulnerability

Do **not** open a public issue for security vulnerabilities. Use GitHub's **Private Vulnerability Reporting** ("Security" → "Report a vulnerability") on the repository, and include reproduction steps, affected Windows build, and impact.
