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
///
/// The content goes to a private temporary file in the same folder, is made
/// executable there and is then renamed over `path` atomically. Writing the
/// final path in place could leave it visible to an exec while still open
/// for writing, which the kernel rejects with `ETXTBSY` ("Text file busy");
/// on virtiofs (Linux containers) the window is wide enough to fail the
/// tagger tests now and then.
#[cfg(unix)]
pub fn shell_script(path: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("script");
    let temp = parent.join(format!(
        ".{name}.tmp-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    {
        use std::io::Write as _;
        let mut file = std::fs::File::create(&temp).expect("script temp creates");
        file.write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
            .expect("script writes");
    }
    let mut permissions = std::fs::metadata(&temp)
        .expect("script metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&temp, permissions).expect("script chmod");
    std::fs::rename(&temp, path).expect("script rename");
    path.to_path_buf()
}

/// Counts how many lines a fake CLI appended to its counter file.
#[cfg(unix)]
pub fn call_count(counter: &Path) -> usize {
    std::fs::read_to_string(counter)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

// ---- cancellation-test helpers (issue 15) --------------------------------

/// A fake CLI that records its own PID and a blocking `sleep 60`
/// grandchild's PID in `pid_file`, then waits (never finishes inside a
/// test): cancellation must kill the whole process group.
#[cfg(unix)]
pub fn blocking_cli(path: &Path, pid_file: &Path) -> PathBuf {
    let body = format!(
        "echo $$ > \"{pids}\"\nsleep 60 &\necho $! >> \"{pids}\"\nwait",
        pids = pid_file.display()
    );
    shell_script(path, &body)
}

/// PIDs written so far by a [`blocking_cli`] script.
#[cfg(unix)]
pub fn written_pids(pid_file: &Path) -> Vec<u32> {
    std::fs::read_to_string(pid_file)
        .map(|text| {
            text.lines()
                .filter_map(|line| line.trim().parse::<u32>().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Waits up to `budget` for the fake CLI to have written its own PID and its
/// grandchild's PID (so the whole group is running before a cancel).
#[cfg(unix)]
pub fn wait_for_pids(pid_file: &Path, budget: std::time::Duration) -> Vec<u32> {
    let started = std::time::Instant::now();
    loop {
        let pids = written_pids(pid_file);
        if pids.len() >= 2 {
            return pids;
        }
        assert!(
            started.elapsed() < budget,
            "the fake CLI did not start within {budget:?} (pids: {pids:?})"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Whether a PID is still alive (`kill -0` exits 0). A reaped process fails
/// with ESRCH; a zombie (not yet reaped) still answers `kill -0`, so the
/// poll in [`assert_pids_gone`] doubles as the "no zombie" check.
#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Asserts every PID is gone within `budget` (the process-group kill leaves
/// no grandchild behind; the killed child is reaped by `run_command`).
#[cfg(unix)]
pub fn assert_pids_gone(pids: &[u32], budget: std::time::Duration) {
    let started = std::time::Instant::now();
    loop {
        let alive: Vec<u32> = pids.iter().copied().filter(|pid| pid_alive(*pid)).collect();
        if alive.is_empty() {
            return;
        }
        assert!(
            started.elapsed() < budget,
            "processes {alive:?} still alive {budget:?} after cancel"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
