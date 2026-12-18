//! UI-side state: what the user has picked and how the panels are laid out.
//! This is view state, not project state — the project lives behind
//! `Backend`, and this survives it (zoom, splitters, search box, text focus,
//! dialogs, the export sheet).

use std::sync::{Arc, Mutex};

use gpui::{Bounds, Pixels};

use crate::confirm::UnsavedFlow;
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
    /// A pending New / Open / Close waiting on the unsaved-changes panel.
    pub unsaved: UnsavedFlow,
    /// The export sheet.
    pub export_open: bool,
    pub export_path: String,
    /// An existing export target waiting for the overwrite confirmation.
    pub export_overwrite: Option<std::path::PathBuf>,
    /// A short message for the status toast (errors and confirmations).
    pub status: Option<String>,
    /// The open project's name, shown in the unsaved-changes confirmation.
    pub project_name: String,
    /// The timeline toolbar toggles: the original's defaults are snapping,
    /// skimming and filmstrips on, sticky edges and audio scrubbing off
    /// (`EditorModel.swift:119–160`). Sticky edges and audio scrubbing are
    /// not implemented in this shell yet; their chips stay off and say so.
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
            unsaved: UnsavedFlow::default(),
            export_open: false,
            export_path: String::new(),
            export_overwrite: None,
            status: None,
            project_name: String::new(),
            snapping: true,
            sticky: false,
            skimming: true,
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

#[cfg(test)]
mod tests {
    use super::*;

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
