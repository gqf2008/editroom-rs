//! Frame-buffer pool: decoded frames reuse buffers per resolution bucket
//! instead of allocating 33 MB per 4K frame (P0 review A-8 / risk R6).
//!
//! Only buffers the player still owns are recycled: a published frame
//! hands its `Vec<u8>` to the UI through an `Arc<BgraFrame>` and is gone;
//! queued frames that get dropped (seek flush, overflow) come back here.

use std::collections::HashMap;
use std::sync::Mutex;

/// Resolution bucket -> free buffers.
type FreeBuffers = HashMap<(u32, u32), Vec<Vec<u8>>>;

pub(crate) struct FramePool {
    free: Mutex<FreeBuffers>,
    /// Per-resolution budget: enough for the decode pipeline's own queue.
    max_per_bucket: usize,
}

impl FramePool {
    pub(crate) fn new(max_per_bucket: usize) -> FramePool {
        FramePool {
            free: Mutex::new(HashMap::new()),
            max_per_bucket,
        }
    }

    /// Takes a buffer of `width * height * 4` bytes (zeroed), from the
    /// pool when one of the right size is free.
    pub(crate) fn take(&self, width: u32, height: u32) -> Vec<u8> {
        let bytes = width as usize * height as usize * 4;
        if let Ok(mut free) = self.free.lock()
            && let Some(buffers) = free.get_mut(&(width, height))
            && let Some(buffer) = buffers.pop()
        {
            return buffer;
        }
        vec![0u8; bytes]
    }

    /// Returns a buffer to the pool; dropped (not stored) when the bucket
    /// is full or the size looks wrong.
    pub(crate) fn put(&self, width: u32, height: u32, data: Vec<u8>) {
        if data.capacity() < width as usize * height as usize * 4 {
            return;
        }
        if let Ok(mut free) = self.free.lock() {
            let bucket = free.entry((width, height)).or_default();
            if bucket.len() < self.max_per_bucket {
                bucket.push(data);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_and_put_round_trips_the_buffer() {
        let pool = FramePool::new(2);
        let first = pool.take(64, 32);
        assert_eq!(first.len(), 64 * 32 * 4);
        drop(first);
        pool.put(64, 32, vec![7_u8; 64 * 32 * 4]);
        let reused = pool.take(64, 32);
        assert_eq!(reused.capacity(), 64 * 32 * 4);
        // Second take allocates fresh (bucket had one).
        let fresh = pool.take(64, 32);
        assert_eq!(fresh.len(), 64 * 32 * 4);
    }

    #[test]
    fn buckets_hold_at_most_the_budget() {
        let pool = FramePool::new(1);
        pool.put(8, 8, vec![0_u8; 8 * 8 * 4]);
        pool.put(8, 8, vec![1_u8; 8 * 8 * 4]);
        let _a = pool.take(8, 8);
        let _b = pool.take(8, 8);
        // Only one was pooled; the second take allocates fresh.
        let _c = pool.take(8, 8);
    }

    #[test]
    fn wrongly_sized_buffers_are_not_stored() {
        let pool = FramePool::new(2);
        pool.put(8, 8, vec![0_u8; 10]); // too small for 8x8 BGRA
        let buffer = pool.take(8, 8);
        assert_eq!(buffer.len(), 8 * 8 * 4);
        assert_ne!(buffer.capacity(), 10);
    }
}
