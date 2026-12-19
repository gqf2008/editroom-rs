//! The one place the analysis providers read their configuration from.
//!
//! Rule (Wave 3): **behaviour switches live in the settings file, never in
//! environment variables.** A switch that is read from the environment when
//! the process starts is invisible in the UI and does not change until a
//! relaunch. So `analysis.whisperEnabled` / `analysis.taggerEnabled` exist
//! only as settings keys ([`SETTINGS_WHISPER_ENABLED`],
//! [`SETTINGS_TAGGER_ENABLED`]) and default to `true`; no environment
//! variable can turn a provider on or off.
//!
//! Path and command values (the whisper binary, model, extra arguments,
//! language, timeout, the tagger command / arguments / URL and the cache
//! directory) are read **from the settings file first** (`analysis.*` keys via
//! [`AnalysisConfig::from_settings`], hot-reloaded). The older `EDITROOM_*`
//! environment variables (`EDITROOM_WHISPER_BIN`, `EDITROOM_WHISPER_MODEL`,
//! `EDITROOM_WHISPER_FLAVOR`, `EDITROOM_WHISPER_LANGUAGE`,
//! `EDITROOM_WHISPER_TIMEOUT_SECS`, `EDITROOM_WHISPER_ARGS`,
//! `EDITROOM_TAGGER_CMD`, `EDITROOM_TAGGER_ARGS`, `EDITROOM_TAGGER_URL`,
//! `EDITROOM_ANALYSIS_CACHE`) are kept only as a compatibility fallback for
//! those path/command values when the corresponding settings key is absent
//! from the file; they cannot turn a provider on or off.
//!
//! Call sites do not read the environment themselves: [`crate::whisper_cli::WhisperCli::discover`]
//! and [`crate::tags::ExternalCmdTagger::discover`] go through
//! [`AnalysisConfig::load`], and code that already knows the values builds an
//! [`AnalysisConfig`] and calls `from_config`.

use std::path::PathBuf;
use std::time::Duration;

use crate::tags::{ExternalCmdTagger, executable_name, is_executable};
use crate::whisper_cli::{CliFlavor, WhisperCli, WhisperCliConfig};

/// Settings key: whether transcription may run (bool, default `true`).
/// Settings file only — there is deliberately no environment variable.
pub const SETTINGS_WHISPER_ENABLED: &str = "analysis.whisperEnabled";
/// Settings key: the whisper-compatible CLI (fallback `EDITROOM_WHISPER_BIN`).
pub const SETTINGS_WHISPER_BIN: &str = "analysis.whisperBin";
/// Settings key: the ggml model file (fallback `EDITROOM_WHISPER_MODEL`).
pub const SETTINGS_WHISPER_MODEL: &str = "analysis.whisperModel";
/// Settings key: CLI family override (fallback `EDITROOM_WHISPER_FLAVOR`).
pub const SETTINGS_WHISPER_FLAVOR: &str = "analysis.whisperFlavor";
/// Settings key: default language code (fallback `EDITROOM_WHISPER_LANGUAGE`).
pub const SETTINGS_WHISPER_LANGUAGE: &str = "analysis.whisperLanguage";
/// Settings key: per-call timeout in seconds (fallback `EDITROOM_WHISPER_TIMEOUT_SECS`).
pub const SETTINGS_WHISPER_TIMEOUT_SECS: &str = "analysis.whisperTimeoutSecs";
/// Settings key: extra whisper arguments, whitespace-separated; arguments
/// without a placeholder are appended after the flavour's preset, while a
/// list containing `{input}`, `{model}`, `{language}`, `{output_dir}` or
/// `{output_base}` replaces the preset as a full template (fallback
/// `EDITROOM_WHISPER_ARGS`).
pub const SETTINGS_WHISPER_ARGS: &str = "analysis.whisperArgs";
/// Settings key: whether content tagging may run (bool, default `true`).
/// Settings file only — there is deliberately no environment variable.
pub const SETTINGS_TAGGER_ENABLED: &str = "analysis.taggerEnabled";
/// Settings key: the local tagger program (fallback `EDITROOM_TAGGER_CMD`).
pub const SETTINGS_TAGGER_CMD: &str = "analysis.taggerCmd";
/// Settings key: extra tagger arguments, whitespace-separated; arguments
/// without a placeholder are appended after [`DEFAULT_TAGGER_ARGS`], while a
/// list containing `{input}`, `{duration}`, `{times}` or `{frames}` replaces
/// the default template (fallback `EDITROOM_TAGGER_ARGS`).
pub const SETTINGS_TAGGER_ARGS: &str = "analysis.taggerArgs";
/// Settings key: the local loopback tagger endpoint (fallback `EDITROOM_TAGGER_URL`).
pub const SETTINGS_TAGGER_URL: &str = "analysis.taggerUrl";
/// Settings key: where transcripts and tags are cached (fallback
/// `EDITROOM_ANALYSIS_CACHE`); absent means the platform cache directory.
pub const SETTINGS_CACHE_DIR: &str = "analysis.cacheDir";

/// Environment variable names read as the fallback for the whisper CLI
/// values, for documentation and tests. No enable/disable switch is among
/// them.
pub const WHISPER_ENV_VARS: &[&str] = &[
    WHISPER_BIN_ENV,
    WHISPER_MODEL_ENV,
    WHISPER_FLAVOR_ENV,
    WHISPER_LANGUAGE_ENV,
    WHISPER_TIMEOUT_ENV,
    WHISPER_ARGS_ENV,
];

/// Environment variable names read as the fallback for the tagger values,
/// for documentation and tests. No enable/disable switch is among them.
pub const TAGGER_ENV_VARS: &[&str] = &[TAGGER_CMD_ENV, TAGGER_ARGS_ENV, TAGGER_URL_ENV];

/// The environment variable read as the fallback for the cache directory.
pub const CACHE_ENV_VARS: &[&str] = &[CACHE_DIR_ENV];

// The fallback environment variable behind each settings key.
const WHISPER_BIN_ENV: &str = "EDITROOM_WHISPER_BIN";
const WHISPER_MODEL_ENV: &str = "EDITROOM_WHISPER_MODEL";
const WHISPER_FLAVOR_ENV: &str = "EDITROOM_WHISPER_FLAVOR";
const WHISPER_LANGUAGE_ENV: &str = "EDITROOM_WHISPER_LANGUAGE";
const WHISPER_TIMEOUT_ENV: &str = "EDITROOM_WHISPER_TIMEOUT_SECS";
const WHISPER_ARGS_ENV: &str = "EDITROOM_WHISPER_ARGS";
const TAGGER_CMD_ENV: &str = "EDITROOM_TAGGER_CMD";
const TAGGER_ARGS_ENV: &str = "EDITROOM_TAGGER_ARGS";
const TAGGER_URL_ENV: &str = "EDITROOM_TAGGER_URL";
const CACHE_DIR_ENV: &str = "EDITROOM_ANALYSIS_CACHE";

/// Default per-call timeout of the whisper CLI.
pub const DEFAULT_WHISPER_TIMEOUT: Duration = Duration::from_secs(300);
/// Longest accepted `analysis.whisperTimeoutSecs` (30 days). Keeps
/// `Duration::from_secs_f64` and the deadline arithmetic finite: values
/// above this (or non-finite ones) fall back to
/// [`DEFAULT_WHISPER_TIMEOUT`] instead of panicking.
pub const MAX_WHISPER_TIMEOUT_SECS: f64 = 30.0 * 24.0 * 3600.0;
/// Default per-call timeout of the local tagger.
pub const DEFAULT_TAGGER_TIMEOUT: Duration = Duration::from_secs(120);

/// Everything the transcript provider and the tagger need to find their
/// tools, as opposed to the per-request options (`TranscriptRequest`,
/// `TagRequest`). Built by [`AnalysisConfig::load`] (settings first, then
/// environment fallback) or by the caller.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisConfig {
    /// Whether transcription may run (`analysis.whisperEnabled`, default
    /// `true`). Settings file only; a disabled provider reports
    /// `available: false` with a reason instead of running.
    pub whisper_enabled: bool,
    /// The whisper-compatible CLI; `None` searches `PATH` for a known name.
    pub whisper_bin: Option<PathBuf>,
    /// The model file; `None` makes the provider unavailable with a reason.
    pub whisper_model: Option<PathBuf>,
    /// CLI family override; `None` detects it from `--help` and the file name.
    pub whisper_flavor: Option<CliFlavor>,
    /// Extra whisper CLI arguments (see [`SETTINGS_WHISPER_ARGS`]): appended
    /// after the flavour's preset, or a full template when any token
    /// contains a whisper placeholder (`{input}`, `{model}`, `{language}`,
    /// `{output_dir}`, `{output_base}`).
    pub whisper_args: Option<Vec<String>>,
    /// Default language code; `None` lets the provider auto-detect.
    pub whisper_language: Option<String>,
    /// How long one transcription may run before the process is killed.
    pub whisper_timeout: Duration,
    /// Whether content tagging may run (`analysis.taggerEnabled`, default
    /// `true`). Settings file only; when `false` search degrades.
    pub tagger_enabled: bool,
    /// The local tagger program (a command-line wrapper script).
    pub tagger_cmd: Option<PathBuf>,
    /// The tagger argument template (default [`DEFAULT_TAGGER_ARGS`]) or
    /// extra arguments appended to it; a token with a tagger placeholder
    /// (`{input}`, `{duration}`, `{times}`, `{frames}`) makes the whole list
    /// a template.
    pub tagger_args: Option<Vec<String>>,
    /// A local loopback HTTP tagger endpoint; used when no command is set.
    pub tagger_url: Option<String>,
    /// Where transcripts and tags are cached; `None` resolves to
    /// `$XDG_CACHE_HOME/editroom-analysis`, `~/.cache/editroom-analysis` or
    /// the OS temporary directory ([`crate::cache::default_cache_dir`]).
    pub cache_dir: Option<PathBuf>,
}

impl Default for AnalysisConfig {
    fn default() -> Self {
        AnalysisConfig {
            whisper_enabled: true,
            whisper_bin: None,
            whisper_model: None,
            whisper_flavor: None,
            whisper_args: None,
            whisper_language: None,
            whisper_timeout: DEFAULT_WHISPER_TIMEOUT,
            tagger_enabled: true,
            tagger_cmd: None,
            tagger_args: None,
            tagger_url: None,
            cache_dir: None,
        }
    }
}

impl AnalysisConfig {
    /// The configuration to use right now: settings file first, environment
    /// variables as the fallback for path and command values. The two
    /// switches (`analysis.whisperEnabled`, `analysis.taggerEnabled`) come
    /// from the settings file only; no environment variable changes them.
    pub fn load() -> Self {
        Self::from_settings(editroom_settings::Settings::current())
    }

    /// The same as [`AnalysisConfig::load`] with an explicit settings
    /// handle (tests and callers that hold one). Settings keys written in
    /// the file win; when a key is absent the legacy `EDITROOM_*` variable
    /// for that path/command value is the fallback.
    pub fn from_settings(settings: &editroom_settings::Settings) -> Self {
        use editroom_settings::Origin;
        let from_file = |setting: &str| -> Option<String> {
            if settings.origin(setting) != Origin::File {
                return None;
            }
            let value = settings.get(setting);
            if let Some(text) = value.as_str() {
                let text = text.trim();
                (!text.is_empty()).then(|| text.to_owned())
            } else if let Some(number) = value.as_u64() {
                Some(number.to_string())
            } else {
                value.as_f64().map(|number| number.to_string())
            }
        };
        let mut config = Self::from_sources(|setting, env| {
            from_file(setting).or_else(|| std::env::var(env).ok())
        });
        config.whisper_enabled = settings.bool(editroom_settings::keys::analysis::WHISPER_ENABLED);
        config.tagger_enabled = settings.bool(editroom_settings::keys::analysis::TAGGER_ENABLED);
        config
    }

    /// The environment fallback alone: `EDITROOM_WHISPER_*` and
    /// `EDITROOM_TAGGER_*`. Never changes `whisper_enabled` /
    /// `tagger_enabled`.
    pub fn from_env() -> Self {
        Self::from_sources(|_setting, env| std::env::var(env).ok())
    }

    /// Resolves the configuration through `lookup`, asked once per value as
    /// `(settings key, fallback environment variable name)`; the first
    /// non-empty answer wins. Pure, so the resolution is unit-tested without
    /// touching the process environment.
    pub(crate) fn from_sources(source: impl FnMut(&str, &str) -> Option<String>) -> Self {
        // A blank value is an absent one, whichever source gave it.
        let mut source = source;
        let mut lookup = |setting: &str, env: &str| {
            source(setting, env)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let timeout = lookup(SETTINGS_WHISPER_TIMEOUT_SECS, WHISPER_TIMEOUT_ENV)
            .and_then(|secs| secs.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0 && *value <= MAX_WHISPER_TIMEOUT_SECS)
            .map(Duration::from_secs_f64);
        AnalysisConfig {
            whisper_bin: lookup(SETTINGS_WHISPER_BIN, WHISPER_BIN_ENV).map(PathBuf::from),
            whisper_model: lookup(SETTINGS_WHISPER_MODEL, WHISPER_MODEL_ENV).map(PathBuf::from),
            whisper_flavor: lookup(SETTINGS_WHISPER_FLAVOR, WHISPER_FLAVOR_ENV)
                .and_then(|value| CliFlavor::parse(&value)),
            whisper_language: lookup(SETTINGS_WHISPER_LANGUAGE, WHISPER_LANGUAGE_ENV),
            whisper_timeout: timeout.unwrap_or(DEFAULT_WHISPER_TIMEOUT),
            whisper_args: lookup(SETTINGS_WHISPER_ARGS, WHISPER_ARGS_ENV)
                .map(|args| args.split_whitespace().map(str::to_owned).collect()),
            tagger_cmd: lookup(SETTINGS_TAGGER_CMD, TAGGER_CMD_ENV).map(PathBuf::from),
            tagger_args: lookup(SETTINGS_TAGGER_ARGS, TAGGER_ARGS_ENV)
                .map(|args| args.split_whitespace().map(str::to_owned).collect()),
            tagger_url: lookup(SETTINGS_TAGGER_URL, TAGGER_URL_ENV),
            cache_dir: lookup(SETTINGS_CACHE_DIR, CACHE_DIR_ENV).map(PathBuf::from),
            // The two switches are settings-file only: never resolved here.
            ..AnalysisConfig::default()
        }
    }

    /// The [`WhisperCliConfig`] this configuration stands for.
    pub fn whisper_cli_config(&self) -> WhisperCliConfig {
        WhisperCliConfig {
            program: self.whisper_bin.clone(),
            model: self.whisper_model.clone(),
            flavor: self.whisper_flavor,
            args: self.whisper_args.clone(),
            language: self.whisper_language.clone(),
            timeout: self.whisper_timeout,
            word_timestamps: true,
        }
    }

    /// The transcript provider for this configuration: disabled (reported
    /// unavailable with a reason) when `whisper_enabled` is `false`.
    pub fn whisper_cli(&self) -> WhisperCli {
        WhisperCli::from_config(self)
    }

    /// The tagger for this configuration: disabled (reported unavailable
    /// with a reason, search degrades) when `tagger_enabled` is `false`.
    pub fn tagger(&self) -> ExternalCmdTagger {
        ExternalCmdTagger::from_config(self)
    }
}

/// The reason a provider gives when its settings-file switch is off.
pub(crate) fn disabled_reason(switch: &str) -> String {
    format!("disabled in the settings file ({switch} = false)")
}

/// `editroom-tagger` on the first directory of `dirs` that has it.
pub(crate) fn tagger_on_path(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .map(|dir| dir.join(executable_name("editroom-tagger")))
        .find(|candidate| is_executable(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn enabled_switches_come_from_nowhere_but_the_settings_default() {
        // A machine that tries to switch providers through the environment:
        // the switches stay on, because no environment name is consulted.
        let config = AnalysisConfig::from_sources(|_setting, env| {
            let value = match env {
                "EDITROOM_WHISPER_ENABLED" => Some("0"),
                "EDITROOM_TAGGER_ENABLED" => Some("false"),
                _ => None,
            };
            value.map(str::to_owned)
        });
        assert!(config.whisper_enabled);
        assert!(config.tagger_enabled);
        for name in WHISPER_ENV_VARS
            .iter()
            .chain(TAGGER_ENV_VARS)
            .chain(CACHE_ENV_VARS)
        {
            assert!(
                !name.ends_with("ENABLED"),
                "{name} must not be an enable switch"
            );
        }
    }

    #[test]
    fn settings_win_over_the_environment_fallback() {
        let config = AnalysisConfig::from_sources(|setting, env| {
            let value: Option<&str> = match setting {
                SETTINGS_WHISPER_BIN => Some("/settings/whisper-cli"),
                SETTINGS_WHISPER_MODEL => Some("/settings/model.bin"),
                SETTINGS_WHISPER_FLAVOR => Some("whisper-cpp"),
                SETTINGS_WHISPER_LANGUAGE => Some("en"),
                SETTINGS_WHISPER_TIMEOUT_SECS => Some("12.5"),
                SETTINGS_WHISPER_ARGS => Some("-m {model} -f {input}"),
                SETTINGS_TAGGER_CMD => Some("/settings/editroom-tagger"),
                SETTINGS_TAGGER_ARGS => Some("--input {input} --out-json"),
                SETTINGS_TAGGER_URL => Some("http://127.0.0.1:18080/tag"),
                SETTINGS_CACHE_DIR => Some("/settings/cache"),
                _ => None,
            };
            value
                .map(str::to_owned)
                .or_else(|| (env == "EDITROOM_WHISPER_BIN").then(|| "/env/whisper-cli".to_owned()))
        });
        assert_eq!(
            config.whisper_bin,
            Some(PathBuf::from("/settings/whisper-cli"))
        );
        assert_eq!(
            config.whisper_model,
            Some(PathBuf::from("/settings/model.bin"))
        );
        assert_eq!(config.whisper_flavor, Some(CliFlavor::WhisperCpp));
        assert_eq!(config.whisper_language.as_deref(), Some("en"));
        assert_eq!(config.whisper_timeout, Duration::from_millis(12_500));
        // The template is whitespace-split, like EDITROOM_WHISPER_ARGS.
        assert_eq!(
            config.whisper_args,
            Some(words(&["-m", "{model}", "-f", "{input}"]))
        );
        assert_eq!(
            config.tagger_cmd,
            Some(PathBuf::from("/settings/editroom-tagger"))
        );
        assert_eq!(
            config.tagger_args,
            Some(words(&["--input", "{input}", "--out-json"]))
        );
        assert_eq!(
            config.tagger_url.as_deref(),
            Some("http://127.0.0.1:18080/tag")
        );
        assert_eq!(config.cache_dir, Some(PathBuf::from("/settings/cache")));
    }

    #[test]
    fn the_environment_answers_when_a_setting_is_absent() {
        let config = AnalysisConfig::from_sources(|setting, env| match env {
            "EDITROOM_WHISPER_BIN" => Some("/env/whisper-cli".to_owned()),
            "EDITROOM_TAGGER_URL" => Some("http://localhost:18080/tag".to_owned()),
            "EDITROOM_ANALYSIS_CACHE" => Some("/env/cache".to_owned()),
            "EDITROOM_WHISPER_TIMEOUT_SECS" if setting == SETTINGS_WHISPER_TIMEOUT_SECS => {
                Some("7".to_owned())
            }
            "EDITROOM_WHISPER_FLAVOR" => Some("nonsense".to_owned()),
            _ => None,
        });
        assert_eq!(config.whisper_bin, Some(PathBuf::from("/env/whisper-cli")));
        assert_eq!(config.whisper_timeout, Duration::from_secs(7));
        assert_eq!(
            config.tagger_url.as_deref(),
            Some("http://localhost:18080/tag")
        );
        assert_eq!(config.cache_dir, Some(PathBuf::from("/env/cache")));
        // An unknown flavour is ignored rather than guessed.
        assert_eq!(config.whisper_flavor, None);
        assert_eq!(config.whisper_model, None);
    }

    #[test]
    fn blank_and_invalid_values_fall_back_to_defaults() {
        let config = AnalysisConfig::from_sources(|_setting, env| match env {
            "EDITROOM_WHISPER_BIN" => Some("   ".to_owned()),
            "EDITROOM_WHISPER_TIMEOUT_SECS" => Some("-3".to_owned()),
            _ => None,
        });
        assert_eq!(config.whisper_bin, None);
        assert_eq!(config.whisper_timeout, DEFAULT_WHISPER_TIMEOUT);
        assert_eq!(config, AnalysisConfig::default());
    }

    #[test]
    fn out_of_range_timeouts_fall_back_to_the_default() {
        for value in ["0", "-3", "nan", "inf", "1e300", "99999999999999999999"] {
            let config = AnalysisConfig::from_sources(|setting, _env| {
                (setting == SETTINGS_WHISPER_TIMEOUT_SECS).then(|| value.to_owned())
            });
            assert_eq!(
                config.whisper_timeout, DEFAULT_WHISPER_TIMEOUT,
                "{value} must fall back to the default instead of panicking"
            );
        }
        let config = AnalysisConfig::from_sources(|setting, _env| {
            (setting == SETTINGS_WHISPER_TIMEOUT_SECS).then(|| "600".to_owned())
        });
        assert_eq!(config.whisper_timeout, Duration::from_secs(600));
        let capped = AnalysisConfig::from_sources(|setting, _env| {
            (setting == SETTINGS_WHISPER_TIMEOUT_SECS)
                .then(|| format!("{MAX_WHISPER_TIMEOUT_SECS}"))
        });
        assert_eq!(
            capped.whisper_timeout,
            Duration::from_secs_f64(MAX_WHISPER_TIMEOUT_SECS)
        );
    }

    #[test]
    fn whisper_cli_config_mirrors_the_config() {
        let config = AnalysisConfig::from_sources(|setting, _env| {
            (setting == SETTINGS_WHISPER_MODEL).then(|| "/m.bin".to_owned())
        });
        let cli = config.whisper_cli_config();
        assert_eq!(cli.model.as_deref(), Some(std::path::Path::new("/m.bin")));
        assert_eq!(cli.timeout, config.whisper_timeout);
        assert!(cli.word_timestamps);
        assert_eq!(cli.language, None);
    }

    #[test]
    fn the_settings_file_answers_first_and_holds_the_switches() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-analysis-tests"));
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = base
            .join("editroom-analysis-tests")
            .join(format!("settings-config-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"analysis.whisperEnabled": false, "analysis.taggerEnabled": false,
                "analysis.whisperBin": "/from/settings/whisper-cli",
                "analysis.whisperTimeoutSecs": 12.5,
                "analysis.whisperLanguage": "zh",
                "analysis.cacheDir": "/from/settings/cache"}"#,
        )
        .expect("settings file");
        let settings = editroom_settings::Settings::load_from(&path);
        let config = AnalysisConfig::from_settings(&settings);
        assert!(
            !config.whisper_enabled,
            "the settings switch turns transcription off"
        );
        assert!(
            !config.tagger_enabled,
            "the settings switch turns tagging off"
        );
        assert_eq!(
            config.whisper_bin,
            Some(PathBuf::from("/from/settings/whisper-cli"))
        );
        assert_eq!(config.whisper_timeout, Duration::from_millis(12_500));
        assert_eq!(config.whisper_language.as_deref(), Some("zh"));
        assert_eq!(
            config.cache_dir,
            Some(PathBuf::from("/from/settings/cache"))
        );
        // The defaults leave the switches on and have no paths.
        let empty = dir.join("empty.json");
        let defaults =
            AnalysisConfig::from_settings(&editroom_settings::Settings::load_from(&empty));
        assert!(defaults.whisper_enabled);
        assert!(defaults.tagger_enabled);
    }
}
