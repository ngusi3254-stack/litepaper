## Summary

- 

## Checklist

- [ ] Keeps runtime dependencies limited to `windows` and `windows-core` (no WebView2/Electron/FFmpeg/HTTP/JSON crates)
- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --all-targets --locked -- -D warnings` passes
- [ ] `cargo test --locked` passes
- [ ] `cargo build --release --locked` succeeds (include binary size delta if notable)
- [ ] No hardcoded API keys, tokens, or personal local paths added
- [ ] Updated `README.md` / `README.vi.md` if user-facing behavior or CLI flags changed
