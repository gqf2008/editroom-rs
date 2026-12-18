//! Where the MCP server's behaviour switches come from: the application
//! settings file, never environment variables (Owner rule, 2026-12-18: a
//! switch read from the environment only takes effect after a restart and
//! is invisible in the interface; a settings-file switch is read again on
//! every use, so the Settings panel's toggle takes effect at once, and the
//! file is what the panel shows).
//!
//! Keys this server reads (and lets `set_setting` write):
//! - `mcp.allowDownload` (bool, default `false`): `download_media` is refused
//!   with a hint until the person turns this on.
//! - `mcp.port` (integer, default 47920): the `--http` port when `--port` is
//!   not given on the command line.
//!
//! The file is a JSON object with one nested object per dotted prefix:
//! `{"mcp": {"allowDownload": false, "port": 47920}}`.
//!
//! `EDITROOM_SETTINGS_PATH` only overrides *where* the file is (tests point
//! it at a temporary file); it never carries a switch itself.
//!
//! TODO(merge): `team/settings-base` is building `crates/editroom-settings`
//! (`Settings::current()` with hot reload, `get`/`set`). When it lands on
//! `main`, replace the file handling in this module with that crate and keep
//! the keys, the defaults and the `EDITROOM_SETTINGS_PATH` path override.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Map, Value, json};

use crate::util::lock;

/// `mcp.allowDownload`: whether `download_media` may fetch from the network.
pub(crate) const KEY_ALLOW_DOWNLOAD: &str = "mcp.allowDownload";
/// `mcp.port`: the default `--http` port.
pub(crate) const KEY_PORT: &str = "mcp.port";
/// The port used when the settings file says nothing.
pub(crate) const DEFAULT_PORT: u64 = 47920;
/// The keys `set_setting` may write, with their JSON types.
pub(crate) const WRITABLE_KEYS: [(&str, &str); 2] =
    [(KEY_ALLOW_DOWNLOAD, "boolean"), (KEY_PORT, "integer")];

static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// The settings file: the `EDITROOM_SETTINGS_PATH` override when set, else
/// the platform's application-settings location (the same conventions the
/// Magic history file uses).
pub(crate) fn path() -> PathBuf {
    if let Some(path) = std::env::var_os("EDITROOM_SETTINGS_PATH")
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    default_path()
}

fn default_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("editroom").join("settings.json");
    }
    if let Some(appdata) = std::env::var_os("APPDATA")
        && !appdata.is_empty()
    {
        return PathBuf::from(appdata)
            .join("editroom")
            .join("settings.json");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        let home = PathBuf::from(home);
        #[cfg(target_os = "macos")]
        return home
            .join("Library")
            .join("Application Support")
            .join("Editroom")
            .join("settings.json");
        #[cfg(not(target_os = "macos"))]
        return home.join(".config").join("editroom").join("settings.json");
    }
    std::env::temp_dir().join("editroom").join("settings.json")
}

/// Reads the settings file as a JSON object on every call (that is the hot
/// reload). A missing file is an empty object; an unparsable one is reported
/// as an error rather than silently replaced.
pub(crate) fn read(path: &Path) -> Result<Map<String, Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let text = text.trim();
    if text.is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(format!(
            "{}: the settings file must hold a JSON object",
            path.display()
        )),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// Writes the settings object atomically (temporary file in the same
/// folder, then rename) and creates the folder when needed.
fn write(path: &Path, document: &Map<String, Value>) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{}: no parent folder", path.display()))?;
    std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let text = serde_json::to_string_pretty(document)
        .map_err(|error| format!("serialise settings: {error}"))?;
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "settings.json".to_owned()),
        std::process::id()
    ));
    std::fs::write(&temp, text.as_bytes())
        .map_err(|error| format!("{}: {error}", temp.display()))?;
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("{}: {error}", path.display()));
    }
    Ok(())
}

/// Looks a dotted key up in a settings object (`Value::Null` when absent).
fn lookup<'a>(document: &'a Map<String, Value>, key: &str) -> &'a Value {
    let mut current: Option<&'a Value> = None;
    for part in key.split('.') {
        current = match current {
            None => document.get(part),
            Some(Value::Object(inner)) => inner.get(part),
            Some(_) => return &Value::Null,
        };
    }
    current.unwrap_or(&Value::Null)
}

/// Stores a dotted key in a settings object, creating the nested objects.
fn store(document: &mut Map<String, Value>, key: &str, value: Value) {
    let mut parts: Vec<&str> = key.split('.').collect();
    let last = parts.pop().expect("a key has a last part");
    let mut current = document;
    for part in parts {
        let entry = current
            .entry(part.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        current = entry.as_object_mut().expect("made an object above");
    }
    current.insert(last.to_owned(), value);
}

/// The value of `key` in the settings file at `path` (`Value::Null` when the
/// file or the key is absent). Read errors are logged on stderr and read as
/// "absent", so a damaged file never makes a tool fail to answer.
pub(crate) fn get(path: &Path, key: &str) -> Value {
    match read(path) {
        Ok(document) => lookup(&document, key).clone(),
        Err(error) => {
            eprintln!("editroom-mcp: cannot read the settings file: {error}");
            Value::Null
        }
    }
}

/// Whether `mcp.allowDownload` is on (default `false`).
pub(crate) fn allow_download(path: &Path) -> bool {
    get(path, KEY_ALLOW_DOWNLOAD).as_bool().unwrap_or(false)
}

/// The default `--http` port from `mcp.port` (default 47920; an invalid
/// value falls back to the default with a note on stderr).
pub(crate) fn port(path: &Path) -> u64 {
    let value = get(path, KEY_PORT);
    match value.as_u64() {
        Some(port) if (1..=65_535).contains(&port) => port,
        _ => {
            if !value.is_null() {
                eprintln!(
                    "editroom-mcp: ignoring mcp.port {value} in the settings file (expected an integer 1..65535); using {DEFAULT_PORT}"
                );
            }
            DEFAULT_PORT
        }
    }
}

/// Every key this server cares about, with its effective value (defaults
/// filled in), for `get_settings`.
pub(crate) fn snapshot(path: &Path) -> Result<Vec<Value>, String> {
    let document = read(path)?;
    Ok(WRITABLE_KEYS
        .iter()
        .map(|(key, _)| {
            let stored = lookup(&document, key);
            let effective = match *key {
                KEY_ALLOW_DOWNLOAD => json!(stored.as_bool().unwrap_or(false)),
                KEY_PORT => json!(match stored.as_u64() {
                    Some(port) if (1..=65_535).contains(&port) => port,
                    _ => DEFAULT_PORT,
                }),
                _ => stored.clone(),
            };
            json!({
                "key": key,
                "value": effective,
                "set_in_file": !stored.is_null(),
            })
        })
        .collect())
}

/// Validates and writes one key (read-modify-write under a lock so two
/// concurrent `set_setting` calls cannot lose each other's change).
pub(crate) fn set(path: &Path, key: &str, value: Value) -> Result<Value, String> {
    let Some((_, kind)) = WRITABLE_KEYS.iter().find(|(name, _)| *name == key) else {
        let allowed: Vec<&str> = WRITABLE_KEYS.iter().map(|(name, _)| *name).collect();
        return Err(format!(
            "{key} is not a setting this server changes; allowed: {}",
            allowed.join(", ")
        ));
    };
    let valid = match *kind {
        "boolean" => value.is_boolean(),
        "integer" => value.as_i64().is_some_and(|v| v >= 1 && v <= 65_535),
        _ => false,
    };
    if !valid {
        return Err(format!("{key} takes a {kind}"));
    }
    let _guard = lock(&WRITE_LOCK);
    let mut document = read(path)?;
    store(&mut document, key, value.clone());
    write(path, &document)?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "editroom-mcp-settings-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        dir.join("settings.json")
    }

    #[test]
    fn defaults_apply_without_a_file_and_keys_nest() {
        let path = temp_settings("defaults");
        let _ = std::fs::remove_file(&path);
        assert!(!allow_download(&path));
        assert_eq!(port(&path), DEFAULT_PORT);
        set(&path, KEY_ALLOW_DOWNLOAD, json!(true)).expect("set");
        set(&path, KEY_PORT, json!(48000)).expect("set");
        assert!(allow_download(&path), "the switch is read back at once");
        assert_eq!(port(&path), 48000);
        let text = std::fs::read_to_string(&path).expect("file");
        assert!(text.contains("\"allowDownload\": true"), "{text}");
        assert!(text.contains("\"port\": 48000"), "{text}");
        let snap = snapshot(&path).expect("snapshot");
        assert_eq!(snap[0]["set_in_file"], true);
        assert_eq!(snap[1]["value"], 48000);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn set_refuses_unknown_keys_and_wrong_types() {
        let path = temp_settings("refuse");
        let _ = std::fs::remove_file(&path);
        let error = set(&path, "mcp.bogus", json!(1)).expect_err("unknown key");
        assert!(error.contains("not a setting"), "{error}");
        let error = set(&path, KEY_ALLOW_DOWNLOAD, json!("yes")).expect_err("type");
        assert!(error.contains("boolean"), "{error}");
        let error = set(&path, KEY_PORT, json!(0)).expect_err("range");
        assert!(error.contains("integer"), "{error}");
        assert!(!path.exists(), "a refused set writes nothing");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_damaged_file_is_reported_not_replaced() {
        let path = temp_settings("damaged");
        std::fs::write(&path, "not json").expect("write");
        assert!(!allow_download(&path), "reads as the default");
        assert!(snapshot(&path).is_err());
        assert!(set(&path, KEY_PORT, json!(1)).is_err(), "no silent overwrite");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
