# BoltDM — Ultra-Lightweight Native Rust Download Manager

**BoltDM** is a high-performance native desktop download manager written 100% in Rust (`boltdm-core` async engine + `boltdm-gui` GPU-accelerated `eframe`/`egui` interface). Built to deliver maximum bandwidth saturation with a minimal memory footprint (~7 MB standalone release binary, 0% idle CPU, zero post-download file-merge freeze).

## Key Features
- **Dynamic Work-Stealing Multi-Segment Engine (1–32 connections):** Fast workers automatically bisect and steal remaining byte ranges from slower workers (4 KB aligned) to eliminate slow-tail stalls near 100%.
- **Zero-Merge Positional Disk I/O:** Pre-allocates `.boltdm` files and flushes 256 KB coalesced write buffers directly to exact byte offsets via Windows `seek_write` (Unix `write_at`), finalizing with an instant atomic rename at 100%.
- **Smart URL Probing & Safe Resume:** `HEAD` + `GET Range: bytes=0-0` fallback, RFC 5987 filename decoding, `If-Range` / `ETag` verification, crash-safe atomic `state.json` persistence, and automatic single-stream fallback when servers lack `Range` support.
- **0% Idle CPU Native Desktop GUI:** Event-driven repaint loop (only redraws on user input or active download ticks), Dark/Light theme, real-time **Segment Map**, live **Speed Sparkline**, clipboard URL auto-detect, drag-and-drop URL support, queue concurrency control, global speed limiter, and on-demand **SHA-256 verification**.

## Quick Start
```powershell
# Run automated unit & integration test suite
cargo test --workspace

# Run strict Clippy lints
cargo clippy --workspace --all-targets -- -D warnings

# Build optimized release binary (target/release/boltdm-gui.exe)
cargo build --release

# Launch BoltDM
.\target\release\boltdm-gui.exe
```

See [AGENTS.md](AGENTS.md) for workspace architecture and engineering invariants.
