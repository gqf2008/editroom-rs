//! File-based, hot-reloaded settings for editroom-rs.
//!
//! # The rule this crate exists for
//!
//! A behaviour switch is never an environment variable: an environment
//! variable is read once when the process starts, does not take effect
//! until the process restarts, and cannot be seen in the UI. Every
//! behaviour switch lives in the **settings file**, is controlled by a
//! switch of the Settings panel (the original's `UI/SettingsView.swift`,
//! which keeps them in `@AppStorage` defaults) and is **hot-reloaded**:
//! the file is compared with what was loaded on every read (modification
//! time and size), a change takes effect at the next read without a
//! restart, and the value in effect is what the panel shows.
//!
//! Credentials (API keys such as `ANTHROPIC_API_KEY` / `OPENAI_API_KEY`, a
//! local endpoint's key) are the exception and stay in the environment:
//! they are never written to the settings file and never printed.
//!
//! # Where the file is
//!
//! | Platform | File |
//! | --- | --- |
//! | macOS | `~/Library/Application Support/editroom/settings.json` |
//! | Linux | `$XDG_CONFIG_HOME/editroom/settings.json`, else `~/.config/editroom/settings.json` |
//! | Windows | `%APPDATA%\editroom\settings.json` |
//!
//! [`Settings::path`] is that location. `EDITROOM_SETTINGS_PATH`
//! ([`path::PATH_OVERRIDE_ENV`]) moves the file for a test or a CI run; it
//! is a location, not a switch.
//!
//! # How to use it
//!
//! ```no_run
//! use editroom_settings::{Origin, Settings, keys};
//!
//! // A switch: read where it matters, every read is hot-reloaded.
//! let settings = Settings::current();
//! if settings.bool(keys::magic::REMOTE_ENABLED) {
//!     // … only now may a provider talk to a remote endpoint.
//! }
//!
//! // The Settings panel writes; the file is replaced atomically and the
//! // keys this version does not know are kept.
//! settings.set(keys::app::SNAPPING, false).expect("the settings file is written");
//! settings.set(keys::mcp::PORT, 47920u64).expect("the settings file is written");
//!
//! // Several keys at one instant, and what a panel displays.
//! let snapshot = settings.snapshot();
//! assert_eq!(snapshot.origin(keys::app::SNAPPING), Origin::File);
//! let _ = snapshot.stamp; // changes whenever a value in effect changes
//! let _ = settings.file_path();
//! ```
//!
//! A missing file means every key is at its default. A damaged file never
//! panics: the defaults stay in effect, the file is left alone and the
//! problem is reported by [`Settings::last_error`]; a write
//! ([`Settings::set`], [`Settings::reset`]) returns it instead of
//! overwriting the file. `docs/SETTINGS.md` has the key table.

#![forbid(unsafe_code)]

mod error;
pub mod keys;
pub mod path;
mod store;
mod value;

pub use crate::error::{Result, SettingsError};
pub use crate::store::{MAX_FILE_BYTES, Origin, Settings, Snapshot, Stamp, Status};
pub use crate::value::{Kind, Value};
