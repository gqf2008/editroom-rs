//! One test in its own binary, so the thread count it reads belongs to it
//! alone: dropping an editor ends every worker it started.

mod common;

use std::time::{Duration, Instant};

use common::{editor_with_sequence, fixtures};

/// Threads of this process, as the OS sees them (`ps -M` on macOS).
fn thread_count() -> usize {
    let pid = std::process::id().to_string();
    let output = std::process::Command::new("ps")
        .args(["-M", &pid])
        .output()
        .expect("ps runs");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .count()
        .saturating_sub(1)
}

#[test]
fn dropping_the_editor_ends_its_threads() {
    if !cfg!(target_os = "macos") {
        eprintln!("SKIPPED: thread listing is macOS's `ps -M`");
        return;
    }
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    // macOS Foundation lazily starts two process-wide threads the first time
    // a bookmark is made (imports make one for each file, see
    // editroom_media::bookmark); they are the platform's, not the editor's
    // workers, so pay that one-time cost before counting.
    let _ = editroom_media::bookmark::make("/");
    let before = thread_count();
    let mut editor = editor_with_sequence();
    let during = thread_count();
    assert!(
        during >= before + 3,
        "three workers were started: {before} → {during}"
    );
    // Give them work so they are not merely idle.
    for clip in editor
        .project()
        .clips
        .iter()
        .map(|clip| clip.id)
        .collect::<Vec<_>>()
    {
        editor.request_filmstrip(clip, 8, 48);
        editor.request_waveform(clip, 50);
    }
    editor.request_frame(1.0);
    let started = Instant::now();
    drop(editor);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "drop took {:?}",
        started.elapsed()
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    let after = loop {
        let count = thread_count();
        if count <= before || Instant::now() > deadline {
            break count;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(after, before, "no worker thread outlives the editor");
}
