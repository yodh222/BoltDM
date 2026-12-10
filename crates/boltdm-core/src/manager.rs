use crate::probe::probe_url;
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
use std::collections::VecDeque;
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
        }
    }
}

struct StateInner {
    config: AppConfig,
    downloads: Vec<DownloadEntry>,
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
    /// Initialize `DownloadManager` using the default platform state path.
    pub fn new(client: Client) -> Self {
        Self::with_state_path(client, default_state_path())
    }

    /// Initialize `DownloadManager` with a custom state file path (ideal for tests).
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
        probe_url(&self.inner.client, url).await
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

            let dest_path = resolve_unique_path(&save_dir, &filename);
            let final_filename = dest_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&filename)
                .to_string();
            let part_path = make_part_path(&dest_path);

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
                status: if req.start_immediately {
                    DownloadStatus::Queued
                } else {
                    DownloadStatus::Paused
                },
                supports_range,
                probed,
                connections,
                persisted_segments: Vec::new(),
                speed_history: VecDeque::with_capacity(MAX_SPEED_HISTORY),
                etag,
                last_modified,
                created_at: Utc::now(),
                completed_at: None,
                sha256: None,
                runtime: None,
            };

            state.downloads.insert(0, entry);
        }

        self.persist_and_publish();
        if req.start_immediately {
            self.schedule_queue();
        }
        Ok(id)
    }

    /// Pause a single active or queued download.
    pub fn pause(&self, id: DownloadId) -> Result<(), CoreError> {
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let entry = state
                .downloads
                .iter_mut()
                .find(|d| d.id == id)
                .ok_or(CoreError::NotFound(id))?;

            if let Some(ref mut rt) = entry.runtime {
                rt.pending_resume = false;
                rt.cancel.cancel();
            } else if entry.status == DownloadStatus::Queued {
                entry.status = DownloadStatus::Paused;
            }
        }
        self.persist_and_publish();
        Ok(())
    }

    /// Pause all active and queued downloads.
    pub fn pause_all(&self) {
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
        self.persist_and_publish();
    }

    /// Resume a paused or failed download.
    pub fn resume(&self, id: DownloadId) -> Result<(), CoreError> {
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            let entry = state
                .downloads
                .iter_mut()
                .find(|d| d.id == id)
                .ok_or(CoreError::NotFound(id))?;

            if let Some(ref mut rt) = entry.runtime {
                if rt.cancel.is_cancelled() {
                    rt.pending_resume = true;
                }
                return Ok(());
            }

            if matches!(entry.status, DownloadStatus::Paused | DownloadStatus::Failed(_)) {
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
                // Brief grace period if workers were still closing handles on Windows.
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

    /// Update configuration and apply live changes (speed limit, concurrency, theme).
    pub fn update_config(&self, mut new_config: AppConfig) {
        new_config.sanitize();
        self.inner
            .limiter
            .set_limit_bps(new_config.global_speed_limit_bps);
        {
            let mut state = self.inner.state.lock().expect("state poisoned");
            state.config = new_config;
        }
        self.persist_and_publish();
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

    /// Gracefully pause active downloads and flush state to disk before application exit.
    pub async fn shutdown(&self) {
        self.pause_all();
        // Wait briefly for workers to flush buffers and exit cleanly.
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

            // Start oldest queued entries first (bottom of list since newest are inserted at 0).
            let mut ids = Vec::new();
            for entry in state.downloads.iter_mut().rev() {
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
        let (needs_probe, url, cancel, bytes_counter) = {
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
                rt.cancel.clone(),
                Arc::clone(&rt.bytes_counter),
            )
        };

        // Step 1: Probe URL if not yet probed.
        if needs_probe {
            let probe_res = tokio::select! {
                _ = cancel.cancelled() => Err(CoreError::Cancelled),
                res = probe_url(&self.inner.client, &url) => res,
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
                                let dest = resolve_unique_path(&entry.save_dir, &probe.filename);
                                entry.filename = dest
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(&probe.filename)
                                    .to_string();
                                entry.part_path = make_part_path(&dest);
                                entry.dest_path = dest;
                            }
                            entry.status = DownloadStatus::Downloading;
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
                )
            };

            if supports_range {
                let Some(total) = total_size else {
                    // Should not happen, fall through to single stream.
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

                // Attach coordinator to runtime for live UI inspection.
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

                for _ in 0..worker_count {
                    let wctx = WorkerContext {
                        client: self.inner.client.clone(),
                        url: final_url.clone(),
                        part_path: part_path.clone(),
                        if_range_validator: if_range_validator.clone(),
                        coordinator: Arc::clone(&coordinator),
                        limiter: Arc::clone(&self.inner.limiter),
                        cancel: worker_cancel.clone(),
                        bytes_counter: Arc::clone(&bytes_counter),
                    };
                    set.spawn(run_ranged_worker(wctx));
                }

                let mut first_error: Option<CoreError> = None;
                let mut remote_changed = false;

                while let Some(joined) = set.join_next().await {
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

                if cancel.is_cancelled() {
                    // Snapshot exact persisted segment state before clearing runtime.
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
                } else {
                    next_status
                };
            }
        }
        self.persist_and_publish();
        self.schedule_queue();
    }

    fn spawn_ticker(&self) {
        let mgr = self.clone();
        self.inner.rt.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(TICK_INTERVAL_MS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut checkpoint_ticks: u32 = 0;

            loop {
                let has_active = {
                    let state = mgr.inner.state.lock().expect("state poisoned");
                    state.downloads.iter().any(|d| d.runtime.is_some())
                };

                if !has_active {
                    // Sleep at 0% CPU until a download starts or shutdown occurs.
                    tokio::select! {
                        _ = mgr.inner.shutdown.cancelled() => break,
                        _ = mgr.inner.ticker_wake.notified() => {
                            interval.reset();
                            continue;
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
                                // Smooth EWMA (alpha = 0.35) for responsive yet flicker-free speed readout.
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
                            // Append a speed graph sample every 4 ticks (~500ms).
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

        let _ = self.inner.snapshot_tx.send(snap);
        self.notify_ui();
    }

    fn publish_snapshot(&self) {
        let snap = {
            let state = self.inner.state.lock().expect("state poisoned");
            build_snapshot(&state)
        };
        let _ = self.inner.snapshot_tx.send(snap);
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
    ManagerSnapshot {
        downloads,
        global_speed_bps,
        active_count,
        config: state.config.clone(),
    }
}

fn make_part_path(dest: &std::path::Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".boltdm");
    PathBuf::from(os)
}
