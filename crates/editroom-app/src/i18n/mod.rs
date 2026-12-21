//! Interface languages: `zh-Hans` (Simplified Chinese), `zh-Hant`
//! (Traditional Chinese, Taiwan usage), `ja` (Japanese) and `en` (English).
//!
//! - `key.rs` lists every user-visible string as a [`Key`]; each language
//!   module is an exhaustive `match`, so a key without a translation does not
//!   compile.
//! - The active language is a process-wide value synced from the settings
//!   file key `app.language` on every render (`app.language = system` follows
//!   the OS preferred languages through `sys-locale`). Behaviour switches are
//!   file-based per the Owner's rule; no environment switch exists here.
//! - Placeholders are `{}` positional arguments. A sentence that changes
//!   word order across languages keeps the same argument order everywhere
//!   (the tests assert the placeholder signature is identical in all four
//!   languages). English plurals are key pairs through [`tr_plural`].
//!
//! Translation method: produced by the model for this project, reviewed
//! against `docs/I18N.md`'s glossary, **not proof-read by native speakers**
//! (see the document's unverified section).

pub mod key;
pub mod magic;

mod en;
mod ja;
mod zh_hans;
mod zh_hant;

pub use key::Key;

use std::sync::atomic::{AtomicU8, Ordering};

/// One interface language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    ZhHans,
    ZhHant,
    Ja,
}

impl Lang {
    /// Every fixed language choice in the settings-panel stepper order.
    #[allow(dead_code)] // used by the tables' tests and kept as the public order
    pub const ALL: [Lang; 4] = [Lang::En, Lang::ZhHans, Lang::ZhHant, Lang::Ja];

    /// The settings-file spelling (`app.language`'s value).
    pub fn as_str(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhHans => "zh-Hans",
            Lang::ZhHant => "zh-Hant",
            Lang::Ja => "ja",
        }
    }

    /// The language's own name, shown in the settings panel.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhHans => "简体中文",
            Lang::ZhHant => "繁體中文",
            Lang::Ja => "日本語",
        }
    }

    /// Parses a fixed setting value (`en`, `zh-Hans`, `zh-Hant`, `ja`).
    /// `system` is not a language; [`resolve`] handles it.
    pub fn parse_choice(text: &str) -> Option<Lang> {
        match text.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en-gb" => Some(Lang::En),
            "zh-hans" => Some(Lang::ZhHans),
            "zh-hant" => Some(Lang::ZhHant),
            "ja" => Some(Lang::Ja),
            _ => None,
        }
    }

    /// Maps one BCP-47 / POSIX locale tag to the supported language it
    /// selects, or `None` when the tag is not one of the four.
    ///
    /// `zh-Hans*`, `zh-CN`, `zh-SG` and a bare `zh` → Simplified;
    /// `zh-Hant*`, `zh-TW`, `zh-HK`, `zh-MO` → Traditional;
    /// `ja` / `ja-*` → Japanese; `en*` → English; anything else → `None`.
    pub fn from_locale(locale: &str) -> Option<Lang> {
        let tag = locale.trim().replace('_', "-").to_ascii_lowercase();
        let tag = tag.as_str();
        let base = tag.split(['-', '.', '@']).next().unwrap_or("");
        if base == "zh" {
            let parts: Vec<&str> = tag.split(['-', '.', '@']).collect();
            let region = parts.get(1).copied().unwrap_or("");
            if region == "hant" || matches!(region, "tw" | "hk" | "mo") {
                return Some(Lang::ZhHant);
            }
            if region == "hans" || matches!(region, "cn" | "sg") {
                return Some(Lang::ZhHans);
            }
            // A bare `zh` or an unknown Chinese region defaults to Simplified.
            return Some(Lang::ZhHans);
        }
        if base == "ja" {
            return Some(Lang::Ja);
        }
        if base == "en" {
            return Some(Lang::En);
        }
        None
    }

    /// Resolves `app.language`'s value: a fixed language, or `system` /
    /// anything unknown walking the OS preferred locales in order and
    /// falling back to English.
    pub fn resolve(choice: &str, system_locales: &[String]) -> Lang {
        let text = choice.trim();
        if !text.is_empty() && !text.eq_ignore_ascii_case("system") {
            return Lang::parse_choice(text).unwrap_or(Lang::En);
        }
        system_locales
            .iter()
            .find_map(|locale| Lang::from_locale(locale))
            .unwrap_or(Lang::En)
    }

    const fn index(self) -> u8 {
        match self {
            Lang::En => 0,
            Lang::ZhHans => 1,
            Lang::ZhHant => 2,
            Lang::Ja => 3,
        }
    }

    fn from_index(index: u8) -> Lang {
        match index {
            1 => Lang::ZhHans,
            2 => Lang::ZhHant,
            3 => Lang::Ja,
            _ => Lang::En,
        }
    }
}

/// The accepted `app.language` setting values (the stepper order).
pub const LANGUAGE_CHOICES: [&str; 5] = ["system", "en", "zh-Hans", "zh-Hant", "ja"];

/// The next / previous `app.language` value for the settings stepper (wraps).
pub fn cycle_language(current: &str, delta: i32) -> &'static str {
    let trimmed = current.trim();
    let index = LANGUAGE_CHOICES
        .iter()
        .position(|choice| choice.eq_ignore_ascii_case(trimmed))
        .unwrap_or(0) as i32;
    let len = LANGUAGE_CHOICES.len() as i32;
    LANGUAGE_CHOICES[((index + delta).rem_euclid(len)) as usize]
}

/// Whether `text` is one of the accepted `app.language` values.
pub fn is_language_choice(text: &str) -> bool {
    LANGUAGE_CHOICES
        .iter()
        .any(|choice| choice.eq_ignore_ascii_case(text.trim()))
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The active language (English until [`set_current`] / the first render).
pub fn current() -> Lang {
    Lang::from_index(CURRENT.load(Ordering::Relaxed))
}

/// Sets the active language.
pub fn set_current(lang: Lang) {
    CURRENT.store(lang.index(), Ordering::Relaxed);
}

/// The OS preferred locales, most preferred first (`sys-locale`, which is
/// already in `Cargo.lock` through `editroom-render`/`swash`).
pub fn system_locales() -> Vec<String> {
    sys_locale::get_locales().collect()
}

/// The language the settings file selects right now: `app.language` (default
/// `system`) resolved against the OS locales.
pub fn language_from_settings() -> Lang {
    let choice =
        editroom_settings::Settings::current().string(editroom_settings::keys::app::LANGUAGE);
    Lang::resolve(&choice, &system_locales())
}

/// Initializes the process-wide language from the settings file.
pub fn init_from_settings() {
    set_current(language_from_settings());
}

/// Translates `key` into `lang`.
pub fn tr(lang: Lang, key: Key) -> &'static str {
    match lang {
        Lang::En => en::tr(key),
        Lang::ZhHans => zh_hans::tr(key),
        Lang::ZhHant => zh_hant::tr(key),
        Lang::Ja => ja::tr(key),
    }
}

/// Translates `key` into the active language.
pub fn t(key: Key) -> &'static str {
    tr(current(), key)
}

/// Picks the singular or plural key: English uses `other` unless `n == 1`;
/// Chinese and Japanese do not inflect and their pair holds the same text.
pub fn tr_plural(lang: Lang, one: Key, other: Key, n: usize) -> &'static str {
    if lang == Lang::En && n != 1 {
        tr(lang, other)
    } else {
        tr(lang, one)
    }
}

/// [`tr_plural`] in the active language.
pub fn t_plural(one: Key, other: Key, n: usize) -> &'static str {
    tr_plural(current(), one, other, n)
}

/// One argument of [`fmt_text`]: the runtime stands in for `format!`,
/// whose format string must be a literal (our templates are translated at
/// run time). Supports `{}` and the precision/plus specifiers the templates
/// use (`{:.0}`, `{:.1}`, `{:.2}`, `{:+.0}`, `{:+.1}`, `{:+.2}`).
#[derive(Clone)]
pub enum Val {
    Text(String),
    F64(f64),
    I64(i64),
    U64(u64),
    Usize(usize),
}

impl Val {
    fn plain(&self) -> String {
        match self {
            Val::Text(text) => text.clone(),
            Val::F64(value) => format!("{value}"),
            Val::I64(value) => format!("{value}"),
            Val::U64(value) => format!("{value}"),
            Val::Usize(value) => format!("{value}"),
        }
    }

    fn numeric(&self) -> Option<f64> {
        match self {
            Val::F64(value) => Some(*value),
            Val::I64(value) => Some(*value as f64),
            Val::U64(value) => Some(*value as f64),
            Val::Usize(value) => Some(*value as f64),
            Val::Text(_) => None,
        }
    }
}

/// Values the `tf!` macro accepts as template arguments.
pub trait ToVal {
    fn to_val(&self) -> Val;
}

impl ToVal for str {
    fn to_val(&self) -> Val {
        Val::Text(self.to_string())
    }
}
impl ToVal for &str {
    fn to_val(&self) -> Val {
        Val::Text((*self).to_string())
    }
}
impl ToVal for String {
    fn to_val(&self) -> Val {
        Val::Text(self.clone())
    }
}
impl ToVal for &String {
    fn to_val(&self) -> Val {
        Val::Text((*self).clone())
    }
}
impl ToVal for Val {
    fn to_val(&self) -> Val {
        self.clone()
    }
}
impl ToVal for std::path::Display<'_> {
    fn to_val(&self) -> Val {
        Val::Text(self.to_string())
    }
}
impl ToVal for editroom_settings::SettingsError {
    fn to_val(&self) -> Val {
        Val::Text(self.to_string())
    }
}
impl ToVal for &editroom_settings::SettingsError {
    fn to_val(&self) -> Val {
        Val::Text(self.to_string())
    }
}
impl ToVal for bool {
    fn to_val(&self) -> Val {
        Val::Text(self.to_string())
    }
}
impl ToVal for f64 {
    fn to_val(&self) -> Val {
        Val::F64(*self)
    }
}
impl ToVal for f32 {
    fn to_val(&self) -> Val {
        Val::F64(f64::from(*self))
    }
}
impl ToVal for i64 {
    fn to_val(&self) -> Val {
        Val::I64(*self)
    }
}
impl ToVal for i32 {
    fn to_val(&self) -> Val {
        Val::I64(i64::from(*self))
    }
}
impl ToVal for u64 {
    fn to_val(&self) -> Val {
        Val::U64(*self)
    }
}
impl ToVal for u32 {
    fn to_val(&self) -> Val {
        Val::U64(u64::from(*self))
    }
}
impl ToVal for usize {
    fn to_val(&self) -> Val {
        Val::Usize(*self)
    }
}

/// Converts (`&T` where `T: ToVal`) to a `Val`; the `tf!` macro's helper.
pub fn to_val<T: ToVal + ?Sized>(value: &T) -> Val {
    value.to_val()
}

fn format_number(value: f64, plus: bool, precision: usize) -> String {
    match (plus, precision) {
        (true, 0) => format!("{value:+.0}"),
        (true, 1) => format!("{value:+.1}"),
        (true, 2) => format!("{value:+.2}"),
        (false, 0) => format!("{value:.0}"),
        (false, 1) => format!("{value:.1}"),
        (false, 2) => format!("{value:.2}"),
        (false, p) => format!("{value:.p$}"),
        (true, p) => format!("{value:+.p$}"),
    }
}

/// Builds a string from a translated template: `{}` takes the next argument
/// as-is, `{:.N}` / `{:+.N}` formats the next numeric argument with N decimal
/// places (the specifiers our tables use; the placeholder tests keep the
/// four languages' specs identical).
pub fn fmt_text(template: &str, args: &[Val]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    let mut next = 0usize;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let field = &after[..end];
        let arg = args.get(next);
        next += 1;
        match (field, arg) {
            (_, None) => {}
            ("", Some(value)) => out.push_str(&value.plain()),
            (spec, Some(value)) if spec.starts_with(':') => {
                let body = &spec[1..];
                let plus = body.starts_with('+');
                let body = body.trim_start_matches('+');
                let precision = body.strip_prefix('.').and_then(|p| p.parse::<usize>().ok());
                if body.is_empty() && !plus && precision.is_none() {
                    out.push_str(&value.plain());
                } else if let Some(number) = value.numeric() {
                    out.push_str(&format_number(number, plus, precision.unwrap_or(0)));
                } else {
                    out.push_str(&value.plain());
                }
            }
            (_, Some(value)) => out.push_str(&value.plain()),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// `format!` for a translated template: `tf!(i18n::t(Key::X), a, b)`.
#[macro_export]
macro_rules! tf {
    ($template:expr $(, $arg:expr)* $(,)?) => {
        $crate::i18n::fmt_text(
            $template,
            &[$($crate::i18n::to_val(&($arg))),*],
        )
    };
}

/// Font fallback families for the active language, tried after the primary
/// sans family so CJK glyphs use the region's face (Simplified vs Traditional
/// vs Japanese forms) instead of the OS preferences' face.
pub fn fallback_families(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::En => &[],
        Lang::ZhHans => &[
            "PingFang SC",
            "Hiragino Sans GB",
            "Heiti SC",
            "Noto Sans CJK SC",
            "Microsoft YaHei",
        ],
        Lang::ZhHant => &[
            "PingFang TC",
            "Hiragino Sans CNS",
            "Heiti TC",
            "Noto Sans CJK TC",
            "Microsoft JhengHei",
        ],
        Lang::Ja => &[
            "Hiragino Sans",
            "Hiragino Kaku Gothic ProN",
            "Yu Gothic",
            "Noto Sans CJK JP",
            "Meiryo",
        ],
    }
}

/// An inspector label column width for the active language: Japanese
/// katakana labels (`フェードイン`, `ハイライト`, `ミッドトーン`) are wider
/// than the English/Chinese ones, so the fixed columns grow by 28pt there.
pub fn label_width(base: f32) -> f32 {
    if current() == Lang::Ja {
        // 6-kana words (フェードイン, ミッドトーン) need ~66pt + padding.
        base + 28.0
    } else {
        base
    }
}

/// The fade-row label column width: Japanese `フェードイン`/`フェードアウト`
/// are 7 kana (~77pt), so that column grows by 38pt there.
pub fn fade_label_width(base: f32) -> f32 {
    if current() == Lang::Ja {
        base + 38.0
    } else {
        base
    }
}

/// An export option-label column width: the Japanese `クロップ中心 X` and
/// `トゥルーピーク` labels need a wider column than the English 86pt.
pub fn export_label_width(base: f32) -> f32 {
    if current() == Lang::Ja {
        base + 22.0
    } else {
        base
    }
}

/// The localized description of a settings key (`settings.doc.*`), keyed by
/// the stable `Key.name`; `None` for a key this version has no doc for.
/// `editroom-settings` keeps its English `Key.doc` unchanged (the public
/// contract); the app maps each name to its translation.
pub fn settings_doc_key(name: &str) -> Option<Key> {
    Some(match name {
        "magic.remoteEnabled" => Key::SettingsDocMagicRemoteEnabled,
        "magic.allowInsecureHttp" => Key::SettingsDocMagicAllowInsecureHttp,
        "magic.baseUrl" => Key::SettingsDocMagicBaseUrl,
        "magic.model" => Key::SettingsDocMagicModel,
        "magic.timeoutSeconds" => Key::SettingsDocMagicTimeoutSeconds,
        "magic.historyEnabled" => Key::SettingsDocMagicHistoryEnabled,
        "mcp.allowDownload" => Key::SettingsDocMcpAllowDownload,
        "mcp.port" => Key::SettingsDocMcpPort,
        "analysis.whisperEnabled" => Key::SettingsDocAnalysisWhisperEnabled,
        "analysis.whisperBin" => Key::SettingsDocAnalysisWhisperBin,
        "analysis.whisperModel" => Key::SettingsDocAnalysisWhisperModel,
        "analysis.whisperArgs" => Key::SettingsDocAnalysisWhisperArgs,
        "analysis.taggerCmd" => Key::SettingsDocAnalysisTaggerCmd,
        "analysis.taggerArgs" => Key::SettingsDocAnalysisTaggerArgs,
        "analysis.taggerUrl" => Key::SettingsDocAnalysisTaggerUrl,
        "analysis.taggerEnabled" => Key::SettingsDocAnalysisTaggerEnabled,
        "analysis.whisperFlavor" => Key::SettingsDocAnalysisWhisperFlavor,
        "analysis.whisperLanguage" => Key::SettingsDocAnalysisWhisperLanguage,
        "analysis.whisperTimeoutSecs" => Key::SettingsDocAnalysisWhisperTimeoutSecs,
        "analysis.cacheDir" => Key::SettingsDocAnalysisCacheDir,
        "app.theme" => Key::SettingsDocAppTheme,
        "app.audioScrubbing" => Key::SettingsDocAppAudioScrubbing,
        "app.filmstrips" => Key::SettingsDocAppFilmstrips,
        "app.snapping" => Key::SettingsDocAppSnapping,
        "app.skimming" => Key::SettingsDocAppSkimming,
        "app.playFromSkimmer" => Key::SettingsDocAppPlayFromSkimmer,
        "app.language" => Key::SettingsDocAppLanguage,
        "export.fcpxmlEnabled" => Key::SettingsDocExportFcpxmlEnabled,
        "app.mediaLayout" => Key::SettingsDocAppMediaLayout,
        _ => return None,
    })
}

/// The app-level key of a command of `editroom-editor`'s command table,
/// keyed by the stable command id. The command ids are the original's
/// `ShortcutAction` ids; `editroom-editor` keeps its English `title` (the
/// editor crate stays GUI-free and its public API untouched).
pub fn command_key(id: &str) -> Option<Key> {
    Some(match id {
        "new" => Key::CommandNew,
        "open" => Key::CommandOpen,
        "save" => Key::CommandSave,
        "saveAs" => Key::CommandSaveAs,
        "importMedia" => Key::CommandImportMedia,
        "export" => Key::CommandExport,
        "closeTab" => Key::CommandCloseTab,
        "previousTab" => Key::CommandPreviousTab,
        "nextTab" => Key::CommandNextTab,
        "undo" => Key::CommandUndo,
        "redo" => Key::CommandRedo,
        "playPause" => Key::CommandPlayPause,
        "stepBack" => Key::CommandStepBack,
        "stepForward" => Key::CommandStepForward,
        "previousEdit" => Key::CommandPreviousEdit,
        "nextEdit" => Key::CommandNextEdit,
        "goToStart" => Key::CommandGoToStart,
        "goToEnd" => Key::CommandGoToEnd,
        "loop" => Key::CommandLoop,
        "fullScreenViewer" => Key::CommandFullScreenViewer,
        "selectTool" => Key::CommandSelectTool,
        "cutTool" => Key::CommandCutTool,
        "thumbnails" => Key::CommandThumbnails,
        "snapping" => Key::CommandSnapping,
        "sticky" => Key::CommandSticky,
        "skimming" => Key::CommandSkimming,
        "audioScrubbing" => Key::CommandAudioScrubbing,
        "split" => Key::CommandSplit,
        "addDissolve" => Key::CommandAddDissolve,
        "evenOutLevels" => Key::CommandEvenOutLevels,
        "cutToBeat" => Key::CommandCutToBeat,
        "detachAudio" => Key::CommandDetachAudio,
        "duplicate" => Key::CommandDuplicate,
        "freezeFrame" => Key::CommandFreezeFrame,
        "reverse" => Key::CommandReverse,
        "copyProperties" => Key::CommandCopyProperties,
        "pasteProperties" => Key::CommandPasteProperties,
        "copyGrade" => Key::CommandCopyGrade,
        "pasteGrade" => Key::CommandPasteGrade,
        "matchSequence" => Key::CommandMatchSequence,
        "revealInMedia" => Key::CommandRevealInMedia,
        "delete" => Key::CommandDelete,
        "rippleDelete" => Key::CommandRippleDelete,
        "rippleTrimStart" => Key::CommandRippleTrimStart,
        "rippleTrimEnd" => Key::CommandRippleTrimEnd,
        "closeAllGaps" => Key::CommandCloseAllGaps,
        "addText" => Key::CommandAddText,
        "addSolid" => Key::CommandAddSolid,
        "captions" => Key::CommandCaptionsAdd,
        "addVideoTrack" => Key::CommandAddVideoTrack,
        "addAudioTrack" => Key::CommandAddAudioTrack,
        "addMarker" => Key::CommandAddMarker,
        "clearMarkers" => Key::CommandClearMarkers,
        "setIn" => Key::CommandSetIn,
        "setOut" => Key::CommandSetOut,
        "clearInOut" => Key::CommandClearInOut,
        "zoomIn" => Key::CommandZoomIn,
        "zoomOut" => Key::CommandZoomOut,
        "zoomToFit" => Key::CommandZoomToFit,
        _ => return None,
    })
}

/// The localized title of a command right now. `captions` toggles between
/// Add and Remove from the structured `removing_captions` state (never by
/// parsing a title string); an unknown id falls back to the id itself.
pub fn command_title(lang: Lang, id: &str, removing_captions: bool) -> String {
    if id == "captions" {
        return tr(
            lang,
            if removing_captions {
                Key::CommandCaptionsRemove
            } else {
                Key::CommandCaptionsAdd
            },
        )
        .to_string();
    }
    command_key(id)
        .map(|key| tr(lang, key).to_string())
        .unwrap_or_else(|| id.to_string())
}

/// The display title of a project: the default `"Untitled"` placeholder is
/// shown in the active language; a real project name (a file stem or path)
/// is shown as stored.
pub fn project_title(name: &str) -> String {
    project_title_in(current(), name)
}

/// [`project_title`] for an explicit language (pure; used by tests).
pub fn project_title_in(lang: Lang, name: &str) -> String {
    if name == "Untitled" {
        tr(lang, Key::ProjectUntitled).to_string()
    } else {
        name.to_string()
    }
}

/// The localized display name of one built-in grade look; unknown names
/// (including LUT paths) return `None` and are shown as stored.
pub fn look_name(look: &str) -> Option<&'static str> {
    look_name_for(current(), look)
}

/// [`look_name`] for an explicit language (pure; used by the Magic plan
/// description and its tests).
pub fn look_name_for(lang: Lang, look: &str) -> Option<&'static str> {
    let key = match look {
        "Warm film" => Key::InspectorLookWarmFilm,
        "Golden hour" => Key::InspectorLookGoldenHour,
        "Film print" => Key::InspectorLookFilmPrint,
        "Teal and orange" => Key::InspectorLookTealOrange,
        "Pastel" => Key::InspectorLookPastel,
        "Bleach bypass" => Key::InspectorLookBleachBypass,
        "Mono" => Key::InspectorLookMono,
        "Cool night" => Key::InspectorLookCoolNight,
        _ => return None,
    };
    Some(tr(lang, key))
}

/// Resolves `app.language = system` against an injected list of OS preferred
/// locales (most preferred first); English when none of them is supported.
/// Pure: the running poll passes `system_locales()`, tests pass literals.
pub fn resolve_system_lang_from(locales: &[String]) -> Lang {
    Lang::resolve("system", locales)
}

/// What the running language poll decides for one tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageFollow {
    /// The settings choice already resolves to the active language: no
    /// switch, no redraw, no menu rebuild.
    Unchanged,
    /// The choice (fixed, or `system` re-resolved against the OS preferred
    /// locales) now selects another language: the caller sets it, refreshes
    /// the windows and lets the menu poll rebuild the bar (its state carries
    /// the current language, so the rebuilt titles are localized).
    Switch(Lang),
}

/// The runtime language-follow decision for `app.language`'s `choice`
/// against the active `current` language and the injected OS preferred
/// locales: a fixed choice that differs from `current`, or `system`
/// re-resolved through [`resolve_system_lang_from`]. Pure; used by the 150 ms
/// poll in `main.rs` and by the unit tests in this module.
pub fn follow_language(choice: &str, current: Lang, system_locales: &[String]) -> LanguageFollow {
    let text = choice.trim();
    let resolved = if text.is_empty() || text.eq_ignore_ascii_case("system") {
        resolve_system_lang_from(system_locales)
    } else {
        Lang::parse_choice(text).unwrap_or(Lang::En)
    };
    if resolved == current {
        LanguageFollow::Unchanged
    } else {
        LanguageFollow::Switch(resolved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('}') else {
                break;
            };
            out.push(after[..end].to_string());
            rest = &after[end + 1..];
        }
        out
    }

    #[test]
    fn every_key_has_a_non_empty_translation_in_all_four_languages() {
        assert!(
            Key::ALL.len() >= 300,
            "key table shrunk? {}",
            Key::ALL.len()
        );
        let mut seen = std::collections::HashSet::new();
        for &key in Key::ALL {
            assert!(seen.insert(key), "duplicate key {key:?} in Key::ALL");
            for lang in Lang::ALL {
                let text = tr(lang, key);
                assert!(!text.is_empty(), "{key:?} is empty in {lang:?}");
                assert!(!text.trim().is_empty(), "{key:?} is blank in {lang:?}");
                // The clip-badge suffixes deliberately start with " · ".
                let badge = matches!(
                    key,
                    Key::TimelineBadgeFreeze
                        | Key::TimelineBadgeRev
                        | Key::TimelineBadgeRamp
                        | Key::MagicKeyEnvOnly
                );
                if !badge {
                    assert_eq!(text.trim(), text, "{key:?} has edge whitespace in {lang:?}");
                }
                assert!(
                    !text.chars().any(|c| c.is_control() && c != '\n'),
                    "{key:?} has a control character in {lang:?}"
                );
            }
        }
    }

    #[test]
    fn untitled_display_title_is_localized_while_real_names_pass_through() {
        for lang in Lang::ALL {
            assert_eq!(
                tr(lang, Key::ProjectUntitled),
                tr(lang, Key::ProjectUntitled)
            );
            assert!(!tr(lang, Key::ProjectUntitled).is_empty());
        }
        assert_eq!(tr(Lang::ZhHans, Key::ProjectUntitled), "未命名");
        assert_eq!(tr(Lang::ZhHant, Key::ProjectUntitled), "未命名");
        assert_eq!(tr(Lang::Ja, Key::ProjectUntitled), "名称未設定");
        assert_eq!(tr(Lang::En, Key::ProjectUntitled), "Untitled");
        assert_eq!(project_title_in(Lang::En, "Untitled"), "Untitled");
        assert_eq!(project_title_in(Lang::ZhHans, "Untitled"), "未命名");
        assert_eq!(project_title_in(Lang::ZhHant, "Untitled"), "未命名");
        assert_eq!(project_title_in(Lang::Ja, "Untitled"), "名称未設定");
        for lang in Lang::ALL {
            assert_eq!(project_title_in(lang, "My Film"), "My Film");
        }
    }

    #[test]
    fn placeholder_signatures_match_english_in_every_language() {
        for &key in Key::ALL {
            let en = placeholders(tr(Lang::En, key));
            for lang in [Lang::ZhHans, Lang::ZhHant, Lang::Ja] {
                let other = placeholders(tr(lang, key));
                assert_eq!(
                    en.len(),
                    other.len(),
                    "{key:?}: {} placeholders in English, {} in {lang:?}",
                    en.len(),
                    other.len()
                );
                for (a, b) in en.iter().zip(other.iter()) {
                    let same_kind = a.is_empty() == b.is_empty() && (a.is_empty() || a == b)
                        || (a.starts_with(':') && b.starts_with(':') && a == b);
                    assert!(
                        same_kind,
                        "{key:?}: placeholder {{{a}}} vs {{{b}}} in {lang:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn chinese_and_japanese_translations_are_actually_localized() {
        // Spot checks on the core UI terms from docs/I18N.md's glossary.
        assert_eq!(tr(Lang::ZhHans, Key::TitleSettings), "设置");
        assert_eq!(tr(Lang::ZhHant, Key::TitleSettings), "設定");
        assert_eq!(tr(Lang::Ja, Key::TitleSettings), "設定");
        assert_eq!(tr(Lang::ZhHant, Key::TitleExport), "匯出");
        assert_eq!(tr(Lang::ZhHant, Key::TitleMagic), "魔法");
        assert_eq!(tr(Lang::ZhHant, Key::LibraryMedia), "媒體");
        assert_eq!(tr(Lang::Ja, Key::TitleExport), "書き出し");
        assert_eq!(tr(Lang::ZhHans, Key::TitleExport), "导出");
        // Traditional uses Taiwan terms, not Simplified spellings.
        assert_eq!(tr(Lang::ZhHant, Key::InspectorFadeIn), "淡入");
        assert_eq!(tr(Lang::ZhHant, Key::CommandDuplicate), "建立副本");
        assert_eq!(tr(Lang::ZhHans, Key::CommandDuplicate), "创建副本");
    }

    #[test]
    fn system_locale_mapping_covers_the_requested_forms() {
        for tag in ["zh-Hans", "zh-Hans-CN", "zh-CN", "zh-SG", "zh_CN", "zh"] {
            assert_eq!(Lang::from_locale(tag), Some(Lang::ZhHans), "{tag}");
        }
        for tag in ["zh-Hant", "zh-Hant-TW", "zh-TW", "zh-HK", "zh-MO", "zh_HK"] {
            assert_eq!(Lang::from_locale(tag), Some(Lang::ZhHant), "{tag}");
        }
        for tag in ["ja", "ja-JP", "ja_JP"] {
            assert_eq!(Lang::from_locale(tag), Some(Lang::Ja), "{tag}");
        }
        for tag in ["en", "en-US", "en_GB"] {
            assert_eq!(Lang::from_locale(tag), Some(Lang::En), "{tag}");
        }
        for tag in ["fr", "de-DE", "", "ko"] {
            assert_eq!(Lang::from_locale(tag), None, "{tag}");
        }
    }

    #[test]
    fn resolve_choice_and_system_locale_lists() {
        let locales =
            |list: &[&str]| -> Vec<String> { list.iter().map(|s| (*s).to_string()).collect() };
        // Explicit choices win over the system list.
        assert_eq!(Lang::resolve("en", &locales(&["ja-JP"])), Lang::En);
        assert_eq!(Lang::resolve("zh-Hans", &locales(&["ja-JP"])), Lang::ZhHans);
        assert_eq!(Lang::resolve("zh-Hant", &locales(&["ja-JP"])), Lang::ZhHant);
        assert_eq!(Lang::resolve("ja", &locales(&["en-US"])), Lang::Ja);
        // system walks the list and skips unsupported locales.
        assert_eq!(
            Lang::resolve("system", &locales(&["fr-FR", "ja-JP"])),
            Lang::Ja
        );
        assert_eq!(
            Lang::resolve("system", &locales(&["de-DE", "zh-TW", "en-US"])),
            Lang::ZhHant
        );
        assert_eq!(
            Lang::resolve("system", &locales(&["en-US", "zh-CN"])),
            Lang::En
        );
        // Missing, unknown and empty inputs fall back to English.
        assert_eq!(Lang::resolve("system", &[]), Lang::En);
        assert_eq!(Lang::resolve("", &locales(&["ja-JP"])), Lang::Ja);
        assert_eq!(Lang::resolve("klingon", &locales(&["ja-JP"])), Lang::En);
    }

    #[test]
    fn system_language_follow_resolves_injected_locales_and_detects_changes() {
        let locales =
            |list: &[&str]| -> Vec<String> { list.iter().map(|s| (*s).to_string()).collect() };
        // Injected system lists: the first supported locale wins; unsupported
        // ones are skipped; nothing supported falls back to English.
        assert_eq!(
            resolve_system_lang_from(&locales(&["en-US", "ja-JP"])),
            Lang::En
        );
        assert_eq!(
            resolve_system_lang_from(&locales(&["fr-FR", "ja-JP"])),
            Lang::Ja
        );
        assert_eq!(
            resolve_system_lang_from(&locales(&["zh-TW", "en-US"])),
            Lang::ZhHant
        );
        assert_eq!(resolve_system_lang_from(&locales(&["de-DE"])), Lang::En);
        assert_eq!(resolve_system_lang_from(&[]), Lang::En);
        // Same resolution -> no switch signal (no redraw, no menu rebuild).
        assert_eq!(
            follow_language("system", Lang::En, &locales(&["en-US"])),
            LanguageFollow::Unchanged
        );
        assert_eq!(
            follow_language("system", Lang::Ja, &locales(&["ja-JP"])),
            LanguageFollow::Unchanged
        );
        // System preference moves en -> ja: switch signal.
        assert_eq!(
            follow_language("system", Lang::En, &locales(&["ja-JP"])),
            LanguageFollow::Switch(Lang::Ja)
        );
        // A fixed choice differing from the active language switches; the
        // same fixed choice stays quiet regardless of the system list.
        assert_eq!(
            follow_language("zh-Hant", Lang::En, &locales(&["en-US"])),
            LanguageFollow::Switch(Lang::ZhHant)
        );
        assert_eq!(
            follow_language("ja", Lang::Ja, &locales(&["en-US"])),
            LanguageFollow::Unchanged
        );
        // Unknown values resolve like `language_from_settings`: English.
        assert_eq!(
            follow_language("klingon", Lang::Ja, &locales(&["ja-JP"])),
            LanguageFollow::Switch(Lang::En)
        );
    }

    #[test]
    fn language_choice_validation_and_stepper() {
        for choice in LANGUAGE_CHOICES {
            assert!(is_language_choice(choice), "{choice}");
        }
        assert!(is_language_choice("ZH-HANS"));
        assert!(!is_language_choice("zh-Hans-TW"));
        assert!(!is_language_choice("fr"));
        assert!(!is_language_choice(""));
        assert_eq!(cycle_language("system", 1), "en");
        assert_eq!(cycle_language("en", 1), "zh-Hans");
        assert_eq!(cycle_language("zh-Hans", 1), "zh-Hant");
        assert_eq!(cycle_language("zh-Hant", 1), "ja");
        assert_eq!(cycle_language("ja", 1), "system");
        assert_eq!(cycle_language("system", -1), "ja");
        // An unknown value restarts at system.
        assert_eq!(cycle_language("klingon", 1), "en");
    }

    #[test]
    fn english_plurals_use_the_pair_and_cjk_does_not_inflect() {
        let one = Key::StatusClosedTabOne;
        let other = Key::StatusClosedTabOther;
        assert_eq!(
            tr_plural(Lang::En, one, other, 1),
            "Closed tab {}; {} tab open"
        );
        assert_eq!(
            tr_plural(Lang::En, one, other, 2),
            "Closed tab {}; {} tabs open"
        );
        assert_eq!(
            tr_plural(Lang::En, one, other, 0),
            "Closed tab {}; {} tabs open"
        );
        for lang in [Lang::ZhHans, Lang::ZhHant, Lang::Ja] {
            assert_eq!(tr_plural(lang, one, other, 1), tr(lang, one));
            assert_eq!(tr_plural(lang, one, other, 5), tr(lang, one));
            assert_eq!(tr(lang, one), tr(lang, other));
        }
    }

    #[test]
    fn every_settings_key_has_a_localized_doc() {
        for key in editroom_settings::keys::all() {
            let doc_key = settings_doc_key(key.name)
                .unwrap_or_else(|| panic!("no i18n doc key for settings key {}", key.name));
            for lang in Lang::ALL {
                assert!(!tr(lang, doc_key).is_empty());
            }
            // The English doc restates the settings crate's own doc; keep
            // them the same sentence modulo the trailing period wording.
            assert!(
                !key.doc.is_empty(),
                "settings key {} lost its English doc",
                key.name
            );
        }
        assert_eq!(editroom_settings::keys::all().len(), 29);
        assert!(settings_doc_key("future.key").is_none());
    }

    #[test]
    fn every_editor_command_id_has_a_localized_title() {
        let mut count = 0;
        for spec in editroom_editor::commands::commands() {
            let key = command_key(spec.id.0)
                .unwrap_or_else(|| panic!("no i18n key for command {}", spec.id.0));
            for lang in Lang::ALL {
                assert!(!tr(lang, key).is_empty(), "{} in {lang:?}", spec.id.0);
            }
            count += 1;
        }
        assert!(count >= 59, "command table unexpectedly small: {count}");
        assert_eq!(command_key("captions"), Some(Key::CommandCaptionsAdd));
        assert_eq!(command_key("nope"), None);
        assert_eq!(command_title(Lang::En, "captions", false), "Add Captions");
        assert_eq!(command_title(Lang::En, "captions", true), "Remove Captions");
        assert_eq!(command_title(Lang::ZhHans, "captions", true), "移除字幕");
        assert_eq!(command_title(Lang::En, "unknown-id", false), "unknown-id");
    }

    #[test]
    fn fallback_families_cover_each_cjk_language() {
        assert!(fallback_families(Lang::En).is_empty());
        assert!(fallback_families(Lang::ZhHans).contains(&"PingFang SC"));
        assert!(fallback_families(Lang::ZhHant).contains(&"PingFang TC"));
        assert!(fallback_families(Lang::Ja).contains(&"Hiragino Sans"));
        // Each CJK list names a Linux Noto family too.
        for lang in [Lang::ZhHans, Lang::ZhHant, Lang::Ja] {
            assert!(
                fallback_families(lang)
                    .iter()
                    .any(|family| family.starts_with("Noto Sans CJK")),
                "{lang:?} has no Noto CJK fallback"
            );
        }
        assert_eq!(label_width(54.0), 54.0);
        assert_eq!(export_label_width(86.0), 86.0);
    }

    #[test]
    fn look_names_translate_known_looks_and_pass_through_others() {
        assert_eq!(look_name("Warm film"), Some("Warm film"));
        assert_eq!(look_name("/tmp/x.cube"), None);
        assert!(look_name("Golden hour").is_some());
    }
}
