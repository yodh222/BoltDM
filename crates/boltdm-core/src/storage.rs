use crate::types::{AppConfig, CoreError, DownloadId, DownloadStatus, PersistedSegment};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedDownload {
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
    pub segments: Vec<PersistedSegment>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub sha256: Option<String>,
    #[serde(default)]
    pub custom_headers: HashMap<String, String>,
    #[serde(default)]
    pub scheduled_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedState {
    pub config: AppConfig,
    pub downloads: Vec<PersistedDownload>,
}

/// Default application state path (`%APPDATA%\BoltDM\state.json` on Windows).
pub fn default_state_path() -> PathBuf {
    if let Some(proj) = directories::ProjectDirs::from("io", "boltdm", "BoltDM") {
        proj.data_local_dir().join("state.json")
    } else {
        PathBuf::from("boltdm_state.json")
    }
}

/// Load persisted state from disk; returns defaults if the file does not exist yet.
pub fn load_state(path: &Path) -> PersistedState {
    match fs::read_to_string(path) {
        Ok(raw) => match serde_json::from_str::<PersistedState>(&raw) {
            Ok(mut state) => {
                state.config.sanitize();
                // Any downloads that were active during an unexpected exit become Paused
                // so the user can resume cleanly without silent data loss.
                for d in &mut state.downloads {
                    if matches!(
                        d.status,
                        DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued
                    ) {
                        d.status = DownloadStatus::Paused;
                    }
                }
                state
            }
            Err(err) => {
                tracing::warn!("Failed to parse state file {}: {err}", path.display());
                PersistedState::default()
            }
        },
        Err(_) => PersistedState::default(),
    }
}

/// Crash-safe atomic persistence: writes to `<state>.tmp` and renames over `<state>`.
pub fn save_state(path: &Path, state: &PersistedState) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(state)?;
    fs::write(&tmp_path, json)?;
    // On Windows, fs::rename fails if destination exists on older FS layers in some cases,
    // though std uses MoveFileExW(MOVEFILE_REPLACE_EXISTING) on modern Rust. Fallback safely.
    if let Err(err) = fs::rename(&tmp_path, path) {
        if path.exists() {
            let _ = fs::remove_file(path);
            fs::rename(&tmp_path, path)?;
        } else {
            return Err(CoreError::Io(err));
        }
    }
    Ok(())
}

/// Compute SHA-256 hex digest of a file on disk using a 256 KB read buffer.
pub async fn compute_file_sha256(path: PathBuf) -> Result<String, CoreError> {
    tokio::task::spawn_blocking(move || -> Result<String, CoreError> {
        let mut file = File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hex::encode(hasher.finalize()))
    })
    .await
    .map_err(|e| CoreError::Other(format!("SHA-256 task failed: {e}")))?
}
