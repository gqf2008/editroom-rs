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
