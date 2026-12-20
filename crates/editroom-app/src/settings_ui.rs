//! Pure helpers for the Settings panel: turning a settings value into the
//! text the panel shows, parsing what the user typed back into a typed
//! [`editroom_settings::Value`], and the labels for status/origin/credentials.
//!
//! The panel itself (`panels.rs`) only lays these out; the rules live here so
//! they are testable without a window. Every write still goes through
//! [`editroom_settings::Settings::set`] (atomic file write, hot reload).

use editroom_settings::{Kind, Origin, Settings, Status, Value, keys};

use crate::i18n::{self, Key};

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
        Value::Null => i18n::t(Key::SettingsValueNotSet).to_string(),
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

/// Parses a boolean spelling without borrowing an unrelated settings key
/// (used by the script's text-style boolean fields).
pub fn parse_bool(text: &str) -> Result<bool, String> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "1" | "yes" => Ok(true),
        "false" | "off" | "0" | "no" => Ok(false),
        other => Err(format!("expected true or false, got {other:?}")),
    }
}

/// Parses the text typed into the panel for `key` into its declared type.
/// Unknown keys and malformed numbers are refused with a readable reason.
pub fn parse_value(key: &str, text: &str) -> Result<Value, String> {
    let declared = keys::lookup(key).ok_or_else(|| format!("{key:?} is not a settings key"))?;
    let trimmed = text.trim();
    match declared.kind {
        Kind::Bool => parse_bool(trimmed)
            .map(Value::Bool)
            .map_err(|error| format!("{key}: {error}")),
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
        Kind::String => {
            let value = text.to_string();
            if declared.name == keys::app::THEME
                && !matches!(
                    value.as_str(),
                    "system" | "light" | "dark" | "grey" | "amber"
                )
            {
                return Err(format!(
                    "{key}: expected system, light, dark, grey or amber, got {value:?}"
                ));
            }
            if declared.name == keys::app::LANGUAGE && !crate::i18n::is_language_choice(&value) {
                return Err(format!(
                    "{key}: expected system, en, zh-Hans, zh-Hant or ja, got {value:?}"
                ));
            }
            if declared.name == keys::app::MEDIA_LAYOUT && !crate::state::is_media_layout(&value) {
                return Err(format!("{key}: expected thumbnails or list, got {value:?}"));
            }
            // Store the canonical spelling of the media layout choice.
            if declared.name == keys::app::MEDIA_LAYOUT {
                let canonical = if value.trim().eq_ignore_ascii_case("list") {
                    "list"
                } else {
                    "thumbnails"
                };
                return Ok(Value::String(canonical.to_string()));
            }
            // Store the canonical spelling of the language choice (`EN` typed
            // in the panel becomes `en`).
            if declared.name == keys::app::LANGUAGE {
                let canonical = crate::i18n::LANGUAGE_CHOICES
                    .iter()
                    .find(|choice| choice.eq_ignore_ascii_case(value.trim()))
                    .copied()
                    .unwrap_or("system");
                return Ok(Value::String(canonical.to_string()));
            }
            Ok(Value::String(value))
        }
    }
}

/// Range rules the panel and the script both enforce before writing:
/// `magic.timeoutSeconds` 1..=600, `mcp.port` 1..=65535,
/// `analysis.whisperTimeoutSecs` > 0. Returns a readable reason.
pub fn validate_range(key: &str, value: &Value) -> Result<(), String> {
    match (key, value) {
        (keys::magic::TIMEOUT_SECONDS, Value::U64(seconds)) if !(1..=600).contains(seconds) => {
            Err(format!("{key}: expected 1..=600 seconds, got {seconds}"))
        }
        (keys::mcp::PORT, Value::U64(port)) if !(1..=65535).contains(port) => {
            Err(format!("{key}: expected a TCP port 1..=65535, got {port}"))
        }
        (keys::analysis::WHISPER_TIMEOUT_SECS, Value::F64(seconds)) if *seconds <= 0.0 => Err(
            format!("{key}: the timeout must be greater than 0, got {seconds}"),
        ),
        (keys::analysis::WHISPER_TIMEOUT_SECS, Value::F64(seconds)) if *seconds > 86_400.0 => Err(
            format!("{key}: the timeout must be at most 86400 seconds, got {seconds}"),
        ),
        _ => Ok(()),
    }
}

/// Writes `text` for `key` to the settings file after parsing it as the
/// key's type. The single write path shared by the panel and the E2E script.
pub fn commit_text(settings: &Settings, key: &str, text: &str) -> Result<(), String> {
    let value = parse_value(key, text)?;
    validate_range(key, &value)?;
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

/// Steps `app.theme` through its five choices (the Settings panel's `‹ ›`
/// control) and writes it through the same [`commit_text`] path the text
/// field uses. Returns the new value.
pub fn cycle_theme(settings: &Settings, delta: i32) -> Result<String, String> {
    let current =
        crate::theme::Choice::parse(&settings.string(keys::app::THEME)).unwrap_or_default();
    let next = current.step(delta);
    commit_text(settings, keys::app::THEME, next.as_str())?;
    Ok(next.as_str().to_string())
}

/// Steps `app.mediaLayout` between `thumbnails` and `list` (the Settings
/// panel's `‹ ›` control / the library header's toggle) and writes it.
/// Returns the new value.
pub fn cycle_media_layout(settings: &Settings, delta: i32) -> Result<String, String> {
    let current =
        crate::state::MediaLibraryLayout::parse(&settings.string(keys::app::MEDIA_LAYOUT));
    let next = current.step(delta);
    commit_text(settings, keys::app::MEDIA_LAYOUT, next.as_str())?;
    Ok(next.as_str().to_string())
}

/// Steps `app.language` through `system` → `en` → `zh-Hans` → `zh-Hant` →
/// `ja` (the Settings panel's `‹ ›` control) and writes it through the same
/// [`commit_text`] path. Returns the new value; the caller syncs the language.
pub fn cycle_language(settings: &Settings, delta: i32) -> Result<String, String> {
    let current = settings.string(keys::app::LANGUAGE);
    let next = crate::i18n::cycle_language(&current, delta);
    commit_text(settings, keys::app::LANGUAGE, next)?;
    Ok(next.to_string())
}

/// The human label for the file status, in the active language.
pub fn status_label(status: Status) -> &'static str {
    match status {
        Status::Missing => i18n::t(Key::SettingsStatusMissing),
        Status::Loaded => i18n::t(Key::SettingsStatusLoaded),
        Status::Corrupt => i18n::t(Key::SettingsStatusCorrupt),
        Status::Unreadable => i18n::t(Key::SettingsStatusUnreadable),
    }
}

/// The human label for where a value in effect came from, in the active
/// language.
pub fn origin_label(origin: Origin) -> &'static str {
    match origin {
        Origin::Default => i18n::t(Key::SettingsOriginDefault),
        Origin::File => i18n::t(Key::SettingsOriginFile),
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

/// The panel's section title for a key's area (`magic.*` → "MAGIC"), in
/// the active language.
pub fn area_label(key: &str) -> &'static str {
    match key.split('.').next().unwrap_or("") {
        "magic" => i18n::t(Key::SettingsAreaMagic),
        "mcp" => i18n::t(Key::SettingsAreaMcp),
        "analysis" => i18n::t(Key::SettingsAreaAnalysis),
        "app" => i18n::t(Key::SettingsAreaApp),
        "export" => i18n::t(Key::SettingsAreaExport),
        _ => i18n::t(Key::SettingsAreaOther),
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
    fn range_rules_refuse_out_of_range_values() {
        let dir = std::env::temp_dir().join(format!(
            "editroom-settings-range-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let settings = Settings::load_from(&path);
        for (key, bad) in [
            (keys::mcp::PORT, "0"),
            (keys::mcp::PORT, "70000"),
            (keys::magic::TIMEOUT_SECONDS, "0"),
            (keys::magic::TIMEOUT_SECONDS, "601"),
            (keys::analysis::WHISPER_TIMEOUT_SECS, "0"),
            (keys::analysis::WHISPER_TIMEOUT_SECS, "-5"),
            (keys::app::THEME, "purple"),
        ] {
            assert!(
                commit_text(&settings, key, bad).is_err(),
                "{key}={bad} must be refused"
            );
        }
        // The boundary values and the allowed theme names are accepted.
        commit_text(&settings, keys::mcp::PORT, "1").unwrap();
        commit_text(&settings, keys::mcp::PORT, "65535").unwrap();
        commit_text(&settings, keys::magic::TIMEOUT_SECONDS, "1").unwrap();
        commit_text(&settings, keys::magic::TIMEOUT_SECONDS, "600").unwrap();
        commit_text(&settings, keys::analysis::WHISPER_TIMEOUT_SECS, "0.5").unwrap();
        commit_text(&settings, keys::app::THEME, "grey").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cycling_the_theme_walks_the_five_choices_and_writes_the_file() {
        let dir = std::env::temp_dir().join(format!(
            "editroom-settings-theme-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let settings = Settings::load_from(&path);
        // The default is `dark` (as in the original); the stepper walks the
        // original CaseIterable order (system → dark → grey → amber → light).
        assert_eq!(settings.string(keys::app::THEME), "dark");
        assert_eq!(cycle_theme(&settings, 1).unwrap(), "grey");
        assert_eq!(settings.string(keys::app::THEME), "grey");
        assert_eq!(cycle_theme(&settings, 1).unwrap(), "amber");
        assert_eq!(cycle_theme(&settings, 1).unwrap(), "light");
        assert_eq!(cycle_theme(&settings, 1).unwrap(), "system");
        assert_eq!(cycle_theme(&settings, 1).unwrap(), "dark");
        assert_eq!(cycle_theme(&settings, -1).unwrap(), "system");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"app.theme\": \"system\""), "{text}");
        // A corrupt value falls back to dark and is repaired on the next
        // step (never a panic).
        settings
            .set(keys::app::THEME, Value::String("purple".into()))
            .unwrap();
        assert_eq!(cycle_theme(&settings, 1).unwrap(), "grey");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn language_key_defaults_validates_and_hot_reloads() {
        let dir = std::env::temp_dir().join(format!(
            "editroom-settings-language-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let settings = Settings::load_from(&path);
        // Default: follows the system locale.
        assert_eq!(settings.string(keys::app::LANGUAGE), "system");
        for bad in ["", "zh", "zh-Hans-TW", "fr", "japanese"] {
            assert!(
                commit_text(&settings, keys::app::LANGUAGE, bad).is_err(),
                "app.language={bad:?} must be refused"
            );
        }
        for good in ["system", "en", "zh-Hans", "zh-Hant", "ja"] {
            commit_text(&settings, keys::app::LANGUAGE, good).unwrap();
            assert_eq!(settings.string(keys::app::LANGUAGE), good);
        }
        // Case is accepted and stored in the canonical spelling.
        commit_text(&settings, keys::app::LANGUAGE, "ZH-hant").unwrap();
        assert_eq!(settings.string(keys::app::LANGUAGE), "zh-Hant");
        // The stepper walks all five choices and writes the file.
        assert_eq!(cycle_language(&settings, 1).unwrap(), "ja");
        assert_eq!(cycle_language(&settings, 1).unwrap(), "system");
        assert_eq!(cycle_language(&settings, 1).unwrap(), "en");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"app.language\": \"en\""), "{text}");
        // A hand-edited file hot-reloads through the next read.
        std::fs::write(&path, "{\"app.language\": \"ja\"}").unwrap();
        assert_eq!(settings.string(keys::app::LANGUAGE), "ja");
        // The language is not a bool key.
        assert!(toggle_bool(&settings, keys::app::LANGUAGE).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_layout_key_defaults_validates_and_hot_reloads() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "editroom-settings-media-layout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let settings = Settings::load_from(&path);
        // Default: thumbnails (the original MediaLayout.thumbnails).
        let key = keys::app::MEDIA_LAYOUT;
        assert_eq!(settings.string(key), "thumbnails");
        assert_eq!(
            Settings::load_from(dir.join("absent.json")).string(key),
            "thumbnails"
        );
        for bad in ["", "grid", "thumbnail", "tiles", "list view"] {
            assert!(
                commit_text(&settings, key, bad).is_err(),
                "app.mediaLayout={bad:?} must be refused"
            );
        }
        for good in ["thumbnails", "list"] {
            commit_text(&settings, key, good).unwrap();
            assert_eq!(settings.string(key), good);
        }
        // Case is accepted and stored in the canonical spelling.
        commit_text(&settings, key, "LIST").unwrap();
        assert_eq!(settings.string(key), "list");
        // The stepper toggles between the two layouts and writes the file.
        assert_eq!(cycle_media_layout(&settings, 1).unwrap(), "thumbnails");
        assert_eq!(cycle_media_layout(&settings, 1).unwrap(), "list");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"app.mediaLayout\": \"list\""), "{text}");
        // A hand-edited file hot-reloads through the next read; an unknown
        // stored value falls back to thumbnails in the app.
        std::fs::write(&path, "{\"app.mediaLayout\": \"bogus\"}").unwrap();
        assert_eq!(
            crate::state::MediaLibraryLayout::parse(&settings.string(key)),
            crate::state::MediaLibraryLayout::Thumbnails
        );
        // Not a bool key.
        assert!(toggle_bool(&settings, key).is_err());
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
        assert_eq!(area_label("export.fcpxmlEnabled"), "EXPORT");
        assert_eq!(area_label("x.y"), "OTHER");
    }
}
