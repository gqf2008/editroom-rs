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
        target_lufs: Some(-14.0),
        true_peak_db: -1.5,
        force_limit: false,
        tracks,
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
        .arg(&path)
        .status();
    if status.is_ok_and(|status| status.success()) && path.is_file() {
        Some(path)
    } else {
        let _ = std::fs::remove_file(&path);
        None
    }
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
