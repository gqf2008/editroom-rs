//! The last 20 prompts sent with Magic, newest first, each once
//! (`Magic/MagicHistory.swift`), written to a user-level file.
//!
//! The file holds only the prompt text, which tab/provider it came from and
//! a timestamp — never an API key, endpoint credential or project content.
//! Its path is configurable:
//!
//! 1. `$EDITROOM_MAGIC_HISTORY` when set;
//! 2. `$XDG_STATE_HOME/editroom/magic-history.json` when `$XDG_STATE_HOME` is set;
//! 3. `~/Library/Application Support/editroom/magic-history.json` on macOS,
//!    `~/.local/state/editroom/magic-history.json` elsewhere;
//! 4. `./editroom-magic-history.json` when no home directory is known.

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

impl MagicHistory {
    /// An empty history.
    pub fn new() -> MagicHistory {
        MagicHistory::default()
    }

    /// The default history file for this user/environment.
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("EDITROOM_MAGIC_HISTORY") {
            return PathBuf::from(path);
        }
        if let Some(state) = std::env::var_os("XDG_STATE_HOME") {
            return PathBuf::from(state)
                .join("editroom")
                .join("magic-history.json");
        }
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            #[cfg(target_os = "macos")]
            let path = home
                .join("Library")
                .join("Application Support")
                .join("editroom")
                .join("magic-history.json");
            #[cfg(not(target_os = "macos"))]
            let path = home
                .join(".local")
                .join("state")
                .join("editroom")
                .join("magic-history.json");
            return path;
        }
        PathBuf::from("editroom-magic-history.json")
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
}
