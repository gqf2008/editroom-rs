//! Issue 21 review follow-up: hundreds of compressed (or voice-isolated)
//! clips must not exhaust the process's file descriptors. The export builds
//! a clip's streaming reader lazily on its first read and releases it when
//! the clip's frames are all produced, and tracks the mixer does not read
//! (muted, or unsoloed while another track is soloed) are never opened.

#[allow(dead_code)]
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use editroom_audio::fade::FadeCurve;
use editroom_export::{AudioClipPlan, AudioRenderPlan, AudioTrackPlan, render_audio_wav};

fn open_fds() -> usize {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_dir("/proc/self/fd")
            .map(std::iter::Iterator::count)
            .unwrap_or(0)
    }
    #[cfg(target_os = "macos")]
    {
        std::fs::read_dir("/dev/fd")
            .map(std::iter::Iterator::count)
            .unwrap_or(0)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        0
    }
}

fn clip(path: &Path, start: f64, duration: f64) -> AudioClipPlan {
    AudioClipPlan {
        path: path.to_string_lossy().into_owned(),
        timeline_start: start,
        duration,
        clip_start: start,
        clip_duration: duration,
        source_start: 0.0,
        speed: 1.0,
        gain_db: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        fade_in_curve: FadeCurve::Linear,
        fade_out_curve: FadeCurve::Linear,
        eq: None,
        voice_isolation: None,
    }
}

fn track(clips: Vec<AudioClipPlan>, muted: bool, solo: bool) -> AudioTrackPlan {
    AudioTrackPlan {
        gain_db: 0.0,
        muted,
        solo,
        duck_under: None,
        duck_db: -12.0,
        clips,
    }
}

fn plan(total: f64, tracks: Vec<AudioTrackPlan>) -> AudioRenderPlan {
    AudioRenderPlan {
        sample_rate: 48_000,
        channels: 2,
        total,
        target_lufs: None,
        true_peak_db: -1.5,
        force_limit: false,
        tracks,
    }
}

fn gen_aac(dir: &Path, name: &str, seconds: f64) -> Option<PathBuf> {
    let ffmpeg = common::ffmpeg_or_skip()?;
    let path = dir.join(name);
    let args: Vec<String> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100",
        "-c:a",
        "aac",
        "-b:a",
        "96k",
        "-ar",
        "44100",
        "-t",
        &seconds.to_string(),
    ]
    .iter()
    .map(|s| s.to_string())
    .chain(std::iter::once(path.to_string_lossy().into_owned()))
    .collect();
    common::run_ffmpeg(&ffmpeg, &args);
    Some(path)
}

/// 30 tracks x 5 two-second AAC clips (150 compressed clips, 10 s): each
/// clip spans two mixer chunks, so up to one reader per track is open at a
/// time (30), never all 150 at once — and every reader is released when its
/// clip ends. Previously every clip's reader was opened in `new()`.
#[test]
fn many_compressed_clips_do_not_exhaust_file_descriptors_or_leak_them() {
    let dir = common::case_dir("clip-fd-budget");
    let Some(aac) = gen_aac(&dir, "tone-2s.m4a", 2.0) else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let baseline = open_fds();
    let mut tracks = Vec::new();
    for _ in 0..30 {
        let clips: Vec<AudioClipPlan> = (0..5).map(|i| clip(&aac, i as f64 * 2.0, 2.0)).collect();
        tracks.push(track(clips, false, false));
    }
    let p = plan(10.0, tracks);
    let cancel = AtomicBool::new(false);
    let out = dir.join("many-clips.wav");
    let mut max_fds = baseline;
    render_audio_wav(&p, &cancel, &out, Some(&dir), &mut |_| {
        max_fds = max_fds.max(open_fds());
    })
    .expect("150 compressed clips render");
    let after = open_fds();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        max_fds <= baseline + 48,
        "open fds peaked at {max_fds} (baseline {baseline}) for 30 active tracks — readers must be \
         opened lazily and released per clip"
    );
    assert!(
        after <= baseline + 8,
        "open fds after the render: {after} (baseline {baseline}) — readers leaked"
    );
}

/// Tracks the mixture does not read are never opened: a muted track and an
/// unsoloed track hold clips whose paths do not exist (and one is
/// voice-isolated, so opening it would also run the two analysis passes) yet
/// the render succeeds. A missing source on an audible track still fails.
#[test]
fn muted_or_unsoloed_clips_are_never_opened() {
    let dir = common::case_dir("clip-never-opened");
    let wav = dir.join("tone.wav");
    {
        // 0.25 s 48 kHz mono PCM16 tone.
        use std::io::Write;
        let rate = 48_000u32;
        let frames = rate as usize / 4;
        let mut data = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64 / f64::from(rate);
            let v = (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 0.5;
            data.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
        }
        let data_bytes = data.len() as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.extend_from_slice(&data);
        let mut file = std::fs::File::create(&wav).expect("create wav");
        file.write_all(&out).expect("write wav");
    }
    let missing = dir.join("does-not-exist.m4a");
    let mut isolated = clip(&missing, 0.0, 0.25);
    isolated.voice_isolation = Some(90.0);
    let tracks = vec![
        track(vec![clip(&wav, 0.0, 0.25)], false, true),
        track(vec![clip(&missing, 0.0, 0.25)], true, false),
        track(vec![isolated], false, false),
    ];
    let cancel = AtomicBool::new(false);
    let out = dir.join("muted-solo.wav");
    let report = render_audio_wav(&plan(0.25, tracks), &cancel, &out, Some(&dir), &mut |_| {})
        .expect("muted/unsoloed tracks with missing media must not be opened");
    assert_eq!(report.frames, 12_000);

    // The same missing clip on an audible track is an error, not silence.
    let audible = vec![
        track(vec![clip(&wav, 0.0, 0.25)], false, false),
        track(vec![clip(&missing, 0.0, 0.25)], false, true),
    ];
    let error = render_audio_wav(
        &plan(0.25, audible),
        &cancel,
        &dir.join("audible-missing.wav"),
        Some(&dir),
        &mut |_| {},
    )
    .expect_err("an audible clip with a missing source must fail");
    assert!(
        error.to_string().contains("decoding") || error.to_string().contains("does-not-exist"),
        "{error}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
