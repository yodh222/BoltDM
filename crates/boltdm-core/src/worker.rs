use crate::probe::apply_custom_headers;
use crate::scheduler::SegmentCoordinator;
use crate::throttle::BandwidthLimiter;
use crate::types::CoreError;
use crate::writer::{BufferedPositionalWriter, SequentialWriter};
use futures_util::StreamExt;
use reqwest::header::{ACCEPT_ENCODING, IF_RANGE, RANGE};
use reqwest::{Client, StatusCode};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const MAX_RETRIES_PER_SEGMENT: usize = 5;

#[derive(Clone)]
pub struct WorkerContext {
    pub client: Client,
    pub url: String,
    pub part_path: PathBuf,
    pub if_range_validator: Option<String>,
    pub custom_headers: HashMap<String, String>,
    pub coordinator: Arc<SegmentCoordinator>,
    pub limiter: Arc<BandwidthLimiter>,
    pub cancel: CancellationToken,
    pub bytes_counter: Arc<AtomicU64>,
    /// Counts server-side backpressure responses so the manager can stop
    /// increasing parallelism before the server is overwhelmed.
    pub throttle_signals: Arc<AtomicU64>,
}

/// Run a single ranged worker loop: claims segments (including dynamically stolen ones)
/// until no more work remains or cancellation is requested.
pub async fn run_ranged_worker(ctx: WorkerContext) -> Result<(), CoreError> {
    let mut writer = BufferedPositionalWriter::open(&ctx.part_path)?;

    while !ctx.cancel.is_cancelled() {
        let Some(segment) = ctx.coordinator.claim_work() else {
            break;
        };

        let mut attempt = 0usize;
        loop {
            if ctx.cancel.is_cancelled() {
                writer.flush()?;
                ctx.coordinator.release_as_pending(segment.id);
                return Err(CoreError::Cancelled);
            }

            let (cur, end) = segment.current_and_end();
            if cur >= end {
                writer.flush()?;
                ctx.coordinator.mark_completed(segment.id);
                break;
            }

            let mut req = apply_custom_headers(
                ctx.client
                    .get(&ctx.url)
                    .header(ACCEPT_ENCODING, "identity")
                    .header(RANGE, format!("bytes={cur}-{}", end - 1)),
                &ctx.custom_headers,
            );

            if let Some(ref validator) = ctx.if_range_validator {
                req = req.header(IF_RANGE, validator);
            }

            let send_fut = req.send();
            let resp = tokio::select! {
                _ = ctx.cancel.cancelled() => {
                    writer.flush()?;
                    ctx.coordinator.release_as_pending(segment.id);
                    return Err(CoreError::Cancelled);
                }
                res = send_fut => res,
            };

            let resp = match resp {
                Ok(r) => r,
                Err(err) => {
                    attempt += 1;
                    if attempt > MAX_RETRIES_PER_SEGMENT {
                        writer.flush()?;
                        ctx.coordinator.mark_failed(segment.id);
                        return Err(CoreError::Http(err));
                    }
                    backoff_sleep(attempt, &ctx.cancel).await?;
                    continue;
                }
            };

            let status = resp.status();
            if status == StatusCode::OK {
                // Server ignored Range or If-Range failed because remote file changed.
                writer.flush()?;
                ctx.coordinator.release_as_pending(segment.id);
                return Err(CoreError::RemoteChanged);
            }

            if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                ctx.throttle_signals.fetch_add(1, Ordering::Relaxed);
                attempt += 1;
                if attempt > MAX_RETRIES_PER_SEGMENT {
                    writer.flush()?;
                    ctx.coordinator.mark_failed(segment.id);
                    return Err(CoreError::HttpStatus(status.as_u16()));
                }
                backoff_sleep(attempt, &ctx.cancel).await?;
                continue;
            }

            if status != StatusCode::PARTIAL_CONTENT {
                writer.flush()?;
                ctx.coordinator.mark_failed(segment.id);
                return Err(CoreError::HttpStatus(status.as_u16()));
            }

            // Stream bytes for this segment until we hit its (potentially shortened) end.
            let mut stream = resp.bytes_stream();
            let mut stream_err: Option<CoreError> = None;
            let mut finished_segment = false;

            loop {
                let next_chunk = tokio::select! {
                    _ = ctx.cancel.cancelled() => {
                        writer.flush()?;
                        ctx.coordinator.release_as_pending(segment.id);
                        return Err(CoreError::Cancelled);
                    }
                    item = stream.next() => item,
                };

                match next_chunk {
                    Some(Ok(chunk)) => {
                        if chunk.is_empty() {
                            continue;
                        }
                        let Some((write_offset, allowed)) = segment.reserve_chunk(chunk.len())
                        else {
                            // Another worker stole the tail of our range; stop reading immediately.
                            finished_segment = true;
                            break;
                        };

                        if let Err(io_err) = writer.write_at(write_offset, &chunk[..allowed]) {
                            segment.rollback_chunk(allowed);
                            let _ = writer.flush();
                            ctx.coordinator.mark_failed(segment.id);
                            return Err(io_err);
                        }

                        ctx.bytes_counter
                            .fetch_add(allowed as u64, Ordering::Relaxed);
                        ctx.limiter.acquire(allowed).await;

                        // If we consumed fewer bytes than the chunk offered, we just hit the
                        // dynamically shortened end boundary -> exit stream cleanly.
                        if allowed < chunk.len() {
                            finished_segment = true;
                            break;
                        }

                        let (now_cur, now_end) = segment.current_and_end();
                        if now_cur >= now_end {
                            finished_segment = true;
                            break;
                        }
                    }
                    Some(Err(err)) => {
                        stream_err = Some(CoreError::Http(err));
                        break;
                    }
                    None => {
                        let (now_cur, now_end) = segment.current_and_end();
                        if now_cur >= now_end {
                            finished_segment = true;
                        } else {
                            stream_err = Some(CoreError::Other(format!(
                                "Unexpected EOF on segment {} ({now_cur}/{now_end})",
                                segment.id
                            )));
                        }
                        break;
                    }
                }
            }

            writer.flush()?;

            if finished_segment {
                ctx.coordinator.mark_completed(segment.id);
                break;
            }

            if let Some(err) = stream_err {
                attempt += 1;
                if attempt > MAX_RETRIES_PER_SEGMENT {
                    ctx.coordinator.mark_failed(segment.id);
                    return Err(err);
                }
                backoff_sleep(attempt, &ctx.cancel).await?;
            }
        }
    }

    writer.flush()?;
    Ok(())
}

/// Fallback single-stream downloader for servers that do not support `Range` requests
/// or omit `Content-Length`.
pub async fn run_single_stream(
    client: Client,
    url: String,
    part_path: PathBuf,
    custom_headers: HashMap<String, String>,
    limiter: Arc<BandwidthLimiter>,
    cancel: CancellationToken,
    bytes_counter: Arc<AtomicU64>,
) -> Result<u64, CoreError> {
    let req = apply_custom_headers(
        client.get(&url).header(ACCEPT_ENCODING, "identity"),
        &custom_headers,
    );
    let resp = tokio::select! {
        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
        res = req.send() => res?,
    };

    let status = resp.status();
    if !status.is_success() {
        return Err(CoreError::HttpStatus(status.as_u16()));
    }

    let mut writer = SequentialWriter::create(&part_path)?;
    let mut stream = resp.bytes_stream();
    let mut total_written = 0u64;

    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = writer.flush();
                return Err(CoreError::Cancelled);
            }
            item = stream.next() => item,
        };

        match next {
            Some(Ok(chunk)) => {
                if chunk.is_empty() {
                    continue;
                }
                writer.write_all(&chunk)?;
                let len = chunk.len();
                total_written += len as u64;
                bytes_counter.fetch_add(len as u64, Ordering::Relaxed);
                limiter.acquire(len).await;
            }
            Some(Err(err)) => return Err(CoreError::Http(err)),
            None => break,
        }
    }

    writer.flush()?;
    Ok(total_written)
}

async fn backoff_sleep(attempt: usize, cancel: &CancellationToken) -> Result<(), CoreError> {
    let ms = (250u64 << attempt.min(5)).min(8000);
    tokio::select! {
        _ = cancel.cancelled() => Err(CoreError::Cancelled),
        _ = tokio::time::sleep(Duration::from_millis(ms)) => Ok(()),
    }
}
