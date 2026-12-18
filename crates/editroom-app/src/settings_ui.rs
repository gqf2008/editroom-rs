//! Pure helpers for the Settings panel: turning a settings value into the
//! text the panel shows, parsing what the user typed back into a typed
//! [`editroom_settings::Value`], and the labels for status/origin/credentials.
//!
//! The panel itself (`panels.rs`) only lays these out; the rules live here so
//! they are testable without a window. Every write still goes through
//! [`editroom_settings::Settings::set`] (atomic file write, hot reload).

use editroom_settings::{Kind, Origin, Settings, Status, Value, keys};

/// Credential environment variables: shown only as "provided via environment
/// variable" — the value is never read into the UI, stored or printed.
pub const CREDENTIAL_ENV: [&str; 3] = [
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "EDITROOM_MAGIC_LOCAL_KEY",
];

/// The panel's one-line text for a value.
pub fn value_text(value: &Value) -> String {
    match value {
        Value::Null => "(not set)".to_string(),
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        Value::U64(number) => number.to_string(),
        Value::F64(number) => {
            if number.fract() == 0.0 && number.abs() < 1e15 {
                format!("{number:.0}")
            } else {
                format!("{number}")
            }
        }
        Value::String(text) => text.clone(),
    }
}

/// Parses the text typed into the panel for `key` into its declared type.
/// Unknown keys and malformed numbers are refused with a readable reason.
pub fn parse_value(key: &str, text: &str) -> Result<Value, String> {
    let declared = keys::lookup(key).ok_or_else(|| format!("{key:?} is not a settings key"))?;
    let trimmed = text.trim();
    match declared.kind {
        Kind::Bool => match trimmed.to_ascii_lowercase().as_str() {
            "true" | "on" | "1" | "yes" => Ok(Value::Bool(true)),
            "false" | "off" | "0" | "no" => Ok(Value::Bool(false)),
            other => Err(format!("{key}: expected true or false, got {other:?}")),
        },
        Kind::U64 => trimmed
            .parse::<u64>()
            .map(Value::U64)
            .map_err(|_| format!("{key}: expected a whole number, got {trimmed:?}")),
        Kind::F64 => {
            let number: f64 = trimmed
                .parse()
                .map_err(|_| format!("{key}: expected a number, got {trimmed:?}"))?;
            if !number.is_finite() {
                return Err(format!("{key}: the number must be finite"));
            }
            Ok(Value::F64(number))
        }
        Kind::String => Ok(Value::String(text.to_string())),
    }
}

/// Writes `text` for `key` to the settings file after parsing it as the
/// key's type. The single write path shared by the panel and the E2E script.
pub fn commit_text(settings: &Settings, key: &str, text: &str) -> Result<(), String> {
    let value = parse_value(key, text)?;
    settings.set(key, value).map_err(|error| error.to_string())
}

/// Toggles a bool key and writes it (the panel switch and the toolbar chips).
pub fn toggle_bool(settings: &Settings, key: &str) -> Result<bool, String> {
    let declared = keys::lookup(key).ok_or_else(|| format!("{key:?} is not a settings key"))?;
    if declared.kind != Kind::Bool {
        return Err(format!("{key} is not a switch"));
    }
    let next = !settings.bool(key);
    settings
        .set(key, Value::Bool(next))
        .map_err(|error| error.to_string())?;
    Ok(next)
}

/// The human label for the file status.
pub fn status_label(status: Status) -> &'static str {
    match status {
        Status::Missing => "missing (defaults in use)",
        Status::Loaded => "loaded",
        Status::Corrupt => "corrupt (defaults in use; file left untouched)",
        Status::Unreadable => "unreadable",
    }
}

/// The human label for where a value in effect came from.
pub fn origin_label(origin: Origin) -> &'static str {
    match origin {
        Origin::Default => "default",
        Origin::File => "file",
    }
}

/// The credentials the environment provides, as (variable name, set?). Only
/// the presence is reported: the value never enters the UI, the settings
/// file or the logs.
pub fn credential_status() -> Vec<(&'static str, bool)> {
    CREDENTIAL_ENV
        .iter()
        .map(|name| {
            let set = std::env::var_os(name)
                .map(|value| !value.is_empty())
                .unwrap_or(false);
            (*name, set)
        })
        .collect()
}

/// The panel's section title for a key's area (`magic.*` → "MAGIC").
pub fn area_label(key: &str) -> &'static str {
    match key.split('.').next().unwrap_or("") {
        "magic" => "MAGIC",
        "mcp" => "MCP",
        "analysis" => "ANALYSIS",
        "app" => "APP",
        _ => "OTHER",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_settings::Settings;

    #[test]
    fn every_key_has_a_value_text_and_parses_back() {
        for key in keys::all() {
            let text = value_text(&key.default);
            let parsed = parse_value(key.name, &text).expect(key.name);
            assert_eq!(parsed, key.default, "{} round trip", key.name);
        }
    }

    #[test]
    fn parse_refuses_bad_input_with_the_key_name() {
        assert!(
            parse_value("app.snapping", "maybe")
                .unwrap_err()
                .contains("app.snapping")
        );
        assert!(parse_value("mcp.port", "-1").is_err());
        assert!(parse_value("analysis.whisperTimeoutSecs", "nan").is_err());
        assert!(parse_value("analysis.whisperTimeoutSecs", "12.5").unwrap() == Value::F64(12.5));
        assert!(parse_value("nope.key", "1").is_err());
        // Bool spellings the panel accepts.
        assert_eq!(
            parse_value("app.snapping", "on").unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            parse_value("app.snapping", "false").unwrap(),
            Value::Bool(false)
        );
        // Strings keep their whitespace exactly as typed.
        assert_eq!(
            parse_value("magic.baseUrl", "  http://127.0.0.1:9 ").unwrap(),
            Value::String("  http://127.0.0.1:9 ".to_string())
        );
    }

    #[test]
    fn a_toggle_write_sets_and_writes_the_file_and_hot_reloads() {
        let dir = std::env::temp_dir().join(format!(
            "editroom-settings-ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let settings = Settings::load_from(&path);
        assert!(settings.bool(keys::app::SNAPPING));
        assert!(!toggle_bool(&settings, keys::app::SNAPPING).unwrap());
        assert!(!settings.bool(keys::app::SNAPPING));
        // The bytes really reached the file.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"app.snapping\": false"), "{text}");
        // String and number edits go through the same path.
        commit_text(&settings, keys::magic::BASE_URL, "http://127.0.0.1:8080").unwrap();
        commit_text(&settings, keys::mcp::PORT, "48000").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("\"magic.baseUrl\": \"http://127.0.0.1:8080\""),
            "{text}"
        );
        assert!(text.contains("\"mcp.port\": 48000"), "{text}");
        assert!(commit_text(&settings, keys::mcp::PORT, "abc").is_err());
        assert!(toggle_bool(&settings, keys::magic::BASE_URL).is_err());
        // Release the directory.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn labels_cover_status_origin_and_areas() {
        assert_eq!(status_label(Status::Loaded), "loaded");
        assert!(status_label(Status::Corrupt).contains("corrupt"));
        assert_eq!(origin_label(Origin::File), "file");
        assert_eq!(origin_label(Origin::Default), "default");
        assert_eq!(area_label("magic.baseUrl"), "MAGIC");
        assert_eq!(area_label("mcp.port"), "MCP");
        assert_eq!(area_label("analysis.cacheDir"), "ANALYSIS");
        assert_eq!(area_label("app.theme"), "APP");
        assert_eq!(area_label("x.y"), "OTHER");
    }
}
