// Intercepts explicit download links before Chromium creates a DownloadItem.
// This is intentionally conservative: ordinary navigation is never captured.
const DOWNLOADABLE_EXTENSION = /\.(?:7z|apk|avi|bz2|deb|dmg|docx?|exe|flac|gif|gz|img|iso|m4a|mkv|mov|mp3|mp4|msi|pdf|png|rar|rpm|tar|tgz|torrent|wav|webm|zip)(?:$|[?#])/i;

function downloadAnchorFromEvent(event) {
  if (event.button !== 0 || event.defaultPrevented) return null;
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return null;
  const target = event.composedPath?.().find((node) => node instanceof HTMLAnchorElement)
    || event.target?.closest?.("a[href]");
  if (!(target instanceof HTMLAnchorElement)) return null;
  if (target.target && target.target !== "_self") return null;
  const href = target.href;
  if (!href || !/^https?:/i.test(href)) return null;
  if (!target.hasAttribute("download") && !DOWNLOADABLE_EXTENSION.test(href)) return null;
  return target;
}

document.addEventListener("click", (event) => {
  const anchor = downloadAnchorFromEvent(event);
  if (!anchor) return;

  // Stop the browser before it can create a download (and therefore its Save As dialog).
  event.preventDefault();
  event.stopImmediatePropagation();

  chrome.runtime.sendMessage({
    type: "boltdm-direct-download",
    payload: {
      url: anchor.href,
      filename: anchor.getAttribute("download") || null,
      referer: location.href
    }
  }).then((response) => {
    // Preserve normal navigation when BoltDM is off, unavailable, or declines the URL.
    if (!response?.accepted) location.assign(anchor.href);
  }).catch(() => location.assign(anchor.href));
}, true);
