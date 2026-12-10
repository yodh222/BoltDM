use crate::manager::DownloadManager;
use crate::types::{AddDownloadRequest, CoreError};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const MAX_REQUEST_BYTES: usize = 128 * 1024;

#[derive(Debug, Deserialize)]
pub struct IpcAddDownloadPayload {
    pub url: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub save_dir: Option<PathBuf>,
    #[serde(default)]
    pub connections: Option<u8>,
    #[serde(default = "default_true")]
    pub start_immediately: bool,
    #[serde(default)]
    pub confirm_before_start: bool,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize)]
struct PingResponse {
    app: &'static str,
    version: &'static str,
    status: &'static str,
}

#[derive(Debug, Serialize)]
struct StatusResponse {
    app: &'static str,
    version: &'static str,
    active_count: usize,
    scheduled_count: usize,
    total_downloads: usize,
    global_speed_bps: u64,
    ipc_port: Option<u16>,
}

#[derive(Debug, Serialize)]
struct AddResponse {
    id: String,
    status: &'static str,
}

#[derive(Debug, Serialize)]
struct ErrorResponse {
    error: String,
}

/// Start the localhost-only HTTP/1.1 JSON IPC server for Chrome/Edge/Firefox browser extensions.
/// Strictly binds to `127.0.0.1:<port>` so it is never accessible from the network.
pub async fn bind_ipc_listener(port: u16) -> Result<(TcpListener, SocketAddr), CoreError> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let addr = listener.local_addr()?;
    Ok((listener, addr))
}

pub async fn serve_ipc_listener(
    listener: TcpListener,
    manager: DownloadManager,
    cancel: CancellationToken,
) {
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            accept_res = listener.accept() => {
                match accept_res {
                    Ok((stream, _peer)) => {
                        let mgr = manager.clone();
                        tokio::spawn(async move {
                            let _ = handle_connection(stream, mgr).await;
                        });
                    }
                    Err(err) => {
                        tracing::warn!("IPC accept error: {err}");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }
}

async fn handle_connection(mut stream: TcpStream, manager: DownloadManager) -> Result<(), CoreError> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_length: usize = 0;

    let read_res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let n = stream.read(&mut tmp).await?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if buf.len() > MAX_REQUEST_BYTES {
                return Err(CoreError::Other("IPC request too large".into()));
            }
            if header_end.is_none() {
                if let Some(pos) = find_header_end(&buf) {
                    header_end = Some(pos);
                    let header_str = String::from_utf8_lossy(&buf[..pos]);
                    content_length = parse_content_length(&header_str);
                }
            }
            if let Some(h_end) = header_end {
                if buf.len() >= h_end + content_length {
                    break;
                }
            }
        }
        Ok(())
    })
    .await;

    match read_res {
        Ok(Ok(())) => {}
        _ => {
            send_json(
                &mut stream,
                400,
                "Bad Request",
                &ErrorResponse {
                    error: "Malformed or timed out HTTP request".into(),
                },
            )
            .await?;
            return Ok(());
        }
    }

    let Some(h_end) = header_end else {
        return Ok(());
    };

    let head = String::from_utf8_lossy(&buf[..h_end]);
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or(raw_path);

    let body = &buf[h_end..(h_end + content_length).min(buf.len())];

    match (method, path) {
        ("OPTIONS", _) => {
            send_empty(&mut stream, 204, "No Content").await?;
        }
        ("GET", "/api/ping") => {
            send_json(
                &mut stream,
                200,
                "OK",
                &PingResponse {
                    app: "BoltDM",
                    version: env!("CARGO_PKG_VERSION"),
                    status: "ok",
                },
            )
            .await?;
        }
        ("GET", "/api/status") => {
            let snap = manager.snapshot();
            send_json(
                &mut stream,
                200,
                "OK",
                &StatusResponse {
                    app: "BoltDM",
                    version: env!("CARGO_PKG_VERSION"),
                    active_count: snap.active_count,
                    scheduled_count: snap.scheduled_count,
                    total_downloads: snap.downloads.len(),
                    global_speed_bps: snap.global_speed_bps,
                    ipc_port: snap.ipc_listening_port,
                },
            )
            .await?;
        }
        ("POST", "/api/downloads") => {
            match serde_json::from_slice::<IpcAddDownloadPayload>(body) {
                Ok(payload) => {
                    let mut headers = payload.headers;
                    if let Some(ref r) = payload.referer {
                        if !r.trim().is_empty() {
                            headers.insert("Referer".to_string(), r.clone());
                        }
                    }
                    if let Some(ref c) = payload.cookies {
                        if !c.trim().is_empty() {
                            headers.insert("Cookie".to_string(), c.clone());
                        }
                    }
                    if let Some(ref ua) = payload.user_agent {
                        if !ua.trim().is_empty() {
                            headers.insert("User-Agent".to_string(), ua.clone());
                        }
                    }

                    let req = AddDownloadRequest {
                        url: payload.url,
                        save_dir: payload.save_dir,
                        filename: payload.filename,
                        connections: payload.connections,
                        start_immediately: payload.start_immediately,
                        probe: None,
                        custom_headers: headers,
                        scheduled_at: None,
                        source: Some(
                            if payload.confirm_before_start {
                                "browser-confirm"
                            } else {
                                "browser"
                            }
                            .to_string(),
                        ),
                    };

                    match manager.add_download(req) {
                        Ok(id) => {
                            send_json(
                                &mut stream,
                                201,
                                "Created",
                                &AddResponse {
                                    id: id.to_string(),
                                    status: "accepted",
                                },
                            )
                            .await?;
                        }
                        Err(err) => {
                            send_json(
                                &mut stream,
                                400,
                                "Bad Request",
                                &ErrorResponse {
                                    error: err.to_string(),
                                },
                            )
                            .await?;
                        }
                    }
                }
                Err(err) => {
                    send_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        &ErrorResponse {
                            error: format!("Invalid JSON payload: {err}"),
                        },
                    )
                    .await?;
                }
            }
        }
        _ => {
            send_json(
                &mut stream,
                404,
                "Not Found",
                &ErrorResponse {
                    error: format!("Unknown route: {method} {path}"),
                },
            )
            .await?;
        }
    }

    Ok(())
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
}

fn parse_content_length(header_str: &str) -> usize {
    for line in header_str.lines().skip(1) {
        if let Some((name, val)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                return val.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }
    0
}

async fn send_empty(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
) -> Result<(), CoreError> {
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, X-BoltDM-Client\r\n\
         Content-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

async fn send_json<T: Serialize>(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    payload: &T,
) -> Result<(), CoreError> {
    let body = serde_json::to_vec(payload)?;
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\n\
         Content-Type: application/json\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, X-BoltDM-Client\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.flush().await?;
    Ok(())
}
