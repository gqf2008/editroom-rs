//! The playback wrapper: it surfaces the media engine's error instead of
//! hiding it behind a skeleton placeholder, and keeps its options.

mod common;

use editroom_editor::playback::Playback;
use editroom_editor::{Editor, EditorError, PlayerOptions, PlayerStats, VideoBackend};

#[test]
fn playback_reports_the_player_error_or_runs_the_live_engine() {
    let editor = Editor::empty();
    let options = PlayerOptions::default();
    // These types are re-exported from the crate root for shell callers.
    let _: fn() -> PlayerStats = PlayerStats::default;
    let _ = VideoBackend::Software;
    match Playback::open(editor.project(), options) {
        Ok(mut playback) => {
            assert_eq!(playback.options(), options);
            playback
                .sync_timeline(editor.project())
                .expect("a live player syncs the timeline");
            playback.pause();
            playback.seek(std::time::Duration::ZERO);
            let _ = playback.position();
            let _ = playback.is_playing();
            let _ = playback.frame();
            let _ = playback.revision();
            let _ = playback.stats();
            let _ = playback.backend();
        }
        Err(error) => {
            // On a branch whose media engine is still the step-1 stub the
            // error is the engine's own; it must not be replaced with a
            // generic "Playback::..." unimplemented message.
            assert!(
                matches!(error, EditorError::Media(_)),
                "the player's own error is kept: {error}"
            );
            assert!(
                !error.to_string().contains("Playback::"),
                "not the old skeleton placeholder: {error}"
            );
        }
    }
}
