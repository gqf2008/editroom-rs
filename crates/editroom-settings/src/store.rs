//! The settings file itself: a hot-reloaded JSON document with typed keys.
//!
//! Every read compares the file with what was loaded last (modification time
//! and size); a change takes effect at the next read without a restart. A
//! damaged file never panics: the defaults stay in effect and the problem is
//! reported through [`Settings::last_error`]; writes are refused and the
//! file is left exactly as it is. Every write replaces the file atomically
//! (a same-folder temporary file, flushed, then renamed) and keeps the keys
//! this version does not know.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use crate::error::{Result, SettingsError};
use crate::keys;
use crate::path;
use crate::value::{Kind, Value};

pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// A counters shared by `set` calls: one temporary file name per attempt.
static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

/// The stamp of a document in effect. It only moves when what is in effect
/// changes (values, their origin, the status), never on a plain reread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp(u64);

impl Stamp {
    /// The stamp as a plain number (it only ever moves forward).
    pub fn value(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for Stamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Where a value in effect comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Default,
    File,
}

/// The state of the settings file as last observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// There is no file (or it is empty): every key is at its default.
    Missing,
    /// The file was read and its values are in effect.
    Loaded,
    /// The file exists but is not a settings file (invalid JSON, not an
    /// object, or larger than [`MAX_FILE_BYTES`]). The defaults are in
    /// effect and the file is left alone.
    Corrupt,
    /// The file could not be looked at or read; the last values read (or
    /// the defaults) stay in effect.
    Unreadable,
}

/// What was read from the file in one observation.
#[derive(Clone, Debug, PartialEq)]
struct Effective {
    values: BTreeMap<String, Value>,
    from_file: BTreeSet<String>,
    status: Status,
    error: Option<SettingsError>,
}

/// The file identity the cache was built from: modification time and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    modified: Option<u128>,
    size: u64,
}

fn identity(meta: &fs::Metadata) -> Identity {
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|passed| passed.as_nanos());
    Identity {
        modified,
        size: meta.len(),
    }
}

/// What the mutex keeps: the last effective document, the raw JSON object
/// of the file (unknown keys included) and what it was derived from.
struct State {
    seen: Option<Identity>,
    doc: serde_json::Map<String, serde_json::Value>,
    effective: Effective,
    stamp: Stamp,
    /// False until the first observation finished.
    observed: bool,
}

fn defaults() -> Effective {
    let values = keys::all()
        .iter()
        .map(|key| (key.name.to_string(), key.default.clone()))
        .collect();
    Effective {
        values,
        from_file: BTreeSet::new(),
        status: Status::Missing,
        error: None,
    }
}

/// A single observation of the file: what the document holds, the effective
/// values derived from it, the status and the problem if there is one.
struct Loaded {
    identity: Option<Identity>,
    doc: serde_json::Map<String, serde_json::Value>,
    effective: Effective,
}

fn derive(doc: &serde_json::Map<String, serde_json::Value>) -> Effective {
    let mut values: BTreeMap<String, Value> = BTreeMap::new();
    let mut from_file: BTreeSet<String> = BTreeSet::new();
    for key in keys::all() {
        let value = doc
            .get(key.name)
            .and_then(|raw| Value::coerce(raw, key.kind))
            .unwrap_or_else(|| key.default.clone());
        if values_is_from_file(doc, key.name, key.kind) {
            from_file.insert(key.name.to_string());
        }
        values.insert(key.name.to_string(), value);
    }
    for (name, raw) in doc {
        if keys::contains(name) {
            continue;
        }
        let scalar = Value::from_json(raw);
        if !scalar.is_null() {
            values.insert(name.clone(), scalar);
            from_file.insert(name.clone());
        }
    }
    Effective {
        values,
        from_file,
        status: Status::Loaded,
        error: None,
    }
}

fn values_is_from_file(
    doc: &serde_json::Map<String, serde_json::Value>,
    name: &str,
    kind: Kind,
) -> bool {
    doc.get(name)
        .is_some_and(|raw| Value::coerce(raw, kind).is_some())
}

fn observe(path: &Path) -> Loaded {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Loaded {
                identity: None,
                doc: serde_json::Map::new(),
                effective: defaults(),
            };
        }
        Err(error) => {
            return Loaded {
                identity: None,
                doc: serde_json::Map::new(),
                effective: Effective {
                    values: BTreeMap::new(),
                    from_file: BTreeSet::new(),
                    status: Status::Unreadable,
                    error: Some(SettingsError::io(path, "examine", &error)),
                },
            };
        }
    };
    if meta.is_dir() {
        let error = std::io::Error::new(std::io::ErrorKind::IsADirectory, "it is a directory");
        return Loaded {
            identity: Some(identity(&meta)),
            doc: serde_json::Map::new(),
            effective: Effective {
                values: BTreeMap::new(),
                from_file: BTreeSet::new(),
                status: Status::Unreadable,
                error: Some(SettingsError::io(path, "read", &error)),
            },
        };
    }
    let id = identity(&meta);
    if meta.len() > MAX_FILE_BYTES {
        return Loaded {
            identity: Some(id),
            doc: serde_json::Map::new(),
            effective: corrupt_effective(
                path,
                format!("the file is larger than {MAX_FILE_BYTES} bytes"),
            ),
        };
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Loaded {
                identity: Some(id),
                doc: serde_json::Map::new(),
                effective: Effective {
                    values: BTreeMap::new(),
                    from_file: BTreeSet::new(),
                    status: Status::Unreadable,
                    error: Some(SettingsError::io(path, "read", &error)),
                },
            };
        }
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Loaded {
            identity: Some(id),
            doc: serde_json::Map::new(),
            effective: corrupt_effective(
                path,
                format!("the file is larger than {MAX_FILE_BYTES} bytes"),
            ),
        };
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            return Loaded {
                identity: Some(id),
                doc: serde_json::Map::new(),
                effective: corrupt_effective(path, "the file is not UTF-8 text"),
            };
        }
    };
    if text.trim().is_empty() {
        return Loaded {
            identity: Some(id),
            doc: serde_json::Map::new(),
            effective: defaults(),
        };
    }
    let parsed: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            return Loaded {
                identity: Some(id),
                doc: serde_json::Map::new(),
                effective: corrupt_effective(path, format!("invalid JSON: {error}")),
            };
        }
    };
    let serde_json::Value::Object(doc) = parsed else {
        return Loaded {
            identity: Some(id),
            doc: serde_json::Map::new(),
            effective: corrupt_effective(path, "the top level is not an object"),
        };
    };
    let effective = derive(&doc);
    Loaded {
        identity: Some(id),
        doc,
        effective,
    }
}

fn corrupt_effective(path: &Path, reason: impl Into<String>) -> Effective {
    let mut effective = defaults();
    effective.status = Status::Corrupt;
    effective.error = Some(SettingsError::corrupt(path, reason));
    effective
}

pub struct Settings {
    path: PathBuf,
    state: Mutex<State>,
}

fn next_stamp() -> Stamp {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    Stamp(NEXT.fetch_add(1, Ordering::SeqCst))
}

impl Settings {
    pub fn path() -> PathBuf {
        path::default_path()
    }

    pub fn current() -> &'static Settings {
        static CURRENT: OnceLock<Settings> = OnceLock::new();
        CURRENT.get_or_init(Settings::load)
    }

    pub fn load() -> Settings {
        Settings::load_from(Self::path())
    }

    pub fn load_from(path: impl Into<PathBuf>) -> Settings {
        Settings {
            path: path.into(),
            state: Mutex::new(State {
                seen: None,
                doc: serde_json::Map::new(),
                effective: defaults(),
                stamp: Stamp::default(),
                observed: false,
            }),
        }
    }

    pub fn file_path(&self) -> &Path {
        &self.path
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Brings the cache up to date with the file (hot reload). Cheap when
    /// the file has not changed: one `metadata` call.
    fn refresh(&self) {
        let mut state = self.lock();
        let meta = fs::metadata(&self.path);
        match meta {
            Ok(meta) if !meta.is_dir() => {
                let id = identity(&meta);
                if state.observed
                    && state.effective.status != Status::Unreadable
                    && state.seen == Some(id)
                {
                    return;
                }
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && state.observed
                    && state.seen.is_none()
                    && state.effective.status == Status::Missing =>
            {
                return;
            }
            _ => {}
        }
        let loaded = observe(&self.path);
        if loaded.effective.status == Status::Unreadable {
            // Keep the last values read; when there are none, the defaults
            // stay in effect (with the status saying why they are in use).
            let had_values = state.observed;
            let mut effective = if had_values {
                state.effective.clone()
            } else {
                defaults()
            };
            effective.status = Status::Unreadable;
            effective.error = loaded.effective.error;
            let changed = state.effective.status != effective.status
                || state.effective.error != effective.error;
            state.effective = effective;
            state.seen = None;
            if !had_values {
                state.doc = serde_json::Map::new();
            }
            if changed && (state.observed || had_values) {
                state.stamp = next_stamp();
            }
            state.observed = true;
            return;
        }
        let initial_default = !state.observed && loaded.effective == defaults();
        let before = (
            state.effective.values.clone(),
            state.effective.from_file.clone(),
            state.effective.status,
            state.effective.error.is_some(),
        );
        let after = (
            loaded.effective.values.clone(),
            loaded.effective.from_file.clone(),
            loaded.effective.status,
            loaded.effective.error.is_some(),
        );
        if !initial_default && (!state.observed || before != after) {
            state.stamp = next_stamp();
        }
        state.doc = loaded.doc;
        state.effective = loaded.effective;
        state.seen = loaded.identity;
        state.observed = true;
    }

    pub fn get(&self, key: &str) -> Value {
        self.refresh();
        let state = self.lock();
        state
            .effective
            .values
            .get(key)
            .cloned()
            .unwrap_or(Value::Null)
    }

    pub fn origin(&self, key: &str) -> Origin {
        self.refresh();
        let state = self.lock();
        if state.effective.from_file.contains(key) {
            Origin::File
        } else {
            Origin::Default
        }
    }

    pub fn bool(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or(false)
    }

    pub fn string(&self, key: &str) -> String {
        self.get(key).as_str().unwrap_or("").to_string()
    }

    pub fn u64(&self, key: &str) -> u64 {
        self.get(key).as_u64().unwrap_or(0)
    }

    pub fn f64(&self, key: &str) -> f64 {
        self.get(key).as_f64().unwrap_or(0.0)
    }

    /// Checks the key and value before anything is touched.
    fn check_write(key: &str, value: &Value) -> Result<Kind> {
        let declared = keys::lookup(key).ok_or_else(|| SettingsError::UnknownKey {
            key: key.to_string(),
        })?;
        let found = value.kind().ok_or_else(|| SettingsError::InvalidValue {
            key: key.to_string(),
            reason: "a missing value".to_string(),
        })?;
        if found != declared.kind {
            return Err(SettingsError::TypeMismatch {
                key: key.to_string(),
                expected: declared.kind,
                found,
            });
        }
        if let Value::F64(number) = value
            && !number.is_finite()
        {
            return Err(SettingsError::InvalidValue {
                key: key.to_string(),
                reason: "a number JSON cannot carry".to_string(),
            });
        }
        Ok(declared.kind)
    }

    fn write_doc(
        &self,
        state: &mut State,
        doc: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<()> {
        let parent = self.path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(parent) = parent
            && let Err(error) = fs::create_dir_all(parent)
        {
            return Err(SettingsError::io(&self.path, "write", &error));
        }
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("settings.json");
        let temp = self.path.with_file_name(format!(
            ".{file_name}.{}.{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let text = match serde_json::to_string_pretty(&serde_json::Value::Object(doc.clone())) {
            Ok(text) => format!("{text}\n"),
            Err(error) => {
                return Err(SettingsError::corrupt(
                    &self.path,
                    format!("cannot serialise the settings: {error}"),
                ));
            }
        };
        let written = (|| -> std::io::Result<()> {
            let mut file = fs::File::create(&temp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(error) = written {
            let _ = fs::remove_file(&temp);
            return Err(SettingsError::io(&self.path, "write", &error));
        }
        if let Err(error) = fs::rename(&temp, &self.path) {
            let _ = fs::remove_file(&temp);
            return Err(SettingsError::io(&self.path, "write", &error));
        }
        let meta = fs::metadata(&self.path).ok();
        let id = meta.as_ref().map(identity);
        let effective = derive(doc);
        state.doc = doc.clone();
        state.effective = effective;
        state.seen = id;
        state.observed = true;
        state.stamp = next_stamp();
        Ok(())
    }

    pub fn set(&self, key: &str, value: impl Into<Value>) -> Result<()> {
        let value = value.into();
        Self::check_write(key, &value)?;
        self.refresh();
        let mut state = self.lock();
        match state.effective.status {
            Status::Corrupt => {
                if let Some(error) = state.effective.error.clone() {
                    return Err(error);
                }
            }
            Status::Unreadable => {
                if let Some(error) = state.effective.error.clone() {
                    return Err(error);
                }
            }
            Status::Missing | Status::Loaded => {}
        }
        let mut doc = state.doc.clone();
        doc.insert(key.to_string(), value.to_json());
        self.write_doc(&mut state, &doc)
    }

    pub fn reset(&self, key: &str) -> Result<()> {
        if keys::lookup(key).is_none() {
            return Err(SettingsError::UnknownKey {
                key: key.to_string(),
            });
        }
        self.refresh();
        let mut state = self.lock();
        match state.effective.status {
            Status::Corrupt => {
                if let Some(error) = state.effective.error.clone() {
                    return Err(error);
                }
            }
            Status::Unreadable => {
                if let Some(error) = state.effective.error.clone() {
                    return Err(error);
                }
            }
            Status::Missing | Status::Loaded => {}
        }
        if !state.doc.contains_key(key) {
            return Ok(());
        }
        let mut doc = state.doc.clone();
        doc.remove(key);
        self.write_doc(&mut state, &doc)
    }

    pub fn snapshot(&self) -> Snapshot {
        self.refresh();
        let state = self.lock();
        Snapshot {
            path: self.path.clone(),
            stamp: state.stamp,
            status: state.effective.status,
            error: state.effective.error.clone(),
            values: state.effective.values.clone(),
            from_file: state.effective.from_file.clone(),
        }
    }

    pub fn stamp(&self) -> Stamp {
        self.refresh();
        self.lock().stamp
    }

    pub fn status(&self) -> Status {
        self.refresh();
        self.lock().effective.status
    }

    pub fn last_error(&self) -> Option<SettingsError> {
        self.refresh();
        self.lock().effective.error.clone()
    }
}

/// One instant's view of the settings: every key's effective value, where
/// it came from, the status and the stamp.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Snapshot {
    pub path: PathBuf,
    pub stamp: Stamp,
    pub status: Status,
    pub error: Option<SettingsError>,
    pub values: BTreeMap<String, Value>,
    pub from_file: BTreeSet<String>,
}

impl Snapshot {
    pub fn get(&self, key: &str) -> Value {
        self.values.get(key).cloned().unwrap_or(Value::Null)
    }

    pub fn origin(&self, key: &str) -> Origin {
        if self.from_file.contains(key) {
            Origin::File
        } else {
            Origin::Default
        }
    }

    pub fn bool(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or(false)
    }

    pub fn string(&self, key: &str) -> String {
        self.get(key).as_str().unwrap_or("").to_string()
    }

    pub fn u64(&self, key: &str) -> u64 {
        self.get(key).as_u64().unwrap_or(0)
    }

    pub fn f64(&self, key: &str) -> f64 {
        self.get(key).as_f64().unwrap_or(0.0)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::Value::Object(
            self.values
                .iter()
                .map(|(key, value)| (key.clone(), value.to_json()))
                .collect(),
        )
    }
}
