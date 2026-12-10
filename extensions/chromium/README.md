# BoltDM Chromium Browser Extension (Chrome / Edge / Brave)

Automatically intercepts downloads in Chrome, Microsoft Edge, Brave, Opera, and Vivaldi and hands them off to **BoltDM** with `Referer` and `Cookie` headers preserved.

## Installation

1. Build and open the BoltDM desktop app first. Its sidebar must show **Browser Sync: Ready**.
   The extension connects only to `http://127.0.0.1:16888` by default.
2. Open the extensions page:

   | Browser | Address |
   | --- | --- |
   | Chrome / Brave / other Chromium browsers | `chrome://extensions` |
   | Microsoft Edge | `edge://extensions` |

3. Enable **Developer mode** in the top-right corner.
4. Click **Load unpacked** and select this `extensions/chromium` folder. Do not select
   `manifest.json` directly.
5. Optionally pin **BoltDM Integration** from the browser extension menu for fast access
   to the connection status and quick-send URL box.

## First-use checklist

1. Open the extension popup. The badge should change from **Checking** to an online status.
2. Download any HTTP(S) file, or right-click a link and select **Download with BoltDM**.
3. Confirm that it appears in the BoltDM desktop app.

### Avoiding the browser Save As dialog

BoltDM now opens its own **New Download** confirmation window, where the filename,
folder, and Turbo preset can be selected. Chromium reports a new download only after
its native download flow begins, so an already-open browser **Save As** dialog cannot
be dismissed by an extension. To use BoltDM's confirmation window exclusively, turn
off the browser setting **Ask where to save each file before downloading**:

- Chrome / Brave: open `chrome://settings/downloads`.
- Microsoft Edge: open `edge://settings/downloads`.

Leave the BoltDM extension's **Auto-Capture Downloads** enabled. Future downloads
will be cancelled immediately after the browser creates them and handed to BoltDM's
own confirmation dialog.

For direct file links (for example `.zip`, `.iso`, `.exe`, and links marked with the
HTML `download` attribute), the extension intercepts the click *before* Chromium starts
a download. BoltDM is focused immediately and shows its own confirmation dialog, so no
browser Save As window is created. Websites that generate downloads through custom
JavaScript or opaque URLs can only be intercepted after Chromium creates the download;
use **Download with BoltDM** from the right-click menu for those sites.

For maximum legitimate throughput, enable **Turbo mode** in the desktop app's
**Settings** before creating the download. Browser downloads inherit the desktop
default because the extension leaves the connection count unset.

## Features
- **Auto-Capture:** Intercepts downloads automatically when BoltDM is running; if BoltDM is closed, falls back seamlessly to the browser's built-in downloader.
- **Right-Click Menu:** Right-click any link, image, audio, or video → **Download with BoltDM**.
- **Authenticated Downloads:** Automatically forwards `Referer`, `Cookie`, and `User-Agent` headers to BoltDM.
- **Live Status Popup:** Shows live connection badge, active download count, global speed, and quick-send URL box.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| Popup reports BoltDM is offline | Start BoltDM and ensure **Browser Sync: Ready** appears in its sidebar. Confirm the extension port is `16888`, or matches the port in BoltDM Settings. |
| Browser downloads normally instead of handing off | Enable **Auto-Capture Downloads** in the extension popup. Files matching the configured skip-extension list are intentionally left to the browser. |
| A download fails after handoff | Try the right-click **Download with BoltDM** action. Some sites require an active login, referrer, or cookies; the extension forwards these when the browser allows it. |
| Extension cannot be loaded | Use a Chromium-based browser and select the `extensions/chromium` folder through **Load unpacked** while Developer mode is enabled. |

## Privacy and scope

The extension communicates only with BoltDM on `127.0.0.1`. It reads download metadata
and, when available, forwards the page referrer, cookie header, and user-agent to let
BoltDM make the same authenticated request. No data is sent to a BoltDM cloud service.
