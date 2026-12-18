//! Bounded prefetch buffer for reversed clips (the original `Reverser`'s
//! `ReverseFrames` idea, adapted to the CPU provider): instead of seeking
//! backwards once per frame (each backward seek re-decodes from the previous
//! keyframe), the frames needed by a reversed layer are decoded once,
//! forwards and sequentially, into a buffer.
//!
//! The buffer is bounded by [`ReverseBufferConfig::max_memory_bytes`]. When
//! the decoded frames exceed that budget:
//! - with a spill directory (on a different volume from the system disk; see
//!   [`find_external_spill_dir`]) the overflow frames are written to a
//!   temporary file there (removed when the buffer drops — never the internal
//!   disk, never `std::env::temp_dir`), and read back with random access;
//! - without one, the buffer gives up and reports why: the provider logs the
//!   reason to stderr and records it in its notes, then falls back to the
//!   previous per-frame backward `frame_at` decoding (still correct, slower).
//!
//! Memory accounting counts the BGRA frame bytes only (not the index or the
//! cloned frame handed to the compositor). The index is sorted by
//! presentation time; a lookup returns the last frame whose pts is at or
//! before the requested source time, matching the forward decoder's
//! `frame_at` semantics.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use editroom_media::{VideoBackend, VideoDecoder};

use crate::error::RenderError;
use crate::frame::Frame;

/// Default memory budget for one reversed clip's prefetch buffer: 128 MiB
/// (about 16 uncompressed 1080p BGRA frames).
pub const DEFAULT_REVERSE_MEMORY_BYTES: usize = 128 * 1024 * 1024;

/// Upper bound on frames decoded into one buffer (500,000 frames ≈ 4.6 h at
/// 30 fps): a guard so a corrupt or absurd stream cannot run forever.
pub const MAX_REVERSE_FRAMES: usize = 500_000;

static SPILL_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Limits and spill destination for reversed-clip prefetch buffers.
#[derive(Clone, Debug, PartialEq)]
pub struct ReverseBufferConfig {
    /// Largest number of decoded frame bytes kept in memory.
    pub max_memory_bytes: usize,
    /// Directory for spilled frames (temporary files removed on drop).
    /// `None` means memory only: exceeding the budget falls back to direct
    /// per-frame backward decoding with a recorded note.
    pub spill_dir: Option<PathBuf>,
}

impl Default for ReverseBufferConfig {
    fn default() -> Self {
        ReverseBufferConfig {
            max_memory_bytes: DEFAULT_REVERSE_MEMORY_BYTES,
            spill_dir: None,
        }
    }
}

impl ReverseBufferConfig {
    /// A config that spills to the first external volume's temp directory
    /// found by [`find_external_spill_dir`], when the machine has one.
    pub fn with_external_spill_dir(max_memory_bytes: usize) -> ReverseBufferConfig {
        ReverseBufferConfig {
            max_memory_bytes,
            spill_dir: find_external_spill_dir(None),
        }
    }
}

/// Whether `path` lies on a different filesystem than the system root.
/// On Unix this compares device ids; elsewhere it returns `true` (so an
/// explicitly supplied directory is trusted).
fn is_external(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(root) = std::fs::metadata("/") else {
            return false;
        };
        let Ok(target) = std::fs::metadata(path) else {
            return false;
        };
        target.dev() != root.dev()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        true
    }
}

/// Picks a writable temporary directory on an external (non-root) volume for
/// reverse-buffer spill files. `preferred` is tried first when it is on an
/// external volume; otherwise the conventional macOS external-volume temp
/// locations (`/Volumes/<name>/tmp`) are scanned. Returns `None` when no
/// external directory exists — callers must then stay memory-only rather
/// than spilling to the internal disk.
pub fn find_external_spill_dir(preferred: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = preferred {
        candidates.push(path.to_path_buf());
    }
    if let Ok(entries) = std::fs::read_dir("/Volumes") {
        let mut volumes: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path().join("tmp"))
            .filter(|p| p.is_dir())
            .collect();
        volumes.sort();
        candidates.extend(volumes);
    }
    candidates.into_iter().find(|dir| {
        dir.is_dir()
            && is_external(dir)
            && std::fs::metadata(dir)
                .map(|m| !m.permissions().readonly())
                .unwrap_or(false)
    })
}

enum Location {
    Memory(Frame),
    /// Offset in the spill file of `width * height * 4` BGRA bytes.
    Disk {
        offset: u64,
        width: u32,
        height: u32,
    },
}

struct Entry {
    pts: f64,
    location: Location,
}

/// A pre-decoded reversed-clip buffer: frames decoded once in forward order,
/// held in memory up to a budget and spilled to an external temp file past
/// it.
pub struct ReverseStore {
    entries: Vec<Entry>,
    window: (f64, f64),
    memory_bytes: usize,
    spilled_frames: usize,
    spilled_bytes: u64,
    spill_file: Option<File>,
    spill_path: Option<PathBuf>,
}

impl Drop for ReverseStore {
    fn drop(&mut self) {
        self.spill_file.take();
        if let Some(path) = self.spill_path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl ReverseStore {
    /// Decodes `path`'s frames covering `window` (source seconds, inclusive
    /// of the first frame at or after the seek keyframe up to the first
    /// frame past `window.1`) into a buffer.
    ///
    /// Returns an error (with the reason) when the stream cannot be opened
    /// or decoded, or when the frames exceed `config.max_memory_bytes` and no
    /// spill directory is configured / writable: the caller then falls back
    /// to per-frame decoding.
    pub fn build(
        path: &Path,
        window: (f64, f64),
        config: &ReverseBufferConfig,
    ) -> Result<ReverseStore, RenderError> {
        if window.1 < window.0 {
            return Err(RenderError::Decode(format!(
                "reverse buffer window {}..{} is inverted",
                window.0, window.1
            )));
        }
        let mut decoder = VideoDecoder::open(path, VideoBackend::Software).map_err(|e| {
            RenderError::Decode(format!("reverse buffer opening {}: {e}", path.display()))
        })?;
        let start = Duration::try_from_secs_f64(window.0.max(0.0)).unwrap_or(Duration::ZERO);
        decoder.seek(start).map_err(|e| {
            RenderError::Decode(format!(
                "reverse buffer seeking {} to {:.3}s: {e}",
                path.display(),
                window.0
            ))
        })?;

        let mut entries: Vec<Entry> = Vec::new();
        let mut memory_bytes = 0usize;
        let mut spilled_frames = 0usize;
        let mut spilled_bytes = 0u64;
        let mut spill_file: Option<File> = None;
        let mut spill_path: Option<PathBuf> = None;

        loop {
            if entries.len() >= MAX_REVERSE_FRAMES {
                break;
            }
            let Some(bgra) = decoder.next_frame().map_err(|e| {
                RenderError::Decode(format!("reverse buffer decoding {}: {e}", path.display()))
            })?
            else {
                break;
            };
            let pts = bgra.pts.as_secs_f64();
            if !pts.is_finite() {
                continue;
            }
            // A frame starting past the window cannot cover it; stop.
            if pts > window.1 + 1e-6 && window.1 > 0.0 {
                // Keep it only if it is the first frame at/after a single-frame
                // window (lookup would need it) — simpler: stop, the previous
                // frames cover everything up to window.1.
                let _ = pts;
                break;
            }
            let Some(frame) = Frame::from_bgra(bgra.width, bgra.height, bgra.data) else {
                return Err(RenderError::Decode(format!(
                    "reverse buffer: {} decoded a {}+x{} frame above the frame limits",
                    path.display(),
                    bgra.width,
                    bgra.height
                )));
            };
            let frame_bytes = frame.data.len();
            if memory_bytes + frame_bytes <= config.max_memory_bytes {
                memory_bytes += frame_bytes;
                entries.push(Entry {
                    pts,
                    location: Location::Memory(frame),
                });
            } else {
                // Over the memory budget: spill this frame to the external
                // temp file, or give up (never spill to the internal disk).
                if spill_file.is_none() {
                    let Some(dir) = &config.spill_dir else {
                        return Err(RenderError::Decode(format!(
                            "reverse buffer for {} exceeds its {} byte memory budget after {} frames and no spill directory is configured",
                            path.display(),
                            config.max_memory_bytes,
                            entries.len()
                        )));
                    };
                    std::fs::create_dir_all(dir).map_err(|e| {
                        RenderError::Decode(format!(
                            "reverse buffer spill directory {}: {e}",
                            dir.display()
                        ))
                    })?;
                    let counter = SPILL_COUNTER.fetch_add(1, Ordering::SeqCst);
                    let spill = dir.join(format!(
                        ".editroom-reverse-{}-{counter}.bgra",
                        std::process::id()
                    ));
                    let file = OpenOptions::new()
                        .create_new(true)
                        .read(true)
                        .write(true)
                        .open(&spill)
                        .map_err(|e| {
                            RenderError::Decode(format!(
                                "reverse buffer creating spill file {}: {e}",
                                spill.display()
                            ))
                        })?;
                    spill_file = Some(file);
                    spill_path = Some(spill);
                }
                let file = spill_file.as_mut().expect("spill file created above");
                let offset = spilled_bytes;
                file.write_all(&frame.data)
                    .map_err(|e| RenderError::Decode(format!("reverse buffer spill write: {e}")))?;
                spilled_bytes += frame_bytes as u64;
                spilled_frames += 1;
                entries.push(Entry {
                    pts,
                    location: Location::Disk {
                        offset,
                        width: frame.width,
                        height: frame.height,
                    },
                });
            }
        }
        if let Some(file) = spill_file.as_mut() {
            let _ = file.flush();
        }
        Ok(ReverseStore {
            entries,
            window,
            memory_bytes,
            spilled_frames,
            spilled_bytes,
            spill_file,
            spill_path,
        })
    }

    /// The frame showing at source time `t` (the last frame with pts at or
    /// before `t`, like the forward decoder's `frame_at`), or `None` when the
    /// buffer has no frame in range (the caller falls back to direct decode).
    pub fn frame_at(&mut self, t: f64) -> Option<Frame> {
        if self.entries.is_empty() {
            return None;
        }
        let index = self.entries.partition_point(|entry| entry.pts <= t + 1e-6);
        let entry = if index == 0 {
            &self.entries[0]
        } else {
            &self.entries[index - 1]
        };
        match &entry.location {
            Location::Memory(frame) => Some(frame.clone()),
            Location::Disk {
                offset,
                width,
                height,
            } => {
                let len = crate::frame::checked_bgra_len(*width, *height)?;
                let file = self.spill_file.as_mut()?;
                file.seek(SeekFrom::Start(*offset)).ok()?;
                let mut data = vec![0u8; len];
                file.read_exact(&mut data).ok()?;
                Frame::from_bgra(*width, *height, data)
            }
        }
    }

    /// The source-time window this buffer was decoded for.
    pub fn window(&self) -> (f64, f64) {
        self.window
    }

    pub fn frame_count(&self) -> usize {
        self.entries.len()
    }

    pub fn memory_bytes(&self) -> usize {
        self.memory_bytes
    }

    pub fn spilled_frames(&self) -> usize {
        self.spilled_frames
    }

    pub fn spilled_bytes(&self) -> u64 {
        self.spilled_bytes
    }

    pub fn spill_path(&self) -> Option<&Path> {
        self.spill_path.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn require_ffmpeg() -> PathBuf {
        editroom_export::locate_ffmpeg().expect("ffmpeg required for reverse buffer tests")
    }

    fn external_test_dir(tag: &str) -> Option<PathBuf> {
        // Tests may only spill onto the external volume (never the internal
        // disk); skip the spill assertion when the machine has none.
        let base = find_external_spill_dir(None)?;
        let dir = base.join(format!(
            "editroom-reverse-test-{}-{tag}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).ok()?;
        Some(dir)
    }

    /// A 64x64 clip whose frames are filled with grey step `index * 16`, so
    /// a lookup's pixels identify which frame came back.
    fn make_step_clip(ffmpeg: &Path, path: &Path) {
        let status = Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x64:r=10:d=2.0,geq=lum='min(235,N*12)':cb=128:cr=128",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(path)
            .status()
            .expect("run ffmpeg");
        assert!(status.success(), "fixture encode failed");
    }

    #[test]
    fn reverse_buffer_decodes_frames_in_forward_order_for_backward_lookup() {
        let ffmpeg = require_ffmpeg();
        let dir = std::env::temp_dir().join(format!("editroom-reverse-src-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("step.mp4");
        make_step_clip(&ffmpeg, &clip);
        let config = ReverseBufferConfig {
            max_memory_bytes: 64 * 1024 * 1024,
            spill_dir: None,
        };
        let mut store = ReverseStore::build(&clip, (0.0, 2.0), &config).expect("build store");
        assert!(
            store.frame_count() >= 15,
            "frames decoded: {}",
            store.frame_count()
        );
        assert_eq!(store.spilled_frames(), 0);
        assert!(store.memory_bytes() <= config.max_memory_bytes);
        let late = store.frame_at(2.5).expect("last frame at/past end");
        let early = store.frame_at(0.0).expect("first frame");
        assert!(
            late.get(10, 10).r > early.get(10, 10).r + 0.3,
            "later source time shows a brighter frame: {:?} vs {:?}",
            late.get(10, 10),
            early.get(10, 10)
        );
        // Monotonic lookup: asking for an earlier source time returns a frame
        // no brighter than a later one.
        let mid = store.frame_at(1.0).expect("mid frame");
        assert!(mid.get(10, 10).r >= early.get(10, 10).r);
        assert!(mid.get(10, 10).r <= late.get(10, 10).r);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn over_budget_without_spill_dir_reports_and_with_spill_dir_uses_only_that_dir() {
        let ffmpeg = require_ffmpeg();
        let src_dir =
            std::env::temp_dir().join(format!("editroom-reverse-src2-{}", std::process::id()));
        std::fs::create_dir_all(&src_dir).expect("tmp dir");
        let clip = src_dir.join("step.mp4");
        make_step_clip(&ffmpeg, &clip);

        // Tiny budget, no spill dir: build fails with a memory-budget reason.
        let tiny = ReverseBufferConfig {
            max_memory_bytes: 64 * 64 * 4, // exactly one frame
            spill_dir: None,
        };
        let err = ReverseStore::build(&clip, (0.0, 2.0), &tiny)
            .err()
            .expect("must report over-budget without spill dir");
        assert!(
            err.to_string().contains("exceeds its")
                && err.to_string().contains("no spill directory"),
            "{err}"
        );

        // With an external spill dir, overflow frames go there and are
        // removed when the store drops.
        let Some(spill_dir) = external_test_dir("spill") else {
            eprintln!("skipping spill assertion: no external volume temp dir");
            let _ = std::fs::remove_dir_all(&src_dir);
            return;
        };
        let config = ReverseBufferConfig {
            max_memory_bytes: 64 * 64 * 4, // one frame in memory, the rest spilled
            spill_dir: Some(spill_dir.clone()),
        };
        let mut store = ReverseStore::build(&clip, (0.0, 2.0), &config).expect("build spilled");
        assert_eq!(store.memory_bytes(), 64 * 64 * 4);
        assert!(
            store.spilled_frames() >= 15,
            "spilled {}",
            store.spilled_frames()
        );
        assert!(store.spilled_bytes() >= 15 * 64 * 64);
        let path = store.spill_path().expect("spill path").to_path_buf();
        assert!(path.starts_with(&spill_dir));
        assert!(path.is_file());
        let late = store.frame_at(2.5).expect("late frame from spill");
        let early = store.frame_at(0.0).expect("early frame from memory");
        assert!(late.get(10, 10).r > early.get(10, 10).r + 0.3);
        drop(store);
        assert!(!path.exists(), "spill file removed on drop");
        let _ = std::fs::remove_dir_all(&spill_dir);
        let _ = std::fs::remove_dir_all(&src_dir);
    }
}
