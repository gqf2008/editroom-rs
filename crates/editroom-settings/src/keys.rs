//! Every settings key: its stable name, type, default and meaning.
//!
//! The names are the contract of the settings file: other crates name keys
//! through these constants and the file on disk carries the same strings.
//! A published name never changes (a renamed key is a new key, and the old
//! one keeps being preserved as an unknown key). `docs/SETTINGS.md` has the
//! same table with the Settings panel control and the original's item for
//! each key.

use std::sync::LazyLock;

use crate::value::{Kind, Value};

/// Magic: `magic.*`.
pub mod magic {
    /// Let the OpenAI- and Anthropic-compatible providers reach **remote**
    /// endpoints. Off (the default) only a local endpoint (loopback or a
    /// private LAN address, see `magic.baseUrl`) is ever contacted.
    /// Replaces the `EDITROOM_MAGIC_REMOTE` environment variable.
    pub const REMOTE_ENABLED: &str = "magic.remoteEnabled";

    /// Allow an API key to be sent over plain `http://` to a host that is
    /// not loopback. Off by default. Replaces the
    /// `EDITROOM_MAGIC_ALLOW_INSECURE_HTTP` environment variable.
    pub const ALLOW_INSECURE_HTTP: &str = "magic.allowInsecureHttp";

    /// Root URL of the compatible providers. Empty (the default) means the
    /// official endpoint of each provider (`https://api.openai.com`,
    /// `https://api.anthropic.com`); a loopback or private LAN URL is a
    /// local endpoint and needs no key from the environment.
    pub const BASE_URL: &str = "magic.baseUrl";

    /// Model name asked of both compatible providers when the file sets
    /// one. Empty (the default) means each provider's own default model.
    pub const MODEL: &str = "magic.model";

    /// Total deadline of one request to a compatible provider, in seconds
    /// (`1..=600`).
    pub const TIMEOUT_SECONDS: &str = "magic.timeoutSeconds";

    /// Record the prompts sent with Magic in the prompt history file (the
    /// texts only, never a key). On by default.
    pub const HISTORY_ENABLED: &str = "magic.historyEnabled";
}

/// The MCP server other apps edit through: `mcp.*`.
pub mod mcp {
    /// Let the MCP server download a media file from the Internet
    /// (`download_media`). Off by default: nothing is fetched from the
    /// network without this switch.
    pub const ALLOW_DOWNLOAD: &str = "mcp.allowDownload";

    /// TCP port the MCP server listens on (the original's `MCPServer.port`).
    pub const PORT: &str = "mcp.port";
}

/// Transcript and content analysis: `analysis.*`.
pub mod analysis {
    /// Use the local whisper-compatible command line for transcripts. On
    /// by default; off leaves captions/search without a transcript source.
    pub const WHISPER_ENABLED: &str = "analysis.whisperEnabled";

    /// The whisper-compatible program (`whisper-cli`, `whisper-ctranslate2`,
    /// …). Empty (the default) means the first one found on `PATH`.
    pub const WHISPER_BIN: &str = "analysis.whisperBin";

    /// The whisper model to load. Empty (the default) means the program's
    /// own default; no model is bundled.
    pub const WHISPER_MODEL: &str = "analysis.whisperModel";

    /// Extra arguments for the whisper command line, split on whitespace.
    /// Appended after the flavour's preset; a list containing a
    /// `{input}`/`{model}`/`{language}`/`{output_dir}`/`{output_base}`
    /// placeholder is a full argument template that replaces the preset.
    pub const WHISPER_ARGS: &str = "analysis.whisperArgs";

    /// The local tagger program that tags frames (an ONNX/CLIP wrapper).
    /// Empty (the default) means none is configured.
    pub const TAGGER_CMD: &str = "analysis.taggerCmd";

    /// Extra arguments for the tagger program, split on whitespace.
    /// Appended after the default template; a list containing a placeholder
    /// (`{input}`, `{duration}`, `{times}`, `{frames}`) replaces the default
    /// template.
    pub const TAGGER_ARGS: &str = "analysis.taggerArgs";

    /// A local HTTP tagger endpoint (`http://127.0.0.1:port/tag`) used when
    /// no tagger program is set. Empty (the default) means none.
    pub const TAGGER_URL: &str = "analysis.taggerUrl";

    /// Use the local tagger for content tags. On by default; off leaves
    /// search without tags (it degrades to names/transcripts).
    pub const TAGGER_ENABLED: &str = "analysis.taggerEnabled";

    /// CLI family override for the whisper program: `whisper-cpp`,
    /// `ctranslate2` or `openai`. Empty (the default) detects from `--help`.
    pub const WHISPER_FLAVOR: &str = "analysis.whisperFlavor";

    /// Default language code for transcripts. Empty (the default) lets the
    /// provider auto-detect.
    pub const WHISPER_LANGUAGE: &str = "analysis.whisperLanguage";

    /// Per-call timeout of the whisper command line, in seconds (default
    /// 300; fractional values allowed).
    pub const WHISPER_TIMEOUT_SECS: &str = "analysis.whisperTimeoutSecs";

    /// Where transcripts and tags are cached. Empty (the default) means the
    /// platform cache directory.
    pub const CACHE_DIR: &str = "analysis.cacheDir";
}

/// The editor itself: `app.*`.
pub mod app {
    /// The theme: `dark` (the default, as in the original), `system`
    /// (follows the OS appearance), `light`, `grey` or `amber` (the
    /// original's Appearance choices, `AppTheme` in `Theme.swift`).
    pub const THEME: &str = "app.theme";

    /// Hear sound while dragging the playhead. Off by default (the
    /// original's View › Audio Scrubbing).
    pub const AUDIO_SCRUBBING: &str = "app.audioScrubbing";

    /// Draw filmstrips (thumbnails) on video clips. On by default (the
    /// original's View › Filmstrips).
    pub const FILMSTRIPS: &str = "app.filmstrips";

    /// Snap dragged edges to playhead, markers and clip edges. On by
    /// default (the original's View › Snapping).
    pub const SNAPPING: &str = "app.snapping";

    /// Preview frames while hovering the timeline. On by default (the
    /// original's View › Skimming).
    pub const SKIMMING: &str = "app.skimming";

    /// Space while skimming plays from where the skimmer is (on, the
    /// default, as in Final Cut) instead of from the playhead (the
    /// original's `EditorModel.playFromSkimmerKey`, Settings › Shortcuts
    /// under Play / Pause). Read per play so an edit is hot-reloaded.
    pub const PLAY_FROM_SKIMMER: &str = "app.playFromSkimmer";

    /// Interface language: `system` (the default, follows the OS preferred
    /// languages), `en`, `zh-Hans`, `zh-Hant` or `ja`. Environment variables
    /// never switch it (the Owner's file-based switch rule); the app resolves
    /// `system` through the OS locale API. See `docs/I18N.md`.
    pub const LANGUAGE: &str = "app.language";

    /// How the Media panel shows its items: `thumbnails` (the default, the
    /// original's `MediaLayout.thumbnails`) or `list` (`MediaLayout.list`).
    /// Replaces the original's `@AppStorage("mediaLayout")` with a settings
    /// file key (the Owner's file-based switch rule).
    pub const MEDIA_LAYOUT: &str = "app.mediaLayout";
}

/// The export sheet: `export.*`.
pub mod export {
    /// Offer FCPXML Timeline in the export sheet's Format menu. Off by
    /// default (the original's `fcpxmlExportEnabled`, Settings › General).
    pub const FCPXML_ENABLED: &str = "export.fcpxmlEnabled";
}

/// One key of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    /// The stable name as written in the file.
    pub name: &'static str,
    /// The type every value of this key has.
    pub kind: Kind,
    /// The value in effect when the file does not hold one.
    pub default: Value,
    /// What the key controls, in a sentence.
    pub doc: &'static str,
}

/// Every key of this version, grouped by area (Magic, MCP, analysis, app, export).
pub fn all() -> &'static [Key] {
    static TABLE: LazyLock<Vec<Key>> = LazyLock::new(|| {
        vec![
            Key {
                name: magic::REMOTE_ENABLED,
                kind: Kind::Bool,
                default: Value::Bool(false),
                doc: "Let the compatible providers reach remote endpoints (off: local endpoints only).",
            },
            Key {
                name: magic::ALLOW_INSECURE_HTTP,
                kind: Kind::Bool,
                default: Value::Bool(false),
                doc: "Allow a key over plain http:// to a host that is not loopback.",
            },
            Key {
                name: magic::BASE_URL,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "Root URL of the compatible providers; empty is each provider's official endpoint.",
            },
            Key {
                name: magic::MODEL,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "Model asked of both compatible providers; empty is each provider's default.",
            },
            Key {
                name: magic::TIMEOUT_SECONDS,
                kind: Kind::U64,
                default: Value::U64(120),
                doc: "Total deadline of one provider request, in seconds (1..=600).",
            },
            Key {
                name: magic::HISTORY_ENABLED,
                kind: Kind::Bool,
                default: Value::Bool(true),
                doc: "Record the prompts sent with Magic in the prompt history file.",
            },
            Key {
                name: mcp::ALLOW_DOWNLOAD,
                kind: Kind::Bool,
                default: Value::Bool(false),
                doc: "Let the MCP server download media from the Internet (download_media).",
            },
            Key {
                name: mcp::PORT,
                kind: Kind::U64,
                default: Value::U64(47920),
                doc: "TCP port the MCP server listens on.",
            },
            Key {
                name: analysis::WHISPER_ENABLED,
                kind: Kind::Bool,
                default: Value::Bool(true),
                doc: "Use the local whisper-compatible command line for transcripts.",
            },
            Key {
                name: analysis::WHISPER_BIN,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "The whisper-compatible program; empty is the first one found on PATH.",
            },
            Key {
                name: analysis::WHISPER_MODEL,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "The whisper model to load; empty is the program's own default.",
            },
            Key {
                name: analysis::WHISPER_ARGS,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "Extra arguments for the whisper command line, split on whitespace; a placeholder token makes the list a full template.",
            },
            Key {
                name: analysis::TAGGER_CMD,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "The local tagger program; empty configures none.",
            },
            Key {
                name: analysis::TAGGER_ARGS,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "Extra arguments for the tagger program, split on whitespace; a placeholder token makes the list a full template.",
            },
            Key {
                name: analysis::TAGGER_URL,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "A local HTTP tagger endpoint, used when no tagger program is set.",
            },
            Key {
                name: analysis::TAGGER_ENABLED,
                kind: Kind::Bool,
                default: Value::Bool(true),
                doc: "Use the local tagger for content tags; off leaves search without tags.",
            },
            Key {
                name: analysis::WHISPER_FLAVOR,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "CLI family override for the whisper program: whisper-cpp, ctranslate2 or openai; empty detects from --help.",
            },
            Key {
                name: analysis::WHISPER_LANGUAGE,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "Default language code for transcripts; empty auto-detects.",
            },
            Key {
                name: analysis::WHISPER_TIMEOUT_SECS,
                kind: Kind::F64,
                default: Value::F64(300.0),
                doc: "Per-call timeout of the whisper command line, in seconds.",
            },
            Key {
                name: analysis::CACHE_DIR,
                kind: Kind::String,
                default: Value::String(String::new()),
                doc: "Where transcripts and tags are cached; empty is the platform cache directory.",
            },
            Key {
                name: app::THEME,
                kind: Kind::String,
                default: Value::String("dark".to_string()),
                doc: "The theme: dark (default, as in the original), system (follows the OS), light, grey or amber.",
            },
            Key {
                name: app::AUDIO_SCRUBBING,
                kind: Kind::Bool,
                default: Value::Bool(false),
                doc: "Hear sound while dragging the playhead.",
            },
            Key {
                name: app::FILMSTRIPS,
                kind: Kind::Bool,
                default: Value::Bool(true),
                doc: "Draw filmstrips on video clips.",
            },
            Key {
                name: app::SNAPPING,
                kind: Kind::Bool,
                default: Value::Bool(true),
                doc: "Snap dragged edges to the playhead, markers and clip edges.",
            },
            Key {
                name: app::SKIMMING,
                kind: Kind::Bool,
                default: Value::Bool(true),
                doc: "Preview frames while hovering the timeline.",
            },
            Key {
                name: app::PLAY_FROM_SKIMMER,
                kind: Kind::Bool,
                default: Value::Bool(true),
                doc: "Space while skimming plays from the skimmer; off plays from the playhead.",
            },
            Key {
                name: app::LANGUAGE,
                kind: Kind::String,
                default: Value::String("system".to_string()),
                doc: "The interface language: system (follows the OS), en, zh-Hans, zh-Hant or ja.",
            },
            Key {
                name: app::MEDIA_LAYOUT,
                kind: Kind::String,
                default: Value::String("thumbnails".to_string()),
                doc: "How the Media panel shows its items: thumbnails (the default) or list.",
            },
            Key {
                name: export::FCPXML_ENABLED,
                kind: Kind::Bool,
                default: Value::Bool(false),
                doc: "Offer FCPXML Timeline in the export sheet's Format menu.",
            },
        ]
    });
    &TABLE
}

/// The key called `name`; `None` for a key this version does not know (a
/// newer version's key, which is preserved but not interpreted).
pub fn lookup(name: &str) -> Option<&'static Key> {
    all().iter().find(|key| key.name == name)
}

/// Whether `name` is a key of this version.
pub fn contains(name: &str) -> bool {
    lookup(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_their_defaults_have_their_type() {
        let table = all();
        for (index, key) in table.iter().enumerate() {
            assert_eq!(
                lookup(key.name),
                Some(key),
                "{} must be found by name",
                key.name
            );
            assert!(
                table[..index].iter().all(|other| other.name != key.name),
                "{} is listed twice",
                key.name
            );
            assert_eq!(
                key.default.kind(),
                Some(key.kind),
                "{}: default has another type",
                key.name
            );
            assert!(!key.doc.is_empty(), "{} has no doc", key.name);
            assert!(key.name.contains('.'), "{} is not in an area", key.name);
        }
        assert!(contains(app::THEME));
        assert!(!contains("future.key"));
        assert_eq!(lookup("future.key"), None);
    }
}
