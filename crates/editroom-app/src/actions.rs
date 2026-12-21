//! Shell-side action types shared by the views, the backend trait and the
//! E2E script driver: inspector edits, the export sheet's request and the
//! slider/wheel keys used for dragging.

#![allow(dead_code)]

use std::path::PathBuf;

use editroom_project::captions::CaptionAlign;
use editroom_project::{CaptionStyle, FadeCurve, Rgba, TextShadow};

/// A numeric grade field the inspector's sliders edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradeField {
    Exposure,
    Contrast,
    Saturation,
    Temperature,
    Tint,
    ShadowsLevel,
    MidtonesLevel,
    HighlightsLevel,
    LookIntensity,
}

impl GradeField {
    pub fn label(self) -> &'static str {
        match self {
            GradeField::Exposure => "Exposure",
            GradeField::Contrast => "Contrast",
            GradeField::Saturation => "Saturation",
            GradeField::Temperature => "Temperature",
            GradeField::Tint => "Tint",
            GradeField::ShadowsLevel => "Shadows",
            GradeField::MidtonesLevel => "Midtones",
            GradeField::HighlightsLevel => "Highlights",
            GradeField::LookIntensity => "Look",
        }
    }

    pub fn range(self) -> (f64, f64) {
        match self {
            GradeField::Exposure => (-2.0, 2.0),
            GradeField::Contrast => (-50.0, 50.0),
            GradeField::Saturation => (-100.0, 100.0),
            GradeField::Temperature => (-50.0, 50.0),
            GradeField::Tint => (-50.0, 50.0),
            GradeField::ShadowsLevel | GradeField::MidtonesLevel | GradeField::HighlightsLevel => {
                (-100.0, 100.0)
            }
            GradeField::LookIntensity => (0.0, 1.0),
        }
    }
}

/// One of the three colour wheels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelKind {
    Shadows,
    Midtones,
    Highlights,
}

impl WheelKind {
    pub fn key(self) -> &'static str {
        match self {
            WheelKind::Shadows => "wheel-shadows",
            WheelKind::Midtones => "wheel-midtones",
            WheelKind::Highlights => "wheel-highlights",
        }
    }
}

/// Which fade row pair an edit targets (the selected video clip, or its
/// linked audio twin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeTarget {
    Video,
    Audio,
}

/// Transform switches (`Editor::set_track_switch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackSwitchView {
    Hidden,
    Muted,
    Solo,
    Locked,
}

/// Whether a grade `look` names a `.cube` LUT file rather than one of the
/// built-in looks. The original's `GradeBaker` decides the same way: a
/// built-in look's name (or alias) wins, anything else is a file path — no
/// file-name suffix is required. Shared by the inspector's LUT field, the
/// Look/LUT actions and the backend so both ends agree on what is a LUT.
pub fn look_is_lut(look: &str) -> bool {
    let name = look.trim();
    !name.is_empty() && !editroom_render::is_builtin_look(name)
}

/// What a click or drag in the inspector asks the backend to change. Every
/// variant that changes the document goes through one `Editor` API call
/// (one undo step).
#[derive(Clone, Debug, PartialEq)]
pub enum InspectorAction {
    Grade {
        field: GradeField,
        value: f64,
    },
    Wheel {
        wheel: WheelKind,
        /// Unit disc coordinates: x right, y down, clamped to the circle.
        x: f64,
        y: f64,
    },
    Look(Option<String>),
    /// Load a `.cube` LUT file (validated through `editroom_render::CubeLut`)
    /// onto the selected clip's grade, or clear it (`None`).
    SetLut {
        path: Option<String>,
    },
    GradeOff(bool),
    ResetGrade,
    CopyGrade,
    PasteGrade,
    SetTransitionKind {
        /// View clip id of the incoming clip (`TransitionDetail.clip_id`).
        clip: u64,
        kind: String,
    },
    SetTransitionDuration {
        clip: u64,
        duration: f64,
    },
    SetTransitionDirection {
        clip: u64,
        direction: String,
    },
    SetTransitionSoftness {
        clip: u64,
        softness: f64,
    },
    RemoveTransition {
        clip: u64,
    },
    AddDissolve,
    SetSpeed(f64),
    SetRamp {
        on: bool,
        start_speed: Option<f64>,
        end_speed: Option<f64>,
    },
    SetFade {
        target: FadeTarget,
        fade_in: Option<f64>,
        fade_out: Option<f64>,
        in_curve: Option<FadeCurve>,
        out_curve: Option<FadeCurve>,
    },
    SetGain(f64),
    SetEqPreset(Option<usize>),
    ToggleEqOn,
    TrackSwitch {
        switch: TrackSwitchView,
        on: bool,
        /// True for the audio section's controls: the track is the audio
        /// target's (the selected audio clip or the linked twin), not the
        /// primary clip's track.
        audio: bool,
    },
    /// Text style edits (a text clip; one `Editor::set_text_*` undo step).
    SetTextString(String),
    SetTextFont(String),
    SetTextBold(bool),
    SetTextSize(f64),
    SetTextColor {
        r: f64,
        g: f64,
        b: f64,
        a: f64,
    },
    /// A `#RRGGBB` / `#RRGGBBAA` colour typed in the inspector.
    SetTextColorHex(String),
    SetTextPosition {
        x: Option<f64>,
        y: Option<f64>,
    },
    SetTextTracking(Option<f64>),
    SetTextOutline(bool),
    SetTextShadow(bool),
    /// Geometry / blend edits (`Editor::set_transform*`, `set_opacity`,
    /// `set_blend_mode`; one undo step each).
    SetTransformScale(f64),
    SetTransformOffset {
        x: Option<f64>,
        y: Option<f64>,
    },
    SetTransformRotation(f64),
    SetTransformReset,
    SetOpacity(f64),
    SetBlendMode(String),
    /// A control whose model has no public `Editor` setter yet; the backend
    /// reports the reason visibly instead of faking an edit.
    Unsupported(&'static str),
}

/// One edit of the caption track's style (the inspector's Caption panel,
/// `InspectorView.swift:120–275`: `model.setCaptionStyle { ... }`). The
/// change is applied to the snapshot's current style by
/// [`apply_caption_style_change`] and the whole style goes back through
/// `Backend::set_caption_style`, like the original's closures.
#[derive(Clone, Debug, PartialEq)]
pub enum CaptionStyleChange {
    /// Font family; `None` (or empty) is the heavy system font.
    Font(Option<String>),
    /// The weight segment: true is Bold (`bold = None`, the default), false
    /// is Regular (`bold = Some(false)`) — the original's
    /// `$0.bold = i == 1 ? nil : false`.
    Bold(bool),
    /// Point size, rounded to a whole point (range `CaptionStyle::SIZE_RANGE`).
    Size(f64),
    /// Letter spacing %, rounded to 0.1 and `None` at 0.
    Tracking(Option<f64>),
    /// Alignment; Center is `None` (the default).
    Align(CaptionAlign),
    /// Words appear as they are said (`Some(true)`) or the caption shows
    /// whole (`None`).
    Reveal(bool),
    TextColor(Rgba),
    Highlight(bool),
    HighlightColor(Rgba),
    Outline(bool),
    OutlineColor(Rgba),
    /// The shadow section's eye: toggles `shadow.on` (creating the default
    /// shadow, off, when there is none).
    ShadowToggle,
    /// A shadow field edit: creates the shadow with `on = true` when there
    /// is none (the original `var v = s.shadow ?? TextShadow(); v.on = true`).
    ShadowColor(Rgba),
    ShadowOpacity(f64),
    ShadowBlur(f64),
    ShadowDistance(f64),
    /// Degrees clockwise from up; 180 (straight down) is `None`.
    ShadowAngle(Option<f64>),
    /// Shadow › Reset: removes the shadow (`shadow = None`).
    ShadowReset,
    /// The caption's across position as a fraction (None clears the move).
    X(Option<f64>),
    /// The caption's y as a fraction.
    Y(f64),
    /// Transform › Reset: `x = None`, `y = restY`.
    TransformReset,
}

/// Applies one caption style change to `style` (the original inspector's
/// `setCaptionStyle` closures, including their rounding and nil-at-default
/// rules). Pure so the inspector, the script driver and the tests agree on
/// every field.
pub fn apply_caption_style_change(style: &mut CaptionStyle, change: &CaptionStyleChange) {
    let rest_y = CaptionStyle::default().y;
    match change {
        CaptionStyleChange::Font(name) => {
            let name = name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("system"))
                .map(str::to_owned);
            style.font_name = name;
        }
        CaptionStyleChange::Bold(bold) => style.bold = if *bold { None } else { Some(false) },
        CaptionStyleChange::Size(size) => {
            style.size = size
                .round()
                .clamp(CaptionStyle::SIZE_RANGE.0, CaptionStyle::SIZE_RANGE.1);
        }
        CaptionStyleChange::Tracking(tracking) => {
            style.tracking = tracking
                .map(|v| (v * 10.0).round() / 10.0)
                .map(|v| {
                    v.clamp(
                        CaptionStyle::TRACKING_RANGE.0,
                        CaptionStyle::TRACKING_RANGE.1,
                    )
                })
                .filter(|v| v.abs() >= 0.05);
        }
        CaptionStyleChange::Align(align) => {
            style.align = if *align == CaptionAlign::Center {
                None
            } else {
                Some(*align)
            };
        }
        CaptionStyleChange::Reveal(on) => style.reveal = on.then_some(true),
        CaptionStyleChange::TextColor(color) => style.text_color = *color,
        CaptionStyleChange::Highlight(on) => style.highlight = *on,
        CaptionStyleChange::HighlightColor(color) => style.highlight_color = *color,
        CaptionStyleChange::Outline(on) => style.outline = *on,
        CaptionStyleChange::OutlineColor(color) => style.outline_color = *color,
        CaptionStyleChange::ShadowToggle => {
            let mut v = style.shadow.clone().unwrap_or(TextShadow {
                on: false,
                ..TextShadow::default()
            });
            v.on = !v.on;
            style.shadow = Some(v);
        }
        CaptionStyleChange::ShadowColor(color) => {
            let v = shadow_on(style);
            v.color = *color;
        }
        CaptionStyleChange::ShadowOpacity(opacity) => {
            let v = shadow_on(style);
            v.opacity = (opacity * 100.0).round() / 100.0;
            v.opacity = v.opacity.clamp(0.0, 1.0);
        }
        CaptionStyleChange::ShadowBlur(blur) => {
            let v = shadow_on(style);
            v.blur = blur.round().clamp(0.0, 400.0);
        }
        CaptionStyleChange::ShadowDistance(distance) => {
            let v = shadow_on(style);
            v.distance = distance.round().clamp(0.0, 400.0);
        }
        CaptionStyleChange::ShadowAngle(angle) => {
            let v = shadow_on(style);
            v.angle = angle
                .map(|a| a.round())
                .filter(|a| (*a - 180.0).abs() > 0.5);
        }
        CaptionStyleChange::ShadowReset => style.shadow = None,
        CaptionStyleChange::X(x) => style.x = x.map(|v| v.clamp(0.0, 1.0)),
        CaptionStyleChange::Y(y) => style.y = y.clamp(0.1, 0.95),
        CaptionStyleChange::TransformReset => {
            style.x = None;
            style.y = rest_y;
        }
    }
}

/// The shadow a field edit works on: the existing one, or a default with
/// `on = true` (the original's `var v = s.shadow ?? TextShadow(); v.on = true`).
fn shadow_on(style: &mut CaptionStyle) -> &mut TextShadow {
    let shadow = style.shadow.get_or_insert_with(TextShadow::default);
    shadow.on = true;
    shadow
}

/// The caption style with everything but shadow/x/y back to how captions
/// first had it — the original's `plainStyle` (the Style section's Reset
/// enablement and `reset_caption_style`'s result).
pub fn plain_caption_style(style: &CaptionStyle) -> CaptionStyle {
    CaptionStyle {
        shadow: style.shadow.clone(),
        x: style.x,
        y: style.y,
        ..CaptionStyle::default()
    }
}

/// The export sheet's request to the backend.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportRequest {
    pub output: PathBuf,
    pub overwrite: bool,
    /// "video" (container applies), "wav" (48 kHz 24-bit PCM audio) or
    /// "fcpxml" (FCPXML 1.10 timeline referencing the source media).
    pub format: String,
    /// "mp4", "mov", "mkv" or "webm".
    pub container: String,
    /// "original", "vertical", "square", "custom".
    pub shape: String,
    /// Output height (short side for the tall shapes); `None` keeps the size.
    pub height: Option<u32>,
    /// Custom output size for `shape == "custom"`.
    pub custom: Option<(u32, u32)>,
    /// "high" or "web".
    pub quality: String,
    pub loudness: Option<f64>,
    pub true_peak: Option<f64>,
    pub range_only: bool,
    pub include_audio: bool,
    /// Which part of the picture the crop keeps, as the crop window's centre
    /// (0…1 across and down; (0.5, 0.5) is the middle) — the original export
    /// sheet's `settings.reframe`. Only used when the output crops the
    /// sequence (shape/aspect differs); the export clamps it so the window
    /// stays inside the picture.
    pub reframe: (f64, f64),
}

impl ExportRequest {
    /// The output size this request asks for, given the sequence's size.
    /// Shared by the export pipeline and the export sheet's preview so the
    /// crop frame on screen is the window the export really keeps.
    pub fn output_size(&self, project_width: u32, project_height: u32) -> (u32, u32) {
        export_output_size(project_width, project_height, self)
    }

    /// Whether the output crops the sequence's picture: the aspect differs by
    /// more than `editroom_render::reframe::cover_canvas`'s own tolerance
    /// (0.001), so the export sheet's crop frame appears exactly when the
    /// compositor really crops around the centre.
    pub fn crops(&self, project_width: u32, project_height: u32) -> bool {
        // WAV is sound and FCPXML references the sequence as it stands: the
        // picture crop (and its preview frame) applies to video only.
        if self.format != "video" {
            return false;
        }
        let (out_w, out_h) = self.output_size(project_width, project_height);
        let project_aspect = project_width as f64 / project_height.max(1) as f64;
        let out_aspect = out_w as f64 / out_h.max(1) as f64;
        (out_aspect - project_aspect).abs() > 0.001
    }
}

/// Output pixels for an export request (`ExportSettings.renderSize(for:)`):
/// tall shapes name their short side, custom keeps its own aspect and
/// `original` keeps the sequence's (scaled to `height` when given). Even
/// dimensions only.
pub fn export_output_size(width: u32, height: u32, request: &ExportRequest) -> (u32, u32) {
    let even = |v: f64| -> u32 { (((v / 2.0).round()) * 2.0).max(2.0) as u32 };
    let pw = width.max(1);
    let ph = height.max(1);
    match request.shape.as_str() {
        "vertical" => {
            let short = f64::from(request.height.unwrap_or(pw.min(ph)));
            (even(short), even(short * 16.0 / 9.0))
        }
        "square" => {
            let short = f64::from(request.height.unwrap_or(pw.min(ph)));
            (even(short), even(short))
        }
        "custom" => {
            let (cw, ch) = request.custom.unwrap_or((pw, ph));
            if let Some(h) = request.height {
                // A custom aspect scaled to the chosen height: keep w:h.
                let w = if ch == 0 {
                    cw
                } else {
                    (f64::from(h) * f64::from(cw) / f64::from(ch)).round() as u32
                };
                (even(f64::from(w.max(1))), even(f64::from(h.max(1))))
            } else {
                (even(f64::from(cw.max(1))), even(f64::from(ch.max(1))))
            }
        }
        _ => {
            if let Some(h) = request.height {
                let w = f64::from(h) * f64::from(pw) / f64::from(ph);
                (even(w), even(f64::from(h)))
            } else {
                (even(f64::from(pw)), even(f64::from(ph)))
            }
        }
    }
}

impl Default for ExportRequest {
    fn default() -> Self {
        ExportRequest {
            output: PathBuf::new(),
            overwrite: false,
            format: "video".into(),
            container: "mp4".into(),
            shape: "original".into(),
            height: None,
            custom: None,
            quality: "high".into(),
            loudness: None,
            true_peak: None,
            range_only: false,
            include_audio: true,
            reframe: (0.5, 0.5),
        }
    }
}

/// The caption panel's sliders (`InspectorView.swift:150–240`: Style › Size
/// and Tracking, the Shadow section's Opacity/Blur/Distance/Angle and the
/// Transform section's X/Y). Their ranges and conversions depend on the
/// current style and the project size, so the pure math lives in
/// `inspector::caption_slider_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionSlider {
    Size,
    Tracking,
    ShadowOpacity,
    ShadowBlur,
    ShadowDistance,
    ShadowAngle,
    X,
    Y,
}

impl CaptionSlider {
    /// The inspector row id / element id of the slider (also the
    /// `UiState::slider_draft` key).
    pub fn row_id(self) -> &'static str {
        match self {
            CaptionSlider::Size => "caption-size",
            CaptionSlider::Tracking => "caption-tracking",
            CaptionSlider::ShadowOpacity => "caption-shadow-opacity",
            CaptionSlider::ShadowBlur => "caption-shadow-blur",
            CaptionSlider::ShadowDistance => "caption-shadow-distance",
            CaptionSlider::ShadowAngle => "caption-shadow-angle",
            CaptionSlider::X => "caption-x",
            CaptionSlider::Y => "caption-y",
        }
    }

    /// Parses the script spelling back to a slider.
    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "size" => CaptionSlider::Size,
            "tracking" => CaptionSlider::Tracking,
            "shadow_opacity" | "opacity" => CaptionSlider::ShadowOpacity,
            "shadow_blur" | "blur" => CaptionSlider::ShadowBlur,
            "shadow_distance" | "distance" => CaptionSlider::ShadowDistance,
            "shadow_angle" | "angle" => CaptionSlider::ShadowAngle,
            "x" => CaptionSlider::X,
            "y" => CaptionSlider::Y,
            _ => return None,
        })
    }
}

/// The caption colour palette's swatches (the colour popover's grid): the
/// original caption rows use macOS's `ColorPicker`/`NSColorPanel` and keep
/// no palette of their own, so this starts with the caption model's own
/// defaults (white text, black outline, the warm highlight `#FFD640`) and a
/// small standard set; the hex field stays for any custom colour.
/// `#RRGGBB`, opaque.
pub const CAPTION_PALETTE: [u32; 12] = [
    0xFFFFFF, // white (default text)
    0x000000, // black (default outline)
    0xFFD640, // warm yellow (default word highlight: 1.0, 0.84, 0.25)
    0xFF3B30, // red
    0xFF9500, // orange
    0xFFCC00, // yellow
    0x34C759, // green
    0x5AC8FA, // teal
    0x007AFF, // blue
    0xAF52DE, // purple
    0xFF2D55, // pink
    0x8E8E93, // grey
];

/// One palette swatch as RGBA (0…1) and its `#RRGGBB` text.
pub fn caption_palette_color(index: usize) -> Option<(Rgba, String)> {
    let hex = *CAPTION_PALETTE.get(index)?;
    let channel = |shift: u32| f64::from((hex >> shift) & 0xFF) / 255.0;
    Some((
        Rgba {
            r: channel(16),
            g: channel(8),
            b: channel(0),
            a: 1.0,
        },
        format!("#{hex:06X}"),
    ))
}

/// A slider drag's identity: which slider is being dragged and its bounds,
/// so pointer positions can be mapped to values across mouse-move events.
#[derive(Clone, Debug, PartialEq)]
pub struct SliderKey {
    /// Stable id ("grade-exposure", "fade-video-in", …).
    pub id: &'static str,
    /// What a value at the current position means.
    pub action: SliderAction,
}

/// How a slider's 0…1 position maps to an `InspectorAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderAction {
    Grade(GradeField),
    /// Transition duration/softness carry the incoming clip's view id
    /// (`TransitionDetail.clip_id`) so the edit targets that exact clip.
    TransitionDuration(u64),
    TransitionSoftness(u64),
    Speed,
    RampStartSpeed,
    RampEndSpeed,
    FadeIn(FadeTarget),
    FadeOut(FadeTarget),
    Gain,
    TextSize,
    TextX,
    TextY,
    TextTracking,
    TransformScale,
    TransformX,
    TransformY,
    TransformRotation,
    Opacity,
    Caption(CaptionSlider),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_is_lut_follows_builtin_look_names_not_a_suffix() {
        // Built-in look names (and their aliases) are looks, never LUT files.
        for name in editroom_render::builtin_look_names() {
            assert!(!look_is_lut(name), "{name}");
        }
        // A path is a LUT file whatever its extension; the original accepts
        // any parseable file as a look and requires no `.cube` suffix.
        assert!(look_is_lut("/tmp/grade.cube"));
        assert!(look_is_lut("/tmp/grade.cub"));
        assert!(look_is_lut("  /tmp/grade  "));
        // An empty look is no look at all.
        assert!(!look_is_lut(""));
        assert!(!look_is_lut("   "));
    }
}
