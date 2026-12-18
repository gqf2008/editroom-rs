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
//! `frame_at` semantics — but only for times inside the buffered window (one
//! frame period of tolerance at either end). Times outside it return `None`
//! so the provider can decode that frame exactly (transition lead-in/out
//! beyond the window must not show a clamped boundary frame).
//!
//! A budget of zero ([`ReverseBufferConfig::disabled`]) turns the buffer off
//! entirely: the provider opens no store and spills nothing (used by the
//! per-frame preview paths, which must not decode a whole reversed clip on
//! every frame).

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
    /// Largest number of decoded frame bytes kept in memory. `0` disables
    /// the prefetch buffer: no store is built and nothing is spilled; the
    /// provider uses direct per-frame decoding (the pre-buffer behaviour).
    pub max_memory_bytes: usize,
    /// Directory for spilled frames (temporary files removed on drop). It
    /// must be on an external volume (not the system root's filesystem);
    /// `build` refuses an internal directory. `None` means memory only:
    /// exceeding the budget falls back to direct per-frame backward decoding
    /// with a recorded note.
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

    /// No prefetch buffer: the provider decodes reversed frames directly
    /// (per-frame backward seek) and never builds a store or writes a spill
    /// file. For per-frame preview paths and one-off callers.
    pub fn disabled() -> ReverseBufferConfig {
        ReverseBufferConfig {
            max_memory_bytes: 0,
            spill_dir: None,
        }
    }

    /// Whether the prefetch buffer is turned off (zero memory budget).
    pub fn is_disabled(&self) -> bool {
        self.max_memory_bytes == 0
    }
}

#[cfg(test)]
thread_local! {
    /// Unit tests that exercise the spill mechanics on a machine without an
    /// external volume may allow the scratch directory they inject; only
    /// this thread sees the override and production never sets it.
    static ALLOW_INTERNAL_SPILL_FOR_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with the test-only "trust the injected spill directory" override
/// set on this thread (unit tests only).
#[cfg(test)]
fn with_test_spill_override<R>(f: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ALLOW_INTERNAL_SPILL_FOR_TEST.with(|flag| flag.set(false));
        }
    }
    ALLOW_INTERNAL_SPILL_FOR_TEST.with(|flag| flag.set(true));
    let _reset = Reset;
    f()
}

/// Whether `path` lies on a different filesystem than the system root.
/// On Unix this compares device ids; elsewhere it returns `true` (so an
/// explicitly supplied directory is trusted).
fn is_external(path: &Path) -> bool {
    #[cfg(test)]
    if ALLOW_INTERNAL_SPILL_FOR_TEST.with(|flag| flag.get()) {
        return true;
    }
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

/// Whether `path` (or its nearest existing ancestor) is on an external
/// volume, so a spill directory that does not exist yet can be validated
/// before it is created.
fn is_external_target(path: &Path) -> bool {
    let mut probe = path;
    loop {
        if probe.exists() {
            return is_external(probe);
        }
        match probe.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => probe = parent,
            _ => return false,
        }
    }
}

/// RAII cleanup for a spill file being written in `build`: if construction
/// fails part-way (a write error, a decode error), the half-written temp file
/// is removed when the guard drops; on success `disarm` hands the file and
/// path to the [`ReverseStore`], whose own `Drop` removes it.
struct SpillGuard {
    file: Option<File>,
    path: Option<PathBuf>,
}

impl SpillGuard {
    fn create(dir: &Path, note: &str) -> Result<SpillGuard, RenderError> {
        if !is_external_target(dir) {
            return Err(RenderError::Decode(format!(
                "reverse buffer spill dir {} is not on an external volume ({note}); refusing to spill to the internal disk",
                dir.display()
            )));
        }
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
        Ok(SpillGuard {
            file: Some(file),
            path: Some(spill),
        })
    }

    fn file_mut(&mut self) -> &mut File {
        self.file.as_mut().expect("spill guard has its file")
    }

    fn disarm(mut self) -> (File, PathBuf) {
        (
            self.file.take().expect("spill guard has its file"),
            self.path.take().expect("spill guard has its path"),
        )
    }
}

impl Drop for SpillGuard {
    fn drop(&mut self) {
        self.file.take();
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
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
    /// One frame period of tolerance at either end of the buffered pts
    /// range (estimated from the decoded frame spacing).
    frame_tolerance: f64,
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
        let mut spill: Option<SpillGuard> = None;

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
            // A frame starting past the window cannot cover it; stop (keep at
            // most one frame for a zero-length window so a freeze lookup has
            // something to return, and never drain the rest of the file).
            if pts > window.1 + 1e-6 && !entries.is_empty() {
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
                if spill.is_none() {
                    let Some(dir) = &config.spill_dir else {
                        return Err(RenderError::Decode(format!(
                            "reverse buffer for {} exceeds its {} byte memory budget after {} frames and no spill directory is configured",
                            path.display(),
                            config.max_memory_bytes,
                            entries.len()
                        )));
                    };
                    spill = Some(SpillGuard::create(
                        dir,
                        &format!("{} byte memory budget exceeded", config.max_memory_bytes),
                    )?);
                }
                let guard = spill.as_mut().expect("spill guard created above");
                let offset = spilled_bytes;
                guard
                    .file_mut()
                    .write_all(&frame.data)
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
        if let Some(guard) = spill.as_mut() {
            let _ = guard.file_mut().flush();
        }
        // One frame period of tolerance: the average pts step of the decoded
        // frames (at least 1 ms; 0.5 s for a single frame).
        let frame_tolerance = if entries.len() >= 2 {
            let span = entries[entries.len() - 1].pts - entries[0].pts;
            (span / (entries.len() - 1) as f64).max(1e-3)
        } else {
            0.5
        };
        let (spill_file, spill_path) = match spill {
            Some(guard) => {
                let (file, path) = guard.disarm();
                (Some(file), Some(path))
            }
            None => (None, None),
        };
        Ok(ReverseStore {
            entries,
            window,
            frame_tolerance,
            memory_bytes,
            spilled_frames,
            spilled_bytes,
            spill_file,
            spill_path,
        })
    }

    /// The frame showing at source time `t` (the last frame with pts at or
    /// before `t`, like the forward decoder's `frame_at`), or `None` when `t`
    /// is outside the buffered pts range by more than one frame period (the
    /// caller falls back to direct decode for that frame).
    pub fn frame_at(&mut self, t: f64) -> Option<Frame> {
        let first = self.entries.first()?.pts;
        let last = self.entries.last()?.pts;
        let tolerance = self.frame_tolerance.max(1e-6);
        if t < first - tolerance - 1e-6 || t > last + tolerance + 1e-6 {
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

    /// Scratch directory for the spill mechanics test. It runs inside
    /// `with_test_spill_override` so the injected directory is trusted; the
    /// production refusal of an internal-disk directory is exercised by
    /// `build_refuses_a_spill_dir_on_the_internal_disk`.
    fn spill_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "editroom-reverse-test-{}-{tag}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("test spill dir");
        dir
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
        let late = store.frame_at(1.95).expect("last frame within one period");
        let early = store.frame_at(0.0).expect("first frame");
        // Outside the buffered range by more than one frame period: None so
        // the provider decodes that time exactly instead of clamping.
        assert!(store.frame_at(2.5).is_none(), "past the last frame");
        assert!(store.frame_at(-0.5).is_none(), "before the first frame");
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

        // With a spill dir injected on this thread, overflow frames go
        // there and are removed when the store drops.
        let spill_dir = spill_test_dir("spill");
        let config = ReverseBufferConfig {
            max_memory_bytes: 64 * 64 * 4, // one frame in memory, the rest spilled
            spill_dir: Some(spill_dir.clone()),
        };
        let mut store = with_test_spill_override(|| {
            ReverseStore::build(&clip, (0.0, 2.0), &config).expect("build spilled")
        });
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
        let late = store.frame_at(1.95).expect("late frame from spill");
        let early = store.frame_at(0.0).expect("early frame from memory");
        assert!(late.get(10, 10).r > early.get(10, 10).r + 0.3);
        drop(store);
        assert!(!path.exists(), "spill file removed on drop");
        let _ = std::fs::remove_dir_all(&spill_dir);
        let _ = std::fs::remove_dir_all(&src_dir);
    }

    #[cfg(unix)]
    #[test]
    fn build_refuses_a_spill_dir_on_the_internal_disk() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-reverse-src3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("step.mp4");
        make_step_clip(&ffmpeg, &clip);
        let internal = dir.join("spill");
        if !is_external_target(&internal) {
            let config = ReverseBufferConfig {
                max_memory_bytes: 1, // force the spill path on the first frame
                spill_dir: Some(internal.clone()),
            };
            let err = ReverseStore::build(&clip, (0.0, 0.1), &config)
                .err()
                .expect("internal spill dir must be refused");
            assert!(
                err.to_string().contains("not on an external volume"),
                "{err}"
            );
            assert!(
                !internal.exists(),
                "refused build must not create the internal spill dir"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zero_length_window_decodes_one_frame_not_the_whole_file() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-reverse-src4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("step.mp4");
        make_step_clip(&ffmpeg, &clip);
        let config = ReverseBufferConfig {
            max_memory_bytes: 64 * 1024 * 1024,
            spill_dir: None,
        };
        let store = ReverseStore::build(&clip, (0.0, 0.0), &config).expect("zero window");
        assert!(
            store.frame_count() <= 2,
            "zero-length window must stop at its first frame, decoded {}",
            store.frame_count()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spill_guard_removes_a_half_written_file_when_dropped_early() {
        let dir = spill_test_dir("guard");
        let guard = with_test_spill_override(|| SpillGuard::create(&dir, "test").expect("guard"));
        let path = guard.path.clone().expect("guard path");
        assert!(path.is_file());
        drop(guard);
        assert!(!path.exists(), "guard removes the file on early drop");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
