//! UI-side state: what the user has picked and how the panels are laid out.
//! This is view state, not project state — the project lives behind
//! `Backend`, and this survives it (zoom, splitters, search box, text focus,
//! dialogs, the export sheet).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui::{Bounds, Pixels};

use crate::confirm::UnsavedFlow;
use crate::text_input::TextInput;
use crate::theme;

/// Which side panel / overlay is open above the workspace.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    None,
    Search,
    Magic,
    Settings,
    Mcp,
}

/// The export sheet's option state (the original ExportSheet's fields).
#[derive(Clone, Debug)]
pub struct ExportUiOptions {
    /// 0 video (container applies), 1 WAV audio, 2 FCPXML timeline.
    pub format: usize,
    /// 0 mp4, 1 mov, 2 mkv, 3 webm (only when `format == 0`).
    pub container: usize,
    /// 0 original, 1 vertical 9:16, 2 square 1:1, 3 custom.
    pub shape: usize,
    /// Output height choice (None = source/auto).
    pub height: Option<u32>,
    pub custom_width: u32,
    pub custom_height: u32,
    /// 0 high, 1 web.
    pub quality: usize,
    /// 0 as mixed, 1 −14, 2 −16, 3 −23 LUFS.
    pub loudness: usize,
    pub true_peak: Option<f64>,
    pub range_only: bool,
    pub include_audio: bool,
    /// Crop window centre 0…1 (the original `settings.reframe`): which part
    /// of the picture the export keeps when the output crops the sequence.
    pub reframe: (f64, f64),
}

impl Default for ExportUiOptions {
    fn default() -> Self {
        ExportUiOptions {
            format: 0,
            container: 0,
            shape: 0,
            height: None,
            custom_width: 1080,
            custom_height: 1920,
            quality: 0,
            loudness: 0,
            true_peak: None,
            range_only: false,
            include_audio: true,
            reframe: (0.5, 0.5),
        }
    }
}

impl ExportUiOptions {
    /// The format index that is actually offered: FCPXML only exists while
    /// `export.fcpxmlEnabled` is on (the original's `fcpxmlExportEnabled`).
    pub fn effective_format(&self, fcpxml_enabled: bool) -> usize {
        match self.format.min(2) {
            2 if !fcpxml_enabled => 0,
            format => format,
        }
    }

    /// Drops a selection that is no longer offered (FCPXML after the setting
    /// was turned off) back to video.
    pub fn clamp_to_available_formats(&mut self, fcpxml_enabled: bool) {
        self.format = self.effective_format(fcpxml_enabled);
    }

    /// The format the export will actually run, after the
    /// `export.fcpxmlEnabled` gate is applied.
    pub fn format_key(&self, fcpxml_enabled: bool) -> &'static str {
        ["video", "wav", "fcpxml"][self.effective_format(fcpxml_enabled)]
    }

    /// The file extension for the effective format (the original
    /// `settings.fileExtension`: WAV audio, FCPXML timeline, or the video
    /// container). A stale FCPXML selection with the switch off resolves to
    /// the video container, never `.fcpxml`.
    pub fn output_extension(&self, fcpxml_enabled: bool) -> &'static str {
        match self.effective_format(fcpxml_enabled) {
            1 => "wav",
            2 => "fcpxml",
            _ => self.container_key(),
        }
    }

    pub fn container_key(&self) -> &'static str {
        ["mp4", "mov", "mkv", "webm"][self.container.min(3)]
    }

    pub fn shape_key(&self) -> &'static str {
        ["original", "vertical", "square", "custom"][self.shape.min(3)]
    }

    pub fn quality_key(&self) -> &'static str {
        ["high", "web"][self.quality.min(1)]
    }

    pub fn loudness_value(&self) -> Option<f64> {
        [None, Some(-14.0), Some(-16.0), Some(-23.0)][self.loudness.min(3)]
    }

    /// Picks a shape and recentres the crop (the original ExportSheet resets
    /// `settings.reframe` to (0.5, 0.5) whenever the shape changes).
    pub fn select_shape(&mut self, shape: usize) {
        if self.shape != shape {
            self.reframe = (0.5, 0.5);
        }
        self.shape = shape;
    }

    pub fn to_request(
        &self,
        output: std::path::PathBuf,
        overwrite: bool,
        fcpxml_enabled: bool,
    ) -> crate::actions::ExportRequest {
        crate::actions::ExportRequest {
            output,
            overwrite,
            format: self.format_key(fcpxml_enabled).to_string(),
            container: self.container_key().to_string(),
            shape: self.shape_key().to_string(),
            height: self.height,
            custom: (self.shape == 3).then_some((self.custom_width, self.custom_height)),
            quality: self.quality_key().to_string(),
            loudness: self.loudness_value(),
            true_peak: self.true_peak,
            range_only: self.range_only,
            include_audio: self.include_audio,
            reframe: self.reframe,
        }
    }
}

/// Rewrites `path`'s file extension to `extension` (the export sheet's
/// extension follows the chosen format: video container, `.wav` or
/// `.fcpxml`). A blank path, a quoted path's quotes, and a path without a
/// file name are preserved.
pub fn with_export_extension(path: &str, extension: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return path.to_string();
    }
    let quoted = trimmed.starts_with('"') && trimmed.ends_with('"');
    let inner = trimmed.trim_matches('"');
    if inner.ends_with('/') || inner.ends_with('\\') {
        return path.to_string();
    }
    let path_obj = std::path::Path::new(inner);
    if path_obj.file_name().is_none_or(|name| name.is_empty()) {
        return path.to_string();
    }
    let mut rewritten = path_obj.to_path_buf();
    rewritten.set_extension(extension);
    let text = rewritten.to_string_lossy().into_owned();
    if quoted { format!("\"{text}\"") } else { text }
}

/// The export preview's layout for a reframe crop: where the picture sits
/// inside the preview box and which window of it the export keeps, in box
/// pixels — a port of the original ExportSheet's `geometry(_ crop: in:)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReframeGeometry {
    /// The picture fitted inside the box: (x, y, width, height).
    pub picture: (f32, f32, f32, f32),
    /// The crop window the export keeps: (x, y, width, height).
    pub window: (f32, f32, f32, f32),
    /// The window's centre after clamping, 0…1 of the picture.
    pub center: (f64, f64),
}

/// Lays out the project picture in the preview box and the crop window the
/// export keeps around `center` (clamped so the window stays inside the
/// picture — the same clamp `editroom_render::cover_canvas` applies).
pub fn reframe_geometry(
    project_aspect: f64,
    crop_aspect: f64,
    box_w: f32,
    box_h: f32,
    center: (f64, f64),
) -> ReframeGeometry {
    let box_w = f64::from(box_w.max(1.0));
    let box_h = f64::from(box_h.max(1.0));
    let pa = if project_aspect.is_finite() && project_aspect > 0.0 {
        project_aspect
    } else {
        16.0 / 9.0
    };
    let oa = if crop_aspect.is_finite() && crop_aspect > 0.0 {
        crop_aspect
    } else {
        pa
    };
    let pw = box_w.min(box_h * pa);
    let ph = pw / pa;
    let (px, py) = ((box_w - pw) / 2.0, (box_h - ph) / 2.0);
    let (ww, wh) = if oa < pa {
        (ph * oa, ph)
    } else {
        (pw, pw / oa)
    };
    let half_x = (ww / 2.0 / pw).clamp(0.0, 0.5);
    let half_y = (wh / 2.0 / ph).clamp(0.0, 0.5);
    let cx = if center.0.is_finite() { center.0 } else { 0.5 };
    let cy = if center.1.is_finite() { center.1 } else { 0.5 };
    let cx = cx.clamp(half_x, 1.0 - half_x);
    let cy = cy.clamp(half_y, 1.0 - half_y);
    ReframeGeometry {
        picture: (px as f32, py as f32, pw as f32, ph as f32),
        window: (
            (px + cx * pw - ww / 2.0) as f32,
            (py + cy * ph - wh / 2.0) as f32,
            ww as f32,
            wh as f32,
        ),
        center: (cx, cy),
    }
}

/// The centre range a crop window of `crop_aspect` may take inside a
/// `project_aspect` picture: `(min_x, max_x, min_y, max_y)` — half the window
/// as a fraction of the picture, so the window's edge can reach the
/// picture's edge but not pass it (the same clamp the drag and cover canvas
/// apply).
pub fn reframe_limits(
    project_aspect: f64,
    crop_aspect: f64,
    box_w: f32,
    box_h: f32,
) -> (f64, f64, f64, f64) {
    let g = reframe_geometry(project_aspect, crop_aspect, box_w, box_h, (0.5, 0.5));
    let pw = f64::from(g.picture.2).max(1.0);
    let ph = f64::from(g.picture.3).max(1.0);
    let hx = (f64::from(g.window.2) / 2.0 / pw).clamp(0.0, 0.5);
    let hy = (f64::from(g.window.3) / 2.0 / ph).clamp(0.0, 0.5);
    (hx, 1.0 - hx, hy, 1.0 - hy)
}

/// The crop centre after dragging the crop window `(dx, dy)` box pixels from
/// `start` (the original `DragGesture`: translation over the picture's size,
/// clamped so the window stays inside the picture).
pub fn drag_reframe_center(
    project_aspect: f64,
    crop_aspect: f64,
    box_w: f32,
    box_h: f32,
    start: (f64, f64),
    dx: f64,
    dy: f64,
) -> (f64, f64) {
    let g = reframe_geometry(project_aspect, crop_aspect, box_w, box_h, start);
    let pw = f64::from(g.picture.2).max(1.0);
    let ph = f64::from(g.picture.3).max(1.0);
    let half_x = (f64::from(g.window.2) / 2.0 / pw).clamp(0.0, 0.5);
    let half_y = (f64::from(g.window.3) / 2.0 / ph).clamp(0.0, 0.5);
    let sx = if start.0.is_finite() { start.0 } else { 0.5 };
    let sy = if start.1.is_finite() { start.1 } else { 0.5 };
    (
        (sx + dx / pw).clamp(half_x, 1.0 - half_x),
        (sy + dy / ph).clamp(half_y, 1.0 - half_y),
    )
}

/// The export preview box's size in points (the original preview is 388 pt
/// wide at 16:9; the card sits beside the option column at the 1080 pt
/// minimum window width).
pub const EXPORT_PREVIEW_W: f32 = 360.0;
pub const EXPORT_PREVIEW_H: f32 = 202.5;

/// A move drag's preview: the clips being moved and the delta so far.
#[derive(Clone, Debug, PartialEq)]
pub struct MovePreview {
    pub clips: Vec<u64>,
    pub delta: f64,
    /// Snap guide time (a stationary edge/marker the move snapped to).
    pub snap_to: Option<f64>,
}

/// A fade-handle drag's preview: the clip (view id) and its two fade lengths
/// (seconds) as the lanes draw them until the drag is committed.
#[derive(Clone, Debug, PartialEq)]
pub struct FadePreview {
    pub clip: u64,
    pub fade_in: f64,
    pub fade_out: f64,
}

/// A clip gain-line drag's preview: the clip (view id) and its gain in dB.
#[derive(Clone, Debug, PartialEq)]
pub struct GainPreview {
    pub clip: u64,
    pub gain_db: f64,
}

/// An audio track gain-pill drag's preview: the track (view id) and its dB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackGainPreview {
    pub track: u64,
    pub gain_db: f64,
}

/// The timeline tool (Shortcuts: V or A select, C cut).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Cut,
}

/// How the Media panel shows its items (`MediaLayout` in the original:
/// thumbnails, the default, or a list), stored in `app.mediaLayout`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MediaLibraryLayout {
    Thumbnails,
    List,
}

impl MediaLibraryLayout {
    /// The layout the setting's value names (anything unknown is the
    /// default, thumbnails).
    pub fn parse(text: &str) -> Self {
        if text.trim().eq_ignore_ascii_case("list") {
            MediaLibraryLayout::List
        } else {
            MediaLibraryLayout::Thumbnails
        }
    }

    /// The settings-file spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            MediaLibraryLayout::Thumbnails => "thumbnails",
            MediaLibraryLayout::List => "list",
        }
    }

    /// The other layout (a toggle; `delta` only decides whether to step).
    pub fn step(self, delta: i32) -> Self {
        if delta == 0 {
            return self;
        }
        match self {
            MediaLibraryLayout::Thumbnails => MediaLibraryLayout::List,
            MediaLibraryLayout::List => MediaLibraryLayout::Thumbnails,
        }
    }
}

/// Whether `text` is one of the accepted `app.mediaLayout` values.
pub fn is_media_layout(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "thumbnails" | "list"
    )
}

/// What a pending media delete confirmation would remove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteTarget {
    /// A library item (view id).
    Asset(u64),
    /// A folder path in the Media panel.
    Folder(String),
}

/// The delete confirmation panel's data: what is being deleted and how many
/// timeline clips would go with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteConfirm {
    pub target: DeleteTarget,
    /// The item's or folder's name, shown in the title.
    pub name: String,
    /// Timeline clips using the items (a linked video/sound pair counts as
    /// one); the panel only appears when this is non-zero.
    pub used_clips: usize,
}

/// Which text field (if any) has the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextFocus {
    None,
    Search,
    DialogPath,
    ExportPath,
    LutPath,
    MagicPrompt,
    /// A string or number key of the Settings panel being edited.
    SettingsEdit,
    /// The selected title clip's text string / font / colour hex fields.
    TextString,
    TextFont,
    TextColor,
    /// The marker panel's name field.
    MarkerName,
    /// An audio track header's gain pill being typed into (click on the pill).
    TrackGain,
    /// A track header's inline name editor (double-click / Name Track…).
    TrackName,
    /// The selected caption's text field (the inspector's Caption section).
    CaptionText,
    /// The caption font picker's search field (Style › Font popover).
    CaptionFontSearch,
    /// One of the caption colour hex fields (`UiState::caption_color_target`
    /// says which).
    CaptionColor,
}

/// Which caption colour the inspector's hex field edits
/// (`InspectorView.swift:172–177`: Text, Word highlight, Outline, and the
/// Shadow section's Colour).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum CaptionColorTarget {
    #[default]
    Text,
    Highlight,
    Outline,
    Shadow,
}

impl CaptionColorTarget {
    /// The stable key the script/UI state uses (`text`, `highlight`,
    /// `outline`, `shadow`) and the element ids are built from.
    pub fn key(self) -> &'static str {
        match self {
            CaptionColorTarget::Text => "text",
            CaptionColorTarget::Highlight => "highlight",
            CaptionColorTarget::Outline => "outline",
            CaptionColorTarget::Shadow => "shadow",
        }
    }
}

/// One Settings-panel text edit in progress (the key and what has been typed
/// so far; committed with Enter through `editroom_settings::Settings::set`).
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsEdit {
    pub key: &'static str,
    pub text: String,
}

/// Which path prompt is open (GPUI has no native file dialog and the shell
/// adds no dialog dependency: paths come from the CLI, drag-and-drop, or
/// this in-app prompt).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DialogKind {
    Open,
    SaveAs,
    Import,
    Relink,
    /// Link a missing linked folder to where it is now (Locate…).
    LocateFolder,
}

#[derive(Clone, Debug)]
pub struct DialogState {
    pub kind: DialogKind,
    pub text: String,
}

/// The tab strip's right-click menu (original `TabItem.contextMenu`): the
/// tab (slot id) it belongs to and where it opened, in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabMenuState {
    pub tab_id: u64,
    pub x: f32,
    pub y: f32,
}

/// Everything transient the shell keeps.
#[derive(Clone)]
pub struct UiState {
    pub tool: Tool,
    /// Seconds visible across the lanes; None fits the project's duration.
    /// --zoom overrides.
    pub zoom_seconds: Option<f64>,
    pub scroll_x_seconds: f64,
    /// Vertical scroll inside the lanes, in points.
    pub scroll_y: f32,
    pub library_width: f32,
    pub timeline_height: f32,
    pub search: String,
    /// Where --at parked the playhead, applied to the backend at startup.
    pub initial_time: Option<f64>,
    /// Overrides `visible_seconds` from --zoom <seconds>.
    pub initial_zoom: Option<f64>,
    /// The text field with the keyboard focus; plain-letter shortcuts type
    /// instead of running while it is set (the original's KeyCombo.typesText).
    pub text_focus: TextFocus,
    /// The open path prompt, if any.
    pub dialog: Option<DialogState>,
    /// A pending New / Open / Close waiting on the unsaved-changes panel.
    pub unsaved: UnsavedFlow,
    /// The export sheet.
    pub export_open: bool,
    pub export_path: String,
    /// An existing export target waiting for the overwrite confirmation.
    pub export_overwrite: Option<std::path::PathBuf>,
    /// A short message for the status toast (errors and confirmations).
    pub status: Option<String>,
    /// Whether the current status toast survives a following pure command
    /// edit (set for the Sticky trim confirmation; replaces the old
    /// English-prefix check, which broke once the text was translated).
    pub status_hold: bool,
    /// The open project's name, shown in the unsaved-changes confirmation.
    pub project_name: String,
    /// The timeline toolbar toggles: the original's defaults are snapping,
    /// skimming and filmstrips on, sticky edges and audio scrubbing off
    /// (`EditorModel.swift:119–160`). Sticky trims run through
    /// `Backend::sticky_trim` and audio scrubbing through `Backend::scrub_audio`;
    /// the chips are the switches shown in the toolbar.
    pub snapping: bool,
    pub sticky: bool,
    pub skimming: bool,
    pub audio_scrubbing: bool,
    pub filmstrips: bool,
    /// The pointer over the timeline, as (seconds, view-y pixels).
    pub pointer: Option<(f64, f64)>,
    /// The audio clip (view id) whose gain line is under the pointer while
    /// no drag is active: the lanes draw its line brighter and 2pt (original
    /// `TimelineCanvas.swift:2020-2024`, `zone == .gain`).
    pub hover_gain: Option<u64>,
    /// The skimmer: the time under the pointer while skimming (the original
    /// `EditorModel.skimTime`). Skimming previews that frame on its own line;
    /// it never moves the playhead.
    pub skim_time: Option<f64>,
    /// The time the edge of a trim drag is previewed at.
    pub trim_preview: Option<f64>,
    /// The last laid-out bounds of the lanes and ruler canvases (window
    /// coordinates), so mouse events can be mapped to timeline coordinates.
    pub lane_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    pub ruler_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    /// The library item the last action picked (single click / reveal).
    pub selected_library: Option<u64>,
    /// A marker clicked on the ruler/lanes; ⌫ deletes it.
    pub selected_marker: Option<editroom_editor::MarkerId>,
    /// The marker whose edit panel is open (original `editingMarker`).
    pub editing_marker: Option<editroom_editor::MarkerId>,
    /// The marker panel's name field (seeded when the panel opens; typing
    /// calls `rename_marker` live).
    pub marker_name: String,
    /// When the last live marker-rename keystroke happened (monotonic):
    /// after 0.8 s without input the open live edit commits on its own and
    /// the next keystroke starts a new undo step (original
    /// `EditorModel.live(autoCommit: true)`, `EditorModel.swift:988-1020`).
    pub marker_live_edit_at: Option<std::time::Instant>,
    /// The marker panel's laid-out bounds (window coordinates), recorded by
    /// the last paint so a click elsewhere closes the panel.
    pub marker_panel_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    /// The open context menu (library item / folder / panel / track header).
    pub context_menu: Option<crate::context_menu::OpenMenu>,
    /// How the Media panel shows its items (`app.mediaLayout`).
    pub media_layout: MediaLibraryLayout,
    /// The linked folder open in the Media panel (`None` = the top).
    pub media_folder: Option<String>,
    /// Cached `is_dir` answers for the Media panel's folder rows/tiles: the
    /// panel renders every frame, so it must not stat subfolders per frame.
    /// Invalidated on folder switch, reload/sync/locate and tab switches.
    pub dir_cache: Arc<crate::folder_cache::DirCache>,
    /// The track header being renamed in place: its view id and the draft
    /// text being typed.
    pub renaming_track: Option<u64>,
    pub track_name: String,
    /// The inline track name editor's laid-out bounds (window coordinates),
    /// recorded by the last paint so a click inside it keeps editing and a
    /// click elsewhere commits.
    pub track_name_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    /// A media delete waiting for the confirmation panel (the item is used
    /// by timeline clips).
    pub pending_delete: Option<DeleteConfirm>,
    /// The open side panel (Search / Magic / Settings / MCP).
    pub panel: Panel,
    /// The export sheet's options.
    pub export_opts: ExportUiOptions,
    /// The LUT path field in the inspector's GRADE section.
    pub lut_path: String,
    /// Why the last LUT load was refused (shown under the field).
    pub lut_error: Option<String>,
    /// The Settings panel's in-progress text edit (string/number keys).
    pub settings_edit: Option<SettingsEdit>,
    /// The inspector's in-progress title text / font / colour-hex edits.
    pub text_string: String,
    pub text_font: String,
    pub text_color: String,
    /// The Magic prompt input.
    pub magic_prompt: String,
    /// The library item a Relink dialog is for.
    pub relink_library: Option<u64>,
    /// The linked folder (its old path) a Locate Folder dialog is for.
    pub locate_folder: Option<String>,
    /// Slider and colour-wheel bounds recorded by the last paint, keyed by
    /// stable ids, so clicks/drags map pointer positions to values.
    pub slider_bounds: Arc<Mutex<HashMap<&'static str, Bounds<Pixels>>>>,
    pub wheel_bounds: Arc<Mutex<HashMap<&'static str, Bounds<Pixels>>>>,
    /// The active slider drag's draft value (display only until release).
    pub slider_draft: Option<(String, f64)>,
    /// The active colour-wheel drag's draft knob (unit disc).
    pub wheel_draft: Option<(String, f64, f64)>,
    /// The move drag's ghost preview.
    pub move_preview: Option<MovePreview>,
    /// The fade-handle drag's preview (drawn in the clip's fade lines).
    pub fade_preview: Option<FadePreview>,
    /// Which fade handle a fade drag is moving (true = fade in): the drag's
    /// value bubble shows that fade's length.
    pub fade_drag_in: Option<bool>,
    /// Whether the active fade/gain drag has moved since the press: the
    /// value bubble appears on the first drag movement, not on mouse-down
    /// (original `TimelineCanvas` sets `bubble` in `mouseDragged` only).
    pub drag_bubble_moved: bool,
    /// The clip gain-line drag's preview (drawn as the moved level line).
    pub gain_preview: Option<GainPreview>,
    /// The audio track gain-pill drag's preview (shown in the header pill).
    pub track_gain_preview: Option<TrackGainPreview>,
    /// The gain pill's in-place text edit (original `GainPill` tap): the
    /// track's view id and the text typed so far; `None` outside editing.
    pub track_gain_edit: Option<(u64, String)>,
    /// The ripple trim preview span (drawn highlighted in the lanes).
    pub ripple_preview: Option<(f64, f64)>,
    /// Vertical scroll of the inspector's sections, in points.
    pub inspector_scroll: f32,
    /// Vertical scroll of the Settings panel's key list, in points.
    pub settings_scroll: f32,
    /// The Settings list's (viewport height, content height) recorded by the
    /// last paint, so scrolling clamps to the real list height.
    pub settings_metrics: Arc<Mutex<(f32, f32)>>,
    /// The export sheet's crop preview box, as laid out by the last paint
    /// (window coordinates), so crop drags map pointer positions to the box.
    pub reframe_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    /// `--script` mode: the script driver owns the session, so real OS
    /// pointer events over the window are ignored — a stray pointer moving
    /// over the window used to clear the scripted skimmer/selection between
    /// two script steps.
    pub script_mode: bool,
    /// `--export-vertical` (the original CLI flag): the export sheet opens on
    /// the vertical shape with the crop centred at (0.3, 0.5).
    pub export_vertical: bool,
    /// `--export-reframe X,Y` (extension): the crop centre the export sheet
    /// opens with.
    pub export_reframe: Option<(f64, f64)>,
    /// The viewer's zoom (original `PreviewView` `@State zoom`): `None` fits
    /// the frame to the viewer; `Some(z)` draws the picture
    /// `project.width * z / scale` points wide (100 % = one frame pixel per
    /// screen pixel). Per tab, like the rest of this state.
    pub viewer_zoom: Option<f64>,
    /// Whether the Fit pill's viewer zoom menu is open.
    pub viewer_zoom_menu_open: bool,
    /// The zoom menu's laid-out bounds (window coordinates), recorded by
    /// the last paint so a click outside closes it.
    pub viewer_zoom_menu_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    /// The tab strip's right-click menu, if open.
    pub tab_menu: Option<TabMenuState>,
    /// The tab menu's laid-out bounds (window coordinates), recorded by the
    /// last paint so a click outside closes it.
    pub tab_menu_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    /// Captions picked on the caption track (`CaptionBlockView::id`); picking
    /// clips or clicking the track's header clears them (original
    /// `EditorModel.captionSelection`).
    pub caption_selection: Vec<String>,
    /// The caption track's header was clicked: the inspector shows the
    /// caption style (original `EditorModel.captionsFocused`).
    pub captions_focused: bool,
    /// A caption to retype: the inspector puts its text field on it (original
    /// `EditorModel.captionEditRequest`; consumed when the field takes focus).
    pub caption_edit_request: Option<String>,
    /// The caption block the text field is editing (original
    /// `CaptionTextField.editing`: the words retyped are that block's however
    /// the text changes) and the text typed so far, with its cursor and
    /// selection (the reusable multi-line buffer, `text_input::TextInput`).
    pub caption_edit_block: Option<String>,
    pub caption_text: TextInput,
    /// The caption colour hex field's draft while `TextFocus::CaptionColor`
    /// is set, and which colour it edits.
    pub caption_color: String,
    pub caption_color_target: CaptionColorTarget,
    /// The caption font picker's popover: whether it is open, the families
    /// loaded from the platform text system when it opened, the search
    /// query and the list's scroll offset.
    pub caption_font_picker_open: bool,
    pub caption_fonts: Vec<String>,
    pub caption_font_query: String,
    pub caption_font_scroll: f32,
    /// The font picker popover card's laid-out bounds (window coordinates).
    pub caption_font_picker_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    /// The caption colour palette popover's target and laid-out bounds.
    pub caption_color_picker: Option<CaptionColorTarget>,
    pub caption_color_picker_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    /// The caption inspector's open sections: Caption and Style start open,
    /// Shadow and Transform folded by default
    /// (`InspectorSection(..., collapsedByDefault: true)`).
    pub caption_caption_open: bool,
    pub caption_style_open: bool,
    pub caption_shadow_open: bool,
    pub caption_transform_open: bool,
    /// Laid-out bounds (window coordinates) of the caption inspector's text
    /// field, colour fields, font picker button and colour swatches, keyed
    /// by their element ids, recorded by the last paint so the root's
    /// mouse-down tells a press inside the focused field / open popover
    /// from a click outside it (which blurs / commits / closes).
    pub caption_field_bounds: Arc<Mutex<HashMap<&'static str, Bounds<Pixels>>>>,
    /// The tab strip's laid-out content box width (points), recorded by the
    /// last paint. The overflow split uses this measured box — so it follows
    /// the real window size and right-hand pill group, CJK labels included —
    /// once a frame has painted; before that the modeled `tab_strip_bounds`
    /// allowance stands in.
    pub tab_strip_width: Arc<Mutex<Option<f32>>>,
    /// Cached "N more tabs" button widths, keyed by `(language, hidden
    /// count)`: the localized label width is shaped with the window's text
    /// system once per key and reused across frames (issue 44). The font
    /// family is the fixed `theme::SANS` and the CJK fallbacks follow the
    /// language, so the key covers everything the width depends on.
    pub tab_more_widths: Arc<Mutex<HashMap<(crate::i18n::Lang, usize), f32>>>,
    /// The last text copied/cut from the caption text field. The real app
    /// reads and writes the OS clipboard through `App`; the script driver
    /// and unit tests have no `App`, so they keep their clipboard here.
    pub text_clipboard: Option<String>,
}

impl UiState {
    pub fn new() -> Self {
        Self {
            tool: Tool::Select,
            zoom_seconds: None,
            scroll_x_seconds: 0.0,
            scroll_y: 0.0,
            library_width: theme::LIBRARY_WIDTH,
            timeline_height: theme::TIMELINE_HEIGHT,
            search: String::new(),
            initial_time: None,
            initial_zoom: None,
            text_focus: TextFocus::None,
            dialog: None,
            unsaved: UnsavedFlow::default(),
            export_open: false,
            export_path: String::new(),
            export_overwrite: None,
            status: None,
            status_hold: false,
            project_name: String::new(),
            snapping: true,
            sticky: false,
            skimming: true,
            audio_scrubbing: false,
            filmstrips: true,
            pointer: None,
            hover_gain: None,
            skim_time: None,
            trim_preview: None,
            lane_bounds: Arc::new(Mutex::new(None)),
            ruler_bounds: Arc::new(Mutex::new(None)),
            selected_library: None,
            selected_marker: None,
            editing_marker: None,
            marker_name: String::new(),
            marker_live_edit_at: None,
            marker_panel_bounds: Arc::new(Mutex::new(None)),
            context_menu: None,
            media_layout: MediaLibraryLayout::Thumbnails,
            media_folder: None,
            dir_cache: Arc::new(crate::folder_cache::DirCache::new()),
            renaming_track: None,
            track_name: String::new(),
            track_name_bounds: Arc::new(Mutex::new(None)),
            pending_delete: None,
            panel: Panel::None,
            export_opts: ExportUiOptions::default(),
            lut_path: String::new(),
            lut_error: None,
            settings_edit: None,
            text_string: String::new(),
            text_font: String::new(),
            text_color: String::new(),
            magic_prompt: String::new(),
            relink_library: None,
            locate_folder: None,
            slider_bounds: Arc::new(Mutex::new(HashMap::new())),
            wheel_bounds: Arc::new(Mutex::new(HashMap::new())),
            slider_draft: None,
            wheel_draft: None,
            move_preview: None,
            fade_preview: None,
            fade_drag_in: None,
            drag_bubble_moved: false,
            gain_preview: None,
            track_gain_preview: None,
            track_gain_edit: None,
            ripple_preview: None,
            inspector_scroll: 0.0,
            settings_scroll: 0.0,
            settings_metrics: Arc::new(Mutex::new((0.0, 0.0))),
            reframe_bounds: Arc::new(Mutex::new(None)),
            script_mode: false,
            export_vertical: false,
            export_reframe: None,
            viewer_zoom: None,
            viewer_zoom_menu_open: false,
            viewer_zoom_menu_bounds: Arc::new(Mutex::new(None)),
            tab_menu: None,
            tab_menu_bounds: Arc::new(Mutex::new(None)),
            caption_selection: Vec::new(),
            captions_focused: false,
            caption_edit_request: None,
            caption_edit_block: None,
            caption_text: TextInput::default(),
            caption_color: String::new(),
            caption_color_target: CaptionColorTarget::Text,
            caption_font_picker_open: false,
            caption_fonts: Vec::new(),
            caption_font_query: String::new(),
            caption_font_scroll: 0.0,
            caption_font_picker_bounds: Arc::new(Mutex::new(None)),
            caption_color_picker: None,
            caption_color_picker_bounds: Arc::new(Mutex::new(None)),
            caption_caption_open: true,
            caption_style_open: true,
            caption_shadow_open: false,
            caption_transform_open: false,
            caption_field_bounds: Arc::new(Mutex::new(HashMap::new())),
            tab_strip_width: Arc::new(Mutex::new(None)),
            tab_more_widths: Arc::new(Mutex::new(HashMap::new())),
            text_clipboard: None,
        }
    }

    /// Pixels per second for a given lane width, fitted to the project
    /// duration unless zoomed, clamped to the original's zoom range
    /// (`TimelineViewState.minPPS`/`maxPPS`). This is the single source for
    /// both drawing (`lanes.rs` / `ruler.rs`) and interaction geometry
    /// (`content.rs`), so they can never disagree after a zoom.
    pub fn pps(&self, lane_width: f32, duration: f64) -> f64 {
        let visible = self.zoom_seconds.unwrap_or(duration).max(0.1);
        (lane_width as f64 / visible).clamp(
            editroom_editor::interaction::MIN_PIXELS_PER_SECOND,
            editroom_editor::interaction::MAX_PIXELS_PER_SECOND,
        )
    }

    /// The media panel drags between 190 and 440 (Workspace.swift:169–173).
    pub fn set_library_width(&mut self, w: f32) {
        self.library_width = w.clamp(theme::LIBRARY_MIN, theme::LIBRARY_MAX);
    }

    /// The timeline drags down to 170; its upper bound is `max(200, H - 240)`
    /// and the height is `min(that, max(170, desired))` in the original
    /// (`ContentView.swift:43–47`).
    pub fn set_timeline_height(&mut self, h: f32, window_height: f32) {
        let max = (window_height - 240.0).max(200.0);
        self.timeline_height = h.clamp(theme::TIMELINE_MIN, max);
    }
}

impl Default for UiState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_layout_parses_steps_and_validates() {
        assert_eq!(
            MediaLibraryLayout::parse("thumbnails"),
            MediaLibraryLayout::Thumbnails
        );
        assert_eq!(MediaLibraryLayout::parse("LIST"), MediaLibraryLayout::List);
        assert_eq!(
            MediaLibraryLayout::parse(" list "),
            MediaLibraryLayout::List
        );
        // Unknown or empty values fall back to the original's default.
        assert_eq!(
            MediaLibraryLayout::parse(""),
            MediaLibraryLayout::Thumbnails
        );
        assert_eq!(
            MediaLibraryLayout::parse("grid"),
            MediaLibraryLayout::Thumbnails
        );
        assert_eq!(MediaLibraryLayout::Thumbnails.as_str(), "thumbnails");
        assert_eq!(MediaLibraryLayout::List.as_str(), "list");
        assert_eq!(
            MediaLibraryLayout::Thumbnails.step(1),
            MediaLibraryLayout::List
        );
        assert_eq!(
            MediaLibraryLayout::List.step(1),
            MediaLibraryLayout::Thumbnails
        );
        assert_eq!(
            MediaLibraryLayout::List.step(0),
            MediaLibraryLayout::List,
            "a zero step changes nothing"
        );
        assert!(is_media_layout("thumbnails"));
        assert!(is_media_layout("  List "));
        assert!(!is_media_layout("grid"));
        assert!(!is_media_layout(""));
    }

    #[test]
    fn defaults_match_the_original_toggles() {
        let ui = UiState::new();
        // Snapping, skimming and filmstrips are on; sticky edges and audio
        // scrubbing are off (EditorModel.swift defaults).
        assert!(ui.snapping);
        assert!(ui.skimming);
        assert!(ui.filmstrips);
        assert!(!ui.sticky);
        assert!(!ui.audio_scrubbing);
        assert_eq!(ui.tool, Tool::Select);
    }

    #[test]
    fn export_options_map_to_the_request() {
        let mut o = ExportUiOptions::default();
        let req = o.to_request(std::path::PathBuf::from("out.mp4"), false, true);
        assert_eq!(req.format, "video");
        assert_eq!(req.container, "mp4");
        assert_eq!(req.shape, "original");
        assert_eq!(req.quality, "high");
        assert_eq!(req.loudness, None);
        assert_eq!(req.true_peak, None);
        assert!(!req.overwrite);
        assert!(req.include_audio);
        o.container = 3;
        o.shape = 3;
        o.custom_width = 720;
        o.custom_height = 1280;
        o.quality = 1;
        o.loudness = 1;
        o.true_peak = Some(-1.5);
        o.range_only = true;
        let req = o.to_request(std::path::PathBuf::from("out.webm"), true, true);
        assert_eq!(req.container, "webm");
        assert_eq!(req.shape, "custom");
        assert_eq!(req.custom, Some((720, 1280)));
        assert_eq!(req.quality, "web");
        assert_eq!(req.loudness, Some(-14.0));
        assert_eq!(req.true_peak, Some(-1.5));
        assert!(req.range_only);
        assert!(req.overwrite);
        assert_eq!(o.loudness_value(), Some(-14.0));
        // Out-of-range indices clamp instead of panicking.
        o.container = 99;
        o.loudness = 99;
        assert_eq!(o.container_key(), "webm");
        assert_eq!(o.loudness_value(), Some(-23.0));
    }

    #[test]
    fn export_format_selects_wav_and_fcpxml_and_their_extensions() {
        let mut o = ExportUiOptions::default();
        assert_eq!(o.format_key(true), "video");
        assert_eq!(o.output_extension(true), "mp4");
        assert_eq!(o.effective_format(true), 0);
        o.container = 3;
        assert_eq!(o.output_extension(true), "webm");
        o.format = 1;
        assert_eq!(o.format_key(true), "wav");
        assert_eq!(o.output_extension(true), "wav");
        let wav_req = o.to_request(std::path::PathBuf::from("out.wav"), false, true);
        assert_eq!(wav_req.format, "wav");
        assert!(!wav_req.crops(1920, 1080), "WAV has no picture crop");
        assert_eq!(o.effective_format(false), 1, "WAV is not gated");
        o.format = 2;
        assert_eq!(o.format_key(true), "fcpxml");
        assert_eq!(o.output_extension(true), "fcpxml");
        assert_eq!(o.effective_format(true), 2);
        assert!(
            !o.to_request(std::path::PathBuf::from("out.fcpxml"), false, true)
                .crops(1920, 1080),
            "FCPXML has no picture crop"
        );
        // FCPXML is only offered while export.fcpxmlEnabled is on; when it is
        // off the sheet falls back to video (the original's setUp). A stale
        // FCPXML selection must never yield a `.fcpxml` extension or format.
        assert_eq!(o.effective_format(false), 0);
        assert_eq!(o.format_key(false), "video");
        assert_eq!(o.output_extension(false), "webm", "the video container");
        assert_eq!(
            o.to_request(std::path::PathBuf::from("out.webm"), false, false)
                .format,
            "video"
        );
        o.clamp_to_available_formats(false);
        assert_eq!(o.format, 0);
        assert_eq!(o.format_key(true), "video");
        assert_eq!(o.output_extension(true), "webm", "the container was kept");
        // Out-of-range format indices clamp.
        o.format = 99;
        assert_eq!(o.format_key(true), "fcpxml");
        assert_eq!(o.output_extension(true), "fcpxml");
    }

    #[test]
    fn export_path_extension_follows_the_format() {
        assert_eq!(with_export_extension("/tmp/Cut.mp4", "wav"), "/tmp/Cut.wav");
        assert_eq!(
            with_export_extension("/tmp/Cut.mov", "fcpxml"),
            "/tmp/Cut.fcpxml"
        );
        assert_eq!(with_export_extension("/tmp/Cut", "wav"), "/tmp/Cut.wav");
        assert_eq!(
            with_export_extension("/tmp/my.cut/Cut.mp4", "webm"),
            "/tmp/my.cut/Cut.webm"
        );
        assert_eq!(with_export_extension("", "wav"), "");
        assert_eq!(with_export_extension("   ", "wav"), "   ");
        assert_eq!(with_export_extension("/tmp/dir/", "wav"), "/tmp/dir/");
        assert_eq!(
            with_export_extension("\"/tmp/Cut.mp4\"", "wav"),
            "\"/tmp/Cut.wav\""
        );
    }

    #[test]
    fn export_options_carry_the_crop_centre_and_reset_it_on_shape_change() {
        let mut o = ExportUiOptions::default();
        assert_eq!(o.reframe, (0.5, 0.5));
        assert_eq!(
            o.to_request(std::path::PathBuf::from("out.mp4"), false, true)
                .reframe,
            (0.5, 0.5)
        );
        o.reframe = (0.3, 0.6);
        assert_eq!(
            o.to_request(std::path::PathBuf::from("out.mp4"), false, true)
                .reframe,
            (0.3, 0.6)
        );
        // Selecting the same shape keeps the centre; another resets it.
        o.select_shape(0);
        assert_eq!(o.reframe, (0.3, 0.6));
        o.select_shape(1);
        assert_eq!(o.shape, 1);
        assert_eq!(o.reframe, (0.5, 0.5));
        // The request's output size / crop predicate match the export math.
        let req = o.to_request(std::path::PathBuf::from("out.mp4"), false, true);
        assert_eq!(req.output_size(1920, 1080), (1080, 1920));
        assert!(req.crops(1920, 1080));
        let mut original = req.clone();
        original.shape = "original".into();
        assert_eq!(original.output_size(1920, 1080), (1920, 1080));
        assert!(!original.crops(1920, 1080));
        original.height = Some(720);
        assert_eq!(original.output_size(1920, 1080), (1280, 720));
        assert!(!original.crops(1920, 1080));
        original.shape = "square".into();
        original.height = Some(1080);
        assert_eq!(original.output_size(1920, 1080), (1080, 1080));
        assert!(original.crops(1920, 1080));
        // The crop tolerance is cover_canvas's 0.001, not a looser 1 %: an
        // output 2 px taller than the sequence (1920x1082 vs 1920x1080, aspect
        // difference ~0.0033) still counts as a crop, so the sheet shows the
        // crop frame the compositor's cover canvas really applies.
        let near = ExportUiOptions {
            shape: 3,
            custom_width: 1920,
            custom_height: 1082,
            ..ExportUiOptions::default()
        };
        let req = near.to_request(std::path::PathBuf::from("out.mp4"), false, true);
        assert_eq!(req.output_size(1920, 1080), (1920, 1082));
        assert!(req.crops(1920, 1080));
    }

    #[test]
    fn reframe_geometry_matches_the_original_export_sheet() {
        // 16:9 picture in a 360x202.5 box fills it; a 9:16 crop window is
        // full height, 202.5 * 9/16 wide, centred at x = 0.5.
        let g = reframe_geometry(16.0 / 9.0, 9.0 / 16.0, 360.0, 202.5, (0.5, 0.5));
        assert!((g.picture.0).abs() < 1e-4 && (g.picture.1).abs() < 1e-4);
        assert!((g.picture.2 - 360.0).abs() < 1e-3 && (g.picture.3 - 202.5).abs() < 1e-3);
        let ww = 202.5 * 9.0 / 16.0;
        assert!((g.window.2 as f64 - ww).abs() < 1e-3, "{:?}", g.window);
        assert!((g.window.3 - 202.5).abs() < 1e-4);
        assert!((g.window.0 as f64 - (360.0 - ww) / 2.0).abs() < 1e-3);
        assert!((g.window.1).abs() < 1e-4);
        // The centre clamps so the window stays inside the picture: x=0 puts
        // the window at the left edge, x=1 at the right edge.
        let left = reframe_geometry(16.0 / 9.0, 9.0 / 16.0, 360.0, 202.5, (0.0, 0.5));
        assert!(left.window.0.abs() < 1e-4);
        assert!((left.center.0 - ww / 2.0 / 360.0).abs() < 1e-6);
        let right = reframe_geometry(16.0 / 9.0, 9.0 / 16.0, 360.0, 202.5, (1.0, 0.5));
        assert!((right.window.0 + right.window.2 - 360.0).abs() < 1e-3);
        // A square crop on a 16:9 picture: full height, square.
        let sq = reframe_geometry(16.0 / 9.0, 1.0, 360.0, 202.5, (0.5, 0.5));
        assert!((sq.window.2 - sq.window.3).abs() < 1e-3);
        // A 9:16 picture in the box is letterboxed left/right (not height-fit):
        // picture w = 202.5 * 9/16, centred; square window spans its width.
        let tall = reframe_geometry(9.0 / 16.0, 1.0, 360.0, 202.5, (0.5, 0.5));
        let pw = 202.5 * 9.0 / 16.0;
        assert!((f64::from(tall.picture.2) - pw).abs() < 1e-3);
        assert!((f64::from(tall.picture.0) - (360.0 - pw) / 2.0).abs() < 1e-3);
        assert!((f64::from(tall.window.2) - pw).abs() < 1e-3);
        assert!((f64::from(tall.window.3) - pw).abs() < 1e-3);
        // Degenerate inputs never produce NaN.
        let bad = reframe_geometry(f64::NAN, 0.0, 0.0, 0.0, (f64::NAN, f64::INFINITY));
        for v in [bad.picture.0, bad.picture.2, bad.window.0, bad.window.2] {
            assert!(v.is_finite(), "{v}");
        }
    }

    #[test]
    fn dragging_the_crop_window_moves_and_clamps_the_centre() {
        let pa = 16.0 / 9.0;
        let oa = 9.0 / 16.0;
        // Drag right by 10 % of the picture width: centre moves from 0.5 to 0.6.
        let moved = drag_reframe_center(pa, oa, 360.0, 202.5, (0.5, 0.5), 36.0, 0.0);
        assert!((moved.0 - 0.6).abs() < 1e-5, "{moved:?}");
        assert!((moved.1 - 0.5).abs() < 1e-5);
        // A huge drag clamps so the crop window's edge sits on the picture edge.
        let clamped = drag_reframe_center(pa, oa, 360.0, 202.5, (0.5, 0.5), 1000.0, 1000.0);
        let ww = 202.5 * 9.0 / 16.0 / 360.0;
        assert!((clamped.0 - (1.0 - ww / 2.0)).abs() < 1e-5, "{clamped:?}");
        assert!(
            (clamped.1 - 0.5).abs() < 1e-5,
            "a 9:16 crop fills the height"
        );
        // Vertical drag on a square crop: the window is full height, so no
        // vertical movement is possible.
        let sq = drag_reframe_center(pa, 1.0, 360.0, 202.5, (0.5, 0.5), 0.0, 100.0);
        assert!((sq.0 - 0.5).abs() < 1e-5);
        assert!((sq.1 - 0.5).abs() < 1e-5);
        // Starting from an unclamped centre: the drag moves relative to it.
        let from_edge = drag_reframe_center(pa, oa, 360.0, 202.5, (0.0, 0.5), 36.0, 0.0);
        let half = 202.5 * 9.0 / 16.0 / 2.0 / 360.0;
        assert!(
            (from_edge.0 - (0.1_f64).max(half)).abs() < 1e-5,
            "{from_edge:?}"
        );
    }

    #[test]
    fn pps_is_clamped_for_drawing_and_hit_testing_alike() {
        let mut ui = UiState::new();
        // A 1000 pt lane showing 0.1 s would be 10 000 px/s: clamped to max.
        ui.zoom_seconds = Some(0.1);
        assert_eq!(
            ui.pps(1000.0, 50.0),
            editroom_editor::interaction::MAX_PIXELS_PER_SECOND
        );
        // A very long project (1e9 s) across a narrow lane would be below min.
        ui.zoom_seconds = None;
        assert_eq!(
            ui.pps(100.0, 1.0e9),
            editroom_editor::interaction::MIN_PIXELS_PER_SECOND
        );
        // The extreme --zoom 0.5 with a short cut stays clamp-consistent too.
        ui.zoom_seconds = Some(0.5);
        let pps = ui.pps(1300.0, 10.0);
        assert_eq!(pps, editroom_editor::interaction::MAX_PIXELS_PER_SECOND);
        // Unclamped middle: 1300 px over 4 s.
        ui.zoom_seconds = Some(4.0);
        assert!((ui.pps(1300.0, 50.0) - 325.0).abs() < 1e-9);
        // Zero duration / zero width do not divide by zero or produce NaN.
        ui.zoom_seconds = None;
        assert!(ui.pps(0.0, 0.0).is_finite());
        assert_eq!(
            ui.pps(0.0, 0.0),
            editroom_editor::interaction::MIN_PIXELS_PER_SECOND
        );
    }
}
