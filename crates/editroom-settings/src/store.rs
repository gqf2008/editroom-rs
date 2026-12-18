//! RED-PHASE SKELETON: signatures only, nothing reads or writes the file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::error::{Result, SettingsError};
use crate::keys::{self};
use crate::path;
use crate::value::Value;

pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Default,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Loaded,
    Corrupt,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp(u64);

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

pub struct Settings {
    path: PathBuf,
    cache: Mutex<()>,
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
            cache: Mutex::new(()),
        }
    }
    pub fn file_path(&self) -> &Path {
        &self.path
    }
    pub fn get(&self, key: &str) -> Value {
        keys::lookup(key).map(|k| k.default.clone()).unwrap_or(Value::Null)
    }
    pub fn origin(&self, _key: &str) -> Origin {
        Origin::Default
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
    pub fn set(&self, _key: &str, _value: impl Into<Value>) -> Result<()> {
        Ok(())
    }
    pub fn reset(&self, _key: &str) -> Result<()> {
        Ok(())
    }
    pub fn snapshot(&self) -> Snapshot {
        let values = keys::all().iter().map(|k| (k.name.to_string(), k.default.clone())).collect();
        Snapshot {
            path: self.path.clone(),
            stamp: Stamp(0),
            status: Status::Missing,
            error: None,
            values,
            from_file: BTreeSet::new(),
        }
    }
    pub fn stamp(&self) -> Stamp {
        Stamp(0)
    }
    pub fn status(&self) -> Status {
        Status::Missing
    }
    pub fn last_error(&self) -> Option<SettingsError> {
        None
    }
}

impl Snapshot {
    pub fn get(&self, key: &str) -> Value {
        self.values.get(key).cloned().unwrap_or(Value::Null)
    }
    pub fn origin(&self, key: &str) -> Origin {
        if self.from_file.contains(key) { Origin::File } else { Origin::Default }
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
        serde_json::Value::Object(self.values.iter().map(|(k, v)| (k.clone(), v.to_json())).collect())
    }
}
