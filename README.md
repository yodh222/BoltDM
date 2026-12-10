# BoltDM — Ultra-Lightweight Native Rust Download Manager

**BoltDM** is a high-performance native desktop download manager written 100% in Rust (`boltdm-core` async engine + `boltdm-gui` GPU-accelerated `eframe`/`egui` interface) with Chromium browser integration. Built to deliver maximum bandwidth saturation with a minimal memory footprint (~7.3 MB standalone release binary, 0% idle CPU, zero post-download file-merge freeze).

## Key Features
- **Dynamic Work-Stealing Multi-Segment Engine (1–32 connections):** Fast workers automatically bisect and steal remaining byte ranges from slower workers (4 KB aligned) to eliminate slow-tail stalls near 100%.
- **Zero-Merge Positional Disk I/O + NTFS Sparse (`FSCTL_SET_SPARSE`):** Pre-allocates `.boltdm` files instantaneously (even for 6+ GB ISOs without NTFS zero-fill stalls) and flushes 256 KB coalesced write buffers directly to exact byte offsets via `seek_write` / `write_at`, finalizing via instant atomic rename at 100%.
- **Browser Extension Integration (Chrome / Edge / Brave):** Built-in localhost-only HTTP/1.1 IPC API (`127.0.0.1:16888`) + Manifest V3 extension in [`extensions/chromium/`](extensions/chromium/README.md) that auto-captures browser downloads with `Referer`, `Cookie`, and `User-Agent` headers preserved.
- **Batch Queue, Priority & Scheduled Downloads:** Add single or multi-line batch URLs, reorder queue priority (`^` / `v`), attach custom `Referer`/`Cookie` headers, and schedule off-peak downloads with a zero-CPU wakeup timer.
- **Native Windows System Tray:** Minimize-to-tray on close (`Ctrl+Q` or Tray → Quit to exit cleanly), live speed tray tooltip, quick Resume All / Pause All menu, and embedded cyan BoltDM icon.
- **0% Idle CPU Native Desktop GUI:** Event-driven repaint loop, Dark/Light theme, real-time **Segment Map**, live **Speed Sparkline**, clipboard URL auto-detect + auto-probe, drag-and-drop URLs, global speed limiter, and on-demand **SHA-256 verification** with expected hash matching.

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

## Browser Extension (Chrome, Edge, Brave)

The bundled extension passes browser downloads to BoltDM while preserving the URL,
referrer, cookies, and user agent. It is a local integration: BoltDM listens only on
`127.0.0.1:16888` and is never exposed to the network.

### Install

1. Build and launch BoltDM from this repository:

   ```powershell
   cargo build --release
   .\target\release\boltdm-gui.exe
   ```

2. In Chrome or Brave, open `chrome://extensions`. In Microsoft Edge, open
   `edge://extensions`.
3. Enable **Developer mode** in the top-right corner.
4. Select **Load unpacked** and choose the `extensions/chromium` folder in this
   repository—select the folder itself, not `manifest.json`.
5. Pin the **BoltDM Integration** extension if you want quick access to its status
   popup and URL sender.

### Confirm it works

1. Keep BoltDM running; its sidebar should show **Browser Sync: Ready**.
2. Open the extension popup. Its status badge should show that BoltDM is connected.
3. Download a file normally, or right-click a link and choose **Download with BoltDM**.
   The download will appear in BoltDM instead of the browser download shelf.

Enable **Turbo mode** in BoltDM's desktop **Settings** before starting a download if
you want new browser-originated downloads to use adaptive parallel connections. The
extension intentionally does not set a fixed connection count, so it inherits the
desktop application's current Turbo/default connection setting.

For troubleshooting and browser-specific notes, see
[extensions/chromium/README.md](extensions/chromium/README.md).

See [AGENTS.md](AGENTS.md) for workspace architecture and engineering invariants.
