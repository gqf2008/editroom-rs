//! The real backend: the demo project (`demo.rs`) decoded through
//! `editroom-media`. Pictures are real — library thumbnails, filmstrip
//! frames, waveforms and the viewer frame all come from the files.
//!
//! Decoding happens on a background thread (asset durations/thumbnails/
//! filmstrips/waveforms once, then the viewer frame on demand as the playhead
//! moves); `snapshot()` only reads what is ready. Nothing on the UI thread
//! touches the filesystem. The capture loop waits for `ready`, which is true
//! only once the general pass and the viewer frame for the current playhead
//! have both settled.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use gpui::RenderImage;

use editroom_media::{BgraFrame, filmstrip, thumbnail, waveform};

use super::Backend;
use super::demo::{self, DEMO_ASSETS, DEMO_CLIPS, DEMO_DURATION, DEMO_TRACKS, DemoClip};
use crate::view_model::{
    ClipId, ClipKind, ClipView, InspectorState, LibraryItemView, MarkerView, TrackKind, TrackView,
    TransportState, Waveform, WorkspaceView,
};

/// A filmstrip for one clip: its frames at the clip's row height plus the
/// frame width in points.
#[derive(Clone)]
struct Filmstrip {
    frames: Vec<Arc<RenderImage>>,
    tile_w: f32,
}

/// Everything the decode thread produces, indexed by demo-clip order.
#[derive(Default)]
struct Decoded {
    thumbs: Vec<Option<Arc<RenderImage>>>,
    strips: Vec<Option<Filmstrip>>,
    waves: Vec<Option<Arc<Waveform>>>,
    music_wave: Option<Arc<Waveform>>,
    /// Library asset durations in seconds, probed on the decode thread.
    durations: Vec<f64>,
    viewer: Option<Arc<RenderImage>>,
}

/// What the viewer should show at a playhead: the picture clip (highest
/// video track under the playhead that has real media), its source time, and
/// any title text burned over it.
#[derive(Clone, Debug, PartialEq)]
struct ViewerTarget {
    clip: Option<usize>,
    source_time: f64,
    overlay: Option<String>,
}

/// A viewer decode request sent to the background worker.
struct ViewerRequest {
    seq: u64,
    target: ViewerTarget,
}

struct DecodedHandle {
    data: Mutex<Decoded>,
    /// The one-off decodes (durations, thumbnails, filmstrips, waveforms).
    general_ready: AtomicBool,
    /// Number of decode failures logged so far (never reset).
    failures: AtomicUsize,
    /// Generation of the most recent viewer request.
    viewer_requested: AtomicU64,
    /// Generation of the viewer frame currently in `data.viewer`.
    viewer_done: AtomicU64,
}

/// The real implementation of `Backend` over the demo project.
pub struct RealBackend {
    decoded: Arc<DecodedHandle>,
    requests: Mutex<Option<mpsc::Sender<ViewerRequest>>>,
    worker: Option<thread::JoinHandle<()>>,
    playhead: f64,
    fps: f64,
    next_seq: u64,
}

impl RealBackend {
    /// Spawns the decode thread and returns the backend immediately.
    pub fn new() -> Self {
        let decoded = Arc::new(DecodedHandle {
            data: Mutex::new(Decoded::default()),
            general_ready: AtomicBool::new(false),
            failures: AtomicUsize::new(0),
            viewer_requested: AtomicU64::new(1),
            viewer_done: AtomicU64::new(0),
        });
        let (sender, receiver) = mpsc::channel::<ViewerRequest>();
        let handle = decoded.clone();
        let worker = thread::Builder::new()
            .name("ui-decode".into())
            .spawn(move || decode_worker(handle, receiver))
            .expect("spawn ui-decode thread");

        let mut backend = Self {
            decoded,
            requests: Mutex::new(Some(sender)),
            worker: Some(worker),
            playhead: 0.0,
            fps: 24.0,
            next_seq: 1,
        };
        backend.request_viewer();
        backend
    }

    /// Asks the worker to decode the viewer frame for the current playhead
    /// (the worker keeps only the newest request).
    fn request_viewer(&mut self) {
        self.next_seq = self.next_seq.wrapping_add(1).max(2);
        let seq = self.next_seq;
        let target = viewer_target(&DEMO_CLIPS, self.playhead);
        self.decoded.viewer_requested.store(seq, Ordering::Release);
        if let Ok(guard) = self.requests.lock()
            && let Some(sender) = guard.as_ref()
            && sender.send(ViewerRequest { seq, target }).is_err()
        {
            eprintln!("editroom-app: viewer decode worker is gone; viewer stays at the last frame");
        }
    }

    /// Stops the background decode thread (closes the request channel and
    /// joins it). Called before the capture path exits the process.
    pub fn shutdown(&mut self) {
        if let Ok(mut guard) = self.requests.lock() {
            guard.take();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for RealBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Backend for RealBackend {
    fn snapshot(&mut self) -> WorkspaceView {
        let data = self.decoded.data.lock().expect("decode lock");
        let general_ready = self.decoded.general_ready.load(Ordering::Acquire);
        let viewer_requested = self.decoded.viewer_requested.load(Ordering::Acquire);
        let viewer_done = self.decoded.viewer_done.load(Ordering::Acquire);
        let ready = general_ready && viewer_done >= viewer_requested;
        let failures = self.decoded.failures.load(Ordering::Relaxed);
        build_view(self.playhead, self.fps, &data, ready, failures)
    }

    fn seek(&mut self, to: f64) {
        self.playhead = to.clamp(0.0, DEMO_DURATION);
        self.request_viewer();
    }

    fn shutdown(&mut self) {
        RealBackend::shutdown(self);
    }
}

/// The pure half of `snapshot()`: turns a playhead, the decode caches and the
/// readiness/failure counters into the whole view model.
fn build_view(
    playhead: f64,
    fps: f64,
    data: &Decoded,
    ready: bool,
    decode_failures: usize,
) -> WorkspaceView {
    let library = DEMO_ASSETS
        .iter()
        .enumerate()
        .map(|(i, asset)| LibraryItemView {
            id: i as u64,
            name: display_name(asset),
            duration: data.durations.get(i).copied().unwrap_or(0.0),
            width: 0,
            height: 0,
            audio_only: asset.audio_only,
            offline: false,
            selected: false,
            thumb: data.thumbs.get(i).cloned().flatten(),
            scrub: None,
        })
        .collect();

    // Clip ids: the demo clips in order, each followed by its linked A1
    // twin; the music bed last. The first V1 clip and its twin start out
    // selected, like the screenshot's linked selection.
    let mut clips: Vec<ClipView> = Vec::new();
    let mut next_id: ClipId = 0;
    for (i, entry) in DEMO_CLIPS.iter().enumerate() {
        let strip = data.strips.get(i).cloned().flatten();
        let wave = data.waves.get(i).cloned().flatten();
        let video = clip_view(entry, next_id, strip, wave, None);
        let video_id = next_id;
        clips.push(video);
        next_id += 1;
        if entry.linked {
            let gain = demo::a1_gain_db(next_id as usize % 7);
            let twin = linked_audio_entry(entry, gain);
            let wave = data.waves.get(i).cloned().flatten();
            let twin_view = clip_view(&twin, next_id, None, wave, Some(video_id));
            clips.push(twin_view);
            next_id += 1;
        }
    }
    let music_wave = data.music_wave.clone();
    let music = clip_view(&demo::MUSIC_CLIP, next_id, None, music_wave, None);
    clips.push(music);

    // The screenshot's linked selection: the first V1 clip and its sound.
    for clip in &mut clips {
        clip.selected = clip.name == "nyc-trip-1" && (clip.track == 1 || clip.track == 2);
    }

    let tracks: Vec<TrackView> = DEMO_TRACKS
        .iter()
        .enumerate()
        .map(|(i, t)| TrackView {
            id: i as u64,
            kind: if t.audio {
                TrackKind::Audio
            } else {
                TrackKind::Video
            },
            label: t.label.into(),
            hidden: false,
            locked: false,
            muted: false,
            solo: t.solo,
            gain_db: t.gain_db,
            ducks_under: false,
        })
        .collect();

    let selected = clips.iter().find(|c| c.selected);
    let target = viewer_target(&DEMO_CLIPS, playhead);
    let inspector = inspector_state(selected, &clips);

    WorkspaceView {
        project_name: "nyc-trip-1".into(),
        saved: true,
        editable: false,
        empty: false,
        ready,
        decode_failures,
        library,
        timeline: crate::view_model::TimelineView {
            tracks,
            clips,
            markers: Vec::<MarkerView>::new(),
            duration: DEMO_DURATION,
        },
        transport: TransportState {
            position: playhead,
            duration: DEMO_DURATION,
            fps,
            playing: false,
            frame: data.viewer.clone(),
            overlay_text: target.overlay,
            loop_on: false,
        },
        inspector,
        export: None,
        status: None,
    }
}

/// The inspector's state from the selected clip(s): its own real fade values,
/// the linked audio clip's fades for the AUDIO FADE rows, and the empty
/// selection state when nothing is selected.
fn inspector_state(selected: Option<&ClipView>, clips: &[ClipView]) -> InspectorState {
    let (video_clip, audio_clip) = match selected {
        None => (None, None),
        Some(c) if c.kind == ClipKind::Audio => {
            let video = c.linked.and_then(|id| clips.iter().find(|o| o.id == id));
            (video, Some(c))
        }
        Some(c) => {
            let audio = clips.iter().find(|o| o.linked == Some(c.id));
            (Some(c), audio)
        }
    };
    let track_label = selected
        .map(|c| {
            DEMO_TRACKS
                .get(c.track)
                .map(|t| t.label.to_string())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    InspectorState {
        clip_name: selected
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "Sequence".into()),
        header_kind: selected.map(|c| c.kind).unwrap_or(ClipKind::Video),
        track_label,
        range_start: selected.map(|c| c.start).unwrap_or(0.0),
        range_end: selected.map(|c| c.start + c.duration).unwrap_or(0.0),
        speed_percent: 100,
        gain_db: selected.map(|c| c.gain_db).unwrap_or(0.0),
        speed_needle: 0.5,
        gain_needle: 0.5,
        scale: 100,
        x: 0,
        y: 0,
        wheel_shadows: (0.5, 0.5),
        wheel_mid: (0.5, 0.5),
        wheel_highlights: (0.5, 0.5),
        has_transition_dot: false,
        selection_empty: selected.is_none(),
        fade_in: video_clip.map(|c| c.fade_in).unwrap_or(0.0),
        fade_out: video_clip.map(|c| c.fade_out).unwrap_or(0.0),
        audio_fade_in: audio_clip.map(|c| c.fade_in).unwrap_or(0.0),
        audio_fade_out: audio_clip.map(|c| c.fade_out).unwrap_or(0.0),
        grade_exposure: 0.0,
    }
}

/// Which clip (and source time) the viewer shows at `playhead`, and the
/// title text burned over it. The picture is the first video clip under the
/// playhead in draw order (V2 before V1) that has real media; a text clip
/// only contributes its overlay while it covers the playhead.
fn viewer_target(clips: &[DemoClip], playhead: f64) -> ViewerTarget {
    let mut picture: Option<(usize, f64)> = None;
    let mut overlay: Option<String> = None;
    for (index, clip) in clips.iter().enumerate() {
        let covers = playhead >= clip.start && playhead < clip.start + clip.duration;
        if !covers {
            continue;
        }
        if let Some(text) = clip.text {
            if overlay.is_none() {
                overlay = Some(text.to_string());
            }
            continue;
        }
        if picture.is_none() && clip.track < 2 && !clip.offline && clip.asset.is_some() {
            let source_time = (clip.source_start + (playhead - clip.start)).max(0.0);
            picture = Some((index, source_time));
        }
    }
    ViewerTarget {
        clip: picture.map(|(index, _)| index),
        source_time: picture.map(|(_, time)| time).unwrap_or(0.0),
        overlay,
    }
}

/// Builds the view model of one demo clip, wiring whatever the decode caches
/// have for it.
fn clip_view(
    entry: &DemoClip,
    id: ClipId,
    strip: Option<Filmstrip>,
    wave: Option<Arc<Waveform>>,
    linked: Option<ClipId>,
) -> ClipView {
    // A1 twins and the music bed are audio tracks even when the linked file
    // also has video; a text entry is a title.
    let kind = if entry.track >= 2 {
        ClipKind::Audio
    } else if entry.text.is_some() {
        ClipKind::Text
    } else {
        ClipKind::Video
    };
    let tile_w = strip
        .as_ref()
        .map(|s| s.tile_w)
        .unwrap_or(48.0 * 16.0 / 9.0);
    ClipView {
        id,
        track: entry.track,
        kind,
        name: entry.name.into(),
        note: None,
        start: entry.start,
        duration: entry.duration,
        speed_percent: entry.speed_percent,
        selected: false,
        linked,
        source: entry.asset.map(|i| i as u64),
        film_tiles: strip.map(|s| s.frames.into()),
        tile_w,
        waveform: wave.map(|w| window_waveform(&w, entry)),
        title_text: entry.text.map(Into::into),
        gain_db: entry.gain_db,
        fade_in: entry.fade_in,
        fade_out: entry.fade_out,
        offline: entry.offline,
        graded: entry.graded,
        transition_in: entry.transition_in,
    }
}

/// The linked twin of a V1 clip on A1: same times, its own gain.
fn linked_audio_entry(entry: &DemoClip, gain_db: f32) -> DemoClip {
    DemoClip {
        name: entry.name,
        track: 2,
        start: entry.start,
        duration: entry.duration,
        source_start: entry.source_start,
        asset: entry.asset,
        offline: false,
        speed_percent: None,
        gain_db,
        transition_in: None,
        fade_in: entry.fade_in,
        fade_out: entry.fade_out,
        linked: true,
        text: None,
        graded: false,
    }
}

/// Cuts a source waveform down to the clip's window.
fn window_waveform(wave: &Arc<Waveform>, entry: &DemoClip) -> Arc<Waveform> {
    let pps = wave.peaks_per_second.max(1.0);
    let from = (entry.source_start * pps) as usize;
    let to = ((entry.source_start + entry.duration) * pps).ceil() as usize;
    let slice = |v: &[f32]| -> Vec<f32> {
        if from >= v.len() {
            vec![0.0; (entry.duration * pps) as usize]
        } else {
            v[from..to.min(v.len())].to_vec()
        }
    };
    Arc::new(Waveform {
        peaks: slice(&wave.peaks),
        peaks_per_second: wave.peaks_per_second,
    })
}

/// The library shows the file's name without its extension, like the
/// screenshot's "amusment-park".
fn display_name(asset: &demo::DemoAsset) -> String {
    asset
        .path
        .rsplit_once('.')
        .map(|(stem, _)| stem.to_string())
        .unwrap_or_else(|| asset.path.to_string())
}

/// Records one failed decode on stderr (with the path and the reason) and
/// counts it so the capture path can refuse to report success.
fn record_failure(handle: &DecodedHandle, what: &str, path: &Path, error: &editroom_media::Error) {
    handle.failures.fetch_add(1, Ordering::Relaxed);
    eprintln!(
        "editroom-app: decode failed ({what}) {}: {error}",
        path.display()
    );
}

/// Runs one decode call, logging and counting any failure.
fn try_decode<T>(
    handle: &DecodedHandle,
    what: &str,
    path: &Path,
    f: impl FnOnce() -> Result<T, editroom_media::Error>,
) -> Option<T> {
    match f() {
        Ok(value) => Some(value),
        Err(error) => {
            record_failure(handle, what, path, &error);
            None
        }
    }
}

/// The decode thread: one general pass (durations, thumbnails, filmstrips,
/// waveforms) then the viewer-frame requests as the playhead moves.
fn decode_worker(handle: Arc<DecodedHandle>, receiver: mpsc::Receiver<ViewerRequest>) {
    decode_all(&handle);
    while let Ok(first) = receiver.recv() {
        // Keep only the newest request: a stale playhead frame is not worth
        // decoding.
        let mut request = first;
        while let Ok(newer) = receiver.try_recv() {
            request = newer;
        }
        let image = decode_viewer(&handle, &request.target);
        {
            let mut data = handle.data.lock().expect("decode lock");
            data.viewer = image;
        }
        handle.viewer_done.store(request.seq, Ordering::Release);
    }
}

/// Decodes the viewer frame for one target (nothing for gaps, offline and
/// text-only clips).
fn decode_viewer(handle: &DecodedHandle, target: &ViewerTarget) -> Option<Arc<RenderImage>> {
    let index = target.clip?;
    let entry = &DEMO_CLIPS[index];
    let asset = &DEMO_ASSETS[entry.asset?];
    if asset.audio_only {
        return None;
    }
    let path = demo::asset_path(asset);
    let at = demo::secs(target.source_time);
    try_decode(handle, "viewer frame", &path, || thumbnail(&path, at, 1280))
        .map(|frame| into_render_image(handle, &path, frame))
}

/// The whole general decode pass: asset durations for the grid, thumbnails,
/// filmstrips and waveforms per clip. Sets `general_ready` at the end.
fn decode_all(handle: &DecodedHandle) {
    let missing: Vec<PathBuf> = DEMO_ASSETS
        .iter()
        .map(demo::asset_path)
        .filter(|path| !path.is_file())
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "editroom-app: {} demo media file(s) missing under {}; run scripts/gen-demo-media.sh:",
            missing.len(),
            demo::demo_dir().display()
        );
        for path in &missing {
            eprintln!("editroom-app:   missing {}", path.display());
        }
    }

    let durations: Vec<f64> = DEMO_ASSETS
        .iter()
        .map(|asset| {
            let path = demo::asset_path(asset);
            match editroom_media::probe(&path) {
                Ok(info) => info.duration.as_secs_f64(),
                Err(error) => {
                    record_failure(handle, "probe asset duration", &path, &error);
                    0.0
                }
            }
        })
        .collect();

    let thumbs: Vec<Option<Arc<RenderImage>>> = DEMO_ASSETS
        .iter()
        .map(|asset| {
            if asset.audio_only {
                return None;
            }
            let path = demo::asset_path(asset);
            try_decode(handle, "library thumbnail", &path, || {
                thumbnail(&path, Duration::ZERO, 218)
            })
            .map(|frame| into_render_image(handle, &path, frame))
        })
        .collect();

    // Filmstrips and waveforms for the demo clips (the A1 twins reuse their
    // V1 twin's images, so they are decoded once per demo-clip entry).
    let mut strips: Vec<Option<Filmstrip>> = Vec::new();
    let mut waves: Vec<Option<Arc<Waveform>>> = Vec::new();
    for entry in DEMO_CLIPS.iter() {
        let Some(asset_index) = entry.asset else {
            strips.push(None);
            waves.push(None);
            continue;
        };
        let asset = &DEMO_ASSETS[asset_index];
        let path = demo::asset_path(asset);
        let from = demo::secs(entry.source_start);
        let to = demo::secs(entry.source_start + entry.duration);
        if asset.audio_only {
            strips.push(None);
            waves.push(try_decode(handle, "clip waveform", &path, || {
                waveform(&path, from, to, 50).map(audio_wave)
            }));
            continue;
        }
        strips.push(try_decode(handle, "clip filmstrip", &path, || {
            filmstrip(&path, from, to, 8, 96).map(|frames| {
                let first = frames.first();
                let (w0, h0) = (
                    first.map(|f| f.width).unwrap_or(96),
                    first.map(|f| f.height).unwrap_or(54),
                );
                Filmstrip {
                    frames: frames
                        .into_iter()
                        .map(|frame| into_render_image(handle, &path, frame))
                        .collect(),
                    // Frames render 48pt tall; width follows the source.
                    tile_w: 48.0 * w0 as f32 / h0.max(1) as f32,
                }
            })
        }));
        waves.push(try_decode(handle, "clip waveform", &path, || {
            waveform(&path, from, to, 50).map(audio_wave)
        }));
    }

    // The music bed's waveform (the A2 clip is not part of DEMO_CLIPS).
    let music_asset = &DEMO_ASSETS[demo::MUSIC_CLIP.asset.unwrap_or(7)];
    let music_path = demo::asset_path(music_asset);
    let music_wave = try_decode(handle, "music waveform", &music_path, || {
        waveform(
            &music_path,
            demo::secs(demo::MUSIC_CLIP.source_start),
            demo::secs(demo::MUSIC_CLIP.source_start + demo::MUSIC_CLIP.duration),
            50,
        )
        .map(audio_wave)
    });

    {
        let mut data = handle.data.lock().expect("decode lock");
        data.thumbs = thumbs;
        data.strips = strips;
        data.waves = waves;
        data.music_wave = music_wave;
        data.durations = durations;
    }
    handle.general_ready.store(true, Ordering::Release);
}

/// Wraps a crate waveform into the view model's (RMS as the drawn level).
fn audio_wave(w: editroom_media::Waveform) -> Arc<Waveform> {
    Arc::new(Waveform {
        peaks: w.rms,
        peaks_per_second: w.peaks_per_second as f64,
    })
}

/// Converts a decoded frame into a cached `RenderImage`. `BgraFrame` is
/// already in the byte order GPUI's textures expect (BGRA in memory order),
/// so the buffer is handed over untouched. A buffer whose length does not
/// match its dimensions is a decode defect: it is logged (path + shape) and
/// counted instead of silently showing a 1×1 placeholder.
fn into_render_image(handle: &DecodedHandle, path: &Path, frame: BgraFrame) -> Arc<RenderImage> {
    match image::RgbaImage::from_raw(frame.width, frame.height, frame.data) {
        Some(img) => Arc::new(RenderImage::new(vec![image::Frame::new(img)])),
        None => {
            handle.failures.fetch_add(1, Ordering::Relaxed);
            eprintln!(
                "editroom-app: decode failed (frame buffer) {}: {}x{} pixels did not fill the buffer",
                path.display(),
                frame.width,
                frame.height
            );
            Arc::new(RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(1, 1),
            )]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_clip(
        name: &'static str,
        track: usize,
        kind: ClipKind,
        linked: Option<u64>,
    ) -> ClipView {
        ClipView {
            id: if track == 2 { 1 } else { 0 },
            track,
            kind,
            name: name.into(),
            note: None,
            start: 0.0,
            duration: 2.0,
            speed_percent: None,
            selected: false,
            linked,
            source: None,
            film_tiles: None,
            tile_w: 48.0,
            waveform: None,
            title_text: None,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            offline: false,
            graded: false,
            transition_in: None,
        }
    }

    #[test]
    fn window_waveform_slices_the_clip_window() {
        let wave = Arc::new(Waveform {
            peaks: (0..100).map(|i| i as f32).collect(),
            peaks_per_second: 10.0,
        });
        let entry = DemoClip {
            name: "x",
            track: 1,
            start: 0.0,
            duration: 2.0,
            source_start: 0.5,
            asset: Some(0),
            offline: false,
            speed_percent: None,
            gain_db: 0.0,
            transition_in: None,
            fade_in: 0.0,
            fade_out: 0.0,
            linked: false,
            text: None,
            graded: false,
        };
        let cut = window_waveform(&wave, &entry);
        // from = 5, to = ceil(2.5 * 10) = 25.
        assert_eq!(cut.peaks, (5..25).map(|i| i as f32).collect::<Vec<_>>());
        assert_eq!(cut.peaks_per_second, 10.0);

        // A window past the end pads with zeros instead of panicking.
        let late = DemoClip {
            source_start: 20.0,
            duration: 0.5,
            ..entry
        };
        let cut = window_waveform(&wave, &late);
        assert_eq!(cut.peaks, vec![0.0; 5]);
    }

    #[test]
    fn viewer_target_follows_the_playhead_and_overlay() {
        // 1.0 s: first V1 clip, no title.
        let t = viewer_target(&DEMO_CLIPS, 1.0);
        assert_eq!(t.clip, Some(3));
        assert!((t.source_time - 1.0).abs() < 1e-9);
        assert_eq!(t.overlay, None);

        // 5.0 s: V2 B-roll (fence-2) sits over V1 and has real media.
        let t = viewer_target(&DEMO_CLIPS, 5.0);
        assert_eq!(t.clip, Some(0));
        assert!((t.source_time - 3.6).abs() < 1e-9);

        // 15.3 s: the title clip covers the playhead; the picture comes from
        // the V1 clip underneath (beach, 14.7..15.5, source_start 8.0).
        let t = viewer_target(&DEMO_CLIPS, 15.3);
        assert_eq!(t.clip, Some(14));
        assert!((t.source_time - 8.6).abs() < 1e-9);
        assert_eq!(t.overlay.as_deref(), Some("Text: Vlog Intro"));

        // 15.8 s: the V1 clip is the offline hatch (dance-club): no picture,
        // but the title still burns in.
        let t = viewer_target(&DEMO_CLIPS, 15.8);
        assert_eq!(t.clip, None);
        assert_eq!(t.overlay.as_deref(), Some("Text: Vlog Intro"));

        // 17.0 s: kareoke (16.9..17.4, source_start 8.0) is on screen.
        let t = viewer_target(&DEMO_CLIPS, 17.0);
        assert_eq!(t.clip, Some(17));
        assert!((t.source_time - 8.1).abs() < 1e-9);
        assert_eq!(t.overlay.as_deref(), Some("Text: Vlog Intro"));
    }

    #[test]
    fn demo_dir_is_relative_to_the_workspace_root() {
        let dir = demo::demo_dir();
        assert!(dir.ends_with(".media/demo"));
        assert_eq!(dir, demo::repo_root().join(".media").join("demo"));
        // Audio-only assets live one level above the demo dir.
        let music = demo::asset_path(&DEMO_ASSETS[7]);
        assert_eq!(music, demo::repo_root().join(".media").join("music.m4a"));
        let video = demo::asset_path(&DEMO_ASSETS[0]);
        assert_eq!(video, dir.join("dillama-arrival.mp4"));
    }

    #[test]
    fn build_view_maps_tracks_clips_and_inspector() {
        let data = Decoded {
            durations: (0..DEMO_ASSETS.len()).map(|i| 10.0 + i as f64).collect(),
            ..Default::default()
        };
        let view = build_view(1.0, 24.0, &data, true, 0);
        assert!(view.ready);
        assert_eq!(view.decode_failures, 0);

        // Library: names without extensions, real probed durations (the two
        // audio-only items are not 0:00).
        assert_eq!(view.library.len(), DEMO_ASSETS.len());
        assert_eq!(view.library[0].name, "dillama-arrival");
        assert_eq!(view.library[0].duration, 10.0);
        assert!(view.library.iter().all(|item| item.duration > 0.0));
        assert_eq!(view.library[7].duration, 17.0);
        assert!(view.library[7].audio_only);

        // Tracks: one per demo track, distinct ids, labels V2/V1/A1/A2.
        let labels: Vec<&str> = view
            .timeline
            .tracks
            .iter()
            .map(|t| t.label.as_str())
            .collect();
        assert_eq!(labels, ["V2", "V1", "A1", "A2"]);
        let ids: Vec<u64> = view.timeline.tracks.iter().map(|t| t.id).collect();
        assert_eq!(ids, [0, 1, 2, 3]);

        // Inspector: the selected linked pair maps to the V1 label and that
        // clip's real fade data (not a hardcoded 0.20 s).
        assert!(!view.inspector.selection_empty);
        assert_eq!(view.inspector.clip_name, "nyc-trip-1");
        assert_eq!(view.inspector.track_label, "V1");
        assert_eq!(view.inspector.fade_in, 0.0);
        assert_eq!(view.inspector.fade_out, 0.0);
        assert_eq!(view.inspector.audio_fade_in, 0.0);
    }

    #[test]
    fn a1_twins_never_overlap() {
        let data = Decoded::default();
        let view = build_view(0.0, 24.0, &data, false, 0);
        let mut a1: Vec<&ClipView> = view
            .timeline
            .clips
            .iter()
            .filter(|c| c.track == 2)
            .collect();
        a1.sort_by(|a, b| a.start.total_cmp(&b.start));
        for pair in a1.windows(2) {
            assert!(
                pair[0].start + pair[0].duration <= pair[1].start + 1e-9,
                "A1 clips overlap: {} ({}) and {} ({})",
                pair[0].name,
                pair[0].start,
                pair[1].name,
                pair[1].start
            );
        }
        // Only V1 clips spawn twins: the V2 B-roll carries no sound on A1.
        let a1_at_v2 = a1.iter().find(|c| (c.start - 4.4).abs() < 1e-9);
        assert!(a1_at_v2.is_none());
        // Every A1 clip points at a V1 video clip.
        for clip in &a1 {
            let video = view
                .timeline
                .clips
                .iter()
                .find(|c| Some(c.id) == clip.linked)
                .expect("linked video");
            assert_eq!(video.track, 1);
        }
    }

    #[test]
    fn inspector_uses_real_fade_values_and_empty_state() {
        let mut video = test_clip("clip", 1, ClipKind::Video, None);
        video.fade_in = 0.75;
        video.fade_out = 0.25;
        let mut audio = test_clip("clip", 2, ClipKind::Audio, Some(0));
        audio.fade_in = 0.4;
        audio.fade_out = 0.1;
        let clips = vec![video.clone(), audio];

        let state = inspector_state(Some(&video), &clips);
        assert_eq!(state.fade_in, 0.75);
        assert_eq!(state.fade_out, 0.25);
        assert_eq!(state.audio_fade_in, 0.4);
        assert_eq!(state.audio_fade_out, 0.1);
        assert_eq!(state.track_label, "V1");
        assert!(!state.selection_empty);

        // No selection: empty state, zeros, not the clip's values.
        let empty = inspector_state(None, &clips);
        assert!(empty.selection_empty);
        assert_eq!(empty.clip_name, "Sequence");
        assert_eq!(empty.track_label, "");
        assert_eq!(empty.fade_in, 0.0);
        assert_eq!(empty.audio_fade_in, 0.0);
    }
}
