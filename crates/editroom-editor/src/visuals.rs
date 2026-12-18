//! The picture and sound the timeline and the viewer show, made in the
//! background and cached: poster thumbnails, filmstrips, waveforms and the
//! viewer's still frame.
//!
//! The flow for a view is the same for all of them: every frame, before
//! drawing, call [`Editor::poll_jobs`], which collects whatever the workers
//! finished (it returns how many arrived — repaint when it is not zero);
//! then, for anything visible that has no picture yet, call the matching
//! `request_*` method. Requests are free to repeat: the same request twice
//! queues one job, and a new request for the same clip or asset replaces the
//! old one (only the newest result is kept).
//!
//! What is cached and when it stops being valid:
//!
//! - **Thumbnail** — per asset, a frame near its start (`MediaStore.makePoster`,
//!   `MediaStore.swift:402`): `min(1 s, 10 % of the length)`, at most the
//!   requested width. Dropped when the asset's file changes.
//! - **Filmstrip** — per clip, evenly spaced frames over the source range
//!   the clip plays. Dropped when the clip is gone or plays a different
//!   range (a trim); a clip that merely moved keeps its filmstrip.
//! - **Waveform** — per clip, the peaks over the same source range, same
//!   lifetime as the filmstrip.
//! - **Still frame** — one frame: the one asked for last. A request with no
//!   clip under it clears it. After an edit it is decoded again at the same
//!   time, so the viewer never shows a frame of a cut that no longer exists.
//!
//! A job that fails is not retried for the same request; its error is kept
//! as [`Editor::last_job_error`] for the status line.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use editroom_project::{AssetId, ClipId, ClipKind, MediaKind, Project, TrackKind};

use crate::error::EditorError;
use crate::import::LibraryItem;
use crate::jobs::{FrameJob, JobKey, JobResult, Pool, VisualJob, VisualKind, drain};
use crate::{BgraFrame, Editor, Waveform};

/// How wide a library item's poster is made, at most (the original's
/// `makeGenerator(maximumSize: 480×480)`).
pub const THUMBNAIL_WIDTH: u32 = 480;

/// The frames a timeline clip is drawn from: evenly spaced over the source
/// range the clip plays, each scaled to the same height.
#[derive(Clone, Debug)]
pub struct Filmstrip {
    /// The frames, left to right along the clip, `height` pixels tall.
    pub frames: Vec<Arc<BgraFrame>>,
    /// Where each frame sits in the source file, non-decreasing (the
    /// presentation time of the decoded frame shown).
    pub source_times: Vec<Duration>,
    /// How many frames were asked for (there can be fewer at the end of a
    /// short source).
    pub max_frames: usize,
    /// The height every frame was scaled to.
    pub height: u32,
}

impl Filmstrip {
    /// Wraps decoded frames, reading each one's time from its pts.
    pub(crate) fn from_frames(frames: Vec<BgraFrame>, max_frames: usize, height: u32) -> Filmstrip {
        let mut source_times = Vec::with_capacity(frames.len());
        let mut last = Duration::ZERO;
        for frame in &frames {
            // Decoders hand frames out in display order; clamp anyway, the
            // contract is "non-decreasing".
            last = if frame.pts < last { last } else { frame.pts };
            source_times.push(last);
        }
        Filmstrip {
            frames: frames.into_iter().map(Arc::new).collect(),
            source_times,
            max_frames,
            height,
        }
    }
}

/// What has arrived for one clip so far.
#[derive(Clone, Copy, Debug)]
pub struct ClipVisuals<'a> {
    /// The filmstrip, once made and while the clip plays the range it was
    /// made for.
    pub filmstrip: Option<&'a Filmstrip>,
    /// The waveform, under the same rule; `None` for a clip without sound.
    pub waveform: Option<&'a Waveform>,
}

/// The frame the viewer shows while paused or scrubbing.
#[derive(Clone, Debug)]
pub struct StillFrame {
    /// The timeline time that was asked for.
    pub t: f64,
    /// The video clip the frame was decoded from. `None` is reserved for a
    /// picture that comes from no single clip (the compositor, a later phase).
    pub clip: Option<ClipId>,
    /// The frame, full size and in display orientation.
    pub image: Arc<BgraFrame>,
}

/// A background job that failed, for the status line.
#[derive(Debug)]
pub struct JobError {
    /// What was asked for, in words ("filmstrip of clip 12AB…").
    pub request: String,
    /// Why it failed.
    pub error: EditorError,
}

/// The kind of background request an error came from; a later success of
/// the same kind clears the error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorKind {
    Thumbnail,
    Filmstrip,
    Waveform,
    Frame,
}

impl ErrorKind {
    fn of_key(key: JobKey) -> ErrorKind {
        match key {
            JobKey::Thumbnail(_) => ErrorKind::Thumbnail,
            JobKey::Filmstrip(_) => ErrorKind::Filmstrip,
            JobKey::Waveform(_) => ErrorKind::Waveform,
        }
    }
}

/// The piece of a source file a clip plays: what a filmstrip or waveform is
/// made from, and what makes a cached one stale.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Span {
    asset: AssetId,
    /// The file the asset pointed at when the job was queued (a relink
    /// changes it).
    path: String,
    /// First and last source time the clip reaches, clamped to the file.
    from: Duration,
    to: Duration,
}

impl Span {
    /// The span of `clip` in `project`; `None` for a clip that plays no
    /// media (a solid, a title) or whose asset is gone.
    fn of(project: &Project, clip: ClipId) -> Option<Span> {
        let clip = project.clip(clip)?;
        if !clip.uses_source() {
            return None;
        }
        let asset = project.asset(clip.asset_id?)?;
        let from = clip.source_start.max(0.0);
        let reach = clip.source_start + clip.duration * clip.speed;
        let to = reach.clamp(from, asset.duration.max(from));
        Some(Span {
            asset: asset.id,
            path: asset.url().to_owned(),
            from: secs(from),
            to: secs(to),
        })
    }
}

/// One cached poster.
struct Thumb {
    path: String,
    max_width: u32,
    frame: Arc<BgraFrame>,
}

/// What a request was made for at the time: the asset's file, or the clip's
/// source span. A result is kept only while this is still true.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Subject {
    /// A library item's poster, from the file it pointed at and the width
    /// that was asked for (capped by the source's own width).
    Asset { path: String, max_width: u32 },
    /// A clip's filmstrip or waveform, from the range it played.
    Clip(Span),
}

/// A request: what was asked for, and of what.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Request {
    /// The numbers in the request (width, frame count, height, peaks per
    /// second); the same request is not queued twice.
    params: u64,
    subject: Subject,
}

/// Everything the editor thread keeps for the background work. The workers
/// are in [`Pool`]; this is the bookkeeping and the caches.
pub(crate) struct Visuals {
    pool: Pool,
    /// Results waiting to be collected by `poll_jobs`.
    inbox: std::sync::mpsc::Receiver<JobResult>,
    next_job_id: u64,
    frame_seq: u64,
    /// The latest request per key that has not come back yet.
    pending: HashMap<JobKey, (u64, Request)>,
    /// The request that last failed per key; the same one is not tried again.
    failed: HashMap<JobKey, Request>,
    thumbs: HashMap<AssetId, Thumb>,
    filmstrips: HashMap<ClipId, (Span, Filmstrip)>,
    waveforms: HashMap<ClipId, (Span, Waveform)>,
    frame: Option<StillFrame>,
    /// The time asked for last, to decode again after an edit.
    frame_request: Option<f64>,
    frame_in_flight: bool,
    last_error: Option<JobError>,
    last_error_kind: Option<ErrorKind>,
    /// The revision the caches were last pruned at.
    pruned_revision: u64,
}

impl Visuals {
    /// Test seam: installs a waveform as if the worker had just produced it
    /// for the clip's current source span.
    #[cfg(test)]
    pub(crate) fn put_waveform_for_test(
        &mut self,
        project: &Project,
        clip: ClipId,
        wave: Waveform,
    ) {
        if let Some(span) = Span::of(project, clip) {
            self.waveforms.insert(clip, (span, wave));
        }
    }

    pub(crate) fn new() -> Visuals {
        let (tx, rx) = channel();
        Visuals {
            pool: Pool::start(tx),
            inbox: rx,
            next_job_id: 0,
            frame_seq: 0,
            pending: HashMap::new(),
            failed: HashMap::new(),
            thumbs: HashMap::new(),
            filmstrips: HashMap::new(),
            waveforms: HashMap::new(),
            frame: None,
            frame_request: None,
            frame_in_flight: false,
            last_error: None,
            last_error_kind: None,
            pruned_revision: 0,
        }
    }

    /// Closes the queues and joins the workers (bounded by `deadline`).
    pub(crate) fn shutdown(&mut self, deadline: Instant) {
        self.pool.shutdown(deadline);
    }

    /// Drops everything cached or requested for `asset` after it was
    /// relinked: results keyed by the old path can no longer be shown.
    pub(crate) fn invalidate_asset(&mut self, asset: AssetId) {
        self.thumbs.remove(&asset);
        self.filmstrips.retain(|_, (span, _)| span.asset != asset);
        self.waveforms.retain(|_, (span, _)| span.asset != asset);
        let uses_asset = |key: &JobKey, request: &Request| match key {
            JobKey::Thumbnail(id) => *id == asset,
            JobKey::Filmstrip(_) | JobKey::Waveform(_) => {
                matches!(&request.subject, Subject::Clip(span) if span.asset == asset)
            }
        };
        self.pending
            .retain(|key, (_, request)| !uses_asset(key, request));
        self.failed.retain(|key, request| !uses_asset(key, request));
    }
}

fn secs(seconds: f64) -> Duration {
    Duration::try_from_secs_f64(seconds.max(0.0)).unwrap_or(Duration::ZERO)
}

/// A compact identity for a request's parameters.
fn params_hash(parts: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

fn describe(request: &Request, key: JobKey) -> String {
    match key {
        JobKey::Thumbnail(_) => match &request.subject {
            Subject::Asset { path, .. } => {
                format!("thumbnail of {}", PathBuf::from(path).display())
            }
            Subject::Clip(span) => format!("thumbnail of {}", span.path),
        },
        JobKey::Filmstrip(clip) => format!("filmstrip of clip {clip}"),
        JobKey::Waveform(clip) => format!("waveform of clip {clip}"),
    }
}

impl Editor {
    /// The library in import order, each item with its poster once it has
    /// arrived ([`Editor::import`] and [`Editor::open`] queue one for every
    /// video and image item).
    pub fn library(&self) -> Vec<LibraryItem<'_>> {
        self.project
            .assets
            .iter()
            .map(|asset| LibraryItem {
                asset,
                thumb: self
                    .visuals
                    .thumbs
                    .get(&asset.id)
                    .filter(|thumb| thumb.path == asset.url())
                    .map(|thumb| Arc::clone(&thumb.frame)),
            })
            .collect()
    }

    /// Asks for a library item's poster, at most `max_width` wide. Nothing
    /// happens for audio, for an unknown asset, or while the same poster is
    /// on its way or already cached wide enough.
    pub fn request_thumbnail(&mut self, asset: AssetId, max_width: u32) {
        let Some(item) = self.project.asset(asset) else {
            return;
        };
        if item.kind == MediaKind::Audio || max_width == 0 {
            return;
        }
        let path = item.url().to_owned();
        let cached = self.visuals.thumbs.get(&asset).is_some_and(|thumb| {
            thumb.path == path && (thumb.max_width >= max_width || thumb.frame.width >= max_width)
        });
        if cached {
            return;
        }
        let key = JobKey::Thumbnail(asset);
        let request = Request {
            params: params_hash(max_width),
            subject: Subject::Asset {
                path: path.clone(),
                max_width,
            },
        };
        if self.was_tried(key, &request) || self.is_pending(key, &request) {
            return;
        }
        let at = poster_time(item.duration);
        self.submit(
            key,
            request,
            VisualKind::Thumbnail {
                path: PathBuf::from(path.as_str()),
                at,
                max_width,
            },
        );
    }

    /// Asks for a clip's filmstrip: `max_frames` evenly spaced frames over
    /// the source range the clip plays, each `height` pixels tall
    /// ([`Filmstrip`]). Nothing happens for a clip that plays no media or
    /// without a picture (audio), or while the same strip is on its way.
    /// Asking again with other numbers replaces the earlier request.
    pub fn request_filmstrip(&mut self, clip: ClipId, max_frames: usize, height: u32) {
        let Some(item) = self.project.clip(clip) else {
            return;
        };
        if max_frames == 0 || height == 0 || !shows_picture(item.kind) {
            return;
        }
        let Some(span) = Span::of(&self.project, clip) else {
            return;
        };
        let key = JobKey::Filmstrip(clip);
        let request = Request {
            params: params_hash((max_frames, height)),
            subject: Subject::Clip(span.clone()),
        };
        if self.filmstrip_is_current(clip, max_frames, height, &span)
            || self.was_tried(key, &request)
            || self.is_pending(key, &request)
        {
            return;
        }
        self.submit(
            key,
            request,
            VisualKind::Filmstrip {
                path: PathBuf::from(&span.path),
                from: span.from,
                to: span.to,
                max_frames,
                height,
            },
        );
    }

    /// Asks for a clip's waveform — `peaks_per_second` min/max/rms buckets
    /// per second over the source range the clip plays. Nothing happens for
    /// a clip without sound, or while the same waveform is on its way.
    pub fn request_waveform(&mut self, clip: ClipId, peaks_per_second: u32) {
        let Some(item) = self.project.clip(clip) else {
            return;
        };
        let Some(asset) = item.asset_id.and_then(|id| self.project.asset(id)) else {
            return;
        };
        if peaks_per_second == 0 || !plays_sound(item.kind, asset.has_audio) {
            return;
        }
        let Some(span) = Span::of(&self.project, clip) else {
            return;
        };
        let key = JobKey::Waveform(clip);
        let request = Request {
            params: params_hash(peaks_per_second),
            subject: Subject::Clip(span.clone()),
        };
        if self.waveform_is_current(clip, peaks_per_second, &span)
            || self.was_tried(key, &request)
            || self.is_pending(key, &request)
        {
            return;
        }
        self.submit(
            key,
            request,
            VisualKind::Waveform {
                path: PathBuf::from(&span.path),
                from: span.from,
                to: span.to,
                peaks_per_second,
            },
        );
    }

    /// What has arrived for `clip`: its filmstrip and waveform, each only
    /// while the clip still plays the range they were made for.
    pub fn clip_visuals(&self, clip: ClipId) -> ClipVisuals<'_> {
        let span = Span::of(&self.project, clip);
        let fresh = |made_for: &Span| span.as_ref() == Some(made_for);
        ClipVisuals {
            filmstrip: self
                .visuals
                .filmstrips
                .get(&clip)
                .filter(|(made_for, _)| fresh(made_for))
                .map(|(_, strip)| strip),
            waveform: self
                .visuals
                .waveforms
                .get(&clip)
                .filter(|(made_for, _)| fresh(made_for))
                .map(|(_, wave)| wave),
        }
    }

    /// Collects the results that have arrived since the last call into the
    /// caches, and returns how many — zero means nothing to repaint. Returns
    /// at once; never waits for a job. Call it once per frame, before drawing.
    ///
    /// A result for a clip that is gone, or that plays another range now, is
    /// dropped here; so is one that a newer request replaced.
    pub fn poll_jobs(&mut self) -> usize {
        let mut arrived = 0;
        let results = drain(&self.visuals.inbox);
        for result in results {
            if self.collect(result) {
                arrived += 1;
            }
        }
        if self.visuals.pruned_revision != self.revision {
            self.prune_visuals();
            self.visuals.pruned_revision = self.revision;
            // The cut under the viewer may have changed: show it as it is now.
            if let Some(t) = self.visuals.frame_request {
                self.issue_frame(t);
            }
        }
        arrived
    }

    /// How many requests are still out (queued or being decoded), the still
    /// frame included.
    pub fn pending_jobs(&self) -> usize {
        self.visuals.pending.len() + usize::from(self.visuals.frame_in_flight)
    }

    /// The last background job that failed, for the status line. Cleared by
    /// a later success of the same kind of request; kept until then.
    pub fn last_job_error(&self) -> Option<&JobError> {
        self.visuals.last_error.as_ref()
    }

    // ---- Still frame

    /// Asks for the frame at timeline time `t`: the top-most video clip
    /// covering it, decoded at the source time it shows there. Only the
    /// newest request is honoured — the ones made while an earlier frame is
    /// still decoding are dropped when they come back. With no clip under
    /// `t` the current frame is cleared at once; otherwise the previous
    /// frame stays on show until the new one arrives.
    pub fn request_frame(&mut self, t: f64) {
        self.visuals.frame_request = Some(t);
        self.issue_frame(t);
    }

    /// The frame decoded for the last [`Editor::request_frame`].
    pub fn frame(&self) -> Option<&StillFrame> {
        self.visuals.frame.as_ref()
    }

    fn issue_frame(&mut self, t: f64) {
        self.visuals.frame_seq += 1;
        let seq = self.visuals.frame_seq;
        // Owned copies first: `picture_at` borrows the whole editor.
        let Some((clip, asset, path, source_time)) = self.picture_at(t).map(|(clip, asset)| {
            let source_time = if clip.is_freeze() {
                clip.source_start
            } else {
                clip.source_time_at(t)
            };
            (clip.id, asset.id, asset.url().to_owned(), source_time)
        }) else {
            self.visuals.frame = None;
            self.visuals.frame_in_flight = false;
            return;
        };
        self.visuals.frame_in_flight = true;
        self.visuals.pool.submit_frame(FrameJob {
            seq,
            t,
            clip,
            asset,
            path: PathBuf::from(path),
            source_time: secs(source_time),
        });
    }

    /// The video clip whose picture is on top at `t`: of the clips that
    /// cover `t` on visible video tracks, the one on the highest track; ties
    /// go to the later start, as `Project::clip_at` does. Only clips that
    /// decode a file count (video and image clips).
    fn picture_at(
        &self,
        t: f64,
    ) -> Option<(&editroom_project::Clip, &editroom_project::MediaAsset)> {
        let mut best: Option<(&editroom_project::Clip, usize)> = None;
        for clip in &self.project.clips {
            if !shows_picture(clip.kind) || !(clip.start <= t && t < clip.end()) {
                continue;
            }
            let Some((TrackKind::Video, index)) = self.project.track_index(clip.track_id) else {
                continue;
            };
            if self
                .project
                .track(clip.track_id)
                .is_some_and(|track| track.hidden)
            {
                continue;
            }
            let higher = match best {
                Some((_, best_index)) if index > best_index => true,
                Some((other, best_index)) if index == best_index => other.start <= clip.start,
                Some(_) => false,
                None => true,
            };
            if higher {
                best = Some((clip, index));
            }
        }
        best.and_then(|(clip, _)| {
            clip.asset_id
                .and_then(|id| self.project.asset(id))
                .map(|asset| (clip, asset))
        })
    }

    // ---- Bookkeeping shared by the request methods

    /// Whether this exact request is already on its way.
    fn is_pending(&self, key: JobKey, request: &Request) -> bool {
        matches!(self.visuals.pending.get(&key), Some((_, pending)) if pending == request)
    }

    /// Whether this exact request already failed (and so is not retried).
    fn was_tried(&self, key: JobKey, request: &Request) -> bool {
        matches!(self.visuals.failed.get(&key), Some(failed) if failed == request)
    }

    fn filmstrip_is_current(
        &self,
        clip: ClipId,
        max_frames: usize,
        height: u32,
        span: &Span,
    ) -> bool {
        self.visuals
            .filmstrips
            .get(&clip)
            .is_some_and(|(made_for, strip)| {
                made_for == span && strip.max_frames == max_frames && strip.height == height
            })
    }

    fn waveform_is_current(&self, clip: ClipId, peaks_per_second: u32, span: &Span) -> bool {
        self.visuals
            .waveforms
            .get(&clip)
            .is_some_and(|(made_for, wave)| {
                made_for == span && wave.peaks_per_second == peaks_per_second
            })
    }

    /// Queues a job as the latest request for its key.
    fn submit(&mut self, key: JobKey, request: Request, kind: VisualKind) {
        let id = self.visuals.next_job_id;
        self.visuals.next_job_id += 1;
        self.visuals.pending.insert(key, (id, request));
        self.visuals.pool.submit_visual(VisualJob { id, key, kind });
    }

    /// Files one result; `true` if it changed something a view shows.
    fn collect(&mut self, result: JobResult) -> bool {
        match result {
            JobResult::Visual { id, key, result } => {
                let (request, described) = match self.visuals.pending.get(&key) {
                    Some((latest, request)) if *latest == id => {
                        (request.clone(), describe(request, key))
                    }
                    _ => return false, // replaced by a newer request before it finished
                };
                self.visuals.pending.remove(&key);
                match result {
                    Ok(output) => {
                        if !self.keep(key, &request, output) {
                            return false; // of a clip or file that changed meanwhile
                        }
                        self.visuals.failed.remove(&key);
                        self.clear_job_error(ErrorKind::of_key(key));
                        true
                    }
                    Err(error) => {
                        self.visuals.failed.insert(key, request);
                        self.record_job_error(ErrorKind::of_key(key), described, error);
                        true
                    }
                }
            }
            JobResult::Frame {
                seq,
                t,
                clip,
                result,
            } => {
                if seq != self.visuals.frame_seq {
                    return false; // a newer request was made while this decoded
                }
                self.visuals.frame_in_flight = false;
                match result {
                    Ok(image) => {
                        self.visuals.frame = Some(StillFrame {
                            t,
                            clip: Some(clip),
                            image,
                        });
                        self.clear_job_error(ErrorKind::Frame);
                        true
                    }
                    Err(error) => {
                        self.record_job_error(
                            ErrorKind::Frame,
                            format!("still frame of clip {clip} at {t:.3}s"),
                            error,
                        );
                        true
                    }
                }
            }
        }
    }

    fn record_job_error(&mut self, kind: ErrorKind, request: String, error: EditorError) {
        self.visuals.last_error = Some(JobError { request, error });
        self.visuals.last_error_kind = Some(kind);
    }

    /// A later success of the same kind of request makes the stale error go
    /// (a failure of another kind stays on show until its kind succeeds).
    fn clear_job_error(&mut self, kind: ErrorKind) {
        if self.visuals.last_error_kind == Some(kind) {
            self.visuals.last_error = None;
            self.visuals.last_error_kind = None;
        }
    }

    /// Stores a finished result, but only if what it was made for — the
    /// file, or the clip's source range — is still what the project says.
    fn keep(&mut self, key: JobKey, request: &Request, output: crate::jobs::VisualOutput) -> bool {
        use crate::jobs::VisualOutput;
        match (&request.subject, key, output) {
            (
                Subject::Asset { path, max_width },
                JobKey::Thumbnail(asset),
                VisualOutput::Thumbnail(frame),
            ) => {
                let Some(item) = self.project.asset(asset) else {
                    return false;
                };
                if item.url() != path {
                    return false; // relinked to another file since
                }
                self.visuals.thumbs.insert(
                    asset,
                    Thumb {
                        path: path.clone(),
                        max_width: *max_width,
                        frame,
                    },
                );
                true
            }
            (Subject::Clip(span), JobKey::Filmstrip(clip), VisualOutput::Filmstrip(strip)) => {
                if Span::of(&self.project, clip).as_ref() != Some(span) {
                    return false; // trimmed or relinked since: made for another range
                }
                self.visuals.filmstrips.insert(clip, (span.clone(), strip));
                true
            }
            (Subject::Clip(span), JobKey::Waveform(clip), VisualOutput::Waveform(wave)) => {
                if Span::of(&self.project, clip).as_ref() != Some(span) {
                    return false;
                }
                self.visuals.waveforms.insert(clip, (span.clone(), wave));
                true
            }
            _ => false, // a result of another kind than its request: not expected
        }
    }

    /// Drops the cache entries and request slots of clips and assets that
    /// are gone or play another range now.
    fn prune_visuals(&mut self) {
        let project = &self.project;
        self.visuals.thumbs.retain(|id, thumb| {
            project
                .asset(*id)
                .is_some_and(|item| item.url() == thumb.path)
        });
        self.visuals.filmstrips.retain(|clip, (made_for, _)| {
            Span::of(project, *clip).is_some_and(|now| now == *made_for)
        });
        self.visuals.waveforms.retain(|clip, (made_for, _)| {
            Span::of(project, *clip).is_some_and(|now| now == *made_for)
        });
        let live = |key: &JobKey| match key {
            JobKey::Thumbnail(asset) => project.asset(*asset).is_some(),
            JobKey::Filmstrip(clip) | JobKey::Waveform(clip) => project.clip(*clip).is_some(),
        };
        self.visuals.pending.retain(|key, _| live(key));
        self.visuals.failed.retain(|key, _| live(key));
        self.visuals.pool.forget_where(live);
    }
}

/// Whether a clip of this kind is drawn from a picture.
fn shows_picture(kind: ClipKind) -> bool {
    matches!(kind, ClipKind::Video | ClipKind::Image)
}

/// Whether a clip of this kind has a waveform.
fn plays_sound(kind: ClipKind, asset_has_audio: bool) -> bool {
    match kind {
        ClipKind::Audio => true,
        ClipKind::Video => asset_has_audio,
        _ => false,
    }
}

/// Where a poster is taken from: a tenth of the way in, but never more than
/// a second in (`MediaStore.makePoster`).
fn poster_time(duration: f64) -> Duration {
    secs((duration * 0.1).min(1.0))
}
