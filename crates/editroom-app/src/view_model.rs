//! What the UI draws — plain data, no GPUI types except the images it paints.
//!
//! This is the seam for the real crates: `Backend` (see `backend.rs`) hands
//! these over, and once `editroom-project` / `editroom-media` land, a
//! `backend/real.rs` maps their types onto this one. Nothing in `view_model.rs`
//! mentions those crates except the marker tint key (`MARKER_TINTS`), so the
//! views can be built against stubs first.

use std::sync::Arc;

use editroom_project::MarkerTint;
use gpui::RenderImage;

/// A media item's identity in the library.
pub type LibraryItemId = u64;
/// A clip's identity on the timeline.
pub type ClipId = u64;
/// A track's identity.
pub type TrackId = u64;
/// A marker's identity.
pub type MarkerId = u64;

/// Times are `f64` seconds everywhere: the timeline's zoom and hit tests are
/// pixel math on seconds, and the transport formats to timecode for display.
pub type Seconds = f64;

// ---- library ----------------------------------------------------------------

/// What kind of media a library item holds (`MediaKind` in the original).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibraryKind {
    Video,
    Audio,
    Image,
}

/// One row of the Media panel (`LibraryView`'s item): thumb, name,
/// `0:42 · 3840×2160`, an audio glyph instead of a picture for sound.
#[derive(Clone)]
#[allow(dead_code)]
pub struct LibraryItemView {
    pub id: LibraryItemId,
    pub name: String,
    pub duration: Seconds,
    /// Source pixels; 0×0 for audio-only items.
    pub width: u32,
    pub height: u32,
    pub audio_only: bool,
    pub kind: LibraryKind,
    /// Where the file sits on disk (Show in Finder, folder tree placement).
    pub path: String,
    /// Whether the sequence already has this video's frame size and rate
    /// (`EditorModel.sequenceMatches`): Match Sequence to Clip is disabled.
    pub matches_sequence: bool,
    /// How many clips on the timeline use it, counting a linked video/sound
    /// pair as one (the delete confirmation's `clipCount`).
    pub used_clips: usize,
    /// The file the library item points at is gone from disk.
    pub offline: bool,
    pub selected: bool,
    /// The tile's picture, already rendered (backend generates and caches).
    pub thumb: Option<Arc<RenderImage>>,
    /// A white position line across the thumb while skimming (mock: `.scrub`).
    pub scrub: Option<f32>,
}

/// A folder linked into the project, as the Media panel's tree shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub struct FolderView {
    pub path: String,
    /// The folder's last path component.
    pub name: String,
    /// The folder is no longer on disk.
    pub missing: bool,
}

// ---- timeline ---------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrackKind {
    Video,
    Audio,
}

/// One track row (header + lane). Draw order: V2, V1 above the divider, then
/// A1, A2 (TimelineLayout.init: video tracks reversed, audio in order).
#[derive(Clone)]
#[allow(dead_code)]
pub struct TrackView {
    pub id: TrackId,
    pub kind: TrackKind,
    /// "V1", "A2"…
    pub label: String,
    /// What the person called the track (`Track.name`); shown as `· name`
    /// after the label and editable in place by double-clicking it.
    pub name: Option<String>,
    /// Video: an eye. Audio: mute and solo.
    pub hidden: bool,
    pub locked: bool,
    pub muted: bool,
    pub solo: bool,
    /// Track gain, shown in the pill and drawn as the level meter.
    pub gain_db: f32,
    /// Audio: the other track this one ducks under (view id of the voice
    /// track), and the duck amount in dB (`Track.duckUnder` / `duckDB`).
    pub duck_under: Option<TrackId>,
    pub duck_db: f32,
    /// "ducks under A1" arrow beside the label.
    pub ducks_under: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClipKind {
    Video,
    Audio,
    Text,
}

impl ClipKind {
    #[allow(dead_code)]
    pub fn is_audio(self) -> bool {
        self == ClipKind::Audio
    }
}

/// Loudness peaks of an audio clip, mirrored around the centre line when
/// drawn (`drawWaveform`, TimelineCanvas.swift:2279–2360, and the mock's
/// "Mirrored waveforms"). Normalised 0…1; roughly `peaks_per_second` values.
#[derive(Clone)]
pub struct Waveform {
    pub peaks: Vec<f32>,
    pub peaks_per_second: f64,
}

/// One clip block on the timeline (`drawClip`'s inputs).
#[derive(Clone)]
#[allow(dead_code)]
pub struct ClipView {
    pub id: ClipId,
    /// Index into `TimelineView::tracks`.
    pub track: usize,
    pub kind: ClipKind,
    /// The label top-left ("Golden hour", "Ridge walk · 200%").
    pub name: String,
    /// Dim suffix after the name ("ducks under A1").
    pub note: Option<String>,
    pub start: Seconds,
    pub duration: Seconds,
    /// Speed shown in the label ("· 200%"); None means 100%.
    pub speed_percent: Option<u32>,
    /// A crossfade into this clip, in seconds; the lanes draw the hatched
    /// block over the cut (mock `.xfade`, TimelineCanvas's transition span).
    pub transition_in: Option<f32>,
    /// Track gain shown after the name on audio clips ("−16.0 dB").
    pub gain_db: f32,
    /// Fade handles, in seconds (the diagonal lines + corner dots).
    pub fade_in: f32,
    pub fade_out: f32,
    /// An offline clip: hatched block, no media behind it.
    pub offline: bool,
    /// A grade dot after the name ("● Graded").
    pub graded: bool,
    /// Width of one filmstrip frame in points (source aspect at row height).
    pub tile_w: f32,
    pub selected: bool,
    /// The linked clip (a video and its own sound).
    pub linked: Option<ClipId>,
    /// Which library item the clip shows (its thumb drives the filmstrip).
    pub source: Option<LibraryItemId>,
    /// Filmstrip frames (video), already rendered; the canvas cycles them.
    pub film_tiles: Option<Arc<[Arc<RenderImage>]>>,
    /// Waveform peaks (audio).
    pub waveform: Option<Arc<Waveform>>,
    /// The V2 title's overlay text drawn into the viewer while over this clip.
    pub title_text: Option<String>,
    /// The incoming transition's kind ("dissolve", "dipToBlack", "wipe").
    pub transition_kind: Option<&'static str>,
    /// A freeze frame clip (`Clip.isFreeze`).
    pub freeze: bool,
    /// Plays backwards (`Clip.isReversed`).
    pub reversed: bool,
    /// A text clip's string (for the title style marker on the timeline).
    pub text_string: Option<String>,
    /// Fade curves ("linear", "easeIn", "easeOut", "smooth").
    pub fade_in_curve: &'static str,
    pub fade_out_curve: &'static str,
    /// Linked to a selected clip (highlighted like the selection).
    pub linked_selected: bool,
    /// A speed ramp is set (`Clip.ramp`).
    pub ramp: bool,
}

/// The marker flag colours in the original's `Marker.Tint` order — white,
/// yellow, green, blue, purple, red (`Project.swift:643–660`: 0xEDEDEA,
/// 0xF2B33D, 0x6CC08B, 0x5B9BF0, 0xB07CF0, 0xF0503C). The index in this
/// table is the tint's index on [`MarkerView::tint`]; the ruler/lanes flags,
/// the panel's swatches and the backend mapping all read this one table.
pub const MARKER_TINTS: [(MarkerTint, u32); 6] = [
    (MarkerTint::White, 0xEDEDEA),
    (MarkerTint::Yellow, 0xF2B33D),
    (MarkerTint::Green, 0x6CC08B),
    (MarkerTint::Blue, 0x5B9BF0),
    (MarkerTint::Purple, 0xB07CF0),
    (MarkerTint::Red, 0xF0503C),
];

/// A coloured flag on the ruler with a faint line down through the tracks.
#[derive(Clone)]
#[allow(dead_code)]
pub struct MarkerView {
    pub id: MarkerId,
    pub time: Seconds,
    pub name: String,
    /// Palette hex of the flag (marker tints).
    pub color: u32,
    /// The tint in `MARKER_TINTS` order (the marker panel's swatches).
    pub tint: u8,
}

/// The whole timeline the panel draws.
#[derive(Clone)]
pub struct TimelineView {
    pub tracks: Vec<TrackView>,
    pub clips: Vec<ClipView>,
    pub markers: Vec<MarkerView>,
    /// End of the last clip, for the ruler's extent and the scrollbars.
    pub duration: Seconds,
}

impl TimelineView {
    /// Index of the divider row (the 9pt band between video and audio).
    #[allow(dead_code)]
    pub fn video_count(&self) -> usize {
        self.tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .count()
    }

    #[allow(dead_code)]
    pub fn clip(&self, id: ClipId) -> Option<&ClipView> {
        self.clips.iter().find(|c| c.id == id)
    }
}

// ---- transport & inspector --------------------------------------------------

/// What the transport bar and viewer show.
#[derive(Clone)]
pub struct TransportState {
    /// The playhead (viewer + timeline draw it from this).
    pub position: Seconds,
    /// Total length ("00:01:24:15").
    pub duration: Seconds,
    pub fps: f64,
    pub playing: bool,
    /// The composed frame to show in the viewer, if one is ready.
    pub frame: Option<Arc<RenderImage>>,
    /// Text the current title clip burns into the picture ("The Coast").
    pub overlay_text: Option<String>,
    /// Loop on: the transport's repeat icon lights.
    pub loop_on: bool,
}

/// The inspector's numbers for the picked clip. Stage A draws them; the knobs
/// are live from here but nothing edits them yet.
#[derive(Clone)]
#[allow(dead_code)]
pub struct InspectorState {
    /// The header: clip name, track + range.
    pub clip_name: String,
    pub header_kind: ClipKind,
    pub track_label: String,
    pub range_start: Seconds,
    pub range_end: Seconds,
    /// PLAYBACK.
    pub speed_percent: u32,
    pub gain_db: f32,
    /// Speed slider needle, 0…1 (mock: 58%).
    pub speed_needle: f32,
    pub gain_needle: f32,
    /// TRANSFORM.
    pub scale: i32,
    pub x: i32,
    pub y: i32,
    /// COLOR wheel knobs, 0…1 each (SHADOWS, MID, HIGHLIGHTS).
    pub wheel_shadows: (f32, f32),
    pub wheel_mid: (f32, f32),
    pub wheel_highlights: (f32, f32),
    /// TRANSITIONS: a dot marks a transition waiting to be set.
    pub has_transition_dot: bool,
    /// Selected clip ids, for the empty-sequence fallback.
    pub selection_empty: bool,
    /// VIDEO FADE readouts, in seconds, from the selected video clip.
    pub fade_in: f32,
    pub fade_out: f32,
    /// AUDIO FADE readouts, in seconds, from the selected audio clip (or the
    /// linked audio twin of the selected video clip); 0 when there is none.
    pub audio_fade_in: f32,
    pub audio_fade_out: f32,
    /// GRADE's Exposure readout ("+0.00").
    pub grade_exposure: f32,
    /// The selected clip's real model values for the interactive inspector;
    /// `None` for the demo backend (which keeps the static readouts).
    pub detail: Option<InspectorDetail>,
}

/// The selected clip's editable model values (one `Editor` undo step per
/// change when the backend applies one).
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct InspectorDetail {
    /// View clip id of the primary selected clip.
    pub clip_id: ClipId,
    pub clip_kind: ClipKind,
    /// Index into `TimelineView::tracks`.
    pub track_index: usize,
    /// A locked track refuses edits.
    pub locked: bool,
    pub grade: GradeView,
    /// Whether Paste Grade has something to paste onto this clip.
    pub can_paste_grade: bool,
    /// The clip's incoming transition, or one on the selected boundary.
    pub transition: Option<TransitionDetail>,
    /// A transition can be added at the selected cut.
    pub can_add_dissolve: bool,
    pub speed: f64,
    pub ramp: Option<RampDetail>,
    pub text: Option<TextDetail>,
    pub transform: Option<TransformDetail>,
    /// A `.cube` LUT loaded on the selected clip's grade, with its parsed
    /// summary (1D/3D, size) or why it could not be read.
    pub lut: Option<LutView>,
    /// Audio (the selected clip, or its linked audio twin).
    pub gain_db: f64,
    /// The video clip's fades (the selected picture clip, or `None` for an
    /// audio-only selection).
    pub video_fade: Option<FadeEditView>,
    /// The linked/selected audio clip's fades.
    pub audio_fade: Option<FadeEditView>,
    pub eq_on: bool,
    pub eq_preset: Option<String>,
    pub eq_bass: f64,
    pub eq_mid: f64,
    pub eq_treble: f64,
    pub eq_cut_rumble: bool,
    /// Measured (RMS envelope dB, peak dB) from the cached waveform.
    pub audio_levels: Option<(f64, f64)>,
    pub track_muted: bool,
    pub track_solo: bool,
    pub track_is_audio: bool,
    /// A note shown under the sections (e.g. why a control is read-only).
    pub note: Option<String>,
}

/// One clip's fade values and curves, and its view id.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct FadeEditView {
    pub clip_id: ClipId,
    pub fade_in: f64,
    pub fade_out: f64,
    pub in_curve: String,
    pub out_curve: String,
}

#[derive(Clone, Debug, Default)]
pub struct GradeView {
    pub exposure: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub temperature: f64,
    pub tint: f64,
    pub shadows: (f64, f64),
    pub midtones: (f64, f64),
    pub highlights: (f64, f64),
    pub shadows_level: f64,
    pub midtones_level: f64,
    pub highlights_level: f64,
    pub look: Option<String>,
    pub look_intensity: f64,
    pub off: bool,
    pub graded: bool,
    /// The clip kind takes a colour grade (video/image).
    pub can_grade: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct TransitionDetail {
    /// The clip the transition belongs to (the incoming clip id).
    pub clip_id: ClipId,
    /// "dissolve", "dipToBlack", "wipe".
    pub kind: String,
    pub duration: f64,
    /// Wipe direction ("leftToRight" …), `None` for other kinds.
    pub direction: Option<String>,
    /// Wipe softness 0…0.95.
    pub softness: Option<f64>,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct RampDetail {
    pub in_from: f64,
    pub in_to: f64,
    pub out_from: f64,
    pub out_to: f64,
    pub start_speed: f64,
    pub end_speed: f64,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct TextDetail {
    pub string: String,
    pub font_name: String,
    pub bold: bool,
    pub size: f64,
    pub color: (f64, f64, f64, f64),
    pub x: f64,
    pub y: f64,
    /// Letter spacing as a percentage of the type size (`None` = 0/auto).
    pub tracking: Option<f64>,
    pub outline_on: bool,
    pub shadow_on: bool,
}

/// A loaded `.cube` LUT as the inspector shows it.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct LutView {
    pub path: String,
    pub ok: bool,
    /// "Name · 3D · size 33" or the parse/read error.
    pub summary: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct TransformDetail {
    pub scale: f64,
    pub x: f64,
    pub y: f64,
    /// Rotation in degrees clockwise (0 when none is set).
    pub rotation: f64,
    pub opacity: f64,
    /// The blend mode label when a blend is on (`Some` for the legacy
    /// readout); `blend_mode` is always the current (or Normal) mode.
    pub blend: Option<String>,
    pub blend_mode: String,
    pub blend_on: bool,
}

/// Playback quality counters (`Playback::stats()`), shown in the status area.
#[derive(Clone, Debug, Default)]
pub struct PlayerStatsView {
    pub frames_decoded: u64,
    pub frames_shown: u64,
    pub frames_late: u64,
    pub audio_underruns: u64,
    pub lateness_p50_ms: f64,
    pub lateness_p95_ms: f64,
    pub unsupported_clips: u64,
}

/// A search hit from `editroom_analysis::SearchIndex`.
#[derive(Clone, Debug)]
pub struct SearchHitView {
    pub asset_id: Option<LibraryItemId>,
    pub name: String,
    pub score: f64,
    /// "tags", "transcript", "filename", "metadata".
    pub sources: Vec<&'static str>,
    pub snippet: Option<String>,
}

// ---- captions ---------------------------------------------------------------

/// One word of a caption block, in timeline seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionWordView {
    pub start: Seconds,
    pub end: Seconds,
    pub text: String,
}

/// One caption block: a few words shown together. `id` is the stable
/// `clip@sourceMs` id that `Backend::set_caption_text` takes.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionBlockView {
    pub id: String,
    /// The timeline clip the caption comes from (its view id).
    pub clip_id: Option<ClipId>,
    pub start: Seconds,
    pub end: Seconds,
    pub text: String,
    pub words: Vec<CaptionWordView>,
}

/// The structured transcription state of the caption track (the UI
/// localizes its lines from these variants and the provider reason).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CaptionStatusView {
    /// The project has no caption track (`CaptionsView::present == false`).
    #[default]
    Off,
    /// No transcription provider is usable; `reason` says why.
    Unavailable { reason: String },
    /// A background transcription run is in flight; `done` of `total`
    /// captioned assets have words.
    Listening { done: usize, total: usize },
    /// Every captioned asset's transcript is loaded and captions are laid
    /// out.
    Ready,
    /// Transcripts are loaded but the captioned clips have no speech words.
    NoSpeech,
    /// The provider failed for at least one asset and no captions could be
    /// laid out; `reason` is the provider's message.
    Error { reason: String },
}

/// The caption track as the timeline's C1 row and the inspector's caption
/// style panel draw it.
#[derive(Clone, Debug)]
pub struct CaptionsView {
    /// `project.captions` exists.
    pub present: bool,
    pub hidden: bool,
    /// The whole track style (all `CaptionStyle` fields, including the
    /// optional font/bold/tracking/shadow/align/x/reveal, for the form and
    /// hex colours).
    pub style: editroom_project::CaptionStyle,
    /// The laid-out blocks (timeline order) for the current project and
    /// transcripts.
    pub blocks: Vec<CaptionBlockView>,
    pub status: CaptionStatusView,
    /// Per-asset transcription failures (free text, also logged to stderr).
    pub notes: Vec<String>,
}

impl Default for CaptionsView {
    fn default() -> Self {
        CaptionsView {
            present: false,
            hidden: false,
            style: editroom_project::CaptionStyle::default(),
            blocks: Vec::new(),
            status: CaptionStatusView::Off,
            notes: Vec::new(),
        }
    }
}

/// The content search panel's state for the current query.
#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct SearchView {
    pub query: String,
    pub hits: Vec<SearchHitView>,
    pub degraded: bool,
    pub reason: Option<String>,
    pub searched_tags: bool,
    pub searched_transcript: bool,
    /// The whisper provider status line (available or why not).
    pub transcript_status: String,
    pub transcript_available: bool,
    /// The local tagger provider status line (available or why not).
    pub tagger_status: String,
    pub tagger_available: bool,
    /// Whether the background analysis worker is still running, and how many
    /// of the library's assets have been analysed (`analyzed` of `total`).
    pub analyzing: bool,
    pub analyzed: usize,
    pub total: usize,
    /// Per-asset analysis failures (e.g. a corrupt model), shown in the panel.
    pub notes: Vec<String>,
}

/// The Magic panel's preview/status.
/// One provider row of the Magic panel (from `ProviderSettings::available`).
#[derive(Clone, Debug, Default)]
pub struct ProviderRowView {
    pub name: String,
    /// A remote endpoint (not loopback/private LAN).
    pub remote: bool,
    pub requires_key: bool,
    pub available: bool,
    /// The status/why-unavailable line.
    pub status: String,
}

#[derive(Clone, Debug, Default)]
pub struct MagicView {
    pub prompt: String,
    /// "Local rules (default)" plus remote provider availability.
    pub provider: String,
    pub providers: Vec<ProviderRowView>,
    /// The last connectivity/configuration check: (provider, ok, message).
    pub provider_check: Option<(String, bool, String)>,
    /// The provider whose Check is running in the background, if any.
    pub provider_checking: Option<String>,
    /// One human-readable line per planned step.
    pub lines: Vec<String>,
    pub planned: bool,
    pub can_apply: bool,
    pub summary: Option<String>,
    /// Steps applied / unsupported / undo steps from the last apply.
    pub applied: Option<String>,
    pub error: Option<String>,
    pub history: Vec<String>,
}

/// The background export job's state, as the export panel draws it.
#[derive(Clone)]
#[allow(dead_code)]
pub struct ExportView {
    /// The file being written.
    pub output: String,
    /// 0.0 … 1.0.
    pub progress: f64,
    pub phase: ExportPhase,
}

#[derive(Clone, PartialEq)]
#[allow(dead_code)]
pub enum ExportPhase {
    Running,
    Done(String),
    Failed(String),
}

/// Everything the UI draws in one pull.
#[derive(Clone)]
#[allow(dead_code)]
pub struct WorkspaceView {
    /// The project's name and save state; the title bar shows them for an
    /// editor-backed project (the demo shell keeps the app name).
    pub project_name: String,
    pub saved: bool,
    /// True when the snapshot is an editable `Editor` session.
    pub editable: bool,
    pub empty: bool,
    /// The sequence's pixel size (the export sheet's crop preview fits the
    /// picture by this aspect and derives the output size from it).
    pub project_width: u32,
    pub project_height: u32,
    /// The project's in/out points; the export sheet's range-only mode crops
    /// to them, so its FCPXML summary and WAV size follow the same range.
    pub in_point: Option<f64>,
    pub out_point: Option<f64>,
    /// True once the background decodes have landed and the viewer frame
    /// for the current playhead is in place (capture waits for it).
    pub ready: bool,
    /// How many decode/probe calls failed since startup (each one was logged
    /// to stderr). The capture path refuses to report success when non-zero.
    pub decode_failures: usize,
    pub library: Vec<LibraryItemView>,
    /// The project's linked folders (`Project.folders`), in stored order.
    pub folders: Vec<FolderView>,
    pub timeline: TimelineView,
    pub transport: TransportState,
    pub inspector: InspectorState,
    /// The export job in flight or just finished, when there is one.
    pub export: Option<ExportView>,
    /// An error the backend wants on the status line (import, playback,
    /// export); `None` when there is nothing to report.
    pub status: Option<String>,
    /// Enabled state of every command of the shared table, for dimming
    /// buttons and gating shortcuts (empty for the demo backend: all on).
    pub command_enabled: Vec<(&'static str, bool)>,
    /// Playback quality counters, while a player is open.
    pub player_stats: Option<PlayerStatsView>,
    /// The content search panel's result for the current query.
    pub search: SearchView,
    /// The Magic panel.
    pub magic: MagicView,
    /// The caption track, its laid-out blocks and the transcription state.
    pub captions: CaptionsView,
}
