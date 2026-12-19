//! Wave 4 X: the export planner's HEVC support and its quality tiers.
//! `plan_with` picks `hevc_videotoolbox` for `ExportCodec::Hevc` (never a
//! GPL encoder; an ffmpeg without it reports HEVC as unavailable) and maps
//! `ExportQuality::{High, Web}` to the encoder's rate control and the AAC
//! bitrate the way the original export sheet does.

#[allow(dead_code)]
mod common;

use std::path::Path;
use std::sync::atomic::AtomicBool;

use editroom_export::{Container, ExportError, ExportOptions, Strategy, export, plan_with};
use editroom_project::{ExportCodec, ExportQuality, MediaAsset, Project};

fn asset(path: &Path, duration: f64, kind: &str, has_audio: bool) -> MediaAsset {
    serde_json::from_value(serde_json::json!({
        "id": format!("00000000-0000-4000-8000-{:012}", duration as u64 * 1000 + kind.len() as u64),
        "path": path.to_string_lossy(),
        "name": "fixture",
        "kind": kind,
        "duration": duration,
        "width": 320,
        "height": 240,
        "fps": 30,
        "hasAudio": has_audio,
    }))
    .expect("asset json")
}

fn project(video: &Path, audio: &Path, seconds: f64) -> Project {
    let mut project = Project::new(320, 240, 30.0);
    let video = asset(video, seconds, "video", true);
    let audio = asset(audio, seconds, "audio", true);
    let video_id = video.id;
    let audio_id = audio.id;
    project.assets = vec![video, audio];
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    project.append_asset(video_id, v1, a1).expect("video clip");
    project.append_asset(audio_id, v1, a1).expect("audio clip");
    project
}

fn has_pair(command: &[String], flag: &str, value: &str) -> bool {
    command
        .windows(2)
        .any(|pair| pair[0] == flag && pair[1] == value)
}

fn value_of<'a>(command: &'a [String], flag: &str) -> Option<&'a str> {
    command
        .windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

fn options(codec: ExportCodec, quality: ExportQuality) -> ExportOptions {
    ExportOptions {
        codec,
        quality,
        ..ExportOptions::default()
    }
}

#[test]
fn quality_tiers_drive_the_encoders_rate_control_in_the_planner() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("planner-quality");
    let video = common::gen_video(&ffmpeg, &dir, 1.5, true);
    let audio = common::gen_audio(&ffmpeg, &dir, 1.5);
    let project = project(&video, &audio, 1.5);

    let high = plan_with(
        &project,
        &ffmpeg,
        &options(ExportCodec::H264, ExportQuality::High),
    )
    .expect("h264 high plan");
    let web = plan_with(
        &project,
        &ffmpeg,
        &options(ExportCodec::H264, ExportQuality::Web),
    )
    .expect("h264 web plan");
    let Strategy::Reencode { video_encoder } = &high.strategy else {
        panic!("plan_with always re-encodes");
    };
    assert!(matches!(
        video_encoder.as_str(),
        "h264_videotoolbox" | "libopenh264"
    ));
    // Keyframe interval: the original's 2 seconds (30 fps -> 60).
    assert!(has_pair(&high.command, "-g", "60"), "{:?}", high.command);
    // Audio: the original's AAC bitrates by tier.
    assert!(
        has_pair(&high.command, "-b:a", "256k"),
        "{:?}",
        high.command
    );
    assert!(has_pair(&web.command, "-b:a", "160k"), "{:?}", web.command);
    // Video rate control differs between the tiers on whichever H.264
    // encoder this ffmpeg has.
    if video_encoder == "h264_videotoolbox" {
        assert!(has_pair(&high.command, "-q:v", "65"), "{:?}", high.command);
        assert!(has_pair(&web.command, "-q:v", "45"), "{:?}", web.command);
    } else {
        let high_bitrate = value_of(&high.command, "-b:v").expect("-b:v");
        let web_bitrate = value_of(&web.command, "-b:v").expect("-b:v");
        assert_ne!(high_bitrate, web_bitrate);
        assert!(web_bitrate.ends_with('k') && high_bitrate.ends_with('k'));
    }
    assert!(
        high.notes.iter().any(|note| note.contains("High")),
        "{:?}",
        high.notes
    );
    assert!(
        web.notes.iter().any(|note| note.contains("Web")),
        "{:?}",
        web.notes
    );

    // HEVC through the planner: hevc_videotoolbox when the ffmpeg has it,
    // an honest error naming the missing encoder otherwise (never x265).
    let available = editroom_render_encoders(&ffmpeg);
    let hevc_high = plan_with(
        &project,
        &ffmpeg,
        &options(ExportCodec::Hevc, ExportQuality::High),
    );
    let hevc_web = plan_with(
        &project,
        &ffmpeg,
        &options(ExportCodec::Hevc, ExportQuality::Web),
    );
    if available.iter().any(|name| name == "hevc_videotoolbox") {
        let plan = hevc_high.expect("hevc high plan");
        assert_eq!(
            plan.strategy,
            Strategy::Reencode {
                video_encoder: "hevc_videotoolbox".into()
            }
        );
        assert!(has_pair(&plan.command, "-c:v", "hevc_videotoolbox"));
        assert!(has_pair(&plan.command, "-tag:v", "hvc1"));
        assert!(has_pair(&plan.command, "-q:v", "65"));
        assert!(has_pair(&plan.command, "-pix_fmt", "yuv420p"));
        assert!(has_pair(&plan.command, "-g", "60"));
        assert!(has_pair(&plan.command, "-b:a", "256k"));
        let web = hevc_web.expect("hevc web plan");
        assert!(has_pair(&web.command, "-q:v", "50"));
        assert!(has_pair(&web.command, "-b:a", "160k"));
        assert!(
            !plan
                .command
                .iter()
                .any(|arg| arg.contains("x265") || arg == "libx265"),
            "GPL x265 must never be used: {:?}",
            plan.command
        );
        // A full HEVC export from the planner: an hvc1-tagged hevc mp4.
        let out = dir.join("hevc.mp4");
        let cancel = AtomicBool::new(false);
        let report = export(&plan, &ffmpeg, &out, &mut |_| {}, &cancel).expect("hevc export");
        let probed = report.output.expect("ffprobe summary");
        assert_eq!(probed.streams[0].codec, "hevc");
        assert_eq!(probed.streams.len(), 2);
        assert_eq!(probed.streams[1].codec, "aac");
    } else {
        for error in [hevc_high, hevc_web] {
            let error = error.expect_err("HEVC without hevc_videotoolbox must fail");
            let text = error.to_string();
            assert!(
                matches!(error, ExportError::Unsupported(_))
                    && text.contains("HEVC export is not available")
                    && text.contains("hevc_videotoolbox"),
                "{text}"
            );
        }
    }
    // HEVC is not a WebM codec: the planner refuses it before encoding.
    let webm = plan_with(
        &project,
        &ffmpeg,
        &ExportOptions {
            container: Container::Webm,
            codec: ExportCodec::Hevc,
            ..ExportOptions::default()
        },
    );
    match webm {
        Err(error) => assert!(
            error
                .to_string()
                .contains("HEVC export is not available for WebM"),
            "{error}"
        ),
        Ok(plan) => panic!("HEVC in webm must be refused, got {:?}", plan.command),
    }
}

#[test]
fn webm_vp9_args_follow_the_tier_and_the_keyframe_interval() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("planner-webm-quality");
    let video = common::gen_video(&ffmpeg, &dir, 1.0, false);
    let project = project(&video, &video, 1.0);
    let plan = |quality| {
        plan_with(
            &project,
            &ffmpeg,
            &ExportOptions {
                container: Container::Webm,
                quality,
                ..ExportOptions::default()
            },
        )
        .expect("webm plan")
    };
    let high = plan(ExportQuality::High);
    let web = plan(ExportQuality::Web);
    if value_of(&high.command, "-c:v") == Some("libvpx-vp9") {
        assert!(has_pair(&high.command, "-crf", "32"), "{:?}", high.command);
        assert!(has_pair(&web.command, "-crf", "40"), "{:?}", web.command);
        // Aligned with the composed export: keyframe interval and row-mt.
        assert!(has_pair(&high.command, "-g", "60"), "{:?}", high.command);
        assert!(
            has_pair(&high.command, "-row-mt", "1"),
            "{:?}",
            high.command
        );
    }
    // HEVC is refused for WebM by the planner before anything runs.
    let error = plan_with(
        &project,
        &ffmpeg,
        &ExportOptions {
            container: Container::Webm,
            codec: ExportCodec::Hevc,
            ..ExportOptions::default()
        },
    )
    .expect_err("HEVC + WebM");
    assert!(
        error
            .to_string()
            .contains("HEVC export is not available for WebM"),
        "{error}"
    );
}

/// The ffmpeg's `-encoders` names (the test-side capability probe).
fn editroom_render_encoders(ffmpeg: &Path) -> Vec<String> {
    let output = std::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .expect("ffmpeg -encoders");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let flags = fields.next()?;
            let name = fields.next()?;
            (flags.len() == 6 && flags.starts_with('V')).then(|| name.to_string())
        })
        .collect()
}
