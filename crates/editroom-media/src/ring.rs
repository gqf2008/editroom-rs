//! Lock-free SPSC ring buffer between the audio render thread and the cpal
//! output callback.
//!
//! Single producer (render thread) and single consumer (real-time callback);
//! positions are frame indices advanced with acquire/release ordering, so
//! the callback never takes a lock and never allocates. The sample storage
//! is allocated once at construction.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) struct RingBuffer {
    /// Interleaved samples, `capacity_frames * channels` long.
    samples: UnsafeCell<Box<[f32]>>,
    capacity_frames: usize,
    channels: usize,
    /// Total frames ever written / read (monotonic, wrap-free: an index
    /// difference is the element count, the storage index is `% capacity`).
    write_pos: AtomicUsize,
    read_pos: AtomicUsize,
}

// SAFETY: one producer and one consumer, enforced by construction (the
// render thread holds the writer role, the cpal callback the reader role).
// The producer writes samples *before* publishing them via
// `write_pos.store(.., Release)`; the consumer reads them after
// `write_pos.load(.., Acquire)` and publishes consumption via
// `read_pos.store(.., Release)`, which the producer reads with Acquire.
// There is no other shared mutable state.
unsafe impl Sync for RingBuffer {}
unsafe impl Send for RingBuffer {}

impl RingBuffer {
    pub(crate) fn new(capacity_frames: usize, channels: usize) -> RingBuffer {
        RingBuffer {
            samples: UnsafeCell::new(vec![0.0; capacity_frames * channels].into_boxed_slice()),
            capacity_frames,
            channels,
            write_pos: AtomicUsize::new(0),
            read_pos: AtomicUsize::new(0),
        }
    }

    pub(crate) fn capacity_frames(&self) -> usize {
        self.capacity_frames
    }

    /// Frames in the buffer, ready to be read.
    pub(crate) fn available(&self) -> usize {
        self.write_pos.load(Ordering::Acquire) - self.read_pos.load(Ordering::Relaxed)
    }

    /// Free frames the producer may still write.
    pub(crate) fn space(&self) -> usize {
        self.capacity_frames
            - (self.write_pos.load(Ordering::Relaxed) - self.read_pos.load(Ordering::Acquire))
    }

    /// Writes as many frames of `samples` (interleaved) as fit, returning
    /// the frame count written; the caller retries with the remainder when
    /// it needs to push more. Producer only.
    pub(crate) fn write(&self, samples: &[f32]) -> usize {
        let space = self.space();
        let want = samples.len() / self.channels;
        let frames = want.min(space);
        if frames == 0 {
            return 0;
        }
        let start = self.write_pos.load(Ordering::Relaxed);
        self.write_at(start, frames, samples);
        self.write_pos.store(start + frames, Ordering::Release);
        frames
    }

    /// Reads as many frames as available into `out` (interleaved),
    /// returning the frame count read. Consumer only.
    pub(crate) fn read(&self, out: &mut [f32]) -> usize {
        let available = self.available();
        let want = out.len() / self.channels;
        let frames = want.min(available);
        if frames == 0 {
            return 0;
        }
        let start = self.read_pos.load(Ordering::Relaxed);
        let buf = self.samples_mut();
        let channels = self.channels;
        for i in 0..frames * channels {
            out[i] = buf[(start * channels + i) % buf.len()];
        }
        self.read_pos.store(start + frames, Ordering::Release);
        frames
    }

    /// Drops everything in the buffer. Producer only (called between
    /// generations, while the consumer holds `running == false` or accepts
    /// the transient gap).
    pub(crate) fn clear(&self) {
        self.read_pos
            .store(self.write_pos.load(Ordering::Acquire), Ordering::Release);
    }

    fn write_at(&self, start: usize, frames: usize, samples: &[f32]) {
        let buf = self.samples_mut();
        let channels = self.channels;
        for i in 0..frames * channels {
            buf[(start * channels + i) % buf.len()] = samples[i];
        }
    }

    // SAFETY: exclusive access is guaranteed by the SPSC protocol described
    // on the struct: producer and consumer touch disjoint index ranges and
    // never call the opposite role's method.
    #[allow(clippy::mut_from_ref)]
    fn samples_mut(&self) -> &mut [f32] {
        unsafe { (*self.samples.get()).as_mut() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    /// Write/read round trip preserves values in order across the wrap.
    #[test]
    fn write_and_read_wrap_correctly() {
        let ring = RingBuffer::new(8, 2);
        // Six frames in, four read out: two remain, four slots are free.
        let block: Vec<f32> = (0..6 * 2).map(|i| i as f32).collect();
        assert_eq!(ring.write(&block), 6);
        let mut out = vec![0.0_f32; 4 * 2];
        assert_eq!(ring.read(&mut out), 4);
        assert_eq!(&out[..8], &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
        // Six more frames fit exactly into the free space, wrapping the
        // ring; reading everything returns the remaining originals first,
        // then the new samples in order.
        let more: Vec<f32> = (0..6 * 2).map(|i| 100.0 + i as f32).collect();
        assert_eq!(ring.write(&more), 6);
        let mut out2 = vec![0.0_f32; 8 * 2];
        assert_eq!(ring.read(&mut out2), 8);
        let mut expect: Vec<f32> = (8..12).map(|i| i as f32).collect();
        expect.extend((0..12).map(|i| 100.0 + i as f32));
        assert_eq!(out2, expect);
    }

    /// A reader on another thread sees exactly what a writer pushed, in
    /// order, without loss (the property the audio path depends on).
    #[test]
    fn spsc_threads_transfer_in_order() {
        let ring = Arc::new(RingBuffer::new(1024, 2));
        let writer = {
            let ring = Arc::clone(&ring);
            thread::spawn(move || {
                let mut value = 0.0_f32;
                for _ in 0..5_000 {
                    let block: Vec<f32> = (0..128 * 2)
                        .map(|_| {
                            let v = value;
                            value += 1.0;
                            v
                        })
                        .collect();
                    while ring.write(&block) < 128 {
                        thread::yield_now();
                    }
                }
            })
        };
        let mut out = vec![0.0_f32; 128 * 2];
        let mut expected = 0.0_f32;
        for _ in 0..5_000 {
            while ring.read(&mut out) < 128 {
                thread::yield_now();
            }
            for &v in &out {
                assert_eq!(v, expected, "sample out of order at {expected}");
                expected += 1.0;
            }
        }
        writer.join().unwrap();
    }

    /// `clear` from the producer drops everything pending.
    #[test]
    fn clear_drops_pending_samples() {
        let ring = RingBuffer::new(16, 1);
        assert_eq!(ring.write(&[1.0, 2.0, 3.0, 4.0]), 4);
        ring.clear();
        assert_eq!(ring.available(), 0);
        assert_eq!(ring.space(), 16);
    }
}
