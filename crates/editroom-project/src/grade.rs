//! Per-clip colour correction, translated from the original
//! `Model/ColorGrade.swift`: the parameters, the wheel offsets and the list
//! of built-in looks. The pixel maths (baking the grade into a colour cube,
//! reading `.cube` files) belongs to the renderer; this module owns the
//! model the renderer and the project file share.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::effects::{HueSaturation, LevelsAdjust};

/// A wheel position inside the unit circle: x right, y down. Red sits at
/// 0°, green at 120°, blue at 240° (original `WheelPoint`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct WheelPoint {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

impl WheelPoint {
    /// The RGB offset this wheel position adds, before weighting by tonal
    /// range (original `WheelPoint.offset`).
    pub fn offset(&self) -> (f64, f64, f64) {
        let m = (self.x * self.x + self.y * self.y).sqrt().min(1.0) * 0.22;
        if m <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let a = self.y.atan2(self.x);
        let third = 2.0 * std::f64::consts::PI / 3.0;
        (a.cos() * m, (a - third).cos() * m, (a + third).cos() * m)
    }
}

/// Per-clip colour correction: an optional look, five basic adjustments and
/// three tint wheels (original `ColorGrade`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorGrade {
    /// A built-in look's name, or the path of a `.cube` file. `None` for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    #[serde(rename = "lookIntensity", default = "default_look_intensity")]
    pub look_intensity: f64,
    /// Stops, -2...2.
    #[serde(default)]
    pub exposure: f64,
    /// -50...50.
    #[serde(default)]
    pub contrast: f64,
    /// -100...100.
    #[serde(default)]
    pub saturation: f64,
    /// -50...50, negative is cooler.
    #[serde(default)]
    pub temperature: f64,
    /// -50...50, positive is toward magenta.
    #[serde(default)]
    pub tint: f64,
    #[serde(default)]
    pub shadows: WheelPoint,
    #[serde(default)]
    pub midtones: WheelPoint,
    #[serde(default)]
    pub highlights: WheelPoint,
    #[serde(rename = "shadowsLevel", default)]
    pub shadows_level: f64,
    #[serde(rename = "midtonesLevel", default)]
    pub midtones_level: f64,
    #[serde(rename = "highlightsLevel", default)]
    pub highlights_level: f64,
    /// Switched off (Grade's eye): kept, but shown and exported without it.
    #[serde(default)]
    pub off: bool,
    /// A `.cube` look made for Log footage: an Apple Log clip's original
    /// image goes to it, not converted to Rec.709 first.
    #[serde(rename = "lookIsLog", default, skip_serializing_if = "Option::is_none")]
    pub look_is_log: Option<bool>,
    /// Fields this crate doesn't model yet, kept verbatim.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_look_intensity() -> f64 {
    1.0
}

impl Default for ColorGrade {
    fn default() -> Self {
        ColorGrade {
            look: None,
            look_intensity: 1.0,
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: WheelPoint::default(),
            midtones: WheelPoint::default(),
            highlights: WheelPoint::default(),
            shadows_level: 0.0,
            midtones_level: 0.0,
            highlights_level: 0.0,
            off: false,
            look_is_log: None,
            other: BTreeMap::new(),
        }
    }
}

impl ColorGrade {
    /// The look is a `.cube` file (not one of Editroom's own)
    /// (original `hasCubeLook`).
    pub fn has_cube_look(&self) -> bool {
        self.look
            .as_deref()
            .is_some_and(|look| !is_built_in_look(look))
    }

    /// An Apple Log clip with this grade keeps its Log image for the look
    /// (original `keepsLog`).
    pub fn keeps_log(&self) -> bool {
        !self.off && self.has_cube_look() && self.look_is_log == Some(true)
    }

    /// No look and every adjustment at zero (original `isNeutral`).
    pub fn is_neutral(&self) -> bool {
        self.look.is_none()
            && self.exposure == 0.0
            && self.contrast == 0.0
            && self.saturation == 0.0
            && self.temperature == 0.0
            && self.tint == 0.0
            && self.shadows == WheelPoint::default()
            && self.midtones == WheelPoint::default()
            && self.highlights == WheelPoint::default()
            && self.shadows_level == 0.0
            && self.midtones_level == 0.0
            && self.highlights_level == 0.0
    }

    /// Whether the grade changes the picture: not neutral and not switched off.
    pub fn is_graded(&self) -> bool {
        !self.is_neutral() && !self.off
    }

    /// The label the inspector shows for the look (original `lookLabel`).
    pub fn look_label(&self) -> String {
        match &self.look {
            None => "None".to_owned(),
            Some(look) if is_built_in_look(look) => look.clone(),
            Some(path) => Path::new(path)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone()),
        }
    }

    /// A level as the even (grey) offset it adds across its range: ±100 is
    /// ±0.2 (original `ColorGrade.levelOffset`).
    pub fn level_offset(level: f64) -> f64 {
        level.clamp(-100.0, 100.0) / 100.0 * 0.2
    }
}

/// The built-in looks the menu offers, in order (original `BuiltInLook.all`).
pub const BUILT_IN_LOOKS: &[&str] = &[
    "Warm film",
    "Golden hour",
    "Film print",
    "Teal and orange",
    "Pastel",
    "Bleach bypass",
    "Mono",
    "Cool night",
];

/// Looks no longer offered but still read, so older projects look the same
/// (original `BuiltInLook.retired`).
pub const RETIRED_LOOKS: &[&str] = &["Faded"];

/// Whether `name` is one of the built-in looks (current or retired).
pub fn is_built_in_look(name: &str) -> bool {
    BUILT_IN_LOOKS.contains(&name) || RETIRED_LOOKS.contains(&name)
}

/// A copy/paste grade carrier: the clip's colour grade, hue/saturation and
/// levels together (original `EditorModel.GradeCopy`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GradeCopy {
    pub color: Option<ColorGrade>,
    pub hue_saturation: Option<HueSaturation>,
    pub levels: Option<LevelsAdjust>,
}

impl GradeCopy {
    /// Nothing copied (original `isEmpty`).
    pub fn is_empty(&self) -> bool {
        self.color.is_none() && self.hue_saturation.is_none() && self.levels.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_key_names_match_the_original() {
        let grade: ColorGrade =
            serde_json::from_str(r#"{"look":"Film print","shadowsLevel":12,"tint":-3}"#)
                .expect("grade");
        assert_eq!(grade.look.as_deref(), Some("Film print"));
        assert_eq!(grade.look_intensity, 1.0);
        assert_eq!(grade.shadows_level, 12.0);
        assert_eq!(grade.tint, -3.0);
        assert_eq!(grade.exposure, 0.0);
        assert!(!grade.off);
        assert!(!grade.is_neutral());
        let json = serde_json::to_value(&grade).expect("json");
        assert_eq!(json["lookIntensity"], 1.0);
        assert_eq!(json["shadowsLevel"], 12.0);
        assert_eq!(json["highlights"]["x"], 0.0);
        assert!(json.get("lookIsLog").is_none());
    }

    #[test]
    fn neutral_and_graded_flags() {
        assert!(ColorGrade::default().is_neutral());
        assert!(!ColorGrade::default().is_graded());
        let mut g = ColorGrade {
            look_intensity: 0.4,
            ..ColorGrade::default()
        };
        assert!(
            g.is_neutral(),
            "intensity alone does not count without a look"
        );
        g.exposure = 0.5;
        assert!(!g.is_neutral());
        assert!(g.is_graded());
        g.off = true;
        assert!(!g.is_graded(), "the eye switch turns the grade off");
        let with_look = ColorGrade {
            look: Some("Mono".into()),
            ..ColorGrade::default()
        };
        assert!(!with_look.is_neutral());
        assert!(with_look.is_graded());
    }

    #[test]
    fn unknown_fields_survive_and_cube_look_helpers_work() {
        let grade: ColorGrade = serde_json::from_str(
            r#"{"amount":0.8,"look":"/Users/me/Luts/kodak_2383.cube","lookIsLog":true}"#,
        )
        .expect("grade");
        assert_eq!(grade.other.get("amount"), Some(&Value::from(0.8)));
        assert!(grade.has_cube_look());
        assert!(grade.keeps_log());
        assert_eq!(grade.look_label(), "kodak_2383");
        let builtin = ColorGrade {
            look: Some("Golden hour".into()),
            ..ColorGrade::default()
        };
        assert!(!builtin.has_cube_look());
        assert_eq!(builtin.look_label(), "Golden hour");
        assert!(is_built_in_look("Faded"), "retired looks are read back");
    }

    #[test]
    fn wheel_offset_follows_the_colour_wheel() {
        let red = WheelPoint { x: 1.0, y: 0.0 }.offset();
        assert!((red.0 - 0.22).abs() < 1e-9);
        assert!((red.1 - (-0.11)).abs() < 1e-9);
        assert!((red.2 - (-0.11)).abs() < 1e-9);
        let center = WheelPoint::default().offset();
        assert_eq!(center, (0.0, 0.0, 0.0));
        let far = WheelPoint { x: 3.0, y: 4.0 }.offset();
        let len = (far.0 * far.0 + far.1 * far.1 + far.2 * far.2).sqrt();
        assert!(
            len <= 0.22 * 1.5 + 1e-9,
            "clamped to the unit circle: {len}"
        );
        assert_eq!(ColorGrade::level_offset(100.0), 0.2);
        assert_eq!(ColorGrade::level_offset(-100.0), -0.2);
        assert_eq!(ColorGrade::level_offset(500.0), 0.2);
    }
}
