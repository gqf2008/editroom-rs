//! The worker pool behind the editor's background work.
//!
//! Three threads, started with the [`Editor`](crate::Editor) and stopped by
//! its drop:
//!
//! - **one frame thread** — decodes the viewer's still frames. It owns the
//!   decoder cache (at most [`MAX_DECODERS`] open files, least recently used
//!   evicted), so a `VideoDecoder` — and the FFmpeg contexts inside it — is
//!   only ever touched from one thread.
//! - **two visual threads** — thumbnails, filmstrips and waveforms, pulled
//!   from one shared queue.
//!
//! Jobs are plain values; a worker never sees the `Editor`. Results go back
//! on a channel that [`Editor::poll_jobs`](crate::Editor::poll_jobs) drains.
//!
//! **Coalescing.** A request replaces the previous request for the same key
//! (the same asset's thumbnail, the same clip's filmstrip or waveform, or
//! "the still frame"). A replaced job that is still queued is skipped when a
//! worker takes it; one already decoding runs to completion and its result
//! is dropped on arrival, because a job in the middle of an FFmpeg call
//! cannot be interrupted.
//!
//! **Shutdown.** Dropping the pool closes the queues; a worker exits after
//! the job it is on, and signals that it did. [`join_all`] waits for the
//! signals until a deadline and joins the threads that reported in; a thread
//! still inside a long decode is let go (its handle is dropped, not joined)
//! and exits by itself — it holds no reference to the editor, only this
//! module's `Arc`s. That keeps `Editor`'s drop bounded while leaving no
//! thread behind in the normal case.
//!
//! Locks: one mutex around the visual queue (held only while a worker waits
//! for its next job), one around the latest-job table, and one per exit
//! signal. None is ever held while decoding.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use editroom_media::{
    BgraFrame, VideoBackend, VideoDecoder, Waveform, filmstrip, thumbnail, waveform,
};
use editroom_project::{AssetId, ClipId};

use crate::error::EditorError;
use crate::visuals::Filmstrip;

/// How many threads decode thumbnails, filmstrips and waveforms.
pub(crate) const VISUAL_WORKERS: usize = 2;

/// How many source files the frame thread keeps a decoder open for.
pub(crate) const MAX_DECODERS: usize = 4;

/// What `Editor`'s drop may spend waiting for its threads.
pub(crate) const SHUTDOWN_BUDGET: Duration = Duration::from_millis(1000);

/// What a request is for: the key two requests of the same kind share, so
/// the later one replaces the earlier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum JobKey {
    Thumbnail(AssetId),
    Filmstrip(ClipId),
    Waveform(ClipId),
}

/// The decode a visual job runs. Times are source time.
#[derive(Debug)]
pub(crate) enum VisualKind {
    /// One poster frame, at most `max_width` wide.
    Thumbnail {
        path: PathBuf,
        at: Duration,
        max_width: u32,
    },
    /// Evenly spaced frames over `[from, to]`, each `height` pixels tall.
    Filmstrip {
        path: PathBuf,
        from: Duration,
        to: Duration,
        max_frames: usize,
        height: u32,
    },
    /// The peaks of the audio in `[from, to]`.
    Waveform {
        path: PathBuf,
        from: Duration,
        to: Duration,
        peaks_per_second: u32,
    },
}

/// One job for a visual thread.
#[derive(Debug)]
pub(crate) struct VisualJob {
    /// Identifies this request among the ones for the same `key`.
    pub id: u64,
    pub key: JobKey,
    pub kind: VisualKind,
}

/// One job for the frame thread: the frame of `clip`'s source at
/// `source_time`, answering request number `seq`.
#[derive(Debug)]
pub(crate) struct FrameJob {
    pub seq: u64,
    /// The timeline time asked for.
    pub t: f64,
    pub clip: ClipId,
    /// Which file's decoder to reuse.
    pub asset: AssetId,
    pub path: PathBuf,
    pub source_time: Duration,
}

/// What a visual job produced.
#[derive(Debug)]
pub(crate) enum VisualOutput {
    Thumbnail(Arc<BgraFrame>),
    Filmstrip(Filmstrip),
    Waveform(Waveform),
}

/// A finished job, on its way back to the editor thread.
pub(crate) enum JobResult {
    Visual {
        id: u64,
        key: JobKey,
        result: Result<VisualOutput, EditorError>,
    },
    Frame {
        seq: u64,
        t: f64,
        clip: ClipId,
        result: Result<Arc<BgraFrame>, EditorError>,
    },
}

/// The state the workers share.
struct Shared {
    results: Sender<JobResult>,
    /// The id of the latest request per key; a job whose id is no longer
    /// here was replaced before it started.
    latest: Mutex<HashMap<JobKey, u64>>,
    /// The sequence number of the latest still-frame request.
    frame_seq: AtomicU64,
}

impl Shared {
    fn is_latest(&self, key: &JobKey, id: u64) -> bool {
        self.latest
            .lock()
            .map(|table| table.get(key) == Some(&id))
            .unwrap_or(false)
    }

    fn frame_is_latest(&self, seq: u64) -> bool {
        self.frame_seq.load(Ordering::SeqCst) == seq
    }
}

/// The pool the editor thread holds: the sending ends of the two queues, the
/// table of latest requests, and the worker threads.
pub(crate) struct Pool {
    frame_tx: Option<Sender<FrameJob>>,
    visual_tx: Option<Sender<VisualJob>>,
    shared: Option<Arc<Shared>>,
    threads: Vec<Tracked>,
}

impl Pool {
    /// Starts the workers, sending results to `results`.
    pub(crate) fn start(results: Sender<JobResult>) -> Pool {
        let shared = Arc::new(Shared {
            results,
            latest: Mutex::new(HashMap::new()),
            frame_seq: AtomicU64::new(0),
        });
        let (frame_tx, frame_rx) = std::sync::mpsc::channel::<FrameJob>();
        let (visual_tx, visual_rx) = std::sync::mpsc::channel::<VisualJob>();
        let visual_rx = Arc::new(Mutex::new(visual_rx));

        let mut threads = Vec::with_capacity(1 + VISUAL_WORKERS);
        threads.push(spawn("editroom-editor-frame", {
            let shared = Arc::clone(&shared);
            move || frame_thread(shared, frame_rx)
        }));
        for _ in 0..VISUAL_WORKERS {
            threads.push(spawn("editroom-editor-visual", {
                let shared = Arc::clone(&shared);
                let visual_rx = Arc::clone(&visual_rx);
                move || visual_thread(shared, visual_rx)
            }));
        }
        Pool {
            frame_tx: Some(frame_tx),
            visual_tx: Some(visual_tx),
            shared: Some(shared),
            threads,
        }
    }

    /// Queues a visual job, making it the latest request for its key.
    pub(crate) fn submit_visual(&mut self, job: VisualJob) {
        let Some(shared) = &self.shared else { return };
        if let Ok(mut table) = shared.latest.lock() {
            table.insert(job.key, job.id);
        }
        if let Some(tx) = &self.visual_tx
            && tx.send(job).is_err()
        {
            eprintln!("editroom-editor: no visual worker is running; the request is dropped");
        }
    }

    /// Queues a still-frame job, making it the latest still-frame request.
    pub(crate) fn submit_frame(&mut self, job: FrameJob) {
        let Some(shared) = &self.shared else { return };
        shared.frame_seq.store(job.seq, Ordering::SeqCst);
        if let Some(tx) = &self.frame_tx
            && tx.send(job).is_err()
        {
            eprintln!("editroom-editor: no frame worker is running; the request is dropped");
        }
    }

    /// Forgets the latest-request entries that `keep` rejects, so the table
    /// does not grow with every clip the timeline ever held.
    pub(crate) fn forget_where(&mut self, keep: impl Fn(&JobKey) -> bool) {
        if let Some(shared) = &self.shared
            && let Ok(mut table) = shared.latest.lock()
        {
            table.retain(|key, _| keep(key));
        }
    }

    /// Closes the queues and waits (at most until `deadline`) for the workers.
    pub(crate) fn shutdown(&mut self, deadline: Instant) {
        // Closing the sending ends is what tells the workers to stop.
        self.frame_tx.take();
        self.visual_tx.take();
        let threads = std::mem::take(&mut self.threads);
        let left = join_all(threads, deadline);
        if left > 0 {
            eprintln!(
                "editroom-editor: {left} worker(s) still decoding at shutdown; \
                 they exit when their job completes"
            );
        }
        self.shared = None;
    }
}

/// A worker thread plus the signal it gives when it has exited.
pub(crate) struct Tracked {
    exited: Arc<ExitSignal>,
    handle: Option<JoinHandle<()>>,
}

/// Set by a thread on its way out; waited on by whoever stops it.
#[derive(Default)]
pub(crate) struct ExitSignal {
    set: Mutex<bool>,
    woke: Condvar,
}

impl ExitSignal {
    fn set(&self) {
        if let Ok(mut set) = self.set.lock() {
            *set = true;
            self.woke.notify_all();
        }
    }

    /// Blocks until the signal is set or `deadline` passes; `true` if set.
    pub(crate) fn wait_until(&self, deadline: Instant) -> bool {
        let Ok(mut set) = self.set.lock() else {
            return true; // a panic while setting means the thread is gone anyway
        };
        while !*set {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            set = match self.woke.wait_timeout(set, left) {
                Ok(guard) => guard.0,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        true
    }
}

/// Spawns `body` on a thread named `name` that signals `ExitSignal` when it
/// returns — or panics. Returns the OS error when the thread cannot start,
/// so callers whose work would otherwise never finish (an export) can report
/// it instead of leaving waiters blocked.
pub(crate) fn try_spawn(
    name: &str,
    body: impl FnOnce() + Send + 'static,
) -> std::io::Result<Tracked> {
    #[cfg(test)]
    if FAIL_NEXT_SPAWN.with(|flag| flag.replace(false)) {
        return Err(std::io::Error::other("simulated thread-start failure"));
    }
    let exited = Arc::new(ExitSignal::default());
    let handle = std::thread::Builder::new().name(name.to_owned()).spawn({
        let exited = Arc::clone(&exited);
        move || {
            let _guard = SignalOnDrop(exited);
            body();
        }
    })?;
    Ok(Tracked {
        exited,
        handle: Some(handle),
    })
}

/// Spawns `body` like [`try_spawn`]; a thread the OS refuses to start is
/// reported on stderr and yields a `Tracked` that already reads as exited.
pub(crate) fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> Tracked {
    match try_spawn(name, body) {
        Ok(thread) => thread,
        Err(error) => {
            eprintln!("editroom-editor: cannot start thread {name}: {error}");
            let exited = Arc::new(ExitSignal::default());
            exited.set();
            Tracked {
                exited,
                handle: None,
            }
        }
    }
}

// Test hook: the next `try_spawn` on this thread fails, like an OS that
// refuses a new thread. Consumed once.
#[cfg(test)]
thread_local! {
    static FAIL_NEXT_SPAWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn fail_next_spawn() {
    FAIL_NEXT_SPAWN.with(|flag| flag.set(true));
}

/// Calls `ExitSignal::set` when dropped, so a panicking worker still counts
/// as gone.
struct SignalOnDrop(Arc<ExitSignal>);

impl Drop for SignalOnDrop {
    fn drop(&mut self) {
        self.0.set();
    }
}

/// Waits for every thread to signal (until `deadline`), joining each one
/// that did. Returns how many were let go instead — they are mid-decode and
/// finish on their own.
pub(crate) fn join_all(threads: Vec<Tracked>, deadline: Instant) -> usize {
    let mut left_behind = 0;
    for thread in threads {
        if thread.exited.wait_until(deadline) {
            if let Some(handle) = thread.handle
                && handle.join().is_err()
            {
                eprintln!("editroom-editor: a worker thread panicked");
            }
        } else {
            left_behind += 1;
        }
    }
    left_behind
}

/// Waits for one thread (until `deadline`) and joins it if it signalled.
pub(crate) fn join_one(thread: Tracked, deadline: Instant) -> bool {
    join_all(vec![thread], deadline) == 0
}

fn visual_thread(shared: Arc<Shared>, queue: Arc<Mutex<Receiver<VisualJob>>>) {
    loop {
        // The lock is held while waiting and released as soon as a job is
        // taken, so the other worker picks up the next one.
        let job = {
            let receiver = match queue.lock() {
                Ok(receiver) => receiver,
                Err(poisoned) => poisoned.into_inner(),
            };
            match receiver.recv() {
                Ok(job) => job,
                Err(_) => return, // the editor is gone: the queue was closed
            }
        };
        if !shared.is_latest(&job.key, job.id) {
            continue; // replaced while queued: its result would be dropped anyway
        }
        let result = run_visual(job.kind);
        let done = shared.results.send(JobResult::Visual {
            id: job.id,
            key: job.key,
            result,
        });
        if done.is_err() {
            return; // nobody is collecting results any more
        }
    }
}

fn frame_thread(shared: Arc<Shared>, queue: Receiver<FrameJob>) {
    let mut decoders = DecoderCache::default();
    loop {
        let job = match queue.recv() {
            Ok(job) => job,
            Err(_) => return,
        };
        if !shared.frame_is_latest(job.seq) {
            continue;
        }
        let result = match decoders.decoder_for(job.asset, &job.path) {
            Ok(decoder) => decoder
                .frame_at(job.source_time)
                .map(Arc::new)
                .map_err(EditorError::from),
            Err(error) => Err(error),
        };
        let done = shared.results.send(JobResult::Frame {
            seq: job.seq,
            t: job.t,
            clip: job.clip,
            result,
        });
        if done.is_err() {
            return;
        }
    }
    // `decoders` drops here: every FFmpeg context is released on this thread.
}

/// The decode behind a visual job — the only place that touches FFmpeg on
/// a visual thread.
fn run_visual(kind: VisualKind) -> Result<VisualOutput, EditorError> {
    match kind {
        VisualKind::Thumbnail {
            path,
            at,
            max_width,
        } => thumbnail(&path, at, max_width)
            .map(|frame| VisualOutput::Thumbnail(Arc::new(frame)))
            .map_err(EditorError::from),
        VisualKind::Filmstrip {
            path,
            from,
            to,
            max_frames,
            height,
        } => {
            let frames =
                filmstrip(&path, from, to, max_frames, height).map_err(EditorError::from)?;
            Ok(VisualOutput::Filmstrip(Filmstrip::from_frames(
                frames, max_frames, height,
            )))
        }
        VisualKind::Waveform {
            path,
            from,
            to,
            peaks_per_second,
        } => waveform(&path, from, to, peaks_per_second)
            .map(VisualOutput::Waveform)
            .map_err(EditorError::from),
    }
}

/// Open decoders by asset, most recently used last; never more than
/// [`MAX_DECODERS`]. Several clips cut from one asset share its decoder.
#[derive(Default)]
struct DecoderCache {
    order: VecDeque<(AssetId, PathBuf)>,
    decoders: HashMap<AssetId, VideoDecoder>,
}

impl DecoderCache {
    fn decoder_for(
        &mut self,
        asset: AssetId,
        path: &Path,
    ) -> Result<&mut VideoDecoder, EditorError> {
        let known = self.order.iter().position(|(id, _)| *id == asset);
        match known {
            Some(position) if self.order[position].1 == path => {
                // Same file: touch it and keep decoding where it left off.
                let entry = self
                    .order
                    .remove(position)
                    .expect("position came from the queue");
                self.order.push_back(entry);
            }
            Some(position) => {
                // Relinked to another file: the old decoder is for the wrong one.
                let (id, _) = self
                    .order
                    .remove(position)
                    .expect("position came from the queue");
                self.decoders.remove(&id);
                self.open(asset, path)?;
            }
            None => self.open(asset, path)?,
        }
        Ok(self
            .decoders
            .get_mut(&asset)
            .expect("the decoder was just opened or kept"))
    }

    /// Makes room for one more decoder, then opens `path`.
    fn open(&mut self, asset: AssetId, path: &Path) -> Result<(), EditorError> {
        // Evict first, so the peak is MAX_DECODERS open files, not one more.
        while self.order.len() >= MAX_DECODERS {
            let (id, _) = self.order.pop_front().expect("len > 0");
            self.decoders.remove(&id);
        }
        let decoder =
            VideoDecoder::open(path, VideoBackend::Software).map_err(EditorError::from)?;
        self.decoders.insert(asset, decoder);
        self.order.push_back((asset, path.to_path_buf()));
        Ok(())
    }
}

/// Drains a result channel without blocking: everything queued, nothing more.
pub(crate) fn drain<T>(receiver: &Receiver<T>) -> Vec<T> {
    let mut out = Vec::new();
    loop {
        match receiver.try_recv() {
            Ok(value) => out.push(value),
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => return out,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread that returns signals its exit; a panicking one signals too.
    #[test]
    fn tracked_threads_signal_on_return_and_on_panic() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let calm = spawn("test-calm", || {});
        assert!(join_one(calm, deadline), "a returning thread is joined");
        let panicking = spawn("test-panic", || panic!("boom"));
        assert!(
            join_one(panicking, deadline),
            "a panicking thread is joined"
        );
    }

    /// A thread that outlives the deadline is let go, not waited for.
    #[test]
    fn a_busy_thread_is_left_behind_at_the_deadline() {
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let busy = spawn("test-busy", move || {
            let _ = release_rx.recv();
        });
        let left = join_all(vec![busy], Instant::now() + Duration::from_millis(50));
        assert_eq!(left, 1);
        release_tx.send(()).expect("the thread is still waiting");
    }
}
