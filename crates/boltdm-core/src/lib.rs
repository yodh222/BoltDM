pub mod ipc;
pub mod manager;
pub mod probe;
pub mod scheduler;
pub mod storage;
pub mod throttle;
pub mod types;
pub mod worker;
pub mod writer;

pub use manager::DownloadManager;
pub use types::{
    AddDownloadRequest, AppConfig, CoreError, DownloadId, DownloadSnapshot, DownloadStatus,
    ManagerSnapshot, ProbeResult, SegmentSnapshot, SegmentStatus,
};

use reqwest::Client;
use std::time::Duration;

/// Build a tuned `reqwest::Client` optimized for high-throughput multi-segment downloads:
/// - Pure Rust TLS (`rustls`), zero OpenSSL DLL dependency
/// - HTTP/2 + HTTP/1.1 connection pooling with `TCP_NODELAY`
/// - Zero automatic body decompression (preserves 1:1 raw byte offsets)
/// - Browser-compatible User-Agent so CDNs do not block requests
pub fn build_http_client() -> Result<Client, CoreError> {
    let client = Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) BoltDM/0.2 Chrome/131.0.0.0 Safari/537.36")
        .connect_timeout(Duration::from_secs(20))
        .tcp_nodelay(true)
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .pool_max_idle_per_host(32)
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()?;
    Ok(client)
}
