# BoltDM Chromium Browser Extension (Chrome / Edge / Brave)

Automatically intercepts downloads in Chrome, Microsoft Edge, Brave, Opera, and Vivaldi and hands them off to **BoltDM** with `Referer` and `Cookie` headers preserved.

## Installation (30 Seconds)
1. Make sure **BoltDM** is running (local IPC server listens on `http://127.0.0.1:16888` by default).
2. Open `chrome://extensions` (or `edge://extensions` in Microsoft Edge).
3. Enable **Developer mode** (top-right toggle), click **Load unpacked**, and select this `extensions/chromium` folder.

## Features
- **Auto-Capture:** Intercepts downloads automatically when BoltDM is running; if BoltDM is closed, falls back seamlessly to the browser's built-in downloader.
- **Right-Click Menu:** Right-click any link, image, audio, or video → **Download with BoltDM**.
- **Authenticated Downloads:** Automatically forwards `Referer`, `Cookie`, and `User-Agent` headers to BoltDM.
- **Live Status Popup:** Shows live connection badge, active download count, global speed, and quick-send URL box.
