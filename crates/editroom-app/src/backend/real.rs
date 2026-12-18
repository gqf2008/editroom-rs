//! The real backend: the demo project (`demo.rs`) decoded through
//! `editroom-media`. Pictures are real — library thumbnails, filmstrip
//! frames, waveforms and the viewer frame all come from the files.
//!
//! Decoding happens once, on a background thread, into caches of
//! `RenderImage`s; `snapshot()` only reads what is ready, so the window can
//! draw immediately and fill in as decodes land (the capture loop waits for
//! `ready`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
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
struct Decoded {
    thumbs: Vec<Option<Arc<RenderImage>>>,
    strips: Vec<Option<Filmstrip>>,
    waves: Vec<Option<Arc<Waveform>>>,
    music_wave: Option<Arc<Waveform>>,
    viewer: Option<Arc<RenderImage>>,
}

struct DecodedHandle {
    data: Mutex<Decoded>,
    ready: AtomicBool,
}

/// The real implementation of `Backend` over the demo project.
pub struct RealBackend {
    decoded: Arc<DecodedHandle>,
    playhead: f64,
    fps: f64,
}

impl RealBackend {
    /// Probes the demo files, spawns the decode thread and returns the
    /// backend immediately.
    pub fn new() -> Self {
        let decoded = Arc::new(DecodedHandle {
            data: Mutex::new(Decoded {
                thumbs: Vec::new(),
                strips: Vec::new(),
                waves: Vec::new(),
                music_wave: None,
                viewer: None,
            }),
            ready: AtomicBool::new(false),
        });

        let handle = decoded.clone();
        thread::Builder::new()
            .name("ui-decode".into())
            .spawn(move || decode_all(&handle))
            .expect("spawn ui-decode thread");

        Self {
            decoded,
            playhead: 0.0,
            fps: 24.0,
        }
    }
}

impl Backend for RealBackend {
    fn snapshot(&mut self) -> WorkspaceView {
        let data = self.decoded.data.lock().expect("decode lock");
        let ready = self.decoded.ready.load(Ordering::Acquire);

        let library = DEMO_ASSETS
            .iter()
            .enumerate()
            .map(|(i, asset)| LibraryItemView {
                id: i as u64,
                name: display_name(asset),
                duration: asset_duration(i),
                width: 0,
                height: 0,
                audio_only: asset.audio_only,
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
            clip.selected = clip.name == "nyc-trip-1" && clip.track == 1
                || clip.name == "nyc-trip-1" && clip.track == 2;
        }

        let tracks = DEMO_TRACKS
            .iter()
            .map(|t| TrackView {
                id: 0,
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

        let selected = clips.iter().find(|c| c.selected).cloned();
        let selected_clip = selected.as_ref();
        let overlay = clips
            .iter()
            .find(|c| {
                c.title_text.is_some()
                    && self.playhead >= c.start
                    && self.playhead < c.start + c.duration
            })
            .and_then(|c| c.title_text.clone());

        WorkspaceView {
            project_name: "nyc-trip-1".into(),
            saved: true,
            empty: false,
            ready,
            library,
            timeline: crate::view_model::TimelineView {
                tracks,
                clips,
                markers: Vec::<MarkerView>::new(),
                duration: DEMO_DURATION,
            },
            transport: TransportState {
                position: self.playhead,
                duration: DEMO_DURATION,
                fps: self.fps,
                playing: false,
                frame: data.viewer.clone(),
                overlay_text: overlay,
                loop_on: false,
            },
            inspector: InspectorState {
                clip_name: selected_clip
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| "nyc-trip-1".into()),
                header_kind: selected_clip.map(|c| c.kind).unwrap_or(ClipKind::Video),
                track_label: selected_clip
                    .map(|c| format!("V{}", c.track + 1))
                    .unwrap_or_default(),
                range_start: selected_clip.map(|c| c.start).unwrap_or(0.0),
                range_end: selected_clip.map(|c| c.start + c.duration).unwrap_or(0.0),
                speed_percent: 100,
                gain_db: selected_clip.map(|c| c.gain_db).unwrap_or(0.0),
                speed_needle: 0.5,
                gain_needle: 0.5,
                scale: 100,
                x: 0,
                y: 0,
                wheel_shadows: (0.5, 0.5),
                wheel_mid: (0.5, 0.5),
                wheel_highlights: (0.5, 0.5),
                has_transition_dot: false,
                selection_empty: false,
                fade_in: selected_clip.map(|c| c.fade_in).unwrap_or(0.0),
                fade_out: selected_clip.map(|c| c.fade_out).unwrap_or(0.0),
                grade_exposure: 0.0,
            },
        }
    }

    fn seek(&mut self, to: f64) {
        self.playhead = to.clamp(0.0, DEMO_DURATION);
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

/// The library's duration readout per asset (probed once, cached).
fn asset_duration(index: usize) -> f64 {
    static DURATIONS: OnceLock<Vec<f64>> = OnceLock::new();
    let durations = DURATIONS.get_or_init(|| {
        DEMO_ASSETS
            .iter()
            .map(|asset| {
                editroom_media::probe(&asset_path(asset))
                    .map(|info| info.duration.as_secs_f64())
                    .unwrap_or(0.0)
            })
            .collect()
    });
    durations.get(index).copied().unwrap_or(0.0)
}

/// Absolute path of a demo asset.
fn asset_path(asset: &demo::DemoAsset) -> PathBuf {
    demo::demo_dir().join(asset.path)
}

use std::path::PathBuf;

/// The whole decode pass: thumbnails for the grid, filmstrips and waveforms
/// per clip, the viewer frame at the playhead. Sets `ready` at the end.
fn decode_all(handle: &DecodedHandle) {
    let dir = demo::demo_dir();
    let media_path = |asset: &demo::DemoAsset| -> PathBuf {
        if asset.audio_only {
            dir.parent().unwrap_or(dir.as_path()).join(asset.path)
        } else {
            dir.join(asset.path)
        }
    };

    let thumbs: Vec<Option<Arc<RenderImage>>> = DEMO_ASSETS
        .iter()
        .map(|asset| {
            if asset.audio_only {
                return None;
            }
            decode_opt(|| thumbnail(&media_path(asset), Duration::ZERO, 218)).map(into_render_image)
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
        let path = media_path(asset);
        let from = demo::secs(entry.source_start);
        let to = demo::secs(entry.source_start + entry.duration);
        if asset.audio_only {
            strips.push(None);
            waves.push(decode_opt(|| waveform(&path, from, to, 50).map(audio_wave)));
            continue;
        }
        strips.push(decode_opt(|| {
            filmstrip(&path, from, to, 8, 96).map(|frames| {
                let first = frames.first();
                let (w0, h0) = (
                    first.map(|f| f.width).unwrap_or(96),
                    first.map(|f| f.height).unwrap_or(54),
                );
                Filmstrip {
                    frames: frames.into_iter().map(into_render_image).collect(),
                    // Frames render 48pt tall; width follows the source.
                    tile_w: 48.0 * w0 as f32 / h0.max(1) as f32,
                }
            })
        }));
        waves.push(decode_opt(|| waveform(&path, from, to, 50).map(audio_wave)));
    }

    // The music bed's waveform (the A2 clip is not part of DEMO_CLIPS).
    let music_path = media_path(&DEMO_ASSETS[demo::MUSIC_CLIP.asset.unwrap_or(7)]);
    let music_wave = decode_opt(|| {
        waveform(
            &music_path,
            demo::secs(demo::MUSIC_CLIP.source_start),
            demo::secs(demo::MUSIC_CLIP.source_start + demo::MUSIC_CLIP.duration),
            50,
        )
        .map(audio_wave)
    });

    // The viewer frame: the clip under the playhead (0 → the first V1 clip).
    let first = &DEMO_CLIPS[3];
    let viewer = first.asset.and_then(|i| {
        if DEMO_ASSETS[i].audio_only {
            None
        } else {
            decode_opt(|| {
                thumbnail(
                    &media_path(&DEMO_ASSETS[i]),
                    demo::secs(first.source_start),
                    1280,
                )
            })
            .map(into_render_image)
        }
    });

    {
        let mut data = handle.data.lock().expect("decode lock");
        data.thumbs = thumbs;
        data.strips = strips;
        data.waves = waves;
        data.music_wave = music_wave;
        data.viewer = viewer;
    }
    handle.ready.store(true, Ordering::Release);
}

/// Wraps a crate waveform into the view model's (RMS as the drawn level).
fn audio_wave(w: editroom_media::Waveform) -> Arc<Waveform> {
    Arc::new(Waveform {
        peaks: w.rms,
        peaks_per_second: w.peaks_per_second as f64,
    })
}

/// Runs one decode call, mapping any failure to `None`.
fn decode_opt<T>(f: impl FnOnce() -> Result<T, editroom_media::Error>) -> Option<T> {
    f().ok()
}

/// Converts a decoded frame into a cached `RenderImage`. `BgraFrame` is
/// already in the byte order GPUI's textures expect (BGRA in memory order),
/// so the buffer is handed over untouched.
fn into_render_image(frame: BgraFrame) -> Arc<RenderImage> {
    let img = image::RgbaImage::from_raw(frame.width, frame.height, frame.data)
        .unwrap_or_else(|| image::RgbaImage::new(1, 1));
    Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
}
