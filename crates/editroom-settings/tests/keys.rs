//! The key table is the contract other crates compile against: the names,
//! types and defaults below are the ones `docs/SETTINGS.md` lists.

#![allow(clippy::bool_assert_comparison)]

mod support;

use editroom_settings::{Kind, Value, keys};

#[test]
fn the_initial_key_table_is_the_documented_one() {
    let table: Vec<(&str, Kind, Value)> = keys::all()
        .iter()
        .map(|key| (key.name, key.kind, key.default.clone()))
        .collect();
    assert_eq!(
        table,
        vec![
            ("magic.remoteEnabled", Kind::Bool, Value::Bool(false)),
            ("magic.allowInsecureHttp", Kind::Bool, Value::Bool(false)),
            ("magic.baseUrl", Kind::String, Value::String(String::new())),
            ("magic.model", Kind::String, Value::String(String::new())),
            ("magic.timeoutSeconds", Kind::U64, Value::U64(120)),
            ("magic.historyEnabled", Kind::Bool, Value::Bool(true)),
            ("mcp.allowDownload", Kind::Bool, Value::Bool(false)),
            ("mcp.port", Kind::U64, Value::U64(47920)),
            ("analysis.whisperEnabled", Kind::Bool, Value::Bool(true)),
            (
                "analysis.whisperBin",
                Kind::String,
                Value::String(String::new())
            ),
            (
                "analysis.whisperModel",
                Kind::String,
                Value::String(String::new())
            ),
            (
                "analysis.whisperArgs",
                Kind::String,
                Value::String(String::new())
            ),
            (
                "analysis.taggerCmd",
                Kind::String,
                Value::String(String::new())
            ),
            (
                "analysis.taggerArgs",
                Kind::String,
                Value::String(String::new())
            ),
            (
                "analysis.taggerUrl",
                Kind::String,
                Value::String(String::new())
            ),
            ("analysis.taggerEnabled", Kind::Bool, Value::Bool(true)),
            (
                "analysis.whisperFlavor",
                Kind::String,
                Value::String(String::new())
            ),
            (
                "analysis.whisperLanguage",
                Kind::String,
                Value::String(String::new())
            ),
            ("analysis.whisperTimeoutSecs", Kind::F64, Value::F64(300.0)),
            (
                "analysis.cacheDir",
                Kind::String,
                Value::String(String::new())
            ),
            ("app.theme", Kind::String, Value::String("dark".to_string())),
            ("app.audioScrubbing", Kind::Bool, Value::Bool(false)),
            ("app.filmstrips", Kind::Bool, Value::Bool(true)),
            ("app.snapping", Kind::Bool, Value::Bool(true)),
            ("app.skimming", Kind::Bool, Value::Bool(true)),
            ("app.playFromSkimmer", Kind::Bool, Value::Bool(true)),
            (
                "app.language",
                Kind::String,
                Value::String("system".to_string())
            ),
            (
                "app.mediaLayout",
                Kind::String,
                Value::String("thumbnails".to_string())
            ),
            ("export.fcpxmlEnabled", Kind::Bool, Value::Bool(false)),
        ]
    );
}

#[test]
fn every_constant_is_in_the_table_and_names_its_key() {
    let names: Vec<&str> = [
        keys::magic::REMOTE_ENABLED,
        keys::magic::ALLOW_INSECURE_HTTP,
        keys::magic::BASE_URL,
        keys::magic::MODEL,
        keys::magic::TIMEOUT_SECONDS,
        keys::magic::HISTORY_ENABLED,
        keys::mcp::ALLOW_DOWNLOAD,
        keys::mcp::PORT,
        keys::analysis::WHISPER_ENABLED,
        keys::analysis::WHISPER_BIN,
        keys::analysis::WHISPER_MODEL,
        keys::analysis::WHISPER_ARGS,
        keys::analysis::TAGGER_CMD,
        keys::analysis::TAGGER_ARGS,
        keys::analysis::TAGGER_URL,
        keys::analysis::TAGGER_ENABLED,
        keys::analysis::WHISPER_FLAVOR,
        keys::analysis::WHISPER_LANGUAGE,
        keys::analysis::WHISPER_TIMEOUT_SECS,
        keys::analysis::CACHE_DIR,
        keys::app::THEME,
        keys::app::AUDIO_SCRUBBING,
        keys::app::FILMSTRIPS,
        keys::app::SNAPPING,
        keys::app::SKIMMING,
        keys::app::PLAY_FROM_SKIMMER,
        keys::app::LANGUAGE,
        keys::app::MEDIA_LAYOUT,
        keys::export::FCPXML_ENABLED,
    ]
    .to_vec();
    for name in &names {
        assert!(keys::contains(name), "{name} must be a known key");
        assert_eq!(keys::lookup(name).map(|key| key.name), Some(*name));
    }
    assert_eq!(
        names.len(),
        keys::all().len(),
        "the table has a key no constant names"
    );
}

#[test]
fn a_type_mismatch_is_reported_with_both_types() {
    let scratch = support::Scratch::new("keys");
    let settings = editroom_settings::Settings::load_from(scratch.settings_path());
    let error = settings
        .set(keys::app::THEME, true)
        .expect_err("a bool is not a theme");
    assert_eq!(
        error,
        editroom_settings::SettingsError::TypeMismatch {
            key: "app.theme".to_string(),
            expected: Kind::String,
            found: Kind::Bool,
        }
    );
    assert!(matches!(
        settings.set("plugin.enabled", true),
        Err(editroom_settings::SettingsError::UnknownKey { .. })
    ));
    assert!(
        !scratch.settings_path().exists(),
        "a refused write creates nothing"
    );
}
