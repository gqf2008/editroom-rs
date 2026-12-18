//! The app's colours, type sizes and metrics — a straight port of the original
//! `Theme.swift` dark palette (`Palette.dark`, Theme.swift:82–89) and of the
//! dimensions the design mocks use (`design/redesign-mock.html`).
//!
//! Every colour Editroom has always had lives here; views read them through
//! `theme::palette()` instead of sprinkling hex values. Sizes that multiple
//! views share (panel widths, row heights, the ruler) are constants too, so
//! tuning against the mock touches one file.

use gpui::{Hsla, rgb};

/// The dark palette, field for field from `Palette.dark` (Theme.swift:83–89).
/// Fields for themes and states Stage B will use (offline clips, chips, the
/// sheet) are part of the port and stay, even where nothing reads them yet.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub panel: u32,
    pub lane: u32,
    pub lane_alt: u32,
    pub raised: u32,
    pub field: u32,
    pub ink: u32,
    pub stroke_alpha: f32,
    pub hover_alpha: f32,
    pub text: u32,
    pub text_dim: u32,
    pub text_faint: u32,
    pub on_text: u32,
    pub accent: u32,
    pub video: u32,
    pub audio: u32,
    pub text_clip: u32,
    pub clip_stroke: u32,
    pub offline: u32,
    pub hint: u32,
    pub well: u32,
    pub control: u32,
    pub button: u32,
    pub button_hover: u32,
    pub transport: u32,
    pub outline: u32,
    pub meter_low: u32,
    pub chip: u32,
}

/// Exactly the colours Editroom has always had (Theme.swift:82–89).
pub const DARK: Palette = Palette {
    bg: 0x0A0A0A,
    panel: 0x111111,
    lane: 0x0D0D0D,
    lane_alt: 0x0A0A0A,
    raised: 0x1A1A1A,
    field: 0x181818,
    ink: 0xFFFFFF,
    stroke_alpha: 0.085,
    hover_alpha: 0.07,
    text: 0xF2F2F0,
    text_dim: 0x9A9A96,
    text_faint: 0x5C5C59,
    on_text: 0x0A0A0A,
    accent: 0xFF4A1C,
    video: 0x1E1E1E,
    audio: 0x151515,
    text_clip: 0x1B1B1B,
    clip_stroke: 0x2C2C2C,
    offline: 0x5A1F1F,
    hint: 0x3E3E3C,
    well: 0x262626,
    control: 0x3A3A3A,
    button: 0x242424,
    button_hover: 0x2E2E2E,
    transport: 0x161616,
    outline: 0x2C2C2C,
    meter_low: 0xD9D9D6,
    chip: 0xC9C9C5,
};

// Colours outside the palette, shared the same way (Theme.swift:146–150).
/// Too loud: the same red-orange in every theme.
#[allow(dead_code)]
pub const ALERT: u32 = 0xFF4A1C;
/// Meter yellow.
#[allow(dead_code)]
pub const SNAP: u32 = 0xF2C14E;
/// A solid hairline on the dark theme: one colour whatever is under it
/// (`Hairline.solidColor`, Theme.swift:447–449: #1F1F1F).
pub const HAIRLINE_SOLID: u32 = 0x1F1F1F;

/// Marker tints (Marker.Tint, markers-mock): yellow, green, red-orange.
#[allow(dead_code)]
pub const MARKER_YELLOW: u32 = 0xF2C14E;
#[allow(dead_code)]
pub const MARKER_GREEN: u32 = 0x4AD17A;
#[allow(dead_code)]
pub const MARKER_RED: u32 = 0xFF4A1C;

// ---- colour helpers ---------------------------------------------------------

/// Opaque colour from a palette hex.
pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// The ink colour (white on dark) at an opacity: hovers, strokes, quiet fills.
pub fn ink(alpha: f32) -> Hsla {
    rgb(DARK.ink).alpha(alpha).into()
}

// ---- type -------------------------------------------------------------------

/// The UI sans: GPUI's default resolves ".SystemUIFont" to the Apple system
/// font on macOS (SF Pro), which is what the original uses via
/// `Font.system`.
pub const SANS: &str = ".SystemUIFont";
/// The UI monospace: the mock's timecodes (`--mono`). JetBrains Mono is what
/// the HTML mock loads; Menlo is the system mono on macOS (the only platform
/// exercised so far). Other platforms name their system monospace family;
/// Linux/Windows are not yet verified on a machine.
#[cfg(target_os = "macos")]
pub const MONO: &str = "Menlo";
#[cfg(target_os = "linux")]
pub const MONO: &str = "monospace";
#[cfg(target_os = "windows")]
pub const MONO: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub const MONO: &str = "monospace";

/// Fallback families tried in order when painting text through the text
/// system (`paint_text`/`text_width`), so a missing primary mono still finds
/// a monospace face.
pub const MONO_FALLBACKS: [&str; 5] = [
    "Menlo",
    "Consolas",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "monospace",
];

/// Small spaced-out section labels (`Theme.label()`, 10pt semibold + 1.6px
/// tracking, drawn here with hair spaces because GPUI has no letter-spacing).
pub fn label_tracked(text: &str) -> String {
    tracked(text, '\u{200A}')
}

/// Inserts hair spaces between characters to fake the mock's letter-spacing
/// (`.16em` at 10px ≈ one hair space; kerning 1.6 at Theme.label()).
pub fn tracked(text: &str, sep: char) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut chars = text.chars();
    if let Some(first) = chars.next() {
        out.push(first);
    }
    for ch in chars {
        out.push(sep);
        out.push(ch);
    }
    out
}

// ---- metrics ----------------------------------------------------------------

/// Panels (Workspace.swift:169–173, InspectorView.swift:6). The drag limits
/// are read when the splitters drag (Stage B).
#[allow(dead_code)]
pub const LIBRARY_WIDTH: f32 = 252.0;
pub const INSPECTOR_WIDTH: f32 = 320.0;
pub const TIMELINE_HEIGHT: f32 = 360.0;
/// The media panel drags between these (Workspace.swift:169–173: 190–440).
#[allow(dead_code)]
pub const LIBRARY_MIN: f32 = 190.0;
#[allow(dead_code)]
pub const LIBRARY_MAX: f32 = 440.0;
/// The timeline drags between these (ContentView.swift:43–47).
#[allow(dead_code)]
pub const TIMELINE_MIN: f32 = 170.0;
/// Library grid tiles: two columns in the 252pt panel, 16:9 tiles with the
/// duration badge inside and the name below (real screenshot).
pub const GRID_TILE_WIDTH: f32 = 108.0;
pub const GRID_TILE_HEIGHT: f32 = 61.0;
/// Fade rows in the inspector: the icon, label, slider, value box and the
/// curve dropdown, on one 30pt row.
pub const FADE_ROW_HEIGHT: f32 = 30.0;
pub const VALUE_BOX_WIDTH: f32 = 48.0;
pub const CURVE_BOX_WIDTH: f32 = 40.0;
/// Window (EditroomApp.swift:238–240: `.frame(minWidth: 1080, minHeight: 680)`,
/// `.defaultSize(width: 1480, height: 940)`).
pub const WINDOW_WIDTH: f32 = 1480.0;
pub const WINDOW_HEIGHT: f32 = 940.0;
pub const WINDOW_MIN_WIDTH: f32 = 1080.0;
pub const WINDOW_MIN_HEIGHT: f32 = 680.0;
/// The title bar we draw ourselves: the reference window's unified toolbar
/// row is 52 pt tall (measured on the original screenshot; the native
/// traffic lights and window title sit in it, which we draw ourselves).
pub const TITLEBAR_HEIGHT: f32 = 52.0;
/// Timeline vertical layout (TimelineLayout.swift:5–8, in draw order).
pub const RULER_HEIGHT: f32 = 26.0;
pub const TRACK_ZONE_HEIGHT: f32 = 26.0;
#[allow(dead_code)]
pub const TRACK_GAP: f32 = 1.0;
pub const TRACK_DIVIDER: f32 = 9.0;
/// The track headers' column (TimelineLayout.swift:11–14).
pub const TRACK_HEADER_WIDTH: f32 = 176.0;
/// Row height of a track (real screenshot: V1 band ≈ 54pt).
pub const TRACK_ROW_HEIGHT: f32 = 54.0;
/// The scroll/zoom bar slots (RangeBarStyle.thickness, TimelinePanel.swift:199).
pub const RANGE_BAR_THICKNESS: f32 = 15.0;

/// Panels' bars: the media head and the timeline toolbar (LibraryView.swift:101,
/// TimelinePanel.swift:63).
pub const TOOLBAR_HEIGHT: f32 = 44.0;
/// The transport bar under the viewer (PreviewView.swift `TransportBar`:
/// `.frame(height: 76)`).
pub const TRANSPORT_HEIGHT: f32 = 76.0;
/// Icon button edge (IconButton.size, Theme.swift:274).
#[allow(dead_code)]
pub const ICON_BUTTON_SIZE: f32 = 28.0;
/// The play button's diameter (PlayButton, PreviewView.swift).
pub const PLAY_BUTTON_SIZE: f32 = 46.0;
