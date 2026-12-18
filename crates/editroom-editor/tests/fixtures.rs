//! Fixture generation helpers: a failed command removes its partial output
//! so no incomplete media file can be mistaken for a fixture.

mod common;

use std::path::{Path, PathBuf};

#[cfg(unix)]
#[test]
fn a_failed_fixture_command_removes_its_partial_output() {
    let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let dir = PathBuf::from(base).join(format!(
        "editroom-editor-tests/fixture-failure-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let output = dir.join("partial.mp4");
    let _ = std::fs::remove_file(&output);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        common::run(
            Path::new("/bin/sh"),
            &["-c", "printf partial > \"$1\"; exit 1", "sh"],
            &output,
        );
    }));
    assert!(result.is_err(), "the failed command panics");
    assert!(
        !output.exists(),
        "no partial fixture is left under the final name"
    );
}

#[cfg(not(unix))]
#[test]
fn fixture_failure_cleanup_is_unix_only() {}
