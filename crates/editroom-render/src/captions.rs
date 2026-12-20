//! Caption overlay rendering from the project crate's laid-out
//! [`editroom_project::CaptionBlock`]s.
//!
//! The core crate owns the layout ([`editroom_project::CaptionLayout::blocks`],
//! which needs the transcripts and caption fixes); this module turns the
//! blocks at a timeline time into a [`TextSpec`] and composites them onto a
//! frame with the same text rasteriser the compositor uses.
//!
//! Style mapping (`CaptionStyle` → [`TextSpec`]), following the original
//! `CaptionRenderer.swift`:
//! - sizes are given for a frame 1080 pixels on its **shorter** side:
//!   `k = min(width, height) / 1080`. The shared text rasteriser scales by
//!   `height / 1080`, so [`caption_text_spec_for`] pre-scales `size`, the
//!   outline width and the shadow blur/distance by `min(w, h) / height`; at
//!   16:9 that factor is 1 and the result equals a plain 1080-height spec;
//! - `font_name`, `bold` (`is_bold`), `text_color`, `tracking`, `shadow`
//!   map directly;
//! - `outline` draws a stroke of [`CAPTION_OUTLINE_WIDTH`] (1080-relative on
//!   the shorter side) in `outline_color`;
//! - `x`/`y` come from `CaptionStyle::across()` / `y`, and `align` from
//!   `alignment()`;
//! - `reveal` draws the **whole sentence** with the words not yet said
//!   transparent ([`TextSpec::visible_chars`]), so the words on screen never
//!   shift as the rest arrive;
//! - `highlight` colours the word being said (`CaptionStyle::highlight_color`)
//!   through [`TextSpec::highlight`].

use editroom_project::captions::CaptionAlign;
use editroom_project::{CaptionBlock, CaptionStyle, Project};

use crate::blend::{BlendMode, composite_pixel};
use crate::error::Result;
use crate::frame::{Frame, Rgba};
use crate::text::{TextAlign, TextHighlight, TextOutline, TextShadow, TextSpec, text_frame};

/// Outline width in 1080-relative points (on the frame's shorter side) for
/// captions with `outline` on.
pub const CAPTION_OUTLINE_WIDTH: f32 = 4.0;

/// The caption overlay a [`crate::RenderSpec`] carries into the compositor:
/// the track's style and its laid-out blocks. Absent from a spec that has
/// no captions to draw, so the default composition is unchanged.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionOverlay {
    pub style: CaptionStyle,
    pub blocks: Vec<CaptionBlock>,
}

/// The project's caption overlay with `blocks`, when the project has a
/// caption track that is not hidden and there is at least one block to
/// draw (`None` otherwise: no track, hidden, or no blocks).
pub fn caption_overlay(project: &Project, blocks: Vec<CaptionBlock>) -> Option<CaptionOverlay> {
    let track = project.captions.as_ref()?;
    if track.hidden || blocks.is_empty() {
        return None;
    }
    Some(CaptionOverlay {
        style: track.style.clone(),
        blocks,
    })
}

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

/// The text a block shows at timeline time `t`: the whole sentence while the
/// block is active (with `reveal`, the words not yet said are drawn
/// transparent by [`caption_text_spec_for`]), `None` outside its time.
pub fn caption_text(style: &CaptionStyle, block: &CaptionBlock, t: f64) -> Option<String> {
    let _ = style;
    if t < block.start || t >= block.end {
        return None;
    }
    let text = block.text();
    (!text.is_empty()).then_some(text)
}

fn shown_chars(block: &CaptionBlock, t: f64) -> usize {
    let shown: Vec<&str> = block
        .words
        .iter()
        .filter(|word| word.start <= t + 1e-6)
        .map(|word| word.text.as_str())
        .collect();
    shown.join(" ").chars().count()
}

fn highlight_range(block: &CaptionBlock, index: usize) -> (usize, usize) {
    let mut start = 0usize;
    for (i, word) in block.words.iter().enumerate() {
        if i == index {
            return (start, start + word.text.chars().count());
        }
        start += word.text.chars().count() + 1;
    }
    (start, start)
}

/// The caption's [`TextSpec`] at timeline time `t` for a `canvas_width ×
/// canvas_height` frame (`None` if the block is not drawn then).
pub fn caption_text_spec_for(
    style: &CaptionStyle,
    block: &CaptionBlock,
    t: f64,
    canvas_width: u32,
    canvas_height: u32,
) -> Option<TextSpec> {
    let text = caption_text(style, block, t)?;
    let scale = if canvas_height > 0 {
        canvas_width.min(canvas_height) as f32 / canvas_height as f32
    } else {
        1.0
    };
    let outline = (style.outline && style.outline_color.a > 0.0).then(|| TextOutline {
        color: to_rgba(style.outline_color),
        width: CAPTION_OUTLINE_WIDTH * scale,
    });
    let shadow = style
        .shadow
        .as_ref()
        .filter(|shadow| shadow.on)
        .map(|shadow| TextShadow {
            color: to_rgba(shadow.color),
            opacity: shadow.opacity as f32,
            blur: shadow.blur as f32 * scale,
            distance: shadow.distance as f32 * scale,
            angle: shadow.angle.map(|angle| angle as f32),
        });
    let visible_chars = style.reveals().then(|| shown_chars(block, t));
    let highlight = if style.highlight {
        caption_active_word(block, t).map(|index| {
            let (start, end) = highlight_range(block, index);
            TextHighlight {
                start,
                end,
                color: to_rgba(style.highlight_color),
            }
        })
    } else {
        None
    };
    Some(TextSpec {
        text,
        font_name: style.font_name.clone().unwrap_or_default(),
        font_path: None,
        bold: style.is_bold(),
        size: style.size as f32 * scale,
        color: to_rgba(style.text_color),
        x: style.across() as f32,
        y: style.y as f32,
        align: to_align(style.alignment()),
        outline,
        shadow,
        tracking: style.tracking.unwrap_or(0.0) as f32,
        visible_chars,
        highlight,
    })
}

/// [`caption_text_spec_for`] for a 1920×1080 (16:9) frame, where the shorter
/// side and the height coincide (kept for callers that lay out captions at
/// the 1080-height reference size).
pub fn caption_text_spec(style: &CaptionStyle, block: &CaptionBlock, t: f64) -> Option<TextSpec> {
    caption_text_spec_for(style, block, t, 1920, 1080)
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
        let Some(spec) = caption_text_spec_for(style, block, t, frame.width, frame.height) else {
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

    fn bbox(frame: &Frame) -> Option<(u32, u32, u32, u32)> {
        let mut bounds: Option<(u32, u32, u32, u32)> = None;
        for y in 0..frame.height {
            for x in 0..frame.width {
                if frame.get(x, y).a > 0.0 {
                    bounds = Some(match bounds {
                        None => (x, y, x + 1, y + 1),
                        Some((x0, y0, x1, y1)) => {
                            (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1))
                        }
                    });
                }
            }
        }
        bounds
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
        // The full sentence is always the strip's text; reveal only hides
        // the words not yet said through `visible_chars`.
        assert_eq!(
            caption_text(&style, &b, 1.2).as_deref(),
            Some("Hello world")
        );
        let early = caption_text_spec_for(&style, &b, 1.2, 320, 180).expect("spec");
        assert_eq!(early.text, "Hello world");
        assert_eq!(early.visible_chars, Some(5));
        let later = caption_text_spec_for(&style, &b, 2.2, 320, 180).expect("spec");
        assert_eq!(later.visible_chars, Some(11));
        let hidden = caption_text_spec_for(&style, &b, 1.0, 320, 180).expect("spec");
        assert_eq!(hidden.visible_chars, Some(5));
    }

    #[test]
    fn sizes_scale_with_the_shorter_side() {
        let style = CaptionStyle {
            size: 80.0,
            outline: true,
            ..CaptionStyle::default()
        };
        let b = block();
        let wide = caption_text_spec_for(&style, &b, 2.0, 1920, 1080).expect("16:9");
        assert_eq!(wide.size, 80.0, "1080 shorter side unscaled");
        assert_eq!(wide.outline.as_ref().unwrap().width, CAPTION_OUTLINE_WIDTH);
        // Vertical 9:16 360x640: shorter side 360 -> 80 * 360 / 1080 px; the
        // rasteriser scales by height/1080, so the spec size is 80 * 360/640.
        let tall = caption_text_spec_for(&style, &b, 2.0, 360, 640).expect("vertical");
        assert!(
            (tall.size - 80.0 * 360.0 / 640.0).abs() < 1e-4,
            "{}",
            tall.size
        );
        let outline = tall.outline.as_ref().unwrap();
        assert!(
            (outline.width - CAPTION_OUTLINE_WIDTH * 360.0 / 640.0).abs() < 1e-4,
            "{}",
            outline.width
        );
        // Rendered at 360x640 the glyph height matches the 360/1080 scale: a
        // caption at 1080x1920 is three times as tall in pixels.
        let small = text_frame(&tall, 360, 640).expect("small");
        let big = text_frame(
            &caption_text_spec_for(&style, &b, 2.0, 1080, 1920).expect("big spec"),
            1080,
            1920,
        )
        .expect("big");
        let small_box = bbox(&small).expect("small pixels");
        let big_box = bbox(&big).expect("big pixels");
        let small_h = (small_box.3 - small_box.1) as f32;
        let big_h = (big_box.3 - big_box.1) as f32;
        assert!(
            (big_h - small_h * 3.0).abs() <= 12.0,
            "big height {big_h} vs 3x small {small_h}"
        );
    }

    #[test]
    fn reveal_keeps_the_layout_centered_and_only_hides_unsaid_words() {
        let style = CaptionStyle {
            reveal: Some(true),
            outline: false,
            highlight: false,
            size: 64.0,
            ..CaptionStyle::default()
        };
        let b = block();
        let early_spec = caption_text_spec_for(&style, &b, 1.2, 320, 180).expect("early");
        let full_spec = caption_text_spec_for(&style, &b, 2.2, 320, 180).expect("full");
        let early = text_frame(&early_spec, 320, 180).expect("early frame");
        let full = text_frame(&full_spec, 320, 180).expect("full frame");
        let (ex0, ey0, ex1, ey1) = bbox(&early).expect("early pixels");
        let (fx0, fy0, fx1, fy1) = bbox(&full).expect("full pixels");
        // Same vertical band and same left edge (word positions did not move
        // when the second word appeared); the full sentence extends right.
        assert!((ey0 as i64 - fy0 as i64).abs() <= 2);
        assert!((ey1 as i64 - fy1 as i64).abs() <= 6);
        assert!((ex0 as i64 - fx0 as i64).abs() <= 2);
        assert!(
            ex1 < fx1,
            "reveal early right {ex1} should be left of full {fx1}"
        );
        // Full block centre stays at the caption's x (0.5).
        let center = (fx0 + fx1) as f32 / 2.0;
        assert!((center - 160.0).abs() <= 4.0, "full center {center}");
        let _ = (ex1, ey1, ey0);
    }

    #[test]
    fn caption_overlay_respects_the_track_presence_visibility_and_blocks() {
        use editroom_project::CaptionTrack;
        let mut project = Project::new(1920, 1080, 30.0);
        let b = block();
        assert!(
            caption_overlay(&project, vec![b.clone()]).is_none(),
            "no track"
        );
        project.captions = Some(CaptionTrack {
            hidden: true,
            ..CaptionTrack::default()
        });
        assert!(
            caption_overlay(&project, vec![b.clone()]).is_none(),
            "hidden track draws nothing"
        );
        project.captions.as_mut().unwrap().hidden = false;
        assert!(
            caption_overlay(&project, Vec::new()).is_none(),
            "no blocks draws nothing"
        );
        let overlay = caption_overlay(&project, vec![b.clone()]).expect("overlay");
        assert_eq!(overlay.style, CaptionStyle::default());
        assert_eq!(overlay.blocks, vec![b]);
    }

    #[test]
    fn highlight_colours_the_active_word_and_composite_changes_pixels() {
        let style = CaptionStyle {
            size: 80.0,
            outline: true,
            highlight: true,
            highlight_color: editroom_project::Rgba {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            reveal: Some(true),
            ..CaptionStyle::default()
        };
        let b = block();
        let spec = caption_text_spec_for(&style, &b, 2.2, 320, 180).expect("active");
        let hl = spec.highlight.as_ref().expect("highlight range");
        assert_eq!((hl.start, hl.end), (6, 11), "second word 'world'");
        assert!((hl.color.r - 1.0).abs() < 1e-6 && hl.color.g < 1e-6);
        let frame = text_frame(&spec, 320, 180).expect("frame");
        let mut red = 0usize;
        let mut white = 0usize;
        for y in 0..frame.height {
            for x in 0..frame.width {
                let p = frame.get(x, y);
                if p.a < 0.5 {
                    continue;
                }
                if p.r > 0.7 && p.g < 0.3 && p.b < 0.3 {
                    red += 1;
                }
                if p.r > 0.7 && p.g > 0.7 && p.b > 0.7 {
                    white += 1;
                }
            }
        }
        assert!(red > 20, "highlighted word pixels: {red}");
        assert!(white > 20, "base-colour word pixels: {white}");

        let mut canvas = Frame::filled(320, 180, Rgba::BLACK);
        let before = canvas.clone();
        let drew =
            composite_captions(&mut canvas, &style, std::slice::from_ref(&b), 2.2).expect("draw");
        assert!(drew);
        assert_ne!(canvas, before, "caption pixels landed");
        let mut untouched = Frame::filled(320, 180, Rgba::BLACK);
        let drew = composite_captions(&mut untouched, &style, &[b], 0.5).expect("no draw");
        assert!(!drew);
        assert_eq!(untouched, Frame::filled(320, 180, Rgba::BLACK));
    }
}
