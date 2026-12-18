//! Many readers at once, the one process-wide instance, and the test/CI
//! location override read from the environment.

#![allow(clippy::bool_assert_comparison)]

mod support;

use std::path::PathBuf;
use std::process::Command;
use std::sync::Barrier;
use std::thread;

use editroom_settings::{Origin, Settings, Status, Value, keys, path};
use support::{Scratch, json, write};

#[test]
fn many_threads_read_while_one_writes() {
    const READERS: usize = 8;
    const ROUNDS: usize = 400;
    let scratch = Scratch::new("threads");
    let path = scratch.settings_path();
    write(&path, r#"{"app.theme": "dark", "future.key": [1, 2, 3]}"#);
    let settings = Settings::load_from(&path);
    let barrier = Barrier::new(READERS + 1);
    thread::scope(|scope| {
        let workers: Vec<_> = (0..READERS)
            .map(|reader| {
                let settings = &settings;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for round in 0..ROUNDS {
                        // Every reader asks for the same keys the writer flips,
                        // through each reader; a reader never sees anything but
                        // the declared type of a key.
                        // The writer flips this key, so the value may be
                        // either — but always a bool, never a torn read.
                        let snapping = settings.bool(keys::app::SNAPPING);
                        let _ = snapping;
                        assert!(
                            matches!(settings.get(keys::app::SNAPPING), Value::Bool(_)),
                            "reader {reader} round {round}"
                        );
                        assert_eq!(settings.string(keys::app::THEME), "dark");
                        assert_eq!(settings.origin(keys::app::THEME), Origin::File);
                        assert_eq!(settings.get("future.key"), Value::Null);
                        let snapshot = settings.snapshot();
                        assert_eq!(
                            snapshot.get(keys::app::THEME),
                            Value::String("dark".to_string())
                        );
                        assert_eq!(snapshot.status, Status::Loaded);
                        assert!(settings.stamp() >= editroom_settings::Stamp::default());
                    }
                })
            })
            .collect();
        barrier.wait();
        for round in 0..ROUNDS {
            settings
                .set(keys::app::SNAPPING, round.is_multiple_of(2))
                .expect("set");
        }
        for worker in workers {
            worker.join().expect("a reader panicked");
        }
    });
    assert_eq!(json(&path)["app.theme"], serde_json::json!("dark"));
    assert_eq!(json(&path)["future.key"], serde_json::json!([1, 2, 3]));
    assert_eq!(
        settings.bool(keys::app::SNAPPING),
        (ROUNDS - 1).is_multiple_of(2)
    );
}

#[test]
fn current_is_one_instance_for_the_whole_process() {
    let first = Settings::current();
    let workers: Vec<_> = (0..4)
        .map(|_| thread::spawn(|| std::ptr::eq(first, Settings::current())))
        .collect();
    for worker in workers {
        assert!(
            worker.join().expect("thread"),
            "every thread gets the same instance"
        );
    }
    assert_eq!(first.file_path(), Settings::path());
    // Read only: with no override set this may be the user's own file.
    let _ = first.status();
    assert!(matches!(first.get(keys::app::SNAPPING), Value::Bool(_)));
}

/// Runs for real only in the child process the test below starts.
#[test]
fn path_override_child_process() {
    let Some(expected) = std::env::var_os(path::PATH_OVERRIDE_ENV) else {
        return;
    };
    assert_eq!(Settings::path(), PathBuf::from(&expected));
    println!("SETTINGS_PATH={}", Settings::path().display());
}

#[test]
fn path_override_is_read_from_the_environment_of_the_new_process() {
    let scratch = Scratch::new("override");
    let expected = scratch.path().join("elsewhere/settings.json");
    let exe = std::env::current_exe().expect("the test binary");
    let output = Command::new(exe)
        .args(["--exact", "path_override_child_process", "--nocapture"])
        .env(path::PATH_OVERRIDE_ENV, &expected)
        .output()
        .expect("start the child test process");
    assert!(
        output.status.success(),
        "child: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("SETTINGS_PATH={}", expected.display())),
        "{stdout}"
    );
    // Without the override the platform's own place is used (this process).
    if std::env::var_os(path::PATH_OVERRIDE_ENV).is_none() {
        assert_ne!(Settings::path(), expected);
    }
}
