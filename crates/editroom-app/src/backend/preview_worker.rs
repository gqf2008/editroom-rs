//! The background composited preview worker.
//!
//! When the open project has something the plain video decoder cannot show
//! (a colour grade, a LUT, a transition, text/solid layers, a freeze frame,
//! reversed or ramped speed, fades, transforms/blends or stacked video
//! tracks), `EditorBackend` asks this worker to render the frame at a
//! playhead through `editroom_render`'s CPU compositor at a preview size (at
//! most 640 px wide) and shows its frame in the viewer.
//!
//! The worker keeps only the newest request (`submit` overwrites the pending
//! one and notifies the condition variable), so a slow compose is dropped in
//! favour of the playhead the person is actually looking at. Results carry
//! their request's sequence number, so an older frame arriving late is
//! discarded by the caller. The thread ends on `shutdown`/`Drop` (channel
//! slot `stop` + join; a frame in flight finishes first, which is bounded by
//! the preview size).

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use editroom_project::{Clip, ClipKind, Project};
use editroom_render::{
    CaptionOverlay, Compositor, Frame, MediaProvider, RenderSpec, ReverseBufferConfig,
    render_spec_from_project,
};

/// Widest preview frame (the viewer is at most ~1200 pt wide; 640 px keeps a
/// graded frame well under a frame time while still looking sharp).
pub const PREVIEW_MAX_WIDTH: u32 = 640;

/// One compose request.
pub struct PreviewRequest {
    pub seq: u64,
    pub revision: u64,
    /// Fingerprint of the caption overlay (style + blocks): the cached
    /// render is rebuilt when it changes even at the same document revision
    /// (blocks arrive from a background transcription without a project
    /// edit).
    pub caption_key: u64,
    /// The caption overlay to draw over the composed frame, if any.
    pub captions: Option<CaptionOverlay>,
    pub project: Project,
    pub t: f64,
}

/// One compose result, tagged with its request.
pub struct PreviewResult {
    pub seq: u64,
    pub revision: u64,
    pub caption_key: u64,
    pub t: f64,
    pub frame: Result<Frame, String>,
}

struct Slot {
    request: Option<PreviewRequest>,
    stop: bool,
}

/// The worker thread and its latest-only request slot.
pub struct PreviewWorker {
    slot: Arc<(Mutex<Slot>, Condvar)>,
    rx: Receiver<PreviewResult>,
    handle: Option<JoinHandle<()>>,
}

impl PreviewWorker {
    /// Starts the compose thread.
    pub fn new() -> Result<Self, String> {
        let slot = Arc::new((
            Mutex::new(Slot {
                request: None,
                stop: false,
            }),
            Condvar::new(),
        ));
        let (tx, rx) = mpsc::channel::<PreviewResult>();
        let worker_slot = slot.clone();
        let handle = std::thread::Builder::new()
            .name("editroom-preview-compose".into())
            .spawn(move || {
                // Per-revision cached render state: the probed source colours,
                // the compositor (baked LUT/HDR tables, text cache) and the
                // notes already printed. A revision change rebuilds it once;
                // frames of the same revision reuse it.
                let mut cached: Option<CachedRender> = None;
                let mut last_notes: Vec<String> = Vec::new();
                loop {
                    let request = {
                        let (lock, cv) = &*worker_slot;
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        while guard.request.is_none() && !guard.stop {
                            guard = match cv.wait(guard) {
                                Ok(g) => g,
                                Err(poisoned) => poisoned.into_inner(),
                            };
                        }
                        if guard.stop {
                            return;
                        }
                        guard.request.take()
                    };
                    let Some(request) = request else { continue };
                    let frame = compose(
                        &mut cached,
                        &mut last_notes,
                        &request.project,
                        request.revision,
                        request.caption_key,
                        request.captions.as_ref(),
                        request.t,
                    );
                    let result = PreviewResult {
                        seq: request.seq,
                        revision: request.revision,
                        caption_key: request.caption_key,
                        t: request.t,
                        frame,
                    };
                    if tx.send(result).is_err() {
                        return;
                    }
                }
            })
            .map_err(|error| format!("cannot start the preview compositor: {error}"))?;
        Ok(PreviewWorker {
            slot,
            rx,
            handle: Some(handle),
        })
    }

    /// Replaces the pending request (if any) with `request`.
    pub fn submit(&self, request: PreviewRequest) {
        let (lock, cv) = &*self.slot;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.request = Some(request);
        cv.notify_one();
    }

    /// Drains finished frames (never blocks).
    pub fn poll(&self) -> Vec<PreviewResult> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(result) => out.push(result),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        out
    }

    /// Stops the thread and joins it (a compose in flight finishes first).
    pub fn shutdown(&mut self) {
        {
            let (lock, cv) = &*self.slot;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.stop = true;
            guard.request = None;
            cv.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PreviewWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The cached per-revision render state of the preview worker: the
/// compositor and the media provider (its decoders and reversed-clip
/// prefetch buffers) live for one document revision and are dropped when the
/// revision changes.
struct CachedRender {
    revision: u64,
    /// Caption overlay fingerprint the compositor was built for.
    caption_key: u64,
    compositor: Compositor,
    /// Reused for every frame of this revision: keeps per-layer decoders and
    /// decoded reversed-clip frames (in memory only) instead of rebuilding
    /// them per frame.
    provider: MediaProvider,
    /// Revision-level notes (source-colour probe, compositor construction).
    static_notes: Vec<String>,
}

// Builds of the per-revision cached render, on the calling thread (test
// instrumentation only). Thread-local on purpose: a test reads the delta its
// own `compose` calls produce, and the worker threads other tests start (any
// `EditorBackend` whose project needs compositing starts one on `refresh`)
// count on their own thread. A process-wide counter made the cache test read
// those builds too and fail at random. (Plain comment: rustdoc cannot attach
// a doc comment to a macro invocation.)
#[cfg(test)]
thread_local! {
    static CACHED_RENDER_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CACHED_PROVIDER_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Builds (or reuses, when `revision` is unchanged) the preview compositor
/// and media provider for `project`: probes each media file's source colour
/// once per revision (ffprobe spawns are not per frame), then bakes the
/// source-colour cube once process-wide (`SourceColor::bake` cache). The
/// provider prefetches reversed clips into memory (never spills to disk) and
/// is reused across frames of the revision, so a reversed clip is decoded
/// once per revision instead of backward-seeking every frame. Notes are
/// printed to stderr only when the note set changes.
fn compose(
    cached: &mut Option<CachedRender>,
    last_notes: &mut Vec<String>,
    project: &Project,
    revision: u64,
    caption_key: u64,
    captions: Option<&CaptionOverlay>,
    t: f64,
) -> Result<Frame, String> {
    let cache_matches = cached
        .as_ref()
        .is_some_and(|entry| entry.revision == revision && entry.caption_key == caption_key);
    if !cache_matches {
        #[cfg(test)]
        CACHED_RENDER_BUILDS.with(|builds| builds.set(builds.get() + 1));
        let mut spec = render_spec_from_project(project).map_err(|error| error.to_string())?;
        let mut notes = Vec::new();
        if let Some(ffmpeg) = editroom_export::locate_ffmpeg() {
            notes.extend(editroom_render::probe_source_colors(&mut spec, &ffmpeg));
        }
        let mut spec = preview_spec(spec);
        // Captions are drawn on the preview canvas at each frame's timeline
        // time with the project's style (the overlay carries both).
        spec.captions = captions.cloned();
        let compositor = Compositor::new(spec).map_err(|error| error.to_string())?;
        for note in compositor.notes() {
            if !notes.contains(note) {
                notes.push(note.clone());
            }
        }
        // Preview playback: prefetch reversed clips into memory within a
        // budget, never spill to an external disk; over-budget clips record
        // a note and fall back to per-frame backward decoding.
        let provider = MediaProvider::with_reverse_config(None, ReverseBufferConfig::preview());
        #[cfg(test)]
        CACHED_PROVIDER_BUILDS.with(|builds| builds.set(builds.get() + 1));
        // Replacing the entry drops the previous revision's provider (and
        // with it its decoders and prefetched frames).
        *cached = Some(CachedRender {
            revision,
            caption_key,
            compositor,
            provider,
            static_notes: notes,
        });
    }
    let entry = cached.as_mut().expect("cached render just built");
    let CachedRender {
        compositor,
        provider,
        static_notes,
        ..
    } = entry;
    let frame = compositor
        .render_frame(t, provider)
        .map_err(|error| error.to_string())?;
    let mut notes = static_notes.clone();
    for note in provider.notes() {
        if !notes.contains(note) {
            notes.push(note.clone());
        }
    }
    if notes != *last_notes {
        for note in &notes {
            eprintln!("editroom-app: preview note: {note}");
        }
        *last_notes = notes;
    }
    Ok(frame)
}

/// Scales a project-sized spec down to the preview width (even dimensions,
/// same aspect). Layer coordinates are normalised or relative to the frame;
/// text sizes are in 1080-tall units and scale with the frame.
pub fn preview_spec(mut spec: RenderSpec) -> RenderSpec {
    if spec.width > PREVIEW_MAX_WIDTH {
        let scale = f64::from(PREVIEW_MAX_WIDTH) / f64::from(spec.width);
        let even = |v: f64| -> u32 { (((v / 2.0).round()) * 2.0).max(2.0) as u32 };
        spec.width = even(f64::from(spec.width) * scale);
        spec.height = even(f64::from(spec.height) * scale);
    }
    spec
}

/// Scratch buffer for the export when no media is needed.
#[allow(dead_code)]
fn empty_frame() -> Frame {
    Frame::filled(2, 2, editroom_render::Rgba::BLACK)
}

/// Whether the project has anything the plain decoded-frame viewer path
/// cannot show (and therefore needs the compositor): a non-neutral grade or
/// LUT, a transition, a title or solid, a freeze frame, reversed or ramped
/// or non-1× speed, fades, a transform/blend, or stacked video tracks.
pub fn project_needs_compositing(project: &Project) -> bool {
    // Captions are drawn by the compositor over the picture (the decoded
    // frame path cannot show them). Found from the track's presence alone,
    // not from the async transcript blocks, so the mode is stable per
    // document revision and captions appear as soon as their blocks load.
    if project.captions.is_some() {
        return true;
    }
    if project.video_tracks.len() > 1 {
        // A clip on a higher video track composites over the tracks below it.
        let higher = project.video_tracks.iter().skip(1).map(|t| t.id);
        for track in higher {
            if project
                .clips
                .iter()
                .any(|clip| clip.track_id == track && clip.kind != ClipKind::Audio)
            {
                return true;
            }
        }
    }
    let mut visual: Vec<&Clip> = Vec::new();
    for clip in &project.clips {
        if clip.kind == ClipKind::Audio {
            continue;
        }
        visual.push(clip);
        if clip.kind == ClipKind::Text || clip.kind == ClipKind::Solid {
            return true;
        }
        if clip.grade.as_ref().is_some_and(|g| g.is_graded()) {
            return true;
        }
        if clip.transition_in.is_some() {
            return true;
        }
        if clip.is_freeze() || clip.is_reversed() {
            return true;
        }
        if clip.ramp.is_some() || (clip.speed - 1.0).abs() > 1e-6 {
            return true;
        }
        if clip.fade_in > 0.0 || clip.fade_out > 0.0 {
            return true;
        }
        if clip
            .transform
            .as_ref()
            .is_some_and(|t| (t.scale - 1.0).abs() > 1e-6 || t.x.abs() > 1e-6 || t.y.abs() > 1e-6)
        {
            return true;
        }
        if clip.blend.as_ref().is_some_and(|b| b.on) {
            return true;
        }
        if !clip.other.is_empty() {
            // Unknown pass-through fields may carry effects (grade/text/
            // transform/transitionIn in older documents); composite to be
            // safe.
            return true;
        }
    }
    // Overlapping visual clips on the same track (a dissolve/overlay layout
    // created outside the normal edit verbs).
    for i in 0..visual.len() {
        for j in (i + 1)..visual.len() {
            let (a, b) = (visual[i], visual[j]);
            if (a.start - b.end()).abs() < 1e-9 || (b.start - a.end()).abs() < 1e-9 {
                continue;
            }
            if a.start < b.end() && b.start < a.end() {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_spec_scales_wide_frames_to_the_cap_and_keeps_aspect() {
        let spec = RenderSpec::new(1920, 1080, 30.0);
        let scaled = preview_spec(spec);
        assert_eq!(scaled.width, 640);
        assert_eq!(scaled.height, 360);
        // Small frames stay as they are.
        let small = preview_spec(RenderSpec::new(320, 240, 30.0));
        assert_eq!((small.width, small.height), (320, 240));
    }

    #[test]
    fn a_plain_project_keeps_the_decoded_frame_path() {
        let mut project = Project::new(1920, 1080, 30.0);
        assert!(!project_needs_compositing(&project));
        // A graded clip needs the compositor.
        let track = project.video_tracks[0].id;
        let clip = Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: track,
            kind: ClipKind::Video,
            start: 0.0,
            duration: 1.0,
            ..Clip::default()
        };
        project.clips.push(clip);
        assert!(!project_needs_compositing(&project));
        project.clips[0].grade = Some(editroom_project::ColorGrade {
            exposure: 0.5,
            ..Default::default()
        });
        assert!(project_needs_compositing(&project));
    }

    #[test]
    fn transitions_text_freeze_reverse_and_fades_need_the_compositor() {
        let base = || {
            let mut project = Project::new(1920, 1080, 30.0);
            let track = project.video_tracks[0].id;
            project.clips.push(Clip {
                id: editroom_project::Marker::new(0.0, "").id,
                track_id: track,
                kind: ClipKind::Video,
                start: 0.0,
                duration: 2.0,
                ..Clip::default()
            });
            project
        };
        let mut p = base();
        p.clips[0].transition_in = Some(editroom_project::Transition::default());
        assert!(project_needs_compositing(&p));
        let mut p = base();
        p.clips[0].kind = ClipKind::Text;
        assert!(project_needs_compositing(&p));
        let mut p = base();
        p.clips[0].freeze = Some(true);
        assert!(project_needs_compositing(&p));
        let mut p = base();
        p.clips[0].reversed = Some(true);
        assert!(project_needs_compositing(&p));
        let mut p = base();
        p.clips[0].fade_in = 0.5;
        assert!(project_needs_compositing(&p));
        let mut p = base();
        p.clips[0].speed = 2.0;
        assert!(project_needs_compositing(&p));
        // A switched-off grade does not change the picture.
        let mut p = base();
        p.clips[0].grade = Some(editroom_project::ColorGrade {
            exposure: 1.0,
            off: true,
            ..Default::default()
        });
        assert!(!project_needs_compositing(&p));
    }

    #[test]
    fn compose_reuses_the_cached_render_for_one_revision_and_rebuilds_on_a_new_one() {
        // This thread's builds only: worker threads other tests start in
        // parallel compose on their own thread and must not count here.
        let builds = || CACHED_RENDER_BUILDS.with(|builds| builds.get());
        let project = Project::new(320, 180, 30.0);
        let mut cached = None;
        let mut notes = Vec::new();
        let before = builds();
        let a = compose(&mut cached, &mut notes, &project, 7, 0, None, 0.0).expect("frame a");
        let b = compose(&mut cached, &mut notes, &project, 7, 0, None, 0.1).expect("frame b");
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert_eq!(
            builds() - before,
            1,
            "one compositor/probe build for two frames of the same revision"
        );
        let _ = compose(&mut cached, &mut notes, &project, 8, 0, None, 0.0).expect("frame c");
        assert_eq!(builds() - before, 2, "a new revision rebuilds once");
    }

    #[test]
    fn compose_reuses_one_memory_only_provider_per_revision_and_drops_it_on_change() {
        let provider_builds = || CACHED_PROVIDER_BUILDS.with(|builds| builds.get());
        let project = Project::new(320, 180, 30.0);
        let mut cached = None;
        let mut notes = Vec::new();
        let before = provider_builds();
        let _ = compose(&mut cached, &mut notes, &project, 11, 0, None, 0.0).expect("frame a");
        let config = cached
            .as_ref()
            .expect("cached")
            .provider
            .reverse_config()
            .clone();
        assert_eq!(
            config,
            ReverseBufferConfig::preview(),
            "preview uses the in-memory prefetch budget"
        );
        assert!(config.spill_dir.is_none(), "preview never spills to disk");
        assert!(
            config.max_memory_bytes > 0,
            "preview prefetches within budget"
        );
        let _ = compose(&mut cached, &mut notes, &project, 11, 0, None, 0.1).expect("frame b");
        let _ = compose(&mut cached, &mut notes, &project, 11, 0, None, 0.2).expect("frame c");
        assert_eq!(
            provider_builds() - before,
            1,
            "three frames of one revision reuse a single provider"
        );
        // A revision change rebuilds (and drops the old provider/store).
        let _ = compose(&mut cached, &mut notes, &project, 12, 0, None, 0.0).expect("frame d");
        assert_eq!(
            provider_builds() - before,
            2,
            "a new revision builds a fresh provider"
        );
        assert_eq!(cached.as_ref().expect("cached").revision, 12);
    }
    fn make_ramp_clip(path: &std::path::Path, width: u32, height: u32, fps: u32, seconds: f64) {
        use std::process::Command;
        let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg required");
        let filter = format!(
            "color=c=black:s={width}x{height}:r={fps}:d={seconds:.3},geq=lum='min(235,N*6)':cb=128:cr=128"
        );
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                &filter,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-g",
                &fps.to_string(),
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(path)
            .status()
            .expect("run ffmpeg");
        assert!(status.success(), "fixture encode failed");
    }

    fn reversed_project(
        clip: &std::path::Path,
        width: u32,
        height: u32,
        fps: f64,
        duration: f64,
    ) -> Project {
        let mut project = Project::new(width, height, fps);
        let uuid = editroom_project::Marker::new(0.0, "").id;
        project.assets.push(editroom_project::MediaAsset {
            id: uuid,
            path: clip.to_string_lossy().into_owned(),
            relative_path: None,
            playable_path: None,
            name: "ramp.mp4".into(),
            kind: editroom_project::MediaKind::Video,
            duration,
            width: i64::from(width),
            height: i64::from(height),
            fps,
            has_audio: false,
            bookmark: None,
            other: Default::default(),
        });
        let track_id = project.video_tracks[0].id;
        project.clips.push(Clip {
            id: uuid,
            track_id,
            kind: ClipKind::Video,
            asset_id: Some(uuid),
            start: 0.0,
            duration,
            reversed: Some(true),
            ..Clip::default()
        });
        project
    }

    #[test]
    fn compose_builds_the_reverse_buffer_once_per_revision_for_a_reversed_clip() {
        let dir =
            std::env::temp_dir().join(format!("editroom-preview-reversed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("ramp.mp4");
        make_ramp_clip(&clip, 64, 64, 10, 2.0);
        let project = reversed_project(&clip, 64, 64, 10.0, 2.0);
        let builds = || CACHED_RENDER_BUILDS.with(|b| b.get());
        let before = builds();
        let mut cached = None;
        let mut notes = Vec::new();
        // Reversed: timeline 0.1 shows source 1.9 (bright), 1.9 shows 0.1 (dark).
        let first = compose(&mut cached, &mut notes, &project, 21, 0, None, 0.1).expect("frame a");
        let second = compose(&mut cached, &mut notes, &project, 21, 0, None, 1.9).expect("frame b");
        assert!(
            first.get(32, 32).r > second.get(32, 32).r + 0.2,
            "reversed order: {:.3} vs {:.3}",
            first.get(32, 32).r,
            second.get(32, 32).r
        );
        let entry = cached.as_ref().expect("cached");
        assert_eq!(
            entry.provider.reverse_builds(),
            1,
            "two frames of one revision build the reversed-clip store once"
        );
        assert!(
            !entry
                .provider
                .notes()
                .iter()
                .any(|n| n.contains("reverse buffer unavailable")),
            "within budget: {:?}",
            entry.provider.notes()
        );
        assert_eq!(builds() - before, 1, "one cached render for the revision");
        // A new revision drops the provider and builds a fresh store.
        let rebuilt =
            compose(&mut cached, &mut notes, &project, 22, 0, None, 0.1).expect("frame c");
        assert!(rebuilt.get(32, 32).r > 0.2);
        assert_eq!(builds() - before, 2, "revision change rebuilds");
        assert_eq!(
            cached.as_ref().expect("cached").provider.reverse_builds(),
            1,
            "the new revision's provider builds its own store once"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compose_over_budget_reversed_clip_records_the_fallback_note_and_still_renders() {
        let dir = std::env::temp_dir().join(format!(
            "editroom-preview-overbudget-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let clip = dir.join("big.mp4");
        // 1080p: one BGRA frame is 8,294,400 bytes; the 128 MiB preview
        // budget fits 16 frames, so a 1 s 30 fps clip exceeds it.
        make_ramp_clip(&clip, 1920, 1080, 30, 1.0);
        let project = reversed_project(&clip, 1920, 1080, 30.0, 1.0);
        let mut cached = None;
        let mut notes = Vec::new();
        let frame = compose(&mut cached, &mut notes, &project, 31, 0, None, 0.1).expect("frame");
        assert_eq!((frame.width, frame.height), (640, 360));
        let entry = cached.as_ref().expect("cached");
        assert_eq!(
            entry.provider.reverse_builds(),
            1,
            "the over-budget store build is attempted"
        );
        assert!(
            entry
                .provider
                .notes()
                .iter()
                .any(|n| n.contains("reverse buffer unavailable") && n.contains("memory budget")),
            "over-budget fallback note: {:?}",
            entry.provider.notes()
        );
        assert!(
            entry.provider.reverse_config().spill_dir.is_none(),
            "preview never spills"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    fn caption_overlay_fixture() -> CaptionOverlay {
        use editroom_project::captions::{CaptionBlock, CaptionStyle, CaptionWord};
        CaptionOverlay {
            style: CaptionStyle {
                size: 90.0,
                outline: false,
                highlight: false,
                text_color: editroom_project::Rgba {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                ..CaptionStyle::default()
            },
            blocks: vec![CaptionBlock {
                clip_id: editroom_project::Marker::new(0.0, "").id,
                asset_id: editroom_project::Marker::new(0.0, "").id,
                start: 0.0,
                end: 1.0,
                words: vec![CaptionWord {
                    start: 0.0,
                    end: 1.0,
                    text: "Hi".into(),
                    source: 0.0,
                    covers: vec![0.0],
                }],
            }],
        }
    }

    fn bright_pixel_count(frame: &Frame) -> usize {
        let mut n = 0;
        for y in 0..frame.height {
            for x in 0..frame.width {
                let p = frame.get(x, y);
                if p.r > 0.5 && p.g > 0.5 && p.b > 0.5 {
                    n += 1;
                }
            }
        }
        n
    }

    #[test]
    fn a_caption_track_puts_a_plain_project_in_composed_mode() {
        let mut project = Project::new(1920, 1080, 30.0);
        assert!(!project_needs_compositing(&project));
        project.captions = Some(editroom_project::CaptionTrack::default());
        assert!(
            project_needs_compositing(&project),
            "captions need the compositor even on a plain video timeline"
        );
    }

    #[test]
    fn compose_draws_captions_from_transcript_blocks_and_hides_none() {
        // A caption project with transcript words -> CaptionLayout::blocks
        // -> CaptionOverlay injected into the preview worker compose: the
        // composed frame carries the caption pixels only while it is shown.
        use editroom_project::captions::{CaptionLayout, CaptionTrack, TranscriptWord};
        use editroom_project::{CaptionStyle, Clip, ClipKind, MediaAsset, MediaKind};
        let mut project = Project::new(320, 180, 10.0);
        let asset_id = editroom_project::Marker::new(0.0, "").id;
        project.assets.push(MediaAsset {
            id: asset_id,
            path: "/m/voice.wav".into(),
            relative_path: None,
            playable_path: None,
            name: "voice".into(),
            kind: MediaKind::Audio,
            duration: 2.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let track = project.audio_tracks[0].id;
        project.clips.push(Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: track,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: 0.0,
            duration: 2.0,
            captioned: Some(true),
            ..Clip::default()
        });
        project.captions = Some(CaptionTrack {
            hidden: false,
            style: CaptionStyle {
                size: 90.0,
                outline: false,
                highlight: false,
                ..CaptionStyle::default()
            },
            other: Default::default(),
        });
        let words = vec![TranscriptWord {
            start: 0.0,
            end: 0.8,
            text: "Hello".into(),
        }];
        let blocks = CaptionLayout::blocks(&project, &|id| {
            if id == asset_id {
                Some(words.clone())
            } else {
                None
            }
        });
        assert_eq!(blocks.len(), 1);
        let overlay = editroom_render::caption_overlay(&project, blocks.clone());
        assert!(overlay.is_some());
        let mut cached = None;
        let mut notes = Vec::new();
        let before_builds = CACHED_RENDER_BUILDS.with(|b| b.get());
        // Before the transcript words arrive (the overlay is absent) the same
        // revision renders plain black.
        let waiting =
            compose(&mut cached, &mut notes, &project, 100, 0, None, 0.1).expect("waiting frame");
        assert_eq!(bright_pixel_count(&waiting), 0);
        // The blocks arrive without a project edit (same revision) under a
        // new caption key: the cache rebuilds and the caption is drawn.
        let with_captions = compose(
            &mut cached,
            &mut notes,
            &project,
            100,
            42,
            overlay.as_ref(),
            0.1,
        )
        .expect("captioned frame");
        assert!(
            bright_pixel_count(&with_captions) > 20,
            "caption pixels: {}",
            bright_pixel_count(&with_captions)
        );
        // Hiding the caption track (the project's hidden flag) yields no
        // overlay and removes the caption pixels at once.
        let mut hidden = project.clone();
        hidden.captions.as_mut().unwrap().hidden = true;
        let hidden_overlay = editroom_render::caption_overlay(&hidden, blocks);
        assert!(hidden_overlay.is_none());
        let plain =
            compose(&mut cached, &mut notes, &hidden, 100, 0, None, 0.1).expect("hidden frame");
        assert_eq!(bright_pixel_count(&plain), 0);
        assert_eq!(
            CACHED_RENDER_BUILDS.with(|b| b.get()) - before_builds,
            3,
            "the caption key is part of the cached render key"
        );
    }

    #[test]
    fn compose_restyles_captions_when_their_key_or_style_changes() {
        let project = Project::new(320, 180, 10.0);
        let mut overlay = caption_overlay_fixture();
        let key = 7u64;
        let mut cached = None;
        let mut notes = Vec::new();
        let first = compose(
            &mut cached,
            &mut notes,
            &project,
            200,
            key,
            Some(&overlay),
            0.1,
        )
        .expect("first frame");
        let first_bright = bright_pixel_count(&first);
        assert!(first_bright > 20);
        // A different colour changes the rendered pixels and the cache key.
        overlay.style.text_color = editroom_project::Rgba {
            r: 1.0,
            g: 0.2,
            b: 0.2,
            a: 1.0,
        };
        let key2 = 8u64;
        assert_ne!(key, key2);
        let second = compose(
            &mut cached,
            &mut notes,
            &project,
            200,
            key2,
            Some(&overlay),
            0.1,
        )
        .expect("restyled frame");
        assert!(
            second
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[2] > 200 && p[1] < 100 && p[0] < 100),
            "the restyled caption pixels are red-ish"
        );
    }
}
