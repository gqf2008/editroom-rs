//! Issue 9: the audio export's peak memory must be bounded and independent
//! of the timeline's length. This binary installs a counting global
//! allocator and renders a long plan through the streaming path: the live
//! bytes it registers are the test's own measure of "how much the render
//! holds at once".
//!
//! (One test in its own binary so nothing else allocates during the
//! measurement; run it alone with `cargo test -p editroom-export --test
//! streaming_audio_memory -- --test-threads=1`.)
//!
//! This counts live bytes, not RSS: on macOS the process footprint also
//! keeps freed large blocks around, which is why the export's decoder
//! window is 10 s (the RSS delta is measured in
//! docs/evidence/p2/wave4-export/REPORT.md §3).

#[allow(dead_code)]
mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use editroom_audio::fade::FadeCurve;
use editroom_export::{AudioClipPlan, AudioRenderPlan, AudioTrackPlan, render_audio_wav};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static MAX_SINGLE: AtomicUsize = AtomicUsize::new(0);

fn note_alloc(size: usize) {
    let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(live, Ordering::Relaxed);
    ALLOCS.fetch_add(1, Ordering::Relaxed);
    MAX_SINGLE.fetch_max(size, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            note_alloc(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            note_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            if new_size >= layout.size() {
                note_alloc(new_size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        new
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// An 8 kHz mono PCM16 tone WAV (the issue's fixture): 8 kHz mono at 16 bits
/// is 16 KiB/s on disk, decoded and resampled to 48 kHz stereo f32 it is
/// 384 KiB/s of mix — 1.29 GiB for 1 h.
fn write_tone_wav(path: &Path, seconds: f64) {
    let rate = 8_000u32;
    let frames = (seconds * f64::from(rate)) as usize;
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
    std::fs::write(path, out).expect("write tone wav");
}

fn plan_for(wav: &Path, seconds: f64, tracks: usize) -> AudioRenderPlan {
    plan_for_with_target(wav, seconds, tracks, Some(-14.0))
}

fn plan_for_with_target(
    wav: &Path,
    seconds: f64,
    tracks: usize,
    target_lufs: Option<f64>,
) -> AudioRenderPlan {
    let clips: Vec<AudioClipPlan> = (0..tracks)
        .map(|_| AudioClipPlan {
            path: wav.to_string_lossy().into_owned(),
            timeline_start: 0.0,
            duration: seconds,
            clip_start: 0.0,
            clip_duration: seconds,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            eq: None,
            voice_isolation: None,
        })
        .collect();
    // Track 2 ducks under track 1: exercises the activity tracker and the
    // per-track buffers too.
    let tracks = (0..tracks)
        .map(|i| AudioTrackPlan {
            gain_db: 0.0,
            muted: false,
            solo: false,
            duck_under: if i > 0 { Some(0) } else { None },
            duck_db: -12.0,
            clips: vec![clips[i].clone()],
        })
        .collect();
    AudioRenderPlan {
        sample_rate: 48_000,
        channels: 2,
        total: seconds,
        target_lufs,
        true_peak_db: -1.5,
        force_limit: false,
        tracks,
    }
}

/// `tracks` flat (no ducking, no loudness target) clips of `seconds` from
/// source time `source_start`: the plan the legacy bit-exactness comparison
/// uses, where a region's samples must not depend on the rest of the plan.
fn raw_plan(path: &Path, seconds: f64, source_start: f64, tracks: usize) -> AudioRenderPlan {
    let track: Vec<AudioClipPlan> = (0..tracks)
        .map(|_| AudioClipPlan {
            path: path.to_string_lossy().into_owned(),
            timeline_start: 0.0,
            duration: seconds,
            clip_start: 0.0,
            clip_duration: seconds,
            source_start,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            eq: None,
            voice_isolation: None,
        })
        .collect();
    let tracks: Vec<AudioTrackPlan> = (0..tracks)
        .map(|i| AudioTrackPlan {
            gain_db: 0.0,
            muted: false,
            solo: false,
            duck_under: None,
            duck_db: -12.0,
            clips: vec![track[i].clone()],
        })
        .collect();
    AudioRenderPlan {
        sample_rate: 48_000,
        channels: 2,
        total: seconds,
        target_lufs: None,
        true_peak_db: -1.5,
        force_limit: false,
        tracks,
    }
}

/// `clips` overlapping clips of `seconds` on one track (the LRU-budget
/// shape): every clip reads the same source from its first frame.
fn overlapping_plan(path: &Path, clips: usize, seconds: f64) -> AudioRenderPlan {
    let clips: Vec<AudioClipPlan> = (0..clips)
        .map(|_| AudioClipPlan {
            path: path.to_string_lossy().into_owned(),
            timeline_start: 0.0,
            duration: seconds,
            clip_start: 0.0,
            clip_duration: seconds,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            eq: None,
            voice_isolation: None,
        })
        .collect();
    AudioRenderPlan {
        sample_rate: 48_000,
        channels: 2,
        total: seconds,
        target_lufs: None,
        true_peak_db: -1.5,
        force_limit: false,
        tracks: vec![AudioTrackPlan {
            gain_db: 0.0,
            muted: false,
            solo: false,
            duck_under: None,
            duck_db: -12.0,
            clips,
        }],
    }
}

struct Measurement {
    peak_mib: f64,
    millis: u128,
    allocs: usize,
}

fn measure(label: &str, plan: &AudioRenderPlan, dir: &Path) -> Measurement {
    let out = dir.join(format!("{label}.wav"));
    let cancel = AtomicBool::new(false);
    // Let anything transient settle, then reset the peak to the live size.
    PEAK.store(LIVE.load(Ordering::SeqCst), Ordering::SeqCst);
    ALLOCS.store(0, Ordering::SeqCst);
    MAX_SINGLE.store(0, Ordering::SeqCst);
    let started = Instant::now();
    let report = render_audio_wav(plan, &cancel, &out, Some(dir), &mut |_| {})
        .expect("streaming render succeeds");
    let millis = started.elapsed().as_millis();
    let peak = PEAK.load(Ordering::SeqCst);
    let base = 0usize; // PEAK was reset to LIVE above, so this is the delta.
    let _ = base;
    let allocs = ALLOCS.load(Ordering::SeqCst);
    let max_single = MAX_SINGLE.load(Ordering::SeqCst);
    println!(
        "MEM_MAX_SINGLE {label}: {:.1} MiB",
        max_single as f64 / 1024.0 / 1024.0
    );
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    println!(
        "MEM_JSON {{\"case\":\"{label}\",\"seconds\":{},\"tracks\":{},\"peak_mib\":{:.1},\"millis\":{millis},\"allocs\":{allocs},\"output_mib\":{:.2},\"frames\":{},\"normalized\":{},\"after_lufs\":{:?},\"peak_dbtp\":{:?}}}",
        plan.total,
        plan.tracks.len(),
        peak as f64 / 1024.0 / 1024.0,
        size as f64 / 1024.0 / 1024.0,
        report.frames,
        report.normalized,
        report
            .after
            .as_ref()
            .map(|a| (a.lufs * 100.0).round() / 100.0),
        report
            .after
            .as_ref()
            .map(|a| (a.true_peak_db * 100.0).round() / 100.0),
    );
    Measurement {
        peak_mib: peak as f64 / 1024.0 / 1024.0,
        millis,
        allocs,
    }
}

/// Generates a `seconds`-long 44.1 kHz stereo AAC file (ffmpeg CLI, test
/// data only) for the compressed-source memory measurements.
fn gen_aac(dir: &Path, seconds: f64) -> Option<PathBuf> {
    let ffmpeg = editroom_export::locate_ffmpeg()?;
    let path = dir.join(format!("tone-aac-{seconds:.0}s.m4a"));
    if path.is_file() {
        return Some(path);
    }
    // Encode to a private name, then rename into place: the final name only
    // ever holds a complete fixture (two test processes sharing one target
    // directory cannot truncate each other's cached file).
    let temp = dir.join(format!(
        "tone-aac-{seconds:.0}s.{}-{}.m4a",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let status = std::process::Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "anoisesrc=r=44100:c=pink:a=0.15:s=5",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=330:sample_rate=44100",
            "-filter_complex",
            "[0:a][1:a]amix=inputs=2:normalize=0,pan=stereo|c0=c0|c1=0.8*c0",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-ar",
            "44100",
            "-t",
            &seconds.to_string(),
        ])
        .arg(&temp)
        .status();
    if status.is_ok_and(|status| status.success()) && temp.is_file() {
        let _ = std::fs::rename(&temp, &path);
    }
    let _ = std::fs::remove_file(&temp);
    if path.is_file() { Some(path) } else { None }
}

/// Cached long AAC fixtures shared between runs (external target dir):
/// generating 30 min / 1 h takes ~25 s / ~65 s, so the evidence tests keep
/// them after a run instead of re-encoding every time.
fn long_fixtures_dir() -> PathBuf {
    let dir = common::scratch().join("long-aac-fixtures");
    std::fs::create_dir_all(&dir).expect("fixture dir");
    dir
}

fn scratch() -> PathBuf {
    let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let dir = PathBuf::from(base)
        .join("editroom-export-tests")
        .join(format!("streaming-memory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn scratch_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

#[test]
fn audio_export_peak_memory_is_bounded_and_does_not_grow_with_duration() {
    let _guard = scratch_lock().lock().expect("lock");
    let dir = scratch();
    // 30 s x 2 tracks: the mix (11 MiB) stays in memory.
    let short = dir.join("tone-30s.wav");
    write_tone_wav(&short, 30.0);
    let m30 = measure("audio-30s-2tracks", &plan_for(&short, 30.0, 2), &dir);
    // 120 s x 2 tracks: the mix (44 MiB) spills to the scratch file (the
    // interim store caps at 32 MiB). (The Wave 3 evidence for this same
    // shape: 300 s x 2 tracks needed +666.2 MiB RSS with the whole-buffer
    // render, docs/evidence/p2/wave3-mcp-export/REPORT.md; the 1 h runs are
    // in docs/evidence/p2/wave4-export/raw.log.)
    let long = dir.join("tone-120s.wav");
    write_tone_wav(&long, 120.0);
    let plan = plan_for(&long, 120.0, 2);
    let mix_bytes = 120.0 * 48_000.0 * 2.0 * 4.0;
    let m120 = measure("audio-120s-2tracks", &plan, &dir);
    // 120 s x 1 track for the track-count dimension.
    let m120_1 = measure("audio-120s-1track", &plan_for(&long, 120.0, 1), &dir);

    println!(
        "MEM_SUMMARY {{\"peak_30s_2t_mib\":{:.1},\"peak_120s_2t_mib\":{:.1},\"peak_120s_1t_mib\":{:.1},\"growth_2t_mib\":{:.1},\"mix_120s_2t_mib\":{:.1},\"millis_120s_2t\":{}}}",
        m30.peak_mib,
        m120.peak_mib,
        m120_1.peak_mib,
        m120.peak_mib - m30.peak_mib,
        mix_bytes / 1024.0 / 1024.0,
        m120.millis
    );

    // The Wave 3 whole-buffer render held +666.2 MiB RSS for 300 s x 2
    // tracks (2.22 MiB/s, linear in duration). The streaming render holds
    // the 32 MiB interim store plus the window cache and chunk buffers:
    // bounded, and flat once the store has reached its cap.
    assert!(m120.allocs > 0 && m30.allocs > 0);
    assert!(
        m120.peak_mib < 128.0,
        "120 s x 2 tracks peaked at {:.1} MiB (bound 128 MiB)",
        m120.peak_mib
    );
    // 32 MiB interim store cap + two 10 s window caches (~8 MiB each) +
    // chunk buffers: under 64 MiB whatever the mix size.
    assert!(
        m120.peak_mib < 64.0,
        "the render held {:.1} MiB for a {:.1} MiB mix (bound 64 MiB)",
        m120.peak_mib,
        mix_bytes / 1024.0 / 1024.0
    );
    assert!(
        m120.peak_mib - m30.peak_mib < 48.0,
        "peak grew {:.1} MiB from 30 s ({:.1}) to 120 s ({:.1})",
        m120.peak_mib - m30.peak_mib,
        m30.peak_mib,
        m120.peak_mib
    );
    assert!(
        m120_1.peak_mib < 128.0,
        "120 s x 1 track peaked at {:.1} MiB",
        m120_1.peak_mib
    );

    // Issue 21: compressed sources (AAC 44.1 kHz, two tracks, a loudness
    // target so the mix spills and is replayed) are streamed forward through
    // the clip reader instead of being decoded whole. The same 32 MiB store
    // plus the readers' bounded windows must keep the peak flat.
    if let Some(aac) = gen_aac(&dir, 120.0) {
        let m_aac = measure("audio-120s-aac-2tracks", &plan_for(&aac, 120.0, 2), &dir);
        assert!(
            m_aac.peak_mib < 64.0,
            "120 s x 2 compressed tracks peaked at {:.1} MiB (bound 64 MiB)",
            m_aac.peak_mib
        );
    } else {
        eprintln!("skipping the compressed-source memory measurement: no ffmpeg");
    }

    // Issue 21 review P2-2: overlapping compressed clips whose windows stay
    // alive between chunks are counted in the 48 MiB sequential-window
    // budget (LRU eviction) instead of growing with the clip count, and a
    // clip's window and reader are released when it finishes.
    if let Some(aac2) = gen_aac(&dir, 2.0) {
        // 400 overlapping 2 s clips: 400 x 0.38 MiB of windows would be
        // ~150 MiB uncached; with the 48 MiB budget the live peak stays
        // near the cap (measured 65.2 MiB including the per-reader state).
        let m_open = measure(
            "audio-2s-aac-400clips-open",
            &overlapping_plan(&aac2, 400, 2.0),
            &dir,
        );
        assert!(
            m_open.peak_mib < 80.0,
            "400 overlapping compressed clips peaked at {:.1} MiB (bound 80 MiB; ~150 MiB of \
             windows would be held without the cache budget)",
            m_open.peak_mib
        );
        // 400 overlapping 1 s clips finish inside one mixer chunk: each
        // clip's window and reader are released as it finishes, so the peak
        // stays far below the cache budget.
        let m_done = measure(
            "audio-1s-aac-400clips-finished",
            &overlapping_plan(&aac2, 400, 1.0),
            &dir,
        );
        assert!(
            m_done.peak_mib < 40.0,
            "400 finished compressed clips peaked at {:.1} MiB (bound 40 MiB: finished clips \
             release their window and reader)",
            m_done.peak_mib
        );
    } else {
        eprintln!("skipping the sequential-window cache measurement: no ffmpeg");
    }

    // A voice-isolated clip (60 s, three streaming passes over the clip)
    // must also stay bounded: the clip is never held whole.
    let voice_wav = dir.join("tone-voice-60s.wav");
    write_tone_wav(&voice_wav, 60.0);
    let mut voice_plan = plan_for(&voice_wav, 60.0, 1);
    voice_plan.tracks[0].clips[0].voice_isolation = Some(80.0);
    let m_voice = measure("audio-60s-voice-1track", &voice_plan, &dir);
    assert!(
        m_voice.peak_mib < 64.0,
        "60 s voice-isolated clip peaked at {:.1} MiB (bound 64 MiB)",
        m_voice.peak_mib
    );

    // The scratch file is removed on drop and nothing else is left behind.
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".editroom-mix-"))
        })
        .collect();
    assert!(leftovers.is_empty(), "scratch files left: {leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// (byte offset of the samples, byte length) of the `data` chunk in a
/// float WAV written by `render_audio_wav`.
fn float_wav_data(path: &Path) -> (u64, u64) {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).expect("open wav");
    let mut header = [0u8; 12];
    file.read_exact(&mut header).expect("wav header");
    assert_eq!(&header[0..4], b"RIFF");
    assert_eq!(&header[8..12], b"WAVE");
    let mut pos = 12u64;
    loop {
        file.seek(SeekFrom::Start(pos)).expect("seek chunk");
        let mut chunk = [0u8; 8];
        file.read_exact(&mut chunk).expect("chunk header");
        let size = u64::from(u32::from_le_bytes(chunk[4..8].try_into().unwrap()));
        if &chunk[0..4] == b"data" {
            return (pos + 8, size);
        }
        pos += 8 + size + (size & 1);
    }
}

/// Reads `frames` stereo frames starting at `start_frame` from a float WAV.
fn read_wav_frames(path: &Path, start_frame: usize, frames: usize) -> Vec<f32> {
    use std::io::{Read, Seek, SeekFrom};
    let (offset, len) = float_wav_data(path);
    assert!(
        (start_frame + frames) * 2 * 4 <= len as usize,
        "wav read [{start_frame}, {}) past the data chunk ({len} bytes)",
        start_frame + frames
    );
    let mut file = std::fs::File::open(path).expect("open wav");
    file.seek(SeekFrom::Start(offset + (start_frame * 2 * 4) as u64))
        .expect("seek data");
    let mut bytes = vec![0u8; frames * 2 * 4];
    file.read_exact(&mut bytes).expect("read frames");
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect()
}

/// Peak absolute sample of one second of the WAV at `at_secs` (a quick
/// check that the written file has content where it should).
fn wav_second_peak(path: &Path, at_secs: f64) -> f32 {
    let start = (at_secs * 48_000.0).round() as usize;
    read_wav_frames(path, start, 48_000)
        .into_iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
}

/// Asserts two sample slices are identical down to the f32 bit pattern.
fn assert_samples_bit_equal(label: &str, actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len(), "{label}: length");
    if let Some(index) = actual
        .iter()
        .zip(expected)
        .position(|(a, b)| a.to_bits() != b.to_bits())
    {
        panic!(
            "{label}: sample {index} differs ({:?} vs {:?})",
            actual[index], expected[index]
        );
    }
}

/// Checks the written WAV of a long render: every expected frame is there,
/// and the start, middle and end seconds are not silent.
fn assert_long_output(label: &str, path: &Path, frames: usize, seconds: f64) {
    let (_, len) = float_wav_data(path);
    assert_eq!(
        len as usize,
        frames * 2 * 4,
        "{label}: the data chunk holds every stereo f32 frame"
    );
    for at in [0.5, seconds / 2.0, seconds - 2.0] {
        let peak = wav_second_peak(path, at);
        println!("MEM_WAV_PEAK {label} at {at:.1}s: {peak:.4}");
        assert!(peak > 1e-3, "{label}: the output is silent at {at:.1}s");
    }
}

/// Evidence run for issue 21 (not part of the default suite: it writes a
/// 10 min x 2 track mix, ~2.3 GB of interim scratch and WAV on the external
/// disk, and takes tens of seconds). Run alone to see the live-bytes bound
/// and, under `/usr/bin/time -l`, the process RSS:
///
///   cargo test -p editroom-export --test streaming_audio_memory -- --ignored \
///     --exact ten_minute_compressed_two_track_export_stays_bounded --nocapture
#[test]
#[ignore]
fn ten_minute_compressed_two_track_export_stays_bounded() {
    let _guard = scratch_lock().lock().expect("lock");
    let dir = scratch();
    let Some(aac) = gen_aac(&dir, 600.0) else {
        eprintln!("skipping: no ffmpeg to generate the 10 min compressed fixture");
        return;
    };
    let m = measure("audio-600s-aac-2tracks", &plan_for(&aac, 600.0, 2), &dir);
    assert!(
        m.peak_mib < 64.0,
        "10 min x 2 compressed tracks peaked at {:.1} MiB (bound 64 MiB)",
        m.peak_mib
    );
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".editroom-mix-"))
        })
        .collect();
    assert!(leftovers.is_empty(), "scratch files left: {leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 41 — 30 min compressed-source evidence run (not in the default
/// suite: it encodes a 30 min AAC fixture and writes ~660 MiB of float WAV
/// plus a spill file to the external target directory; run alone under
/// `/usr/bin/time -l` for the process RSS):
///
///   cargo test -p editroom-export --test streaming_audio_memory -- --ignored \
///     --exact thirty_minute_compressed_two_track_export_stays_bounded --nocapture
#[test]
#[ignore]
fn thirty_minute_compressed_two_track_export_stays_bounded() {
    let _guard = scratch_lock().lock().expect("lock");
    let dir = scratch();
    let Some(aac) = gen_aac(&long_fixtures_dir(), 1800.0) else {
        eprintln!("skipping: no ffmpeg to generate the 30 min compressed fixture");
        return;
    };
    let label = "audio-1800s-aac-2tracks";
    let m = measure(label, &plan_for(&aac, 1800.0, 2), &dir);
    assert!(
        m.peak_mib < 64.0,
        "30 min x 2 compressed tracks peaked at {:.1} MiB (bound 64 MiB)",
        m.peak_mib
    );
    assert_long_output(
        label,
        &dir.join(format!("{label}.wav")),
        1800 * 48_000,
        1800.0,
    );
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".editroom-mix-"))
        })
        .collect();
    assert!(leftovers.is_empty(), "scratch files left: {leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 41 — 1 h compressed-source evidence run (not in the default suite:
/// it encodes a 1 h AAC fixture and writes ~1.3 GiB of float WAV plus a
/// spill file to the external target directory; run alone under
/// `/usr/bin/time -l` for the process RSS):
///
///   cargo test -p editroom-export --test streaming_audio_memory -- --ignored \
///     --exact one_hour_compressed_two_track_export_stays_bounded --nocapture
#[test]
#[ignore]
fn one_hour_compressed_two_track_export_stays_bounded() {
    let _guard = scratch_lock().lock().expect("lock");
    let dir = scratch();
    let Some(aac) = gen_aac(&long_fixtures_dir(), 3600.0) else {
        eprintln!("skipping: no ffmpeg to generate the 1 h compressed fixture");
        return;
    };
    let label = "audio-3600s-aac-2tracks";
    let m = measure(label, &plan_for(&aac, 3600.0, 2), &dir);
    assert!(
        m.peak_mib < 64.0,
        "1 h x 2 compressed tracks peaked at {:.1} MiB (bound 64 MiB)",
        m.peak_mib
    );
    assert_long_output(
        label,
        &dir.join(format!("{label}.wav")),
        3600 * 48_000,
        3600.0,
    );
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".editroom-mix-"))
        })
        .collect();
    assert!(leftovers.is_empty(), "scratch files left: {leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 41 — bit-for-bit consistency of long compressed exports against
/// the legacy whole-buffer render. The 30 min plan is compared in full; the
/// 1 h plan in sampled fashion (its first 120 s against the legacy render
/// of a 120 s plan, and a 120 s source slice at 3480 s streaming vs
/// legacy). Not in the default suite: the full 30 min legacy render holds
/// the decoded clips and track buffers in memory (~3.5 GiB) and the run
/// writes ~2 GiB of float WAV to the external target directory.
///
///   cargo test -p editroom-export --test streaming_audio_memory -- --ignored \
///     --exact long_compressed_export_matches_the_legacy_whole_buffer_render --nocapture
#[test]
#[ignore]
fn long_compressed_export_matches_the_legacy_whole_buffer_render() {
    let _guard = scratch_lock().lock().expect("lock");
    let dir = scratch();
    let cancel = AtomicBool::new(false);

    // 30 min: whole plan, raw mix (no loudness target and no ducking, so
    // every sample is a pure function of the clips), streaming vs legacy.
    if let Some(aac) = gen_aac(&long_fixtures_dir(), 1800.0) {
        let plan = raw_plan(&aac, 1800.0, 0.0, 2);
        let out = dir.join("raw-1800.wav");
        let report = render_audio_wav(&plan, &cancel, &out, Some(&dir), &mut |_| {})
            .expect("streaming 30 min render");
        assert_eq!(report.frames, 1800 * 48_000);
        let (legacy, legacy_report) =
            common::legacy_render_audio(&plan, &cancel).expect("legacy 30 min render");
        assert_eq!(legacy_report.frames, report.frames);
        assert_eq!(legacy.len(), report.frames * 2);
        let mut checked = 0usize;
        let step = 10 * 48_000;
        while checked < report.frames {
            let frames = (report.frames - checked).min(step);
            let streamed = read_wav_frames(&out, checked, frames);
            assert_samples_bit_equal(
                &format!("30 min raw frames [{}, {})", checked, checked + frames),
                &streamed,
                &legacy[checked * 2..(checked + frames) * 2],
            );
            checked += frames;
        }
        println!(
            "MEM_CONSISTENCY {{\"case\":\"30min\",\"scope\":\"full\",\"frames\":{},\"bit_exact\":true}}",
            report.frames
        );
        drop(legacy);
        let _ = std::fs::remove_file(&out);
    } else {
        eprintln!("skipping the 30 min legacy comparison: no ffmpeg");
    }

    // 1 h: the whole plan is too large for the legacy whole-buffer render
    // (decoded clips + track buffers ~7 GiB), so sample it: the first
    // 120 s of the 1 h stream vs the legacy render of a 120 s plan (both
    // decode the source from 0), and a 120 s slice starting at 3480 s
    // streamed vs legacy (both seek to the slice start).
    if let Some(aac) = gen_aac(&long_fixtures_dir(), 3600.0) {
        let plan = raw_plan(&aac, 3600.0, 0.0, 2);
        let out = dir.join("raw-3600.wav");
        let report = render_audio_wav(&plan, &cancel, &out, Some(&dir), &mut |_| {})
            .expect("streaming 1 h render");
        assert_eq!(report.frames, 3600 * 48_000);
        let (_, len) = float_wav_data(&out);
        assert_eq!(len as usize, report.frames * 2 * 4, "1 h data chunk");

        // The legacy reference plan is 125 s long and its first 120 s are
        // compared: a plan that ends exactly at 120 s trims/pads its last
        // few frames (the 44.1 kHz -> 48 kHz resample of a standalone span
        // comes out ~17 frames short of `want_frames` and is zero-padded),
        // while the long decode is mid-stream there. Comparing the first
        // 120 s of a 125 s plan puts the span boundary after the window.
        let prefix_seconds = 120.0;
        let legacy_seconds = 125.0;
        let legacy_prefix_plan = raw_plan(&aac, legacy_seconds, 0.0, 2);
        let (legacy_prefix, _) = common::legacy_render_audio(&legacy_prefix_plan, &cancel)
            .expect("legacy 125 s prefix reference");
        assert!(legacy_prefix.len() >= 120 * 48_000 * 2);
        let streamed_prefix = read_wav_frames(&out, 0, 120 * 48_000);
        assert_samples_bit_equal(
            "1 h prefix 0..120 s",
            &streamed_prefix,
            &legacy_prefix[..120 * 48_000 * 2],
        );
        println!(
            "MEM_CONSISTENCY {{\"case\":\"60min\",\"scope\":\"prefix\",\"seconds\":120,\"range\":[0,120],\"legacy_plan_seconds\":125,\"bit_exact\":true}}"
        );
        // Informational: how far an exact 120 s plan's render agrees with
        // the 1 h output's first 120 s (expected: all but the last ~17
        // frames, where the short span is zero-padded).
        let short_plan = raw_plan(&aac, prefix_seconds, 0.0, 2);
        let (legacy_short, _) =
            common::legacy_render_audio(&short_plan, &cancel).expect("legacy 120 s plan");
        let short_differing = streamed_prefix
            .iter()
            .zip(&legacy_short)
            .filter(|(a, b)| a.to_bits() != b.to_bits())
            .count();
        println!(
            "MEM_CONSISTENCY_SHORT_PLAN {{\"differing_samples\":{short_differing},\"total_samples\":{}}}",
            legacy_short.len()
        );
        drop(legacy_prefix);
        drop(legacy_short);

        let tail_start = 3480.0;
        let tail_plan = raw_plan(&aac, prefix_seconds, tail_start, 2);
        let tail_out = dir.join("raw-tail.wav");
        let tail_report = render_audio_wav(&tail_plan, &cancel, &tail_out, Some(&dir), &mut |_| {})
            .expect("streaming 120 s tail slice");
        let (legacy_tail, _) =
            common::legacy_render_audio(&tail_plan, &cancel).expect("legacy 120 s tail slice");
        let streamed_tail = read_wav_frames(&tail_out, 0, tail_report.frames);
        assert_samples_bit_equal("1 h 3480..3600 s slice", &streamed_tail, &legacy_tail);
        println!(
            "MEM_CONSISTENCY {{\"case\":\"60min\",\"scope\":\"slice\",\"seconds\":120,\"range\":[3480,3600],\"bit_exact\":true}}"
        );

        // Does the long continuously-decoded output's tail match the
        // seek-decoded slice? Informational: an AAC seek may restart the
        // decoder's overlap state, which would make the bits differ.
        let long_tail = read_wav_frames(&out, (tail_start * 48_000.0) as usize, tail_report.frames);
        let differing = long_tail
            .iter()
            .zip(&legacy_tail)
            .filter(|(a, b)| a.to_bits() != b.to_bits())
            .count();
        println!(
            "MEM_CONSISTENCY_TAIL {{\"long_vs_seek_differing_samples\":{differing},\"total_samples\":{}}}",
            legacy_tail.len()
        );
        let legacy_tail_peak = legacy_tail
            .iter()
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
        assert!(legacy_tail_peak > 1e-3, "the 3480..3600 s slice is silent");
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::remove_file(&tail_out);
    } else {
        eprintln!("skipping the 1 h legacy comparison: no ffmpeg");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 41 — the LRU eviction / restart measurement for sequential
/// (compressed / voice-isolated) streams. Both plans evict: each sequential
/// stream's counted window is a 48,001-frame cache (`Vec` capacity doubles
/// once a stream holds two chunks' worth, ~768 KiB), so even the 120-clip
/// plan (120 x ~768 KiB ≈ 92 MiB) is over the 48 MiB budget; the 140-clip
/// plan is further over it. Before the eviction kept the mixer's 1–2 frame
/// overlap, every evicted stream restarted from its first frame on the next
/// chunk (re-decoding up to `position` seconds per stream — O(duration²));
/// the per-clip cost of the 140-clip (over-budget) plan is compared with
/// the 120-clip (near-budget) plan. Not in the default suite: it renders
/// ~5200 clip-seconds.
///
///   cargo test -p editroom-export --test streaming_audio_memory -- --ignored \
///     --exact sequential_window_eviction_restart_cost_is_measured --nocapture
#[test]
#[ignore]
fn sequential_window_eviction_restart_cost_is_measured() {
    let _guard = scratch_lock().lock().expect("lock");
    let dir = scratch();
    let Some(aac) = gen_aac(&dir, 20.0) else {
        eprintln!("skipping: no ffmpeg to generate the 20 s compressed fixture");
        return;
    };
    let base = measure(
        "audio-20s-aac-120clips-near-budget",
        &overlapping_plan(&aac, 120, 20.0),
        &dir,
    );
    let evicted = measure(
        "audio-20s-aac-140clips-over-budget",
        &overlapping_plan(&aac, 140, 20.0),
        &dir,
    );
    let per_clip_base_us = base.millis * 1000 / 120;
    let per_clip_evicted_us = evicted.millis * 1000 / 140;
    println!(
        "MEM_EVICT_JSON {{\"seconds\":20,\"clips_near_budget\":120,\"clips_over_budget\":140,\"millis_near_budget\":{},\"millis_over_budget\":{},\"per_clip_near_budget_us\":{per_clip_base_us},\"per_clip_over_budget_us\":{per_clip_evicted_us},\"ratio_over_budget_vs_near_budget\":{:.2},\"peak_near_budget_mib\":{:.1},\"peak_over_budget_mib\":{:.1}}}",
        base.millis,
        evicted.millis,
        per_clip_evicted_us as f64 / per_clip_base_us.max(1) as f64,
        base.peak_mib,
        evicted.peak_mib,
    );
    assert!(
        evicted.peak_mib < 80.0,
        "140 overlapping 20 s compressed clips peaked at {:.1} MiB (bound 80 MiB)",
        evicted.peak_mib
    );
    let _ = std::fs::remove_dir_all(&dir);
}
