//! Shared fixtures for the export tests: real ffmpeg-generated clips under
//! `CARGO_TARGET_DIR` (never /tmp, never the repo), skipped with a printed
//! reason when the machine has no ffmpeg.

use std::path::{Path, PathBuf};
use std::process::Command;

use editroom_export::{AudioRenderPlan, AudioRenderReport, MediaSummary, ffprobe, locate_ffmpeg};

/// The ffmpeg to drive tests with, or None (tests print why they skip).
pub fn ffmpeg_or_skip() -> Option<PathBuf> {
    locate_ffmpeg()
}

/// The external target directory tests may write into. Falls back to the
/// workspace's own `target/` when CARGO_TARGET_DIR is unset (the repo's
/// wrapper and scripts always set it to the external disk).
pub fn scratch() -> PathBuf {
    let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let dir = PathBuf::from(base).join("editroom-export-tests");
    std::fs::create_dir_all(&dir).expect("scratch dir creates");
    dir
}

/// A name no other call shares: the process id, a per-process counter and
/// the clock, so two test binaries (or two cargo runs sharing one target
/// directory) never land on the same folder.
pub fn unique_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        nanos
    )
}

/// A fresh folder for one test: `<name>-<pid>-<counter>-<nanos>` under the
/// scratch dir. Every call is a new folder (nothing is removed first), so
/// fixtures of tests running in parallel never collide (an earlier version
/// reused `<name>` and two processes sharing a target directory could
/// delete each other's media mid-test).
pub fn case_dir(name: &str) -> PathBuf {
    let dir = scratch().join(format!("{name}-{}", unique_suffix()));
    std::fs::create_dir_all(&dir).expect("case dir creates");
    dir
}

/// Runs an ffmpeg command to completion; panics with its stderr on failure.
pub fn run_ffmpeg(ffmpeg: &Path, args: &[String]) {
    let output = Command::new(ffmpeg)
        .args(args)
        .output()
        .expect("ffmpeg spawns");
    assert!(
        output.status.success(),
        "fixture generation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Generates a 320x240, 30 fps h264+aac mp4 of `seconds` length. libx264
/// makes test data only; the product never links it (AGENTS.md §11).
pub fn gen_video(ffmpeg: &Path, dir: &Path, seconds: f64, with_audio: bool) -> PathBuf {
    let path = dir.join("src.mp4");
    // `-t` sits directly before the output path: an output option that ends
    // the encode after `seconds` (both sources are infinite; `-t` placed
    // earlier would bind to the wrong input and the encode would never end).
    let secs = seconds.to_string();
    let mut args: Vec<String> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x240:rate=30",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if with_audio {
        args.extend(
            ["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]
                .iter()
                .map(|s| s.to_string()),
        );
    }
    args.extend(
        ["-c:v", "libx264", "-pix_fmt", "yuv420p"]
            .iter()
            .map(|s| s.to_string()),
    );
    if with_audio {
        args.extend(
            ["-c:a", "aac", "-b:a", "128k"]
                .iter()
                .map(|s| s.to_string()),
        );
    }
    args.push("-t".to_string());
    args.push(secs);
    args.push(path.to_str().expect("utf8 path").to_string());
    run_ffmpeg(ffmpeg, &args);
    path
}

/// Generates an aac audio-only m4a of `seconds` length at 48 kHz.
pub fn gen_audio(ffmpeg: &Path, dir: &Path, seconds: f64) -> PathBuf {
    let path = dir.join("src.m4a");
    let args: Vec<String> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=600:sample_rate=48000",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        "-t",
        &seconds.to_string(),
        path.to_str().expect("utf8 path"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    run_ffmpeg(ffmpeg, &args);
    path
}

/// ffprobe's summary of a generated or exported file.
pub fn probe(file: &Path, ffmpeg: &Path) -> MediaSummary {
    ffprobe(file, ffmpeg).expect("probe succeeds on a fixture")
}

/// The whole-buffer `render_audio` of the implementation before Wave 4 X
/// (`6b4c2c2:crates/editroom-export/src/audio.rs`), kept verbatim as the
/// reference the streaming render is proven bit-identical to. Only `Result`
/// is mapped to `Err(String)` so the test file needs no crate-internal type.
#[allow(dead_code)] // only the binaries that compare against the legacy path call it
#[allow(clippy::too_many_lines)]
pub fn legacy_render_audio(
    plan: &AudioRenderPlan,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(Vec<f32>, AudioRenderReport), String> {
    use std::time::Duration;

    use editroom_audio::{
        MixClip, MixTimeline, MixTrack, apply_normalization, limit_aligned, measure, mix,
        normalize_plan,
    };
    if plan.sample_rate != 48_000 || plan.channels != 2 {
        return Err(format!(
            "the DSP audio mix renders only 48 kHz stereo; the plan asked for {} Hz / {} channel(s)",
            plan.sample_rate, plan.channels
        ));
    }
    let rate = plan.sample_rate;
    let mut mix_tracks: Vec<MixTrack> = Vec::with_capacity(plan.tracks.len());
    for track in &plan.tracks {
        let mut mix_track = MixTrack {
            gain_db: track.gain_db,
            muted: track.muted,
            solo: track.solo,
            duck_under: track.duck_under,
            duck_db: track.duck_db,
            clips: Vec::with_capacity(track.clips.len()),
        };
        for clip in &track.clips {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("export cancelled".into());
            }
            let speed = if clip.speed.is_finite() && clip.speed > 0.0 {
                clip.speed
            } else {
                1.0
            };
            let source_span = (clip.duration * speed).max(0.0);
            let from = Duration::from_secs_f64(clip.source_start.max(0.0));
            let to = Duration::from_secs_f64((clip.source_start.max(0.0) + source_span).max(0.0));
            let pcm = editroom_media::decode_audio_stereo(Path::new(&clip.path), from, to, rate)
                .map_err(|error| format!("decoding {}: {error}", clip.path))?;
            let mut samples = pcm.samples;
            let want_frames = (source_span * f64::from(rate)).round() as usize;
            let delta = pcm.start.as_secs_f64() - from.as_secs_f64();
            let shift = (delta * f64::from(rate)).round() as i64;
            if shift > 0 {
                let mut padded = vec![0.0_f32; shift as usize * 2];
                padded.extend_from_slice(&samples);
                samples = padded;
            } else if shift < 0 {
                let skip = (-shift) as usize * 2;
                samples = samples.into_iter().skip(skip).collect();
            }
            samples.resize(want_frames * 2, 0.0);
            if let Some(amount) = clip.voice_isolation {
                samples = editroom_audio::enhance::mix_voice_isolation(&samples, amount);
            }
            mix_track.clips.push(MixClip {
                start: clip.timeline_start,
                duration: clip.duration,
                clip_start: clip.clip_start,
                clip_duration: clip.clip_duration,
                pcm: samples,
                gain_db: clip.gain_db,
                fade_in: clip.fade_in,
                fade_out: clip.fade_out,
                fade_in_curve: clip.fade_in_curve,
                fade_out_curve: clip.fade_out_curve,
                speed,
                eq: clip.eq,
            });
        }
        mix_tracks.push(mix_track);
    }
    if cancel.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("export cancelled".into());
    }
    let timeline = MixTimeline {
        tracks: mix_tracks,
        master_gain_db: 0.0,
        limiter_ceiling_db: None,
    };
    let mixed = mix(&timeline, plan.total);
    let frames = mixed.len() / 2;
    if mixed.is_empty() {
        return Ok((
            mixed,
            AudioRenderReport {
                frames,
                before: None,
                after: None,
                gain_db: 0.0,
                limit_db: None,
                normalized: false,
            },
        ));
    }
    let ceiling = plan.true_peak_db;
    let (processed, report) = match plan.target_lufs {
        Some(target) => match normalize_plan(&mixed, 2, target, ceiling, plan.force_limit) {
            Some(norm) => {
                let processed = apply_normalization(&mixed, 2, &norm);
                let after = measure(&processed, 2, rate);
                (
                    processed,
                    AudioRenderReport {
                        frames,
                        before: Some(norm.before),
                        after,
                        gain_db: norm.gain_db,
                        limit_db: norm.limit_db,
                        normalized: true,
                    },
                )
            }
            None => {
                let (processed, limit_db) = if plan.force_limit {
                    (limit_aligned(ceiling, &mixed), Some(ceiling))
                } else {
                    (mixed, None)
                };
                let before = measure(&processed, 2, rate);
                (
                    processed,
                    AudioRenderReport {
                        frames,
                        before,
                        after: None,
                        gain_db: 0.0,
                        limit_db,
                        normalized: false,
                    },
                )
            }
        },
        None => {
            let (processed, limit_db) = if plan.force_limit {
                (limit_aligned(ceiling, &mixed), Some(ceiling))
            } else {
                (mixed, None)
            };
            let before = measure(&processed, 2, rate);
            (
                processed,
                AudioRenderReport {
                    frames,
                    before,
                    after: None,
                    gain_db: 0.0,
                    limit_db,
                    normalized: false,
                },
            )
        }
    };
    let mut processed = processed;
    processed.resize(frames * 2, 0.0);
    Ok((processed, report))
}
