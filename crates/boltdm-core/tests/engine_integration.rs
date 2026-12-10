use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use boltdm_core::{
    build_http_client, AddDownloadRequest, AppConfig, DownloadManager, DownloadStatus,
};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::net::TcpListener;

#[derive(Clone)]
struct ServerState {
    payload: Arc<Vec<u8>>,
    etag: String,
    fail_first_n_range_gets: Arc<AtomicUsize>,
    throttle_zero_range: bool,
    gentle_delay_ms: u64,
}

fn generate_payload(len: usize) -> (Arc<Vec<u8>>, String) {
    let mut data = vec![0u8; len];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for chunk in data.chunks_mut(8) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let bytes = x.to_le_bytes();
        chunk.copy_from_slice(&bytes[..chunk.len()]);
    }
    let sha = hex::encode(Sha256::digest(&data));
    (Arc::new(data), sha)
}

async fn spawn_test_server(state: ServerState) -> SocketAddr {
    let app = Router::new()
        .route("/ranged", get(ranged_handler).head(head_handler))
        .route("/protected", get(protected_handler).head(protected_head_handler))
        .route("/no-range", get(no_range_handler))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
}

fn has_valid_auth(headers: &HeaderMap) -> bool {
    let ref_ok = headers
        .get(header::REFERER)
        .and_then(|v| v.to_str().ok())
        == Some("https://portal.example.com/files");
    let cookie_ok = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        == Some("session=bolt_secret_42");
    ref_ok && cookie_ok
}

async fn protected_head_handler(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    if !has_valid_auth(&headers) {
        return (StatusCode::FORBIDDEN, "Missing referer or cookie").into_response();
    }
    head_handler(State(state)).await
}

async fn protected_handler(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    if !has_valid_auth(&headers) {
        return (StatusCode::FORBIDDEN, "Missing referer or cookie").into_response();
    }
    ranged_handler(State(state), headers).await
}

async fn head_handler(State(state): State<ServerState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, state.payload.len())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, &state.etag)
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"fallback.bin\"; filename*=UTF-8''test%20payload.bin",
        )
        .body(Body::empty())
        .unwrap()
}

async fn ranged_handler(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let total = state.payload.len();

    let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) else {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_LENGTH, total)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::ETAG, &state.etag)
            .body(Body::from((*state.payload).clone()))
            .unwrap();
    };

    // Simulate transient 503 failures if configured (ignore 0-0 probe)
    if range_val != "bytes=0-0" {
        let prev = state
            .fail_first_n_range_gets
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                if v > 0 {
                    Some(v - 1)
                } else {
                    None
                }
            });
        if prev.is_ok() {
            return (StatusCode::SERVICE_UNAVAILABLE, "transient overload").into_response();
        }
    }

    let range_str = range_val.strip_prefix("bytes=").unwrap();
    let (s_str, e_str) = range_str.split_once('-').unwrap();
    let start: usize = s_str.parse().unwrap();
    let end: usize = if e_str.is_empty() {
        total - 1
    } else {
        e_str.parse::<usize>().unwrap().min(total - 1)
    };
    let slice = state.payload[start..=end].to_vec();
    let len = slice.len();

    let slow_first = state.throttle_zero_range && start == 0 && len > 1;
    let gentle_ms = state.gentle_delay_ms;

    if slow_first || gentle_ms > 0 {
        let chunk_delay = if slow_first {
            Duration::from_millis(25)
        } else {
            Duration::from_millis(gentle_ms)
        };
        let chunk_size = if slow_first { 16 * 1024 } else { 64 * 1024 };

        let stream = async_stream_chunks(slice, chunk_size, chunk_delay);
        return Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_LENGTH, len)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::ETAG, &state.etag)
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{total}"),
            )
            .body(Body::from_stream(stream))
            .unwrap();
    }

    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_LENGTH, len)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, &state.etag)
        .header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total}"),
        )
        .body(Body::from(slice))
        .unwrap()
}

fn async_stream_chunks(
    data: Vec<u8>,
    chunk_size: usize,
    delay: Duration,
) -> impl futures_util::Stream<Item = Result<Vec<u8>, std::io::Error>> {
    futures_util::stream::unfold((data, 0usize), move |(buf, pos)| async move {
        if pos >= buf.len() {
            return None;
        }
        tokio::time::sleep(delay).await;
        let end = (pos + chunk_size).min(buf.len());
        let piece = buf[pos..end].to_vec();
        Some((Ok(piece), (buf, end)))
    })
}

async fn no_range_handler(State(state): State<ServerState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, state.payload.len())
        .body(Body::from((*state.payload).clone()))
        .unwrap()
}

async fn wait_for_terminal(
    mgr: &DownloadManager,
    id: boltdm_core::DownloadId,
    timeout: Duration,
) -> boltdm_core::DownloadSnapshot {
    let deadline = Instant::now() + timeout;
    let mut rx = mgr.subscribe();
    loop {
        let snap = rx.borrow().clone();
        if let Some(d) = snap.downloads.into_iter().find(|d| d.id == id) {
            if d.status.is_terminal() {
                return d;
            }
        }
        if Instant::now() >= deadline {
            panic!("Timed out waiting for download {id} to reach terminal state");
        }
        let _ = tokio::time::timeout(Duration::from_millis(100), rx.changed()).await;
    }
}

#[tokio::test]
async fn multi_segment_download_matches_sha256() {
    let (payload, expected_sha) = generate_payload(4 * 1024 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: false,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );

    let id = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/ranged"),
            save_dir: Some(tmp.path().to_path_buf()),
            filename: None,
            connections: Some(8),
            start_immediately: true,
            probe: None,
            custom_headers: Default::default(),
            scheduled_at: None,
            source: None,
        })
        .unwrap();

    let finished = wait_for_terminal(&mgr, id, Duration::from_secs(15)).await;
    assert_eq!(finished.status, DownloadStatus::Completed);
    assert_eq!(finished.filename, "test payload.bin");
    assert!(finished.supports_range);

    let actual_sha = mgr.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr.shutdown().await;
}

#[tokio::test]
async fn dynamic_work_stealing_under_slow_worker() {
    let (payload, expected_sha) = generate_payload(4 * 1024 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"steal-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: true,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );

    let id = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/ranged"),
            save_dir: Some(tmp.path().to_path_buf()),
            filename: Some("stolen.bin".into()),
            connections: Some(4),
            start_immediately: true,
            probe: None,
            custom_headers: Default::default(),
            scheduled_at: None,
            source: None,
        })
        .unwrap();

    let finished = wait_for_terminal(&mgr, id, Duration::from_secs(20)).await;
    assert_eq!(finished.status, DownloadStatus::Completed);
    // Because worker 0 was throttled, fast workers must have stolen segments (> 4 total segments).
    assert!(
        finished.segments.len() > 4,
        "Expected dynamic work-stealing to create >4 segments, got {}",
        finished.segments.len()
    );

    let actual_sha = mgr.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr.shutdown().await;
}

#[tokio::test]
async fn pause_and_resume_across_manager_restart() {
    let (payload, expected_sha) = generate_payload(4 * 1024 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"resume-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: false,
        gentle_delay_ms: 15,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let state_path = tmp.path().join("state.json");

    let id = {
        let mgr = DownloadManager::with_state_path(
            build_http_client().unwrap(),
            state_path.clone(),
        );
        let id = mgr
            .add_download(AddDownloadRequest {
                url: format!("http://{addr}/ranged"),
                save_dir: Some(tmp.path().to_path_buf()),
                filename: Some("resumable.bin".into()),
                connections: Some(4),
                start_immediately: true,
                probe: None,
            custom_headers: Default::default(),
            scheduled_at: None,
            source: None,
            })
            .unwrap();

        // Wait until partial progress is recorded, then pause & shut down completely.
        let mut rx = mgr.subscribe();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snap = rx.borrow().clone();
            if let Some(d) = snap.downloads.iter().find(|d| d.id == id) {
                if d.downloaded_bytes >= 512 * 1024 {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "Download made no progress");
            let _ = tokio::time::timeout(Duration::from_millis(50), rx.changed()).await;
        }

        mgr.pause(id).unwrap();
        mgr.shutdown().await;
        id
    };

    // Reconstruct a brand-new DownloadManager from persisted state.json
    let mgr2 = DownloadManager::with_state_path(build_http_client().unwrap(), state_path);
    let restored = mgr2
        .snapshot()
        .downloads
        .into_iter()
        .find(|d| d.id == id)
        .expect("restored download missing");
    assert_eq!(restored.status, DownloadStatus::Paused);
    assert!(restored.downloaded_bytes > 0);
    assert!(!restored.segments.is_empty());

    mgr2.resume(id).unwrap();
    let finished = wait_for_terminal(&mgr2, id, Duration::from_secs(20)).await;
    assert_eq!(finished.status, DownloadStatus::Completed);

    let actual_sha = mgr2.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr2.shutdown().await;
}

#[tokio::test]
async fn non_range_server_fallback_succeeds() {
    let (payload, expected_sha) = generate_payload(1024 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"nr-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: false,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );

    let id = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/no-range"),
            save_dir: Some(tmp.path().to_path_buf()),
            filename: Some("single_stream.bin".into()),
            connections: Some(8),
            start_immediately: true,
            probe: None,
            custom_headers: Default::default(),
            scheduled_at: None,
            source: None,
        })
        .unwrap();

    let finished = wait_for_terminal(&mgr, id, Duration::from_secs(15)).await;
    assert_eq!(finished.status, DownloadStatus::Completed);
    assert!(!finished.supports_range);

    let actual_sha = mgr.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr.shutdown().await;
}

#[tokio::test]
async fn transient_503_retries_and_succeeds() {
    let (payload, expected_sha) = generate_payload(2 * 1024 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"retry-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(2)),
        throttle_zero_range: false,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );

    let id = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/ranged"),
            save_dir: Some(tmp.path().to_path_buf()),
            filename: Some("retried.bin".into()),
            connections: Some(4),
            start_immediately: true,
            probe: None,
            custom_headers: Default::default(),
            scheduled_at: None,
            source: None,
        })
        .unwrap();

    let finished = wait_for_terminal(&mgr, id, Duration::from_secs(15)).await;
    assert_eq!(finished.status, DownloadStatus::Completed);

    let actual_sha = mgr.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr.shutdown().await;
}

#[tokio::test]
async fn global_speed_limit_throttles_throughput() {
    let (payload, expected_sha) = generate_payload(1536 * 1024); // 1.5 MB
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"limit-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: false,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );
    mgr.update_config(AppConfig {
        default_download_dir: tmp.path().to_path_buf(),
        global_speed_limit_bps: 768 * 1024, // 768 KB/s => 1.5 MB should take >= ~1.5s
        ..AppConfig::default()
    });

    let started = Instant::now();
    let id = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/ranged"),
            save_dir: Some(tmp.path().to_path_buf()),
            filename: Some("throttled.bin".into()),
            connections: Some(4),
            start_immediately: true,
            probe: None,
            custom_headers: Default::default(),
            scheduled_at: None,
            source: None,
        })
        .unwrap();

    let finished = wait_for_terminal(&mgr, id, Duration::from_secs(15)).await;
    let elapsed = started.elapsed();
    assert_eq!(finished.status, DownloadStatus::Completed);
    assert!(
        elapsed >= Duration::from_millis(1200),
        "Expected throttled download to take >= 1.2s, took {:?}",
        elapsed
    );

    let actual_sha = mgr.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr.shutdown().await;
}

#[tokio::test]
async fn add_and_resume_from_non_tokio_os_thread() {
    let (payload, expected_sha) = generate_payload(2 * 1024 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"gui-thread-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: false,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );

    // Simulate eframe/winit GUI main thread (completely outside Tokio runtime context!)
    let mgr_clone = mgr.clone();
    let save_dir = tmp.path().to_path_buf();
    let url = format!("http://{addr}/ranged");
    let id = std::thread::spawn(move || {
        let id = mgr_clone
            .add_download(AddDownloadRequest {
                url,
                save_dir: Some(save_dir),
                filename: Some("from_gui_thread.bin".into()),
                connections: Some(8),
                start_immediately: false,
                probe: None,
            custom_headers: Default::default(),
            scheduled_at: None,
            source: None,
            })
            .unwrap();
        // Calling resume() from a non-Tokio thread MUST NOT panic!
        mgr_clone.resume(id).unwrap();
        id
    })
    .join()
    .expect("GUI thread panicked on add_download/resume");

    let finished = wait_for_terminal(&mgr, id, Duration::from_secs(15)).await;
    assert_eq!(finished.status, DownloadStatus::Completed);
    let actual_sha = mgr.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr.shutdown().await;
}

#[tokio::test]
#[ignore = "requires internet access to releases.ubuntu.com"]
async fn live_ubuntu_iso_probe_and_partial_download() {
    let url = "https://releases.ubuntu.com/26.04.1/ubuntu-26.04.1-desktop-amd64.iso";
    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );

    let probe = mgr.probe(url).await.expect("live probe failed");
    println!(
        "Live probe OK: file={}, size={:?}, supports_range={}, etag={:?}",
        probe.filename, probe.total_size, probe.supports_range, probe.etag
    );
    assert!(probe.supports_range);
    assert!(probe.total_size.unwrap_or(0) > 1_000_000_000);

    // Start from non-Tokio thread with 8 connections, download >= 1 MB, then cleanly pause.
    let mgr_c = mgr.clone();
    let dir = tmp.path().to_path_buf();
    let id = std::thread::spawn(move || {
        mgr_c
            .add_download(AddDownloadRequest {
                url: url.to_string(),
                save_dir: Some(dir),
                filename: None,
                connections: Some(8),
                start_immediately: true,
                probe: None,
            custom_headers: Default::default(),
            scheduled_at: None,
            source: None,
            })
            .unwrap()
    })
    .join()
    .unwrap();

    let mut rx = mgr.subscribe();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let snap = rx.borrow().clone();
        if let Some(d) = snap.downloads.iter().find(|d| d.id == id) {
            if let DownloadStatus::Failed(ref err) = d.status {
                panic!("Live download failed: {err}");
            }
            if d.downloaded_bytes >= 1024 * 1024 {
                println!(
                    "Live multi-segment OK: downloaded={} bytes, speed={} B/s, active_workers={}, segments={}",
                    d.downloaded_bytes,
                    d.speed_bps,
                    d.active_workers,
                    d.segments.len()
                );
                assert!(d.supports_range);
                assert_eq!(d.segments.len(), 8);
                break;
            }
        }
        assert!(Instant::now() < deadline, "Timed out waiting for 1 MB from Ubuntu mirror");
        let _ = tokio::time::timeout(Duration::from_millis(100), rx.changed()).await;
    }

    mgr.pause(id).unwrap();
    mgr.shutdown().await;
}

#[tokio::test]
async fn ipc_server_accepts_browser_download_with_custom_headers() {
    let (payload, expected_sha) = generate_payload(2 * 1024 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"auth-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: false,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );
    let ipc_port = mgr.start_ipc_on(0).await.unwrap();
    let client = build_http_client().unwrap();

    // 1. Ping IPC
    let ping_txt = client
        .get(format!("http://127.0.0.1:{ipc_port}/api/ping"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let ping: serde_json::Value = serde_json::from_str(&ping_txt).unwrap();
    assert_eq!(ping["app"], "BoltDM");
    assert_eq!(ping["status"], "ok");

    // 2. Submit browser download with Referer & Cookie to protected endpoint
    let post_resp = client
        .post(format!("http://127.0.0.1:{ipc_port}/api/downloads"))
        .header("Content-Type", "application/json")
        .body(
            serde_json::json!({
                "url": format!("http://{addr}/protected"),
                "save_dir": tmp.path(),
                "filename": "protected_browser.bin",
                "connections": 4,
                "start_immediately": true,
                "referer": "https://portal.example.com/files",
                "cookies": "session=bolt_secret_42"
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(post_resp.status(), StatusCode::CREATED);
    let body_txt = post_resp.text().await.unwrap();
    let body: serde_json::Value = serde_json::from_str(&body_txt).unwrap();
    let id = uuid::Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();

    let finished = wait_for_terminal(&mgr, id, Duration::from_secs(15)).await;
    assert_eq!(finished.status, DownloadStatus::Completed);
    assert_eq!(finished.source.as_deref(), Some("browser"));
    assert_eq!(mgr.snapshot().browser_capture_seq, 1);

    // 3. Status endpoint reports completed total
    let status_txt = client
        .get(format!("http://127.0.0.1:{ipc_port}/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let status: serde_json::Value = serde_json::from_str(&status_txt).unwrap();
    assert_eq!(status["total_downloads"], 1);

    let actual_sha = mgr.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr.shutdown().await;
}

#[tokio::test]
async fn scheduled_download_starts_automatically_when_due() {
    let (payload, expected_sha) = generate_payload(1024 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"sched-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: false,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );

    let due = chrono::Utc::now() + chrono::Duration::milliseconds(450);
    let id = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/ranged"),
            save_dir: Some(tmp.path().to_path_buf()),
            filename: Some("scheduled.bin".into()),
            connections: Some(4),
            start_immediately: false,
            probe: None,
            custom_headers: Default::default(),
            scheduled_at: Some(due),
            source: None,
        })
        .unwrap();

    let initial = mgr.snapshot();
    assert_eq!(initial.scheduled_count, 1);
    assert_eq!(initial.downloads[0].status, DownloadStatus::Scheduled);

    // Without calling resume(), scheduler should automatically wake & complete the download.
    let finished = wait_for_terminal(&mgr, id, Duration::from_secs(15)).await;
    assert_eq!(finished.status, DownloadStatus::Completed);
    let actual_sha = mgr.verify_sha256(id).await.unwrap();
    assert_eq!(actual_sha, expected_sha);
    mgr.shutdown().await;
}

#[tokio::test]
async fn batch_add_and_queue_priority_reordering() {
    let (payload, expected_sha) = generate_payload(512 * 1024);
    let addr = spawn_test_server(ServerState {
        payload,
        etag: "\"batch-v1\"".into(),
        fail_first_n_range_gets: Arc::new(AtomicUsize::new(0)),
        throttle_zero_range: false,
        gentle_delay_ms: 0,
    })
    .await;

    let tmp = TempDir::new().unwrap();
    let mgr = DownloadManager::with_state_path(
        build_http_client().unwrap(),
        tmp.path().join("state.json"),
    );

    let urls = vec![
        format!("http://{addr}/ranged?item=1"),
        format!("http://{addr}/ranged?item=2"),
        format!("http://{addr}/ranged?item=3"),
    ];

    let results = mgr.add_batch_downloads(
        urls,
        Some(tmp.path().to_path_buf()),
        Some(2),
        false,
        None,
        Default::default(),
    );
    let ids: Vec<_> = results.into_iter().map(|r| r.unwrap()).collect();
    assert_eq!(ids.len(), 3);

    // Move item 3 up to index 1
    assert!(mgr.move_download(ids[2], true));
    let snap = mgr.snapshot();
    assert_eq!(snap.downloads[1].id, ids[2]);

    mgr.resume_all();
    for id in ids {
        let done = wait_for_terminal(&mgr, id, Duration::from_secs(15)).await;
        assert_eq!(done.status, DownloadStatus::Completed);
        let sha = mgr.verify_sha256(id).await.unwrap();
        assert_eq!(sha, expected_sha);
    }

    mgr.shutdown().await;
}
