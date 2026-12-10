const DEFAULT_SETTINGS = {
  enabled: true,
  port: 16888
};

function formatSpeed(bps) {
  if (!bps || bps <= 0) return "0 B/s";
  const units = ["B/s", "KB/s", "MB/s", "GB/s"];
  let v = bps;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}

async function refreshStatus(port) {
  const badge = document.getElementById("statusBadge");
  const speedEl = document.getElementById("speedVal");
  const activeEl = document.getElementById("activeVal");
  try {
    const res = await fetch(`http://127.0.0.1:${port}/api/status`);
    if (!res.ok) throw new Error("offline");
    const data = await res.json();
    badge.textContent = "Connected";
    badge.className = "badge online";
    speedEl.textContent = formatSpeed(data.global_speed_bps);
    activeEl.textContent = String(data.active_count || 0);
  } catch {
    badge.textContent = "Offline";
    badge.className = "badge offline";
    speedEl.textContent = "0 B/s";
    activeEl.textContent = "0";
  }
}

document.addEventListener("DOMContentLoaded", async () => {
  const toggle = document.getElementById("enabledToggle");
  const portInput = document.getElementById("portInput");
  const quickUrl = document.getElementById("quickUrl");
  const sendBtn = document.getElementById("sendBtn");
  const feedback = document.getElementById("feedback");

  const settings = await chrome.storage.local.get(DEFAULT_SETTINGS);
  toggle.checked = settings.enabled;
  portInput.value = String(settings.port);

  await refreshStatus(settings.port);

  toggle.addEventListener("change", async () => {
    await chrome.storage.local.set({ enabled: toggle.checked });
    feedback.textContent = toggle.checked ? "Auto-capture enabled" : "Auto-capture paused";
    feedback.className = "feedback ok";
  });

  portInput.addEventListener("change", async () => {
    const port = Math.min(65535, Math.max(1024, Number(portInput.value) || 16888));
    portInput.value = String(port);
    await chrome.storage.local.set({ port });
    await refreshStatus(port);
  });

  sendBtn.addEventListener("click", async () => {
    const url = quickUrl.value.trim();
    if (!url.startsWith("http://") && !url.startsWith("https://")) {
      feedback.textContent = "Enter a valid http:// or https:// URL";
      feedback.className = "feedback err";
      return;
    }
    const port = Number(portInput.value) || 16888;
    try {
      const res = await fetch(`http://127.0.0.1:${port}/api/downloads`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-BoltDM-Client": "chromium-popup"
        },
        body: JSON.stringify({
          url,
          start_immediately: false,
          confirm_before_start: true
        })
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      quickUrl.value = "";
      feedback.textContent = "Sent to BoltDM!";
      feedback.className = "feedback ok";
      await refreshStatus(port);
    } catch {
      feedback.textContent = "BoltDM is not running on port " + port;
      feedback.className = "feedback err";
    }
  });
});
