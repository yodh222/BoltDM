use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

/// Lightweight shared token-bucket bandwidth limiter.
/// When `limit_bps == 0` (unlimited), `acquire()` returns immediately with zero locking.
pub struct BandwidthLimiter {
    limit_bps: AtomicU64,
    bucket: Mutex<BucketState>,
}

impl BandwidthLimiter {
    pub fn new(limit_bps: u64) -> Self {
        Self {
            limit_bps: AtomicU64::new(limit_bps),
            bucket: Mutex::new(BucketState {
                tokens: limit_bps as f64,
                last_refill: Instant::now(),
            }),
        }
    }

    pub fn set_limit_bps(&self, limit_bps: u64) {
        self.limit_bps.store(limit_bps, Ordering::Relaxed);
    }

    pub fn limit_bps(&self) -> u64 {
        self.limit_bps.load(Ordering::Relaxed)
    }

    /// Consume `bytes` from the global rate bucket, sleeping if the configured
    /// speed limit has been exceeded.
    pub async fn acquire(&self, bytes: usize) {
        let limit = self.limit_bps.load(Ordering::Relaxed);
        if limit == 0 || bytes == 0 {
            return;
        }

        let wait_duration = {
            let mut state = self.bucket.lock().await;
            let now = Instant::now();
            let elapsed = now.saturating_duration_since(state.last_refill).as_secs_f64();
            state.last_refill = now;

            let rate = limit as f64;
            // Allow small burst (~250ms worth of bytes, min 32 KB) so TCP stays smooth.
            let max_burst = (rate * 0.25).max(32.0 * 1024.0);
            state.tokens = (state.tokens + elapsed * rate).min(max_burst);
            state.tokens -= bytes as f64;

            if state.tokens < 0.0 {
                let deficit = -state.tokens;
                Some(Duration::from_secs_f64((deficit / rate).min(2.0)))
            } else {
                None
            }
        };

        if let Some(dur) = wait_duration {
            tokio::time::sleep(dur).await;
        }
    }
}
