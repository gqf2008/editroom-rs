//! Wave 3 render evidence: text shaping, cover-canvas reframe, HEVC alpha
//! usable path, and HDR/Log source colour management. Writes PNG frames and
//! prints one JSON line per check to stdout.
//!
//!     cargo run --release -p editroom-render --example wave3_evidence -- \
//!         --out-dir docs/evidence/p2/wave3-render
//!
//! Optional `--apple-clips DIR` points at clips made by the original
//! `scripts/make-test-clip.swift` (hlg.mov / pq.mov / applelog.mov); without
//! them the example generates its own HLG/PQ clips with ffmpeg.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use editroom_render::{
    Compositor, ExportOptions, Frame, NoFrames, ReframeOutput, RenderLayer, RenderSpec, Rgba,
    SourceColor, TextSpec, compare_exported_frame, cover_canvas, decode_frame_with_alpha,
    export_composed, frame_time, opaque_pixel_count, probe_alpha, probe_source_color,
    reframe_centered, text_frame,
};

fn arg(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn ffmpeg() -> PathBuf {
    editroom_export::locate_ffmpeg().expect("ffmpeg not found")
}

fn run(ffmpeg: &Path, args: &[&str]) -> bool {
    Command::new(ffmpeg)
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .args(args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Writes a BGRA frame as PNG through ffmpeg.
fn write_png(ffmpeg: &Path, frame: &Frame, path: &Path) {
    use std::io::Write;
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
            "-s",
            &format!("{}x{}", frame.width, frame.height),
            "-r",
            "1",
            "-i",
            "-",
            "-frames:v",
            "1",
        ])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("spawn ffmpeg png");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&frame.data);
    }
    let _ = child.wait();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_dir = PathBuf::from(
        arg(&args, "--out-dir").unwrap_or_else(|| "docs/evidence/p2/wave3-render".into()),
    );
    let apple_clips = arg(&args, "--apple-clips").map(PathBuf::from);
    std::fs::create_dir_all(&out_dir).expect("create out dir");
    let scratch = PathBuf::from("/Volumes/DataExt/tmp/w3-render-evidence-scratch");
    std::fs::create_dir_all(&scratch).expect("create scratch");
    let ffmpeg = ffmpeg();
    let ffmpeg_version = Command::new(&ffmpeg)
        .arg("-version")
        .output()
        .ok()
        .and_then(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(2))
                .map(str::to_string)
        })
        .unwrap_or_else(|| "unknown".to_string());

    // ---- 1. Text shaping ------------------------------------------------
    let mut shapes: Vec<(&str, &str, Frame)> = Vec::new();
    for (name, text) in [
        ("latin_fi", "fi office"),
        ("arabic", "مرحبا بالعالم"),
        ("hebrew_bidi", "abc אבג"),
        ("mixed_cjk", "你好 Editroom"),
    ] {
        let mut spec = TextSpec::new(text);
        spec.size = 240.0;
        spec.color = Rgba::WHITE;
        spec.align = editroom_render::TextAlign::Left;
        spec.x = 0.5;
        spec.y = 0.5;
        let transparent = text_frame(&spec, 1100, 340).expect("text frame");
        let opaque = opaque_pixel_count(&transparent);
        println!(
            "{{\"check\":\"text_shaping\",\"sample\":\"{name}\",\"text\":{text:?},\"frame\":\"{}x{}\",\"opaque_pixels\":{opaque}}}",
            transparent.width, transparent.height
        );
        shapes.push((name, text, transparent));
    }
    // Build one contact sheet: 4 rows of 1100x340.
    let mut sheet = Frame::filled(
        1100,
        340 * shapes.len() as u32,
        Rgba::new(0.08, 0.09, 0.12, 1.0),
    );
    for (i, (_, _, frame)) in shapes.iter().enumerate() {
        for y in 0..frame.height {
            for x in 0..frame.width {
                let px = frame.get(x, y);
                if px.a > 0.0 {
                    let base = sheet.get(x, y + i as u32 * 340);
                    sheet.set(
                        x,
                        y + i as u32 * 340,
                        editroom_render::composite_pixel(
                            base,
                            px,
                            1.0,
                            editroom_render::BlendMode::Normal,
                        ),
                    );
                }
            }
        }
        let _ = i;
    }
    write_png(&ffmpeg, &sheet, &out_dir.join("text_shaping.png"));

    // ---- 2. Cover-canvas reframe ---------------------------------------
    let (cw, ch, ox, oy) = cover_canvas(1920, 1080, 1080, 1920, 0.5, 0.5);
    println!(
        "{{\"check\":\"reframe_cover_canvas\",\"project\":\"1920x1080\",\"output\":\"1080x1920\",\"canvas\":\"{cw}x{ch}\",\"offset\":\"{ox},{oy}\"}}"
    );
    // A 320x180 project: red/blue quadrants + a solid on the left, rendered
    // vertical 9:16 (180x320) on the cover canvas (320x568) cropped at x=70.
    let mut spec = RenderSpec::new(320, 180, 10.0);
    spec.duration = 0.4;
    spec.layers.push(RenderLayer::solid(
        "base",
        Rgba::new(0.85, 0.15, 0.15, 1.0),
        0.0,
        0.4,
    ));
    let mut right = RenderLayer::solid("right", Rgba::new(0.1, 0.2, 0.85, 1.0), 0.0, 0.4);
    right.transform = editroom_render::TransformSpec {
        x: 0.25,
        y: 0.0,
        scale: 0.5,
        rotation: 0.0,
        opacity: 1.0,
    };
    spec.layers.push(right);
    spec.reframe = Some(ReframeOutput {
        width: 180,
        height: 320,
        center_x: 0.5,
        center_y: 0.5,
    });
    let mut comp = Compositor::new(spec.clone()).expect("reframe comp");
    let direct = comp
        .render_frame(frame_time(0, 10.0), &mut NoFrames)
        .expect("frame");
    write_png(&ffmpeg, &direct, &out_dir.join("reframe_vertical.png"));
    // Preview (project resolution) cropped with reframe_centered.
    let mut preview_spec = spec.clone();
    preview_spec.reframe = None;
    let mut preview_comp = Compositor::new(preview_spec).expect("preview comp");
    let preview = preview_comp
        .render_frame(frame_time(0, 10.0), &mut NoFrames)
        .expect("preview");
    let cropped = reframe_centered(&preview, 180, 320, 0.5, 0.5);
    let crop_diff = editroom_render::mean_abs_diff(&direct, &cropped);
    let out_mp4 = out_dir.join("reframe_vertical.mp4");
    let options = ExportOptions {
        ffmpeg: Some(ffmpeg.clone()),
        overwrite: true,
        ..ExportOptions::default()
    };
    let cancel = AtomicBool::new(false);
    let report = export_composed(
        &spec,
        &mut NoFrames,
        &out_mp4,
        &options,
        &mut |_| {},
        &cancel,
    )
    .expect("reframe export");
    let export_diff =
        compare_exported_frame(&ffmpeg, &out_mp4, 180, 320, 0.0, &direct).expect("compare");
    let probe = editroom_export::ffprobe(&out_mp4, &ffmpeg).expect("ffprobe reframe");
    let v = &probe.streams[0];
    println!(
        "{{\"check\":\"reframe_export\",\"size\":\"{}x{}\",\"frames\":{},\"encoder\":\"{}\",\"preview_crop_diff\":{crop_diff:.3},\"export_vs_direct_diff\":{export_diff:.3},\"ffprobe\":\"{} {}x{}\"}}",
        report.width,
        report.height,
        report.frames,
        report.encoder,
        v.codec,
        v.width.unwrap_or(0),
        v.height.unwrap_or(0)
    );

    // ---- 3. HEVC alpha usable path -------------------------------------
    let alpha_dir = scratch.join("alpha");
    std::fs::create_dir_all(&alpha_dir).expect("alpha dir");
    let hevc_ayuv = alpha_dir.join("hevc_alpha_ayuv.mov");
    let hevc_plain = alpha_dir.join("hevc_alpha_yuv420p.mov");
    let prores = alpha_dir.join("prores_4444_alpha.mov");
    let g = |path: &Path, args: &[&str]| {
        let mut full: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        full.push(path.display().to_string());
        run(
            &ffmpeg,
            &full.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    };
    let base_src = "color=c=red@0.5:s=64x64:d=0.4:r=10,format=rgba";
    let hevc_ok = g(
        &hevc_ayuv,
        &[
            "-y",
            "-f",
            "lavfi",
            "-i",
            base_src,
            "-c:v",
            "hevc_videotoolbox",
            "-alpha_quality",
            "0.75",
            "-pix_fmt",
            "ayuv",
            "-tag:v",
            "hvc1",
        ],
    );
    let _ = g(
        &hevc_plain,
        &[
            "-y",
            "-f",
            "lavfi",
            "-i",
            base_src,
            "-c:v",
            "hevc_videotoolbox",
            "-alpha_quality",
            "0.75",
            "-pix_fmt",
            "yuv420p",
            "-tag:v",
            "hvc1",
        ],
    );
    let prores_ok = g(
        &prores,
        &[
            "-y",
            "-f",
            "lavfi",
            "-i",
            base_src,
            "-c:v",
            "prores_ks",
            "-profile:v",
            "4",
            "-pix_fmt",
            "yuva444p10le",
            "-vendor",
            "apl0",
        ],
    );
    for (tag, path) in [
        ("hevc_ayuv", &hevc_ayuv),
        ("hevc_yuv420p", &hevc_plain),
        ("prores4444", &prores),
    ] {
        if !path.is_file() {
            println!("{{\"check\":\"alpha\",\"codec\":\"{tag}\",\"available\":false}}");
            continue;
        }
        let probe = probe_alpha(path, &ffmpeg).expect("probe alpha");
        let decoded = decode_frame_with_alpha(path, 0.0, &ffmpeg).expect("decode alpha");
        let centre = decoded.frame.get(32, 32);
        let mut base = Frame::filled(64, 64, Rgba::new(0.0, 0.0, 1.0, 1.0));
        base.composite_over(&decoded.frame, 1.0, editroom_render::BlendMode::Normal);
        let over = base.get(32, 32);
        let note = decoded.note.clone().unwrap_or_default();
        println!(
            "{{\"check\":\"alpha\",\"codec\":\"{tag}\",\"probe_codec\":\"{}\",\"probe_pix_fmt\":\"{}\",\"alpha_used\":{},\"centre_rgba\":\"{:.3},{:.3},{:.3},{:.3}\",\"over_blue_rgba\":\"{:.3},{:.3},{:.3},{:.3}\",\"note\":{note:?}}}",
            probe.codec,
            probe.pix_fmt,
            decoded.alpha_used,
            centre.r,
            centre.g,
            centre.b,
            centre.a,
            over.r,
            over.g,
            over.b,
            over.a
        );
        if tag == "hevc_ayuv" {
            write_png(
                &ffmpeg,
                &decoded.frame,
                &out_dir.join("hevc_alpha_decoded.png"),
            );
            write_png(&ffmpeg, &base, &out_dir.join("hevc_alpha_over_blue.png"));
        }
    }
    println!(
        "{{\"check\":\"alpha_encoders\",\"hevc_videotoolbox_alpha_plane\":{hevc_ok},\"prores_ks_4444\":{prores_ok},\"ffmpeg\":{ffmpeg_version:?},\"fallback\":\"ProRes 4444 when hevc_videotoolbox cannot carry an alpha plane\"}}"
    );

    // ---- 4. HDR / Log source colour ------------------------------------
    let hdr_dir = scratch.join("hdr");
    std::fs::create_dir_all(&hdr_dir).expect("hdr dir");
    let make_tagged = |name: &str, trc: &str, primaries: &str| -> PathBuf {
        let path = hdr_dir.join(name);
        let params = format!("colorprim={primaries}:transfer={trc}:colormatrix=bt2020nc");
        run(
            &ffmpeg,
            &[
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=gray:s=64x64:d=0.3:r=5,format=yuv420p10le",
                "-c:v",
                "libx265",
                "-pix_fmt",
                "yuv420p10le",
                "-x265-params",
                &params,
                "-color_primaries",
                primaries,
                "-color_trc",
                trc,
                "-colorspace",
                "bt2020nc",
                path.to_str().unwrap(),
            ],
        );
        path
    };
    for (name, trc, primaries) in [
        ("hlg.mp4", "arib-std-b67", "bt2020"),
        ("pq.mp4", "smpte2084", "bt2020"),
        ("sdr.mp4", "bt709", "bt709"),
    ] {
        let path = make_tagged(name, trc, primaries);
        let color = probe_source_color(&path, &ffmpeg).expect("probe source colour");
        println!(
            "{{\"check\":\"source_color_probe\",\"file\":\"{name}\",\"transfer\":\"{trc}\",\"primaries\":\"{primaries}\",\"detected\":\"{}\",\"supported\":{}}}",
            color.key(),
            color.is_supported()
        );
    }
    // Tone-map a 6-patch grey/colour strip with HLG, PQ and Standard, and
    // record the resulting Rec.709 pixels.
    let patches: [(f32, f32, f32); 6] = [
        (0.0, 0.0, 0.0),
        (0.2, 0.2, 0.2),
        (0.5, 0.5, 0.5),
        (0.75, 0.75, 0.75),
        (1.0, 1.0, 1.0),
        (0.8, 0.2, 0.1),
    ];
    let mut hdr_rows: Vec<(SourceColor, Frame)> = Vec::new();
    for color in [
        SourceColor::Standard,
        SourceColor::Hlg,
        SourceColor::Pq,
        SourceColor::AppleLog,
    ] {
        let mut spec = RenderSpec::new(600, 100, 30.0);
        let mut layer = RenderLayer::media("m", "/tmp/x.mp4", 0.0, 1.0);
        layer.source_color = Some(color);
        spec.layers.push(layer);
        let source = Frame::filled(600, 100, Rgba::new(0.5, 0.5, 0.5, 1.0));
        let mut provider = |_layer: &RenderLayer, _t: f64| Some(source.clone());
        let mut comp = Compositor::new(spec).expect("hdr comp");
        let rendered = comp.render_frame(0.1, &mut provider).expect("hdr frame");
        let out = rendered.get(300, 50);
        let notes = comp.notes().join(" | ");
        println!(
            "{{\"check\":\"hdr_grey_0.5_to_rec709\",\"source\":\"{}\",\"out_rgb\":\"{:.3},{:.3},{:.3}\",\"notes\":{notes:?}}}",
            color.key(),
            out.r,
            out.g,
            out.b
        );
        // Row of patches as raw source values.
        let mut row = Frame::filled(600, 100, Rgba::BLACK);
        for (i, (r, g, b)) in patches.iter().enumerate() {
            let px = Rgba::new(*r, *g, *b, 1.0);
            for y in 0..100 {
                for x in i * 100..(i + 1) * 100 {
                    row.set(x as u32, y, px);
                }
            }
        }
        let converted = if let Some(baked) = color.bake() {
            let mut f = row.clone();
            baked.apply_frame(&mut f);
            f
        } else {
            row.clone()
        };
        hdr_rows.push((color, converted));
    }
    // Contact sheet: Standard / HLG / PQ / AppleLog patch rows.
    let mut sheet = Frame::filled(600, 100 * hdr_rows.len() as u32, Rgba::BLACK);
    for (row_index, (_, frame)) in hdr_rows.iter().enumerate() {
        for y in 0..frame.height {
            for x in 0..frame.width {
                sheet.set(x, y + row_index as u32 * 100, frame.get(x, y));
            }
        }
    }
    write_png(&ffmpeg, &sheet, &out_dir.join("hdr_source_colors.png"));

    // Optional Apple clips from the original test generator: report what
    // ffprobe exposes and what detection says.
    if let Some(dir) = apple_clips {
        for name in ["hlg.mov", "pq.mov", "applelog.mov"] {
            let path = dir.join(name);
            if !path.is_file() {
                continue;
            }
            let color = probe_source_color(&path, &ffmpeg).expect("probe apple clip");
            println!(
                "{{\"check\":\"apple_test_clip\",\"file\":\"{name}\",\"detected\":\"{}\",\"supported\":{},\"unsupported_reason\":{:?}}}",
                color.key(),
                color.is_supported(),
                color.unsupported_reason()
            );
        }
    }
}
