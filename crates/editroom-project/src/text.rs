//! Colour and title style value types, translated from the original
//! `Model/Project.swift` (`RGBA`, `TextStyle`, `TextOutline`, `TextShadow`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A straight (non-premultiplied) sRGB colour with alpha, 0...1
/// (original `RGBA`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const WHITE: Rgba = Rgba {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    pub const BLACK: Rgba = Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    /// The default clip body colour (`RGBA(r: 0.16, g: 0.16, b: 0.2, a: 1)`).
    pub fn clip_default() -> Rgba {
        Rgba {
            r: 0.16,
            g: 0.16,
            b: 0.2,
            a: 1.0,
        }
    }
}

impl Default for Rgba {
    fn default() -> Self {
        Rgba::WHITE
    }
}

/// A title's outline; `width` is in points of a 1080-pixel-tall frame, like
/// the text's size (original `TextOutline`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextOutline {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "black_color")]
    pub color: Rgba,
    #[serde(default = "default_outline_width")]
    pub width: f64,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_true() -> bool {
    true
}

fn black_color() -> Rgba {
    Rgba::BLACK
}

fn default_outline_width() -> f64 {
    6.0
}

impl Default for TextOutline {
    fn default() -> Self {
        TextOutline {
            on: true,
            color: Rgba::BLACK,
            width: 6.0,
            other: BTreeMap::new(),
        }
    }
}

/// A title's drop shadow: `distance` away towards `angle`, softened by
/// `blur`, in points of a 1080-pixel-tall frame; `opacity` 0...1
/// (original `TextShadow`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextShadow {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "black_color")]
    pub color: Rgba,
    #[serde(default = "default_shadow_opacity")]
    pub opacity: f64,
    #[serde(default = "default_shadow_blur")]
    pub blur: f64,
    #[serde(default = "default_shadow_distance")]
    pub distance: f64,
    /// Degrees clockwise from straight up; `None` is straight down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_shadow_opacity() -> f64 {
    0.6
}

fn default_shadow_blur() -> f64 {
    14.0
}

fn default_shadow_distance() -> f64 {
    5.0
}

impl Default for TextShadow {
    fn default() -> Self {
        TextShadow {
            on: true,
            color: Rgba::BLACK,
            opacity: 0.6,
            blur: 14.0,
            distance: 5.0,
            angle: None,
            other: BTreeMap::new(),
        }
    }
}

impl TextShadow {
    /// The shadow's offset at `scale` points per point, in y-up coordinates
    /// (original `TextShadow.offset(scale:)`).
    pub fn offset(&self, scale: f64) -> (f64, f64) {
        match self.angle {
            None => (0.0, -self.distance * scale),
            Some(angle) => {
                let a = angle.to_radians();
                (
                    (a.sin() * self.distance) * scale,
                    (a.cos() * self.distance) * scale,
                )
            }
        }
    }
}

/// A title's text and look (original `TextStyle`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    #[serde(default = "default_text_string")]
    pub string: String,
    /// Font family; empty means the system font.
    #[serde(rename = "fontName", default = "default_font_name")]
    pub font_name: String,
    #[serde(default = "default_true")]
    pub bold: bool,
    /// Point size relative to a 1080px tall frame.
    #[serde(default = "default_text_size")]
    pub size: f64,
    #[serde(default)]
    pub color: Rgba,
    #[serde(default = "default_half")]
    pub x: f64,
    #[serde(default = "default_half")]
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<TextOutline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TextShadow>,
    /// Space added between letters as a percentage of the type size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_text_string() -> String {
    "Text".to_owned()
}

fn default_font_name() -> String {
    "Helvetica".to_owned()
}

fn default_text_size() -> f64 {
    110.0
}

fn default_half() -> f64 {
    0.5
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            string: "Text".to_owned(),
            font_name: "Helvetica".to_owned(),
            bold: true,
            size: 110.0,
            color: Rgba::WHITE,
            x: 0.5,
            y: 0.5,
            outline: None,
            shadow: None,
            tracking: None,
            other: BTreeMap::new(),
        }
    }
}

impl TextStyle {
    /// Whether the outline is drawn (`showsOutline`).
    pub fn shows_outline(&self) -> bool {
        self.outline.as_ref().is_some_and(|o| o.on && o.width > 0.0)
    }

    /// Whether the shadow is drawn (`showsShadow`).
    pub fn shows_shadow(&self) -> bool {
        self.shadow.as_ref().is_some_and(|s| s.on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_style_defaults_and_known_keys_match_the_original() {
        let style: TextStyle = serde_json::from_str(
            r#"{"string":"Hi","fontName":"Menlo","bold":false,"size":72,
                "color":{"r":1,"g":0,"b":0,"a":1},"x":0.25,"y":0.75,
                "outline":{"on":true,"color":{"r":0,"g":0,"b":0,"a":1},"width":4}}"#,
        )
        .expect("text style");
        assert_eq!(style.string, "Hi");
        assert_eq!(style.font_name, "Menlo");
        assert!(!style.bold);
        assert_eq!(style.size, 72.0);
        assert!(style.shows_outline());
        assert!(!style.shows_shadow());
        let back = serde_json::to_value(&style).expect("json");
        assert_eq!(back["outline"]["width"], 4.0);
        assert!(back.get("shadow").is_none(), "unset optionals are omitted");
    }

    #[test]
    fn unknown_fields_in_style_nested_types_and_shadow_survive() {
        let shadow: TextShadow =
            serde_json::from_str(r#"{"on":true,"blur":3,"mystery":7}"#).expect("shadow");
        assert_eq!(shadow.other.get("mystery"), Some(&Value::from(7)));
        let encoded = serde_json::to_value(&shadow).expect("json");
        assert_eq!(encoded["mystery"], 7);

        let style: TextStyle =
            serde_json::from_str(r#"{"string":"x","future":"keep"}"#).expect("style");
        assert_eq!(style.other.get("future"), Some(&Value::from("keep")));
        assert!(!style.shows_outline());
    }

    #[test]
    fn shadow_offset_is_down_without_angle_and_clamped_otherwise() {
        let down = TextShadow {
            distance: 5.0,
            ..Default::default()
        };
        assert_eq!(down.offset(2.0), (0.0, -10.0));
        let right = TextShadow {
            distance: 5.0,
            angle: Some(90.0),
            ..Default::default()
        };
        let (x, y) = right.offset(2.0);
        assert!((x - 10.0).abs() < 1e-9 && y.abs() < 1e-9);
    }
}
