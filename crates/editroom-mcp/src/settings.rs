//! Where the MCP server's behaviour switches come from: the shared settings
//! file (`editroom-settings`, hot-reloaded), never environment variables
//! (Owner rule, 2026-12-18: a behaviour switch lives in the settings file,
//! is controlled by the Settings panel and is visible in the interface).
//!
//! Keys this server reads (and lets `set_setting` write):
//! - `mcp.allowDownload` (bool, default `false`): `download_media` is refused
//!   with a hint until the person turns this on.
//! - `mcp.port` (integer, default 47920): the `--http` port when `--port`
//!   is not given on the command line.
//!
//! `EDITROOM_SETTINGS_PATH` only overrides *where* the file is (tests point
//! it at a temporary file); it never carries a switch itself.

use serde_json::{Value, json};

use editroom_settings::{Settings, Value as SettingValue, keys};

/// `mcp.allowDownload`: whether `download_media` may fetch from the network.
pub(crate) const KEY_ALLOW_DOWNLOAD: &str = keys::mcp::ALLOW_DOWNLOAD;
/// `mcp.port`: the default `--http` port.
pub(crate) const KEY_PORT: &str = keys::mcp::PORT;
/// The port used when the settings file says nothing.
pub(crate) const DEFAULT_PORT: u64 = 47920;
/// The keys `set_setting` may write.
pub(crate) const WRITABLE_KEYS: [(&str, &str); 2] =
    [(KEY_ALLOW_DOWNLOAD, "boolean"), (KEY_PORT, "integer")];

/// The settings file this process uses (the platform location, or the
/// test-only `EDITROOM_SETTINGS_PATH` override).
pub(crate) fn path() -> std::path::PathBuf {
    Settings::path()
}

/// Whether `mcp.allowDownload` is on (default `false`).
pub(crate) fn allow_download(settings: &Settings) -> bool {
    settings.bool(KEY_ALLOW_DOWNLOAD)
}

/// The default `--http` port from `mcp.port` (default 47920; an invalid
/// value falls back to the default with a note on stderr).
pub(crate) fn port(settings: &Settings) -> u64 {
    let value = settings.u64(KEY_PORT);
    if (1..=65_535).contains(&value) {
        value
    } else {
        eprintln!(
            "editroom-mcp: ignoring mcp.port {value} in the settings file (expected an integer 1..65535); using {DEFAULT_PORT}"
        );
        DEFAULT_PORT
    }
}

/// Every key this server cares about, with its effective value (defaults
/// filled in), for `get_settings`.
pub(crate) fn snapshot(settings: &Settings) -> Vec<Value> {
    let snap = settings.snapshot();
    WRITABLE_KEYS
        .iter()
        .map(|(key, _)| {
            let effective = match *key {
                KEY_ALLOW_DOWNLOAD => json!(allow_download(settings)),
                KEY_PORT => json!(port(settings)),
                _ => Value::Null,
            };
            json!({
                "key": key,
                "value": effective,
                "set_in_file": snap.origin(key) == editroom_settings::Origin::File,
            })
        })
        .collect()
}

/// Validates and writes one key through the settings store (atomic write,
/// unknown settings keys preserved, hot-reloaded at the next read).
pub(crate) fn set(settings: &Settings, key: &str, value: Value) -> Result<Value, String> {
    let Some((_, kind)) = WRITABLE_KEYS.iter().find(|(name, _)| *name == key) else {
        let allowed: Vec<&str> = WRITABLE_KEYS.iter().map(|(name, _)| *name).collect();
        return Err(format!(
            "{key} is not a setting this server changes; allowed: {}",
            allowed.join(", ")
        ));
    };
    let stored = match *kind {
        "boolean" => value
            .as_bool()
            .map(SettingValue::Bool)
            .ok_or_else(|| format!("{key} takes a boolean"))?,
        "integer" => value
            .as_u64()
            .filter(|port| (1..=65_535).contains(port))
            .map(SettingValue::U64)
            .ok_or_else(|| format!("{key} takes an integer"))?,
        _ => return Err(format!("{key} takes a {kind}")),
    };
    settings
        .set(key, stored.clone())
        .map_err(|error| error.to_string())?;
    Ok(stored.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings(name: &str) -> (std::path::PathBuf, Settings) {
        let dir = std::env::temp_dir().join(format!(
            "editroom-mcp-settings-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("settings.json");
        (path.clone(), Settings::load_from(path))
    }

    #[test]
    fn defaults_apply_without_a_file_and_set_writes_the_settings_file() {
        let (path, settings) = temp_settings("defaults");
        assert!(!allow_download(&settings));
        assert_eq!(port(&settings), DEFAULT_PORT);
        set(&settings, KEY_ALLOW_DOWNLOAD, json!(true)).expect("set");
        set(&settings, KEY_PORT, json!(48000)).expect("set");
        assert!(allow_download(&settings), "the switch is read back at once");
        assert_eq!(port(&settings), 48000);
        let text = std::fs::read_to_string(&path).expect("file");
        assert!(text.contains("\"mcp.allowDownload\": true"), "{text}");
        assert!(text.contains("\"mcp.port\": 48000"), "{text}");
        let snap = snapshot(&settings);
        assert_eq!(snap[0]["set_in_file"], true);
        assert_eq!(snap[1]["value"], 48000);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn set_refuses_unknown_keys_and_wrong_types() {
        let (path, settings) = temp_settings("refuse");
        let error = set(&settings, "mcp.bogus", json!(1)).expect_err("unknown key");
        assert!(error.contains("not a setting"), "{error}");
        let error = set(&settings, KEY_ALLOW_DOWNLOAD, json!("yes")).expect_err("type");
        assert!(error.contains("boolean"), "{error}");
        let error = set(&settings, KEY_PORT, json!(0)).expect_err("range");
        assert!(error.contains("integer"), "{error}");
        assert!(!path.exists(), "a refused set writes nothing");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_damaged_file_is_reported_not_replaced() {
        let (path, settings) = temp_settings("damaged");
        std::fs::write(&path, "not json").expect("write");
        assert!(!allow_download(&settings), "reads as the default");
        assert!(settings.last_error().is_some());
        assert!(
            set(&settings, KEY_PORT, json!(1)).is_err(),
            "no silent overwrite"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
