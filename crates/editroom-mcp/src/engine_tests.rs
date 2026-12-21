//! Engine tests that need no external ffmpeg binary: a small PCM WAV is
//! written by hand and driven through the tool handlers (import, add,
//! trim, split, markers, in/out, undo/redo, save, open, error paths).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value, json};

use super::*;
use crate::protocol::ToolError;

static NEXT: AtomicU64 = AtomicU64::new(1);

fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("editroom-mcp-target"));
    let dir = base.join("editroom-mcp-tests").join(format!(
        "engine-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// A 0.5 s, 8 kHz mono 16-bit PCM WAV with a 440 Hz tone.
fn write_wav(path: &Path) {
    let sample_rate: u32 = 8000;
    let samples: u32 = 4000;
    let data_len = samples * 2;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for index in 0..samples {
        let phase = index as f32 / sample_rate as f32 * 440.0 * std::f32::consts::TAU;
        let sample = (phase.sin() * 8000.0) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(path, bytes).expect("write wav");
}

fn new_engine(auto_save: Option<PathBuf>) -> Engine {
    Engine::new(InitialProject::New, auto_save).expect("engine")
}

fn call(engine: &mut Engine, name: &str, args: Value) -> Result<Value, ToolError> {
    let map = match args {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    engine.call_tool(name, map)
}

fn ok(engine: &mut Engine, name: &str, args: Value) -> Value {
    call(engine, name, args).unwrap_or_else(|error| panic!("{name} failed: {}", error.message))
}

fn err(engine: &mut Engine, name: &str, args: Value) -> String {
    match call(engine, name, args) {
        Ok(value) => panic!("{name} should have failed, got {value}"),
        Err(error) => error.message,
    }
}

fn ids_of(clips: &Value) -> Vec<String> {
    clips
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|clip| clip["id"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn wav_flow_edit_markers_history_save_open() {
    let dir = scratch("wav-flow");
    let wav = dir.join("tone.wav");
    write_wav(&wav);
    let auto = dir.join("auto.room");
    let mut engine = new_engine(Some(auto.clone()));

    // import_media
    let imported = ok(
        &mut engine,
        "import_media",
        json!({"paths": [wav.display().to_string()]}),
    );
    assert_eq!(imported["imported"].as_array().map(Vec::len), Some(1));
    let asset = &imported["imported"][0];
    assert_eq!(asset["new"], json!(true));
    assert_eq!(asset["kind"], json!("audio"));
    assert_eq!(asset["name"], json!("tone"));
    assert!((asset["duration"].as_f64().unwrap() - 0.5).abs() < 0.05);
    assert_eq!(imported["undo_label"], json!("Import"));
    assert_eq!(imported["changed"], json!(true));
    let asset_id = asset["id"].as_str().unwrap().to_owned();

    // Importing the same file again adds nothing and records no undo step.
    let again = ok(
        &mut engine,
        "import_media",
        json!({"paths": [wav.display().to_string()]}),
    );
    assert_eq!(again["imported"][0]["new"], json!(false));
    assert_eq!(again["changed"], json!(false));
    assert_eq!(again["undo_steps"], json!(0));

    // add_clip on A1
    let added = ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": asset_id, "track": "A1"}),
    );
    assert_eq!(added["added"].as_array().map(Vec::len), Some(1));
    assert_eq!(added["added"][0]["kind"], json!("audio"));
    assert_eq!(added["added"][0]["start"], json!(0.0));
    assert_eq!(added["added"][0]["duration"], json!(0.5));
    assert_eq!(added["undo_label"], json!("Add to Timeline"));
    assert_eq!(added["autosaved_to"], json!(auto.display().to_string()));
    assert!(auto.is_file(), "auto-save wrote the project");
    let clip_id = added["added"][0]["id"].as_str().unwrap().to_owned();

    // add_clip now places anywhere and honours source_start; a too-long
    // duration is an error, a wrong track kind is an error.
    let placed = ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": asset_id, "track": "A1", "start": 5.0, "duration": 0.25}),
    );
    assert_eq!(placed["added"][0]["start"], json!(5.0));
    assert_eq!(placed["undo_steps"], json!(1));
    ok(
        &mut engine,
        "delete_clip",
        json!({"clip_id": placed["added"][0]["id"]}),
    );
    let sourced = ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": asset_id, "track": "A1", "start": 5.0, "source_start": 0.1, "duration": 0.25}),
    );
    assert_eq!(sourced["added"][0]["source_start"], json!(0.1));
    ok(
        &mut engine,
        "delete_clip",
        json!({"clip_id": sourced["added"][0]["id"]}),
    );
    let message = err(
        &mut engine,
        "add_clip",
        json!({"asset_id": asset_id, "track": "A1", "duration": 9.0}),
    );
    assert!(message.contains("longer than"), "{message}");
    let message = err(
        &mut engine,
        "add_clip",
        json!({"asset_id": asset_id, "track": "V1"}),
    );
    assert!(message.contains("audio only"), "{message}");
    // A clipping duration is one placement step now (no separate tail trim).
    let limited = ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": asset_id, "track": "A1", "start": 0.5, "duration": 0.25}),
    );
    assert_eq!(limited["added"][0]["start"], json!(0.5));
    assert_eq!(limited["added"][0]["duration"], json!(0.25));
    assert_eq!(limited["trimmed"], json!(true));
    assert_eq!(limited["undo_steps"], json!(1));
    assert_eq!(limited["undo_labels"], json!(["Add to Timeline"]));
    let second_id = limited["added"][0]["id"].as_str().unwrap().to_owned();
    // Remove the second clip again (one delete step).
    let deleted = ok(&mut engine, "delete_clip", json!({"clip_id": second_id}));
    assert_eq!(deleted["count"], json!(1));
    assert_eq!(deleted["deleted_ids"], json!([second_id]));

    // trim_clip: tail to 0.3
    let trimmed = ok(
        &mut engine,
        "trim_clip",
        json!({"clip_id": clip_id, "end": 0.3}),
    );
    assert_eq!(trimmed["changed"], json!(true));
    assert_eq!(trimmed["undo_label"], json!("Trim"));
    assert_eq!(trimmed["clip"]["duration"], json!(0.3));

    // trim_clip edge/to (head) to 0.1 (frame 3 at 30 fps)
    let trimmed = ok(
        &mut engine,
        "trim_clip",
        json!({"clip_id": clip_id, "edge": "head", "to": 0.1}),
    );
    assert_eq!(trimmed["clip"]["start"], json!(0.1));
    assert_eq!(trimmed["clip"]["duration"], json!(0.2));

    // trim_clip error paths
    let message = err(
        &mut engine,
        "trim_clip",
        json!({"clip_id": clip_id, "start": 0.1, "edge": "head", "to": 0.1}),
    );
    assert!(message.contains("not both"), "{message}");
    let message = err(&mut engine, "trim_clip", json!({"clip_id": clip_id}));
    assert!(message.contains("give start and/or end"), "{message}");
    let message = err(
        &mut engine,
        "trim_clip",
        json!({"clip_id": clip_id, "end": 0.1}),
    );
    assert!(
        message.contains("shorter") || message.contains("overlap"),
        "{message}"
    );
    // The failed trim left the clip as it was.
    let current = ok(&mut engine, "get_clip", json!({"clip_id": clip_id}));
    assert_eq!(current["duration"], json!(0.2));

    // split_clip at 0.2 (frame 6) and split_at_playhead at frame 5
    let split = ok(
        &mut engine,
        "split_clip",
        json!({"clip_id": clip_id, "at": 0.2}),
    );
    let right = split["right"].as_array().expect("right pieces");
    assert_eq!(right.len(), 1);
    assert_eq!(right[0]["start"], json!(0.2));
    assert_eq!(right[0]["duration"], json!(0.1));
    let message = err(
        &mut engine,
        "split_clip",
        json!({"clip_id": clip_id, "at": 9.0}),
    );
    assert!(message.contains("isn't inside the clip"), "{message}");

    ok(&mut engine, "set_playhead", json!({"time": 5.0 / 30.0}));
    let split_at = ok(&mut engine, "split_at_playhead", json!({}));
    assert_eq!(split_at["at"], json!(0.167));
    assert_eq!(split_at["right"].as_array().map(Vec::len), Some(1));
    assert_eq!(split_at["changed"], json!(true));
    let listed = ok(&mut engine, "list_clips", json!({}));
    assert_eq!(listed["count"], json!(3));
    // Undo the playhead split.
    let undone = ok(&mut engine, "undo", json!({}));
    assert_eq!(undone["undone"], json!(true));
    assert_eq!(undone["undo_label"], json!("Split at Playhead"));
    assert_eq!(undone["summary"]["clip_count"], json!(2));
    let redone = ok(&mut engine, "redo", json!({}));
    assert_eq!(redone["redone"], json!(true));
    assert_eq!(redone["undo_label"], json!("Split at Playhead"));
    assert_eq!(redone["summary"]["clip_count"], json!(3));
    let history = ok(&mut engine, "history", json!({"action": "undo"}));
    assert_eq!(history["summary"]["clip_count"], json!(2));
    let history = ok(&mut engine, "history", json!({"action": "redo"}));
    assert_eq!(history["summary"]["clip_count"], json!(3));

    // split_at_playhead with nothing under the playhead changes nothing.
    ok(&mut engine, "set_playhead", json!({"time": 4.0}));
    let nothing = ok(&mut engine, "split_at_playhead", json!({}));
    assert_eq!(nothing["changed"], json!(false));
    assert_eq!(nothing["right"].as_array().map(Vec::len), Some(0));

    // gain: clamped to -60..12
    let gain = ok(
        &mut engine,
        "set_clip_gain",
        json!({"clip_id": clip_id, "gain_db": 99}),
    );
    assert_eq!(gain["gain_db"], json!(12.0));
    assert_eq!(gain["clamped"], json!(true));
    let gain = ok(
        &mut engine,
        "set_clip_gain",
        json!({"clip_id": clip_id, "gain_db": -9}),
    );
    assert_eq!(gain["clip"]["gain_db"], json!(-9.0));
    // set_audio: gain, fades and fade curves in one undo step.
    let audio = ok(
        &mut engine,
        "set_audio",
        json!({"clip_id": clip_id, "gain_db": -3}),
    );
    assert_eq!(audio["clip"]["gain_db"], json!(-3.0));
    let audio = ok(
        &mut engine,
        "set_audio",
        json!({"clip_id": clip_id, "fade_in": 0.02, "fade_out": 0.03,
               "fade_in_curve": "easeIn", "fade_out_curve": "smooth"}),
    );
    assert_eq!(audio["fade_in"], json!(0.02));
    assert_eq!(audio["fade_out"], json!(0.03));
    assert_eq!(audio["fade_in_curve"], json!("easeIn"));
    assert_eq!(audio["fade_out_curve"], json!("smooth"));
    assert_eq!(audio["undo_steps"], json!(1));
    assert_eq!(audio["clip"]["fade_in"], json!(0.02));
    let message = err(
        &mut engine,
        "set_audio",
        json!({"clip_id": clip_id, "fade_in_curve": "wiggly"}),
    );
    assert!(message.contains("fade curve is"), "{message}");
    let message = err(
        &mut engine,
        "set_audio",
        json!({"clip_id": clip_id, "fade_out": -1}),
    );
    assert!(message.contains("must be 0 or more"), "{message}");
    let message = err(&mut engine, "set_audio", json!({"clip_id": clip_id}));
    assert!(message.contains("Give gain_db"), "{message}");

    // tracks
    let muted = ok(
        &mut engine,
        "set_track_mute",
        json!({"track": "A1", "muted": true}),
    );
    assert_eq!(muted["track"]["muted"], json!(true));
    let message = err(
        &mut engine,
        "set_track_solo",
        json!({"track": "V1", "solo": true}),
    );
    assert!(
        message.to_lowercase().contains("audio tracks only"),
        "{message}"
    );
    let message = err(
        &mut engine,
        "set_track",
        json!({"track": "A1", "hidden": true}),
    );
    assert!(
        message.contains("hidden applies to video tracks only"),
        "{message}"
    );
    let track = ok(
        &mut engine,
        "set_track",
        json!({"track": "A1", "label": "Voice", "gain_db": -4.5}),
    );
    assert_eq!(track["track"]["label"], json!("Voice"));
    assert_eq!(track["track"]["gain_db"], json!(-4.5));
    assert_eq!(track["undo_steps"], json!(1));
    let track = ok(
        &mut engine,
        "set_track",
        json!({"track": "A1", "muted": false, "locked": true}),
    );
    assert_eq!(track["track"]["muted"], json!(false));
    assert_eq!(track["track"]["locked"], json!(true));
    assert_eq!(
        track["undo_labels"],
        json!(["Track"]),
        "all of a set_track call is one undo step, like the original"
    );
    ok(
        &mut engine,
        "set_track",
        json!({"track": "A1", "locked": false, "label": ""}),
    );
    let cleared = ok(&mut engine, "list_commands", json!({}));
    assert!(cleared["count"].as_u64().unwrap_or(0) > 0);
    let message = err(&mut engine, "set_track", json!({"track": "A1"}));
    assert!(message.contains("Give label"), "{message}");
    let clamped = ok(
        &mut engine,
        "set_track",
        json!({"track": "A1", "gain_db": 99}),
    );
    assert_eq!(clamped["track"]["gain_db"], json!(12.0));
    let message = err(
        &mut engine,
        "set_track_mute",
        json!({"track": "V9", "muted": true}),
    );
    assert!(message.contains("There's no track"), "{message}");
    // Resolve a track by its id too.
    let project = ok(&mut engine, "get_project", json!({}));
    let a1_id = project["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|track| track["name"] == json!("A1"))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let track = ok(
        &mut engine,
        "set_track_solo",
        json!({"track": a1_id, "solo": true}),
    );
    assert_eq!(track["track"]["solo"], json!(true));

    // markers
    let marker = ok(
        &mut engine,
        "add_marker",
        json!({"time": 0.1, "name": "beat"}),
    );
    assert_eq!(marker["undo_label"], json!("Add Marker"));
    assert_eq!(marker["marker"]["time"], json!(0.1));
    let marker_id = marker["marker"]["id"].as_str().unwrap().to_owned();
    let duplicate = err(
        &mut engine,
        "add_marker",
        json!({"time": 0.1, "name": "again"}),
    );
    assert!(duplicate.contains("already sits"), "{duplicate}");
    let red = ok(
        &mut engine,
        "add_marker",
        json!({"time": 0.2, "color": "red"}),
    );
    assert_eq!(red["marker"]["color"], json!("red"));
    ok(&mut engine, "undo", json!({}));
    let bad_color = err(
        &mut engine,
        "add_marker",
        json!({"time": 0.2, "color": "pink"}),
    );
    assert!(bad_color.contains("color is"), "{bad_color}");
    ok(
        &mut engine,
        "set_marker",
        json!({"time": 0.2, "name": "second"}),
    );
    assert_eq!(ok(&mut engine, "get_markers", json!({}))["count"], json!(2));
    let changed_marker = ok(
        &mut engine,
        "set_marker",
        json!({"marker_id": marker_id, "name": "changed", "color": "green", "time": 0.4}),
    );
    assert_eq!(changed_marker["name"], json!("changed"));
    assert_eq!(changed_marker["color"], json!("green"));
    assert_eq!(changed_marker["marker"]["time"], json!(0.4));
    assert_eq!(changed_marker["changed"], json!(true));
    let message = err(
        &mut engine,
        "set_marker",
        json!({"marker_id": "00000000-0000-4000-8000-000000000000", "name": "x"}),
    );
    assert!(message.contains("No marker"), "{message}");
    let message = err(
        &mut engine,
        "delete_marker",
        json!({"marker_id": "00000000-0000-4000-8000-000000000000"}),
    );
    assert!(message.contains("No marker with id"), "{message}");
    let deleted = ok(
        &mut engine,
        "delete_marker",
        json!({"marker_id": marker_id}),
    );
    assert_eq!(deleted["markers"].as_array().map(Vec::len), Some(1));
    let deleted = ok(&mut engine, "delete_markers", json!({"all": true}));
    assert_eq!(deleted["deleted"], json!(1));
    let message = err(&mut engine, "delete_markers", json!({}));
    assert!(message.contains("Give marker_ids"), "{message}");
    ok(
        &mut engine,
        "add_marker",
        json!({"time": 0.3, "name": "kept"}),
    );

    // in/out
    let point = ok(&mut engine, "set_in_point", json!({"time": 0.1}));
    assert_eq!(point["in"], json!(0.1));
    let point = ok(&mut engine, "set_out_point", json!({"time": 0.2}));
    assert_eq!(point["range"], json!({"in": 0.1, "out": 0.2}));
    let range = ok(&mut engine, "set_in_out", json!({"in": 0.1, "out": 0.2}));
    assert_eq!(range["range"], json!({"in": 0.1, "out": 0.2}));
    let message = err(&mut engine, "set_in_out", json!({"in": 0.2, "out": 0.1}));
    assert!(message.contains("out has to be after in"), "{message}");
    let range = ok(&mut engine, "set_out_point", json!({"clear": true}));
    assert_eq!(range["out"], Value::Null);
    let range = ok(&mut engine, "set_in_point", json!({"time": null}));
    assert_eq!(range["in"], Value::Null);
    ok(&mut engine, "set_in_out", json!({"in": 0.1, "out": 0.2}));
    let cleared = ok(&mut engine, "clear_in_out", json!({}));
    assert_eq!(cleared["in"], Value::Null);
    assert_eq!(cleared["changed"], json!(true));
    let cleared_again = ok(&mut engine, "clear_in_out", json!({}));
    assert_eq!(cleared_again["changed"], json!(false));

    // locating and reading tools
    let found = ok(&mut engine, "find_clip", json!({"name": "ton"}));
    assert_eq!(found["count"], json!(3));
    let at_time = ok(&mut engine, "clip_at_time", json!({"time": 0.12}));
    assert_eq!(at_time["count"], json!(1));
    let gap = ok(
        &mut engine,
        "find_empty_space",
        json!({"duration": 1.0, "track": "A1", "after": 0.3}),
    );
    assert_eq!(gap["found"], json!(true));
    assert_eq!(gap["start"], json!(0.3));
    let gap = ok(
        &mut engine,
        "find_empty_space",
        json!({"duration": 5.0, "track": "A1", "after": 0.3, "before": 1.0}),
    );
    assert_eq!(gap["found"], json!(false));
    let clip = ok(&mut engine, "get_clip", json!({"index": 0}));
    assert_eq!(clip["name"], json!("tone"));
    let message = err(&mut engine, "get_clip", json!({}));
    assert!(message.contains("give clip_id or index"), "{message}");
    let message = err(&mut engine, "get_clip", json!({"index": 99}));
    assert!(message.contains("out of range"), "{message}");
    let message = err(&mut engine, "get_clip", json!({"clip_id": "nope"}));
    assert!(message.contains("invalid clip id"), "{message}");
    let message = err(
        &mut engine,
        "get_clip",
        json!({"clip_id": "00000000-0000-4000-8000-000000000000"}),
    );
    assert!(message.contains("No clip with id"), "{message}");
    let timeline = ok(&mut engine, "get_timeline", json!({}));
    assert_eq!(timeline["clips"].as_array().map(Vec::len), Some(3));
    let media = ok(&mut engine, "list_media", json!({}));
    assert_eq!(media["count"], json!(1));
    let search = ok(&mut engine, "search_media", json!({"query": "ton"}));
    assert_eq!(search["count"], json!(1));
    let search = ok(&mut engine, "search_media", json!({"shows": "beach"}));
    assert_eq!(search["count"], json!(0));
    assert!(search["note"].as_str().unwrap().contains("semantic"));
    let search = ok(&mut engine, "search_media", json!({"said": "hello"}));
    assert!(search["note"].as_str().unwrap().contains("transcripts"));
    let message = err(&mut engine, "search_media", json!({}));
    assert!(message.contains("Give query"), "{message}");
    let message = err(&mut engine, "find_clip", json!({}));
    assert!(message.contains("Give name and/or time"), "{message}");
    let message = err(&mut engine, "find_empty_space", json!({"duration": 0}));
    assert!(message.contains("positive"), "{message}");
    let message = err(&mut engine, "clip_at_time", json!({"time": -1}));
    assert!(message.contains("0 or more"), "{message}");
    let message = err(&mut engine, "list_clips", json!({"track": "V9"}));
    assert!(message.contains("There's no track"), "{message}");
    let commands = ok(&mut engine, "list_commands", json!({}));
    assert!(commands["count"].as_u64().unwrap_or(0) > 20);
    let playhead = ok(&mut engine, "get_playhead", json!({}));
    assert_eq!(playhead["playhead"], json!(4.0));
    let playback = ok(&mut engine, "playback", json!({"action": "play"}));
    assert_eq!(playback["playing"], json!(true));
    let playback = ok(&mut engine, "playback", json!({"action": "pause"}));
    assert_eq!(playback["playing"], json!(false));
    let playback = ok(
        &mut engine,
        "playback",
        json!({"action": "seek", "time": 0.5}),
    );
    assert_eq!(playback["playhead"], json!(0.5));
    let message = err(&mut engine, "playback", json!({"action": "jump"}));
    assert!(
        message.contains("action is play, pause or seek"),
        "{message}"
    );
    // Negative seek clamps to 0 (like the original playback seek).
    let clamped = ok(&mut engine, "set_playhead", json!({"time": -1.0}));
    assert_eq!(clamped["playhead"], json!(0.0));
    assert_eq!(clamped["clamped"], json!(true));
    assert_eq!(clamped["requested"], json!(-1.0));
    let playback = ok(
        &mut engine,
        "playback",
        json!({"action": "seek", "time": -3.0}),
    );
    assert_eq!(playback["playhead"], json!(0.0));
    assert_eq!(playback["clamped"], json!(true));

    // Moving clips is available now that the editor core implements it.
    let moved = ok(
        &mut engine,
        "move_clip",
        json!({"clip_id": clip_id, "start": 1.0}),
    );
    assert_eq!(moved["changed"], json!(true));
    let moved = ok(
        &mut engine,
        "move_clips",
        json!({"moves": [{"clip_id": clip_id, "start": 1.0}]}),
    );
    assert!(moved["changed"].is_boolean());

    // P2 parity tools validated and applied (each undone before the next).
    let dup = ok(&mut engine, "duplicate", json!({"clip_id": clip_id}));
    assert_eq!(dup["undo_steps"], json!(1));
    assert_eq!(dup["copies"].as_array().map(Vec::len), Some(1));
    ok(&mut engine, "undo", json!({}));
    let dup = ok(&mut engine, "duplicate_clip", json!({"clip_id": clip_id}));
    assert_eq!(dup["copies"].as_array().map(Vec::len), Some(1));
    ok(&mut engine, "undo", json!({}));
    let detached = ok(&mut engine, "detach_audio", json!({"clip_id": clip_id}));
    assert!(detached["changed"].is_boolean());
    let _ = call(&mut engine, "undo", json!({}));
    let message = err(&mut engine, "freeze_frame", json!({"clip_id": clip_id}));
    assert!(message.contains("video clips"), "{message}");
    let text = ok(&mut engine, "add_text", json!({"text": "hi"}));
    assert_eq!(text["clip"]["kind"], json!("text"));
    assert_eq!(text["changed"], json!(true));
    ok(&mut engine, "undo", json!({}));
    let title = ok(
        &mut engine,
        "add_title",
        json!({"text": "hi", "duration": 1.0}),
    );
    assert_eq!(title["clip"]["kind"], json!("text"));
    ok(&mut engine, "undo", json!({}));
    let message = err(&mut engine, "add_text", json!({"text": "  "}));
    assert!(message.contains("needs some text"), "{message}");
    let fast = ok(
        &mut engine,
        "set_speed",
        json!({"clip_id": clip_id, "speed": 2.0}),
    );
    assert_eq!(fast["changed"], json!(true));
    ok(&mut engine, "undo", json!({}));
    let message = err(
        &mut engine,
        "set_speed",
        json!({"clip_id": clip_id, "speed": 0.0}),
    );
    assert!(message.contains("between 0.05 and 100"), "{message}");
    let message = err(
        &mut engine,
        "set_transition",
        json!({"clip_id": clip_id, "kind": "nope"}),
    );
    assert!(message.contains("dissolve"), "{message}");
    // A transition on a lone audio clip either succeeds or is refused by the
    // editor for a document reason — never as `unsupported`.
    if let Err(error) = call(
        &mut engine,
        "add_transition",
        json!({"clip_id": clip_id, "kind": "dissolve"}),
    ) {
        assert!(!error.message.contains("unsupported"), "{}", error.message);
    } else {
        ok(&mut engine, "undo", json!({}));
    }
    let grade = ok(&mut engine, "get_grade", json!({"clip_id": clip_id}));
    assert_eq!(grade["graded"], json!(false));
    let message = err(
        &mut engine,
        "set_grade",
        json!({"clip_ids": [clip_id], "exposure": 0.5}),
    );
    assert!(message.contains("is sound; it has no color"), "{message}");
    let message = err(&mut engine, "set_grade", json!({"clip_ids": [clip_id]}));
    assert!(message.contains("Nothing to change"), "{message}");
    let message = err(&mut engine, "set_grade", json!({}));
    assert!(message.contains("give clip_ids or clip_id"), "{message}");
    // Unknown arguments are refused instead of silently ignored.
    let message = err(
        &mut engine,
        "set_grade",
        json!({"clip_id": clip_id, "exposure": 0.5, "bogus": 1}),
    );
    assert!(message.contains("unknown argument `bogus`"), "{message}");
    let message = err(&mut engine, "get_project", json!({"unexpected": true}));
    assert!(
        message.contains("unknown argument `unexpected`"),
        "{message}"
    );
    // set_speed_ramp takes the original's clip_id/speed/from/to/around/ease.
    let info = ok(&mut engine, "get_clip", json!({"clip_id": clip_id}));
    let source_start = info["source_start"].as_f64().unwrap_or(0.0);
    let duration = info["duration"].as_f64().unwrap_or(0.1);
    let ramp = ok(
        &mut engine,
        "set_speed_ramp",
        json!({
            "clip_id": clip_id,
            "speed": 0.75,
            "around": 1.0,
            "from": source_start + duration * 0.5,
            "to": source_start + duration * 0.75,
            "ease": 0.04
        }),
    );
    assert_eq!(ramp["changed"], json!(true));
    ok(&mut engine, "undo", json!({}));
    let message = err(
        &mut engine,
        "set_speed_ramp",
        json!({"clip_id": clip_id, "speed": 0.75}),
    );
    assert!(message.contains("Give from and/or to"), "{message}");
    let removed = ok(
        &mut engine,
        "set_speed_ramp",
        json!({"clip_id": clip_id, "remove": true}),
    );
    assert!(removed.get("changed").is_some());
    ok(&mut engine, "undo", json!({}));
    let effects = ok(
        &mut engine,
        "set_effects",
        json!({"clip_id": clip_id, "equalizer": {"preset": "background_music", "bass": 2.0}}),
    );
    assert_eq!(effects["changed"], json!(true));
    assert_eq!(effects["clips"][0]["kind"], json!("audio"));
    assert_eq!(effects["unsupported_effects"], json!([]));
    ok(&mut engine, "undo", json!({}));
    let message = err(
        &mut engine,
        "set_effects",
        json!({"clip_id": clip_id, "equalizer": {"bogus": 1}}),
    );
    assert!(message.contains("unknown field `bogus`"), "{message}");
    let message = err(
        &mut engine,
        "set_transform",
        json!({"clip_id": clip_id, "scale": 0.8}),
    );
    assert!(
        message.contains("Sound has no picture to move"),
        "{message}"
    );
    let reversed = ok(&mut engine, "reverse_clip", json!({"clip_id": clip_id}));
    assert_eq!(reversed["changed"], json!(true));
    ok(&mut engine, "undo", json!({}));
    let track = ok(
        &mut engine,
        "add_track",
        json!({"kind": "video", "label": "Extra"}),
    );
    assert_eq!(track["track"]["label"], json!("Extra"));
    assert_eq!(
        track["undo_steps"],
        json!(1),
        "label is set in the add step"
    );
    ok(&mut engine, "undo", json!({}));
    let sequence = ok(
        &mut engine,
        "set_sequence",
        json!({"width": 640, "height": 360}),
    );
    assert_eq!(sequence["sequence"]["width"], json!(640));
    ok(&mut engine, "undo", json!({}));
    let message = err(
        &mut engine,
        "set_sequence",
        json!({"width": 0, "height": 360}),
    );
    assert!(message.contains("whole number"), "{message}");

    // history exhaustion and unknown tools
    let message = err(&mut engine, "history", json!({"action": "sideways"}));
    assert!(message.contains("action is undo or redo"), "{message}");
    let message = err(&mut engine, "export", json!({"path": "x.avi"}));
    assert!(message.contains("must end in .mp4"), "{message}");
    let message = err(
        &mut engine,
        "export",
        json!({"path": "x.mp4", "timeout_seconds": 0}),
    );
    assert!(message.contains("between 1 and 600"), "{message}");
    let message = err(&mut engine, "import_media", json!({"paths": []}));
    assert!(message.contains("at least one"), "{message}");
    let message = err(
        &mut engine,
        "import_media",
        json!({"paths": ["/nonexistent/editroom-mcp-test.wav"]}),
    );
    assert!(message.contains("No file at"), "{message}");
    let message = err(&mut engine, "trim_clip", json!({}));
    assert!(
        message.contains("missing required argument `clip_id`"),
        "{message}"
    );
    let message = err(
        &mut engine,
        "trim_clip",
        json!({"clip_id": clip_id, "end": "soon"}),
    );
    assert!(message.contains("must be a number"), "{message}");
    let message = err(&mut engine, "trim_clip", json!({"clip_id": 42}));
    assert!(message.contains("must be a string"), "{message}");
    let unknown = call(&mut engine, "nope", json!({})).expect_err("unknown tool");
    assert!(unknown.message.contains("Unknown tool"));

    // save uses the auto-save path when no path is given
    let saved = ok(&mut engine, "save", json!({}));
    assert_eq!(saved["saved_to"], json!(auto.display().to_string()));
    assert_eq!(saved["dirty"], json!(false));
    let explicit = dir.join("explicit.room");
    let saved = ok(
        &mut engine,
        "save_project",
        json!({"path": explicit.display().to_string()}),
    );
    assert_eq!(saved["saved_to"], json!(explicit.display().to_string()));
    assert_eq!(saved["title"], json!("explicit"));
    assert!(explicit.is_file());
    let folder = dir.join("folder.room");
    fs::create_dir_all(&folder).expect("folder");
    let message = err(
        &mut engine,
        "save",
        json!({"path": folder.display().to_string()}),
    );
    assert!(message.contains("is a directory"), "{message}");
    // A path without the project extension is refused before anything else.
    let message = err(
        &mut engine,
        "save",
        json!({"path": dir.display().to_string()}),
    );
    assert!(
        message.contains("must end in .room or .cutplay"),
        "{message}"
    );

    // open_project: clean project opens without force; a missing file errors
    let opened = ok(
        &mut engine,
        "open_project",
        json!({"path": explicit.display().to_string()}),
    );
    assert_eq!(opened["summary"]["clip_count"], json!(3));
    assert_eq!(opened["summary"]["marker_count"], json!(1));
    let message = err(
        &mut engine,
        "open_project",
        json!({"path": dir.join("missing.room").display().to_string()}),
    );
    assert!(message.contains("cannot open"), "{message}");
}

#[test]
fn add_clip_by_path_imports_first_and_chains_its_undo_labels() {
    let dir = scratch("add-by-path");
    let wav = dir.join("tone.wav");
    write_wav(&wav);
    let mut engine = new_engine(None);
    let added = ok(
        &mut engine,
        "add_clip",
        json!({"path": wav.display().to_string(), "track": "A1", "duration": 0.25}),
    );
    assert_eq!(added["added"].as_array().map(Vec::len), Some(1));
    assert_eq!(added["added"][0]["duration"], json!(0.25));
    assert_eq!(added["imported_asset"]["name"], json!("tone"));
    assert_eq!(
        added["undo_labels"],
        json!(["Import", "Add to Timeline"]),
        "the import and the placed clip are separate steps; the duration is applied on placement"
    );
    assert_eq!(added["undo_steps"], json!(2));
    // The path form also accepts a file that is already in the library.
    let another = ok(
        &mut engine,
        "add_clip",
        json!({"path": wav.display().to_string(), "track": "A1", "start": 0.25}),
    );
    assert_eq!(another["undo_steps"], json!(1));
    assert!(another.get("imported_asset").is_none());
    // A folder is rejected (import_media takes folders).
    let message = err(
        &mut engine,
        "add_clip",
        json!({"path": dir.display().to_string()}),
    );
    assert!(message.contains("is a folder"), "{message}");
}

#[test]
fn dirty_project_needs_force_to_open_another() {
    let dir = scratch("dirty-open");
    let wav = dir.join("tone.wav");
    write_wav(&wav);
    let mut engine = new_engine(None);
    ok(
        &mut engine,
        "import_media",
        json!({"paths": [wav.display().to_string()]}),
    );
    let message = err(&mut engine, "open_project", json!({"path": "new"}));
    assert!(message.contains("unsaved changes"), "{message}");
    let opened = ok(
        &mut engine,
        "open_project",
        json!({"path": "new", "force": true}),
    );
    assert_eq!(opened["opened"], json!("new"));
    assert_eq!(opened["summary"]["clip_count"], json!(0));
    // save without a path on a never-saved project is an error.
    ok(&mut engine, "add_marker", json!({"time": 1.0, "name": "x"}));
    let message = err(&mut engine, "save", json!({}));
    assert!(message.contains("never been saved"), "{message}");
}

#[test]
fn export_of_an_empty_timeline_reports_failure_without_panicking() {
    let dir = scratch("export-empty");
    let mut engine = new_engine(None);
    let out = dir.join("empty.mp4");
    let result = call(
        &mut engine,
        "export",
        json!({"path": out.display().to_string(), "timeout_seconds": 30}),
    );
    let message = match result {
        Ok(value) => panic!("export of an empty timeline should fail, got {value}"),
        Err(error) => error.message,
    };
    assert!(message.to_lowercase().contains("export"), "{message}");
    let status = ok(&mut engine, "export_status", json!({}));
    let exports = status["exports"].as_array().expect("exports");
    assert_eq!(exports.len(), 1);
    assert!(exports[0]["status"].as_str().unwrap().starts_with("failed"));
    assert!(!out.exists(), "no output file is left behind");
}

#[test]
fn shutdown_saves_a_dirty_project_to_the_auto_save_path() {
    let dir = scratch("shutdown-save");
    let auto = dir.join("on-exit.room");
    let mut engine = new_engine(Some(auto.clone()));
    ok(
        &mut engine,
        "add_marker",
        json!({"time": 1.0, "name": "kept"}),
    );
    // Simulate a change that didn't go through auto-save: the marker is
    // already auto-saved, so clear dirty by removing auto-save behaviour in
    // a second engine that only saves on shutdown.
    let mut quiet = new_engine(Some(dir.join("quiet.room")));
    quiet.auto_save = Some(auto.clone());
    quiet.editor.delete(&[], false).expect("no-op delete");
    // Edit directly through the editor so dirty is true but auto-save has
    // not run (the engine's post_process is bypassed).
    quiet.editor.add_marker(2.0, "shutdown").expect("marker");
    assert!(quiet.editor.is_dirty());
    quiet.shutdown();
    assert!(auto.is_file(), "shutdown wrote the auto-save file");
    let text = fs::read_to_string(&auto).expect("read");
    assert!(text.contains("shutdown"), "the marker was saved: {text}");
}

#[test]
fn helper_parsers_and_json_shapes() {
    assert_eq!(sanitize_export_name(" a/b\\c:d\n "), "a-b-c-d");
    assert_eq!(sanitize_export_name(".. "), "Untitled");
    assert_eq!(sanitize_export_name(""), "Untitled");
    let project = editroom_project::Project::new(1920, 1080, 30.0);
    assert_eq!(
        parse_track_ref(&project, "v1").expect("v1"),
        (TrackKind::Video, 0)
    );
    assert_eq!(
        parse_track_ref(&project, "A2").expect("a2"),
        (TrackKind::Audio, 1)
    );
    assert!(parse_track_ref(&project, "V3").is_err());
    let clip_ids = ids_of(&json!([{"id": "a"}, {"id": "b"}]));
    assert_eq!(clip_ids, vec!["a", "b"]);
    assert_eq!(
        payload_duration(&fake_asset(MediaKind::Image, 3.0), 30.0),
        5.0
    );
    assert!((payload_duration(&fake_asset(MediaKind::Video, 2.0), 30.0) - 2.0).abs() < 1e-9);
    assert_eq!(format_track_name(TrackKind::Video, 0), "V1");
    assert_eq!(format_track_name(TrackKind::Audio, 1), "A2");
    assert_eq!(round3(1.23456), 1.235);
    assert!(is_mutating("add_clip"));
    assert!(is_mutating("undo"));
    assert!(!is_mutating("get_project"));
    assert!(!is_mutating("save"));
    assert!(!is_mutating("export"));
    assert!(!is_mutating("open_project"));
}

fn fake_asset(kind: MediaKind, duration: f64) -> MediaAsset {
    MediaAsset {
        id: uuid::Uuid::new_v4(),
        path: "/tmp/fake".to_owned(),
        relative_path: None,
        playable_path: None,
        name: "fake".to_owned(),
        kind,
        duration,
        width: 0,
        height: 0,
        fps: 0.0,
        has_audio: false,
        bookmark: None,
        other: Default::default(),
    }
}

#[test]
fn save_refuses_media_non_project_existing_and_symlink_targets() {
    let dir = scratch("save-guard");
    // A WAV file named `.room` is probed as media by content, so it is a
    // library asset that also has a project-file extension.
    let media_room = dir.join("tone.room");
    write_wav(&media_room);
    let before = fs::read(&media_room).expect("read media");
    let mut engine = new_engine(None);
    let imported = ok(
        &mut engine,
        "import_media",
        json!({"paths": [media_room.display().to_string()]}),
    );
    assert_eq!(imported["imported"].as_array().map(Vec::len), Some(1));
    assert_eq!(imported["imported"][0]["kind"], json!("audio"));

    let message = err(
        &mut engine,
        "save",
        json!({"path": media_room.display().to_string()}),
    );
    assert!(
        message.contains("refusing to save the project over media"),
        "{message}"
    );
    assert_eq!(
        fs::read(&media_room).expect("read media"),
        before,
        "media untouched"
    );

    #[cfg(target_os = "macos")]
    {
        let upper = dir.join("TONE.ROOM");
        let message = err(
            &mut engine,
            "save",
            json!({"path": upper.display().to_string()}),
        );
        assert!(
            message.contains("refusing to save the project over media"),
            "case variant on a case-insensitive volume: {message}"
        );
    }
    #[cfg(unix)]
    {
        let link = dir.join("alias.room");
        std::os::unix::fs::symlink(&media_room, &link).expect("symlink");
        let message = err(
            &mut engine,
            "save",
            json!({"path": link.display().to_string()}),
        );
        assert!(
            message.contains("refusing to save the project over media"),
            "symlink to the media asset: {message}"
        );
    }

    // Non-project extension is refused even for a new file.
    let notes = dir.join("notes.txt");
    fs::write(&notes, b"notes").expect("write notes");
    let message = err(
        &mut engine,
        "save",
        json!({"path": notes.display().to_string()}),
    );
    assert!(
        message.contains("must end in .room or .cutplay"),
        "{message}"
    );
    let bad_new = dir.join("new.txt");
    let message = err(
        &mut engine,
        "save",
        json!({"path": bad_new.display().to_string()}),
    );
    assert!(
        message.contains("must end in .room or .cutplay"),
        "{message}"
    );
    assert!(!bad_new.exists());

    // Another existing file (even another .room) is not overwritten.
    let other = dir.join("other.room");
    fs::write(&other, b"{}").expect("write other");
    let message = err(
        &mut engine,
        "save",
        json!({"path": other.display().to_string()}),
    );
    assert!(
        message.contains("refusing to overwrite existing file"),
        "{message}"
    );

    // The project's own file may be saved again.
    let own = dir.join("film.room");
    let saved = ok(
        &mut engine,
        "save",
        json!({"path": own.display().to_string()}),
    );
    assert_eq!(saved["dirty"], json!(false));
    ok(&mut engine, "add_marker", json!({"time": 1.0, "name": "m"}));
    let saved = ok(
        &mut engine,
        "save",
        json!({"path": own.display().to_string()}),
    );
    assert_eq!(saved["saved_to"], json!(own.display().to_string()));
    assert_eq!(saved["dirty"], json!(false));
}

#[test]
fn auto_save_target_guard_refuses_media_and_bad_extension() {
    let dir = scratch("autosave-guard");
    let bad = dir.join("save.wav");
    let message = match Engine::new(InitialProject::New, Some(bad.clone())) {
        Ok(_) => panic!("a non-project --save path must be refused"),
        Err(message) => message,
    };
    assert!(
        message.contains("must end in .room or .cutplay"),
        "{message}"
    );

    let media_room = dir.join("tone.room");
    write_wav(&media_room);
    let before = fs::read(&media_room).expect("read media");
    let mut engine = new_engine(Some(media_room.clone()));
    let imported = ok(
        &mut engine,
        "import_media",
        json!({"paths": [media_room.display().to_string()]}),
    );
    assert_eq!(imported["imported"].as_array().map(Vec::len), Some(1));
    assert!(
        imported["autosave_error"]
            .as_str()
            .unwrap_or("")
            .contains("refusing to save the project over media"),
        "auto-save refuses to overwrite the media file: {imported}"
    );
    assert_eq!(
        fs::read(&media_room).expect("read media"),
        before,
        "the --save target that is a media file is never overwritten"
    );
    let message = err(&mut engine, "save", json!({}));
    assert!(
        message.contains("refusing to save the project over media"),
        "{message}"
    );
    // A proper project path still saves.
    let fine = dir.join("ok.room");
    let saved = ok(
        &mut engine,
        "save",
        json!({"path": fine.display().to_string()}),
    );
    assert_eq!(saved["dirty"], json!(false));
}

#[test]
fn open_project_clears_the_auto_save_target() {
    let dir = scratch("open-clears-autosave");
    let auto = dir.join("auto.room");
    let mut engine = new_engine(Some(auto.clone()));
    let opened = ok(&mut engine, "open_project", json!({"path": "new"}));
    assert_eq!(opened["auto_save_cleared"], json!(true));
    ok(&mut engine, "add_marker", json!({"time": 1.0, "name": "x"}));
    assert!(
        !auto.exists(),
        "the old --save target is not written after open_project"
    );
    let message = err(&mut engine, "save", json!({}));
    assert!(message.contains("never been saved"), "{message}");

    let room = dir.join("film.room");
    ok(
        &mut engine,
        "save",
        json!({"path": room.display().to_string()}),
    );
    let opened = ok(
        &mut engine,
        "open_project",
        json!({"path": room.display().to_string()}),
    );
    assert_eq!(opened["auto_save_cleared"], json!(false));
    ok(&mut engine, "add_marker", json!({"time": 2.0, "name": "y"}));
    let saved = ok(&mut engine, "save", json!({}));
    assert_eq!(saved["saved_to"], json!(room.display().to_string()));
    assert_eq!(saved["dirty"], json!(false));
}

#[test]
fn add_clip_validates_before_importing_and_rolls_back_on_failure() {
    let dir = scratch("add-prevalidate");
    let wav = dir.join("tone.wav");
    write_wav(&wav);
    let mut engine = new_engine(None);
    ok(
        &mut engine,
        "set_track",
        json!({"track": "A1", "locked": true}),
    );
    let before = ok(&mut engine, "get_project", json!({}));
    let message = err(
        &mut engine,
        "add_clip",
        json!({"path": wav.display().to_string(), "track": "A1"}),
    );
    assert!(message.contains("is locked"), "{message}");
    let after = ok(&mut engine, "get_project", json!({}));
    assert_eq!(
        after["revision"], before["revision"],
        "a rejected add_clip records no undo step"
    );
    assert_eq!(
        ok(&mut engine, "list_media", json!({}))["count"],
        json!(0),
        "a rejected add_clip never imports the media"
    );

    ok(
        &mut engine,
        "set_track",
        json!({"track": "A1", "locked": false}),
    );
    let before = ok(&mut engine, "get_project", json!({}));
    let message = err(
        &mut engine,
        "add_clip",
        json!({"path": wav.display().to_string(), "track": "A1", "duration": 9.0}),
    );
    assert!(message.contains("longer than"), "{message}");
    let after = ok(&mut engine, "get_project", json!({}));
    assert_eq!(after["revision"], before["revision"]);
    assert_eq!(ok(&mut engine, "list_media", json!({}))["count"], json!(0));

    // The valid call still chains import + append + trim.
    let added = ok(
        &mut engine,
        "add_clip",
        json!({"path": wav.display().to_string(), "track": "A1", "duration": 0.25}),
    );
    assert_eq!(added["undo_labels"], json!(["Import", "Add to Timeline"]));
    assert_eq!(ok(&mut engine, "list_media", json!({}))["count"], json!(1));
}

#[test]
fn export_guard_refuses_project_media_and_symlink_targets() {
    let dir = scratch("export-guard");
    let media_mp4 = dir.join("media.mp4");
    write_wav(&media_mp4);
    let mut engine = new_engine(None);
    let imported = ok(
        &mut engine,
        "import_media",
        json!({"paths": [media_mp4.display().to_string()]}),
    );
    assert_eq!(imported["imported"].as_array().map(Vec::len), Some(1));
    let message = err(
        &mut engine,
        "export",
        json!({"path": media_mp4.display().to_string(), "overwrite": true}),
    );
    assert!(
        message.contains("refusing to export over media"),
        "{message}"
    );
    #[cfg(unix)]
    {
        let link = dir.join("alias.mp4");
        std::os::unix::fs::symlink(&media_mp4, &link).expect("symlink");
        let message = err(
            &mut engine,
            "export",
            json!({"path": link.display().to_string(), "overwrite": true}),
        );
        assert!(
            message.contains("refusing to export over media"),
            "symlink to media: {message}"
        );
    }
    // A project document saved under a `.mp4` name is still protected.
    let room = dir.join("film.room");
    ok(
        &mut engine,
        "save",
        json!({"path": room.display().to_string()}),
    );
    let project_mp4 = dir.join("project.mp4");
    fs::copy(&room, &project_mp4).expect("copy project");
    ok(
        &mut engine,
        "open_project",
        json!({"path": project_mp4.display().to_string()}),
    );
    let message = err(
        &mut engine,
        "export",
        json!({"path": project_mp4.display().to_string(), "overwrite": true}),
    );
    assert!(
        message.contains("refusing to export over the project file"),
        "{message}"
    );
}

#[test]
fn clips_sort_by_numeric_track_index_not_track_name_spelling() {
    let mut project = editroom_project::Project::new(1920, 1080, 30.0);
    for _ in 0..10 {
        project.video_tracks.push(Track::new(TrackKind::Video));
    }
    let v2 = project.video_tracks[1].id;
    let v10 = project.video_tracks[9].id;
    let a1 = project.audio_tracks[0].id;
    let make = |track_id, start| Clip {
        id: uuid::Uuid::new_v4(),
        track_id,
        kind: ClipKind::Video,
        asset_id: None,
        start,
        duration: 1.0,
        source_start: 0.0,
        speed: 1.0,
        gain_db: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        link_id: None,
        other: Default::default(),
        ..Clip::default()
    };
    project.clips.push(make(v10, 0.0));
    project.clips.push(make(v2, 5.0));
    project.clips.push(make(a1, 1.0));
    let mut clips: Vec<&Clip> = project.clips.iter().collect();
    clips.sort_by(|left, right| compare_clips(&project, left, right));
    let order: Vec<uuid::Uuid> = clips.iter().map(|clip| clip.track_id).collect();
    assert_eq!(
        order,
        vec![a1, v2, v10],
        "audio first, then V2 before V10 (numeric track index, not spelling)"
    );
}

#[test]
fn default_add_text_never_trims_v1_and_image_durations_are_not_capped_to_five_seconds() {
    let dir = scratch("add-text-default-track");
    let wav = dir.join("tone.wav");
    write_wav(&wav);

    let video: MediaAsset = serde_json::from_value(json!({
        "id": "AAAAAAA0-0000-4000-8000-0000000000A1",
        "path": wav.display().to_string(),
        "name": "long",
        "kind": "video",
        "duration": 10.0,
        "width": 320,
        "height": 180,
        "fps": 30,
        "hasAudio": false,
    }))
    .expect("asset");
    let mut project = Project::new(1920, 1080, 30.0);
    project.assets.push(video.clone());
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    let created = project.append_asset(video.id, v1, a1).expect("V1 clip");
    let v1_clip = created[0];
    let room = dir.join("v1.room");
    project.save(&room).expect("save");
    let mut engine = Engine::new(InitialProject::Open(room), None).expect("open");
    let before = ok(
        &mut engine,
        "get_clip",
        json!({"clip_id": uuid_string(v1_clip)}),
    );
    assert_eq!(before["start"], json!(0.0));
    assert_eq!(before["duration"], json!(10.0));

    // Default parameters (start 0, duration 3): goes above V1, V1 untouched.
    let title = ok(&mut engine, "add_text", json!({"text": "Hi"}));
    assert_ne!(title["track"], json!("V1"), "{title}");
    let after = ok(
        &mut engine,
        "get_clip",
        json!({"clip_id": uuid_string(v1_clip)}),
    );
    assert_eq!(after["start"], json!(0.0));
    assert_eq!(after["duration"], json!(10.0), "V1 clip untouched");
    ok(&mut engine, "undo", json!({}));

    // Explicit track V1: the original's place trims what is already there.
    let explicit = ok(
        &mut engine,
        "add_text",
        json!({"text": "On V1", "track": "V1", "start": 0.0, "duration": 3.0}),
    );
    assert_eq!(explicit["track"], json!("V1"));
    let trimmed = ok(
        &mut engine,
        "get_clip",
        json!({"clip_id": uuid_string(v1_clip)}),
    );
    assert_ne!(
        trimmed["duration"], before["duration"],
        "explicit track trims V1"
    );
    assert_eq!(trimmed["duration"], json!(7.0));
    ok(&mut engine, "undo", json!({}));

    // An image clip takes any duration up to an hour, defaulting to 5 s.
    let image: MediaAsset = serde_json::from_value(json!({
        "id": "AAAAAAA0-0000-4000-8000-0000000000A2",
        "path": dir.join("still.png").display().to_string(),
        "name": "still",
        "kind": "image",
        "duration": 5.0,
        "width": 320,
        "height": 180,
        "fps": 0,
        "hasAudio": false,
    }))
    .expect("image asset");
    let mut project = Project::new(1920, 1080, 30.0);
    project.assets.push(image.clone());
    let room = dir.join("image.room");
    project.save(&room).expect("save image project");
    let mut engine = Engine::new(InitialProject::Open(room), None).expect("open image project");
    let placed = ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": image.id, "duration": 100.0}),
    );
    assert_eq!(placed["added"][0]["duration"], json!(100.0));
    let default_photo = ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": image.id, "start": 100.0}),
    );
    assert_eq!(default_photo["added"][0]["duration"], json!(5.0));
    let message = err(
        &mut engine,
        "add_clip",
        json!({"asset_id": image.id, "start": 200.0, "duration": 4000.0}),
    );
    assert!(message.contains("longer than"), "{message}");
}

/// A tone of `seconds` at 8 kHz mono 16-bit PCM (the download check needs at
/// least one second of playable audio).
fn write_wav_seconds(path: &Path, seconds: f64) {
    let sample_rate: u32 = 8000;
    let samples: u32 = (seconds * f64::from(sample_rate)).round() as u32;
    let data_len = samples * 2;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for index in 0..samples {
        let phase = index as f32 / sample_rate as f32 * 440.0 * std::f32::consts::TAU;
        let sample = (phase.sin() * 8000.0) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(path, bytes).expect("write wav");
}

fn write_png(path: &Path) {
    let mut image = image::RgbaImage::new(32, 32);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgba([(x * 7) as u8, (y * 7) as u8, 128, 255]);
    }
    image.save(path).expect("write png");
}

#[test]
fn wave3_tools_validation_notes_captions_titles_solids_and_auto_edit() {
    let dir = scratch("wave3-tools");
    let wav = dir.join("tone-long.wav");
    write_wav_seconds(&wav, 2.0);
    let pic = dir.join("still.png");
    write_png(&pic);
    let mut engine = new_engine(None);

    // download_media is refused while mcp.allowDownload is off (the default).
    let message = err(
        &mut engine,
        "download_media",
        json!({"url": "https://example.com/a.mp3", "source_page": "x", "licence": "y"}),
    );
    assert!(
        message.contains("mcp.allowDownload"),
        "download gate: {message}"
    );
    let message = err(
        &mut engine,
        "download_media",
        json!({"url": "https://example.com/a.mp3"}),
    );
    assert!(message.contains("mcp.allowDownload"), "{message}");

    // list_looks returns the built-in looks.
    let looks = ok(&mut engine, "list_looks", json!({}));
    assert!(
        looks
            .as_array()
            .is_some_and(|list| list.contains(&json!("Mono")))
    );

    // auto_edit with nothing to cut from reports why (no video/image media).
    let message = err(&mut engine, "auto_edit", json!({}));
    assert!(message.contains("no video or image media"), "{message}");

    // Import the tone and the picture.
    let imported = ok(
        &mut engine,
        "import_media",
        json!({"paths": [wav.display().to_string(), pic.display().to_string()]}),
    );
    let imported_items = imported["imported"].as_array().expect("imported");
    assert_eq!(imported_items.len(), 2);
    let wav_id = imported_items
        .iter()
        .find(|item| item["kind"] == json!("audio"))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let png_id = imported_items
        .iter()
        .find(|item| item["kind"] == json!("image"))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // analyze_media on the short tone and its error paths.
    let analyzed = ok(&mut engine, "analyze_media", json!({"asset_id": wav_id}));
    assert_eq!(analyzed["bpm"], Value::Null);
    assert!(analyzed["note"].as_str().unwrap().contains("six seconds"));
    let message = err(
        &mut engine,
        "analyze_media",
        json!({"asset_id": wav_id, "moment_length": -2}),
    );
    assert!(message.contains("moment_length"), "{message}");
    let message = err(
        &mut engine,
        "analyze_media",
        json!({"asset_id": "00000000-0000-4000-8000-000000000000"}),
    );
    assert!(message.contains("No media with id"), "{message}");
    let message = err(&mut engine, "analyze_media", json!({}));
    assert!(
        message.contains("missing required argument `asset_id`"),
        "{message}"
    );

    // get_transcript degrades cleanly when no whisper CLI/model is configured.
    let transcript = ok(&mut engine, "get_transcript", json!({"asset_id": wav_id}));
    assert_eq!(transcript["asset_id"], json!(wav_id.to_uppercase()));
    let status = transcript["status"].as_str().unwrap_or("");
    assert!(
        ["ready", "unavailable", "failed", "no_speech"].contains(&status),
        "{transcript}"
    );
    let message = err(&mut engine, "get_transcript", json!({"asset_id": "nope"}));
    assert!(message.contains("invalid asset id"), "{message}");

    // look_at_media refuses audio and returns an image block for the photo.
    let message = err(&mut engine, "look_at_media", json!({"asset_id": wav_id}));
    assert!(message.contains("sound only"), "{message}");
    let looked = ok(&mut engine, "look_at_media", json!({"asset_id": png_id}));
    let blocks = looked["__mcp_content"].as_array().expect("content");
    assert_eq!(blocks[0]["type"], json!("image"));
    assert_eq!(blocks[0]["mimeType"], json!("image/jpeg"));
    assert!(blocks[0]["data"].as_str().unwrap().starts_with("/9j/"));
    assert!(blocks[1]["text"].as_str().unwrap().contains("a photo"));
    let message = err(
        &mut engine,
        "look_at_media",
        json!({"asset_id": png_id, "times": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]}),
    );
    assert!(message.contains("at most 12"), "{message}");

    // note_media round-trips through list_media.
    let noted = ok(
        &mut engine,
        "note_media",
        json!({"asset_id": wav_id, "notes": "0-2s a steady tone"}),
    );
    assert_eq!(noted["saved"], json!(true));
    let listed = ok(&mut engine, "list_media", json!({}));
    let tone = listed["media"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == json!(wav_id.to_uppercase()))
        .expect("tone item");
    assert_eq!(tone["notes"], json!("0-2s a steady tone"));
    let message = err(
        &mut engine,
        "note_media",
        json!({"asset_id": wav_id, "notes": "  "}),
    );
    assert!(message.contains("Give notes"), "{message}");

    // get_frame refuses an empty timeline.
    let message = err(&mut engine, "get_frame", json!({}));
    assert!(message.contains("timeline is empty"), "{message}");

    // add_clip the tone on A1; remove_range cuts across a clip boundary.
    let added = ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": wav_id, "track": "A1", "duration": 1.5}),
    );
    let audio_clip = added["added"][0]["id"].as_str().unwrap().to_owned();
    let message = err(
        &mut engine,
        "remove_range",
        json!({"start": 0.8, "end": 0.5}),
    );
    assert!(message.contains("end has to be after start"), "{message}");
    let removed = ok(
        &mut engine,
        "remove_range",
        json!({"start": 0.5, "end": 1.0, "tracks": ["A1"]}),
    );
    assert_eq!(
        removed["removed"],
        json!({"start": 0.5, "end": 1.0, "duration": 0.5})
    );
    assert_eq!(removed["changed"], json!(true));
    let after = ok(&mut engine, "list_clips", json!({"track": "A1"}));
    let total: f64 = after["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|clip| clip["duration"].as_f64().unwrap())
        .sum();
    assert!((total - 1.0).abs() < 0.05, "ripple remove left {total}s");
    let message = err(
        &mut engine,
        "remove_range",
        json!({"start": 0.5, "end": 1.0, "tracks": ["V9"]}),
    );
    assert!(message.contains("There's no track"), "{message}");
    ok(&mut engine, "undo", json!({}));

    // set_captions: style, hidden, notes about missing transcripts, remove.
    let caps = ok(
        &mut engine,
        "set_captions",
        json!({"clip_ids": [audio_clip], "size": 96, "position": 0.8,
               "highlight": false, "color": "#FF0000", "highlight_color": "#00FF00",
               "outline": false, "outline_color": "#111111",
               "shadow": true, "shadow_color": "#222222", "shadow_opacity": 0.5,
               "shadow_blur": 10, "shadow_distance": 4, "shadow_angle": 90,
               "align": "left", "x": 0.1, "reveal": true, "hidden": true,
               "font": "Helvetica", "bold": false, "tracking": 5}),
    );
    let captions = &caps["captions"];
    assert_eq!(captions["size"], json!(96.0));
    assert_eq!(captions["position"], json!(0.8));
    assert_eq!(captions["highlight"], json!(false));
    assert_eq!(captions["color"], json!("#FF0000"));
    assert_eq!(captions["highlight_color"], json!("#00FF00"));
    assert_eq!(captions["outline"], json!(false));
    assert_eq!(captions["outline_color"], json!("#111111"));
    assert_eq!(captions["shadow"]["color"], json!("#222222"));
    assert_eq!(captions["shadow"]["angle"], json!(90.0));
    assert_eq!(captions["align"], json!("left"));
    assert_eq!(captions["x"], json!(0.1));
    assert_eq!(captions["reveal"], json!(true));
    assert_eq!(captions["hidden"], json!(true));
    assert_eq!(captions["font"], json!("Helvetica"));
    assert_eq!(captions["bold"], json!(false));
    assert_eq!(captions["tracking"], json!(5.0));
    assert_eq!(captions["clip_ids"], json!([audio_clip.to_uppercase()]));
    assert!(
        caps["note"].as_str().is_some(),
        "missing transcript note: {caps}"
    );
    let restyled = ok(&mut engine, "set_captions", json!({"size": 70}));
    assert_eq!(restyled["captions"]["size"], json!(70.0));
    assert_eq!(
        restyled["captions"]["clip_ids"],
        json!([audio_clip.to_uppercase()]),
        "without clip_ids an existing caption track is only restyled, not re-targeted"
    );
    let image_clip = ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": png_id, "track": "V1", "duration": 0.5}),
    )["added"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let message = err(
        &mut engine,
        "set_captions",
        json!({"clip_ids": [image_clip]}),
    );
    assert!(message.contains("no sound to caption"), "{message}");
    ok(&mut engine, "undo", json!({}));
    let message = err(
        &mut engine,
        "set_captions",
        json!({"clip_ids": ["not-a-uuid"]}),
    );
    assert!(message.contains("invalid clip id"), "{message}");
    let removed_caps = ok(
        &mut engine,
        "set_captions",
        json!({"clip_ids": [audio_clip], "remove": true}),
    );
    assert_eq!(removed_caps["captions"], Value::Null);

    // set_title_style on one and on several titles, and its errors.
    let title = ok(
        &mut engine,
        "add_text",
        json!({"text": "Hi", "duration": 1.0}),
    );
    let title_id = title["clip_id"].as_str().unwrap().to_owned();
    let styled = ok(
        &mut engine,
        "set_title_style",
        json!({"clip_id": title_id, "text": "Hello", "size": 72, "bold": false,
               "color": "#FF4A1C", "x": 0.25, "y": 0.75, "outline": true,
               "outline_color": "#00FF00", "outline_width": 4, "shadow": true,
               "shadow_color": "#0000FF", "shadow_opacity": 0.5, "shadow_blur": 8,
               "shadow_distance": 6, "shadow_angle": 90, "tracking": 12,
               "font": "System"}),
    );
    let clip = &styled["clips"][0];
    assert_eq!(clip["text"], json!("Hello"));
    assert_eq!(clip["style"]["size"], json!(72.0));
    assert_eq!(clip["style"]["bold"], json!(false));
    assert_eq!(clip["style"]["color"], json!("#FF4A1C"));
    assert_eq!(clip["style"]["x"], json!(0.25));
    assert_eq!(clip["style"]["y"], json!(0.75));
    assert_eq!(clip["style"]["tracking"], json!(12.0));
    assert_eq!(clip["style"]["outline"]["color"], json!("#00FF00"));
    assert_eq!(clip["style"]["shadow"]["color"], json!("#0000FF"));
    assert_eq!(clip["style"]["shadow"]["angle"], json!(90.0));
    assert_eq!(styled["undo_steps"], json!(1));
    let title2 = ok(
        &mut engine,
        "add_text",
        json!({"text": "Two", "start": 1.0, "duration": 1.0}),
    );
    let title2_id = title2["clip_id"].as_str().unwrap().to_owned();
    let both = ok(
        &mut engine,
        "set_title_style",
        json!({"clip_ids": [title_id, title2_id], "color": "#123456"}),
    );
    assert_eq!(both["clips"].as_array().map(Vec::len), Some(2));
    assert!(
        both["clips"]
            .as_array()
            .unwrap()
            .iter()
            .all(|clip| clip["style"]["color"] == json!("#123456"))
    );
    let message = err(
        &mut engine,
        "set_title_style",
        json!({"clip_id": audio_clip, "color": "#FFFFFF"}),
    );
    assert!(message.contains("isn't a title"), "{message}");
    let message = err(&mut engine, "set_title_style", json!({"clip_id": title_id}));
    assert!(message.contains("Give at least one"), "{message}");
    let message = err(
        &mut engine,
        "set_title_style",
        json!({"clip_id": title_id, "color": "red"}),
    );
    assert!(message.contains("Colors are hex"), "{message}");

    // add_solid / set_solid_color and their errors.
    let message = err(&mut engine, "add_solid", json!({"color": "#NOPE"}));
    assert!(message.contains("Colors are hex"), "{message}");
    let message = err(&mut engine, "add_solid", json!({"duration": 0.0001}));
    assert!(message.contains("minimum clip length"), "{message}");
    let solid = ok(
        &mut engine,
        "add_solid",
        json!({"color": "#112233", "start": 2.0, "duration": 1.0}),
    );
    let solid_id = solid["clip_id"].as_str().unwrap().to_owned();
    assert_eq!(solid["clip"]["kind"], json!("solid"));
    assert_eq!(solid["clip"]["color"], json!("#112233"));
    assert_eq!(solid["changed"], json!(true));
    let recolored = ok(
        &mut engine,
        "set_solid_color",
        json!({"clip_id": solid_id, "color": "#AABBCC"}),
    );
    assert_eq!(recolored["clips"][0]["color"], json!("#AABBCC"));
    let message = err(
        &mut engine,
        "set_solid_color",
        json!({"clip_id": title_id, "color": "#FFFFFF"}),
    );
    assert!(message.contains("isn't a solid"), "{message}");
    let message = err(
        &mut engine,
        "set_solid_color",
        json!({"clip_id": solid_id, "color": "white"}),
    );
    assert!(message.contains("Colors are hex"), "{message}");
    let message = err(&mut engine, "add_solid", json!({"track": "A1"}));
    assert!(message.contains("audio track"), "{message}");
    let default_solid = ok(&mut engine, "add_solid", json!({}));
    assert_eq!(default_solid["clip"]["color"], json!("#000000"));
    ok(&mut engine, "undo", json!({}));

    // A composed frame of a solid colour, without needing an external ffmpeg
    // binary: set a tiny sequence, put a solid on it and read the frame back.
    ok(
        &mut engine,
        "set_sequence",
        json!({"width": 64, "height": 36}),
    );
    ok(
        &mut engine,
        "add_solid",
        json!({"color": "#FF0000", "start": 0.0, "duration": 2.0}),
    );
    let frame = ok(&mut engine, "get_frame", json!({"time": 2.5}));
    let blocks = frame["__mcp_content"].as_array().expect("content");
    assert_eq!(blocks[0]["type"], json!("image"));
    assert_eq!(blocks[0]["mimeType"], json!("image/png"));
    assert!(
        blocks[0]["data"]
            .as_str()
            .unwrap()
            .starts_with("iVBORw0KGgo"),
        "PNG data"
    );
    assert!(
        blocks[1]["text"]
            .as_str()
            .unwrap()
            .contains("Frame at 2.5s.")
    );
    assert!(frame["width"].as_u64().unwrap() <= 64);
    assert!(frame["height"].as_u64().unwrap() <= 36);
    let message = err(&mut engine, "get_frame", json!({"time": -1}));
    assert!(message.contains("0 or more"), "{message}");

    // auto_edit builds a cut from the picture in the library (one undo step).
    ok(&mut engine, "add_track", json!({"kind": "video"}));
    let _ = ok(&mut engine, "undo", json!({}));
    // Clear the timeline first so the auto cut is easy to check.
    let clips = ok(&mut engine, "list_clips", json!({}));
    let ids: Vec<String> = clips["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|clip| clip["id"].as_str().unwrap().to_owned())
        .collect();
    if !ids.is_empty() {
        ok(&mut engine, "delete_clips", json!({"clip_ids": ids}));
    }
    let edited = ok(&mut engine, "auto_edit", json!({}));
    assert_eq!(edited["changed"], json!(true));
    assert_eq!(edited["undo_steps"], json!(1));
    assert!(
        edited["clips"]
            .as_array()
            .map(|clips| clips.iter().any(|clip| clip["kind"] == json!("image")))
            .unwrap_or(false),
        "auto_edit made a cut from the image: {edited}"
    );
    assert!(edited["plan"]["shots"].as_u64().unwrap_or(0) >= 1);
    ok(&mut engine, "undo", json!({}));
}

#[test]
fn search_media_shows_matches_paths_and_reports_degradation() {
    let dir = scratch("beachpath");
    let wav = dir.join("tone.wav");
    write_wav(&wav);
    let mut engine = new_engine(None);
    let imported = ok(
        &mut engine,
        "import_media",
        json!({"paths": [wav.display().to_string()]}),
    );
    assert_eq!(imported["imported"].as_array().map(Vec::len), Some(1));
    // The asset name is "tone"; the query matches its folder path only.
    let found = ok(&mut engine, "search_media", json!({"shows": "beachpath"}));
    assert_eq!(found["count"], json!(1), "{found}");
    assert_eq!(found["found"][0]["matched_in"], json!("path"), "{found}");
    assert!(
        found["note"]
            .as_str()
            .unwrap_or("")
            .contains("semantic scene tags unavailable"),
        "{found}"
    );
    assert!(
        found["note"].as_str().unwrap_or("").contains("paths"),
        "{found}"
    );
    let message = err(&mut engine, "search_media", json!({}));
    assert!(message.contains("Give query"), "{message}");
}

#[test]
fn audio_export_runs_as_a_job_and_echoes_only_effective_settings() {
    let dir = scratch("audio-export");
    let wav = dir.join("tone.wav");
    write_wav_seconds(&wav, 1.2);
    let mut engine = new_engine(None);
    let imported = ok(
        &mut engine,
        "import_media",
        json!({"paths": [wav.display().to_string()]}),
    );
    let asset_id = imported["imported"][0]["id"].as_str().unwrap().to_owned();
    ok(
        &mut engine,
        "add_clip",
        json!({"asset_id": asset_id, "track": "A1", "duration": 1.0}),
    );
    let out = dir.join("out.wav");
    let exported = ok(
        &mut engine,
        "export",
        json!({"path": out.display().to_string(), "format": "audio",
               "shape": "vertical", "height": 180, "codec": "hevc",
               "quality": "web", "loudness": -16.0,
               "timeout_seconds": 10, "wait": true}),
    );
    assert_eq!(exported["status"], json!("done"));
    assert_eq!(exported["format"], json!("audio"));
    assert_eq!(exported["strategy"], json!("audio_mix"));
    assert_eq!(exported["settings"]["format"], json!("audio"));
    assert_eq!(exported["settings"]["loudness"], json!(-16.0));
    // Video-only settings are listed as not applied; quality is the audio
    // mix's own ignored field too (it is a video setting).
    assert_eq!(
        exported["settings"]["not_applied"],
        json!(["shape", "height", "codec", "quality"])
    );
    assert!(exported["audio_mix"]["normalized"].is_boolean());
    assert!(out.is_file() && fs::metadata(&out).unwrap().len() > 0);
    let message = err(
        &mut engine,
        "export",
        json!({"path": out.display().to_string(), "format": "audio"}),
    );
    assert!(message.contains("already exists"), "{message}");

    // wait: false starts the same job and export_status reports it done
    // with the WAV's facts.
    let bg = dir.join("background.wav");
    let started = ok(
        &mut engine,
        "export",
        json!({"path": bg.display().to_string(), "format": "audio",
               "loudness": -16.0, "wait": false}),
    );
    assert_eq!(started["status"], json!("started"));
    assert_eq!(started["format"], json!("audio"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut entry = serde_json::Value::Null;
    while std::time::Instant::now() < deadline {
        let status = ok(&mut engine, "export_status", json!({}));
        if let Some(found) = status["exports"].as_array().and_then(|exports| {
            exports
                .iter()
                .find(|item| item["file"] == json!(bg.display().to_string()))
                .cloned()
        }) && (found["status"] == json!("done")
            || found["status"]
                .as_str()
                .is_some_and(|s| s.starts_with("failed")))
        {
            entry = found;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(entry["status"], json!("done"), "{entry}");
    assert_eq!(entry["strategy"], json!("audio_mix"), "{entry}");
    assert!(entry["audio"]["loudness_lufs"].is_number(), "{entry}");
    assert!(bg.is_file() && fs::metadata(&bg).unwrap().len() > 0);
    // No temporary part file is left beside it.
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".part.wav"))
        .collect();
    assert!(leftovers.is_empty(), "part files left: {leftovers:?}");

    // A WAV export without range_only is the whole timeline even when the
    // project has in/out points; range_only exports just that range.
    ok(&mut engine, "set_in_out", json!({"in": 0.2, "out": 0.6}));
    let whole_out = dir.join("whole.wav");
    let whole = ok(
        &mut engine,
        "export",
        json!({"path": whole_out.display().to_string(), "format": "audio",
               "timeout_seconds": 10, "wait": true}),
    );
    let whole_duration = whole["ffprobe"]["duration"].as_f64().unwrap_or(0.0);
    assert!(
        (whole_duration - 1.0).abs() < 0.05,
        "without range_only the whole 1 s timeline exports: {whole}"
    );
    let ranged_out = dir.join("ranged.wav");
    let ranged = ok(
        &mut engine,
        "export",
        json!({"path": ranged_out.display().to_string(), "format": "audio",
               "range_only": true, "timeout_seconds": 10, "wait": true}),
    );
    let ranged_duration = ranged["ffprobe"]["duration"].as_f64().unwrap_or(0.0);
    assert!(
        (ranged_duration - 0.4).abs() < 0.06,
        "range_only exports the 0.2..0.6 s in/out range: {ranged}"
    );
    ok(&mut engine, "clear_in_out", json!({}));
}

#[test]
fn import_media_folder_skips_hidden_files_and_packages() {
    let dir = scratch("folder-rules");
    let folder = dir.join("B-roll");
    fs::create_dir_all(folder.join("Drone")).expect("dirs");
    fs::create_dir_all(folder.join("Player.app/Contents")).expect("app bundle");
    write_wav(&folder.join("a.wav"));
    write_wav(&folder.join("Drone/b.wav"));
    write_wav(&folder.join(".hidden.wav"));
    write_wav(&folder.join("Player.app/Contents/inside.wav"));
    fs::write(folder.join("notes.txt"), b"not media").expect("notes");
    let mut engine = new_engine(None);
    let result = ok(
        &mut engine,
        "import_media",
        json!({"paths": [folder.display().to_string()]}),
    );
    let names: Vec<&str> = result["imported"]
        .as_array()
        .expect("imported")
        .iter()
        .filter_map(|value| value["name"].as_str())
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        ["a", "b"],
        "hidden files and package contents are skipped: {names:?}"
    );
    assert_eq!(result["failed"], json!([]));
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn import_media_folder_reports_unreadable_subfolders_in_warnings() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("folder-unreadable");
    let folder = dir.join("B-roll");
    let locked = folder.join("Locked");
    fs::create_dir_all(&locked).expect("dirs");
    write_wav(&folder.join("a.wav"));
    write_wav(&locked.join("inside.wav"));
    // Only the subfolder is unreadable: 0o000 denies read_dir on Unix.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("lock subfolder");
    if fs::read_dir(&locked).is_ok() {
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&dir);
        eprintln!("SKIPPED: permissions did not lock the folder (running as root?)");
        return;
    }
    let mut engine = new_engine(None);
    let raw = call(
        &mut engine,
        "import_media",
        json!({"paths": [folder.display().to_string()]}),
    );
    // Restore before asserting so a failure leaves a removable tree.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("unlock");
    let result = raw.unwrap_or_else(|error| panic!("import_media failed: {}", error.message));
    let names: Vec<&str> = result["imported"]
        .as_array()
        .expect("imported")
        .iter()
        .filter_map(|value| value["name"].as_str())
        .collect();
    assert_eq!(names, ["a"], "readable files still import: {names:?}");
    assert_eq!(result["failed"], json!([]));
    let warnings = result["warnings"].as_array().expect("warnings array");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let warning = warnings[0].as_str().expect("warning text");
    assert!(warning.contains("cannot read folder"), "{warning}");
    assert!(
        warning.contains(&locked.display().to_string()),
        "the warning names the unreadable folder: {warning}"
    );
    // A readable folder reports an empty warnings list.
    let clean = ok(
        &mut engine,
        "import_media",
        json!({"paths": [dir.display().to_string()]}),
    );
    assert_eq!(clean["warnings"], json!([]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn import_media_folder_refuses_nesting_deeper_than_32_levels() {
    let dir = scratch("folder-depth");
    let mut deep = dir.join("D");
    for index in 0..34 {
        deep = deep.join(format!("l{index}"));
    }
    fs::create_dir_all(&deep).expect("deep dirs");
    write_wav(&deep.join("bottom.wav"));
    let mut engine = new_engine(None);
    let message = err(
        &mut engine,
        "import_media",
        json!({"paths": [dir.display().to_string()]}),
    );
    assert!(message.contains("deeper than 32 levels"), "{message}");
    let _ = fs::remove_dir_all(&dir);
}
