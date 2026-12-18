//! Contact-sheet tests against small FFmpeg-generated media and a generated
//! still image: grid geometry, JPEG output, the frames' times, channel order
//! and error handling. Skipped with a printed reason on machines without
//! ffmpeg.
mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::scratch;
use editroom_analysis::{AnalysisError, ContactSheetOptions, contact_sheet};
use image::GenericImageView;

fn ffmpeg(test: &str) -> Option<PathBuf> {
    let located = editroom_export::locate_ffmpeg();
    if located.is_none() {
        eprintln!("SKIP contact_sheet::{test}: no ffmpeg found on this machine");
    }
    located
}

fn run_ffmpeg(ffmpeg: &Path, args: &[&str]) -> bool {
    let output = Command::new(ffmpeg)
        .args(args)
        .output()
        .expect("ffmpeg spawns");
    if !output.status.success() {
        eprintln!(
            "fixture generation failed ({}): {}",
            args.last().copied().unwrap_or(""),
            String::from_utf8_lossy(&output.stderr)
        );
        return false;
    }
    true
}

fn video_fixture(ffmpeg: &Path, dir: &Path, name: &str, lavfi: &str, secs: &str) -> PathBuf {
    let path = dir.join(name);
    let ok = run_ffmpeg(
        ffmpeg,
        &[
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            lavfi,
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-t",
            secs,
            path.to_str().expect("utf8 path"),
        ],
    );
    assert!(ok, "video fixture {name} builds");
    path
}

#[test]
fn video_contact_sheet_has_the_expected_grid_and_frames() {
    let Some(ffmpeg) = ffmpeg("video_contact_sheet_has_the_expected_grid_and_frames") else {
        return;
    };
    let dir = scratch("contact-sheet-video");
    let video = video_fixture(
        &ffmpeg,
        &dir,
        "grid.mp4",
        "testsrc2=size=320x180:rate=25:d=1",
        "1",
    );

    let options = ContactSheetOptions {
        frames: 4,
        times: None,
        cell_width: 160,
        gap: 4,
        quality: 80,
        columns: None,
        max_frames: 12,
    };
    let sheet = contact_sheet(&video, &options).expect("sheet");
    assert_eq!(sheet.columns, 4);
    assert_eq!(sheet.rows, 1);
    assert_eq!(sheet.times.len(), 4);
    // The default grid is decoded in one pass by editroom_media::filmstrip, so
    // the reported times are the covering frames' timestamps (ends included).
    assert!(sheet.times[0] < 0.1, "{:?}", sheet.times);
    assert!(sheet.times[3] > 0.85, "{:?}", sheet.times);
    assert!(
        sheet.times.windows(2).all(|pair| pair[1] > pair[0]),
        "{:?}",
        sheet.times
    );
    // 320x180 frame scaled to fit a 160 px box becomes 160x90.
    assert_eq!(sheet.width, 4 * 160 + 3 * 4);
    assert_eq!(sheet.height, 90);
    assert_eq!(&sheet.jpeg[..2], &[0xFF, 0xD8], "JPEG SOI marker");
    let decoded = image::load_from_memory_with_format(&sheet.jpeg, image::ImageFormat::Jpeg)
        .expect("jpeg decodes");
    assert_eq!(decoded.dimensions(), (sheet.width, sheet.height));
    // A test pattern is not blank: many distinct pixel values.
    let rgb = decoded.to_rgb8();
    let mut distinct = std::collections::HashSet::new();
    for y in (0..rgb.height()).step_by(7) {
        for x in (0..rgb.width()).step_by(7) {
            distinct.insert(*rgb.get_pixel(x, y));
        }
    }
    assert!(distinct.len() > 20, "{} distinct colours", distinct.len());
}

#[test]
fn explicit_times_are_clamped_and_limited() {
    let Some(ffmpeg) = ffmpeg("explicit_times_are_clamped_and_limited") else {
        return;
    };
    let dir = scratch("contact-sheet-times");
    let video = video_fixture(
        &ffmpeg,
        &dir,
        "clamp.mp4",
        "testsrc2=size=320x180:rate=25:d=1",
        "1",
    );
    let options = ContactSheetOptions {
        frames: 100, // ignored when times is non-empty
        times: Some(vec![-5.0, 0.5, 100.0, f64::NAN, 0.5]),
        cell_width: 160,
        gap: 4,
        quality: 70,
        columns: None,
        max_frames: 12,
    };
    let sheet = contact_sheet(&video, &options).expect("sheet");
    assert_eq!(sheet.times.len(), 4);
    assert_eq!(sheet.times[0], 0.0);
    assert_eq!(sheet.times[1], 0.5);
    assert!((sheet.times[2] - 0.95).abs() < 1e-6, "{:?}", sheet.times);
    assert_eq!(sheet.columns, 4);
    assert_eq!(sheet.rows, 1);

    // More explicit times than max_frames are cut to max_frames.
    let many: Vec<f64> = (0..20).map(|i| f64::from(i) * 0.05).collect();
    let limited = contact_sheet(
        &video,
        &ContactSheetOptions {
            times: Some(many),
            cell_width: 80,
            ..ContactSheetOptions::default()
        },
    )
    .expect("limited");
    assert_eq!(limited.times.len(), 12);
    assert_eq!(limited.columns, 4);
    assert_eq!(limited.rows, 3);
}

#[test]
fn frames_keep_their_colours_bgra_to_rgb() {
    let Some(ffmpeg) = ffmpeg("frames_keep_their_colours_bgra_to_rgb") else {
        return;
    };
    let dir = scratch("contact-sheet-colour");
    let video = video_fixture(
        &ffmpeg,
        &dir,
        "red.mp4",
        "color=c=red:s=64x48:r=10:d=0.5",
        "0.5",
    );
    let sheet = contact_sheet(
        &video,
        &ContactSheetOptions {
            frames: 1,
            cell_width: 64,
            ..ContactSheetOptions::default()
        },
    )
    .expect("sheet");
    assert_eq!(sheet.times.len(), 1);
    assert_eq!((sheet.width, sheet.height), (64, 48));
    let decoded = image::load_from_memory_with_format(&sheet.jpeg, image::ImageFormat::Jpeg)
        .expect("jpeg")
        .to_rgb8();
    let pixel = *decoded.get_pixel(32, 24);
    assert!(
        pixel[0] > 150 && pixel[2] < 80,
        "red must stay red (not channel-swapped): {pixel:?}"
    );
}

#[test]
fn still_images_make_a_single_cell_sheet() {
    let dir = scratch("contact-sheet-image");
    let png = dir.join("photo.png");
    let photo = image::RgbImage::from_pixel(80, 60, image::Rgb([200, 30, 30]));
    photo.save(&png).expect("png saves");
    let sheet = contact_sheet(&png, &ContactSheetOptions::default()).expect("image sheet");
    assert!(sheet.times.is_empty());
    assert_eq!((sheet.columns, sheet.rows), (1, 1));
    assert_eq!((sheet.width, sheet.height), (80, 60));
    let decoded = image::load_from_memory_with_format(&sheet.jpeg, image::ImageFormat::Jpeg)
        .expect("jpeg")
        .to_rgb8();
    let pixel = *decoded.get_pixel(40, 30);
    assert!(pixel[0] > 150 && pixel[2] < 80, "{pixel:?}");
}

#[test]
fn extreme_options_are_clamped_and_cannot_overflow() {
    let Some(ffmpeg) = ffmpeg("extreme_options_are_clamped_and_cannot_overflow") else {
        return;
    };
    let dir = scratch("contact-sheet-clamp");
    let video = video_fixture(
        &ffmpeg,
        &dir,
        "clamp-options.mp4",
        "testsrc2=size=320x180:rate=25:d=1",
        "1",
    );
    let sheet = contact_sheet(
        &video,
        &ContactSheetOptions {
            frames: 1000,
            times: None,
            cell_width: u32::MAX,
            gap: u32::MAX,
            quality: 250,
            columns: Some(99),
            max_frames: 100,
        },
    )
    .expect("sheet");
    assert_eq!(sheet.times.len(), 12);
    assert_eq!(sheet.columns, 4);
    assert_eq!(sheet.rows, 3);
    // cell_width clamped to 1024, gap to 64: 4*1024 + 3*64 by 3*576 + 2*64.
    assert_eq!(sheet.width, 4 * 1024 + 3 * 64);
    assert_eq!(sheet.height, 3 * 576 + 2 * 64);
    let decoded = image::load_from_memory_with_format(&sheet.jpeg, image::ImageFormat::Jpeg)
        .expect("jpeg decodes")
        .to_rgb8();
    assert_eq!(decoded.dimensions(), (sheet.width, sheet.height));
}

#[test]
fn large_still_images_fit_the_768_box() {
    let dir = scratch("contact-sheet-large-image");
    let png = dir.join("large.png");
    let photo = image::RgbImage::from_pixel(1000, 500, image::Rgb([40, 120, 200]));
    photo.save(&png).expect("png saves");
    let sheet = contact_sheet(&png, &ContactSheetOptions::default()).expect("image sheet");
    assert!(sheet.times.is_empty());
    assert_eq!((sheet.columns, sheet.rows), (1, 1));
    assert_eq!((sheet.width, sheet.height), (768, 384));
    let decoded = image::load_from_memory_with_format(&sheet.jpeg, image::ImageFormat::Jpeg)
        .expect("jpeg")
        .to_rgb8();
    assert_eq!(decoded.dimensions(), (768, 384));
}

#[test]
fn unreadable_and_missing_files_fail_cleanly() {
    let dir = scratch("contact-sheet-errors");
    let missing = dir.join("nope.mp4");
    let error = contact_sheet(&missing, &ContactSheetOptions::default()).expect_err("missing");
    assert!(matches!(error, AnalysisError::Media(_)), "{error:?}");
    let broken = dir.join("broken.mp4");
    std::fs::write(&broken, b"not a video or an image at all").expect("broken file");
    let error = contact_sheet(&broken, &ContactSheetOptions::default()).expect_err("broken");
    assert!(matches!(error, AnalysisError::Media(_)), "{error:?}");
}
