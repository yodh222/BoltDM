use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use thiserror::Error;
use uuid::Uuid;

pub type DownloadId = Uuid;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Invalid URL: {0}")]
    InvalidUrl(String),

    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Server returned HTTP status {0}")]
    HttpStatus(u16),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("Download not found: {0}")]
    NotFound(DownloadId),

    #[error("Download cancelled")]
    Cancelled,

    #[error("Remote file changed on server; restart required")]
    RemoteChanged,

    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadStatus {
    Scheduled,
    Queued,
    Probing,
    Downloading,
    Paused,
    Completed,
    Failed(String),
}

impl DownloadStatus {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Probing | Self::Downloading)
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed | Self::Failed(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SegmentStatus {
    Pending,
    Active,
    Completed,
    Paused,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentSnapshot {
    pub id: usize,
    pub start: u64,
    pub current: u64,
    pub end: u64,
    pub status: SegmentStatus,
}

impl SegmentSnapshot {
    pub fn downloaded(&self) -> u64 {
        self.current.saturating_sub(self.start)
    }

    pub fn length(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }

    pub fn remaining(&self) -> u64 {
        self.end.saturating_sub(self.current)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedSegment {
    pub id: usize,
    pub start: u64,
    pub current: u64,
    pub end: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub original_url: String,
    pub final_url: String,
    pub filename: String,
    pub total_size: Option<u64>,
    pub supports_range: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AddDownloadRequest {
    pub url: String,
    pub save_dir: Option<PathBuf>,
    pub filename: Option<String>,
    pub connections: Option<u8>,
    pub start_immediately: bool,
    pub probe: Option<ProbeResult>,
    pub custom_headers: HashMap<String, String>,
    pub scheduled_at: Option<DateTime<Utc>>,
    pub source: Option<String>,
}

impl AddDownloadRequest {
    pub fn simple(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            save_dir: None,
            filename: None,
            connections: None,
            start_immediately: true,
            probe: None,
            custom_headers: HashMap::new(),
            scheduled_at: None,
            source: None,
        }
    }
}

fn default_ipc_enabled() -> bool {
    true
}

fn default_ipc_port() -> u16 {
    16888
}

fn default_minimize_to_tray() -> bool {
    true
}

fn default_ui_scale_percent() -> u16 {
    100
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub default_download_dir: PathBuf,
    pub default_connections: u8,
    /// Uses the highest safe parallelism preset for new downloads. This does not
    /// fabricate bandwidth; it helps when a server limits each connection.
    #[serde(default)]
    pub turbo_mode: bool,
    pub max_concurrent_downloads: usize,
    pub global_speed_limit_bps: u64,
    pub dark_mode: bool,
    #[serde(default = "default_ipc_enabled")]
    pub ipc_enabled: bool,
    #[serde(default = "default_ipc_port")]
    pub ipc_port: u16,
    #[serde(default = "default_minimize_to_tray")]
    pub minimize_to_tray: bool,
    #[serde(default = "default_ui_scale_percent")]
    pub ui_scale_percent: u16,
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_download_dir = directories::UserDirs::new()
            .and_then(|u| u.download_dir().map(PathBuf::from))
            .unwrap_or_else(|| {
                std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
            });
        Self {
            default_download_dir,
            default_connections: 8,
            turbo_mode: false,
            max_concurrent_downloads: 3,
            global_speed_limit_bps: 0,
            dark_mode: true,
            ipc_enabled: default_ipc_enabled(),
            ipc_port: default_ipc_port(),
            minimize_to_tray: default_minimize_to_tray(),
            ui_scale_percent: default_ui_scale_percent(),
        }
    }
}

impl AppConfig {
    pub fn sanitize(&mut self) {
        if self.turbo_mode {
            self.default_connections = 32;
        }
        self.default_connections = self.default_connections.clamp(1, 32);
        self.max_concurrent_downloads = self.max_concurrent_downloads.clamp(1, 10);
        if self.ipc_port < 1024 {
            self.ipc_port = default_ipc_port();
        }
        self.ui_scale_percent = self.ui_scale_percent.clamp(90, 140);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadSnapshot {
    pub id: DownloadId,
    pub url: String,
    pub final_url: String,
    pub filename: String,
    pub save_dir: PathBuf,
    pub dest_path: PathBuf,
    pub part_path: PathBuf,
    pub total_size: Option<u64>,
    pub downloaded_bytes: u64,
    pub status: DownloadStatus,
    pub supports_range: bool,
    pub connections: u8,
    pub active_workers: usize,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub segments: Vec<SegmentSnapshot>,
    pub speed_history: Vec<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub sha256: Option<String>,
    pub custom_headers: HashMap<String, String>,
    pub scheduled_at: Option<DateTime<Utc>>,
    pub source: Option<String>,
}

impl DownloadSnapshot {
    pub fn progress_fraction(&self) -> f32 {
        match self.total_size {
            Some(total) if total > 0 => {
                (self.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32
            }
            _ => {
                if self.status == DownloadStatus::Completed {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ManagerSnapshot {
    pub downloads: Vec<DownloadSnapshot>,
    pub global_speed_bps: u64,
    pub active_count: usize,
    pub scheduled_count: usize,
    pub ipc_listening_port: Option<u16>,
    pub browser_capture_seq: u64,
    pub last_browser_capture: Option<(DownloadId, String)>,
    pub config: AppConfig,
}
