//! The stub editor: the mock's four media items, its timeline laid out as the
//! task specifies, and procedurally generated pictures. Editing calls are
//! accepted and kept (the transport moves) but don't restructure the stub
//! project — that is `backend::real`'s job with the real crates.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::RenderImage;

use super::Backend;
use super::images;
use crate::view_model::{
    ClipId, ClipKind, ClipView, InspectorState, LibraryItemView, TrackKind, TrackView,
    TransportState, Waveform, WorkspaceView,
};

/// One stub asset's static data.
struct StubAsset {
    id: u64,
    name: &'static str,
    duration: f64,
    width: u32,
    height: u32,
    audio_only: bool,
    thumb: fn() -> Arc<RenderImage>,
}

const ASSETS: [StubAsset; 4] = [
    StubAsset {
        id: 1,
        name: "Ridge walk",
        duration: 42.0,
        width: 3840,
        height: 2160,
        audio_only: false,
        thumb: images::ridge_thumb,
    },
    StubAsset {
        id: 2,
        name: "Golden hour",
        duration: 66.0,
        width: 3840,
        height: 2160,
        audio_only: false,
        thumb: images::golden_thumb,
    },
    StubAsset {
        id: 3,
        name: "Interview A",
        duration: 378.0,
        width: 1920,
        height: 1080,
        audio_only: false,
        thumb: images::interview_thumb,
    },
    StubAsset {
        id: 4,
        name: "Score v2",
        duration: 192.0,
        width: 0,
        height: 0,
        audio_only: true,
        thumb: images::score_thumb,
    },
];

/// One stub clip's static data (track index into the draw order below).
struct StubClip {
    id: u64,
    track: usize,
    kind: ClipKind,
    name: &'static str,
    note: Option<&'static str>,
    start: f64,
    duration: f64,
    speed_percent: Option<u32>,
    selected: bool,
    source: Option<u64>,
    title_text: Option<&'static str>,
    transition: Option<f32>,
}

/// The mock's cut: V2 The Coast 8–18, V1 Golden hour 0–8, Ridge walk 8–29
/// (selected, 200%), Interview A 29–42; A1 Interview A 29–42; A2 Score v2
/// 0–60 ("ducks under A1").
const CLIPS: [StubClip; 6] = [
    StubClip {
        id: 11,
        track: 0,
        kind: ClipKind::Text,
        name: "The Coast",
        note: None,
        start: 8.0,
        duration: 10.0,
        speed_percent: None,
        selected: false,
        source: None,
        title_text: Some("The Coast"),
        transition: None,
    },
    StubClip {
        id: 12,
        track: 1,
        kind: ClipKind::Video,
        name: "Golden hour",
        note: None,
        start: 0.0,
        duration: 8.0,
        speed_percent: None,
        selected: false,
        source: Some(2),
        title_text: None,
        transition: None,
    },
    StubClip {
        id: 13,
        track: 1,
        kind: ClipKind::Video,
        name: "Ridge walk",
        note: None,
        start: 8.0,
        duration: 21.0,
        speed_percent: Some(200),
        selected: true,
        source: Some(1),
        title_text: None,
        transition: Some(1.2),
    },
    StubClip {
        id: 14,
        track: 1,
        kind: ClipKind::Video,
        name: "Interview A",
        note: None,
        start: 29.0,
        duration: 13.0,
        speed_percent: None,
        selected: false,
        source: Some(3),
        title_text: None,
        transition: None,
    },
    StubClip {
        id: 15,
        track: 2,
        kind: ClipKind::Audio,
        name: "Interview A",
        note: None,
        start: 29.0,
        duration: 13.0,
        speed_percent: None,
        selected: false,
        source: Some(3),
        title_text: None,
        transition: None,
    },
    StubClip {
        id: 16,
        track: 3,
        kind: ClipKind::Audio,
        name: "Score v2",
        note: Some("ducks under A1"),
        start: 0.0,
        duration: 60.0,
        speed_percent: None,
        selected: false,
        source: Some(4),
        title_text: None,
        transition: None,
    },
];

/// The stub workspace. `empty` renders the first-launch state instead.
pub struct StubBackend {
    pub empty: bool,
    playhead: f64,
    duration_total: f64,
    fps: f64,
    playing: bool,
    loop_on: bool,
    selected_library: u64,
    overlay_from_title: bool,
}

impl StubBackend {
    pub fn new(empty: bool) -> Self {
        Self {
            empty,
            playhead: 12.2,
            duration_total: 84.5,
            fps: 30.0,
            playing: false,
            loop_on: false,
            selected_library: 1,
            overlay_from_title: true,
        }
    }

    fn tracks() -> Vec<TrackView> {
        vec![
            TrackView {
                id: 100,
                kind: TrackKind::Video,
                label: "V2".into(),
                hidden: false,
                locked: false,
                muted: false,
                solo: false,
                gain_db: 0.0,
                ducks_under: false,
            },
            TrackView {
                id: 101,
                kind: TrackKind::Video,
                label: "V1".into(),
                hidden: false,
                locked: false,
                muted: false,
                solo: false,
                gain_db: 0.0,
                ducks_under: false,
            },
            TrackView {
                id: 102,
                kind: TrackKind::Audio,
                label: "A1".into(),
                hidden: false,
                locked: false,
                muted: false,
                solo: true,
                gain_db: -3.0,
                ducks_under: false,
            },
            TrackView {
                id: 103,
                kind: TrackKind::Audio,
                label: "A2".into(),
                hidden: false,
                locked: false,
                muted: false,
                solo: false,
                gain_db: 0.0,
                ducks_under: true,
            },
        ]
    }

    fn library(&self) -> Vec<LibraryItemView> {
        ASSETS
            .iter()
            .map(|a| LibraryItemView {
                id: a.id,
                name: a.name.into(),
                duration: a.duration,
                width: a.width,
                height: a.height,
                audio_only: a.audio_only,
                selected: !self.empty && self.selected_library == a.id,
                thumb: Some((a.thumb)()),
                scrub: (a.id == 1).then_some(0.58),
            })
            .collect()
    }

    fn timeline(&self) -> crate::view_model::TimelineView {
        let clips = CLIPS
            .iter()
            .map(|c| {
                let (waveform, film_tiles) = match c.kind {
                    ClipKind::Audio => {
                        let quiet = (c.id == 16).then(|| {
                            // "ducks under A1": quiet across 10–20s of the cut.
                            let src_start = 10.0 / c.duration * ASSETS[3].duration;
                            let src_end = src_start + 10.0;
                            (src_start, src_end)
                        });
                        (
                            Some(Arc::new(Waveform {
                                peaks: images::synth_waveform(
                                    ASSETS[3].duration,
                                    if c.id == 16 { 7 } else { 3 },
                                    quiet,
                                ),
                                peaks_per_second: 100.0,
                            })),
                            None,
                        )
                    }
                    ClipKind::Video => {
                        (None, c.source.and_then(images::film_tiles).map(Into::into))
                    }
                    ClipKind::Text => (None, None),
                };
                ClipView {
                    id: c.id,
                    track: c.track,
                    kind: c.kind,
                    name: c.name.into(),
                    note: c.note.map(Into::into),
                    start: c.start,
                    duration: c.duration,
                    speed_percent: c.speed_percent,
                    transition_in: c.transition,
                    selected: c.selected,
                    linked: None,
                    source: c.source,
                    film_tiles,
                    waveform,
                    title_text: c.title_text.map(Into::into),
                }
            })
            .collect();
        crate::view_model::TimelineView {
            tracks: Self::tracks(),
            clips,
            markers: Vec::new(),
            duration: 60.0,
        }
    }

    fn overlay_text(&self, timeline: &crate::view_model::TimelineView) -> Option<String> {
        if !self.overlay_from_title {
            return None;
        }
        timeline
            .clips
            .iter()
            .find(|c| {
                c.title_text.is_some()
                    && self.playhead >= c.start
                    && self.playhead < c.start + c.duration
            })
            .and_then(|c| c.title_text.clone())
    }
}

impl Backend for StubBackend {
    fn snapshot(&mut self) -> WorkspaceView {
        if self.empty {
            return WorkspaceView {
                project_name: "Untitled".into(),
                saved: true,
                empty: true,
                library: Vec::new(),
                timeline: crate::view_model::TimelineView {
                    tracks: Self::tracks(),
                    clips: Vec::new(),
                    markers: Vec::new(),
                    duration: 0.0,
                },
                transport: TransportState {
                    position: 0.0,
                    duration: 0.0,
                    fps: self.fps,
                    playing: false,
                    frame: None,
                    overlay_text: None,
                    loop_on: false,
                },
                inspector: InspectorState {
                    clip_name: String::new(),
                    header_kind: ClipKind::Video,
                    track_label: String::new(),
                    range_start: 0.0,
                    range_end: 0.0,
                    speed_percent: 100,
                    gain_db: 0.0,
                    speed_needle: 0.5,
                    gain_needle: 0.5,
                    scale: 100,
                    x: 0,
                    y: 0,
                    wheel_shadows: (0.5, 0.5),
                    wheel_mid: (0.5, 0.5),
                    wheel_highlights: (0.5, 0.5),
                    has_transition_dot: false,
                    selection_empty: true,
                },
            };
        }

        let library = self.library();
        let timeline = self.timeline();
        let overlay = self.overlay_text(&timeline);
        let frame = (!timeline.clips.is_empty()).then(|| {
            // "The Coast" title burned over the frame while the V2 clip is
            // under the playhead; GPUI text draws it (see preview.rs).
            images::coast_frame_1280x720()
        });
        let selected_clip = timeline.clips.iter().find(|c| c.selected);
        let inspector = InspectorState {
            clip_name: selected_clip.map(|c| c.name.clone()).unwrap_or_default(),
            header_kind: selected_clip.map(|c| c.kind).unwrap_or(ClipKind::Video),
            track_label: selected_clip
                .map(|c| timeline.tracks[c.track].label.clone())
                .unwrap_or_default(),
            // The header shows the clip's source range, as the mock does
            // ("V1 · 0:06–0:18"), not its timeline extent.
            range_start: 6.0,
            range_end: 18.0,
            speed_percent: 200,
            gain_db: -3.0,
            speed_needle: 0.58,
            gain_needle: 0.62,
            scale: 112,
            x: 0,
            y: -64,
            wheel_shadows: (0.5, 0.55),
            wheel_mid: (0.62, 0.48),
            wheel_highlights: (0.5, 0.45),
            has_transition_dot: true,
            selection_empty: false,
        };
        WorkspaceView {
            project_name: "Coast trip".into(),
            saved: true,
            empty: false,
            library,
            timeline,
            transport: TransportState {
                position: self.playhead,
                duration: self.duration_total,
                fps: self.fps,
                playing: self.playing,
                frame,
                overlay_text: overlay,
                loop_on: self.loop_on,
            },
            inspector,
        }
    }

    fn seek(&mut self, to: f64) {
        self.playhead = to.max(0.0);
    }

    fn toggle_play(&mut self) {
        self.playing = !self.playing;
    }

    fn toggle_loop(&mut self) {
        self.loop_on = !self.loop_on;
    }

    fn import(&mut self, _paths: &[PathBuf]) {}

    fn split_at(&mut self, _at: f64) {}
    fn delete(&mut self, _ids: &[ClipId]) {}
}
