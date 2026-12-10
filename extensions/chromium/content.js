// Intercepts explicit download links before Chromium creates a DownloadItem.
// This is intentionally conservative: ordinary navigation is never captured.
const DOWNLOADABLE_EXTENSION = /\.(?:7z|apk|avi|bz2|deb|dmg|docx?|exe|flac|gif|gz|img|iso|m4a|mkv|mov|mp3|mp4|msi|pdf|png|rar|rpm|tar|tgz|torrent|wav|webm|zip)(?:$|[?#])/i;

function downloadAnchorFromEvent(event) {
  if (event.button !== 0 || event.defaultPrevented) return null;
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return null;
  // Do not use instanceof here: page and extension execution worlds can expose
  // different DOM wrappers, especially in Opera. Tag/attribute inspection works
  // reliably across those worlds.
  const target = event.composedPath?.().find(
    (node) => node?.nodeType === Node.ELEMENT_NODE && node.matches?.("a[href]")
  ) || event.target?.parentElement?.closest?.("a[href]");
  if (!target || target.tagName !== "A") return null;
  if (target.target && target.target !== "_self") return null;
  const href = target.href;
  if (!href || !/^https?:/i.test(href)) return null;
  if (!target.hasAttribute("download") && !DOWNLOADABLE_EXTENSION.test(href)) return null;
  return target;
}

function interceptDownloadClick(event) {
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
}

// Window is first in the capture path. Registering at document_start lets the
// extension prevent navigation before page-level click handlers start a native
// Chromium download (and before its Save As dialog can be created).
window.addEventListener("click", interceptDownloadClick, true);
