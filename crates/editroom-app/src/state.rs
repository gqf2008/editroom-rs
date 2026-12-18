//! UI-side state: what the user has picked and how the panels are laid out.
//! This is view state, not project state — the project lives behind
//! `Backend`, and this survives it (zoom, splitters, search box).

use crate::theme;

/// The timeline tool (Shortcuts: V or A select, C cut).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Cut,
}

/// Everything transient the shell keeps. The splitter sizes and search text
/// are read once the panels drag (Stage B); the fields stay here so the
/// window state has one home.
#[allow(dead_code)]
#[derive(Clone)]
pub struct UiState {
    pub tool: Tool,
    /// Seconds visible across the lanes; zoom-out is a bigger number. The
    /// first fit shows the mock's 0–50s across the lanes.
    pub visible_seconds: f64,
    pub scroll_x_seconds: f64,
    /// Vertical scroll inside the lanes, in points.
    pub scroll_y: f32,
    pub library_width: f32,
    pub timeline_height: f32,
    pub search: String,
    /// First-launch mode: empty library and timeline.
    pub empty: bool,
    /// Where --at parked the playhead, applied to the backend at startup.
    pub initial_time: Option<f64>,
    /// Overrides `visible_seconds` from --zoom <seconds>.
    pub initial_zoom: Option<f64>,
}

impl UiState {
    pub fn new() -> Self {
        Self {
            tool: Tool::Select,
            visible_seconds: 50.0,
            scroll_x_seconds: 0.0,
            scroll_y: 0.0,
            library_width: theme::LIBRARY_WIDTH,
            timeline_height: theme::TIMELINE_HEIGHT,
            search: String::new(),
            empty: false,
            initial_time: None,
            initial_zoom: None,
        }
    }

    /// Pixels per second for a given lane width.
    pub fn pps(&self, lane_width: f32) -> f64 {
        lane_width as f64 / self.visible_seconds.max(0.1)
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
