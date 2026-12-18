//! 1080p compositor benchmark: measures the CPU compositor's per-frame cost
//! for (a) one full-frame graded 1080p layer and (b) three layers — a graded
//! 1080p layer, a scaled/rotated PiP with Screen blend, and cached text.
//!
//!     cargo run --release -p editroom-render --example render_bench -- [frames]
//!
//! Scope (the 口径 for `docs/evidence/p2/render/REPORT.md`): `render_frame`
//! calls only, with an in-memory `FrameProvider` that clones a cached
//! 1920x1080 BGRA source frame per request; it excludes file decoding,
//! audio, H.264 encoding and display. Run alone (no concurrent compile).

use std::time::Instant;

use editroom_render::{
    BlendMode, Compositor, GradeParams, RenderLayer, RenderSpec, Rgba, TextOutline, TextShadow,
    TextSpec, TransformSpec, WheelPoint,
};

struct SyntheticProvider {
    frame_full: editroom_render::Frame,
    frame_pip: editroom_render::Frame,
}

impl editroom_render::FrameProvider for SyntheticProvider {
    fn frame_at(
        &mut self,
        layer: &RenderLayer,
        source_time: f64,
    ) -> Option<editroom_render::Frame> {
        match layer.id.as_str() {
            "base" => Some(self.frame_full.clone()),
            "pip" => Some(self.frame_pip.clone()),
            _ => {
                let _ = source_time;
                None
            }
        }
    }
}

fn make_gradient(width: u32, height: u32, phase: f32) -> editroom_render::Frame {
    let mut data = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let i = (y as usize * width as usize + x as usize) * 4;
            let r = (x as f32 / width as f32 * 255.0 + phase).rem_euclid(256.0) as u8;
            let g = (y as f32 / height as f32 * 255.0) as u8;
            let b = (((x + y) % 256) as f32 * 0.7 + 40.0) as u8;
            data[i] = b;
            data[i + 1] = g;
            data[i + 2] = r;
            data[i + 3] = 255;
        }
    }
    editroom_render::Frame::from_bgra(width, height, data).expect("frame")
}

fn stats(samples_ms: &mut [f64]) -> (f64, f64, f64, f64, f64) {
    samples_ms.sort_by(|a, b| a.total_cmp(b));
    let n = samples_ms.len();
    let mean = samples_ms.iter().sum::<f64>() / n as f64;
    let median = samples_ms[n / 2];
    let p95 = samples_ms[((n as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(n - 1)];
    let min = samples_ms[0];
    let max = samples_ms[n - 1];
    (mean, median, p95, min, max)
}

fn run_case(
    name: &str,
    spec: RenderSpec,
    frames: usize,
    provider: &mut SyntheticProvider,
) -> String {
    let mut comp = Compositor::new(spec).expect("compositor");
    // Warm-up: text rasterisation, allocator, caches.
    for i in 0..5 {
        let t = i as f64 / 30.0;
        let _ = comp.render_frame(t, provider).expect("warmup frame");
    }
    let mut samples = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = (i as f64) / 30.0;
        let started = Instant::now();
        let frame = comp.render_frame(t, provider).expect("frame");
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(&frame);
        samples.push(elapsed);
    }
    let (mean, median, p95, min, max) = stats(&mut samples);
    let fps = 1000.0 / mean;
    format!(
        "{{\"case\":\"{name}\",\"frames\":{frames},\"mean_ms\":{mean:.2},\"median_ms\":{median:.2},\"p95_ms\":{p95:.2},\"min_ms\":{min:.2},\"max_ms\":{max:.2},\"effective_fps\":{fps:.1}}}"
    )
}

fn sysctl(key: &str) -> String {
    std::process::Command::new("sysctl")
        .args(["-n", key])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let frames: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let (width, height) = (1920u32, 1080u32);

    let base_src = make_gradient(width, height, 0.0);
    let pip_src = make_gradient(640, 360, 80.0);
    let mut provider = SyntheticProvider {
        frame_full: base_src,
        frame_pip: pip_src,
    };

    // Case A: one full-frame graded 1080p layer.
    let mut single = RenderSpec::new(width, height, 30.0);
    single.duration = 4.0;
    let mut base = RenderLayer::media("base", "/synthetic/base", 0.0, 4.0);
    base.grade = GradeParams {
        look: Some("Film print".into()),
        look_intensity: 1.0,
        exposure: 0.15,
        contrast: 12.0,
        saturation: 18.0,
        temperature: 8.0,
        tint: -4.0,
        shadows: WheelPoint { x: 0.08, y: -0.06 },
        midtones: WheelPoint { x: 0.02, y: 0.03 },
        highlights: WheelPoint { x: -0.05, y: 0.07 },
        shadows_level: 8.0,
        midtones_level: 4.0,
        highlights_level: -6.0,
        ..GradeParams::default()
    };
    single.layers.push(base.clone());
    let case_a = run_case("single_1080p_graded", single, frames, &mut provider);

    // Case B: graded base + rotated/scaled PiP Screen layer + text with
    // outline and shadow (text rasterised once, composited per frame).
    let mut multi = RenderSpec::new(width, height, 30.0);
    multi.duration = 4.0;
    multi.layers.push(base.clone());
    let mut pip = RenderLayer::media("pip", "/synthetic/pip", 0.0, 4.0);
    pip.transform = TransformSpec {
        x: 0.32,
        y: -0.30,
        scale: 0.36,
        rotation: 12.0,
        opacity: 0.85,
    };
    pip.blend = BlendMode::Screen;
    multi.layers.push(pip);
    let mut text_spec = TextSpec::new("Editroom Render 1080p");
    text_spec.size = 96.0;
    text_spec.color = Rgba::WHITE;
    text_spec.x = 0.5;
    text_spec.y = 0.86;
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
    multi
        .layers
        .push(RenderLayer::text("title", text_spec, 0.0, 4.0));
    let case_b = run_case("three_layer_graded_pip_text", multi, frames, &mut provider);

    let machine = format!(
        "{} {} | {}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        sysctl("machdep.cpu.brand_string")
    );
    let profile = if cfg!(debug_assertions) {
        "dev"
    } else {
        "release"
    };
    let json = format!(
        "RESULT_JSON {{\"machine\":\"{}\",\"profile\":\"{}\",\"resolution\":\"{}x{}\",\"scope\":\"render_frame only; in-memory provider clones cached source frames; excludes decode/encode/display\",\"cases\":[{},{}]}}",
        machine.replace('"', ""),
        profile,
        width,
        height,
        case_a,
        case_b
    );
    eprintln!("{json}");
    println!("{json}");
}
