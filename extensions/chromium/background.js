const DEFAULT_SETTINGS = {
  enabled: true,
  port: 16888,
  minSizeBytes: 0,
  skipExtensions: "html,htm,mhtml"
};

async function getSettings() {
  const stored = await chrome.storage.local.get(DEFAULT_SETTINGS);
  return { ...DEFAULT_SETTINGS, ...stored };
}

async function pingBoltDm(port) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 450);
  try {
    const res = await fetch(`http://127.0.0.1:${port}/api/ping`, {
      method: "GET",
      signal: controller.signal
    });
    return res.ok;
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
  }
}

async function getCookieHeaderForUrl(url) {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    if (!cookies || cookies.length === 0) return "";
    return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

async function sendToBoltDm({ url, filename, referer, port, confirm = true }) {
  const cookies = await getCookieHeaderForUrl(url);
  const payload = {
    url,
    filename: filename || null,
    referer: referer || null,
    cookies: cookies || null,
    user_agent: navigator.userAgent,
    // BoltDM opens its own confirmation dialog so the user can set the file
    // name, destination and Turbo preset before any bytes are requested.
    start_immediately: !confirm,
    confirm_before_start: confirm
  };

  const res = await fetch(`http://127.0.0.1:${port}/api/downloads`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      "X-BoltDM-Client": "chromium-extension"
    },
    body: JSON.stringify(payload)
  });

  if (!res.ok) {
    const errText = await res.text().catch(() => "");
    throw new Error(`BoltDM returned HTTP ${res.status}: ${errText}`);
  }
  return res.json();
}

// Used by the document-start content script. Handling a direct download link
// before navigation begins prevents Chromium from opening its own Save As UI.
async function handoffDirectClick({ url, filename, referer }) {
  const settings = await getSettings();
  if (!settings.enabled) return false;
  if (!(await pingBoltDm(settings.port))) return false;
  try {
    await sendToBoltDm({
      url,
      filename,
      referer,
      port: settings.port,
      confirm: true
    });
    return true;
  } catch (err) {
    console.warn("[BoltDM] Direct-link handoff failed:", err);
    return false;
  }
}

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type !== "boltdm-direct-download") return;
  handoffDirectClick(message.payload)
    .then((accepted) => sendResponse({ accepted }))
    .catch(() => sendResponse({ accepted: false }));
  return true;
});

function shouldSkipByExtension(url, filename, skipListRaw) {
  const skipSet = new Set(
    (skipListRaw || "")
      .split(",")
      .map((s) => s.trim().toLowerCase().replace(/^\./, ""))
      .filter(Boolean)
  );
  const target = (filename || url || "").split("?")[0].split("#")[0];
  const dot = target.lastIndexOf(".");
  if (dot === -1) return false;
  const ext = target.slice(dot + 1).toLowerCase();
  return skipSet.has(ext);
}

// Register right-click context menu on install/startup
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "boltdm-download-link",
      title: "Download with BoltDM",
      contexts: ["link", "image", "video", "audio"]
    });
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId !== "boltdm-download-link") return;
  const targetUrl = info.linkUrl || info.srcUrl;
  if (!targetUrl || (!targetUrl.startsWith("http://") && !targetUrl.startsWith("https://"))) {
    return;
  }

  const settings = await getSettings();
  try {
    await sendToBoltDm({
      url: targetUrl,
      referer: tab?.url || info.pageUrl || null,
      port: settings.port
    });
  } catch (err) {
    console.warn("[BoltDM] Context menu handoff failed:", err);
  }
});

// Intercept browser downloads automatically when BoltDM is running & enabled
chrome.downloads.onCreated.addListener(async (item) => {
  const url = item.finalUrl || item.url;
  if (!url || (!url.startsWith("http://") && !url.startsWith("https://"))) {
    return; // Ignore blob:, data:, chrome-extension:, etc.
  }

  const settings = await getSettings();
  if (!settings.enabled) return;

  if (item.fileSize > 0 && settings.minSizeBytes > 0 && item.fileSize < settings.minSizeBytes) {
    return;
  }

  if (shouldSkipByExtension(url, item.filename, settings.skipExtensions)) {
    return;
  }

  const online = await pingBoltDm(settings.port);
  if (!online) {
    // BoltDM is closed — seamlessly allow the browser's built-in download to proceed.
    return;
  }

  try {
    // Cancel browser download and hand off to BoltDM
    await chrome.downloads.cancel(item.id);
    await chrome.downloads.erase({ id: item.id });

    const baseName = item.filename ? item.filename.split(/[\\/]/).pop() : null;
    await sendToBoltDm({
      url,
      filename: baseName || null,
      referer: item.referrer || null,
      port: settings.port
    });
  } catch (err) {
    console.warn("[BoltDM] Failed to hand off download:", err);
  }
});
