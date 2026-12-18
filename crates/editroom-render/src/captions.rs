//! Caption overlay rendering from the project crate's laid-out
//! [`editroom_project::CaptionBlock`]s.
//!
//! The core crate owns the layout ([`editroom_project::CaptionLayout::blocks`],
//! which needs the transcripts and caption fixes); this module turns the
//! blocks at a timeline time into a [`TextSpec`] and composites them onto a
//! frame with the same text rasteriser the compositor uses.
//!
//! Style mapping (`CaptionStyle` → [`TextSpec`]):
//! - `size` is passed through (both are 1080-relative point sizes; the
//!   renderer scales by frame height, so on a 16:9 frame this matches the
//!   original's "relative to the frame's shorter side");
//! - `font_name`, `bold` (`is_bold`), `text_color`, `tracking`, `shadow`
//!   map directly;
//! - `outline` draws a black/`outline_color` stroke of [`CAPTION_OUTLINE_WIDTH`]
//!   (1080-relative) — the original's fixed caption edge width;
//! - `x`/`y` come from `CaptionStyle::across()` / `y`, and `align` from
//!   `alignment()`;
//! - `reveal` shows the words whose start time has passed; the word being
//!   said is reported by [`caption_active_word`] (a single [`TextSpec`] is
//!   one colour, so per-word highlight colouring is left to callers drawing
//!   word by word).

use editroom_project::captions::CaptionAlign;
use editroom_project::{CaptionBlock, CaptionStyle};

use crate::blend::{BlendMode, composite_pixel};
use crate::error::Result;
use crate::frame::{Frame, Rgba};
use crate::text::{TextAlign, TextOutline, TextShadow, TextSpec, text_frame};

/// Outline width in 1080-relative points for captions with `outline` on.
pub const CAPTION_OUTLINE_WIDTH: f32 = 4.0;

fn to_rgba(color: editroom_project::Rgba) -> Rgba {
    Rgba::new(
        color.r as f32,
        color.g as f32,
        color.b as f32,
        color.a as f32,
    )
}

fn to_align(align: CaptionAlign) -> TextAlign {
    match align {
        CaptionAlign::Left => TextAlign::Left,
        CaptionAlign::Center => TextAlign::Center,
        CaptionAlign::Right => TextAlign::Right,
    }
}

/// The index of the word being spoken at `t` inside `block` (`None` when
/// the block is not active or every word is still ahead).
pub fn caption_active_word(block: &CaptionBlock, t: f64) -> Option<usize> {
    if t < block.start || t >= block.end {
        return None;
    }
    block
        .words
        .iter()
        .enumerate()
        .rev()
        .find(|(_, word)| word.start <= t + 1e-6)
        .map(|(index, _)| index)
}

/// The text a block shows at timeline time `t`: `None` when the block is not
/// active or has nothing to show yet (a revealing caption before its first
/// word starts). With `reveal` only the words said so far are shown; with
/// `highlight` the active word is still included (colour is the caller's).
pub fn caption_text(style: &CaptionStyle, block: &CaptionBlock, t: f64) -> Option<String> {
    if t < block.start || t >= block.end {
        return None;
    }
    if block.words.is_empty() {
        return None;
    }
    if style.reveals() {
        let shown: Vec<&str> = block
            .words
            .iter()
            .filter(|word| word.start <= t + 1e-6)
            .map(|word| word.text.as_str())
            .collect();
        if shown.is_empty() {
            return None;
        }
        return Some(shown.join(" "));
    }
    let text = block.text();
    (!text.is_empty()).then_some(text)
}

/// The caption's [`TextSpec`] at timeline time `t`, or `None` if the block is
/// not drawn then.
pub fn caption_text_spec(style: &CaptionStyle, block: &CaptionBlock, t: f64) -> Option<TextSpec> {
    let text = caption_text(style, block, t)?;
    // One TextSpec has one colour: the whole caption uses the text colour;
    // callers drawing word by word use `caption_active_word` with
    // `style.highlight_color` for the active word.
    let color = style.text_color;
    let outline = (style.outline && style.outline_color.a > 0.0).then(|| TextOutline {
        color: to_rgba(style.outline_color),
        width: CAPTION_OUTLINE_WIDTH,
    });
    let shadow = style
        .shadow
        .as_ref()
        .filter(|shadow| shadow.on)
        .map(|shadow| TextShadow {
            color: to_rgba(shadow.color),
            opacity: shadow.opacity as f32,
            blur: shadow.blur as f32,
            distance: shadow.distance as f32,
            angle: shadow.angle.map(|angle| angle as f32),
        });
    Some(TextSpec {
        text,
        font_name: style.font_name.clone().unwrap_or_default(),
        font_path: None,
        bold: style.is_bold(),
        size: style.size as f32,
        color: to_rgba(color),
        x: style.across() as f32,
        y: style.y as f32,
        align: to_align(style.alignment()),
        outline,
        shadow,
        tracking: style.tracking.unwrap_or(0.0) as f32,
    })
}

/// Composites every active caption block onto `frame` at timeline time `t`
/// with the given style (in block order; later blocks draw over earlier
/// ones). Returns whether anything was drawn.
pub fn composite_captions(
    frame: &mut Frame,
    style: &CaptionStyle,
    blocks: &[CaptionBlock],
    t: f64,
) -> Result<bool> {
    let mut drew = false;
    for block in blocks {
        let Some(spec) = caption_text_spec(style, block, t) else {
            continue;
        };
        let layer = text_frame(&spec, frame.width, frame.height)?;
        composite_over(frame, &layer, 1.0);
        drew = true;
    }
    Ok(drew)
}

/// Alpha-composites an RGBA `layer` over `frame` (Normal blend).
fn composite_over(frame: &mut Frame, layer: &Frame, opacity: f32) {
    if frame.width != layer.width || frame.height != layer.height {
        return;
    }
    let opaque = layer.data.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    if opaque {
        frame.data.copy_from_slice(&layer.data);
        return;
    }
    for (dst, src) in frame
        .data
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(layer.data.as_chunks::<4>().0.iter())
    {
        if src[3] == 0 {
            continue;
        }
        let under = Rgba::new(
            f32::from(dst[2]) / 255.0,
            f32::from(dst[1]) / 255.0,
            f32::from(dst[0]) / 255.0,
            f32::from(dst[3]) / 255.0,
        );
        let top = Rgba::new(
            f32::from(src[2]) / 255.0,
            f32::from(src[1]) / 255.0,
            f32::from(src[0]) / 255.0,
            f32::from(src[3]) / 255.0,
        );
        let out = composite_pixel(under, top, opacity, BlendMode::Normal);
        let bytes = out.to_bgra_u8();
        dst.copy_from_slice(&bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_project::captions::CaptionWord;

    fn block() -> CaptionBlock {
        CaptionBlock {
            clip_id: editroom_project::ClipId::new_v4(),
            asset_id: editroom_project::AssetId::new_v4(),
            start: 1.0,
            end: 3.0,
            words: vec![
                CaptionWord {
                    start: 1.0,
                    end: 1.8,
                    text: "Hello".to_string(),
                    source: 0.0,
                    covers: vec![0.0],
                },
                CaptionWord {
                    start: 1.8,
                    end: 2.6,
                    text: "world".to_string(),
                    source: 0.8,
                    covers: vec![0.8],
                },
            ],
        }
    }

    #[test]
    fn active_word_and_reveal_follow_time() {
        let style = CaptionStyle {
            reveal: Some(true),
            ..CaptionStyle::default()
        };
        let b = block();
        assert_eq!(caption_active_word(&b, 0.5), None);
        assert_eq!(caption_active_word(&b, 1.2), Some(0));
        assert_eq!(caption_active_word(&b, 2.0), Some(1));
        assert!(caption_text(&style, &b, 0.5).is_none());
        assert_eq!(caption_text(&style, &b, 1.2).as_deref(), Some("Hello"));
        assert_eq!(
            caption_text(&style, &b, 2.2).as_deref(),
            Some("Hello world")
        );
        assert!(caption_text(&style, &b, 3.0).is_none(), "block ended");
    }

    #[test]
    fn spec_carries_style_and_composite_changes_pixels() {
        let style = CaptionStyle {
            size: 80.0,
            outline: true,
            ..CaptionStyle::default()
        };
        let b = block();
        let spec = caption_text_spec(&style, &b, 2.0).expect("active");
        assert_eq!(spec.text, "Hello world");
        assert_eq!(spec.size, 80.0);
        assert_eq!(spec.x, 0.5);
        assert_eq!(spec.y, 0.78);
        assert!(spec.outline.is_some());
        assert!(caption_text_spec(&style, &b, 0.5).is_none());

        let mut frame = Frame::filled(320, 180, Rgba::BLACK);
        let before = frame.clone();
        let drew =
            composite_captions(&mut frame, &style, std::slice::from_ref(&b), 2.0).expect("draw");
        assert!(drew);
        assert_ne!(frame, before, "caption pixels landed");
        let mut untouched = Frame::filled(320, 180, Rgba::BLACK);
        let drew = composite_captions(&mut untouched, &style, &[b], 0.5).expect("no draw");
        assert!(!drew);
        assert_eq!(untouched, Frame::filled(320, 180, Rgba::BLACK));
    }
}
