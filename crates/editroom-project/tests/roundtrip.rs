//! Interop with the original's project files: read a hand-written sample in
//! the original's format, save it again, and check nothing changed and
//! nothing was lost.

use std::collections::BTreeMap;
use std::path::PathBuf;

use editroom_project::{Clip, ClipKind, EditError, Marker, MediaAsset, Project, Track, TrackKind};

const SAMPLE: &str = include_str!("fixtures/sample.room");

fn sample() -> Project {
    Project::from_json(SAMPLE).expect("the sample project parses")
}

fn project_json(project: &Project) -> serde_json::Value {
    serde_json::from_str(&project.to_json().expect("json")).expect("own output parses")
}

fn tmp_file(name: &str) -> PathBuf {
    // CARGO_TARGET_TMPDIR lives inside CARGO_TARGET_DIR, i.e. on the external
    // volume; /tmp is off limits on this machine.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project-roundtrip");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir.join(name)
}

#[test]
fn the_sample_matches_the_expected_shape() {
    let project = sample();
    // 2 video + 2 audio tracks, as a new project would have.
    assert_eq!(project.video_tracks.len(), 2);
    assert_eq!(project.audio_tracks.len(), 2);
    assert_eq!(project.audio_tracks[1].name.as_deref(), Some("Music"));
    assert_eq!(project.width, 1920);
    assert_eq!(project.height, 1080);
    assert_eq!(project.fps, 30.0);
    // 3 linked pairs + 1 standalone audio clip.
    assert_eq!(project.clips.len(), 7);
    let linked = project
        .clips
        .iter()
        .filter(|clip| clip.link_id.is_some())
        .count();
    assert_eq!(linked, 6, "three video clips, three linked audio clips");
    let video: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|clip| clip.kind == ClipKind::Video)
        .collect();
    assert_eq!(video.len(), 3);
    assert_eq!(
        project
            .clips
            .iter()
            .filter(|c| c.kind == ClipKind::Audio)
            .count(),
        4
    );
    // Assets, marker, in/out points.
    assert_eq!(project.assets.len(), 3);
    assert_eq!(project.markers().len(), 1);
    assert_eq!(project.in_point, Some(1.5));
    assert_eq!(project.out_point, Some(8.5));
    let marker: &Marker = &project.markers()[0];
    assert_eq!(marker.name, "Chapter");
    assert_eq!(project.export_name.as_deref(), Some("Rough Cut"));
}

#[test]
fn unmodelled_fields_survive_the_round_trip_verbatim() {
    let project = sample();
    // Clip-level extras.
    let graded = &project.clips[1];
    let grade = graded.grade.as_ref().expect("grade is a typed field");
    assert_eq!(grade.look.as_deref(), Some("filmPrint"));
    assert_eq!(grade.temperature, 0.1);
    assert_eq!(
        grade.other.get("amount"),
        Some(&serde_json::json!(0.8)),
        "the unknown grade key is kept"
    );
    assert_eq!(graded.color.r, 0.16);
    assert_eq!(graded.text.font_name, "Helvetica");
    let frozen = &project.clips[2];
    assert!(frozen.is_freeze());
    // Project-level extras: magicHistory stays verbatim in `other`.
    assert!(
        project.other.contains_key("magicHistory"),
        "magicHistory should be kept"
    );
    // Linked folders and hidden media are typed fields now, with the
    // original's keys.
    let folders = project.folders.as_ref().expect("folders typed");
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].path, "/Volumes/Media/B-roll");
    assert_eq!(
        folders[0].relative_path.as_deref(),
        Some("../../Media/B-roll")
    );
    assert_eq!(folders[0].name(), "B-roll");
    // Captions are typed, with unknown keys inside kept verbatim.
    let captions = project.captions.as_ref().expect("captions typed");
    assert_eq!(
        captions.other.get("blocks"),
        Some(&serde_json::json!([
            {"duration": 1.5, "id": "EEEEEEEE-E000-4000-8000-000000000001",
             "start": 0.5, "text": "Hello"}
        ])),
        "unknown caption keys stay"
    );
    assert_eq!(captions.style, editroom_project::CaptionStyle::default());
    let fixes = project.caption_fixes.as_ref().expect("caption fixes");
    assert_eq!(fixes.len(), 1);
    let entry = fixes.values().next().expect("one file");
    assert_eq!(
        entry[0].other.get("from"),
        Some(&serde_json::json!("hell o"))
    );
    assert_eq!(
        project.hidden_media,
        Some(vec!["/Volumes/Media/B-roll/old.mov".to_string()])
    );
}

#[test]
fn loading_saving_and_loading_again_is_lossless() {
    let first = sample();
    let second = Project::from_json(&first.to_json().expect("json")).expect("own output re-reads");
    assert_eq!(first, second);
}

#[test]
fn saving_through_a_file_stamps_and_matches() {
    let project = sample();
    let path = tmp_file("sample.room");
    project.save(&path).expect("save");
    let loaded = Project::load(&path).expect("load");
    // save stamps the copy it writes; this copy of the project is unchanged.
    assert_eq!(
        project.assets[0].relative_path.as_deref(),
        Some("../../Media/beach.mov")
    );
    assert_eq!(project.assets[1].relative_path, None);
    assert_eq!(project.assets[2].relative_path, None);
    // The saved copy has every asset stamped for the file's folder.
    let mut stamped = project.clone();
    stamped.stamp_relative_paths(path.parent().expect("parent"));
    assert_eq!(loaded, stamped);
    std::fs::remove_file(&path).ok();
}

#[test]
fn uuids_serialize_uppercase_but_read_either_case() {
    let lower = SAMPLE.replace("AAAAAAAA-A000-4000-8000", "aaaaaaaa-a000-4000-8000");
    let from_lower = Project::from_json(&lower).expect("lowercase ids read");
    assert_eq!(from_lower, sample(), "ids parse case-insensitively");
    let json = from_lower.to_json().expect("json");
    assert!(
        json.contains("AAAAAAAA-A000-4000-8000-000000000001"),
        "ids should be written uppercase"
    );
    assert!(
        !json.contains("aaaaaaaa-a000-4000-8000"),
        "no lowercase uuids in the saved text"
    );
}

#[test]
fn saved_keys_match_the_originals_names() {
    let project = sample();
    let doc = project_json(&project);

    // Envelope.
    assert_eq!(doc["version"], 1);
    assert!(doc.get("project").is_some());

    let project_json = &doc["project"];
    for key in [
        "width",
        "height",
        "fps",
        "settingsLocked",
        "videoTracks",
        "audioTracks",
        "clips",
        "assets",
        "exportName",
        "exportDir",
        "markers",
        "inPoint",
        "outPoint",
        "magicHistory",
        "captions",
        "captionFixes",
        "folders",
        "hiddenMedia",
    ] {
        assert!(
            project_json.get(key).is_some(),
            "project key {key} must be written"
        );
    }

    let track_keys = |tracks: &serde_json::Value| {
        tracks
            .as_array()
            .expect("tracks array")
            .iter()
            .map(|t| {
                t.as_object()
                    .expect("track object")
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    for keys in track_keys(&project_json["videoTracks"]) {
        for key in [
            "id", "kind", "hidden", "muted", "gainDB", "solo", "locked", "duckDB",
        ] {
            assert!(
                keys.contains(&key.to_string()),
                "track key {key} must be written"
            );
        }
        assert!(
            !keys.contains(&"name".to_string()),
            "unnamed track omits name"
        );
    }
    assert!(
        track_keys(&project_json["audioTracks"])[1].contains(&"name".to_string()),
        "a named track writes name"
    );

    for clip in project_json["clips"].as_array().expect("clips") {
        let keys = clip
            .as_object()
            .expect("clip object")
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        // The original's synthesized Codable requires these on every clip.
        for key in [
            "id",
            "trackID",
            "kind",
            "start",
            "duration",
            "sourceStart",
            "speed",
            "fadeIn",
            "fadeOut",
            "gainDB",
            "color",
            "text",
        ] {
            assert!(
                keys.contains(&key.to_string()),
                "clip key {key} must be written"
            );
        }
    }
    // Optional clip keys appear only when set.
    let first = &project_json["clips"][0];
    assert!(first.get("assetID").is_some());
    assert!(first.get("linkID").is_some());
    let audio = project_json["clips"]
        .as_array()
        .expect("clips")
        .iter()
        .find(|c| c["id"] == "CCCCCCCC-C000-4000-8000-000000000007")
        .expect("standalone audio clip");
    assert!(audio.get("linkID").is_none(), "unlinked clip omits linkID");

    for asset in project_json["assets"].as_array().expect("assets") {
        let keys = asset
            .as_object()
            .expect("asset object")
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for key in [
            "id", "path", "name", "kind", "duration", "width", "height", "fps", "hasAudio",
        ] {
            assert!(
                keys.contains(&key.to_string()),
                "asset key {key} must be written"
            );
        }
    }
    let first_asset = &project_json["assets"][0];
    assert!(first_asset.get("relativePath").is_some());
    assert!(first_asset.get("bookmark").is_some());
    let last_asset = &project_json["assets"][2];
    assert!(
        last_asset.get("relativePath").is_none() && last_asset.get("playablePath").is_none(),
        "absent optionals stay absent"
    );

    let marker = &project_json["markers"][0];
    for key in ["id", "time", "name", "tint"] {
        assert!(
            marker.get(key).is_some(),
            "marker key {key} must be written"
        );
    }
}

#[test]
fn defaults_fill_in_for_lenient_reads() {
    // A clip with only the keys the original would always write minus the
    // defaulted ones still loads.
    let json = r#"{
        "version": 1,
        "project": {
            "videoTracks": [
                {"id": "AAAAAAAA-A000-4000-8000-000000000001", "kind": "video"}
            ],
            "audioTracks": [
                {"id": "AAAAAAAA-A000-4000-8000-000000000002", "kind": "audio"}
            ],
            "clips": [
                {
                    "id": "CCCCCCCC-C000-4000-8000-000000000001",
                    "trackID": "AAAAAAAA-A000-4000-8000-000000000001",
                    "kind": "video",
                    "start": 0,
                    "duration": 2
                }
            ]
        }
    }"#;
    let project = Project::from_json(json).expect("lenient json reads");
    assert_eq!(
        project.width, 1920,
        "width falls back to the original's default"
    );
    let track: &Track = &project.video_tracks[0];
    assert!(!track.muted);
    assert_eq!(track.gain_db, 0.0);
    assert_eq!(track.duck_db, -12.0);
    let clip: &Clip = &project.clips[0];
    assert_eq!(clip.speed, 1.0);
    assert_eq!(clip.source_start, 0.0);
    // Saving fills every key back in.
    let doc = project_json(&project);
    let clip_keys = doc["project"]["clips"][0]
        .as_object()
        .expect("clip object")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    assert!(clip_keys.contains(&"sourceStart".to_string()));
    assert!(clip_keys.contains(&"color".to_string()));
    assert!(clip_keys.contains(&"text".to_string()));
}

#[test]
fn a_broken_document_names_the_problem() {
    let err = Project::from_json("{not json").expect_err("bad json fails");
    assert!(matches!(err, editroom_project::EditError::Json(_)));
    let err = Project::from_json(r#"{"project": {"fps": 30}}"#).expect_err("missing version fails");
    assert!(matches!(err, editroom_project::EditError::Json(_)), "{err}");
}

#[test]
fn clip_and_asset_helpers_behave() {
    let project = sample();
    // url(): playablePath wins when set, path otherwise.
    let asset: &MediaAsset = &project.assets[0];
    assert_eq!(asset.url(), "/Volumes/Media/beach.mov");
    // track_kind: audio clips on audio tracks, everything else video.
    let audio = project
        .clips
        .iter()
        .find(|clip| clip.kind == ClipKind::Audio)
        .expect("audio clip");
    assert_eq!(audio.track_kind(), TrackKind::Audio);
    let video = project
        .clips
        .iter()
        .find(|clip| clip.kind == ClipKind::Video)
        .expect("video clip");
    assert_eq!(video.track_kind(), TrackKind::Video);
    assert!(video.uses_source());
    // Project equality includes `other`.
    let mut twin = project.clone();
    twin.other = BTreeMap::new();
    assert_ne!(project, twin);
}

#[test]
fn to_json_refuses_non_finite_numbers_instead_of_writing_null() {
    let base = sample();
    let mut bad = base.clone();
    bad.clips[0].start = f64::INFINITY;
    let error = bad.to_json().expect_err("infinity is refused");
    assert!(
        matches!(&error, EditError::BadDocument(detail) if detail.contains("start")),
        "{error}"
    );

    let mut bad = base.clone();
    bad.fps = f64::NAN;
    assert!(matches!(bad.to_json(), Err(EditError::BadDocument(_))));

    let mut bad = base.clone();
    bad.markers.as_mut().expect("markers")[0].time = f64::NEG_INFINITY;
    assert!(matches!(bad.to_json(), Err(EditError::BadDocument(_))));

    let mut bad = base.clone();
    bad.audio_tracks[0].gain_db = f64::NAN;
    assert!(matches!(bad.to_json(), Err(EditError::BadDocument(_))));
}

#[test]
fn saving_a_non_finite_project_fails_without_writing_a_file() {
    let mut project = sample();
    project.clips[0].duration = f64::INFINITY;
    let path = tmp_file("non-finite.room");
    let _ = std::fs::remove_file(&path);
    let error = project
        .save(&path)
        .expect_err("non-finite project is refused");
    assert!(matches!(error, EditError::BadDocument(_)), "{error}");
    assert!(!path.exists(), "no file was written");
}

#[test]
fn loading_rejects_invalid_dimensions_rate_and_non_finite_numbers() {
    let base = r#"{"version":1,"project":{"width":640,"height":360,"fps":30}}"#;
    assert!(Project::from_json(base).is_ok(), "the baseline is valid");

    let cases: Vec<(String, &str)> = vec![
        (base.replace(r#""fps":30"#, r#""fps":0"#), "fps"),
        (base.replace(r#""fps":30"#, r#""fps":-30"#), "fps"),
        (base.replace(r#""width":640"#, r#""width":0"#), "frame size"),
        (base.replace(r#""height":360"#, r#""height":0"#), "frame size"),
        (
            base.replace(
                r#""fps":30"#,
                r#""fps":30,"clips":[{"id":"AAAAAAAA-0000-4000-8000-000000000001","trackID":"AAAAAAAA-0000-4000-8000-000000000002","kind":"video","start":1e400,"duration":1}]"#,
            ),
            "out of range",
        ),
        (
            base.replace(
                r#""fps":30"#,
                r#""fps":30,"videoTracks":[{"id":"AAAAAAAA-0000-4000-8000-000000000003","kind":"video","gainDB":1e400}]"#,
            ),
            "out of range",
        ),
    ];
    for (json, needle) in cases {
        let error = Project::from_json(&json).expect_err("invalid document is refused");
        assert!(
            matches!(&error, EditError::BadDocument(detail) if detail.contains(needle)),
            "{needle}: {error}"
        );
    }
}

#[test]
fn caption_fixes_read_both_swift_pair_arrays_and_objects() {
    // Swift's JSONEncoder writes a UUID-keyed dictionary as an unkeyed
    // alternating key/value array; hand-written files use an object.
    let base = r#"{"version":1,"project":{"clips":[],"captionFixes":PAYLOAD}}"#;
    let pair = r#"["BBBBBBBB-B000-4000-8000-000000000001",[{"start":1.5,"text":"hi"}]]"#;
    let object = r#"{"BBBBBBBB-B000-4000-8000-000000000001":[{"start":1.5,"text":"hi"}]}"#;
    let from_pair = Project::from_json(&base.replace("PAYLOAD", pair)).expect("pair array reads");
    let from_object =
        Project::from_json(&base.replace("PAYLOAD", object)).expect("object map reads");
    assert_eq!(from_pair.caption_fixes, from_object.caption_fixes);
    let fixes = from_pair.caption_fixes.as_ref().expect("fixes");
    let list = fixes.values().next().expect("one file");
    assert_eq!(list[0].start, 1.5);
    assert_eq!(list[0].text, "hi");
    // Writing emits the alternating array form the original reads back.
    let saved: serde_json::Value =
        serde_json::from_str(&from_pair.to_json().expect("json")).expect("json");
    let written = &saved["project"]["captionFixes"];
    assert!(
        written.is_array(),
        "written as Swift's alternating array: {written}"
    );
    assert_eq!(
        written[0], "BBBBBBBB-B000-4000-8000-000000000001",
        "uppercase uuid key"
    );
    let reread = Project::from_json(&from_pair.to_json().expect("json")).expect("re-read");
    assert_eq!(reread, from_pair, "round trip is lossless");
}
