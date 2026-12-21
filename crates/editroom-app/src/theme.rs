//! The app's colours, type sizes and metrics — a straight port of the original
//! `Theme.swift` palettes (`Palette.dark/grey/amber/light`, Theme.swift:82–122)
//! and of the dimensions the design mocks use (`design/redesign-mock.html`).
//!
//! Every colour Editroom has always had lives here; views read them through
//! `theme::p()` instead of sprinkling hex values. `app.theme` picks the
//! look (`dark` by default, `system`, `grey`, `amber`, `light` — the
//! original's Appearance choices, `system` being its `auto`): `Workspace::render` calls
//! [`sync_from_settings`] with the window's OS appearance on every frame, so a
//! Settings-panel change or an external edit of the settings file (hot
//! reload) repaints the whole window with the new palette. Sizes that
//! multiple views share (panel widths, row heights, the ruler) are constants
//! too, so tuning against the mock touches one file.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use gpui::{Hsla, rgb};

/// The colours a theme sets, field for field from the original `Palette`
/// (Theme.swift:62–122). Chrome tints (hovers, strokes, quiet fills) are
/// `ink` at low opacity: white on the dark themes, black on Light. Clips
/// stay dark in every theme, so what is drawn on them reads the same
/// everywhere.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// The export sheet (`SheetStyle`, ExportSheet.swift:7–12).
    pub sheet: u32,
    pub sheet_field: u32,
    pub sheet_field_hover: u32,
    pub sheet_field_stroke: u32,
    pub sheet_label: u32,
}

/// Exactly the colours Editroom has always had (`Palette.dark`).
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
    sheet: 0x141414,
    sheet_field: 0x1E1E1E,
    sheet_field_hover: 0x262626,
    sheet_field_stroke: 0x2E2E2E,
    sheet_label: 0xA8A8A4,
};

/// A step lighter than Dark: charcoal rather than black (`Palette.grey`).
pub const GREY: Palette = Palette {
    bg: 0x1C1C1C,
    panel: 0x232323,
    lane: 0x1F1F1F,
    lane_alt: 0x1C1C1C,
    raised: 0x2D2D2D,
    field: 0x2A2A2A,
    ink: 0xFFFFFF,
    stroke_alpha: 0.09,
    hover_alpha: 0.07,
    text: 0xF2F2F0,
    text_dim: 0xA6A6A2,
    text_faint: 0x6F6F6C,
    on_text: 0x1C1C1C,
    accent: 0xFF4A1C,
    video: 0x333333,
    audio: 0x2A2A2A,
    text_clip: 0x303030,
    clip_stroke: 0x444444,
    offline: 0x6A2A2A,
    hint: 0x585856,
    well: 0x383838,
    control: 0x4C4C4C,
    button: 0x363636,
    button_hover: 0x404040,
    transport: 0x2A2A2A,
    outline: 0x444444,
    meter_low: 0xD9D9D6,
    chip: 0xCFCFCB,
    sheet: 0x262626,
    sheet_field: 0x303030,
    sheet_field_hover: 0x383838,
    sheet_field_stroke: 0x424242,
    sheet_label: 0xAEAEAA,
};

/// Warm near-black, cream type and an amber accent, like an old amber screen
/// (`Palette.amber`).
pub const AMBER: Palette = Palette {
    bg: 0x100B06,
    panel: 0x18120A,
    lane: 0x130E08,
    lane_alt: 0x100B06,
    raised: 0x261C10,
    field: 0x22190E,
    ink: 0xFFE8CC,
    stroke_alpha: 0.09,
    hover_alpha: 0.075,
    text: 0xF7E7CF,
    text_dim: 0xB39B7C,
    text_faint: 0x76634C,
    on_text: 0x140E07,
    accent: 0xFFA43A,
    video: 0x2E2316,
    audio: 0x21180D,
    text_clip: 0x2A1F13,
    clip_stroke: 0x45341F,
    offline: 0x5E2414,
    hint: 0x5A4830,
    well: 0x352816,
    control: 0x523F27,
    button: 0x33261A,
    button_hover: 0x403021,
    transport: 0x21190F,
    outline: 0x3E3022,
    meter_low: 0xE6D6BD,
    chip: 0xD8C6AA,
    sheet: 0x1A140C,
    sheet_field: 0x261D13,
    sheet_field_hover: 0x30251A,
    sheet_field_stroke: 0x3A2D1F,
    sheet_label: 0xB8A182,
};

/// Light chrome with dark clips (media reads best on dark), and the viewer
/// stays black (`Palette.light`).
pub const LIGHT: Palette = Palette {
    bg: 0xE3E3E0,
    panel: 0xF4F4F2,
    lane: 0xEAEAE7,
    lane_alt: 0xE3E3E0,
    raised: 0xFFFFFF,
    field: 0xFFFFFF,
    ink: 0x000000,
    stroke_alpha: 0.11,
    hover_alpha: 0.055,
    text: 0x1C1C1B,
    text_dim: 0x5F5F5B,
    text_faint: 0x98988F,
    on_text: 0xFFFFFF,
    accent: 0xF0451A,
    video: 0x6A6A67,
    audio: 0x73736F,
    text_clip: 0x6A6A67,
    clip_stroke: 0x5A5A57,
    offline: 0x9A3A30,
    hint: 0x9E9E99,
    well: 0xD5D5D1,
    control: 0xC6C6C1,
    button: 0xE4E4E1,
    button_hover: 0xDADAD6,
    transport: 0xE6E6E3,
    outline: 0xC4C4BF,
    meter_low: 0x8C8C87,
    chip: 0x3A3A38,
    sheet: 0xF4F4F2,
    sheet_field: 0xFFFFFF,
    sheet_field_hover: 0xF8F8F6,
    sheet_field_stroke: 0xD3D3CE,
    sheet_label: 0x5F5F5B,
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

// ---- theme choice -----------------------------------------------------------

/// The five looks of the original `AppTheme` (`Theme.swift:28–54`): the
/// settings-file value `app.theme` is `dark` (the default, as in the
/// original `?? .dark`), `system` (the original's `auto`: Light or Dark as
/// the OS is), `grey`, `amber` or `light`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Choice {
    #[default]
    Dark,
    System,
    Grey,
    Amber,
    Light,
}

impl Choice {
    /// The Settings-panel stepper order (the original `CaseIterable`).
    pub const ALL: [Choice; 5] = [
        Choice::System,
        Choice::Dark,
        Choice::Grey,
        Choice::Amber,
        Choice::Light,
    ];

    /// The value used when the settings file is missing, the key is absent or
    /// its value is not one of the five spellings: `dark`, as the original
    /// (`AppTheme.saved ?? .dark`, Theme.swift:52).
    pub const DEFAULT: Choice = Choice::Dark;

    /// Parses a settings value; `None` for anything else. The accepted
    /// spellings are exactly [`Choice::as_str`] (and the same set the
    /// Settings panel validates), so a hand-edited file and the panel agree.
    pub fn parse(text: &str) -> Option<Choice> {
        Choice::ALL
            .into_iter()
            .find(|choice| choice.as_str().eq_ignore_ascii_case(text.trim()))
    }

    /// The settings-file spelling (`system` for the original's `auto`).
    pub fn as_str(self) -> &'static str {
        match self {
            Choice::System => "system",
            Choice::Dark => "dark",
            Choice::Grey => "grey",
            Choice::Amber => "amber",
            Choice::Light => "light",
        }
    }

    /// The next / previous choice in [`Choice::ALL`] order (wraps).
    pub fn step(self, delta: i32) -> Choice {
        let index = Self::ALL.iter().position(|c| *c == self).unwrap_or(0) as i32;
        Self::ALL[((index + delta).rem_euclid(Self::ALL.len() as i32)) as usize]
    }

    const fn index(self) -> u8 {
        match self {
            Choice::System => 0,
            Choice::Dark => 1,
            Choice::Grey => 2,
            Choice::Amber => 3,
            Choice::Light => 4,
        }
    }

    /// What this choice draws with: `system` becomes Dark or Light from the
    /// OS appearance (the original `AppTheme.resolved`).
    pub fn resolve(self, system_dark: bool) -> Resolved {
        match self {
            Choice::System => {
                if system_dark {
                    Resolved::Dark
                } else {
                    Resolved::Light
                }
            }
            Choice::Dark => Resolved::Dark,
            Choice::Grey => Resolved::Grey,
            Choice::Amber => Resolved::Amber,
            Choice::Light => Resolved::Light,
        }
    }
}

/// A resolved look (never `system`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Resolved {
    #[default]
    Dark,
    Grey,
    Amber,
    Light,
}

impl Resolved {
    const ALL: [Resolved; 4] = [
        Resolved::Dark,
        Resolved::Grey,
        Resolved::Amber,
        Resolved::Light,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Resolved::Dark => "dark",
            Resolved::Grey => "grey",
            Resolved::Amber => "amber",
            Resolved::Light => "light",
        }
    }

    /// The palette this look draws with.
    pub fn palette(self) -> &'static Palette {
        match self {
            Resolved::Dark => &DARK,
            Resolved::Grey => &GREY,
            Resolved::Amber => &AMBER,
            Resolved::Light => &LIGHT,
        }
    }

    /// Light chrome (dark type, black ink) — the original `AppTheme.isLight`.
    #[allow(dead_code)]
    pub fn is_light(self) -> bool {
        self == Resolved::Light
    }

    const fn index(self) -> u8 {
        match self {
            Resolved::Dark => 0,
            Resolved::Grey => 1,
            Resolved::Amber => 2,
            Resolved::Light => 3,
        }
    }

    fn from_index(index: u8) -> Resolved {
        Self::ALL[(index as usize).min(Self::ALL.len() - 1)]
    }
}

/// The palette in use (resolved), stored as an index into `Resolved::ALL`.
static RESOLVED: AtomicU8 = AtomicU8::new(0);
/// The chosen value (`app.theme`), stored as an index into `Choice::ALL`
/// (`Choice::DEFAULT` is Dark = index 1 until the first sync).
static CHOICE: AtomicU8 = AtomicU8::new(Choice::DEFAULT.index());
/// Whether the OS appearance was dark at the last sync.
static SYSTEM_DARK: AtomicBool = AtomicBool::new(true);

/// The palette in use: the resolved `app.theme` (Dark until the first
/// [`sync_from_settings`] call).
pub fn p() -> &'static Palette {
    Resolved::from_index(RESOLVED.load(Ordering::Relaxed)).palette()
}

/// Applies a choice and the OS appearance (the original `ThemeStore.resolve`).
/// Returns whether the palette in use changed.
pub fn sync(choice: Choice, system_dark: bool) -> bool {
    let resolved = choice.resolve(system_dark);
    let previous = RESOLVED.swap(resolved.index(), Ordering::Relaxed);
    CHOICE.store(choice.index(), Ordering::Relaxed);
    SYSTEM_DARK.store(system_dark, Ordering::Relaxed);
    previous != resolved.index()
}

/// Reads `app.theme` from the hot-reloaded settings file and applies it with
/// the OS appearance `system_dark`. Called once per rendered frame
/// (`Workspace::render`), so Settings-panel changes and external edits of the
/// settings file take effect on the next frame without a restart.
pub fn sync_from_settings(system_dark: bool) -> Resolved {
    let text = editroom_settings::Settings::current().string(editroom_settings::keys::app::THEME);
    let choice = Choice::parse(&text).unwrap_or(Choice::DEFAULT);
    sync(choice, system_dark);
    resolved()
}

/// The chosen theme value (`app.theme` as last synced; `dark` until then).
pub fn choice() -> Choice {
    Choice::ALL
        .get(CHOICE.load(Ordering::Relaxed) as usize)
        .copied()
        .unwrap_or(Choice::DEFAULT)
}

/// The resolved look in use (never `system`).
pub fn resolved() -> Resolved {
    Resolved::from_index(RESOLVED.load(Ordering::Relaxed))
}

/// Whether the OS appearance was dark at the last sync.
pub fn system_is_dark() -> bool {
    SYSTEM_DARK.load(Ordering::Relaxed)
}

// ---- colour helpers ---------------------------------------------------------

/// Opaque colour from a palette hex.
pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// The ink colour (white on the dark themes, black on Light) at an opacity:
/// hovers, strokes, quiet fills.
pub fn ink(alpha: f32) -> Hsla {
    rgb(p().ink).alpha(alpha).into()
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
    // CJK words are not letter-spaced: a hair space between every kanji or
    // kana reads far too wide (and breaks Japanese/Chinese typography). Keep
    // the tracking for Latin labels only (English, and codes like "MCP").
    if !text.is_ascii() {
        return text.to_string();
    }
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
/// The 52 pt title bar row: the reference window's unified toolbar row is
/// 52 pt tall (measured on the original screenshot; the native traffic
/// lights and the window title sit in it — we draw the row's background and
/// title, the traffic lights are the native window buttons positioned inside
/// this row by `TitlebarOptions::traffic_light_position`).
pub const TITLEBAR_HEIGHT: f32 = 52.0;
/// Timeline vertical layout (TimelineLayout.swift:5–8, in draw order).
pub const RULER_HEIGHT: f32 = 26.0;
#[allow(dead_code)]
pub const TRACK_ZONE_HEIGHT: f32 = 26.0;
#[allow(dead_code)]
pub const TRACK_GAP: f32 = 1.0;
pub const TRACK_DIVIDER: f32 = 9.0;
/// The track headers' column (TimelineLayout.swift:11–14).
pub const TRACK_HEADER_WIDTH: f32 = 176.0;
/// Row height of a track (real screenshot: V1 band ≈ 54pt).
pub const TRACK_ROW_HEIGHT: f32 = 54.0;
/// The caption track's row (`TimelineLayout.captionRow`, `TimelineLayout.swift:33`).
#[allow(dead_code)]
pub const CAPTION_ROW_HEIGHT: f32 = 30.0;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_choices_and_resolution_follow_the_original_appearance() {
        // The missing key / unknown value falls back to dark, like the
        // original `AppTheme.saved ?? .dark` (Theme.swift:52).
        assert_eq!(Choice::default(), Choice::Dark);
        assert_eq!(Choice::DEFAULT, Choice::Dark);
        // The five values `app.theme` accepts parse, round-trip and step; the
        // spellings are exactly `as_str` (the Settings panel's whitelist too).
        for (text, choice) in [
            ("system", Choice::System),
            ("dark", Choice::Dark),
            ("grey", Choice::Grey),
            ("amber", Choice::Amber),
            ("light", Choice::Light),
        ] {
            assert_eq!(Choice::parse(text), Some(choice));
            assert_eq!(choice.as_str(), text);
        }
        assert_eq!(Choice::parse(" DARK "), Some(Choice::Dark));
        // Spellings the panel does not accept are not silently taken either.
        assert_eq!(Choice::parse("auto"), None);
        assert_eq!(Choice::parse("gray"), None);
        assert_eq!(Choice::parse("purple"), None);
        // The Settings stepper walks the original CaseIterable order and wraps.
        assert_eq!(Choice::System.step(1), Choice::Dark);
        assert_eq!(Choice::Light.step(1), Choice::System);
        assert_eq!(Choice::System.step(-1), Choice::Light);
        // System resolves from the OS appearance; the other four are fixed.
        assert_eq!(Choice::System.resolve(true), Resolved::Dark);
        assert_eq!(Choice::System.resolve(false), Resolved::Light);
        for (choice, resolved) in [
            (Choice::Dark, Resolved::Dark),
            (Choice::Grey, Resolved::Grey),
            (Choice::Amber, Resolved::Amber),
            (Choice::Light, Resolved::Light),
        ] {
            assert_eq!(choice.resolve(true), resolved);
            assert_eq!(choice.resolve(false), resolved);
            assert_eq!(resolved.as_str(), choice.as_str());
        }
        assert!(Resolved::Light.is_light());
        assert!(!Resolved::Amber.is_light());
        // The index mappings stay in step with the stepper order.
        for (i, choice) in Choice::ALL.iter().enumerate() {
            assert_eq!(choice.index() as usize, i, "{choice:?}");
        }
        for (i, look) in Resolved::ALL.iter().enumerate() {
            assert_eq!(look.index() as usize, i, "{look:?}");
            assert_eq!(Resolved::from_index(i as u8), *look);
        }
    }

    #[test]
    fn every_palette_matches_the_original_theme_values() {
        // Spot-checks of the ported `Palette.dark/grey/amber/light`
        // (Theme.swift:82–122): backgrounds, type, accent, ink and the sheet.
        assert_eq!(DARK.bg, 0x0A0A0A);
        assert_eq!(DARK.ink, 0xFFFFFF);
        assert_eq!(DARK.accent, 0xFF4A1C);
        assert_eq!(DARK.sheet, 0x141414);
        assert_eq!(GREY.bg, 0x1C1C1C);
        assert_eq!(GREY.panel, 0x232323);
        assert_eq!(GREY.sheet, 0x262626);
        assert_eq!(AMBER.bg, 0x100B06);
        assert_eq!(AMBER.ink, 0xFFE8CC);
        assert_eq!(AMBER.accent, 0xFFA43A);
        assert_eq!(AMBER.sheet_label, 0xB8A182);
        assert_eq!(LIGHT.bg, 0xE3E3E0);
        assert_eq!(LIGHT.panel, 0xF4F4F2);
        assert_eq!(LIGHT.ink, 0x000000);
        assert_eq!(LIGHT.text, 0x1C1C1B);
        assert_eq!(LIGHT.accent, 0xF0451A);
        assert_eq!(LIGHT.sheet, 0xF4F4F2);
        // Light flips the ink so chrome tints (ink at low alpha) read dark.
        let ink = |look: Resolved| look.palette().ink;
        assert!(ink(Resolved::Light) < 0x808080);
        assert!(ink(Resolved::Dark) > 0x808080 && ink(Resolved::Grey) > 0x808080);
        // The palette accessor resolves each look to its own table.
        assert_eq!(*Resolved::Dark.palette(), DARK);
        assert_eq!(*Resolved::Grey.palette(), GREY);
        assert_eq!(*Resolved::Amber.palette(), AMBER);
        assert_eq!(*Resolved::Light.palette(), LIGHT);
    }
}
