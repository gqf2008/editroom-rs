//! End-to-end tool sequence over HTTP against a real headless editor:
//! import → add_clip → split → trim → marker → undo/redo → save → export,
//! plus the unsupported/error paths. Uses the machine's ffmpeg to make one
//! tiny clip; skips with a clear message when ffmpeg isn't installed.

mod common;

use std::fs;
use std::time::Duration;

use common::{call_tool, find_ffmpeg, initialize, make_test_clip, post_rpc, scratch_dir};
use editroom_mcp::{InitialProject, McpServer, McpServerConfig};
use serde_json::{Value, json};

#[test]
fn full_edit_sequence_import_add_split_trim_marker_undo_redo_save_export() {
    let Some(ffmpeg) = find_ffmpeg() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = scratch_dir("flow");
    let clip = make_test_clip(&ffmpeg, &dir);
    let auto_save = dir.join("autosave.room");
    let saved_room = dir.join("saved.room");
    let out_mp4 = dir.join("out.mp4");

    let mut config = McpServerConfig::new(InitialProject::New);
    config.port = 0;
    config.auto_save = Some(auto_save.clone());
    config.busy_timeout = Duration::from_secs(15);
    let mut server = McpServer::start(config).expect("server starts");
    let port = server.port();
    let session = initialize(port);
    let mut session = Some(session);

    // 1. import_media
    let reply = call_tool(
        port,
        &mut session,
        "import_media",
        json!({"paths": [clip.display().to_string()]}),
    );
    let payload = reply.ok();
    let imported = payload["imported"].as_array().expect("imported array");
    assert_eq!(imported.len(), 1, "one file imported: {payload}");
    assert_eq!(imported[0]["new"], json!(true));
    assert_eq!(imported[0]["kind"], json!("video"));
    assert_eq!(imported[0]["has_audio"], json!(true));
    let asset_id = imported[0]["id"].as_str().expect("asset id").to_owned();
    assert_eq!(payload["failed"], json!([]));
    assert_eq!(payload["undo_label"], json!("Import"));

    // list_media and search_media see it.
    let media = call_tool(port, &mut session, "list_media", json!({}));
    assert_eq!(media.ok()["count"], json!(1));
    let found = call_tool(port, &mut session, "search_media", json!({"query": "clip"}));
    assert_eq!(found.ok()["count"], json!(1));
    let none = call_tool(port, &mut session, "search_media", json!({"said": "hello"}));
    assert_eq!(none.ok()["count"], json!(0));
    assert!(none.ok()["note"].as_str().unwrap().contains("transcripts"));

    // 2. add_clip with a duration limit (append + tail trim of the linked pair).
    let reply = call_tool(
        port,
        &mut session,
        "add_clip",
        json!({"asset_id": asset_id, "track": "V1", "duration": 1.0}),
    );
    let payload = reply.ok();
    let added = payload["added"].as_array().expect("added clips");
    assert_eq!(added.len(), 2, "video + linked audio: {payload}");
    let video_clip = added
        .iter()
        .find(|clip| clip["kind"] == json!("video"))
        .expect("video clip");
    let audio_clip = added
        .iter()
        .find(|clip| clip["kind"] == json!("audio"))
        .expect("audio clip");
    assert_eq!(video_clip["track"], json!("V1"));
    assert_eq!(audio_clip["track"], json!("A1"));
    assert_eq!(video_clip["start"], json!(0.0));
    assert_eq!(video_clip["duration"], json!(1.0));
    assert_eq!(audio_clip["duration"], json!(1.0));
    assert_eq!(
        video_clip["linked_to"], audio_clip["id"],
        "the pair is linked both ways"
    );
    assert_eq!(payload["trimmed"], json!(true));
    assert_eq!(payload["undo_steps"], json!(1), "one placement step");
    assert_eq!(payload["undo_labels"], json!(["Add to Timeline"]));
    let video_id = video_clip["id"].as_str().unwrap().to_owned();
    let audio_id = audio_clip["id"].as_str().unwrap().to_owned();
    assert!(auto_save.is_file(), "auto-save ran after the edit");

    // 3. split_clip at 0.5
    let reply = call_tool(
        port,
        &mut session,
        "split_clip",
        json!({"clip_id": video_id, "at": 0.5}),
    );
    let payload = reply.ok();
    assert_eq!(payload["changed"], json!(true));
    let right = payload["right"].as_array().expect("right pieces");
    assert_eq!(
        right.len(),
        2,
        "both the video and its linked audio split: {payload}"
    );
    let right_video = right
        .iter()
        .find(|clip| clip["kind"] == json!("video"))
        .expect("right video piece");
    assert_eq!(right_video["start"], json!(0.5));
    assert_eq!(right_video["duration"], json!(0.5));
    let right_video_id = right_video["id"].as_str().unwrap().to_owned();

    let listed = call_tool(port, &mut session, "list_clips", json!({}));
    assert_eq!(listed.ok()["count"], json!(4));

    // 4. trim_clip: trim the right video's tail to 0.8 (the linked audio follows).
    let reply = call_tool(
        port,
        &mut session,
        "trim_clip",
        json!({"clip_id": right_video_id, "end": 0.8}),
    );
    let payload = reply.ok();
    assert_eq!(payload["changed"], json!(true));
    assert_eq!(payload["undo_label"], json!("Trim"));
    let clips = payload["clips"].as_array().expect("trimmed group");
    assert_eq!(clips.len(), 2, "linked group trimmed together: {payload}");
    for piece in clips {
        assert_eq!(piece["start"], json!(0.5), "{piece}");
        assert_eq!(piece["duration"], json!(0.3), "{piece}");
    }
    // Also exercise the edge/to form on the left audio clip.
    let reply = call_tool(
        port,
        &mut session,
        "trim_clip",
        json!({"clip_id": audio_id, "edge": "tail", "to": 0.4}),
    );
    reply.ok();
    let left = call_tool(port, &mut session, "get_clip", json!({"clip_id": audio_id}));
    assert_eq!(left.ok()["duration"], json!(0.4));

    // 5. markers, in/out, gain, track switches, playhead.
    let reply = call_tool(
        port,
        &mut session,
        "add_marker",
        json!({"time": 0.5, "name": "beat"}),
    );
    let payload = reply.ok();
    assert_eq!(payload["undo_label"], json!("Add Marker"));
    assert_eq!(payload["marker"]["time"], json!(0.5));
    assert_eq!(payload["summary"]["marker_count"], json!(1));

    let markers = call_tool(port, &mut session, "get_markers", json!({}));
    assert_eq!(markers.ok()["count"], json!(1));

    let reply = call_tool(port, &mut session, "set_in_point", json!({"time": 0.1}));
    assert_eq!(reply.ok()["in"], json!(0.1));
    let reply = call_tool(port, &mut session, "set_out_point", json!({"time": 0.7}));
    assert_eq!(reply.ok()["out"], json!(0.7));
    let reply = call_tool(port, &mut session, "clear_in_out", json!({}));
    assert_eq!(reply.ok()["in"], Value::Null);
    assert_eq!(reply.ok()["out"], Value::Null);
    let reply = call_tool(
        port,
        &mut session,
        "set_in_out",
        json!({"in": 0.1, "out": 0.7}),
    );
    assert_eq!(reply.ok()["range"], json!({"in": 0.1, "out": 0.7}));

    let reply = call_tool(
        port,
        &mut session,
        "set_clip_gain",
        json!({"clip_id": audio_id, "gain_db": -6}),
    );
    assert_eq!(reply.ok()["gain_db"], json!(-6.0));
    assert_eq!(reply.ok()["clamped"], json!(false));

    let reply = call_tool(
        port,
        &mut session,
        "set_track_mute",
        json!({"track": "A1", "muted": true}),
    );
    assert_eq!(reply.ok()["muted"], json!(true));
    assert_eq!(reply.ok()["track"]["muted"], json!(true));
    call_tool(
        port,
        &mut session,
        "set_track_mute",
        json!({"track": "A1", "muted": false}),
    );
    let reply = call_tool(
        port,
        &mut session,
        "set_track_solo",
        json!({"track": "A1", "solo": true}),
    );
    assert_eq!(reply.ok()["track"]["solo"], json!(true));
    call_tool(
        port,
        &mut session,
        "set_track_solo",
        json!({"track": "A1", "solo": false}),
    );

    let reply = call_tool(port, &mut session, "set_playhead", json!({"time": 0.5}));
    assert_eq!(reply.ok()["playhead"], json!(0.5));
    let reply = call_tool(port, &mut session, "get_playhead", json!({}));
    assert_eq!(reply.ok()["playhead"], json!(0.5));
    let reply = call_tool(
        port,
        &mut session,
        "playback",
        json!({"action": "seek", "time": 0.5}),
    );
    assert_eq!(reply.ok()["playhead"], json!(0.5));

    // 6. locating tools.
    let reply = call_tool(port, &mut session, "find_clip", json!({"name": "cli"}));
    assert_eq!(reply.ok()["count"], json!(4));
    let reply = call_tool(
        port,
        &mut session,
        "find_clip",
        json!({"time": 0.2, "kind": "video"}),
    );
    assert_eq!(reply.ok()["count"], json!(1));
    let reply = call_tool(
        port,
        &mut session,
        "clip_at_time",
        json!({"time": 0.25, "track": "V1"}),
    );
    assert_eq!(reply.ok()["count"], json!(1));
    let reply = call_tool(
        port,
        &mut session,
        "find_empty_space",
        json!({"duration": 1.0, "track": "V1", "after": 0.8}),
    );
    assert_eq!(reply.ok()["found"], json!(true));
    assert_eq!(reply.ok()["start"], json!(0.8));
    let reply = call_tool(port, &mut session, "get_clip", json!({"index": 0}));
    assert!(reply.ok()["id"].as_str().is_some());
    let reply = call_tool(port, &mut session, "get_timeline", json!({}));
    assert_eq!(reply.ok()["clips"].as_array().map(Vec::len), Some(4));
    let reply = call_tool(port, &mut session, "list_commands", json!({}));
    assert!(reply.ok()["count"].as_u64().unwrap_or(0) > 20);
    let project = call_tool(port, &mut session, "get_project", json!({}));
    assert_eq!(project.ok()["in_out"], json!({"in": 0.1, "out": 0.7}));
    assert_eq!(project.ok()["playhead"], json!(0.5));

    // 7. undo / redo on a marker.
    let reply = call_tool(
        port,
        &mut session,
        "add_marker",
        json!({"time": 0.6, "name": "temp"}),
    );
    let temp_marker = reply.ok()["marker"]["id"].as_str().unwrap().to_owned();
    let undo = call_tool(port, &mut session, "undo", json!({}));
    assert_eq!(undo.ok()["undone"], json!(true));
    assert_eq!(undo.ok()["undo_label"], json!("Add Marker"));
    assert_eq!(undo.ok()["summary"]["marker_count"], json!(1));
    let redo = call_tool(port, &mut session, "redo", json!({}));
    assert_eq!(redo.ok()["redone"], json!(true));
    assert_eq!(redo.ok()["undo_label"], json!("Add Marker"));
    assert_eq!(redo.ok()["summary"]["marker_count"], json!(2));
    let history = call_tool(port, &mut session, "history", json!({"action": "undo"}));
    assert_eq!(history.ok()["summary"]["marker_count"], json!(1));
    let history = call_tool(port, &mut session, "history", json!({"action": "redo"}));
    assert_eq!(history.ok()["summary"]["marker_count"], json!(2));

    // Delete the temp marker again for a tidy two-marker-free project? Keep
    // both markers to exercise delete_markers below.
    let reply = call_tool(
        port,
        &mut session,
        "delete_marker",
        json!({"marker_id": temp_marker}),
    );
    assert_eq!(reply.ok()["markers"].as_array().map(Vec::len), Some(1));
    let reply = call_tool(port, &mut session, "delete_markers", json!({"all": true}));
    assert_eq!(reply.ok()["deleted"], json!(1));
    // Put the beat marker back with set_marker (original name).
    let reply = call_tool(
        port,
        &mut session,
        "set_marker",
        json!({"time": 0.5, "name": "beat"}),
    );
    assert_eq!(reply.ok()["changed"], json!(true));

    // 8. save
    let reply = call_tool(
        port,
        &mut session,
        "save",
        json!({"path": saved_room.display().to_string()}),
    );
    let payload = reply.ok();
    assert_eq!(payload["dirty"], json!(false));
    assert!(saved_room.is_file(), "save wrote the project file");
    let saved_text = fs::read_to_string(&saved_room).expect("read saved room");
    let saved: Value = serde_json::from_str(&saved_text).expect("saved room JSON");
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["project"]["clips"].as_array().map(Vec::len), Some(4));
    assert_eq!(
        saved["project"]["markers"].as_array().map(Vec::len),
        Some(1)
    );

    // 9. export (waits), path-conflict refusal, overwrite, status.
    let reply = call_tool(
        port,
        &mut session,
        "export",
        json!({"path": out_mp4.display().to_string(), "timeout_seconds": 240}),
    );
    let payload = reply.ok();
    assert_eq!(payload["status"], json!("done"));
    assert!(payload["strategy"].as_str().is_some());
    let probe = &payload["ffprobe"];
    assert!(probe["format"].as_str().is_some());
    let streams = probe["streams"].as_array().expect("ffprobe streams");
    let video = streams
        .iter()
        .find(|stream| stream["kind"] == json!("video"))
        .expect("exported video stream");
    assert_eq!(video["codec"], json!("h264"));
    assert_eq!(
        video["width"],
        json!(1920),
        "export renders to the project sequence size"
    );
    assert_eq!(video["height"], json!(1080));
    let audio = streams
        .iter()
        .find(|stream| stream["kind"] == json!("audio"))
        .expect("exported audio stream");
    assert_eq!(audio["codec"], json!("aac"));
    let duration = probe["duration"].as_f64().expect("duration");
    assert!((duration - 0.8).abs() < 0.3, "exported duration {duration}");
    assert!(out_mp4.is_file());
    let size = fs::metadata(&out_mp4).expect("metadata").len();
    assert!(size > 0);
    assert_eq!(payload["file_size_bytes"], json!(size));

    let conflict = call_tool(
        port,
        &mut session,
        "export",
        json!({"path": out_mp4.display().to_string()}),
    );
    assert!(conflict.is_error);
    assert!(
        conflict.text.contains("already exists"),
        "{}",
        conflict.text
    );
    let overwritten = call_tool(
        port,
        &mut session,
        "export",
        json!({"path": out_mp4.display().to_string(), "overwrite": true}),
    );
    assert_eq!(overwritten.ok()["status"], json!("done"));

    let status = call_tool(port, &mut session, "export_status", json!({}));
    let exports = status.ok()["exports"].as_array().expect("exports");
    assert!(exports.len() >= 2);
    assert!(exports.iter().any(|item| item["status"] == json!("done")));
    assert!(
        exports
            .iter()
            .any(|item| item["status"].as_str().unwrap_or("").starts_with("failed"))
    );

    // The save guard also refuses the active/finished export target through
    // a symlink with a project extension.
    #[cfg(unix)]
    {
        let alias = dir.join("alias.room");
        let _ = fs::remove_file(&alias);
        std::os::unix::fs::symlink(&out_mp4, &alias).expect("symlink to export");
        let reply = call_tool(
            port,
            &mut session,
            "save",
            json!({"path": alias.display().to_string()}),
        );
        assert!(reply.is_error, "saving over the export target must fail");
        assert!(reply.text.contains("export target"), "{}", reply.text);
        // Saving over the library media is refused too.
        let reply = call_tool(
            port,
            &mut session,
            "save",
            json!({"path": clip.display().to_string()}),
        );
        assert!(reply.is_error);
        assert!(
            reply.text.contains("must end in .room or .cutplay"),
            "{}",
            reply.text
        );
    }

    // 10. P2 parity tools (grades, transitions, speed, text, effects,
    //     transforms, tracks, sequence) and validation errors.
    let grade = call_tool(
        port,
        &mut session,
        "set_grade",
        json!({"clip_ids": [right_video_id], "look": "Mono", "exposure": 0.5}),
    );
    let grade_payload = grade.ok();
    assert_eq!(grade_payload["changed"], json!(true));
    let get_grade = call_tool(
        port,
        &mut session,
        "get_grade",
        json!({"clip_id": right_video_id}),
    );
    let grade_payload = get_grade.ok();
    assert_eq!(grade_payload["grade"]["look"], json!("Mono"));
    assert_eq!(grade_payload["grade"]["exposure"], json!(0.5));
    call_tool(port, &mut session, "undo", json!({})).ok();
    // Look validation: unknown names and missing .cube files are errors.
    let unknown_look = call_tool(
        port,
        &mut session,
        "set_grade",
        json!({"clip_ids": [right_video_id], "look": "NoSuchLook"}),
    );
    assert!(unknown_look.is_error, "{}", unknown_look.text);
    assert!(
        unknown_look.text.contains("No look called"),
        "{}",
        unknown_look.text
    );
    let missing_cube = call_tool(
        port,
        &mut session,
        "set_grade",
        json!({"clip_ids": [right_video_id], "look": "/nonexistent/look.cube"}),
    );
    assert!(missing_cube.is_error, "{}", missing_cube.text);
    assert!(
        missing_cube.text.contains("No file at"),
        "{}",
        missing_cube.text
    );
    // Levels and look_expects are part of the grade schema.
    let levels = call_tool(
        port,
        &mut session,
        "set_grade",
        json!({"clip_ids": [right_video_id], "shadows_level": 200.0,
               "midtones_level": -20.0, "highlights_level": 10.0,
               "look_expects": "rec709"}),
    );
    let levels_payload = levels.ok();
    assert_eq!(
        levels_payload["clips"][0]["grade"]["shadowsLevel"],
        json!(100.0)
    );
    assert_eq!(
        levels_payload["clips"][0]["grade"]["midtonesLevel"],
        json!(-20.0)
    );
    call_tool(port, &mut session, "undo", json!({})).ok();
    // A look from the original tool `look_expects` value must be log/rec709.
    let bad_expects = call_tool(
        port,
        &mut session,
        "set_grade",
        json!({"clip_ids": [right_video_id], "look_expects": "log2"}),
    );
    assert!(bad_expects.is_error, "{}", bad_expects.text);
    assert!(
        bad_expects.text.contains("look_expects"),
        "{}",
        bad_expects.text
    );
    // Moving clips works now that the editor core implements move_clips.
    let moved = call_tool(
        port,
        &mut session,
        "move_clip",
        json!({"clip_id": video_id, "start": 1.0}),
    );
    assert!(!moved.is_error, "{}", moved.text);
    let moved_many = call_tool(
        port,
        &mut session,
        "move_clips",
        json!({"moves": [{"clip_id": video_id, "start": 1.0}]}),
    );
    assert!(!moved_many.is_error, "{}", moved_many.text);
    for (name, args) in [
        ("duplicate", json!({"clip_id": right_video_id})),
        ("detach_audio", json!({"clip_id": right_video_id})),
        ("freeze_frame", json!({"clip_id": right_video_id})),
        ("add_text", json!({"text": "hi", "start": 0.0})),
        (
            "set_speed",
            json!({"clip_id": right_video_id, "speed": 2.0}),
        ),
        (
            "add_transition",
            json!({"clip_id": right_video_id, "kind": "dissolve", "duration": 0.2}),
        ),
        (
            "set_transform",
            json!({"clip_id": right_video_id, "scale": 0.8, "x": 0.1}),
        ),
        (
            "set_effects",
            json!({"clip_id": right_video_id, "grain": {"on": true, "amount": 20.0}}),
        ),
        (
            "set_effects",
            json!({"clip_id": audio_id, "equalizer": {"preset": "clearer_voice", "bass": 2.0}}),
        ),
        ("reverse_clip", json!({"clip_id": right_video_id})),
        ("add_track", json!({"kind": "video"})),
        ("set_sequence", json!({"width": 640, "height": 360})),
    ] {
        let reply = call_tool(port, &mut session, name, args);
        assert!(!reply.is_error, "{name} should succeed: {}", reply.text);
        // Undo so the following checks see the earlier timeline.
        call_tool(port, &mut session, "undo", json!({})).ok();
    }
    // set_transform's original zoom/focus/animation fields reach the clip's
    // typed transform.
    let zoomed = call_tool(
        port,
        &mut session,
        "set_transform",
        json!({"clip_id": right_video_id, "zoom": "in", "scale": 2.0,
               "zoom_seconds": 0.5, "zoom_from": 1.0, "focus_x": 0.25,
               "x_move": "in", "x_from": 0.2, "x_seconds": 0.5}),
    );
    let zoomed = zoomed.ok();
    let transform = &zoomed["clips"][0]["transform"];
    assert_eq!(transform["zoom"]["mode"], json!("in"), "{transform}");
    assert_eq!(transform["xMove"]["mode"], json!("in"), "{transform}");
    assert_eq!(transform["scale"], json!(2.0));
    call_tool(port, &mut session, "undo", json!({})).ok();
    let reset = call_tool(
        port,
        &mut session,
        "set_transform",
        json!({"clip_id": right_video_id, "reset": true}),
    );
    assert!(!reset.is_error, "{}", reset.text);
    call_tool(port, &mut session, "undo", json!({})).ok();
    let bad_zoom = call_tool(
        port,
        &mut session,
        "set_transform",
        json!({"clip_id": right_video_id, "zoom": "sideways"}),
    );
    assert!(bad_zoom.is_error, "{}", bad_zoom.text);
    assert!(bad_zoom.text.contains("zoom is in"), "{}", bad_zoom.text);
    // set_effects reports model-stored effects the renderer does not draw.
    let grain = call_tool(
        port,
        &mut session,
        "set_effects",
        json!({"clip_id": right_video_id, "grain": {"on": true, "amount": 20.0}}),
    );
    let grain = grain.ok();
    assert_eq!(grain["unsupported_effects"], json!(["grain"]), "{grain}");
    call_tool(port, &mut session, "undo", json!({})).ok();
    let bad_blend = call_tool(
        port,
        &mut session,
        "set_effects",
        json!({"clip_id": right_video_id, "blend": {"mode": "glow"}}),
    );
    assert!(bad_blend.is_error, "{}", bad_blend.text);
    assert!(
        bad_blend.text.contains("No blend mode"),
        "{}",
        bad_blend.text
    );
    let bad_effect_arg = call_tool(
        port,
        &mut session,
        "set_effects",
        json!({"clip_id": right_video_id, "grain": {"on": true, "sparkle": 1}}),
    );
    assert!(bad_effect_arg.is_error, "{}", bad_effect_arg.text);
    assert!(
        bad_effect_arg.text.contains("unknown field `sparkle`"),
        "{}",
        bad_effect_arg.text
    );
    // Unknown top-level arguments never get a fake success.
    let unknown_arg = call_tool(
        port,
        &mut session,
        "set_transform",
        json!({"clip_id": right_video_id, "bogus": 1}),
    );
    assert!(unknown_arg.is_error, "{}", unknown_arg.text);
    assert!(
        unknown_arg.text.contains("unknown argument `bogus`"),
        "{}",
        unknown_arg.text
    );
    // set_speed_ramp takes file seconds and restores with remove.
    let right_clip = call_tool(
        port,
        &mut session,
        "get_clip",
        json!({"clip_id": right_video_id}),
    );
    let right_clip = right_clip.ok();
    let ss = right_clip["source_start"].as_f64().unwrap_or(0.0);
    let dur = right_clip["duration"].as_f64().unwrap_or(0.2);
    let ramped = call_tool(
        port,
        &mut session,
        "set_speed_ramp",
        json!({"clip_id": right_video_id, "speed": 0.5, "around": 1.0,
               "from": ss + dur * 0.5, "to": ss + dur * 0.75, "ease": 0.04}),
    );
    assert!(!ramped.is_error, "{}", ramped.text);
    call_tool(port, &mut session, "undo", json!({})).ok();
    // add_text without a track goes on a free track above V1 and never
    // trims what is on V1.
    let before_v1: Vec<String> =
        call_tool(port, &mut session, "list_clips", json!({"track": "V1"})).ok()["clips"]
            .as_array()
            .expect("V1 clips")
            .iter()
            .map(|c| {
                format!(
                    "{}:{}:{}",
                    c["id"].as_str().unwrap_or(""),
                    c["start"],
                    c["duration"]
                )
            })
            .collect();
    let title = call_tool(
        port,
        &mut session,
        "add_text",
        json!({"text": "Above", "start": 0.0, "duration": 0.5}),
    );
    let title = title.ok();
    assert_ne!(
        title["track"],
        json!("V1"),
        "default title is above V1: {title}"
    );
    let after_v1: Vec<String> = call_tool(port, &mut session, "list_clips", json!({"track": "V1"}))
        .ok()["clips"]
        .as_array()
        .expect("V1 clips")
        .iter()
        .map(|c| {
            format!(
                "{}:{}:{}",
                c["id"].as_str().unwrap_or(""),
                c["start"],
                c["duration"]
            )
        })
        .collect();
    assert_eq!(
        before_v1, after_v1,
        "V1 clips must not be trimmed by a default title"
    );
    // A second default title at the same span takes another free track (or
    // adds one) rather than trimming the first title or V1.
    let title2 = call_tool(
        port,
        &mut session,
        "add_text",
        json!({"text": "Above too", "start": 0.0, "duration": 0.5}),
    );
    let title2 = title2.ok();
    assert_ne!(title2["track"], title["track"], "{title2}");
    assert_ne!(title2["track"], json!("V1"));
    call_tool(port, &mut session, "undo", json!({})).ok();
    call_tool(port, &mut session, "undo", json!({})).ok();
    // Short durations are refused with the frame-grid minimum length.
    let short_title = call_tool(
        port,
        &mut session,
        "add_text",
        json!({"text": "Tiny", "duration": 0.001}),
    );
    assert!(short_title.is_error, "{}", short_title.text);
    assert!(
        short_title.text.contains("minimum clip length"),
        "{}",
        short_title.text
    );
    // add_clip places at any start and with a non-zero source_start.
    let placed = call_tool(
        port,
        &mut session,
        "add_clip",
        json!({"asset_id": asset_id, "start": 5.0, "duration": 0.5}),
    );
    assert!(!placed.is_error, "{}", placed.text);
    assert_eq!(placed.ok()["added"][0]["start"], json!(5.0));
    call_tool(port, &mut session, "undo", json!({})).ok();
    let sourced = call_tool(
        port,
        &mut session,
        "add_clip",
        json!({"asset_id": asset_id, "start": 5.0, "source_start": 0.5, "duration": 0.5}),
    );
    assert!(!sourced.is_error, "{}", sourced.text);
    assert_eq!(sourced.ok()["added"][0]["source_start"], json!(0.5));
    call_tool(port, &mut session, "undo", json!({})).ok();
    let split_outside = call_tool(
        port,
        &mut session,
        "split_clip",
        json!({"clip_id": video_id, "at": 9.0}),
    );
    assert!(split_outside.is_error);
    assert!(
        split_outside.text.contains("isn't inside the clip"),
        "{}",
        split_outside.text
    );
    let missing = call_tool(
        port,
        &mut session,
        "trim_clip",
        json!({"clip_id": video_id}),
    );
    assert!(missing.is_error);
    assert!(
        missing.text.contains("give start and/or end"),
        "{}",
        missing.text
    );

    // 11. open_project re-opens the saved file (clean after save/export).
    let opened = call_tool(
        port,
        &mut session,
        "open_project",
        json!({"path": saved_room.display().to_string()}),
    );
    let payload = opened.ok();
    assert_eq!(payload["summary"]["clip_count"], json!(4));
    assert_eq!(payload["summary"]["marker_count"], json!(1));
    let project = call_tool(port, &mut session, "get_project", json!({}));
    assert_eq!(project.ok()["clips"].as_array().map(Vec::len), Some(4));

    // Notifications for the protocol still work after everything.
    let ping = post_rpc(
        port,
        session.as_deref(),
        &json!({"jsonrpc": "2.0", "id": 99, "method": "ping"}),
    );
    assert_eq!(ping.json()["result"], json!({}));

    server.shutdown();
}
