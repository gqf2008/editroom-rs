//! UI-side state: what the user has picked and how the panels are laid out.
//! This is view state, not project state — the project lives behind
//! `Backend`, and this survives it (zoom, splitters, search box, text focus,
//! dialogs, the export sheet).

use std::sync::{Arc, Mutex};

use gpui::{Bounds, Pixels};

use crate::theme;

/// The timeline tool (Shortcuts: V or A select, C cut).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Cut,
}

/// Which text field (if any) has the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextFocus {
    None,
    Search,
    DialogPath,
    ExportPath,
}

/// Which path prompt is open (GPUI has no native file dialog and the shell
/// adds no dialog dependency: paths come from the CLI, drag-and-drop, or
/// this in-app prompt).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DialogKind {
    Open,
    SaveAs,
    Import,
}

#[derive(Clone, Debug)]
pub struct DialogState {
    pub kind: DialogKind,
    pub text: String,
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
    /// The export sheet.
    pub export_open: bool,
    pub export_path: String,
    /// A short message for the status toast (errors and confirmations).
    pub status: Option<String>,
    /// The timeline toolbar toggles (on by default: snapping and filmstrips
    /// and sticky edges as the mock draws them).
    pub snapping: bool,
    pub sticky: bool,
    pub skimming: bool,
    pub audio_scrubbing: bool,
    pub filmstrips: bool,
    /// The pointer over the timeline, as (seconds, view-y pixels).
    pub pointer: Option<(f64, f64)>,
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
            export_open: false,
            export_path: String::new(),
            status: None,
            snapping: true,
            sticky: true,
            skimming: false,
            audio_scrubbing: false,
            filmstrips: true,
            pointer: None,
            trim_preview: None,
            lane_bounds: Arc::new(Mutex::new(None)),
            ruler_bounds: Arc::new(Mutex::new(None)),
            selected_library: None,
            selected_marker: None,
        }
    }

    /// Pixels per second for a given lane width, fitted to the project
    /// duration unless zoomed.
    pub fn pps(&self, lane_width: f32, duration: f64) -> f64 {
        let visible = self.zoom_seconds.unwrap_or(duration).max(0.1);
        lane_width as f64 / visible
    }

    /// The media panel drags between 190 and 440 (Workspace.swift:169–173).
    #[allow(dead_code)]
    pub fn set_library_width(&mut self, w: f32) {
        self.library_width = w.clamp(theme::LIBRARY_MIN, theme::LIBRARY_MAX);
    }

    /// The timeline drags down to 170 (ContentView.swift:43–47).
    #[allow(dead_code)]
    pub fn set_timeline_height(&mut self, h: f32, window_height: f32) {
        let max = (window_height - 240.0).max(theme::TIMELINE_MIN);
        self.timeline_height = h.clamp(theme::TIMELINE_MIN, max);
    }
}

impl Default for UiState {
    fn default() -> Self {
        Self::new()
    }
}
