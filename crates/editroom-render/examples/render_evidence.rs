//! Renders the P2 compositor evidence: clip-a + LUT + dissolve + text +
//! overlay layer exported to mp4, with ffprobe output and a direct-vs-export
//! frame comparison.
//!
//!     cargo run --release -p editroom-render --example render_evidence -- \
//!         --media-dir .media --out-dir docs/evidence/p2/render
//!
//! Writes into `--out-dir`: `warm_print.cube` (the LUT it applies),
//! `composed_export.mp4`, `ffprobe.txt`, `frame_direct_1.10s.png`,
//! `frame_export_1.10s.png`, `compare.txt` and `summary.txt`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use editroom_render::{
    BlendMode, Compositor, Container, ExportOptions, FadeCurve, Frame, GradeParams, MediaProvider,
    RenderLayer, RenderSpec, Rgba, TextOutline, TextShadow, TextSpec, TransformSpec,
    TransitionInstance, TransitionKind, TransitionSpec, WheelPoint, compare_exported_frame,
    export_composed, frame_time, parse_aspect,
};

fn arg(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Writes a deterministic 17³ warm-print-style `.cube` LUT: warm midtones,
/// boosted red, pulled blue, slight contrast.
fn write_lut(path: &Path) -> std::io::Result<()> {
    let n = 17usize;
    let d = (n - 1) as f32;
    let mut text = String::from("TITLE \"editroom-render evidence warm print\"\nLUT_3D_SIZE 17\n");
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let rf = r as f32 / d;
                let gf = g as f32 / d;
                let bf = b as f32 / d;
                // A simple warm, slightly contrasty print: red rises and
                // gains contrast, blue falls a touch, green follows luma.
                let rr = ((rf - 0.5) * 1.08 + 0.5 + 0.035).clamp(0.0, 1.0);
                let gg = ((gf - 0.5) * 1.04 + 0.5 + 0.012).clamp(0.0, 1.0);
                let bb = ((bf - 0.5) * 1.02 + 0.5 - 0.03).clamp(0.0, 1.0);
                text.push_str(&format!("{rr:.6} {gg:.6} {bb:.6}\n"));
            }
        }
    }
    std::fs::write(path, text)
}

fn frame_to_png(ffmpeg: &Path, frame: &Frame, path: &Path) -> std::io::Result<()> {
    let mut child = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
        ])
        .args([
            "-s",
            &format!("{}x{}", frame.width, frame.height),
            "-r",
            "1",
            "-i",
            "-",
        ])
        .args(["-frames:v", "1"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    use std::io::Write;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&frame.data)?;
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(std::io::Error::other(format!(
            "ffmpeg png write failed: {status}"
        )));
    }
    Ok(())
}

fn extract_frame(ffmpeg: &Path, file: &Path, t: f64, w: u32, h: u32) -> std::io::Result<Frame> {
    let output = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-ss",
            &format!("{t:.6}"),
        ])
        .arg("-i")
        .arg(file)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "bgra", "-"])
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "ffmpeg extract failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    let expected = w as usize * h as usize * 4;
    if output.stdout.len() < expected {
        return Err(std::io::Error::other(format!(
            "extracted {} bytes, expected {expected}",
            output.stdout.len()
        )));
    }
    Frame::from_bgra(w, h, output.stdout[..expected].to_vec())
        .ok_or_else(|| std::io::Error::other("frame size mismatch"))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let media_dir = arg(&args, "--media-dir").unwrap_or_else(|| ".media".to_string());
    let out_dir = arg(&args, "--out-dir").unwrap_or_else(|| "docs/evidence/p2/render".to_string());
    let out_dir = PathBuf::from(out_dir);
    std::fs::create_dir_all(&out_dir)?;
    let clip_a = PathBuf::from(&media_dir).join("clip-a.mp4");
    let clip_b = PathBuf::from(&media_dir).join("clip-b.mp4");
    if !clip_a.is_file() || !clip_b.is_file() {
        return Err(format!(
            "missing test media: {} / {} (pass --media-dir, or generate them with scripts/gen-test-media.sh)",
            clip_a.display(),
            clip_b.display()
        )
        .into());
    }
    let ffmpeg = editroom_export::locate_ffmpeg().ok_or("ffmpeg not found")?;
    let lut_path = out_dir.join("warm_print.cube");
    write_lut(&lut_path)?;
    let lut_string = std::path::absolute(&lut_path)?
        .to_string_lossy()
        .into_owned();

    // 16:9 output at 640x360, 30 fps, 2.4 s.
    let (width, height) = (640u32, 360u32);
    let fps = 30.0;
    let mut spec = RenderSpec::new(width, height, fps);
    spec.duration = 2.4;

    // Track 0: clip-a (0..1.4 s) with the .cube LUT look and a user grade,
    // dissolving into clip-b (1.4..2.4 s) over 0.8..1.4 s (borrowing clip-b's
    // head, the original transitionSpan rule).
    let mut a = RenderLayer::media("clip-a", clip_a.to_string_lossy().into_owned(), 0.0, 1.4);
    a.track = 0;
    a.source_start = 0.5;
    a.grade = GradeParams {
        look: Some(lut_string.clone()),
        look_intensity: 1.0,
        exposure: 0.1,
        contrast: 6.0,
        saturation: 10.0,
        temperature: 4.0,
        shadows: WheelPoint { x: 0.1, y: -0.05 },
        highlights: WheelPoint { x: -0.1, y: 0.08 },
        shadows_level: 6.0,
        highlights_level: -4.0,
        ..GradeParams::default()
    };
    let mut b = RenderLayer::media("clip-b", clip_b.to_string_lossy().into_owned(), 1.4, 1.0);
    b.track = 0;
    b.source_start = 1.0;
    b.grade = GradeParams {
        look: Some("Golden hour".to_string()),
        look_intensity: 0.9,
        exposure: 0.05,
        ..GradeParams::default()
    };
    spec.layers.push(a);
    spec.layers.push(b);
    spec.transitions.push(TransitionInstance {
        from: "clip-a".into(),
        to: "clip-b".into(),
        start: 0.8,
        end: 1.4,
        spec: TransitionSpec {
            kind: TransitionKind::Dissolve,
            duration: 0.6,
            curve: FadeCurve::Smooth,
            ..TransitionSpec::default()
        },
    });

    // Track 1: a semi-transparent solid overlay as a picture-in-picture with
    // Screen blend, rotation and opacity, fading in and out.
    let mut overlay = RenderLayer::solid("overlay", Rgba::new(1.0, 0.55, 0.15, 0.85), 0.2, 2.2);
    overlay.track = 1;
    overlay.transform = TransformSpec {
        x: 0.30,
        y: -0.30,
        scale: 0.42,
        rotation: 12.0,
        opacity: 0.75,
    };
    overlay.blend = BlendMode::Screen;
    overlay.fade_in = 0.2;
    overlay.fade_out = 0.2;
    overlay.fade_in_curve = FadeCurve::EaseOut;
    overlay.fade_out_curve = FadeCurve::Smooth;
    spec.layers.push(overlay);

    // Track 2: title text with outline and drop shadow (includes CJK glyphs
    // via the fallback font chain).
    let mut text_spec = TextSpec::new("Editroom · 你好，世界");
    text_spec.bold = true;
    text_spec.size = 76.0;
    text_spec.color = Rgba::WHITE;
    text_spec.x = 0.5;
    text_spec.y = 0.84;
    text_spec.tracking = 2.0;
    text_spec.outline = Some(TextOutline {
        color: Rgba::new(0.0, 0.0, 0.0, 1.0),
        width: 8.0,
    });
    text_spec.shadow = Some(TextShadow {
        color: Rgba::new(0.0, 0.0, 0.0, 1.0),
        opacity: 0.7,
        blur: 12.0,
        distance: 6.0,
        angle: None,
    });
    let mut text = RenderLayer::text("title", text_spec, 0.15, 2.1);
    text.track = 2;
    text.fade_in = 0.2;
    text.fade_out = 0.25;
    text.fade_in_curve = FadeCurve::Smooth;
    text.fade_out_curve = FadeCurve::Smooth;
    spec.layers.push(text);

    // Confirm the 9:16 / 1:1 reframe helpers exist for the report numbers.
    let vertical = parse_aspect("9:16").map(|(w, h)| {
        editroom_render::ReframeSpec::size_for_aspect(1920, 1080, &format!("{w}:{h}"))
    });

    let output = out_dir.join("composed_export.mp4");
    let options = ExportOptions {
        ffmpeg: Some(ffmpeg.clone()),
        encoder: None,
        container: Container::Mp4,
        overwrite: true,
        protected_paths: Vec::new(),
    };
    let cancel = AtomicBool::new(false);
    let mut provider = MediaProvider::new(Some(ffmpeg.clone()));
    let mut last_progress_frame = 0u64;
    let report = export_composed(
        &spec,
        &mut provider,
        &output,
        &options,
        &mut |p| {
            if p.frame == p.total_frames || p.frame % 12 == 0 {
                eprintln!(
                    "export: frame {}/{} t={:.2}s",
                    p.frame, p.total_frames, p.time
                );
            }
            last_progress_frame = p.frame;
        },
        &cancel,
    )?;
    assert_eq!(last_progress_frame, report.frames);
    let notes = provider.notes().to_vec();

    // ffprobe output saved verbatim as text.
    let ffprobe = ffmpeg
        .parent()
        .map(|d| d.join("ffprobe"))
        .unwrap_or_else(|| PathBuf::from("ffprobe"));
    let probe = Command::new(&ffprobe)
        .args([
            "-v",
            "error",
            "-show_format",
            "-show_streams",
            "-count_frames",
        ])
        .arg(&output)
        .output()?;
    if !probe.status.success() {
        return Err(format!("ffprobe failed: {}", String::from_utf8_lossy(&probe.stderr)).into());
    }
    let probe_text = String::from_utf8_lossy(&probe.stdout).into_owned();
    std::fs::write(out_dir.join("ffprobe.txt"), &probe_text)?;

    // Direct-vs-export frame comparison at the middle of the dissolve (frame
    // index 33 at 30 fps → PTS 1.10 s). Direct composition uses a fresh
    // provider; the exported frame is extracted from the encoded mp4.
    let compare_index = 33u64;
    let compare_t = compare_index as f64 / fps; // 1.10 s = frame PTS
    let mut comp = Compositor::new(spec.clone())?;
    let mut direct_provider = MediaProvider::new(Some(ffmpeg.clone()));
    let direct = comp.render_frame(frame_time(compare_index, fps), &mut direct_provider)?;
    let diff = compare_exported_frame(&ffmpeg, &output, width, height, compare_t, &direct)?;
    let exported_frame = extract_frame(&ffmpeg, &output, compare_t, width, height)?;
    frame_to_png(&ffmpeg, &direct, &out_dir.join("frame_direct_1.10s.png"))?;
    frame_to_png(
        &ffmpeg,
        &exported_frame,
        &out_dir.join("frame_export_1.10s.png"),
    )?;

    let threshold = 12.0;
    let passed = diff < threshold;
    let sample_points = [(160u32, 100u32), (320, 180), (480, 90), (300, 320)];
    let mut compare_text = String::new();
    compare_text.push_str(&format!(
        "direct compositor frame vs exported mp4 frame\noutput: {}\nframes: {} at {} fps ({}x{})\nframe index: {compare_index} (PTS {compare_t:.4}s, direct t={:.4}s)\nmean_abs_diff_per_channel_0_255: {diff:.4}\nthreshold: {threshold:.1}\npass: {}\n\npixel samples (direct -> exported), BGRA 0..255:\n",
        output.display(),
        report.frames,
        report.fps,
        report.width,
        report.height,
        frame_time(compare_index, fps),
        if passed { "yes" } else { "NO" }
    ));
    for (x, y) in sample_points {
        let d = direct.get(x, y).to_bgra_u8();
        let e = exported_frame.get(x, y).to_bgra_u8();
        compare_text.push_str(&format!("  ({x},{y}): direct {d:?} -> exported {e:?}\n"));
    }
    std::fs::write(out_dir.join("compare.txt"), &compare_text)?;

    let summary = format!(
        "encoder: {}\nexport_ms: {:.1}\nbytes: {}\nframes: {}\nduration_s: {:.3}\nwidth: {}\nheight: {}\nfps: {}\nmedia_notes: {}\nmean_abs_diff: {:.4}\nthreshold: {:.1}\npass: {}\nreframe_9x16_from_1920x1080: {:?}\n",
        report.encoder,
        report.elapsed_ms,
        report.bytes,
        report.frames,
        report.duration,
        report.width,
        report.height,
        report.fps,
        if notes.is_empty() {
            "(none)".to_string()
        } else {
            notes.join(" | ")
        },
        diff,
        threshold,
        if passed { "yes" } else { "NO" },
        vertical,
    );
    std::fs::write(out_dir.join("summary.txt"), &summary)?;
    eprintln!("{summary}");
    println!(
        "EVIDENCE_JSON {{\"encoder\":\"{}\",\"frames\":{},\"duration\":{:.3},\"width\":{},\"height\":{},\"fps\":{},\"bytes\":{},\"export_ms\":{:.1},\"mean_abs_diff\":{:.4},\"threshold\":{:.1},\"passed\":{},\"notes\":{}}}",
        report.encoder,
        report.frames,
        report.duration,
        report.width,
        report.height,
        report.fps,
        report.bytes,
        report.elapsed_ms,
        diff,
        threshold,
        passed,
        serde_json::to_string(&notes)?
    );
    if !passed {
        return Err(format!(
            "exported frame differs from direct composition by {diff:.2} > {threshold}"
        )
        .into());
    }
    Ok(())
}
