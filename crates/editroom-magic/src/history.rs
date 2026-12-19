//! The last 20 prompts sent with Magic, newest first, each once
//! (`Magic/MagicHistory.swift`), written to a user-level file.
//!
//! The file holds only the prompt text, which tab/provider it came from and
//! a timestamp — never an API key, endpoint credential or project content.
//! Its path is configurable:
//!
//! 1. `$EDITROOM_MAGIC_HISTORY` when set;
//! 2. on Windows: `%LOCALAPPDATA%\editroom\magic-history.json` when
//!    `%LOCALAPPDATA%` is set; elsewhere `$XDG_STATE_HOME/editroom/magic-history.json`
//!    when `$XDG_STATE_HOME` is set;
//! 3. `~/Library/Application Support/editroom/magic-history.json` on macOS,
//!    `~/.local/state/editroom/magic-history.json` elsewhere (with the home
//!    directory from [`home_dir`]: `$HOME` on Unix, `%USERPROFILE%` on Windows);
//! 4. `./editroom-magic-history.json` when no home directory is known.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{MagicError, Result};

/// How many prompts are kept.
pub const HISTORY_LIMIT: usize = 20;

/// One prompt that was sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MagicHistoryEntry {
    pub text: String,
    /// The tab/provider it was sent from ("local", "openai-compat", …).
    pub tab: String,
    /// Unix seconds (UTC) when it was sent.
    pub date: u64,
}

/// The prompt history: newest first, at most [`HISTORY_LIMIT`] entries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MagicHistory {
    #[serde(default)]
    pub entries: Vec<MagicHistoryEntry>,
}

/// The application's folder inside the platform's state folder.
const STATE_APP_DIR: &str = "editroom";
/// The history file's name.
const STATE_FILE_NAME: &str = "magic-history.json";

/// The user's home directory: `$HOME` on Unix and macOS; on Windows
/// `%USERPROFILE%` (where `HOME` is usually unset) falling back to `$HOME`.
/// Empty values count as unset.
///
/// Shared by the tilde expansion of `editroom-mcp` and the app's default
/// export folder. `editroom-settings`' `path.rs` resolves the same home for
/// the settings file but keeps it private; exposing one home lookup from a
/// common crate is the follow-up once a route owns that file.
pub fn home_dir() -> Option<PathBuf> {
    pick_home(
        std::env::var_os("HOME"),
        std::env::var_os("USERPROFILE"),
        cfg!(windows),
    )
}

fn non_empty(value: Option<OsString>) -> Option<OsString> {
    value.filter(|value| !value.is_empty())
}

/// Pure core of [`home_dir`]: on Windows `%USERPROFILE%` wins, elsewhere
/// only `$HOME` counts.
fn pick_home(
    home: Option<OsString>,
    userprofile: Option<OsString>,
    windows: bool,
) -> Option<PathBuf> {
    if windows {
        non_empty(userprofile)
            .or_else(|| non_empty(home))
            .map(PathBuf::from)
    } else {
        non_empty(home).map(PathBuf::from)
    }
}

/// Pure core of [`MagicHistory::default_path`] after the override: the
/// platform's state folder for the history file.
fn default_path_from(
    xdg_state_home: Option<OsString>,
    local_app_data: Option<OsString>,
    home: Option<PathBuf>,
    windows: bool,
    macos: bool,
) -> PathBuf {
    if windows {
        if let Some(dir) = non_empty(local_app_data) {
            return PathBuf::from(dir).join(STATE_APP_DIR).join(STATE_FILE_NAME);
        }
    } else if let Some(state) = non_empty(xdg_state_home) {
        return PathBuf::from(state)
            .join(STATE_APP_DIR)
            .join(STATE_FILE_NAME);
    }
    if let Some(home) = home {
        if macos && !windows {
            return home
                .join("Library")
                .join("Application Support")
                .join(STATE_APP_DIR)
                .join(STATE_FILE_NAME);
        }
        return home
            .join(".local")
            .join("state")
            .join(STATE_APP_DIR)
            .join(STATE_FILE_NAME);
    }
    PathBuf::from("editroom-magic-history.json")
}

impl MagicHistory {
    /// An empty history.
    pub fn new() -> MagicHistory {
        MagicHistory::default()
    }

    /// The default history file for this user/environment.
    pub fn default_path() -> PathBuf {
        if let Some(path) = non_empty(std::env::var_os("EDITROOM_MAGIC_HISTORY")) {
            return PathBuf::from(path);
        }
        default_path_from(
            std::env::var_os("XDG_STATE_HOME"),
            std::env::var_os("LOCALAPPDATA"),
            home_dir(),
            cfg!(windows),
            cfg!(target_os = "macos"),
        )
    }

    /// Reads the history from `path`. A missing file is an empty history;
    /// an unreadable or invalid file is an error.
    pub fn load(path: &Path) -> Result<MagicHistory> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|error| {
                MagicError::History(format!(
                    "{} is not a magic history file: {error}",
                    path.display()
                ))
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(MagicHistory::new()),
            Err(error) => Err(MagicError::History(format!(
                "cannot read {}: {error}",
                path.display()
            ))),
        }
    }

    /// Writes the history to `path` (creating its folder), atomically.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| {
                MagicError::History(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|error| {
            MagicError::History(format!("cannot serialize the history: {error}"))
        })?;
        let scratch = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let written = (|| -> std::io::Result<()> {
            let mut file = std::fs::File::create(&scratch)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&scratch, path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&scratch);
        }
        written.map_err(|error| {
            MagicError::History(format!("cannot write {}: {error}", path.display()))
        })
    }

    /// Adds a prompt to the top of the list: whitespace-trimmed, empty
    /// prompts ignored, a repeated prompt moved to the top, the list capped
    /// at [`HISTORY_LIMIT`] (`MagicHistory.adding`). Returns `false` when the
    /// prompt was empty and nothing changed.
    pub fn add(&mut self, text: &str, tab: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        self.entries.retain(|entry| entry.text != text);
        let date = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        self.entries.insert(
            0,
            MagicHistoryEntry {
                text: text.to_string(),
                tab: tab.to_string(),
                date,
            },
        );
        self.entries.truncate(HISTORY_LIMIT);
        true
    }

    /// Loads the history at `path`, adds `text`, and writes it back.
    pub fn record(path: &Path, text: &str, tab: &str) -> Result<MagicHistory> {
        let mut history = MagicHistory::load(path)?;
        if history.add(text, tab) {
            history.save(path)?;
        }
        Ok(history)
    }

    /// The prompt texts, newest first.
    pub fn texts(&self) -> Vec<&str> {
        self.entries
            .iter()
            .map(|entry| entry.text.as_str())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-magic-tests"));
        let dir = base.join("editroom-magic-history-tests").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir.join("history.json")
    }

    #[test]
    fn adding_puts_the_prompt_first_once_and_caps_at_20() {
        let mut history = MagicHistory::new();
        assert!(!history.add("   ", "local"));
        assert!(history.add("first", "local"));
        assert!(history.add("second", "local"));
        assert!(history.add("first", "local"));
        assert_eq!(history.texts(), vec!["first", "second"]);
        for i in 0..30 {
            history.add(&format!("prompt {i}"), "local");
        }
        assert_eq!(history.entries.len(), HISTORY_LIMIT);
        assert_eq!(history.entries[0].text, "prompt 29");
        assert_eq!(history.entries.last().expect("oldest").text, "prompt 10");
    }

    #[test]
    fn a_history_round_trips_through_a_file() {
        let path = scratch("roundtrip");
        let history = MagicHistory::record(&path, "cut to 10 seconds", "local").expect("record");
        assert_eq!(history.texts(), vec!["cut to 10 seconds"]);
        let loaded = MagicHistory::load(&path).expect("load");
        assert_eq!(loaded, history);
        assert_eq!(loaded.entries[0].tab, "local");
        assert!(loaded.entries[0].date > 0);
        // A missing file is an empty history, not an error.
        let missing = MagicHistory::load(&path.with_file_name("nope.json")).expect("missing ok");
        assert!(missing.entries.is_empty());
    }

    #[test]
    fn a_corrupt_history_file_is_reported() {
        let path = scratch("corrupt");
        std::fs::write(&path, "{not json").expect("write");
        let error = MagicHistory::load(&path).expect_err("corrupt");
        assert!(matches!(error, MagicError::History(_)));
    }

    #[test]
    fn the_default_path_honours_the_override() {
        // The override is read from the environment; this only checks the
        // shape of the answer for the current environment.
        let path = MagicHistory::default_path();
        assert!(path.file_name().is_some());
    }

    fn text(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn the_state_folder_follows_the_platform() {
        let os = |s: &str| Some(OsString::from(s));
        let home = || Some(PathBuf::from("HOME"));
        // Windows: %LOCALAPPDATA% first, then the home folder.
        assert_eq!(
            text(&default_path_from(None, os("APP"), home(), true, false)),
            "APP/editroom/magic-history.json"
        );
        assert_eq!(
            text(&default_path_from(None, None, home(), true, false)),
            "HOME/.local/state/editroom/magic-history.json"
        );
        // Windows ignores XDG_STATE_HOME (an XDG variable has no meaning there).
        assert_eq!(
            text(&default_path_from(
                os("XDG"),
                os("APP"),
                home(),
                true,
                false
            )),
            "APP/editroom/magic-history.json"
        );
        // Unix: XDG_STATE_HOME first, then ~/.local/state.
        assert_eq!(
            text(&default_path_from(os("XDG"), None, home(), false, false)),
            "XDG/editroom/magic-history.json"
        );
        assert_eq!(
            text(&default_path_from(None, None, home(), false, false)),
            "HOME/.local/state/editroom/magic-history.json"
        );
        // macOS uses Application Support for the ~/ fallback.
        assert_eq!(
            text(&default_path_from(None, None, home(), false, true)),
            "HOME/Library/Application Support/editroom/magic-history.json"
        );
        assert_eq!(
            text(&default_path_from(os("XDG"), None, home(), false, true)),
            "XDG/editroom/magic-history.json"
        );
        // No home folder: the working directory, as before.
        assert_eq!(
            text(&default_path_from(None, None, None, false, false)),
            "editroom-magic-history.json"
        );
        assert_eq!(
            text(&default_path_from(os(""), os(""), home(), false, false)),
            "HOME/.local/state/editroom/magic-history.json",
            "an empty XDG_STATE_HOME counts as unset"
        );
        assert_eq!(
            text(&default_path_from(None, os(""), None, false, false)),
            "editroom-magic-history.json"
        );
    }

    #[test]
    fn the_home_directory_is_userprofile_on_windows_and_home_elsewhere() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(
            pick_home(os("/home/u"), None, false),
            Some(PathBuf::from("/home/u"))
        );
        assert_eq!(
            pick_home(os("/home/u"), os("C:/Users/u"), false),
            Some(PathBuf::from("/home/u")),
            "USERPROFILE does not move the home on Unix"
        );
        assert_eq!(
            pick_home(None, os("C:/Users/u"), true),
            Some(PathBuf::from("C:/Users/u"))
        );
        assert_eq!(
            pick_home(os("/msys/home/u"), os("C:/Users/u"), true),
            Some(PathBuf::from("C:/Users/u")),
            "on Windows USERPROFILE wins over a leftover HOME"
        );
        assert_eq!(
            pick_home(os("/msys/home/u"), None, true),
            Some(PathBuf::from("/msys/home/u"))
        );
        assert_eq!(pick_home(os(""), os(""), true), None);
        assert_eq!(pick_home(None, None, false), None);
    }
}
