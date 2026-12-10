use crate::types::{PersistedSegment, SegmentSnapshot, SegmentStatus};
use std::sync::{Arc, Mutex};

/// Minimum bytes per initial segment so small files don't waste TCP handshakes.
pub const DEFAULT_MIN_SEGMENT_BYTES: u64 = 256 * 1024;
/// Minimum remaining bytes required on an active segment before another worker can steal half of it.
pub const DEFAULT_MIN_STEAL_BYTES: u64 = 256 * 1024;
/// Align dynamic split points to 4 KB disk blocks.
const BLOCK_ALIGN: u64 = 4096;

#[derive(Debug, Clone, Copy)]
struct SegmentBounds {
    current: u64,
    end: u64,
}

/// A single contiguous half-open byte range `[start, end)` being downloaded.
/// `bounds` is guarded by a fast uncontended per-segment `Mutex` so dynamic
/// work-stealing and worker chunk reservations are strictly race-free.
#[derive(Debug)]
pub struct Segment {
    pub id: usize,
    pub start: u64,
    bounds: Mutex<SegmentBounds>,
}

impl Segment {
    pub fn new(id: usize, start: u64, current: u64, end: u64) -> Self {
        Self {
            id,
            start,
            bounds: Mutex::new(SegmentBounds { current, end }),
        }
    }

    pub fn current_and_end(&self) -> (u64, u64) {
        let b = self.bounds.lock().expect("segment bounds poisoned");
        (b.current, b.end)
    }

    /// Reserve up to `requested` bytes starting at the current cursor, clamped to `end`.
    /// Returns `Some((write_offset, allowed_len))` or `None` if this segment has reached `end`.
    pub fn reserve_chunk(&self, requested: usize) -> Option<(u64, usize)> {
        let mut b = self.bounds.lock().expect("segment bounds poisoned");
        if b.current >= b.end {
            return None;
        }
        let rem = b.end - b.current;
        let allowed = (requested as u64).min(rem) as usize;
        let offset = b.current;
        b.current += allowed as u64;
        Some((offset, allowed))
    }

    /// Roll back a reservation if writing to disk failed.
    pub fn rollback_chunk(&self, bytes: usize) {
        let mut b = self.bounds.lock().expect("segment bounds poisoned");
        b.current = b.current.saturating_sub(bytes as u64);
    }

    /// Attempt to split the remaining range of this segment in half for work-stealing.
    /// Returns `Some((new_start, old_end))` if `remaining >= min_steal_bytes`.
    fn try_steal(&self, min_steal_bytes: u64) -> Option<(u64, u64)> {
        let mut b = self.bounds.lock().expect("segment bounds poisoned");
        let rem = b.end.saturating_sub(b.current);
        if rem < min_steal_bytes {
            return None;
        }
        let raw_mid = b.current + rem / 2;
        let aligned_mid = (raw_mid + BLOCK_ALIGN - 1) & !(BLOCK_ALIGN - 1);
        let mid = if aligned_mid > b.current && aligned_mid < b.end {
            aligned_mid
        } else {
            raw_mid
        };
        if mid <= b.current || mid >= b.end {
            return None;
        }
        let old_end = b.end;
        b.end = mid;
        Some((mid, old_end))
    }
}

struct CoordinatorInner {
    segments: Vec<Arc<Segment>>,
    statuses: Vec<SegmentStatus>,
    steals_count: usize,
}

/// Coordinates multi-segment allocation and dynamic work-stealing across workers.
pub struct SegmentCoordinator {
    total_size: u64,
    min_steal_bytes: u64,
    inner: Mutex<CoordinatorInner>,
}

impl SegmentCoordinator {
    /// Create a fresh coordinator dividing `total_size` into up to `max_connections` initial segments.
    pub fn new(total_size: u64, max_connections: u8) -> Self {
        Self::new_with_thresholds(
            total_size,
            max_connections,
            DEFAULT_MIN_SEGMENT_BYTES,
            DEFAULT_MIN_STEAL_BYTES,
        )
    }

    pub fn new_with_thresholds(
        total_size: u64,
        max_connections: u8,
        min_segment_bytes: u64,
        min_steal_bytes: u64,
    ) -> Self {
        let max_conns = (max_connections.max(1) as u64).min(32);
        let optimal_count = if total_size == 0 {
            0
        } else {
            let by_size = (total_size / min_segment_bytes.max(1)).max(1);
            max_conns.min(by_size) as usize
        };

        let mut segments = Vec::with_capacity(optimal_count);
        let mut statuses = Vec::with_capacity(optimal_count);

        if optimal_count > 0 {
            let base_chunk = total_size / optimal_count as u64;
            let mut offset = 0u64;
            for i in 0..optimal_count {
                let end = if i == optimal_count - 1 {
                    total_size
                } else {
                    let raw_end = offset + base_chunk;
                    let aligned = (raw_end / BLOCK_ALIGN) * BLOCK_ALIGN;
                    if aligned > offset && aligned < total_size {
                        aligned
                    } else {
                        raw_end
                    }
                };
                segments.push(Arc::new(Segment::new(i, offset, offset, end)));
                statuses.push(SegmentStatus::Pending);
                offset = end;
            }
        }

        Self {
            total_size,
            min_steal_bytes: min_steal_bytes.max(8192),
            inner: Mutex::new(CoordinatorInner {
                segments,
                statuses,
                steals_count: 0,
            }),
        }
    }

    /// Restore a coordinator from persisted segment state (for pause/resume across restarts).
    pub fn from_persisted(total_size: u64, persisted: &[PersistedSegment]) -> Self {
        let mut segments = Vec::with_capacity(persisted.len());
        let mut statuses = Vec::with_capacity(persisted.len());

        for (idx, p) in persisted.iter().enumerate() {
            let cur = p.current.clamp(p.start, p.end);
            segments.push(Arc::new(Segment::new(idx, p.start, cur, p.end)));
            if cur >= p.end {
                statuses.push(SegmentStatus::Completed);
            } else {
                statuses.push(SegmentStatus::Pending);
            }
        }

        Self {
            total_size,
            min_steal_bytes: DEFAULT_MIN_STEAL_BYTES,
            inner: Mutex::new(CoordinatorInner {
                segments,
                statuses,
                steals_count: 0,
            }),
        }
    }

    pub fn total_size(&self) -> u64 {
        self.total_size
    }

    pub fn steals_count(&self) -> usize {
        self.inner.lock().expect("coord poisoned").steals_count
    }

    /// Claim the next available segment, or dynamically steal the second half of the
    /// active segment with the largest remaining byte span.
    pub fn claim_work(&self) -> Option<Arc<Segment>> {
        let mut inner = self.inner.lock().expect("coord poisoned");

        // 1. Pick up any Pending segment with remaining bytes first.
        for i in 0..inner.segments.len() {
            if inner.statuses[i] == SegmentStatus::Pending {
                let (cur, end) = inner.segments[i].current_and_end();
                if cur < end {
                    inner.statuses[i] = SegmentStatus::Active;
                    return Some(Arc::clone(&inner.segments[i]));
                } else {
                    inner.statuses[i] = SegmentStatus::Completed;
                }
            }
        }

        // 2. Work-stealing: find Active segment with the largest remaining byte range.
        let mut best_idx: Option<usize> = None;
        let mut best_rem: u64 = 0;

        for i in 0..inner.segments.len() {
            if inner.statuses[i] == SegmentStatus::Active {
                let (cur, end) = inner.segments[i].current_and_end();
                let rem = end.saturating_sub(cur);
                if rem >= self.min_steal_bytes && rem > best_rem {
                    best_rem = rem;
                    best_idx = Some(i);
                }
            }
        }

        if let Some(idx) = best_idx {
            if let Some((new_start, old_end)) = inner.segments[idx].try_steal(self.min_steal_bytes)
            {
                let new_id = inner.segments.len();
                let stolen = Arc::new(Segment::new(new_id, new_start, new_start, old_end));
                inner.segments.push(Arc::clone(&stolen));
                inner.statuses.push(SegmentStatus::Active);
                inner.steals_count += 1;
                return Some(stolen);
            }
        }

        None
    }

    /// Mark a segment completed when its cursor reached `end`.
    pub fn mark_completed(&self, segment_id: usize) {
        let mut inner = self.inner.lock().expect("coord poisoned");
        if let Some(status) = inner.statuses.get_mut(segment_id) {
            *status = SegmentStatus::Completed;
        }
    }

    /// Release an unfinished segment back to Pending (on pause/cancel or transient requeue).
    pub fn release_as_pending(&self, segment_id: usize) {
        let mut inner = self.inner.lock().expect("coord poisoned");
        if let Some(seg) = inner.segments.get(segment_id) {
            let (cur, end) = seg.current_and_end();
            if let Some(status) = inner.statuses.get_mut(segment_id) {
                *status = if cur >= end {
                    SegmentStatus::Completed
                } else {
                    SegmentStatus::Pending
                };
            }
        }
    }

    /// Mark a segment failed after exhausting retries.
    pub fn mark_failed(&self, segment_id: usize) {
        let mut inner = self.inner.lock().expect("coord poisoned");
        if let Some(status) = inner.statuses.get_mut(segment_id) {
            *status = SegmentStatus::Failed;
        }
    }

    pub fn is_all_completed(&self) -> bool {
        let inner = self.inner.lock().expect("coord poisoned");
        inner.segments.iter().all(|seg| {
            let (cur, end) = seg.current_and_end();
            cur >= end
        })
    }

    pub fn active_worker_count(&self) -> usize {
        let inner = self.inner.lock().expect("coord poisoned");
        inner
            .statuses
            .iter()
            .filter(|s| **s == SegmentStatus::Active)
            .count()
    }

    pub fn downloaded_bytes(&self) -> u64 {
        let inner = self.inner.lock().expect("coord poisoned");
        inner
            .segments
            .iter()
            .map(|seg| {
                let (cur, _end) = seg.current_and_end();
                cur.saturating_sub(seg.start)
            })
            .sum()
    }

    pub fn snapshot(&self, paused: bool) -> Vec<SegmentSnapshot> {
        let inner = self.inner.lock().expect("coord poisoned");
        let mut out: Vec<SegmentSnapshot> = inner
            .segments
            .iter()
            .enumerate()
            .map(|(i, seg)| {
                let (cur, end) = seg.current_and_end();
                let mut status = inner.statuses[i];
                if paused && matches!(status, SegmentStatus::Active | SegmentStatus::Pending) {
                    status = SegmentStatus::Paused;
                }
                SegmentSnapshot {
                    id: seg.id,
                    start: seg.start,
                    current: cur,
                    end,
                    status,
                }
            })
            .collect();
        out.sort_by_key(|s| s.start);
        out
    }

    pub fn export_persisted(&self) -> Vec<PersistedSegment> {
        let inner = self.inner.lock().expect("coord poisoned");
        let mut out: Vec<PersistedSegment> = inner
            .segments
            .iter()
            .map(|seg| {
                let (cur, end) = seg.current_and_end();
                PersistedSegment {
                    id: seg.id,
                    start: seg.start,
                    current: cur,
                    end,
                }
            })
            .collect();
        out.sort_by_key(|s| s.start);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_steals_without_overlap() {
        let coord = SegmentCoordinator::new_with_thresholds(4 * 1024 * 1024, 2, 256 * 1024, 256 * 1024);
        let s0 = coord.claim_work().unwrap();
        let s1 = coord.claim_work().unwrap();

        // Worker 0 finishes its entire range
        let (c0, e0) = s0.current_and_end();
        assert_eq!(s0.reserve_chunk((e0 - c0) as usize), Some((c0, (e0 - c0) as usize)));
        coord.mark_completed(s0.id);

        // Worker 0 steals half of Worker 1's remaining range
        let stolen = coord.claim_work().expect("should steal half of s1");
        assert_eq!(coord.steals_count(), 1);

        let (_, s1_new_end) = s1.current_and_end();
        let (st_start, st_end) = stolen.current_and_end();
        assert_eq!(s1_new_end, st_start);
        assert_eq!(st_end, 4 * 1024 * 1024);
    }
}
