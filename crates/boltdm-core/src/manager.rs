use crate::ipc::{bind_ipc_listener, serve_ipc_listener};
use crate::probe::probe_url_with_headers;
use crate::scheduler::SegmentCoordinator;
use crate::storage::{
    compute_file_sha256, default_state_path, load_state, save_state, PersistedDownload,
    PersistedState,
};
use crate::throttle::BandwidthLimiter;
use crate::types::{
    AddDownloadRequest, AppConfig, CoreError, DownloadId, DownloadSnapshot, DownloadStatus,
    ManagerSnapshot, PersistedSegment, ProbeResult, SegmentSnapshot, SegmentStatus,
};
use crate::worker::{run_ranged_worker, run_single_stream, WorkerContext};
use crate::writer::{finalize_part_file, prepare_part_file, resolve_unique_path};
use chrono::{DateTime, Utc};
use reqwest::Client;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const TICK_INTERVAL_MS: u64 = 125;
const MAX_SPEED_HISTORY: usize = 60;
const ADAPTIVE_INITIAL_WORKERS: usize = 4;
const ADAPTIVE_STEP_WORKERS: usize = 2;
const ADAPTIVE_SAMPLE_INTERVAL: Duration = Duration::from_secs(3);
const MIN_SPEED_GAIN_TO_RAMP: f64 = 1.08;

fn spawn_ranged_worker(set: &mut JoinSet<Result<(), CoreError>>, ctx: WorkerContext) {
    set.spawn(run_ranged_worker(ctx));
}

struct ActiveRuntime {
    cancel: CancellationToken,
    coordinator: Option<Arc<SegmentCoordinator>>,
    bytes_counter: Arc<AtomicU64>,
    last_bytes: u64,
    last_tick: Instant,
    ewma_speed_bps: f64,
    tick_count: u32,
    pending_resume: bool,
}

struct DownloadEntry {
    id: DownloadId,
    url: String,
    final_url: String,
    filename: String,
    custom_filename: bool,
    save_dir: PathBuf,
    dest_path: PathBuf,
    part_path: PathBuf,
    total_size: Option<u64>,
    downloaded_bytes: u64,
    status: DownloadStatus,
    supports_range: bool,
    probed: bool,
    connections: u8,
    persisted_segments: Vec<PersistedSegment>,
    speed_history: VecDeque<u64>,
    etag: Option<String>,
    last_modified: Option<String>,
    created_at: DateTime<Utc>,
    completed_at: Option<DateTime<Utc>>,
    sha256: Option<String>,
    custom_headers: HashMap<String, String>,
    scheduled_at: Option<DateTime<Utc>>,
    source: Option<String>,
    runtime: Option<ActiveRuntime>,
}

impl DownloadEntry {
    fn from_persisted(p: PersistedDownload) -> Self {
        Self {
            id: p.id,
            url: p.url,
            final_url: p.final_url,
            filename: p.filename,
            custom_filename: true,
            save_dir: p.save_dir,
            dest_path: p.dest_path,
            part_path: p.part_path,
            total_size: p.total_size,
            downloaded_bytes: p.downloaded_bytes,
            status: p.status,
            supports_range: p.supports_range,
            probed: p.total_size.is_some() || !p.segments.is_empty(),
            connections: p.connections.clamp(1, 32),
            persisted_segments: p.segments,
            speed_history: VecDeque::with_capacity(MAX_SPEED_HISTORY),
            etag: p.etag,
            last_modified: p.last_modified,
            created_at: p.created_at,
            completed_at: p.completed_at,
            sha256: p.sha256,
            custom_headers: p.custom_headers,
            scheduled_at: p.scheduled_at,
            source: p.source,
            runtime: None,
        }
    }

    fn to_persisted(&self) -> PersistedDownload {
        let (downloaded, segments) = if let Some(ref rt) = self.runtime {
            if let Some(ref coord) = rt.coordinator {
                (coord.downloaded_bytes(), coord.export_persisted())
            } else {
                (
                    rt.bytes_counter.load(Ordering::Relaxed),
                    self.persisted_segments.clone(),
                )
            }
        } else {
            (self.downloaded_bytes, self.persisted_segments.clone())
        };

        PersistedDownload {
            id: self.id,
            url: self.url.clone(),
            final_url: self.final_url.clone(),
            filename: self.filename.clone(),
            save_dir: self.save_dir.clone(),
            dest_path: self.dest_path.clone(),
            part_path: self.part_path.clone(),
            total_size: self.total_size,
            downloaded_bytes: downloaded,
            status: self.status.clone(),
            supports_range: self.supports_range,
            connections: self.connections,
            segments,
            etag: self.etag.clone(),
            last_modified: self.last_modified.clone(),
            created_at: self.created_at,
            completed_at: self.completed_at,
            sha256: self.sha256.clone(),
            custom_headers: self.custom_headers.clone(),
            scheduled_at: self.scheduled_at,
            source: self.source.clone(),
        }
    }

    fn to_snapshot(&self) -> DownloadSnapshot {
        let paused = self.status == DownloadStatus::Paused;
        let (downloaded, active_workers, speed_bps, segments) = if let Some(ref rt) = self.runtime {
            if let Some(ref coord) = rt.coordinator {
                (
                    coord.downloaded_bytes(),
                    coord.active_worker_count(),
                    rt.ewma_speed_bps as u64,
                    coord.snapshot(paused),
                )
            } else {
                (
                    rt.bytes_counter.load(Ordering::Relaxed),
                    usize::from(self.status == DownloadStatus::Downloading),
                    rt.ewma_speed_bps as u64,
                    Vec::new(),
                )
            }
        } else {
            let segs = self
                .persisted_segments
                .iter()
                .map(|s| {
                    let st = if s.current >= s.end {
                        SegmentStatus::Completed
                    } else if matches!(self.status, DownloadStatus::Failed(_)) {
                        SegmentStatus::Failed
                    } else {
                        SegmentStatus::Paused
                    };
                    SegmentSnapshot {
                        id: s.id,
                        start: s.start,
                        current: s.current,
                        end: s.end,
                        status: st,
                    }
                })
                .collect();
            (self.downloaded_bytes, 0, 0, segs)
        };

        let eta_seconds = if speed_bps > 0 {
            self.total_size.map(|total| {
                let remaining = total.saturating_sub(downloaded);
                remaining / speed_bps
            })
        } else {
            None
        };

        DownloadSnapshot {
            id: self.id,
            url: self.url.clone(),
            final_url: self.final_url.clone(),
            filename: self.filename.clone(),
            save_dir: self.save_dir.clone(),
            dest_path: self.dest_path.clone(),
            part_path: self.part_path.clone(),
            total_size: self.total_size,
            downloaded_bytes: downloaded,
            status: self.status.clone(),
            supports_range: self.supports_range,
            connections: self.connections,
            active_workers,
            speed_bps,
            eta_seconds,
            segments,
            speed_history: self.speed_history.iter().copied().collect(),
            etag: self.etag.clone(),
            last_modified: self.last_modified.clone(),
            created_at: self.created_at,
            completed_at: self.completed_at,
            sha256: self.sha256.clone(),
            custom_headers: self.custom_headers.clone(),
            scheduled_at: self.scheduled_at,
            source: self.source.clone(),
        }
    }
}

struct StateInner {
    config: AppConfig,
    downloads: Vec<DownloadEntry>,
    ipc_listening_port: Option<u16>,
    ipc_managed: bool,
    ipc_cancel: Option<CancellationToken>,
    browser_capture_seq: u64,
    last_browser_capture: Option<(DownloadId, String)>,
}

type UpdateCallback = Arc<dyn Fn() + Send + Sync>;

struct ManagerInner {
    rt: tokio::runtime::Handle,
    client: Client,
    state_path: PathBuf,
    limiter: Arc<BandwidthLimiter>,
    state: Mutex<StateInner>,
    snapshot_tx: watch::Sender<ManagerSnapshot>,
    ticker_wake: Notify,
    on_update: Mutex<Option<UpdateCallback>>,
    shutdown: CancellationToken,
}

#[derive(Clone)]
pub struct DownloadManager {
    inner: Arc<ManagerInner>,
}

impl DownloadManager {
    /// Initialize `DownloadManager` using the default platform state path and start IPC if enabled.
    pub fn new(client: Client) -> Self {
        let mgr = Self::with_handle(client, default_state_path(), tokio::runtime::Handle::current());
        mgr.sync_ipc_server();
        mgr
    }

    /// Initialize `DownloadManager` with a custom state file path (ideal for tests; does not auto-bind IPC).
    pub fn with_state_path(client: Client, state_path: PathBuf) -> Self {
        Self::with_handle(client, state_path, tokio::runtime::Handle::current())
    }

    /// Initialize `DownloadManager` with an explicit Tokio runtime handle so every method
    /// (`add_download`, `resume`, `remove`, etc.) is 100% safe to call from non-Tokio GUI/tray threads.
    pub fn with_handle(
        client: Client,
        state_path: PathBuf,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let persisted = load_state(&state_path);
        let limiter = Arc::new(BandwidthLimiter::new(
            persisted.config.global_speed_limit_bps,
        ));
        let entries: Vec<DownloadEntry> = persisted
            .downloads
            .into_iter()
            .map(DownloadEntry::from_persisted)
            .collect();

        let state_inner = StateInner {
            config: persisted.config,
            downloads: entries,
            ipc_listening_port: None,
            ipc_managed: false,
            ipc_cancel: None,
            browser_capture_seq: 0,
            last_browser_capture: None,
        };

        let initial_snapshot = build_snapshot(&state_inner);
        let (snapshot_tx, _) = watch::channel(initial_snapshot);

        let manager = Self {
            inner: Arc::new(ManagerInner {
                rt,
                client,
                state_path,
                limiter,
                state: Mutex::new(state_inner),
                snapshot_tx,
                ticker_wake: Notify::new(),
                on_update: Mutex::new(None),
                shutdown: CancellationToken::new(),
            }),
        };

        manager.spawn_ticker();
        manager
    }

    /// Start or restart the localhost HTTP IPC server according to `config.ipc_enabled` & `config.ipc_port`.
    pub fn sync_ipc_server(&self) {
        let (enabled, port) = {
            let mut state = self.inner.state.lock().expect("state poisoned");
            state.ipc_managed = true;
            if let Some(prev) = state.ipc_cancel.take() {
                prev.cancel();
            }
            state.ipc_listening_port = None;
            (state.config.ipc_enabled, state.config.ipc_port)
        };

        if !enabled {
            self.publish_snapshot();
            return;
        }

        let cancel = CancellationToken::new();
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            state.ipc_cancel = Some(cancel.clone());
        }

        let mgr = self.clone();
        self.inner.rt.spawn(async move {
            match bind_ipc_listener(port).await {
                Ok((listener, addr)) => {
                    tracing::info!("BoltDM local IPC listening on http://{addr}");
                    {
                        let mut state = mgr.inner.state.lock().expect("state poisoned");
                        state.ipc_listening_port = Some(addr.port());
                    }
                    mgr.publish_snapshot();
                    serve_ipc_listener(listener, mgr.clone(), cancel).await;
                }
                Err(err) => {
                    tracing::warn!("Could not bind local IPC on 127.0.0.1:{port}: {err}");
                    {
                        let mut state = mgr.inner.state.lock().expect("state poisoned");
                        state.ipc_listening_port = None;
                    }
                    mgr.publish_snapshot();
                }
            }
        });
    }

    /// Explicitly start the localhost IPC server on a specific port (`0` for ephemeral OS port) and return the bound port.
    pub async fn start_ipc_on(&self, port: u16) -> Result<u16, CoreError> {
        let (listener, addr) = bind_ipc_listener(port).await?;
        let cancel = CancellationToken::new();
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            if let Some(prev) = state.ipc_cancel.take() {
                prev.cancel();
            }
            state.ipc_cancel = Some(cancel.clone());
            state.ipc_listening_port = Some(addr.port());
        }
        self.publish_snapshot();

        let mgr = self.clone();
        self.inner.rt.spawn(async move {
            serve_ipc_listener(listener, mgr, cancel).await;
        });
        Ok(addr.port())
    }

    /// Register an optional callback invoked whenever a new `ManagerSnapshot` is published
    /// (e.g. `egui::Context::request_repaint()` for 0% idle CPU UI).
    pub fn set_on_update_callback<F>(&self, cb: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        let mut guard = self.inner.on_update.lock().expect("on_update poisoned");
        *guard = Some(Arc::new(cb));
    }

    /// Subscribe to snapshot updates.
    pub fn subscribe(&self) -> watch::Receiver<ManagerSnapshot> {
        self.inner.snapshot_tx.subscribe()
    }

    /// Get the latest immutable snapshot immediately.
    pub fn snapshot(&self) -> ManagerSnapshot {
        self.inner.snapshot_tx.borrow().clone()
    }

    /// Probe a URL to inspect filename, size, and range support before starting a download.
    pub async fn probe(&self, url: &str) -> Result<ProbeResult, CoreError> {
        probe_url_with_headers(&self.inner.client, url, &HashMap::new()).await
    }

    /// Probe a URL with custom headers (`Referer`, `Cookie`, `Authorization`, etc.).
    pub async fn probe_with_headers(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
    ) -> Result<ProbeResult, CoreError> {
        probe_url_with_headers(&self.inner.client, url, headers).await
    }

    /// Add a new download to the manager.
    pub fn add_download(&self, req: AddDownloadRequest) -> Result<DownloadId, CoreError> {
        let trimmed = req.url.trim().to_string();
        let parsed = url::Url::parse(&trimmed).map_err(|e| CoreError::InvalidUrl(e.to_string()))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(CoreError::InvalidUrl(
                "Only http:// and https:// URLs are supported".to_string(),
            ));
        }

        let id = Uuid::new_v4();
        let mut should_schedule = false;
        let mut wake_ticker = false;

        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let save_dir = req
                .save_dir
                .unwrap_or_else(|| state.config.default_download_dir.clone());
            let connections = req
                .connections
                .unwrap_or(state.config.default_connections)
                .clamp(1, 32);

            let (final_url, detected_name, total_size, supports_range, etag, last_modified, probed) =
                if let Some(p) = req.probe {
                    (
                        p.final_url,
                        p.filename,
                        p.total_size,
                        p.supports_range,
                        p.etag,
                        p.last_modified,
                        true,
                    )
                } else {
                    let fallback_name = parsed
                        .path_segments()
                        .and_then(|mut s| s.rfind(|seg| !seg.is_empty()))
                        .map(crate::probe::percent_decode)
                        .map(|s| crate::probe::sanitize_filename(&s))
                        .unwrap_or_else(|| "download.bin".to_string());
                    (trimmed.clone(), fallback_name, None, false, None, None, false)
                };

            let (filename, custom_filename) = match req.filename.filter(|f| !f.trim().is_empty()) {
                Some(custom) => (crate::probe::sanitize_filename(&custom), true),
                None => (detected_name, false),
            };

            let dest_path = resolve_unique_for_state(&save_dir, &filename, &state.downloads, None);
            let final_filename = dest_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&filename)
                .to_string();
            let part_path = make_part_path(&dest_path);

            let now = Utc::now();
            let (status, scheduled_at) = match req.scheduled_at {
                Some(ts) if ts > now => {
                    wake_ticker = true;
                    (DownloadStatus::Scheduled, Some(ts))
                }
                _ if req.start_immediately => {
                    should_schedule = true;
                    (DownloadStatus::Queued, None)
                }
                _ => (DownloadStatus::Paused, None),
            };

            if matches!(
                req.source.as_deref(),
                Some("browser") | Some("browser-confirm")
            ) {
                state.browser_capture_seq = state.browser_capture_seq.wrapping_add(1);
                state.last_browser_capture = Some((id, final_filename.clone()));
            }

            let entry = DownloadEntry {
                id,
                url: trimmed,
                final_url,
                filename: final_filename,
                custom_filename,
                save_dir,
                dest_path,
                part_path,
                total_size,
                downloaded_bytes: 0,
                status,
                supports_range,
                probed,
                connections,
                persisted_segments: Vec::new(),
                speed_history: VecDeque::with_capacity(MAX_SPEED_HISTORY),
                etag,
                last_modified,
                created_at: now,
                completed_at: None,
                sha256: None,
                custom_headers: req.custom_headers,
                scheduled_at,
                source: req.source,
                runtime: None,
            };

            state.downloads.insert(0, entry);
        }

        self.persist_and_publish();
        if wake_ticker {
            self.inner.ticker_wake.notify_one();
        }
        if should_schedule {
            self.schedule_queue();
        }
        Ok(id)
    }

    /// Add multiple URLs at once (batch queue / batch scheduled download).
    pub fn add_batch_downloads(
        &self,
        urls: Vec<String>,
        save_dir: Option<PathBuf>,
        connections: Option<u8>,
        start_immediately: bool,
        scheduled_at: Option<DateTime<Utc>>,
        custom_headers: HashMap<String, String>,
    ) -> Vec<Result<DownloadId, CoreError>> {
        // Insert in reverse so the first URL in the list sits at the top of the queue.
        let mut results = Vec::with_capacity(urls.len());
        for url in urls.into_iter().rev() {
            let trimmed = url.trim().to_string();
            if trimmed.is_empty() {
                continue;
            }
            let res = self.add_download(AddDownloadRequest {
                url: trimmed,
                save_dir: save_dir.clone(),
                filename: None,
                connections,
                start_immediately,
                probe: None,
                custom_headers: custom_headers.clone(),
                scheduled_at,
                source: Some("batch".to_string()),
            });
            results.push(res);
        }
        results.reverse();
        results
    }

    /// Move a download up or down in the list (controls queue priority order).
    pub fn move_download(&self, id: DownloadId, up: bool) -> bool {
        let moved = {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let Some(pos) = state.downloads.iter().position(|d| d.id == id) else {
                return false;
            };
            if up && pos > 0 {
                state.downloads.swap(pos, pos - 1);
                true
            } else if !up && pos + 1 < state.downloads.len() {
                state.downloads.swap(pos, pos + 1);
                true
            } else {
                false
            }
        };
        if moved {
            self.persist_and_publish();
        }
        moved
    }

    /// Schedule (or clear schedule for) a download.
    pub fn set_schedule(
        &self,
        id: DownloadId,
        scheduled_at: Option<DateTime<Utc>>,
    ) -> Result<(), CoreError> {
        let mut wake = false;
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let entry = state
                .downloads
                .iter_mut()
                .find(|d| d.id == id)
                .ok_or(CoreError::NotFound(id))?;
            if entry.status == DownloadStatus::Completed {
                return Ok(());
            }
            if let Some(ts) = scheduled_at {
                if let Some(ref mut rt) = entry.runtime {
                    rt.pending_resume = false;
                    rt.cancel.cancel();
                }
                entry.scheduled_at = Some(ts);
                if entry.runtime.is_none() {
                    entry.status = DownloadStatus::Scheduled;
                }
                wake = true;
            } else {
                entry.scheduled_at = None;
                if entry.status == DownloadStatus::Scheduled {
                    entry.status = DownloadStatus::Paused;
                }
            }
        }
        self.persist_and_publish();
        if wake {
            self.inner.ticker_wake.notify_one();
        }
        Ok(())
    }

    /// Pause a single active, queued, or scheduled download.
    pub fn pause(&self, id: DownloadId) -> Result<(), CoreError> {
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let entry = state
                .downloads
                .iter_mut()
                .find(|d| d.id == id)
                .ok_or(CoreError::NotFound(id))?;

            entry.scheduled_at = None;
            if let Some(ref mut rt) = entry.runtime {
                rt.pending_resume = false;
                rt.cancel.cancel();
            } else if matches!(entry.status, DownloadStatus::Queued | DownloadStatus::Scheduled) {
                entry.status = DownloadStatus::Paused;
            }
        }
        self.persist_and_publish();
        Ok(())
    }

    /// Pause all active, queued, and scheduled downloads.
    pub fn pause_all(&self) {
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            for entry in &mut state.downloads {
                entry.scheduled_at = None;
                if let Some(ref mut rt) = entry.runtime {
                    rt.pending_resume = false;
                    rt.cancel.cancel();
                } else if matches!(entry.status, DownloadStatus::Queued | DownloadStatus::Scheduled)
                {
                    entry.status = DownloadStatus::Paused;
                }
            }
        }
        self.persist_and_publish();
    }

    /// Resume a paused, scheduled, or failed download immediately.
    pub fn resume(&self, id: DownloadId) -> Result<(), CoreError> {
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let entry = state
                .downloads
                .iter_mut()
                .find(|d| d.id == id)
                .ok_or(CoreError::NotFound(id))?;

            entry.scheduled_at = None;
            if let Some(ref mut rt) = entry.runtime {
                if rt.cancel.is_cancelled() {
                    rt.pending_resume = true;
                }
                return Ok(());
            }

            if matches!(
                entry.status,
                DownloadStatus::Paused | DownloadStatus::Failed(_) | DownloadStatus::Scheduled
            ) {
                entry.status = DownloadStatus::Queued;
            }
        }
        self.persist_and_publish();
        self.schedule_queue();
        Ok(())
    }

    /// Resume all paused or failed downloads.
    pub fn resume_all(&self) {
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            for entry in &mut state.downloads {
                if entry.runtime.is_none()
                    && matches!(entry.status, DownloadStatus::Paused | DownloadStatus::Failed(_))
                {
                    entry.scheduled_at = None;
                    entry.status = DownloadStatus::Queued;
                }
            }
        }
        self.persist_and_publish();
        self.schedule_queue();
    }

    /// Remove a download entry, optionally deleting its partial or completed file on disk.
    pub fn remove(&self, id: DownloadId, delete_files: bool) -> Result<(), CoreError> {
        let removed = {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let pos = state
                .downloads
                .iter()
                .position(|d| d.id == id)
                .ok_or(CoreError::NotFound(id))?;
            let entry = state.downloads.remove(pos);
            if let Some(ref rt) = entry.runtime {
                rt.cancel.cancel();
            }
            entry
        };

        if delete_files {
            let part = removed.part_path;
            let dest = removed.dest_path;
            self.inner.rt.spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let _ = std::fs::remove_file(&part);
                if removed.status == DownloadStatus::Completed {
                    let _ = std::fs::remove_file(&dest);
                }
            });
        }

        self.persist_and_publish();
        self.schedule_queue();
        Ok(())
    }

    /// Remove all completed downloads from the list (never deletes completed files on disk).
    pub fn clear_completed(&self) {
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            state
                .downloads
                .retain(|d| d.status != DownloadStatus::Completed);
        }
        self.persist_and_publish();
    }

    /// Update configuration and apply live changes (speed limit, concurrency, IPC, theme).
    pub fn update_config(&self, mut new_config: AppConfig) {
        new_config.sanitize();
        self.inner
            .limiter
            .set_limit_bps(new_config.global_speed_limit_bps);

        let restart_ipc = {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let ipc_changed = state.ipc_managed
                && (state.config.ipc_enabled != new_config.ipc_enabled
                    || state.config.ipc_port != new_config.ipc_port);
            state.config = new_config;
            ipc_changed
        };

        self.persist_and_publish();
        if restart_ipc {
            self.sync_ipc_server();
        }
        self.schedule_queue();
    }

    /// Compute and cache SHA-256 digest of a completed download.
    pub async fn verify_sha256(&self, id: DownloadId) -> Result<String, CoreError> {
        let path = {
            let state = self.inner.state.lock().expect("state poisoned");
            let entry = state
                .downloads
                .iter()
                .find(|d| d.id == id)
                .ok_or(CoreError::NotFound(id))?;
            if entry.status != DownloadStatus::Completed {
                return Err(CoreError::Other(
                    "SHA-256 verification is only available for completed downloads".to_string(),
                ));
            }
            entry.dest_path.clone()
        };

        let digest = compute_file_sha256(path).await?;
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                entry.sha256 = Some(digest.clone());
            }
        }
        self.persist_and_publish();
        Ok(digest)
    }

    /// Gracefully pause active downloads, stop IPC server, and flush state to disk before exit.
    pub async fn shutdown(&self) {
        // Cancel IPC listener if active
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            if let Some(ipc_c) = state.ipc_cancel.take() {
                ipc_c.cancel();
            }
            state.ipc_listening_port = None;
        }

        // Pause active downloads (preserve Scheduled items across restarts!)
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            for entry in &mut state.downloads {
                if let Some(ref mut rt) = entry.runtime {
                    rt.pending_resume = false;
                    rt.cancel.cancel();
                } else if entry.status == DownloadStatus::Queued {
                    entry.status = DownloadStatus::Paused;
                }
            }
        }

        for _ in 0..30 {
            let any_running = {
                let state = self.inner.state.lock().expect("state poisoned");
                state.downloads.iter().any(|d| d.runtime.is_some())
            };
            if !any_running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.inner.shutdown.cancel();
        self.persist_and_publish();
    }

    fn schedule_queue(&self) {
        let to_start: Vec<DownloadId> = {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let active = state
                .downloads
                .iter()
                .filter(|d| d.runtime.is_some())
                .count();
            let slots = state.config.max_concurrent_downloads.saturating_sub(active);
            if slots == 0 {
                return;
            }

            // Start queued downloads in priority (top-to-bottom list) order.
            let mut ids = Vec::new();
            for entry in state.downloads.iter_mut() {
                if ids.len() >= slots {
                    break;
                }
                if entry.status == DownloadStatus::Queued && entry.runtime.is_none() {
                    entry.status = if entry.probed {
                        DownloadStatus::Downloading
                    } else {
                        DownloadStatus::Probing
                    };
                    entry.runtime = Some(ActiveRuntime {
                        cancel: CancellationToken::new(),
                        coordinator: None,
                        bytes_counter: Arc::new(AtomicU64::new(0)),
                        last_bytes: 0,
                        last_tick: Instant::now(),
                        ewma_speed_bps: 0.0,
                        tick_count: 0,
                        pending_resume: false,
                    });
                    ids.push(entry.id);
                }
            }
            ids
        };

        if !to_start.is_empty() {
            self.publish_snapshot();
            self.inner.ticker_wake.notify_one();
            for id in to_start {
                let mgr = self.clone();
                self.inner.rt.spawn(async move {
                    mgr.run_download_task(id).await;
                });
            }
        }
    }

    async fn run_download_task(&self, id: DownloadId) {
        let (needs_probe, url, custom_headers, cancel, bytes_counter) = {
            let state = self.inner.state.lock().expect("state poisoned");
            let Some(entry) = state.downloads.iter().find(|d| d.id == id) else {
                return;
            };
            let Some(ref rt) = entry.runtime else {
                return;
            };
            (
                !entry.probed,
                entry.url.clone(),
                entry.custom_headers.clone(),
                rt.cancel.clone(),
                Arc::clone(&rt.bytes_counter),
            )
        };

        // Step 1: Probe URL if not yet probed.
        if needs_probe {
            let probe_res = tokio::select! {
                _ = cancel.cancelled() => Err(CoreError::Cancelled),
                res = probe_url_with_headers(&self.inner.client, &url, &custom_headers) => res,
            };

            match probe_res {
                Ok(probe) => {
                    {
                        let mut state = self.inner.state.lock().expect("state poisoned");
                        if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                            entry.final_url = probe.final_url;
                            entry.total_size = probe.total_size;
                            entry.supports_range = probe.supports_range;
                            entry.etag = probe.etag;
                            entry.last_modified = probe.last_modified;
                            entry.probed = true;
                            if !entry.custom_filename {
                                let save_dir = entry.save_dir.clone();
                                let dest = resolve_unique_for_state(
                                    &save_dir,
                                    &probe.filename,
                                    &state.downloads,
                                    Some(id),
                                );
                                if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                                    entry.filename = dest
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or(&probe.filename)
                                        .to_string();
                                    entry.part_path = make_part_path(&dest);
                                    entry.dest_path = dest;
                                }
                            }
                            if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                                entry.status = DownloadStatus::Downloading;
                            }
                        }
                    }
                    self.persist_and_publish();
                }
                Err(CoreError::Cancelled) => {
                    self.finish_task_cleanup(id, DownloadStatus::Paused);
                    return;
                }
                Err(err) => {
                    self.finish_task_cleanup(id, DownloadStatus::Failed(err.to_string()));
                    return;
                }
            }
        }

        // Step 2: Execute download (ranged multi-segment or single-stream fallback).
        let mut restart_fresh_once = false;
        loop {
            let (
                final_url,
                part_path,
                dest_path,
                total_size,
                supports_range,
                connections,
                persisted_segments,
                if_range_validator,
                headers,
            ) = {
                let state = self.inner.state.lock().expect("state poisoned");
                let Some(entry) = state.downloads.iter().find(|d| d.id == id) else {
                    return;
                };
                let validator = entry.etag.clone().or_else(|| entry.last_modified.clone());
                (
                    entry.final_url.clone(),
                    entry.part_path.clone(),
                    entry.dest_path.clone(),
                    entry.total_size,
                    entry.supports_range && !restart_fresh_once,
                    entry.connections,
                    if restart_fresh_once {
                        Vec::new()
                    } else {
                        entry.persisted_segments.clone()
                    },
                    validator,
                    entry.custom_headers.clone(),
                )
            };

            if supports_range {
                let Some(total) = total_size else {
                    restart_fresh_once = true;
                    continue;
                };

                let prep_path = part_path.clone();
                let prep_res = tokio::task::spawn_blocking(move || {
                    prepare_part_file(&prep_path, Some(total))
                })
                .await
                .map_err(|e| CoreError::Other(format!("Pre-allocation task failed: {e}")))
                .and_then(|r| r);

                if let Err(err) = prep_res {
                    self.finish_task_cleanup(id, DownloadStatus::Failed(err.to_string()));
                    return;
                }

                let can_resume_segments = !persisted_segments.is_empty()
                    && std::fs::metadata(&part_path)
                        .map(|m| m.len() == total)
                        .unwrap_or(false);

                let coordinator = Arc::new(if can_resume_segments {
                    SegmentCoordinator::from_persisted(total, &persisted_segments)
                } else {
                    SegmentCoordinator::new(total, connections)
                });

                {
                    let mut state = self.inner.state.lock().expect("state poisoned");
                    if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                        if let Some(ref mut rt) = entry.runtime {
                            rt.coordinator = Some(Arc::clone(&coordinator));
                        }
                    }
                }
                self.publish_snapshot();

                let worker_count = (connections as usize).clamp(1, 32);
                let mut set = JoinSet::new();
                let worker_cancel = cancel.child_token();
                let throttle_signals = Arc::new(AtomicU64::new(0));
                let mut workers_started = 0usize;

                // Begin conservatively and prove that more parallel requests are helping
                // before opening them. This is kinder to servers than starting all 32 at once.
                let initial_workers = worker_count.min(ADAPTIVE_INITIAL_WORKERS);
                for _ in 0..initial_workers {
                    let wctx = WorkerContext {
                        client: self.inner.client.clone(),
                        url: final_url.clone(),
                        part_path: part_path.clone(),
                        if_range_validator: if_range_validator.clone(),
                        custom_headers: headers.clone(),
                        coordinator: Arc::clone(&coordinator),
                        limiter: Arc::clone(&self.inner.limiter),
                        cancel: worker_cancel.clone(),
                        bytes_counter: Arc::clone(&bytes_counter),
                        throttle_signals: Arc::clone(&throttle_signals),
                    };
                    spawn_ranged_worker(&mut set, wctx);
                    workers_started += 1;
                }

                let mut first_error: Option<CoreError> = None;
                let mut remote_changed = false;
                let mut ramp_interval = tokio::time::interval(ADAPTIVE_SAMPLE_INTERVAL);
                ramp_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                // Consume the immediate first tick; every later tick is a real observation window.
                ramp_interval.tick().await;
                let mut last_sample_bytes = bytes_counter.load(Ordering::Relaxed);
                let mut last_sample_at = Instant::now();
                let mut last_speed: Option<f64> = None;
                let mut last_throttle_signals = 0u64;
                let mut stop_ramping = false;

                while !set.is_empty() {
                    tokio::select! {
                        joined = set.join_next() => {
                            let Some(joined) = joined else { continue; };
                            match joined {
                                Ok(Ok(())) => {}
                                Ok(Err(CoreError::Cancelled)) => {}
                                Ok(Err(CoreError::RemoteChanged)) => {
                                    remote_changed = true;
                                    worker_cancel.cancel();
                                }
                                Ok(Err(err)) => {
                                    if first_error.is_none() {
                                        first_error = Some(err);
                                    }
                                    worker_cancel.cancel();
                                }
                                Err(join_err) => {
                                    if first_error.is_none() {
                                        first_error =
                                            Some(CoreError::Other(format!("Worker panicked: {join_err}")));
                                    }
                                    worker_cancel.cancel();
                                }
                            }
                        }
                        _ = ramp_interval.tick(), if !stop_ramping && workers_started < worker_count => {
                            let now = Instant::now();
                            let current_bytes = bytes_counter.load(Ordering::Relaxed);
                            let elapsed = now.duration_since(last_sample_at).as_secs_f64().max(0.001);
                            let speed = current_bytes.saturating_sub(last_sample_bytes) as f64 / elapsed;
                            let signals = throttle_signals.load(Ordering::Relaxed);

                            // A 429/5xx is an explicit signal to stop adding pressure. Existing
                            // workers continue with their retry backoff and finish normally.
                            if signals > last_throttle_signals {
                                stop_ramping = true;
                                tracing::debug!(id = %id, signals, "adaptive concurrency stopped after server backpressure");
                            } else if last_speed.is_none_or(|previous| speed >= previous * MIN_SPEED_GAIN_TO_RAMP) {
                                let to_start = ADAPTIVE_STEP_WORKERS.min(worker_count - workers_started);
                                for _ in 0..to_start {
                                    let wctx = WorkerContext {
                                        client: self.inner.client.clone(),
                                        url: final_url.clone(),
                                        part_path: part_path.clone(),
                                        if_range_validator: if_range_validator.clone(),
                                        custom_headers: headers.clone(),
                                        coordinator: Arc::clone(&coordinator),
                                        limiter: Arc::clone(&self.inner.limiter),
                                        cancel: worker_cancel.clone(),
                                        bytes_counter: Arc::clone(&bytes_counter),
                                        throttle_signals: Arc::clone(&throttle_signals),
                                    };
                                    spawn_ranged_worker(&mut set, wctx);
                                    workers_started += 1;
                                }
                                tracing::debug!(id = %id, workers_started, speed_bps = speed as u64, "adaptive concurrency increased");
                            } else {
                                stop_ramping = true;
                                tracing::debug!(id = %id, workers_started, speed_bps = speed as u64, "adaptive concurrency reached throughput plateau");
                            }

                            last_sample_bytes = current_bytes;
                            last_sample_at = now;
                            last_speed = Some(speed);
                            last_throttle_signals = signals;
                        }
                    }
                }

                if cancel.is_cancelled() {
                    let saved_segs = coordinator.export_persisted();
                    let saved_bytes = coordinator.downloaded_bytes();
                    {
                        let mut state = self.inner.state.lock().expect("state poisoned");
                        if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                            entry.persisted_segments = saved_segs;
                            entry.downloaded_bytes = saved_bytes;
                        }
                    }
                    self.finish_task_cleanup(id, DownloadStatus::Paused);
                    return;
                }

                if remote_changed && !restart_fresh_once {
                    tracing::warn!(
                        "Remote file changed or Range ignored for {}; falling back to fresh single-stream",
                        final_url
                    );
                    restart_fresh_once = true;
                    bytes_counter.store(0, Ordering::Relaxed);
                    continue;
                }

                if let Some(err) = first_error {
                    let saved_segs = coordinator.export_persisted();
                    let saved_bytes = coordinator.downloaded_bytes();
                    {
                        let mut state = self.inner.state.lock().expect("state poisoned");
                        if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                            entry.persisted_segments = saved_segs;
                            entry.downloaded_bytes = saved_bytes;
                        }
                    }
                    self.finish_task_cleanup(id, DownloadStatus::Failed(err.to_string()));
                    return;
                }

                if coordinator.is_all_completed() {
                    let final_segs = coordinator.export_persisted();
                    match finalize_part_file(&part_path, &dest_path) {
                        Ok(final_dest) => {
                            {
                                let mut state = self.inner.state.lock().expect("state poisoned");
                                if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id)
                                {
                                    entry.dest_path = final_dest.clone();
                                    if let Some(n) =
                                        final_dest.file_name().and_then(|s| s.to_str())
                                    {
                                        entry.filename = n.to_string();
                                    }
                                    entry.downloaded_bytes = total;
                                    entry.persisted_segments = final_segs;
                                    entry.completed_at = Some(Utc::now());
                                }
                            }
                            self.finish_task_cleanup(id, DownloadStatus::Completed);
                            return;
                        }
                        Err(err) => {
                            self.finish_task_cleanup(id, DownloadStatus::Failed(err.to_string()));
                            return;
                        }
                    }
                } else {
                    self.finish_task_cleanup(
                        id,
                        DownloadStatus::Failed("Download ended with incomplete segments".into()),
                    );
                    return;
                }
            } else {
                // Single-stream fallback (server does not support Range requests).
                bytes_counter.store(0, Ordering::Relaxed);
                {
                    let mut state = self.inner.state.lock().expect("state poisoned");
                    if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                        entry.supports_range = false;
                        entry.persisted_segments.clear();
                        if let Some(ref mut rt) = entry.runtime {
                            rt.coordinator = None;
                        }
                    }
                }

                match run_single_stream(
                    self.inner.client.clone(),
                    final_url,
                    part_path.clone(),
                    headers,
                    Arc::clone(&self.inner.limiter),
                    cancel.clone(),
                    Arc::clone(&bytes_counter),
                )
                .await
                {
                    Ok(written) => match finalize_part_file(&part_path, &dest_path) {
                        Ok(final_dest) => {
                            {
                                let mut state = self.inner.state.lock().expect("state poisoned");
                                if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id)
                                {
                                    entry.dest_path = final_dest.clone();
                                    if let Some(n) =
                                        final_dest.file_name().and_then(|s| s.to_str())
                                    {
                                        entry.filename = n.to_string();
                                    }
                                    entry.total_size = Some(written);
                                    entry.downloaded_bytes = written;
                                    entry.completed_at = Some(Utc::now());
                                }
                            }
                            self.finish_task_cleanup(id, DownloadStatus::Completed);
                            return;
                        }
                        Err(err) => {
                            self.finish_task_cleanup(id, DownloadStatus::Failed(err.to_string()));
                            return;
                        }
                    },
                    Err(CoreError::Cancelled) => {
                        self.finish_task_cleanup(id, DownloadStatus::Paused);
                        return;
                    }
                    Err(err) => {
                        self.finish_task_cleanup(id, DownloadStatus::Failed(err.to_string()));
                        return;
                    }
                }
            }
        }
    }

    fn finish_task_cleanup(&self, id: DownloadId, next_status: DownloadStatus) {
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            if let Some(entry) = state.downloads.iter_mut().find(|d| d.id == id) {
                let pending_resume = entry
                    .runtime
                    .as_ref()
                    .map(|rt| rt.pending_resume)
                    .unwrap_or(false);
                entry.runtime = None;
                entry.status = if pending_resume && next_status == DownloadStatus::Paused {
                    DownloadStatus::Queued
                } else if entry.scheduled_at.is_some() && next_status == DownloadStatus::Paused {
                    DownloadStatus::Scheduled
                } else {
                    next_status
                };
            }
        }
        self.persist_and_publish();
        self.schedule_queue();
    }

    fn promote_due_scheduled(&self) -> (bool, Option<Duration>) {
        let now = Utc::now();
        let mut promoted_any = false;
        let mut earliest_wait: Option<Duration> = None;

        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            for entry in &mut state.downloads {
                if entry.status == DownloadStatus::Scheduled {
                    match entry.scheduled_at {
                        Some(ts) if ts <= now => {
                            entry.status = DownloadStatus::Queued;
                            entry.scheduled_at = None;
                            promoted_any = true;
                        }
                        Some(ts) => {
                            let wait = (ts - now)
                                .to_std()
                                .unwrap_or(Duration::from_millis(50))
                                .max(Duration::from_millis(25));
                            earliest_wait = Some(match earliest_wait {
                                Some(prev) => prev.min(wait),
                                None => wait,
                            });
                        }
                        None => {
                            entry.status = DownloadStatus::Paused;
                        }
                    }
                }
            }
        }

        if promoted_any {
            self.persist_and_publish();
            self.schedule_queue();
        }
        (promoted_any, earliest_wait)
    }

    fn spawn_ticker(&self) {
        let mgr = self.clone();
        self.inner.rt.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(TICK_INTERVAL_MS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut checkpoint_ticks: u32 = 0;

            loop {
                let (_, next_schedule_wait) = mgr.promote_due_scheduled();

                let has_active = {
                    let state = mgr.inner.state.lock().expect("state poisoned");
                    state.downloads.iter().any(|d| d.runtime.is_some())
                };

                if !has_active {
                    // Sleep at 0% CPU until a download starts, a scheduled item becomes due, or shutdown occurs.
                    match next_schedule_wait {
                        Some(wait) => {
                            tokio::select! {
                                _ = mgr.inner.shutdown.cancelled() => break,
                                _ = mgr.inner.ticker_wake.notified() => {
                                    interval.reset();
                                    continue;
                                }
                                _ = tokio::time::sleep(wait) => {
                                    continue;
                                }
                            }
                        }
                        None => {
                            tokio::select! {
                                _ = mgr.inner.shutdown.cancelled() => break,
                                _ = mgr.inner.ticker_wake.notified() => {
                                    interval.reset();
                                    continue;
                                }
                            }
                        }
                    }
                }

                tokio::select! {
                    _ = mgr.inner.shutdown.cancelled() => break,
                    _ = interval.tick() => {}
                }

                let now = Instant::now();
                let should_checkpoint;
                {
                    let mut state = mgr.inner.state.lock().expect("state poisoned");
                    for entry in &mut state.downloads {
                        if let Some(ref mut rt) = entry.runtime {
                            let cur_bytes = rt.bytes_counter.load(Ordering::Relaxed);
                            let dt = now.saturating_duration_since(rt.last_tick).as_secs_f64();
                            if dt >= 0.05 {
                                let delta = cur_bytes.saturating_sub(rt.last_bytes);
                                let inst_bps = delta as f64 / dt;
                                if rt.ewma_speed_bps == 0.0 {
                                    rt.ewma_speed_bps = inst_bps;
                                } else {
                                    rt.ewma_speed_bps =
                                        0.35 * inst_bps + 0.65 * rt.ewma_speed_bps;
                                }
                                rt.last_bytes = cur_bytes;
                                rt.last_tick = now;
                            }
                            rt.tick_count = rt.tick_count.wrapping_add(1);
                            if rt.tick_count.is_multiple_of(4) {
                                if entry.speed_history.len() >= MAX_SPEED_HISTORY {
                                    entry.speed_history.pop_front();
                                }
                                entry.speed_history.push_back(rt.ewma_speed_bps as u64);
                            }
                        }
                    }

                    checkpoint_ticks = checkpoint_ticks.wrapping_add(1);
                    should_checkpoint = checkpoint_ticks.is_multiple_of(16);
                }

                if should_checkpoint {
                    mgr.persist_and_publish();
                } else {
                    mgr.publish_snapshot();
                }
            }
        });
    }

    fn persist_and_publish(&self) {
        let (persisted, snap) = {
            let state = self.inner.state.lock().expect("state poisoned");
            let persisted = PersistedState {
                config: state.config.clone(),
                downloads: state.downloads.iter().map(|d| d.to_persisted()).collect(),
            };
            let snap = build_snapshot(&state);
            (persisted, snap)
        };

        if let Err(err) = save_state(&self.inner.state_path, &persisted) {
            tracing::error!("Failed to save state: {err}");
        }

        self.inner.snapshot_tx.send_replace(snap);
        self.notify_ui();
    }

    fn publish_snapshot(&self) {
        let snap = {
            let state = self.inner.state.lock().expect("state poisoned");
            build_snapshot(&state)
        };
        self.inner.snapshot_tx.send_replace(snap);
        self.notify_ui();
    }

    fn notify_ui(&self) {
        let cb = self
            .inner
            .on_update
            .lock()
            .expect("on_update poisoned")
            .clone();
        if let Some(cb) = cb {
            cb();
        }
    }
}

fn build_snapshot(state: &StateInner) -> ManagerSnapshot {
    let downloads: Vec<DownloadSnapshot> = state.downloads.iter().map(|d| d.to_snapshot()).collect();
    let global_speed_bps = downloads.iter().map(|d| d.speed_bps).sum();
    let active_count = downloads.iter().filter(|d| d.status.is_active()).count();
    let scheduled_count = downloads
        .iter()
        .filter(|d| d.status == DownloadStatus::Scheduled)
        .count();
    ManagerSnapshot {
        downloads,
        global_speed_bps,
        active_count,
        scheduled_count,
        ipc_listening_port: state.ipc_listening_port,
        browser_capture_seq: state.browser_capture_seq,
        last_browser_capture: state.last_browser_capture.clone(),
        config: state.config.clone(),
    }
}

fn make_part_path(dest: &std::path::Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".boltdm");
    PathBuf::from(os)
}

fn resolve_unique_for_state(
    save_dir: &std::path::Path,
    filename: &str,
    existing: &[DownloadEntry],
    ignore_id: Option<DownloadId>,
) -> PathBuf {
    let is_taken = |candidate: &std::path::Path| -> bool {
        let part = make_part_path(candidate);
        if candidate.exists() || part.exists() {
            return true;
        }
        existing.iter().any(|e| {
            ignore_id != Some(e.id) && (e.dest_path == candidate || e.part_path == part)
        })
    };

    let base = resolve_unique_path(save_dir, filename);
    if !is_taken(&base) {
        return base;
    }

    let path = std::path::Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    let ext = path.extension().and_then(|e| e.to_str());

    for n in 1..=9999 {
        let alt = match ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        let p = save_dir.join(alt);
        if !is_taken(&p) {
            return p;
        }
    }

    save_dir.join(format!("{stem}_{}", Uuid::new_v4()))
}
