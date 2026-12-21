//! The settings file: defaults, reading, writing, hot reload, damaged
//! files, unknown keys and the atomic write, through the public API.

#![allow(clippy::bool_assert_comparison)]

mod support;

use std::fs;
use std::time::Duration;

use editroom_settings::{Kind, Origin, Settings, SettingsError, Status, Value, keys};
use serde_json::json;
use support::{Scratch, json, list, modified, read, set_modified, write};

const THEME: &str = keys::app::THEME;
const SNAPPING: &str = keys::app::SNAPPING;
const REMOTE: &str = keys::magic::REMOTE_ENABLED;
const TIMEOUT: &str = keys::magic::TIMEOUT_SECONDS;

fn is_corrupt(result: editroom_settings::Result<()>) -> SettingsError {
    match result {
        Err(error @ SettingsError::Corrupt { .. }) => error,
        other => panic!("expected a Corrupt error, got {other:?}"),
    }
}

#[test]
fn a_missing_file_means_the_defaults_and_creates_nothing() {
    let scratch = Scratch::new("missing");
    let path = scratch.settings_path();
    let settings = Settings::load_from(&path);
    assert_eq!(settings.status(), Status::Missing);
    assert_eq!(settings.last_error(), None);
    assert_eq!(settings.stamp(), editroom_settings::Stamp::default());
    assert_eq!(settings.file_path(), path.as_path());
    assert!(!path.exists(), "reading never creates the file");

    assert_eq!(settings.get(REMOTE), Value::Bool(false));
    assert_eq!(settings.get(TIMEOUT), Value::U64(120));
    assert_eq!(settings.get(THEME), Value::String("dark".to_string()));
    assert_eq!(settings.bool(keys::app::SNAPPING), true);
    assert_eq!(settings.bool(keys::app::AUDIO_SCRUBBING), false);
    assert_eq!(settings.u64(keys::mcp::PORT), 47920);
    assert_eq!(settings.string(keys::magic::BASE_URL), "");
    for key in keys::all() {
        assert_eq!(settings.get(key.name), key.default, "{}", key.name);
        assert_eq!(settings.origin(key.name), Origin::Default, "{}", key.name);
    }
    // A key this version does not know has no value.
    assert_eq!(settings.get("future.key"), Value::Null);
    assert_eq!(settings.origin("future.key"), Origin::Default);
    // The typed readers answer for keys of their own type, and fall back
    // (false / "" / 0) for keys of another type.
    assert_eq!(settings.f64(keys::app::THEME), 0.0);
    assert_eq!(settings.u64(THEME), 0);
}

#[test]
fn a_written_file_is_read_with_its_values_and_their_origin() {
    let scratch = Scratch::new("read");
    let path = scratch.settings_path();
    write(
        &path,
        "{\n  \"app.theme\": \"dark\",\n  \"magic.remoteEnabled\": true,\n  \"magic.timeoutSeconds\": 30\n}\n",
    );
    let settings = Settings::load_from(&path);
    assert_eq!(settings.status(), Status::Loaded);
    assert_eq!(settings.last_error(), None);
    assert_eq!(settings.string(THEME), "dark");
    assert_eq!(settings.origin(THEME), Origin::File);
    assert!(settings.bool(REMOTE));
    assert_eq!(settings.origin(REMOTE), Origin::File);
    assert_eq!(settings.u64(TIMEOUT), 30);
    // A key the file does not mention stays at its default.
    assert_eq!(settings.bool(SNAPPING), true);
    assert_eq!(settings.origin(SNAPPING), Origin::Default);
    assert!(
        settings.stamp() > editroom_settings::Stamp::default(),
        "a loaded file moves the stamp"
    );
}

#[test]
fn set_creates_the_file_and_its_folder_and_keeps_what_it_did_not_write() {
    let scratch = Scratch::new("set");
    let path = scratch
        .path()
        .join("Library/Application Support/editroom/settings.json");
    write(
        &path,
        r#"{"another.unknown": 5, "app.theme": "dark", "future.key": {"nested": [1, 2]}}"#,
    );
    let settings = Settings::load_from(&path);
    let before = settings.stamp();

    settings.set(SNAPPING, false).expect("set");
    assert_eq!(
        json(&path),
        json!({
            "another.unknown": 5,
            "app.theme": "dark",
            "app.snapping": false,
            "future.key": {"nested": [1, 2]}
        }),
        "the unknown keys are kept as they were"
    );
    // The new value is in effect at once, without waiting for the clock.
    assert_eq!(settings.get(SNAPPING), Value::Bool(false));
    assert_eq!(settings.origin(SNAPPING), Origin::File);
    assert_eq!(settings.string(THEME), "dark");
    assert!(settings.stamp() > before, "a write moves the stamp");

    // A second write keeps the first one.
    settings.set(THEME, "light").expect("set again");
    assert_eq!(settings.bool(SNAPPING), false);
    assert_eq!(settings.string(THEME), "light");
    assert_eq!(json(&path)["app.snapping"], json!(false));

    // An unknown key's scalar value is visible; its object stays in the file only.
    let snapshot = settings.snapshot();
    assert_eq!(snapshot.get("another.unknown"), Value::U64(5));
    assert_eq!(snapshot.origin("another.unknown"), Origin::File);
    assert_eq!(snapshot.get("future.key"), Value::Null);
    assert_eq!(json(&path)["future.key"], json!({"nested": [1, 2]}));

    // Setting the default value explicitly still writes the key.
    settings.set(SNAPPING, true).expect("set default");
    assert_eq!(json(&path)["app.snapping"], json!(true));
}

#[test]
fn set_creates_a_missing_file_as_pretty_json() {
    let scratch = Scratch::new("set-missing");
    let path = scratch.path().join("a/b/settings.json");
    let settings = Settings::load_from(&path);
    assert_eq!(settings.status(), Status::Missing);
    settings.set(SNAPPING, false).expect("set");
    assert_eq!(settings.status(), Status::Loaded);
    assert_eq!(read(&path), "{\n  \"app.snapping\": false\n}\n");
    // Every scalar type round-trips through the file.
    settings.set(keys::mcp::PORT, 47920u64).expect("port");
    settings.set(keys::app::THEME, "amber").expect("theme");
    assert_eq!(
        json(&path),
        json!({"app.snapping": false, "app.theme": "amber", "mcp.port": 47920})
    );
    let again = Settings::load_from(&path);
    assert_eq!(again.u64(keys::mcp::PORT), 47920);
    assert_eq!(again.string(keys::app::THEME), "amber");
}

#[test]
fn reset_removes_the_key_so_its_default_applies() {
    let scratch = Scratch::new("reset");
    let path = scratch.settings_path();
    write(&path, r#"{"app.snapping": false, "app.theme": "dark"}"#);
    let settings = Settings::load_from(&path);
    settings.reset(SNAPPING).expect("reset");
    assert_eq!(json(&path), json!({"app.theme": "dark"}));
    assert_eq!(settings.bool(SNAPPING), true);
    assert_eq!(settings.origin(SNAPPING), Origin::Default);
    // Resetting a key the file does not hold writes nothing.
    let before = modified(&path);
    settings.reset(keys::app::SKIMMING).expect("reset absent");
    assert_eq!(modified(&path), before);
    assert_eq!(json(&path), json!({"app.theme": "dark"}));
    // A key this version does not know is never removed by it.
    write(&path, r#"{"future.key": {"nested": 1}}"#);
    let settings = Settings::load_from(&path);
    assert!(matches!(
        settings.reset("future.key"),
        Err(SettingsError::UnknownKey { key }) if key == "future.key"
    ));
    assert_eq!(json(&path), json!({"future.key": {"nested": 1}}));
}

#[test]
fn refused_writes_leave_the_file_and_the_values_as_they_were() {
    let scratch = Scratch::new("refused");
    let path = scratch.settings_path();
    write(&path, r#"{"app.theme": "dark"}"#);
    let before = read(&path);
    let settings = Settings::load_from(&path);
    let stamp = settings.stamp();

    let unknown = settings
        .set("plugin.enabled", true)
        .expect_err("unknown key");
    assert_eq!(
        unknown,
        SettingsError::UnknownKey {
            key: "plugin.enabled".to_string()
        }
    );
    let mismatch = settings
        .set(THEME, true)
        .expect_err("a bool is not a theme");
    assert_eq!(
        mismatch,
        SettingsError::TypeMismatch {
            key: THEME.to_string(),
            expected: Kind::String,
            found: Kind::Bool
        }
    );
    assert!(matches!(
        settings.set(keys::mcp::PORT, 1.5f64),
        Err(SettingsError::TypeMismatch {
            expected: Kind::U64,
            found: Kind::F64,
            ..
        })
    ));
    assert!(matches!(
        settings.set(SNAPPING, Value::Null),
        Err(SettingsError::InvalidValue { .. })
    ));

    assert_eq!(
        read(&path),
        before,
        "a refused write does not touch the file"
    );
    assert_eq!(
        settings.stamp(),
        stamp,
        "a refused write changes nothing in effect"
    );
    assert_eq!(settings.string(THEME), "dark");
    assert_eq!(settings.status(), Status::Loaded);
    assert_eq!(
        settings.last_error(),
        None,
        "a refused write is not a file problem"
    );
    assert_eq!(list(scratch.path()), vec!["settings.json".to_string()]);
}

#[test]
fn a_changed_file_takes_effect_at_the_next_read() {
    let scratch = Scratch::new("hot-reload");
    let path = scratch.settings_path();
    let settings = Settings::load_from(&path);
    let start = settings.stamp();

    write(&path, r#"{"app.theme": "dark"}"#);
    assert_eq!(settings.status(), Status::Loaded);
    assert_eq!(settings.string(THEME), "dark");
    assert!(settings.stamp() > start, "a new file moves the stamp");
    let dark = settings.stamp();

    // Same size, another value: the new modification time is what makes
    // the file being read again.
    write(&path, r#"{"app.theme": "lite"}"#);
    set_modified(&path, modified(&path) + Duration::from_secs(2));
    assert_eq!(settings.string(THEME), "lite");
    assert!(settings.stamp() > dark, "changed values move the stamp");
    let lite = settings.stamp();

    // The same values written again: read, and nothing counts as changed.
    write(&path, r#"{"app.theme": "lite"}"#);
    set_modified(&path, modified(&path) + Duration::from_secs(4));
    assert_eq!(settings.string(THEME), "lite");
    assert_eq!(settings.stamp(), lite, "unchanged values keep the stamp");

    // Removing the file returns every key to its default.
    fs::remove_file(&path).expect("remove");
    assert_eq!(settings.status(), Status::Missing);
    assert_eq!(settings.string(THEME), "dark");
    assert_eq!(settings.origin(THEME), Origin::Default);
    assert!(settings.stamp() > lite);

    // A key the user turns on by hand is honoured by the next process, and
    // by this one without a restart.
    write(&path, r#"{"magic.remoteEnabled": true}"#);
    assert!(settings.bool(REMOTE));
}

#[test]
fn an_edit_with_the_same_size_and_time_is_only_seen_after_the_next_change() {
    // Known limit of comparing (modification time, size): an editor that
    // rewrites a file with as many bytes within the same timestamp is not
    // noticed until the file changes again. Writers in this process are
    // not affected (they update the cache themselves).
    let scratch = Scratch::new("same-stamp");
    let path = scratch.settings_path();
    write(&path, r#"{"app.theme": "dark"}"#);
    let settings = Settings::load_from(&path);
    let first = modified(&path);
    assert_eq!(settings.string(THEME), "dark");

    write(&path, r#"{"app.theme": "lite"}"#);
    set_modified(&path, first);
    assert_eq!(settings.string(THEME), "dark");

    set_modified(&path, first + Duration::from_secs(1));
    assert_eq!(settings.string(THEME), "lite");
}

#[test]
fn a_damaged_file_means_the_defaults_is_reported_and_is_never_overwritten() {
    let scratch = Scratch::new("corrupt");
    let path = scratch.settings_path();
    write(&path, "{not json");
    let settings = Settings::load_from(&path);
    assert_eq!(settings.status(), Status::Corrupt);
    let error = settings.last_error().expect("the damage is reported");
    assert!(matches!(error, SettingsError::Corrupt { .. }), "{error:?}");
    assert!(
        error.to_string().contains(&path.display().to_string()),
        "{error}"
    );
    assert!(
        error.to_string().contains("default settings are in use"),
        "{error}"
    );
    assert_eq!(settings.bool(SNAPPING), true, "the defaults are in effect");
    assert_eq!(settings.string(THEME), "dark");

    let error = is_corrupt(settings.set(SNAPPING, false));
    assert!(error.to_string().contains("was not changed"), "{error}");
    assert_eq!(
        read(&path),
        "{not json",
        "the damaged file is not overwritten"
    );
    is_corrupt(settings.reset(SNAPPING));
    assert_eq!(read(&path), "{not json");

    // Another damaged content is read again (and still refused).
    write(&path, "[1, 2, 3]");
    assert_eq!(settings.status(), Status::Corrupt);
    assert!(
        settings
            .last_error()
            .expect("reported")
            .to_string()
            .contains("not an object")
    );
    is_corrupt(settings.set(SNAPPING, false));

    // Once it is fixed the values load, the problem clears and writes work.
    write(&path, r#"{"app.snapping": false}"#);
    assert_eq!(settings.status(), Status::Loaded);
    assert_eq!(settings.last_error(), None);
    assert_eq!(settings.bool(SNAPPING), false);
    settings.set(THEME, "dark").expect("writes work again");
    assert_eq!(
        json(&path),
        json!({"app.snapping": false, "app.theme": "dark"})
    );
}

#[test]
fn a_file_that_is_not_an_object_or_too_large_is_damaged() {
    let scratch = Scratch::new("not-object");
    let path = scratch.settings_path();
    for text in ["\"text\"", "42", "null", "{", "{\"a\": "] {
        write(&path, text);
        let settings = Settings::load_from(&path);
        assert_eq!(settings.status(), Status::Corrupt, "{text:?}");
        assert!(settings.last_error().is_some(), "{text:?}");
    }
    // Larger than the cap: refused before it is parsed.
    let huge = format!(
        "{{}}{}",
        " ".repeat(editroom_settings::MAX_FILE_BYTES as usize)
    );
    write(&path, &huge);
    let settings = Settings::load_from(&path);
    assert_eq!(settings.status(), Status::Corrupt);
    let error = settings.last_error().expect("reported");
    assert!(error.to_string().contains("larger"), "{error}");
    // Exactly at the cap is still read.
    write(
        &path,
        &format!(
            "{{}}{}",
            " ".repeat(editroom_settings::MAX_FILE_BYTES as usize - 2)
        ),
    );
    assert_eq!(Settings::load_from(&path).status(), Status::Loaded);
}

#[test]
fn an_empty_file_counts_as_missing_and_can_be_written() {
    let scratch = Scratch::new("empty");
    let path = scratch.settings_path();
    for text in ["", "  \n\t\n"] {
        write(&path, text);
        let settings = Settings::load_from(&path);
        assert_eq!(settings.status(), Status::Missing, "{text:?}");
        assert_eq!(settings.last_error(), None);
        assert_eq!(settings.bool(SNAPPING), true);
        settings
            .set(SNAPPING, false)
            .expect("an empty file is not in the way");
        assert_eq!(json(&path), json!({"app.snapping": false}));
    }
}

#[test]
fn a_key_with_another_type_falls_back_to_its_default_alone() {
    let scratch = Scratch::new("wrong-type");
    let path = scratch.settings_path();
    write(
        &path,
        r#"{"app.theme": "dark", "magic.remoteEnabled": "yes", "magic.timeoutSeconds": "soon", "mcp.port": -1}"#,
    );
    let settings = Settings::load_from(&path);
    assert_eq!(settings.status(), Status::Loaded);
    assert_eq!(settings.string(THEME), "dark");
    assert_eq!(settings.origin(THEME), Origin::File);
    assert_eq!(settings.bool(REMOTE), false);
    assert_eq!(settings.origin(REMOTE), Origin::Default);
    assert_eq!(settings.u64(TIMEOUT), 120);
    assert_eq!(settings.u64(keys::mcp::PORT), 47920);
    // Writing the key replaces the value of the wrong type.
    settings.set(TIMEOUT, 30u64).expect("set");
    assert_eq!(json(&path)["magic.timeoutSeconds"], json!(30));
    assert_eq!(
        json(&path)["mcp.port"],
        json!(-1),
        "untouched keys are kept"
    );
}

#[test]
fn whole_numbers_may_be_spelled_as_floats() {
    let scratch = Scratch::new("float-spelling");
    let path = scratch.settings_path();
    write(
        &path,
        r#"{"magic.timeoutSeconds": 30.0, "mcp.port": 1.2e4}"#,
    );
    let settings = Settings::load_from(&path);
    assert_eq!(settings.get(TIMEOUT), Value::U64(30));
    assert_eq!(settings.origin(TIMEOUT), Origin::File);
    assert_eq!(settings.u64(keys::mcp::PORT), 12000);
    // A fraction or a negative is not a whole number.
    write(&path, r#"{"mcp.port": 3.5}"#);
    assert_eq!(Settings::load_from(&path).u64(keys::mcp::PORT), 47920);
}

#[test]
fn an_atomic_write_leaves_no_temporary_file_and_no_partial_file() {
    let scratch = Scratch::new("atomic");
    let path = scratch.settings_path();
    let settings = Settings::load_from(&path);
    for index in 0..5u64 {
        settings
            .set(keys::mcp::PORT, 47920u64 + index)
            .expect("set");
        assert_eq!(list(scratch.path()), vec!["settings.json".to_string()]);
        assert_eq!(json(&path), json!({"mcp.port": 47920 + index}));
    }
}

#[cfg(unix)]
#[test]
fn a_failed_write_leaves_the_file_the_values_and_the_folder_as_they_were() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("write-fails");
    let path = scratch.settings_path();
    write(&path, r#"{"app.theme": "dark"}"#);
    let settings = Settings::load_from(&path);
    let stamp = settings.stamp();
    fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o555)).expect("read-only");
    let result = settings.set(SNAPPING, false);
    fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o755)).expect("writable again");
    let Err(error) = result else {
        eprintln!("skipping: the read-only folder could still be written (running as root?)");
        return;
    };
    assert!(
        matches!(
            error,
            SettingsError::Io {
                operation: "write",
                ..
            }
        ),
        "{error:?}"
    );
    assert!(error.to_string().contains("cannot write"), "{error}");
    assert_eq!(json(&path), json!({"app.theme": "dark"}));
    assert_eq!(
        list(scratch.path()),
        vec!["settings.json".to_string()],
        "no temporary file is left"
    );
    assert_eq!(settings.bool(SNAPPING), true);
    assert_eq!(
        settings.stamp(),
        stamp,
        "a failed write changes nothing in effect"
    );
    assert_eq!(settings.status(), Status::Loaded);
    assert_eq!(
        settings.last_error(),
        None,
        "a refused write is not reported as a file problem"
    );
    // Writable again: the same write goes through.
    settings.set(SNAPPING, false).expect("set");
    assert_eq!(
        json(&path),
        json!({"app.snapping": false, "app.theme": "dark"})
    );
}

#[cfg(unix)]
#[test]
fn an_unlookable_file_keeps_the_last_values_and_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("unreadable");
    let path = scratch.settings_path();
    write(&path, r#"{"app.theme": "dark"}"#);
    let settings = Settings::load_from(&path);
    assert_eq!(settings.string(THEME), "dark");
    // The folder can no longer be looked into.
    fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o000)).expect("closed");
    let seen = (
        settings.status(),
        settings.string(THEME),
        settings.last_error(),
        settings.set(THEME, "x").err(),
    );
    fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o755)).expect("open again");
    let (status, theme, error, refused) = seen;
    if error.is_none() {
        eprintln!("skipping: the closed folder could still be read (running as root?)");
        return;
    }
    assert_eq!(status, Status::Unreadable);
    assert_eq!(theme, "dark", "the last values read stay in effect");
    assert!(
        matches!(
            error,
            Some(SettingsError::Io {
                operation: "examine",
                ..
            })
        ),
        "{error:?}"
    );
    assert!(
        matches!(refused, Some(SettingsError::Io { .. })),
        "no write is attempted"
    );
    assert_eq!(json(&path), json!({"app.theme": "dark"}));
    // Open again: the next read looks again, no restart.
    assert_eq!(settings.status(), Status::Loaded);
    assert_eq!(settings.string(THEME), "dark");
    assert_eq!(settings.last_error(), None);
    write(&path, r#"{"app.theme": "lite"}"#);
    assert_eq!(settings.string(THEME), "lite");
}

#[test]
fn a_directory_in_place_of_the_file_is_reported_not_a_panic() {
    let scratch = Scratch::new("directory");
    let path = scratch.path().join("settings.json");
    fs::create_dir_all(path.join("inside")).expect("a directory where the file should be");
    let settings = Settings::load_from(&path);
    assert_ne!(settings.status(), Status::Loaded);
    assert!(settings.last_error().is_some());
    assert_eq!(settings.string(THEME), "dark");
    assert!(settings.set(THEME, "dark").is_err());
}

#[test]
fn snapshot_holds_every_key_at_one_instant() {
    let scratch = Scratch::new("snapshot");
    let path = scratch.settings_path();
    write(
        &path,
        r#"{"app.theme": "dark", "magic.remoteEnabled": true, "future.scalar": "kept", "future.object": {"a": 1}}"#,
    );
    let settings = Settings::load_from(&path);
    let snapshot = settings.snapshot();
    assert_eq!(snapshot.path, path);
    assert_eq!(snapshot.status, Status::Loaded);
    assert_eq!(snapshot.stamp, settings.stamp());
    assert_eq!(snapshot.error, None);
    // Every known key, plus the unknown scalars.
    assert_eq!(snapshot.values.len(), keys::all().len() + 1);
    for key in keys::all() {
        assert_eq!(
            snapshot.get(key.name),
            settings.get(key.name),
            "{}",
            key.name
        );
        assert_eq!(
            snapshot.origin(key.name),
            settings.origin(key.name),
            "{}",
            key.name
        );
    }
    assert_eq!(
        snapshot.from_file,
        ["app.theme", "future.scalar", "magic.remoteEnabled"]
            .into_iter()
            .map(String::from)
            .collect()
    );
    assert_eq!(snapshot.bool(REMOTE), true);
    assert_eq!(snapshot.string(THEME), "dark");
    assert_eq!(snapshot.u64(TIMEOUT), 120);
    assert_eq!(snapshot.f64(TIMEOUT), 120.0);
    assert_eq!(snapshot.origin("future.scalar"), Origin::File);
    assert_eq!(snapshot.get("absent.key"), Value::Null);
    assert_eq!(snapshot.origin("absent.key"), Origin::Default);
    assert_eq!(
        snapshot.to_json(),
        json!({
            "analysis.taggerArgs": "", "analysis.taggerCmd": "", "analysis.taggerUrl": "",
            "analysis.whisperArgs": "", "analysis.whisperBin": "", "analysis.whisperEnabled": true,
            "analysis.whisperModel": "",
            "analysis.taggerEnabled": true, "analysis.whisperFlavor": "", "analysis.whisperLanguage": "",
            "analysis.whisperTimeoutSecs": 300.0, "analysis.cacheDir": "",
            "app.audioScrubbing": false, "app.filmstrips": true, "app.skimming": true,
            "app.playFromSkimmer": true,
            "app.snapping": true, "app.theme": "dark", "app.language": "system",
            "app.mediaLayout": "thumbnails",
            "export.fcpxmlEnabled": false,
            "magic.allowInsecureHttp": false, "magic.baseUrl": "", "magic.historyEnabled": true,
            "magic.model": "", "magic.remoteEnabled": true, "magic.timeoutSeconds": 120,
            "mcp.allowDownload": false, "mcp.port": 47920,
            "future.scalar": "kept"
        })
    );
}

#[test]
fn load_uses_the_default_location_and_current_is_that_file() {
    // `load()` and `current()` resolve the default location: the same one
    // `Settings::path()` reports (the override when the test runner set it).
    let settings = Settings::load();
    assert_eq!(settings.file_path(), Settings::path().as_path());
    assert_eq!(Settings::current().file_path(), Settings::path().as_path());
    // Only read here: this may be the user's own settings file.
    let _ = settings.stamp();
}
