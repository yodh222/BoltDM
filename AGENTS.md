# AGENTS.md — BoltDM Development Guide

## Project Overview
**BoltDM** is an ultra-lightweight, high-performance native desktop download manager written in Rust. It uses a Cargo workspace separating the pure-Rust async download engine (`boltdm-core`) from the native GPU-accelerated GUI (`boltdm-gui`, built with `eframe`/`egui`).

## Workspace Architecture
```
Cargo.toml                 # Workspace root + release optimization profile
crates/
├── boltdm-core/           # Zero-GUI async download engine library
│   ├── src/
│   │   ├── lib.rs         # Public API & HTTP client factory
│   │   ├── types.rs       # Models, snapshots, config, status enums
│   │   ├── probe.rs       # Smart URL probing (HEAD + GET Range:0-0 fallback, RFC 5987 filenames)
│   │   ├── writer.rs      # Zero-merge pre-allocated positional disk I/O (256KB buffered seek_write)
│   │   ├── scheduler.rs   # Dynamic work-stealing segment coordinator ([start, end) half-open ranges)
│   │   ├── throttle.rs    # Token-bucket global speed limiter (zero-overhead when unlimited)
│   │   ├── worker.rs      # Multi-segment HTTP/2 + rustls worker loop with retry & Range validation
│   │   ├── storage.rs     # Crash-safe atomic state persistence (state.json) & SHA-256 verification
│   │   └── manager.rs     # Queue, concurrency, lifecycle commands, rolling speed/ETA & UI snapshot push
│   └── tests/
│       └── engine_integration.rs  # Local HTTP server integration tests
└── boltdm-gui/            # Native Rust GUI (eframe / egui)
    └── src/
        ├── main.rs        # Tokio bridge, event-driven repaint trigger (0% idle CPU), window setup
        ├── app.rs         # Main app state, drag-and-drop, shortcuts, command dispatch
        ├── theme.rs       # ABDM-inspired dark/light theme & formatting utilities
        ├── widgets/       # Custom-painted SegmentMap, SpeedGraph, DownloadRow
        └── views/         # Sidebar, Toolbar, AddDialog, Inspector, Settings
```

## Engineering Invariants & Performance Rules
1. **No Automatic HTTP Decompression:** `reqwest` must NEVER enable transparent `gzip`/`brotli`/`deflate` decompression. Raw byte offsets must match `Range` headers and `Content-Length` 1:1.
2. **Dynamic Work-Stealing Safety:** Segments use half-open intervals `[start, end)` with atomic `current` and `end` (`AtomicU64`). Workers must clamp every received network chunk against the latest `end` before writing so stolen ranges never overlap.
3. **Zero-Merge Disk I/O:** Pre-allocate `.boltdm` temp files with `File::set_len`. Each worker uses its own write handle + 256 KB buffer flushing via `FileExt::seek_write` (Windows) / `FileExt::write_at` (Unix). Finalize via atomic rename at 100%.
4. **0% Idle CPU GUI:** Never call `ctx.request_repaint()` unconditionally in `update()`. Repaints are triggered by user input or by `boltdm-core` snapshot updates (~10–15 Hz only while active downloads exist).
5. **Safe Resume Validation:** Always verify `206 Partial Content` and `If-Range` (ETag / Last-Modified) on resumed ranged downloads; restart cleanly from 0 if the remote file changed.

## Build, Test & Lint Commands
Ensure `%USERPROFILE%\.cargo\bin` is in `PATH`:
- Run all unit & integration tests:
  ```powershell
  cargo test --workspace
  ```
- Lint with Clippy:
  ```powershell
  cargo clippy --workspace --all-targets
  ```
- Run GUI in debug mode:
  ```powershell
  cargo run -p boltdm-gui
  ```
- Build optimized native release binary (`target/release/boltdm-gui.exe`):
  ```powershell
  cargo build --release
  ```

## Git Conventions
- Follow **Conventional Commits** (`feat(scope): ...`, `fix(scope): ...`, `perf(scope): ...`, `test(scope): ...`, `chore: ...`, `docs: ...`).
- Commit every logical milestone cleanly after verifying build/tests.
- Never commit `/target` or temporary `*.boltdm` artifacts.
