//! The container format matrix: fixtures generated with the machine's ffmpeg
//! (MXF with MPEG-2 video, MXF with DNxHD, Matroska with H.264 and with HEVC,
//! WebM with VP9/Opus, AVI with MPEG-4, MOV with H.264) run through the
//! existing engine crates — `editroom_media::probe`, a decoded thumbnail and
//! an `editroom_export` export to mp4 — without changing those crates.
//!
//! Every case prints one `FORMAT_MATRIX ...` line on stderr (the evidence
//! script records them). The test fails if any generated fixture cannot be
//! probed, decoded or exported; an ffmpeg that lacks an encoder skips that
//! case with a printed reason. Skipped with a reason when ffmpeg is missing.
mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use common::scratch;
use editroom_project::{MediaAsset, MediaKind, Project};

struct Case {
    name: &'static str,
    extension: &'static str,
    width: u32,
    height: u32,
    fps: f64,
    seconds: f64,
    /// Encoder arguments after the two lavfi inputs (video then audio).
    encode: &'static [&'static str],
    video_codec: &'static str,
    audio_codec: Option<&'static str>,
    container_hint: &'static str,
}

const CASES: &[Case] = &[
    Case {
        name: "mxf_mpeg2",
        extension: "mxf",
        width: 320,
        height: 240,
        fps: 25.0,
        seconds: 1.0,
        encode: &[
            "-c:v",
            "mpeg2video",
            "-pix_fmt",
            "yuv422p",
            "-b:v",
            "2M",
            "-minrate",
            "2M",
            "-maxrate",
            "2M",
            "-bufsize",
            "2M",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
        ],
        video_codec: "mpeg2video",
        audio_codec: Some("pcm_s16le"),
        container_hint: "mxf",
    },
    Case {
        name: "mxf_dnxhd",
        extension: "mxf",
        width: 1280,
        height: 720,
        fps: 25.0,
        seconds: 1.0,
        encode: &[
            "-c:v",
            "dnxhd",
            "-pix_fmt",
            "yuv422p",
            "-b:v",
            "60M",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
        ],
        video_codec: "dnxhd",
        audio_codec: Some("pcm_s16le"),
        container_hint: "mxf",
    },
    Case {
        name: "mkv_h264",
        extension: "mkv",
        width: 320,
        height: 240,
        fps: 25.0,
        seconds: 1.0,
        encode: &[
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        video_codec: "h264",
        audio_codec: Some("aac"),
        container_hint: "matroska",
    },
    Case {
        name: "mkv_hevc",
        extension: "mkv",
        width: 320,
        height: 240,
        fps: 25.0,
        seconds: 1.0,
        encode: &[
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-x265-params",
            "log-level=error",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        video_codec: "hevc",
        audio_codec: Some("aac"),
        container_hint: "matroska",
    },
    Case {
        name: "webm_vp9",
        extension: "webm",
        width: 320,
        height: 240,
        fps: 25.0,
        seconds: 1.0,
        encode: &[
            "-c:v",
            "libvpx-vp9",
            "-b:v",
            "0",
            "-crf",
            "45",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-c:a",
            "libopus",
            "-b:a",
            "64k",
        ],
        video_codec: "vp9",
        audio_codec: Some("opus"),
        container_hint: "webm",
    },
    Case {
        name: "avi_mpeg4",
        extension: "avi",
        width: 320,
        height: 240,
        fps: 25.0,
        seconds: 1.0,
        encode: &["-c:v", "mpeg4", "-q:v", "5", "-c:a", "mp3"],
        video_codec: "mpeg4",
        // FFmpeg's decoder name for MP3-in-AVI is `mp3float` (the probe
        // reports the decoder that will be opened, not the codec id).
        audio_codec: Some("mp3float"),
        container_hint: "avi",
    },
    Case {
        name: "mov_h264",
        extension: "mov",
        width: 320,
        height: 240,
        fps: 25.0,
        seconds: 1.0,
        encode: &[
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        video_codec: "h264",
        audio_codec: Some("aac"),
        container_hint: "mov",
    },
];

fn generate(ffmpeg: &Path, case: &Case, out: &Path) -> Result<(), String> {
    let video_source = format!(
        "testsrc2=size={}x{}:rate={}:d={}",
        case.width, case.height, case.fps, case.seconds
    );
    let audio_source = format!("sine=frequency=440:sample_rate=48000:d={}", case.seconds);
    let seconds = case.seconds.to_string();
    let out_text = out.to_str().expect("utf8 path");
    let mut args: Vec<&str> = vec![
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        &video_source,
        "-f",
        "lavfi",
        "-i",
        &audio_source,
    ];
    args.extend(case.encode.iter().copied());
    args.extend(["-t", &seconds, out_text]);
    let output = Command::new(ffmpeg)
        .args(&args)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn build_project(info: &editroom_media::MediaInfo, path: &Path, name: &str) -> Project {
    let video = info.video.as_ref().expect("video stream");
    let fps = info.fps().unwrap_or(25.0);
    let mut project = Project::new(video.width, video.height, fps);
    let asset_id = editroom_project::AssetId::new_v4();
    let asset = MediaAsset {
        id: asset_id,
        path: path.to_string_lossy().into_owned(),
        relative_path: None,
        playable_path: None,
        name: name.to_owned(),
        kind: MediaKind::Video,
        duration: info.duration.as_secs_f64(),
        width: i64::from(video.width),
        height: i64::from(video.height),
        fps,
        has_audio: info.audio.is_some(),
        bookmark: None,
        other: BTreeMap::new(),
    };
    project.assets.push(asset);
    let video_track = project.video_tracks[0].id;
    let audio_track = project.audio_tracks[0].id;
    let clips = project
        .append_asset(asset_id, video_track, audio_track)
        .expect("append asset");
    assert!(!clips.is_empty());
    project
}

#[test]
fn format_matrix_probe_decode_export() {
    let Some(ffmpeg) = editroom_export::locate_ffmpeg() else {
        for case in CASES {
            eprintln!("FORMAT_MATRIX {} SKIP reason=no_ffmpeg", case.name);
        }
        eprintln!(
            "FORMAT_MATRIX SUMMARY passed=0 skipped={} failed=0 reason=no_ffmpeg",
            CASES.len()
        );
        return;
    };
    let dir = scratch("format-matrix");
    let mut failures: Vec<String> = Vec::new();
    let mut passed = 0;
    let mut skipped = 0;
    for case in CASES {
        let path = dir.join(format!("{}.{}", case.name, case.extension));
        if let Err(error) = generate(&ffmpeg, case, &path) {
            if error.contains("Unknown encoder")
                || error.contains("not found")
                || error.contains("Unrecognized option")
            {
                skipped += 1;
                eprintln!("FORMAT_MATRIX {} SKIP generation: {error}", case.name);
                continue;
            }
            failures.push(format!("{}: generation failed: {error}", case.name));
            eprintln!("FORMAT_MATRIX {} FAIL generation: {error}", case.name);
            continue;
        }
        // 1. Probe through editroom-media.
        let info = match editroom_media::probe(&path) {
            Ok(info) => info,
            Err(error) => {
                failures.push(format!("{}: probe failed: {error}", case.name));
                eprintln!("FORMAT_MATRIX {} FAIL probe: {error}", case.name);
                continue;
            }
        };
        let Some(video) = info.video.as_ref() else {
            failures.push(format!("{}: probe reported no video stream", case.name));
            eprintln!("FORMAT_MATRIX {} FAIL probe: no video stream", case.name);
            continue;
        };
        let duration = info.duration.as_secs_f64();
        let mut problems = Vec::new();
        if !info.format.contains(case.container_hint) {
            problems.push(format!(
                "format {:?} lacks {:?}",
                info.format, case.container_hint
            ));
        }
        if video.codec != case.video_codec {
            problems.push(format!("codec {} != {}", video.codec, case.video_codec));
        }
        if (video.width, video.height) != (case.width, case.height) {
            problems.push(format!(
                "size {}x{} != {}x{}",
                video.width, video.height, case.width, case.height
            ));
        }
        if (duration - case.seconds).abs() > 0.15 {
            problems.push(format!("duration {duration:.3}s != {:.1}s", case.seconds));
        }
        let audio_codec = info.audio.as_ref().map(|audio| audio.codec.clone());
        if audio_codec.as_deref() != case.audio_codec {
            problems.push(format!("audio {:?} != {:?}", audio_codec, case.audio_codec));
        }

        // 2. Decode a thumbnail frame through editroom-media.
        let thumbnail = editroom_media::thumbnail(&path, Duration::from_millis(300), 160);
        let thumb_desc = match &thumbnail {
            Ok(frame) => {
                let non_blank = frame
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0);
                let expected_width =
                    ((u64::from(case.height) * 160) / u64::from(case.width)).max(1) as u32;
                if frame.width != 160 || frame.height != expected_width {
                    problems.push(format!(
                        "thumbnail {}x{} != 160x{}",
                        frame.width, frame.height, expected_width
                    ));
                }
                if !non_blank {
                    problems.push("thumbnail is blank".to_owned());
                }
                format!("{}x{}", frame.width, frame.height)
            }
            Err(error) => {
                problems.push(format!("thumbnail failed: {error}"));
                "error".to_owned()
            }
        };

        // 3. Export a one-clip project to mp4 through editroom-export.
        let output_path = dir.join(format!("{}-export.mp4", case.name));
        let export_desc = match export_case(&ffmpeg, &info, &path, case.name, &output_path) {
            Ok(summary) => summary,
            Err(error) => {
                problems.push(format!("export failed: {error}"));
                "error".to_owned()
            }
        };
        if !problems.is_empty() {
            failures.push(format!("{}: {}", case.name, problems.join("; ")));
            eprintln!("FORMAT_MATRIX {} FAIL {}", case.name, problems.join("; "));
            continue;
        }
        passed += 1;
        let source_bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        eprintln!(
            "FORMAT_MATRIX {} OK container=\"{}\" probe=OK(codec={} {}x{} {:.2}s audio={} source_bytes={source_bytes}) thumbnail=OK({}) export=OK({})",
            case.name,
            info.format,
            video.codec,
            video.width,
            video.height,
            duration,
            audio_codec.as_deref().unwrap_or("none"),
            thumb_desc,
            export_desc
        );
    }
    eprintln!(
        "FORMAT_MATRIX SUMMARY passed={passed} skipped={skipped} failed={}",
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "format matrix failures:\n  {}",
        failures.join("\n  ")
    );
    assert!(passed > 0, "no format case ran");
}

fn export_case(
    ffmpeg: &Path,
    info: &editroom_media::MediaInfo,
    source: &Path,
    name: &str,
    output: &Path,
) -> Result<String, String> {
    let project = build_project(info, source, name);
    let plan = editroom_export::plan(&project, ffmpeg).map_err(|error| error.to_string())?;
    let strategy = format!("{:?}", plan.strategy);
    let cancel = AtomicBool::new(false);
    let mut progress_events = 0_usize;
    let started = Instant::now();
    let report = editroom_export::export(
        &plan,
        ffmpeg,
        output,
        &mut |_progress| progress_events += 1,
        &cancel,
    )
    .map_err(|error| error.to_string())?;
    let size = std::fs::metadata(output)
        .map_err(|error| format!("output missing after export: {error}"))?
        .len();
    if size == 0 {
        return Err("exported file is empty".to_owned());
    }
    let summary = report
        .output
        .ok_or_else(|| "ffprobe found no output summary".to_owned())?;
    let video_ok = summary
        .streams
        .iter()
        .any(|stream| stream.kind == "video" && matches!(stream.codec.as_str(), "h264" | "hevc"));
    if !video_ok {
        return Err(format!(
            "exported file has no H.264/HEVC video stream: {:?}",
            summary.streams
        ));
    }
    let audio_present = summary.streams.iter().any(|stream| stream.kind == "audio");
    if info.audio.is_some() && !audio_present {
        return Err("exported file lost the audio stream".to_owned());
    }
    Ok(format!(
        "strategy={strategy} output={} events={progress_events} elapsed_ms={:.0} bytes={}",
        summary
            .streams
            .iter()
            .map(|stream| format!("{}:{}", stream.kind, stream.codec))
            .collect::<Vec<_>>()
            .join("+"),
        started.elapsed().as_secs_f64() * 1000.0,
        size
    ))
}
