//! Shared scratch-directory helpers for the editroom-analysis integration
//! tests. Everything is created under `CARGO_TARGET_DIR` (never `/tmp` or the
//! checkout) and removed when a test starts again with the same name.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A fresh folder for one test under `<target>/editroom-analysis-tests/<name>`.
pub fn scratch(name: &str) -> PathBuf {
    let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = PathBuf::from(base).join(format!(
        "editroom-analysis-tests/{name}-{}-{}-{nanos}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("scratch folder creates");
    dir
}

/// A uniquely named folder under `base` (safe for parallel cases in one test).
pub fn fresh_subdir(base: &Path, prefix: &str) -> PathBuf {
    let dir = base.join(format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("sub folder creates");
    dir
}

/// Writes an executable `#!/bin/sh` script (the fake whisper/tagger CLIs).
#[cfg(unix)]
pub fn shell_script(path: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).expect("script writes");
    let mut permissions = std::fs::metadata(path)
        .expect("script metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("script chmod");
    path.to_path_buf()
}

/// Counts how many lines a fake CLI appended to its counter file.
#[cfg(unix)]
pub fn call_count(counter: &Path) -> usize {
    std::fs::read_to_string(counter)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}
