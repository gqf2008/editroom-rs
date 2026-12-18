//! Contact sheets: a grid of frames from a video (or one photo) as a JPEG,
//! for an agent or a person to look at (`MCP/ContactSheet.swift`).
//!
//! The original samples `AVAssetImageGenerator` and draws the grid with
//! AppKit; here the default grid is decoded in one pass with
//! `editroom_media::filmstrip` (FFmpeg through the shared media crate; explicit
//! `times` use one `VideoDecoder` with seeks) and the grid is composed with the
//! `image` crate and encoded as JPEG. Layout follows the original: up to 12 frames,
//! up to 4 columns (3 for 5–6 frames), 4 px gaps, a dark background, and each
//! frame's time in the file in its top-left corner ("0.5s").

use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

use image::{ExtendedColorType, RgbImage, codecs::jpeg::JpegEncoder};

use crate::error::{AnalysisError, Result};

/// Largest frames count on one sheet (like the original).
const MAX_FRAMES: usize = 12;
/// Cell size bounds: long side of one video thumbnail in pixels.
const MIN_CELL_WIDTH: u32 = 16;
const MAX_CELL_WIDTH: u32 = 1024;
/// Gap between cells in pixels.
const MAX_GAP: u32 = 64;
/// Most columns on one sheet.
const MAX_COLUMNS: u32 = 4;
/// Still images are scaled to fit this box (the original's 768 px photos).
const IMAGE_MAX_SIZE: u32 = 768;

/// Options for [`contact_sheet`].
///
/// Out-of-range values are clamped: `cell_width` to 16..=1024, `gap` to
/// 0..=64, `max_frames`/`frames` to 1..=12 and `columns` to 1..=4, so the
/// canvas dimensions cannot overflow. Still images ignore `cell_width` and
/// fit inside the original's 768 px box.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactSheetOptions {
    /// How many evenly spread frames when `times` is not given (1..=12).
    pub frames: usize,
    /// Explicit frame times (seconds in the file); empty/None means spread.
    pub times: Option<Vec<f64>>,
    /// Longest side of one frame thumbnail in pixels (360 like the original).
    pub cell_width: u32,
    /// Gap between cells in pixels (4 in the original).
    pub gap: u32,
    /// JPEG quality (1..=100; 80 in the original).
    pub quality: u8,
    /// Fixed column count; `None` uses the original's rule.
    pub columns: Option<u32>,
    /// Most frames on one sheet (12 like the original).
    pub max_frames: usize,
}

impl Default for ContactSheetOptions {
    fn default() -> Self {
        ContactSheetOptions {
            frames: 6,
            times: None,
            cell_width: 360,
            gap: 4,
            quality: 80,
            columns: None,
            max_frames: 12,
        }
    }
}

/// One rendered sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactSheet {
    /// JPEG bytes.
    pub jpeg: Vec<u8>,
    /// The times (seconds in the file) of the frames on the sheet, in reading
    /// order; empty for a still image.
    pub times: Vec<f64>,
    /// Sheet width in pixels.
    pub width: u32,
    /// Sheet height in pixels.
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
}

/// Renders a contact sheet for `path`: frames across a video, or the photo
/// itself for a still image. Fails with a media error when the file is
/// neither a readable video nor a readable image, or has no duration.
pub fn contact_sheet(path: &Path, options: &ContactSheetOptions) -> Result<ContactSheet> {
    if !path.is_file() {
        return Err(AnalysisError::Media(format!(
            "media file not found: {}",
            path.display()
        )));
    }
    let probe = editroom_media::probe(path);
    if let Ok(info) = &probe
        && info.video.is_some()
        && info.duration.as_secs_f64().is_finite()
        && info.duration.as_secs_f64() > 0.0
    {
        return video_sheet(path, info, options);
    }
    match still_image_sheet(path, options) {
        Ok(sheet) => Ok(sheet),
        Err(image_error) => {
            let probe_error = match &probe {
                Ok(info) => format!(
                    "no video stream with a known duration (format {})",
                    info.format
                ),
                Err(error) => error.to_string(),
            };
            Err(AnalysisError::Media(format!(
                "{}: not a video ({probe_error}) and not a readable image ({image_error})",
                path.display()
            )))
        }
    }
}

/// Renders frames from a probed video into the contact-sheet grid.
fn video_sheet(
    path: &Path,
    probe: &editroom_media::MediaInfo,
    options: &ContactSheetOptions,
) -> Result<ContactSheet> {
    let duration = probe.duration.as_secs_f64();
    if !duration.is_finite() || duration <= 0.0 {
        return Err(AnalysisError::Media(format!(
            "{} has no known duration",
            path.display()
        )));
    }
    let max_frames = options.max_frames.clamp(1, MAX_FRAMES);
    let cell_limit = options.cell_width.clamp(MIN_CELL_WIDTH, MAX_CELL_WIDTH);
    let gap = options.gap.min(MAX_GAP);
    let last_time = (duration - 0.05).max(0.0);
    let explicit: Vec<f64> = match &options.times {
        Some(given) if !given.is_empty() => given
            .iter()
            .copied()
            .filter(|time| time.is_finite())
            .map(|time| time.clamp(0.0, last_time))
            .take(max_frames)
            .collect(),
        _ => Vec::new(),
    };
    let (times, frames): (Vec<f64>, Vec<editroom_media::BgraFrame>) = if !explicit.is_empty() {
        // Explicit times: one decoder, seeking sequentially (no re-open per frame).
        let mut decoder =
            editroom_media::VideoDecoder::open(path, editroom_media::VideoBackend::Software)?;
        let mut frames = Vec::with_capacity(explicit.len());
        for time in &explicit {
            let frame = decoder.frame_at(Duration::from_secs_f64(*time))?;
            frames.push(fit_within(frame, cell_limit));
        }
        (explicit, frames)
    } else {
        // Default grid: one decode pass through editroom_media::filmstrip.
        let count = options.frames.clamp(1, max_frames);
        let video = probe.video.as_ref().ok_or_else(|| {
            AnalysisError::Media(format!("{} has no video stream", path.display()))
        })?;
        let scale = f64::min(
            f64::from(cell_limit) / f64::from(video.width.max(1)),
            f64::from(cell_limit) / f64::from(video.height.max(1)),
        );
        let target_height =
            ((f64::from(video.height.max(1)) * scale).round() as u32).clamp(1, cell_limit);
        let frames =
            editroom_media::filmstrip(path, Duration::ZERO, probe.duration, count, target_height)?;
        let times: Vec<f64> = frames
            .iter()
            .take(count)
            .map(|frame| frame.pts.as_secs_f64())
            .collect();
        let frames = frames
            .into_iter()
            .take(count)
            .map(|frame| fit_within(frame, cell_limit))
            .collect();
        (times, frames)
    };
    if frames.is_empty() || times.is_empty() {
        return Err(AnalysisError::Media("no frame times to sample".to_owned()));
    }
    let first = &frames[0];
    let (cell_w, cell_h) = (first.width, first.height);
    let columns = options
        .columns
        .map(|columns| columns.clamp(1, MAX_COLUMNS.min(frames.len() as u32)))
        .unwrap_or_else(|| columns_for(frames.len()))
        .max(1);
    let rows = (frames.len() as u32).div_ceil(columns);
    let sheet_w = u32::try_from(
        u64::from(columns) * u64::from(cell_w)
            + u64::from(columns.saturating_sub(1)) * u64::from(gap),
    )
    .map_err(|_| AnalysisError::Media("contact sheet width overflows u32".to_owned()))?;
    let sheet_h = u32::try_from(
        u64::from(rows) * u64::from(cell_h) + u64::from(rows.saturating_sub(1)) * u64::from(gap),
    )
    .map_err(|_| AnalysisError::Media("contact sheet height overflows u32".to_owned()))?;
    if sheet_w == 0 || sheet_h == 0 {
        return Err(AnalysisError::Media(
            "contact sheet has an empty size".to_owned(),
        ));
    }
    let mut canvas = RgbImage::from_pixel(sheet_w, sheet_h, image::Rgb([26, 26, 26]));
    for (index, frame) in frames.iter().enumerate() {
        let column = index as u32 % columns;
        let row = index as u32 / columns;
        let x0 = column * (cell_w + gap);
        let y0 = row * (cell_h + gap);
        paste_frame(&mut canvas, frame, x0, y0, cell_w, cell_h);
        draw_label(
            &mut canvas,
            x0,
            y0,
            &format!("{:.1}s", times[index]),
            cell_h,
        );
    }
    let jpeg = encode_jpeg(&canvas, options.quality)?;
    Ok(ContactSheet {
        jpeg,
        times,
        width: sheet_w,
        height: sheet_h,
        columns,
        rows,
    })
}

/// Columns for `count` frames: the original's rule (up to 4, 3 for 5–6,
/// otherwise 4).
fn columns_for(count: usize) -> u32 {
    match count {
        0 => 1,
        n if n <= 4 => n as u32,
        n if n <= 6 => 3,
        _ => 4,
    }
}

/// Scales a frame down so neither side exceeds `limit` (the original's
/// `maxSize` box), keeping its aspect ratio.
fn fit_within(frame: editroom_media::BgraFrame, limit: u32) -> editroom_media::BgraFrame {
    if frame.width <= limit && frame.height <= limit {
        return frame;
    }
    let scale = f64::from(limit) / f64::from(frame.width.max(frame.height));
    let target_width = ((f64::from(frame.width) * scale).round() as u32).max(1);
    frame.scaled(target_width)
}

/// Copies one BGRA frame into the RGB canvas at `(x0, y0)`, nearest-neighbour
/// fitting if its size differs from the cell (a rotated or odd-shaped clip).
fn paste_frame(
    canvas: &mut RgbImage,
    frame: &editroom_media::BgraFrame,
    x0: u32,
    y0: u32,
    cell_w: u32,
    cell_h: u32,
) {
    if frame.width == 0 || frame.height == 0 {
        return;
    }
    if frame.width == cell_w && frame.height == cell_h {
        for y in 0..cell_h {
            for x in 0..cell_w {
                let at = ((y * frame.width + x) * 4) as usize;
                let b = frame.data[at];
                let g = frame.data[at + 1];
                let r = frame.data[at + 2];
                canvas.put_pixel(x0 + x, y0 + y, image::Rgb([r, g, b]));
            }
        }
        return;
    }
    let scale = f64::min(
        f64::from(cell_w) / f64::from(frame.width),
        f64::from(cell_h) / f64::from(frame.height),
    );
    let draw_w = ((f64::from(frame.width) * scale).round() as u32)
        .max(1)
        .min(cell_w);
    let draw_h = ((f64::from(frame.height) * scale).round() as u32)
        .max(1)
        .min(cell_h);
    let off_x = (cell_w - draw_w) / 2;
    let off_y = (cell_h - draw_h) / 2;
    for y in 0..draw_h {
        let sy = ((u64::from(y) * u64::from(frame.height)) / u64::from(draw_h))
            .min(u64::from(frame.height - 1)) as u32;
        for x in 0..draw_w {
            let sx = ((u64::from(x) * u64::from(frame.width)) / u64::from(draw_w))
                .min(u64::from(frame.width - 1)) as u32;
            let at = ((sy * frame.width + sx) * 4) as usize;
            let b = frame.data[at];
            let g = frame.data[at + 1];
            let r = frame.data[at + 2];
            canvas.put_pixel(x0 + off_x + x, y0 + off_y + y, image::Rgb([r, g, b]));
        }
    }
}

/// Draws a left-aligned time label on a dark box in the top-left of a cell.
fn draw_label(canvas: &mut RgbImage, x0: u32, y0: u32, text: &str, cell_h: u32) {
    let scale = (cell_h / 60).clamp(1, 3);
    let glyph_w = 5 * scale + scale; // glyph plus one column of spacing
    let glyph_h = 7 * scale;
    let pad = 2 * scale;
    let box_w = glyph_w * text.chars().count() as u32 + pad;
    let box_h = glyph_h + pad;
    let margin = 3 * scale;
    let left = x0 + margin;
    let top = y0 + margin;
    let (sheet_w, sheet_h) = (canvas.width(), canvas.height());
    // Darken the backing box (no alpha channel on a JPEG).
    for y in top..(top + box_h).min(sheet_h) {
        for x in left..(left + box_w).min(sheet_w) {
            let pixel = canvas.get_pixel_mut(x, y);
            pixel.0 = [
                ((u16::from(pixel.0[0]) * 35) / 100) as u8,
                ((u16::from(pixel.0[1]) * 35) / 100) as u8,
                ((u16::from(pixel.0[2]) * 35) / 100) as u8,
            ];
        }
    }
    for (index, ch) in text.chars().enumerate() {
        let glyph = glyph(ch);
        let gx = left + pad / 2 + index as u32 * glyph_w;
        let gy = top + pad / 2;
        for (row, bits) in glyph.iter().enumerate() {
            for (col, bit) in bits.chars().enumerate() {
                if bit != '1' {
                    continue;
                }
                let px = gx + col as u32 * scale;
                let py = gy + row as u32 * scale;
                for dy in 0..scale {
                    for dx in 0..scale {
                        if px + dx < sheet_w && py + dy < sheet_h {
                            canvas.put_pixel(px + dx, py + dy, image::Rgb([240, 240, 240]));
                        }
                    }
                }
            }
        }
    }
}

/// 5x7 bitmap glyphs for the characters a time label uses (`0.5s`, `12.3s`).
fn glyph(ch: char) -> [&'static str; 7] {
    match ch {
        '0' => [
            "01110", "10001", "10001", "10001", "10001", "10001", "01110",
        ],
        '1' => [
            "00100", "01100", "00100", "00100", "00100", "00100", "01110",
        ],
        '2' => [
            "01110", "10001", "00001", "00010", "00100", "01000", "11111",
        ],
        '3' => [
            "11110", "00001", "00001", "01110", "00001", "00001", "11110",
        ],
        '4' => [
            "00010", "00110", "01010", "10010", "11111", "00010", "00010",
        ],
        '5' => [
            "11111", "10000", "11110", "00001", "00001", "10001", "01110",
        ],
        '6' => [
            "00110", "01000", "10000", "11110", "10001", "10001", "01110",
        ],
        '7' => [
            "11111", "00001", "00010", "00100", "01000", "01000", "01000",
        ],
        '8' => [
            "01110", "10001", "10001", "01110", "10001", "10001", "01110",
        ],
        '9' => [
            "01110", "10001", "10001", "01111", "00001", "00010", "01100",
        ],
        '.' => [
            "00000", "00000", "00000", "00000", "00000", "01100", "01100",
        ],
        's' => [
            "00000", "00000", "01111", "10000", "01110", "00001", "11110",
        ],
        ':' => [
            "00000", "00100", "00100", "00000", "00100", "00100", "00000",
        ],
        '-' => [
            "00000", "00000", "00000", "11111", "00000", "00000", "00000",
        ],
        _ => [
            "00000", "00000", "00000", "00000", "00000", "00000", "00000",
        ],
    }
}

fn encode_jpeg(image: &RgbImage, quality: u8) -> Result<Vec<u8>> {
    let mut buffer = Vec::new();
    let mut encoder =
        JpegEncoder::new_with_quality(Cursor::new(&mut buffer), quality.clamp(1, 100));
    encoder
        .encode(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|error| AnalysisError::Media(format!("JPEG encode failed: {error}")))?;
    Ok(buffer)
}

/// A still image (PNG/JPEG) as a one-cell sheet, filled to the cell box.
fn still_image_sheet(path: &Path, options: &ContactSheetOptions) -> Result<ContactSheet> {
    let decoded = image::open(path)
        .map_err(|error| AnalysisError::Media(format!("{}: {error}", path.display())))?;
    let limit = IMAGE_MAX_SIZE;
    let rgb = decoded.to_rgb8();
    let rgb = if rgb.width() > limit || rgb.height() > limit {
        let scale = f64::from(limit) / f64::from(rgb.width().max(rgb.height()));
        let target_w = ((f64::from(rgb.width()) * scale).round() as u32).max(1);
        let target_h = ((f64::from(rgb.height()) * scale).round() as u32).max(1);
        image::imageops::resize(
            &rgb,
            target_w,
            target_h,
            image::imageops::FilterType::Triangle,
        )
    } else {
        rgb
    };
    let (width, height) = (rgb.width(), rgb.height());
    let jpeg = encode_jpeg(&rgb, options.quality)?;
    Ok(ContactSheet {
        jpeg,
        times: Vec::new(),
        width,
        height,
        columns: 1,
        rows: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_the_original_rule() {
        assert_eq!(columns_for(1), 1);
        assert_eq!(columns_for(4), 4);
        assert_eq!(columns_for(5), 3);
        assert_eq!(columns_for(6), 3);
        assert_eq!(columns_for(8), 4);
        assert_eq!(columns_for(12), 4);
    }

    #[test]
    fn glyphs_cover_every_label_character() {
        for ch in "0123456789.s:-".chars() {
            let rows = glyph(ch);
            assert_eq!(rows.len(), 7);
            assert!(rows.iter().all(|row| row.len() == 5));
            assert!(rows.iter().any(|row| row.contains('1')));
        }
    }
}
