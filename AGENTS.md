# AGENTS.md — BoltDM Development Guide

## Project Overview
**BoltDM** is an ultra-lightweight, high-performance native desktop download manager written in Rust. It uses a Cargo workspace separating the pure-Rust async download engine (`boltdm-core`) from the native GPU-accelerated GUI (`boltdm-gui`, built with `eframe`/`egui`), plus a Manifest V3 Chromium browser extension (`extensions/chromium`).

## Workspace Architecture
```
Cargo.toml                 # Workspace root + release optimization profile
crates/
├── boltdm-core/           # Zero-GUI async download engine library
│   ├── src/
│   │   ├── lib.rs         # Public API & tuned HTTP/2 + rustls client factory
│   │   ├── types.rs       # Models, snapshots, config, status enums (incl. Scheduled)
│   │   ├── probe.rs       # Smart URL probing (HEAD + GET Range:0-0, RFC 5987, custom headers)
│   │   ├── writer.rs      # Zero-merge pre-allocated positional disk I/O (NTFS FSCTL_SET_SPARSE + 256KB seek_write)
│   │   ├── scheduler.rs   # Dynamic work-stealing segment coordinator ([start, end) half-open ranges)
│   │   ├── throttle.rs    # Token-bucket global speed limiter (zero-overhead when unlimited)
│   │   ├── worker.rs      # Multi-segment HTTP/2 + rustls worker loop with retry, custom headers & Range validation
│   │   ├── storage.rs     # Crash-safe atomic state persistence (state.json) & SHA-256 verification
│   │   ├── ipc.rs         # Localhost-only (127.0.0.1) HTTP/1.1 JSON IPC server for browser extensions
│   │   └── manager.rs     # Queue priority, concurrency, scheduler, batch add, collision-safe paths & UI snapshot push
│   └── tests/
│       └── engine_integration.rs  # Local HTTP server & IPC integration tests
└── boltdm-gui/            # Native Rust GUI (eframe / egui)
    └── src/
        ├── main.rs        # Tokio bridge, embedded icon, event-driven repaint trigger (0% idle CPU)
        ├── app.rs         # Main app state, minimize-to-tray, browser capture toasts, drag-and-drop, shortcuts
        ├── tray.rs        # Native Windows System Tray icon, context menu, live speed tooltip, procedural icon
        ├── theme.rs       # ABDM-inspired dark/light theme & formatting utilities
        ├── widgets/       # Custom-painted SegmentMap, SpeedGraph, DownloadRow (priority + status chips)
        └── views/         # Sidebar (Global Speed + IPC indicator), Toolbar, AddDialog (Single/Batch/Schedule/Headers), Inspector, Settings
extensions/
└── chromium/              # Chrome / Edge / Brave Manifest V3 auto-capture browser extension
```

## Engineering Invariants & Performance Rules
1. **No Automatic HTTP Decompression:** `reqwest` must NEVER enable transparent `gzip`/`brotli`/`deflate` decompression. Raw byte offsets must match `Range` headers and `Content-Length` 1:1.
2. **Thread-Safe Tokio Handle:** `DownloadManager` MUST store `tokio::runtime::Handle` internally and use `self.inner.rt.spawn(...)` instead of bare `tokio::spawn(...)` so calls from non-Tokio GUI or System Tray threads never panic.
3. **NTFS Sparse Pre-Allocation (`FSCTL_SET_SPARSE`):** On Windows, always mark newly created `.boltdm` files sparse before `File::set_len(total_size)` so high-offset segment writes never trigger multi-GB synchronous zero-filling.
4. **Dynamic Work-Stealing Safety:** Segments use half-open intervals `[start, end)` guarded by a fast per-segment mutex. Workers reserve exact clamped lengths before writing so stolen ranges never overlap.
5. **Zero-Merge Disk I/O & Collision Safety:** Each worker uses its own write handle + 256 KB buffer flushing via `FileExt::seek_write` (Windows) / `FileExt::write_at` (Unix). `manager.rs` prevents filename/`.boltdm` collisions across concurrent downloads. Finalize via atomic rename at 100%.
6. **0% Idle CPU GUI & Scheduler:** Never call `ctx.request_repaint()` unconditionally in `update()`. Repaints are triggered by user input, tray events, or `boltdm-core` snapshot updates (~8 Hz while active; scheduler sleeps precisely until `earliest scheduled_at` when idle).
7. **Always Use `watch::Sender::send_replace`:** Never use `watch::Sender::send` alone for snapshots, as it drops updates when 0 receivers are attached.
8. **Safe Resume Validation:** Always verify `206 Partial Content` and `If-Range` (ETag / Last-Modified) on resumed ranged downloads; restart cleanly if the remote file changed.

## Build, Test & Lint Commands
Ensure `%USERPROFILE%\.cargo\bin` is in `PATH`:
- Run all unit & integration tests:
  ```powershell
  cargo test --workspace
  ```
- Run live HTTPS mirror smoke test (requires internet):
  ```powershell
  cargo test -p boltdm-core --test engine_integration live_ubuntu_iso_probe_and_partial_download -- --ignored --nocapture
  ```
- Lint with strict Clippy:
  ```powershell
  cargo clippy --workspace --all-targets -- -D warnings
  ```
- Build optimized native release binary (`target/release/boltdm-gui.exe`):
  ```powershell
  cargo build --release
  ```

## Git Conventions
- Follow **Conventional Commits** (`feat(scope): ...`, `fix(scope): ...`, `perf(scope): ...`, `refactor(scope): ...`, `test(scope): ...`, `chore: ...`, `docs: ...`).
- Commit every logical milestone cleanly after verifying build/tests.
- Never commit `/target` or temporary `*.boltdm` artifacts.
