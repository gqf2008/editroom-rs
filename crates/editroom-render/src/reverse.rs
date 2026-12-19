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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use editroom_media::{VideoBackend, VideoDecoder};

use crate::error::RenderError;
use crate::frame::Frame;

/// Default memory budget for one reversed clip's prefetch buffer: 128 MiB
/// (about 16 uncompressed 1080p BGRA frames).
pub const DEFAULT_REVERSE_MEMORY_BYTES: usize = 128 * 1024 * 1024;

/// Memory budget for the preview playback path's reversed-clip prefetch
/// buffer. Preview never spills to an external disk (a scrub/playback preview
/// must not write whole clips to disk): clips that fit the budget are decoded
/// once into memory and reused across frames of one document revision; a
/// longer clip exceeds it, the provider records a note and falls back to the
/// old per-frame backward seek.
pub const PREVIEW_REVERSE_MEMORY_BYTES: usize = 128 * 1024 * 1024;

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
    /// file. For one-off callers.
    pub fn disabled() -> ReverseBufferConfig {
        ReverseBufferConfig {
            max_memory_bytes: 0,
            spill_dir: None,
        }
    }

    /// The preview playback path's config: prefetch into memory up to
    /// [`PREVIEW_REVERSE_MEMORY_BYTES`], never spill to disk. Over-budget
    /// clips fall back to per-frame backward decoding with a recorded note.
    pub fn preview() -> ReverseBufferConfig {
        ReverseBufferConfig {
            max_memory_bytes: PREVIEW_REVERSE_MEMORY_BYTES,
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
/// On Unix this compares device ids; on Windows it compares the drive letter
/// with the system drive (`SystemDrive`, `C:` by default); elsewhere it
/// returns `true` (so an explicitly supplied directory is trusted).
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
    #[cfg(windows)]
    {
        let Some(drive) = windows_drive_letter(path) else {
            return false;
        };
        drive != windows_system_drive()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        true
    }
}

/// The drive letter of a Windows path like `D:\tmp` (uppercased). Compiles
/// on every platform so the drive-selection logic can be unit tested.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_drive_letter(path: &Path) -> Option<char> {
    let text = path.to_string_lossy();
    let mut chars = text.chars();
    let letter = chars.next()?;
    if letter.is_ascii_alphabetic() && chars.next() == Some(':') {
        Some(letter.to_ascii_uppercase())
    } else {
        None
    }
}

/// The Windows system drive letter (`SystemDrive`, `C:` when unset).
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_system_drive() -> char {
    std::env::var("SystemDrive")
        .ok()
        .and_then(|drive| drive.chars().next())
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('C')
}

/// Candidate spill directories for each non-system Windows drive: always
/// `<drive>:\tmp` (created on demand), never the drive root; the system
/// drive is never a candidate.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_spill_candidates(system: char, exists: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let system = system.to_ascii_uppercase();
    let mut out = Vec::new();
    for letter in (b'A'..=b'Z').map(char::from) {
        if letter == system {
            continue;
        }
        let root = PathBuf::from(format!("{letter}:\\"));
        if !exists(&root) {
            continue;
        }
        // Built as a string so the separator is the Windows backslash on
        // every platform (unit-testable off Windows).
        out.push(PathBuf::from(format!("{letter}:\\tmp")));
    }
    out
}

/// Parses `/proc/mounts` (or `/proc/self/mountinfo`-style fields) into
/// candidate `<mount>/tmp` directories for external/shared media only:
/// mounts under `/media`, `/run/media` or `/mnt` backed by a block device,
/// and shared/VM filesystems (`virtiofs`, `9p`, `nfs`, `nfs4`, `cifs`,
/// `smb3`) mounted outside kernel/system directories. Internal-disk
/// partitions mounted elsewhere (`/home`, `/var`, `/usr`, `/opt`, `/srv`,
/// `/data`, ...) are not spill candidates. Octal escapes (`\040` for a
/// space) are decoded. Pure so it can be tested on any platform.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_mount_candidates(mounts: &str) -> Vec<PathBuf> {
    const PSEUDO_FS: &[&str] = &[
        "proc",
        "sysfs",
        "tmpfs",
        "devtmpfs",
        "devpts",
        "cgroup",
        "cgroup2",
        "pstore",
        "securityfs",
        "debugfs",
        "tracefs",
        "configfs",
        "fusectl",
        "mqueue",
        "hugetlbfs",
        "autofs",
        "binfmt_misc",
        "efivarfs",
        "rpc_pipefs",
        "nfsd",
        "selinuxfs",
        "squashfs",
        "overlay",
        "ramfs",
        "nsfs",
        "bpf",
    ];
    const SHARED_FS: &[&str] = &["virtiofs", "9p", "nfs", "nfs4", "cifs", "smb3"];
    const MEDIA_ROOTS: &[&str] = &["/media", "/run/media", "/mnt"];
    const SYSTEM_DIRS: &[&str] = &[
        "/proc", "/sys", "/dev", "/boot", "/snap", "/var/lib", "/usr", "/etc",
    ];
    let mut out = Vec::new();
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        let (Some(source), Some(mount), Some(fstype)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let mount = decode_mount_escapes(mount);
        let mount_path = PathBuf::from(&mount);
        if !mount_path.is_absolute() || mount_path == Path::new("/") {
            continue;
        }
        if PSEUDO_FS.contains(&fstype) {
            continue;
        }
        if SYSTEM_DIRS
            .iter()
            .any(|prefix| mount == *prefix || mount.starts_with(&format!("{prefix}/")))
        {
            continue;
        }
        let shared = SHARED_FS.contains(&fstype);
        let media_mount = MEDIA_ROOTS
            .iter()
            .any(|prefix| mount == *prefix || mount.starts_with(&format!("{prefix}/")));
        let allowed = if shared {
            true
        } else {
            // A non-shared mount is only external media when it lives under
            // the removable-media roots and comes from a block device; a
            // block device mounted at /home, /var, /data, ... is an internal
            // partition and must not be written.
            media_mount && source.starts_with("/dev/")
        };
        if !allowed {
            continue;
        }
        out.push(mount_path.join("tmp"));
    }
    out.sort();
    out.dedup();
    out
}

/// Decodes the octal escapes `/proc/mounts` uses in mount paths (`\040` is
/// a space, `\011` a tab, `\012` a newline, `\134` a backslash).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn decode_mount_escapes(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..=i + 3]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let value = (bytes[i + 1] - b'0') as u32 * 64
                + (bytes[i + 2] - b'0') as u32 * 8
                + (bytes[i + 3] - b'0') as u32;
            out.push(value as u8);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Lists subdirectories of `dir`, sorted by path for deterministic choice.
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
fn sorted_subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// Per-platform candidate spill directories, in preference order. Every
/// candidate is `<mount>/tmp` (never a volume/drive root); it still has to
/// pass [`pick_spill_candidate`] (external volume, creatable and writable).
fn platform_spill_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(target_os = "macos")]
    {
        for volume in sorted_subdirs(Path::new("/Volumes")) {
            out.push(volume.join("tmp"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        for root in ["/media", "/mnt", "/run/media"] {
            for child in sorted_subdirs(Path::new(root)) {
                out.push(child.join("tmp"));
                if root == "/media" || root == "/run/media" {
                    // `/run/media/<user>/<volume>` and `/media/<user>/<volume>`.
                    for grandchild in sorted_subdirs(&child) {
                        out.push(grandchild.join("tmp"));
                    }
                }
            }
        }
        if let Ok(mounts) = std::fs::read_to_string("/proc/mounts") {
            out.extend(parse_proc_mount_candidates(&mounts));
        }
    }
    #[cfg(windows)]
    {
        out.extend(windows_spill_candidates(windows_system_drive(), |path| {
            path.is_dir()
        }));
    }
    out
}

/// First candidate that is on an external volume, can be created and is
/// actually writable (a create-new probe file write, not just the readonly
/// bit). Candidates are tried in order: an unwritable or read-only volume
/// falls through to the next one instead of failing the whole search.
fn pick_spill_candidate(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    for dir in candidates {
        if !is_external_target(&dir) {
            continue;
        }
        if std::fs::create_dir_all(&dir).is_err() {
            continue;
        }
        let counter = SPILL_COUNTER.fetch_add(1, Ordering::SeqCst);
        let probe = dir.join(format!(
            ".editroom-spill-probe-{}-{counter}",
            std::process::id()
        ));
        match OpenOptions::new().create_new(true).write(true).open(&probe) {
            Ok(file) => {
                drop(file);
                let _ = std::fs::remove_file(&probe);
                return Some(dir);
            }
            Err(_) => continue,
        }
    }
    None
}

/// Records (once per process, on stderr) that no external spill directory
/// exists so the buffer stays memory-only and falls back when over budget.
fn log_no_external_spill_dir_once() {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !LOGGED.swap(true, Ordering::SeqCst) {
        eprintln!(
            "editroom-render: no external spill directory found; the reversed-clip buffer stays memory-only and falls back to per-frame backward seek when over budget"
        );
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
/// external volume; otherwise the platform's external-volume locations are
/// scanned for `<mount>/tmp`: macOS `/Volumes/*`; Linux `/media/*`,
/// `/mnt/*`, `/run/media/*` and external/shared filesystems from
/// `/proc/mounts`; Windows every drive other than the system drive. Never a
/// volume/drive root and never an internal partition. Returns `None` when no
/// external directory exists — callers must then stay memory-only rather
/// than spilling to the internal disk — and logs that once to stderr.
pub fn find_external_spill_dir(preferred: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = preferred {
        candidates.push(path.to_path_buf());
    }
    candidates.extend(platform_spill_candidates());
    match pick_spill_candidate(candidates) {
        Some(dir) => Some(dir),
        None => {
            log_no_external_spill_dir_once();
            None
        }
    }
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
            // A frame starting past the window cannot cover it; stop without
            // storing it (a zero-length window keeps the frame whose pts is
            // at or before window.0 — the one covering it — and if the first
            // decoded frame is already past the window the provider falls
            // back to exact per-frame decoding). libavcodec delivers frames
            // in presentation order (it reorders B-frames internally); the
            // sort below is a defensive guard for any non-monotonic pts.
            if pts > window.1 + 1e-6 {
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
        // Defensive: keep the lookup index sorted by presentation time even
        // if a decoder ever hands frames back out of order (libavcodec
        // normally reorders internally, and every stored frame is already at
        // or before window.1).
        entries.sort_by(|a, b| a.pts.total_cmp(&b.pts));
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
    fn reverse_buffer_sorts_frames_by_pts_for_streams_with_b_frames() {
        let ffmpeg = require_ffmpeg();
        let dir =
            std::env::temp_dir().join(format!("editroom-reverse-bframes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("bframes.mp4");
        // libx264 with B-frames: checks the sorted-by-pts lookup index and
        // clipped-window filtering (libavcodec delivers presentation order,
        // so this guards the index invariant rather than a known failure).
        let status = Command::new(&ffmpeg)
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
                "-bf",
                "3",
                "-x264-params",
                "bframes=3:keyint=10",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&clip)
            .status()
            .expect("run ffmpeg");
        assert!(status.success(), "fixture encode failed");
        let config = ReverseBufferConfig {
            max_memory_bytes: 64 * 1024 * 1024,
            spill_dir: None,
        };
        // Full window: every lookup is byte-identical to a direct seek.
        let mut store = ReverseStore::build(&clip, (0.0, 2.0), &config).expect("build store");
        let mut direct = VideoDecoder::open(&clip, VideoBackend::Software).expect("direct open");
        for t in [0.05_f64, 0.25, 0.5, 0.95, 1.3, 1.95] {
            let buffered = store.frame_at(t).expect("buffered lookup");
            let expected = direct
                .frame_at(Duration::try_from_secs_f64(t).unwrap_or(Duration::ZERO))
                .expect("direct lookup");
            assert_eq!(
                buffered.data, expected.data,
                "B-frame stream frame at {t}s is byte-identical to direct seek"
            );
        }
        // A clipped window keeps only frames inside 0..1 s.
        let mut clipped = ReverseStore::build(&clip, (0.0, 1.0), &config).expect("clipped store");
        assert!(
            clipped.frame_count() >= 8 && clipped.frame_count() <= 12,
            "window 0..1s holds about 10 frames: {}",
            clipped.frame_count()
        );
        let mut direct = VideoDecoder::open(&clip, VideoBackend::Software).expect("direct open");
        for t in [0.05_f64, 0.5, 0.95] {
            let buffered = clipped.frame_at(t).expect("clipped lookup");
            let expected = direct
                .frame_at(Duration::try_from_secs_f64(t).unwrap_or(Duration::ZERO))
                .expect("direct lookup");
            assert_eq!(
                buffered.data, expected.data,
                "clipped window frame at {t}s matches direct seek"
            );
        }
        // Outside the clipped window (more than a frame period): None.
        assert!(clipped.frame_at(1.5).is_none(), "1.5s is outside 0..1s");
        let _ = std::fs::remove_dir_all(&dir);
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

    #[test]
    fn proc_mount_parser_finds_external_media_mounts_and_skips_internal_partitions() {
        let mounts = "\
/dev/disk1s1 / apfs rw 0 0
devtmpfs /dev devtmpfs rw 0 0
tmpfs /run tmpfs rw 0 0
proc /proc proc rw 0 0
sysfs /sys sysfs rw 0 0
/dev/sda1 /boot/efi vfat rw 0 0
/dev/sda2 /media/usb vfat rw,nosuid 0 0
/dev/sdb1 /mnt/my\\040drive ext4 rw 0 0
/dev/sda3 /home ext4 rw 0 0
/dev/sda4 /var ext4 rw 0 0
/dev/sda5 /data xfs rw 0 0
/dev/sda6 /opt ext4 rw 0 0
/dev/sda7 /srv ext4 rw 0 0
overlay /var/lib/docker/overlay2/abc overlay rw 0 0
DataExt /mnt/shared virtiofs rw 0 0
nas:/export /srv/nas nfs4 rw 0 0
";
        let candidates = parse_proc_mount_candidates(mounts);
        for expected in [
            "/media/usb/tmp",
            "/mnt/my drive/tmp",
            "/mnt/shared/tmp",
            "/srv/nas/tmp",
        ] {
            assert!(
                candidates.contains(&PathBuf::from(expected)),
                "{expected} missing from {candidates:?}"
            );
        }
        // Only <mount>/tmp ever, never a mount/volume root.
        assert!(
            candidates.iter().all(|p| p.ends_with("tmp")),
            "candidates must be <mount>/tmp: {candidates:?}"
        );
        for skipped in [
            "/",
            "/dev",
            "/run",
            "/proc",
            "/sys",
            "/boot/efi",
            "/var/lib/docker/overlay2/abc",
            "/home",
            "/var",
            "/data",
            "/opt",
            "/srv",
        ] {
            assert!(
                !candidates
                    .iter()
                    .any(|p| p.as_path() == Path::new(skipped).join("tmp").as_path()),
                "{skipped}/tmp must not be a spill candidate: {candidates:?}"
            );
        }
        // Octal escapes decode: \040 is a space, \134 a backslash.
        assert_eq!(decode_mount_escapes("/mnt/a\\040b\\134c"), "/mnt/a b\\c");
    }

    #[test]
    fn windows_candidates_use_only_the_drive_tmp_dir_and_skip_the_system_drive() {
        let candidates = windows_spill_candidates('C', |path| {
            let text = path.to_string_lossy();
            text.starts_with("C:") || text.starts_with("D:") || text.starts_with("E:")
        });
        assert_eq!(
            candidates,
            vec![PathBuf::from("D:\\tmp"), PathBuf::from("E:\\tmp")],
            "no candidate on the system drive and never a drive root"
        );
        assert_eq!(windows_drive_letter(Path::new("d:\\foo")), Some('D'));
        assert_eq!(windows_drive_letter(Path::new("/mnt/foo")), None);
    }

    #[test]
    fn candidate_selection_creates_tmp_dirs_and_falls_through_unwritable_ones() {
        let base = std::env::temp_dir().join(format!(
            "editroom-reverse-candidates-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let missing = base.join("missing_tmp");
        // A missing external directory is created and selected in order.
        let picked = with_test_spill_override(|| pick_spill_candidate(vec![missing.clone()]));
        assert_eq!(picked, Some(missing.clone()), "missing dir is created");
        assert!(missing.is_dir());
        assert!(
            std::fs::read_dir(&missing)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(true),
            "selection leaves no probe file behind"
        );
        // An unwritable candidate is skipped in favour of the next one.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let read_only = base.join("read_only");
            let writable = base.join("writable");
            std::fs::create_dir_all(&read_only).expect("read_only");
            std::fs::create_dir_all(&writable).expect("writable");
            let mut perms = std::fs::metadata(&read_only).expect("meta").permissions();
            perms.set_mode(0o555);
            std::fs::set_permissions(&read_only, perms).expect("chmod 0555");
            let picked = with_test_spill_override(|| {
                pick_spill_candidate(vec![read_only.clone(), writable.clone()])
            });
            assert_eq!(
                picked,
                Some(writable.clone()),
                "read-only candidate falls through to the next writable one"
            );
            let mut perms = std::fs::metadata(&read_only).expect("meta").permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(&read_only, perms);
        }
        // Without the test override an internal-disk directory is refused.
        if !is_external(&base) {
            assert_eq!(
                pick_spill_candidate(vec![base.join("internal_tmp")]),
                None,
                "internal volume refused without the test override"
            );
            assert!(
                !base.join("internal_tmp").exists(),
                "refused candidate is not created"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn preview_config_is_memory_only_and_disabled_config_still_means_off() {
        let preview = ReverseBufferConfig::preview();
        assert_eq!(preview.max_memory_bytes, PREVIEW_REVERSE_MEMORY_BYTES);
        assert!(preview.spill_dir.is_none(), "preview never spills");
        assert!(!preview.is_disabled());
        assert!(ReverseBufferConfig::disabled().is_disabled());
        assert_eq!(ReverseBufferConfig::disabled().max_memory_bytes, 0);
    }
}
