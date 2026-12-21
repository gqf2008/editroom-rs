//! Long-project stress measurement: builds a project with hundreds of clips
//! and times what the editor core does with it — `timeline_snapshot`,
//! `TimelineGeometry::for_timeline`, `hit_test`, `snap_targets`, and the
//! editing operations (`split`, `trim`, `delete`, `add_marker`, `undo`,
//! `redo`, `move_clips`). Prints machine-readable `STRESS ...` lines on
//! stdout; the wrapper `scripts/analysis-stress.sh` runs it under
//! `/usr/bin/time -l` for peak memory and writes `stress.log`.
//!
//! No media is decoded: the project's one asset path does not exist, so the
//! background thumbnail job fails immediately and does not perturb the
//! numbers. Timings are wall-clock around one call (or one loop iteration),
//! in microseconds; the profile is whatever the binary was built with (the
//! script builds `--release`, and the log records the profile).

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use editroom_editor::interaction::{TimelineGeometry, edit_points, hit_test, snap_targets};
use editroom_editor::{Edge, Editor};
use editroom_project::{AssetId, MediaAsset, MediaKind, Project};

struct Options {
    clips: usize,
    rounds: usize,
    hits: usize,
}

fn parse_options() -> Options {
    let mut options = Options {
        clips: 400,
        rounds: 30,
        hits: 20_000,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let value = args.get(index + 1).map(String::as_str).unwrap_or("");
        match arg {
            "--clips" => options.clips = value.parse().unwrap_or(options.clips),
            "--rounds" => options.rounds = value.parse::<usize>().unwrap_or(options.rounds).max(1),
            "--hits" => options.hits = value.parse().unwrap_or(options.hits),
            other => eprintln!("stress: ignoring unknown argument {other}"),
        }
        index += 2;
    }
    options
}

fn stress_project(clips: usize) -> Project {
    let mut project = Project::new(1920, 1080, 30.0);
    let asset_id = AssetId::new_v4();
    project.assets.push(MediaAsset {
        id: asset_id,
        path: "/nonexistent/editroom-stress-clip.mp4".to_owned(),
        relative_path: None,
        playable_path: None,
        name: "stress clip".to_owned(),
        kind: MediaKind::Video,
        duration: 4.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        bookmark: None,
        other: BTreeMap::new(),
    });
    let video_track = project.video_tracks[0].id;
    let audio_track = project.audio_tracks[0].id;
    let pairs = clips.div_ceil(2);
    for _ in 0..pairs {
        project
            .append_asset(asset_id, video_track, audio_track)
            .expect("append asset");
    }
    project
}

fn settle_jobs(editor: &mut Editor) {
    let started = Instant::now();
    while editor.pending_jobs() > 0 && started.elapsed().as_millis() < 2_000 {
        editor.poll_jobs();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    editor.poll_jobs();
}

fn open_editor(room: &std::path::Path) -> Editor {
    let mut editor = Editor::open(room).expect("open stress project");
    settle_jobs(&mut editor);
    editor
}

struct Stats {
    mean: f64,
    min: f64,
    max: f64,
}

fn stats(samples: &[f64]) -> Stats {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mean = sorted.iter().sum::<f64>() / sorted.len().max(1) as f64;
    Stats {
        mean,
        min: sorted.first().copied().unwrap_or(0.0),
        max: sorted.last().copied().unwrap_or(0.0),
    }
}

fn micros(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000_000.0
}

fn main() {
    let options = parse_options();
    let scratch_base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("editroom-analysis-tests")
        .join("stress");
    // `Editor::open` requires an absolute path: a relative CARGO_TARGET_DIR
    // must not reach it unresolved.
    let scratch_base = std::path::absolute(&scratch_base).expect("absolute stress scratch");
    std::fs::create_dir_all(&scratch_base).expect("stress scratch");
    let room = scratch_base.join(format!(
        "stress-{}-{}.room",
        std::process::id(),
        options.clips
    ));

    let started = Instant::now();
    let project = stress_project(options.clips);
    let build_us = micros(started);
    let clips = project.clips.len();
    project.save(&room).expect("save stress project");
    let json_bytes = std::fs::metadata(&room).map(|meta| meta.len()).unwrap_or(0);
    let open_started = Instant::now();
    let editor = open_editor(&room);
    let open_us = micros(open_started);
    println!(
        "STRESS build clips={clips} requested={} json_bytes={json_bytes} build_ms={:.2} open_ms={:.2}",
        options.clips,
        build_us / 1000.0,
        open_us / 1000.0
    );

    // Snapshot + geometry + hit testing on one snapshot.
    let mut snapshot_samples = Vec::with_capacity(options.rounds);
    for _ in 0..options.rounds {
        let started = Instant::now();
        let snapshot = editor.timeline_snapshot();
        snapshot_samples.push(micros(started));
        black_box(snapshot);
    }
    let snapshot = editor.timeline_snapshot();
    let mut geometry_samples = Vec::with_capacity(options.rounds);
    for _ in 0..options.rounds {
        let started = Instant::now();
        let geometry = TimelineGeometry::for_timeline(&snapshot, 60.0, 44.0);
        geometry_samples.push(micros(started));
        black_box(geometry);
    }
    let geometry = TimelineGeometry::for_timeline(&snapshot, 60.0, 44.0);
    let s = stats(&snapshot_samples);
    println!(
        "STRESS timeline_snapshot clips={clips} rounds={} mean_us={:.2} min_us={:.2} max_us={:.2}",
        options.rounds, s.mean, s.min, s.max
    );
    let s = stats(&geometry_samples);
    println!(
        "STRESS geometry_for_timeline clips={clips} rows={} rounds={} mean_us={:.2} min_us={:.2} max_us={:.2}",
        geometry.rows.len(),
        options.rounds,
        s.mean,
        s.min,
        s.max
    );

    // hit_test at pseudo-random points across the timeline.
    let duration = snapshot.duration.max(1.0);
    let width_px = duration * geometry.pixels_per_second;
    let height_px = geometry.content_height + 40.0;
    let playhead = duration * 0.5;
    let started = Instant::now();
    for index in 0..options.hits {
        let x = (index as f64 * 37.913) % width_px;
        let y = 20.0 + (index as f64 * 17.31) % height_px;
        black_box(hit_test(&geometry, &snapshot, (x, y), playhead));
    }
    let hit_total = micros(started);
    println!(
        "STRESS hit_test clips={clips} hits={} total_ms={:.2} mean_us={:.3} per_second={:.0}",
        options.hits,
        hit_total / 1000.0,
        hit_total / options.hits.max(1) as f64,
        options.hits as f64 / (hit_total / 1_000_000.0).max(1e-9)
    );

    // snap_targets / edit_points: the per-move and per-draw helpers.
    let helper_rounds = options.rounds * 20;
    let started = Instant::now();
    for _ in 0..helper_rounds {
        black_box(snap_targets(&snapshot, &[]));
    }
    let snap_total = micros(started);
    let started = Instant::now();
    for _ in 0..helper_rounds {
        black_box(edit_points(&snapshot));
    }
    let points_total = micros(started);
    println!(
        "STRESS snap_targets clips={clips} rounds={helper_rounds} mean_us={:.2}",
        snap_total / helper_rounds as f64
    );
    println!(
        "STRESS edit_points clips={clips} rounds={helper_rounds} mean_us={:.2}",
        points_total / helper_rounds as f64
    );

    // Editing operations: each round opens a fresh editor (open excluded from
    // the timed call) so every operation sees the same 400-clip project.
    if snapshot.clips.is_empty() {
        println!("STRESS edit skipped clips=0 reason=no_clips");
        let _ = std::fs::remove_file(&room);
        println!("STRESS done");
        return;
    }
    let first_clip = snapshot.clips[0].id;
    let first_start = snapshot.clips[0].start;
    let first_end = snapshot.clips[0].end();
    let last_clip = snapshot
        .clips
        .iter()
        .rev()
        .find(|clip| clip.track != snapshot.clips[0].track)
        .map(|clip| clip.id)
        .unwrap_or(first_clip);
    let mut split_samples = Vec::new();
    let mut trim_samples = Vec::new();
    let mut delete_samples = Vec::new();
    let mut marker_samples = Vec::new();
    let mut undo_samples = Vec::new();
    let mut redo_samples = Vec::new();
    let mut split_errors = 0_usize;
    let mut trim_errors = 0_usize;
    let mut delete_errors = 0_usize;
    let mut marker_errors = 0_usize;
    let mut undo_false = 0_usize;
    let mut redo_false = 0_usize;
    for _ in 0..options.rounds.clamp(1, 10) {
        let mut editor = open_editor(&room);
        let at = first_start + 1.0;
        let started = Instant::now();
        let split = editor.split(first_clip, at);
        split_samples.push(micros(started));
        if split.is_err() {
            split_errors += 1;
        }
        drop(editor);

        let mut editor = open_editor(&room);
        let started = Instant::now();
        let trim = editor.trim(first_clip, Edge::Tail, first_end - 0.5);
        trim_samples.push(micros(started));
        if trim.is_err() {
            trim_errors += 1;
        }
        drop(editor);

        let mut editor = open_editor(&room);
        let started = Instant::now();
        let delete = editor.delete(&[last_clip], false);
        delete_samples.push(micros(started));
        if delete.is_err() {
            delete_errors += 1;
        }
        drop(editor);

        let mut editor = open_editor(&room);
        let started = Instant::now();
        let marker = editor.add_marker(1.0, "stress");
        marker_samples.push(micros(started));
        if marker.is_err() {
            marker_errors += 1;
        }
        drop(editor);

        let mut editor = open_editor(&room);
        let split = editor.split(first_clip, at);
        if split.is_ok() {
            let started = Instant::now();
            let undone = editor.undo();
            undo_samples.push(micros(started));
            if !undone {
                undo_false += 1;
            }
            let started = Instant::now();
            let redone = editor.redo();
            redo_samples.push(micros(started));
            if !redone {
                redo_false += 1;
            }
        }
        drop(editor);
    }
    for (name, samples, errors) in [
        ("split", &split_samples, split_errors),
        ("trim_tail", &trim_samples, trim_errors),
        ("delete", &delete_samples, delete_errors),
        ("add_marker", &marker_samples, marker_errors),
        ("undo", &undo_samples, undo_false),
        ("redo", &redo_samples, redo_false),
    ] {
        let s = stats(samples);
        println!(
            "STRESS edit op={name} clips={clips} rounds={} mean_us={:.2} min_us={:.2} max_us={:.2} failures={errors}",
            samples.len(),
            s.mean,
            s.min,
            s.max
        );
    }

    // move_clips is currently a stub in editroom-editor (returns Unimplemented);
    // report what it does instead of hiding it.
    let mut editor = open_editor(&room);
    let started = Instant::now();
    let moved = editor.move_clips(&[last_clip], 1.0);
    let move_us = micros(started);
    match &moved {
        Ok(()) => println!(
            "STRESS edit op=move_clips clips={clips} rounds=1 mean_us={move_us:.2} failures=0 supported=true"
        ),
        Err(error) => {
            let message = error.to_string().replace(char::is_whitespace, "_");
            println!(
                "STRESS edit op=move_clips clips={clips} rounds=1 mean_us={move_us:.2} failures=1 supported=false error={message}"
            );
        }
    }
    drop(editor);
    let _ = std::fs::remove_file(&room);
    println!("STRESS done");
}
