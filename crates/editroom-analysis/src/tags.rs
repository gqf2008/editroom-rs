//! Content tags (what a clip or photo shows) and the optional local taggers
//! that produce them.
//!
//! The original app labels media with Apple's Vision (`Engine/SceneTags.swift`):
//! tags with the frame time where they show, everyday-word aliases so that
//! "door" finds a "portal", singular/stem matching, and a "while typing"
//! prefix rule. That vocabulary and matching live here unchanged; the labels
//! come from an optional local model instead:
//!
//! - [`ExternalCmdTagger`] runs a user-configured command (an ONNX/CLIP
//!   wrapper script, `editroom-tagger`, ...) that prints JSON tags.
//! - The same type can talk to a local HTTP endpoint (`http://127.0.0.1:...`)
//!   that accepts a JSON request and returns JSON tags.
//!
//! No weights are shipped and no network service is contacted by default. A
//! machine with neither a command nor an endpoint gets
//! [`Tagger::status`]`().available == false` with a reason, and search falls
//! back to metadata, file names and transcript text (see `search`).

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::cache::fnv1a64;
use crate::cancel::CancelToken;
use crate::config::{
    AnalysisConfig, DEFAULT_TAGGER_TIMEOUT, SETTINGS_TAGGER_CMD, SETTINGS_TAGGER_ENABLED,
    SETTINGS_TAGGER_URL, disabled_reason, tagger_on_path,
};
use crate::error::{AnalysisError, Result};
use crate::provider::ProviderStatus;

/// What kind of thing a tag names (the original has one flat list; the kind
/// lets a local model say "person" or "object" explicitly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagKind {
    Scene,
    Object,
    Person,
    #[default]
    Other,
}

/// One tag: the name, how sure the provider is (0..=1), when in the file it
/// shows, what kind it is and which provider said so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    pub name: String,
    pub confidence: f64,
    #[serde(default)]
    pub times: Vec<f64>,
    #[serde(default)]
    pub kind: TagKind,
    #[serde(default)]
    pub source: String,
}

/// Everything known about what one asset shows.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AssetTags {
    #[serde(default)]
    pub tags: Vec<Tag>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub version: String,
}

impl AssetTags {
    /// Tags for one asset from `provider` at `version`.
    pub fn new(tags: Vec<Tag>, provider: impl Into<String>, version: impl Into<String>) -> Self {
        let mut out = AssetTags {
            tags: Vec::new(),
            provider: provider.into(),
            version: version.into(),
        };
        for mut tag in tags {
            tag.name = canonical_name(&tag.name);
            if tag.name.is_empty() {
                continue;
            }
            out.add_tag(tag);
        }
        out
    }

    /// Merges one tag in: same name keeps the higher confidence and the union
    /// of times (the original `SceneTags.add`).
    pub fn add_tag(&mut self, tag: Tag) {
        let name = canonical_name(&tag.name);
        if name.is_empty() {
            return;
        }
        if let Some(existing) = self.tags.iter_mut().find(|item| item.name == name) {
            let incoming_surer = tag.confidence > existing.confidence;
            existing.confidence = existing.confidence.max(tag.confidence);
            for time in tag.times {
                if !existing.times.contains(&time) {
                    existing.times.push(time);
                }
            }
            if existing.source.is_empty() && !tag.source.is_empty() {
                existing.source = tag.source;
            }
            if tag.kind != TagKind::Other && (existing.kind == TagKind::Other || incoming_surer) {
                existing.kind = tag.kind;
            }
        } else {
            self.tags.push(Tag { name, ..tag });
        }
    }

    /// The surest `n` tag names, for a short summary.
    pub fn top(&self, n: usize) -> Vec<String> {
        let mut sorted: Vec<&Tag> = self.tags.iter().collect();
        sorted.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        sorted
            .into_iter()
            .take(n)
            .map(|tag| tag.name.clone())
            .collect()
    }

    /// Whether one of the tags is this word, or starts with it while typing
    /// ("po" for "pool"), through aliases and stem matching
    /// (`SceneTags.shows`).
    pub fn shows(&self, word: &str, typing: bool) -> bool {
        !self.matching_with(word, typing).is_empty()
    }

    /// The tags that match a word as `shows` does, for saying where in the
    /// file it shows.
    pub fn matching(&self, word: &str) -> Vec<Tag> {
        self.matching_with(word, false)
    }

    /// [`AssetTags::matching`] with the typing rule. A multi-word query
    /// matches a tag when every word matches one of its name words or
    /// aliases ("swimming po" finds "swimming pool" while typing).
    pub fn matching_with(&self, word: &str, typing: bool) -> Vec<Tag> {
        let query = word.trim().to_lowercase();
        if query.chars().count() < 2 {
            return Vec::new();
        }
        let tokens: Vec<String> = query.split_whitespace().map(singular).collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        self.tags
            .iter()
            .filter(|tag| {
                tokens
                    .iter()
                    .all(|token| tag_name_shows(&tag.name, token, typing))
            })
            .cloned()
            .collect()
    }
}

/// Normalises a tag name: lowercase, underscores as spaces, trimmed.
fn canonical_name(name: &str) -> String {
    name.to_lowercase()
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a tag name (or one of its words, or one of its aliases) matches
/// the already-lowercased query.
fn tag_name_shows(tag_name: &str, query: &str, typing: bool) -> bool {
    let mut parts: Vec<String> = tag_name.split(' ').map(str::to_owned).collect();
    for alias in aliases(tag_name) {
        parts.extend(alias.split(' ').map(str::to_owned));
    }
    parts.into_iter().any(|part| {
        part == query
            || singular(&part) == query
            || (typing && part.starts_with(query))
            || same_stem(&part, query)
    })
}

/// The same word in another form ("laughing" and "laughter", "smile" and
/// "smiling"), for longer words (`SceneTags.sameStem`).
pub fn same_stem(a: &str, b: &str) -> bool {
    if a.chars().count() < 5 || b.chars().count() < 5 {
        return false;
    }
    fn stem(word: &str) -> String {
        let mut word = word.to_owned();
        for end in ["ing", "ter", "ers", "er", "ed", "es", "s"] {
            if word.chars().count() > end.chars().count() + 3 && word.ends_with(end) {
                let keep = word.len() - end.len();
                word.truncate(keep);
                break;
            }
        }
        if word.ends_with('e') && word.chars().count() > 4 {
            word.pop();
        }
        word
    }
    stem(a) == stem(b)
}

/// Drops a trailing plural `s` (`SceneTags.singular`).
pub fn singular(word: &str) -> String {
    if word.chars().count() > 3 && word.ends_with('s') && !word.ends_with("ss") {
        let mut out = word.to_owned();
        out.pop();
        out
    } else {
        word.to_owned()
    }
}

/// Everyday words for model labels, so a search for "door" finds a "portal"
/// (`SceneTags.aliases`, copied from the original).
pub fn aliases(name: &str) -> &'static [&'static str] {
    match name {
        "portal" => &["door", "doorway", "entrance", "gate"],
        "conveyance" => &["vehicle", "transport"],
        "people" => &["person", "man", "woman", "guy", "girl", "friends", "crowd"],
        "adult" => &["person", "man", "woman", "guy", "girl"],
        "child" => &["kid", "kids", "boy", "girl", "baby"],
        "structure" => &["building", "architecture"],
        "housing" => &["house", "home", "building"],
        "building" => &["house"],
        "sky" => &["clouds"],
        "water body" => &["water", "lake", "sea", "ocean"],
        "swimming pool" => &["pool", "swim"],
        "automobile" => &["car", "vehicle"],
        "vehicle" => &["car"],
        "aircraft" => &["plane", "airplane", "helicopter", "vehicle"],
        "rotorcraft" => &["helicopter", "vehicle"],
        "foliage" => &["plants", "leaves", "trees"],
        "plant" => &["plants", "greenery"],
        "food" => &["meal", "eating", "dinner", "lunch", "breakfast"],
        "drink" => &["drinks", "cocktail", "bar"],
        "nightclub" => &["club", "party"],
        "concert" => &["gig", "show", "music", "festival"],
        "selfie" => &["vlog", "talking"],
        "sunset sunrise" => &["sunset", "sunrise", "golden hour"],
        "snow" => &["winter"],
        "beach" => &["sand", "ocean", "sea"],
        "dog" => &["puppy"],
        "cat" => &["kitten"],
        "rollercoaster" => &["ride", "roller", "coaster", "theme park", "amusement"],
        "carousel" => &["ride", "merry"],
        "ferris wheel" => &["ride"],
        "amusement park" => &["ride", "theme", "fair", "funfair", "carnival", "amusement"],
        "fairground" => &["ride", "fair", "funfair", "carnival"],
        "go kart" => &["ride", "karting", "racing", "vehicle"],
        "trampoline" => &["jumping", "bounce"],
        "celebration" => &["party", "birthday", "celebrate", "festival"],
        "cake" => &["birthday", "dessert"],
        "fireworks" => &["celebration", "festival"],
        "wedding" => &["marriage", "ceremony"],
        "bride" => &["wedding"],
        "graduation" => &["ceremony"],
        "crowd" => &["audience", "festival"],
        "dancing" => &["dance", "dancer", "party"],
        "breakdancing" => &["dance", "dancing"],
        "ballet dancer" => &["dance", "dancing"],
        "karaoke" => &["singing", "sing"],
        "microphone" => &["singing", "speech", "podcast"],
        "musical instrument" => &["music", "band"],
        "guitar" => &["music", "band"],
        "piano" => &["music"],
        "drum" => &["music", "band"],
        "sport" => &["sports", "game", "match"],
        "soccer" => &["football", "sports", "game"],
        "football" => &["sports", "game"],
        "basketball" => &["sports", "game"],
        "tennis" => &["sports"],
        "golf" => &["sports"],
        "stadium" => &["arena", "game", "match"],
        "skateboarding" => &["skate", "skating", "skateboard"],
        "cycling" => &["bike", "biking", "bicycle", "riding"],
        "bicycle" => &["bike", "vehicle"],
        "motorcycle" => &["motorbike", "bike", "riding", "vehicle"],
        "hiking" => &["hike", "trail", "walk"],
        "mountain" => &["hills"],
        "forest" => &["woods", "trees"],
        "park" => &["outdoors"],
        "cityscape" => &["city", "skyline", "downtown", "urban"],
        "skyscraper" => &["city", "tower", "downtown"],
        "street" => &["city", "road"],
        "night sky" => &["stars"],
        "waterfall" => &["falls"],
        "ocean" => &["sea", "water"],
        "lake" => &["water"],
        "river" => &["water", "stream"],
        "surfing" => &["surf", "waves"],
        "diving" => &["scuba", "underwater"],
        "snorkeling" => &["snorkel", "underwater"],
        "swimming" => &["swim"],
        "skiing" => &["ski", "winter"],
        "snowboarding" => &["snowboard", "snow", "winter"],
        "jetski" => &["jet", "water", "vehicle"],
        "boat" => &["boating", "sailing", "vehicle"],
        "sailboat" => &["sailing", "boat", "vehicle"],
        "yacht" => &["boat", "sailing", "vehicle"],
        "cruise ship" => &["cruise", "boat", "vehicle"],
        "kayak" => &["kayaking", "paddling", "vehicle"],
        "canoe" => &["paddling", "boat", "vehicle"],
        "camping" => &["camp", "tent", "outdoors"],
        "tent" => &["camping"],
        "fire" => &["campfire", "bonfire"],
        "airplane" => &["plane", "flight", "flying", "vehicle"],
        "airport" => &["flight", "travel"],
        "train" => &["railway", "travel", "vehicle"],
        "restaurant" => &["dinner", "eating", "dining"],
        "coffee" => &["cafe"],
        "cocktail" => &["drinks", "bar"],
        "wine" => &["drinks"],
        "beer" => &["drinks", "bar"],
        "museum" => &["gallery", "art"],
        "painting" => &["art"],
        "monument" => &["landmark", "sightseeing"],
        "statue" => &["landmark", "sculpture"],
        "castle" => &["landmark"],
        "ruins" => &["landmark", "history"],
        "zoo" => &["animals"],
        "aquarium" => &["fish", "animals"],
        "horse" => &["riding"],
        "baby" => &["newborn", "infant"],
        "teen" => &["teenager"],
        "yoga" => &["workout", "exercise", "stretching"],
        "screenshot" => &["screen", "recording"],
        "laptop" => &["computer", "screen"],
        "playground" => &["kids"],
        "garden" => &["flowers", "plants"],
        "car" => &["vehicle"],
        "laughter" => &["laughing", "laugh", "funny"],
        "smiles" => &["smiling", "smile", "happy"],
        "smile" => &["smiling", "happy"],
        "excitement" => &["excited", "happy"],
        "fun" => &["happy", "funny"],
        "bus" => &["vehicle"],
        "truck" => &["vehicle"],
        "semi truck" => &["vehicle"],
        "police car" => &["vehicle"],
        "formula one car" => &["vehicle"],
        "helicopter" => &["vehicle"],
        _ => &[],
    }
}

/// One tagging request: which file, how long it is, which times to sample
/// and how many frames a provider should look at.
#[derive(Debug, Clone, PartialEq)]
pub struct TagRequest {
    pub asset_path: PathBuf,
    /// Media duration in seconds when known, used for the default sample times.
    pub duration: Option<f64>,
    /// Explicit sample times (seconds); empty means "evenly spread `frames` times".
    pub times: Vec<f64>,
    /// How many frames to sample when `times` is empty.
    pub frames: usize,
}

impl TagRequest {
    /// A request for `asset_path`: 8 evenly spread frames unless changed.
    pub fn new(asset_path: impl Into<PathBuf>) -> Self {
        TagRequest {
            asset_path: asset_path.into(),
            duration: None,
            times: Vec::new(),
            frames: 8,
        }
    }

    /// Sets the duration used for evenly spread sample times.
    pub fn duration(mut self, duration: f64) -> Self {
        self.duration = Some(duration);
        self
    }

    /// Samples these explicit times (seconds) instead of the default grid.
    pub fn times(mut self, times: Vec<f64>) -> Self {
        self.times = times;
        self
    }

    /// Number of evenly spread frames when times are not given.
    pub fn frames(mut self, frames: usize) -> Self {
        self.frames = frames;
        self
    }

    /// The sample times this request stands for: the explicit list, or the
    /// original's grid when a duration is known (`(i + 0.5) * duration / n`,
    /// clamped to 1..=20 samples), or empty when neither is available.
    pub fn sample_times(&self) -> Vec<f64> {
        let explicit: Vec<f64> = self
            .times
            .iter()
            .copied()
            .filter(|time| time.is_finite())
            .collect();
        if !explicit.is_empty() {
            return explicit;
        }
        let Some(duration) = self
            .duration
            .filter(|value| value.is_finite() && *value > 0.0)
        else {
            return Vec::new();
        };
        let count = self.frames.clamp(1, 20);
        (0..count)
            .map(|index| duration * (index as f64 + 0.5) / count as f64)
            .collect()
    }
}

/// A content tagger (e.g. a local ONNX/CLIP wrapper command or HTTP endpoint).
pub trait Tagger {
    /// Stable tagger name used in cache keys and status lines.
    fn name(&self) -> &str;
    /// Version identity folded into cache keys.
    fn version(&self) -> &str;
    /// Whether the tagger can run right now, and why not.
    fn status(&self) -> ProviderStatus;
    /// Convenience for [`Tagger::status`]`().available`.
    fn available(&self) -> bool {
        self.status().available
    }
    /// Tags one asset.
    fn tag(&self, request: &TagRequest) -> Result<AssetTags>;
    /// [`Tagger::tag`] with an external cancel token: a running tagger
    /// command is killed (its whole process group / tree) and the call
    /// returns [`AnalysisError::Cancelled`] as soon as `cancel` fires. The
    /// default keeps the provider's own `tag` (no interruptible child).
    fn tag_with_cancel(&self, request: &TagRequest, cancel: &CancelToken) -> Result<AssetTags> {
        if cancel.is_cancelled() {
            return Err(AnalysisError::Cancelled);
        }
        self.tag(request)
    }
}

/// How an [`ExternalCmdTagger`] reaches the local model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaggerBackend {
    /// Run a program with a template of arguments and read JSON tags from
    /// its stdout. Placeholders: `{input}`, `{duration}`, `{times}`, `{frames}`.
    Command {
        program: PathBuf,
        args: Vec<String>,
        timeout: Duration,
    },
    /// POST a JSON request to a local loopback HTTP endpoint
    /// (`http://127.0.0.1:port/path`, `http://localhost:port/path` or
    /// `http://[::1]:port/path`) and read JSON tags from the response.
    Http { url: String, timeout: Duration },
}

/// A tagger backed by a locally installed command or HTTP endpoint
/// (compatible with ONNX/CLIP wrapper scripts). Discovered from
/// `analysis.taggerCmd` / `analysis.taggerUrl` in the settings file (with
/// `EDITROOM_TAGGER_CMD` / `EDITROOM_TAGGER_URL` as the environment fallback)
/// or `editroom-tagger` on PATH; no model is bundled and no remote service is
/// contacted.
#[derive(Debug, Clone)]
pub struct ExternalCmdTagger {
    backend: Option<TaggerBackend>,
    name: String,
    version: String,
    reason: Option<String>,
}

/// Default argument template for a command tagger.
pub const DEFAULT_TAGGER_ARGS: &[&str] = &[
    "--input",
    "{input}",
    "--duration",
    "{duration}",
    "--times",
    "{times}",
    "--frames",
    "{frames}",
];

impl ExternalCmdTagger {
    /// A tagger running `program` with the default argument template.
    pub fn command(program: impl Into<PathBuf>) -> Self {
        let program = program.into();
        let args = DEFAULT_TAGGER_ARGS
            .iter()
            .map(|arg| (*arg).to_owned())
            .collect();
        Self::with_backend(TaggerBackend::Command {
            program,
            args,
            timeout: Duration::from_secs(120),
        })
    }

    /// A tagger running `program` with a custom argument template.
    pub fn command_with_args(
        program: impl Into<PathBuf>,
        args: Vec<String>,
        timeout: Duration,
    ) -> Self {
        Self::with_backend(TaggerBackend::Command {
            program: program.into(),
            args,
            timeout,
        })
    }

    /// A tagger talking to a local HTTP endpoint.
    pub fn http(url: impl Into<String>) -> Self {
        let url = url.into();
        let name = format!("http-tagger({url})");
        Self::with_name(
            Some(TaggerBackend::Http {
                url,
                timeout: Duration::from_secs(120),
            }),
            name,
        )
    }

    /// A tagger that is always unavailable, for the degraded path.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        ExternalCmdTagger {
            backend: None,
            name: "external-cmd-tagger".to_owned(),
            version: "unavailable".to_owned(),
            reason: Some(reason.into()),
        }
    }

    /// The tagger described by an [`AnalysisConfig`] ([`AnalysisConfig::load`]:
    /// settings file first, `EDITROOM_TAGGER_*` as the fallback), searching
    /// `PATH` for `editroom-tagger` when neither names one.
    pub fn discover() -> Self {
        Self::from_config(&AnalysisConfig::load())
    }

    /// The tagger described by `config`, searching only `dirs` for the
    /// `editroom-tagger` executable (tests pass a private folder).
    ///
    /// Resolution order: the command (`analysis.taggerCmd`, with
    /// `analysis.taggerArgs` as its argument template), else the local HTTP
    /// endpoint (`analysis.taggerUrl`), else `editroom-tagger` on `dirs`.
    /// With `tagger_enabled == false` (the settings-file switch) or none of
    /// those, the tagger reports itself unavailable with a reason, which is
    /// the signal for degraded search.
    pub fn from_config_in(config: &AnalysisConfig, dirs: &[PathBuf]) -> Self {
        if !config.tagger_enabled {
            return Self::unavailable(format!(
                "content tagging is {}; searching metadata, file names and transcripts only",
                disabled_reason(SETTINGS_TAGGER_ENABLED)
            ));
        }
        let default_args: Vec<String> = DEFAULT_TAGGER_ARGS
            .iter()
            .map(|arg| (*arg).to_owned())
            .collect();
        // `analysis.taggerArgs` is documented as extra arguments and works
        // as one: without a placeholder they are appended after the default
        // template; with a `{input}`-style placeholder the whole list is a
        // template that replaces the default (the historical behaviour).
        let args = match &config.tagger_args {
            Some(args)
                if args
                    .iter()
                    .any(|arg| contains_placeholder(arg, TAGGER_PLACEHOLDERS)) =>
            {
                args.clone()
            }
            Some(args) => default_args
                .iter()
                .cloned()
                .chain(args.iter().cloned())
                .collect(),
            None => default_args,
        };
        if let Some(program) = &config.tagger_cmd {
            if !program.is_file() {
                return Self::unavailable(format!(
                    "the tagger command ({SETTINGS_TAGGER_CMD}; environment fallback EDITROOM_TAGGER_CMD) points to {} which does not exist",
                    program.display()
                ));
            }
            return Self::command_with_args(program.clone(), args, DEFAULT_TAGGER_TIMEOUT);
        }
        if let Some(url) = &config.tagger_url {
            return Self::http(url.clone());
        }
        if let Some(program) = tagger_on_path(dirs) {
            return Self::command_with_args(program, args, DEFAULT_TAGGER_TIMEOUT);
        }
        Self::unavailable(format!(
            "no local tagger configured: set {SETTINGS_TAGGER_CMD} or {SETTINGS_TAGGER_URL} in the settings file (environment fallback: EDITROOM_TAGGER_CMD or EDITROOM_TAGGER_URL), or install editroom-tagger on PATH; searching metadata, file names and transcripts only"
        ))
    }

    /// The tagger described by `config`, searching `PATH` for
    /// `editroom-tagger`.
    pub fn from_config(config: &AnalysisConfig) -> Self {
        Self::from_config_in(config, &path_dirs())
    }

    /// [`ExternalCmdTagger::discover`] searching only `dirs` for the
    /// `editroom-tagger` executable (tests pass a private folder).
    pub fn discover_in(dirs: &[PathBuf]) -> Self {
        Self::from_config_in(&AnalysisConfig::load(), dirs)
    }

    /// A tagger with an explicit backend, named after it.
    pub fn with_backend(backend: TaggerBackend) -> Self {
        let name = match &backend {
            TaggerBackend::Command { program, .. } => {
                format!("cmd-tagger({})", program.display())
            }
            TaggerBackend::Http { url, .. } => format!("http-tagger({url})"),
        };
        Self::with_name(Some(backend), name)
    }

    fn with_name(backend: Option<TaggerBackend>, name: String) -> Self {
        let mut hasher_input = String::new();
        let mut missing = None;
        match &backend {
            Some(TaggerBackend::Command { program, args, .. }) => {
                hasher_input.push_str("cmd\n");
                hasher_input.push_str(&program.to_string_lossy());
                hasher_input.push('\n');
                hasher_input.push_str(&args.join("\u{1f}"));
                if !program.is_file() {
                    missing = Some(format!("tagger program not found: {}", program.display()));
                } else if let Ok(meta) = std::fs::metadata(program) {
                    hasher_input.push_str(&format!(
                        "\n{}:{}",
                        meta.len(),
                        meta.modified()
                            .ok()
                            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|delta| delta.as_secs())
                            .unwrap_or(0)
                    ));
                }
                // Static path arguments (the wrapper script, a model
                // directory, ...) are part of the provider identity too, so
                // replacing the script or the weights invalidates cached
                // tags without needing a new settings key.
                for arg in args {
                    if arg.trim().is_empty() || arg.contains('{') || arg.contains('}') {
                        continue;
                    }
                    if let Some(identity) = static_path_identity(Path::new(arg)) {
                        hasher_input.push_str("\npatharg:");
                        hasher_input.push_str(&identity);
                    }
                }
            }
            Some(TaggerBackend::Http { url, .. }) => {
                hasher_input.push_str("http\n");
                hasher_input.push_str(url);
                if let Err(error) = parse_loopback_http_url(url) {
                    missing = Some(error.to_string());
                }
            }
            None => hasher_input.push_str("none"),
        }
        let version = format!(
            "external-cmd-tagger/v2/{:016x}",
            fnv1a64(hasher_input.as_bytes())
        );
        ExternalCmdTagger {
            backend,
            name,
            version,
            reason: missing,
        }
    }

    /// The backend, when one is configured.
    pub fn backend(&self) -> Option<&TaggerBackend> {
        self.backend.as_ref()
    }

    fn expand_args(&self, request: &TagRequest, args: &[String]) -> Vec<String> {
        let times: Vec<String> = request
            .sample_times()
            .into_iter()
            .map(|time| format!("{time:.2}"))
            .collect();
        let duration = request
            .duration
            .filter(|value| value.is_finite())
            .map(|value| format!("{value:.3}"))
            .unwrap_or_else(|| "0".to_owned());
        let input = request.asset_path.to_string_lossy().into_owned();
        let times_text = times.join(",");
        let frames_text = request.frames.to_string();
        let vars = [
            ("input", input.as_str()),
            ("duration", duration.as_str()),
            ("times", times_text.as_str()),
            ("frames", frames_text.as_str()),
        ];
        args.iter()
            .map(|arg| expand_placeholders(arg, &vars))
            .collect()
    }
}

fn modified_nanos(meta: &std::fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|delta| delta.as_nanos())
        .unwrap_or(0)
}

fn collect_dir_identity(dir: &Path, prefix: &str, depth: u8, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<(String, PathBuf)> = entries
        .flatten()
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )
        })
        .collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path) in names {
        if out.len() >= 64 {
            return;
        }
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_file() {
            out.push(format!(
                "file:{relative}:{}:{}",
                meta.len(),
                modified_nanos(&meta)
            ));
        } else if meta.is_dir() && depth < 2 {
            out.push(format!("dir:{relative}:{}", modified_nanos(&meta)));
            collect_dir_identity(&path, &relative, depth + 1, out);
        }
    }
}

/// Identity of a static path argument in a command tagger's template: a file
/// (path, size, mtime) or a directory (its entries up to two levels, sorted,
/// capped at 64 entries). `None` for tokens that are not existing paths.
pub(crate) fn static_path_identity(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_file() {
        return Some(format!(
            "file:{}:{}:{}",
            path.display(),
            meta.len(),
            modified_nanos(&meta)
        ));
    }
    if meta.is_dir() {
        let mut parts = vec![format!("dir:{}:{}", path.display(), modified_nanos(&meta))];
        collect_dir_identity(path, "", 0, &mut parts);
        parts.sort();
        parts.truncate(66);
        return Some(parts.join("\n"));
    }
    None
}

impl Tagger for ExternalCmdTagger {
    fn name(&self) -> &str {
        &self.name
    }

    fn version(&self) -> &str {
        &self.version
    }

    fn status(&self) -> ProviderStatus {
        if let Some(reason) = &self.reason {
            return ProviderStatus::unavailable(&self.name, reason.clone());
        }
        match &self.backend {
            Some(TaggerBackend::Command { program, .. }) if !program.is_file() => {
                ProviderStatus::unavailable(
                    &self.name,
                    format!("tagger program not found: {}", program.display()),
                )
            }
            Some(_) => ProviderStatus::available(&self.name, &self.version),
            None => {
                ProviderStatus::unavailable(&self.name, "no local tagger backend is configured")
            }
        }
    }

    fn tag(&self, request: &TagRequest) -> Result<AssetTags> {
        self.tag_with_cancel(request, &CancelToken::new())
    }

    fn tag_with_cancel(&self, request: &TagRequest, cancel: &CancelToken) -> Result<AssetTags> {
        let status = self.status();
        if !status.available {
            return Err(AnalysisError::Unavailable(
                status
                    .reason
                    .unwrap_or_else(|| "tagger unavailable".to_owned()),
            ));
        }
        let Some(backend) = &self.backend else {
            return Err(AnalysisError::Unavailable("tagger unavailable".to_owned()));
        };
        if cancel.is_cancelled() {
            return Err(AnalysisError::Cancelled);
        }
        let body = match backend {
            TaggerBackend::Command {
                program,
                args,
                timeout,
            } => {
                let expanded = self.expand_args(request, args);
                let output = run_command_cancellable(
                    program,
                    &expanded,
                    *timeout,
                    &self.name,
                    Some(cancel),
                )?;
                output.stdout
            }
            TaggerBackend::Http { url, timeout } => {
                let times = request.sample_times();
                let payload = serde_json::json!({
                    "path": request.asset_path.to_string_lossy(),
                    "duration": request.duration,
                    "times": times,
                    "frames": request.frames,
                });
                // The HTTP endpoint is loopback-only; the read loop polls
                // the cancel token every 50 ms alongside its total `timeout`
                // budget, so a stalled/dripping local endpoint is cancelled
                // within milliseconds too.
                http_post_json_cancellable(
                    url,
                    &payload.to_string(),
                    *timeout,
                    &self.name,
                    Some(cancel),
                )?
            }
        };
        if cancel.is_cancelled() {
            return Err(AnalysisError::Cancelled);
        }
        parse_tags_json(&body, &self.name, &self.version)
    }
}

/// Parses tagger output. Accepts `{"tags":[{...}]}`, `{"tags":[...]}`, a bare
/// array of tags, or `{"name": [...], ...}`-style wrappers. Per tag:
/// `name` (or `label`), `confidence` (or `score`, 0..=1 or 0..=100), `times`
/// (or `at`), `kind` (`scene`/`object`/`person`/`other`), `source`.
pub fn parse_tags_json(text: &str, provider: &str, version: &str) -> Result<AssetTags> {
    let root: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|error| AnalysisError::Provider {
            provider: provider.to_owned(),
            message: format!("tagger output is not JSON: {error}"),
        })?;
    let list = match &root {
        serde_json::Value::Array(list) => list.clone(),
        serde_json::Value::Object(map) => {
            if let Some(tags) = map.get("tags").and_then(|value| value.as_array()) {
                tags.clone()
            } else if let Some(tags) = map.get("labels").and_then(|value| value.as_array()) {
                tags.clone()
            } else if let Some(tags) = map.get("results").and_then(|value| value.as_array()) {
                tags.clone()
            } else {
                return Err(AnalysisError::Provider {
                    provider: provider.to_owned(),
                    message: "tagger JSON has no \"tags\" array".to_owned(),
                });
            }
        }
        _ => {
            return Err(AnalysisError::Provider {
                provider: provider.to_owned(),
                message: "tagger JSON must be an array or an object with a \"tags\" array"
                    .to_owned(),
            });
        }
    };
    let mut parsed = Vec::new();
    for item in list {
        let serde_json::Value::Object(map) = item else {
            continue;
        };
        let name = map
            .get("name")
            .or_else(|| map.get("label"))
            .and_then(|value| value.as_str())
            .map(str::to_owned);
        let Some(name) = name else { continue };
        let mut confidence = map
            .get("confidence")
            .or_else(|| map.get("score"))
            .or_else(|| map.get("probability"))
            .and_then(|value| value.as_f64())
            .unwrap_or(0.5);
        if confidence > 1.0 {
            confidence /= 100.0;
        }
        let confidence = confidence.clamp(0.0, 1.0);
        let times = map
            .get("times")
            .or_else(|| map.get("at"))
            .map(parse_times)
            .unwrap_or_default();
        let kind = map
            .get("kind")
            .or_else(|| map.get("category"))
            .and_then(|value| value.as_str())
            .map(parse_kind)
            .unwrap_or_default();
        let source = map
            .get("source")
            .and_then(|value| value.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| provider.to_owned());
        parsed.push(Tag {
            name,
            confidence,
            times,
            kind,
            source,
        });
    }
    Ok(AssetTags::new(parsed, provider, version))
}

fn parse_times(value: &serde_json::Value) -> Vec<f64> {
    match value {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_f64())
            .filter(|time| time.is_finite())
            .collect(),
        serde_json::Value::Number(_) => value
            .as_f64()
            .filter(|time| time.is_finite())
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_kind(text: &str) -> TagKind {
    match text.trim().to_lowercase().as_str() {
        "scene" | "place" | "setting" => TagKind::Scene,
        "object" | "thing" => TagKind::Object,
        "person" | "people" | "face" => TagKind::Person,
        _ => TagKind::Other,
    }
}

/// The captured streams of one finished child process.
pub(crate) struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    /// Process exit code as text (`None` for a signal); empty when successful.
    pub code: Option<String>,
}

/// Runs a program with a timeout and an optional external cancel token,
/// capturing stdout/stderr (each drained on its own thread so a chatty child
/// cannot deadlock on a full pipe). Kills the child when the deadline passes
/// or when `cancel` fires: a running child is killed (its whole process
/// group on Unix, its tree on Windows) and the call returns
/// [`AnalysisError::Cancelled`] within one poll step (5 ms).
pub(crate) fn run_command_cancellable(
    program: &Path,
    args: &[String],
    timeout: Duration,
    provider: &str,
    cancel: Option<&CancelToken>,
) -> Result<CommandOutput> {
    let (output, success) =
        run_command_status_cancellable(program, args, timeout, provider, cancel)?;
    if !success {
        let tail = tail_of(&output.stderr, 2000);
        return Err(AnalysisError::Provider {
            provider: provider.to_owned(),
            message: format!(
                "exited with status {}{}",
                output.code.as_deref().unwrap_or("signal"),
                if tail.trim().is_empty() {
                    String::new()
                } else {
                    format!(": {tail}")
                }
            ),
        });
    }
    Ok(output)
}

/// [`run_command_status_cancellable`] without an external cancel token
/// (used to probe `--help` of a candidate binary).
pub(crate) fn run_command_status(
    program: &Path,
    args: &[String],
    timeout: Duration,
    provider: &str,
) -> Result<(CommandOutput, bool)> {
    run_command_status_cancellable(program, args, timeout, provider, None)
}

/// [`run_command_cancellable`], but returning the exit status instead of
/// treating a non-zero exit as an error (used to probe `--help` of a
/// candidate binary).
///
/// The child runs in its own process group on Unix; a timeout kills the whole
/// group (`kill -KILL -- -<pid>` — the `--` is load-bearing, see
/// [`kill_process_group_args`]), so a shell wrapper that did not `exec` its
/// real program cannot leave grandchildren running. On Windows the child is
/// created in a new process group (`CREATE_NEW_PROCESS_GROUP`) and the timeout
/// ends its tree with `taskkill /PID <pid> /T /F` (see
/// [`kill_process_tree_args`]; a window between the parent exiting and an
/// orphaned grandchild is documented there). The stdout/stderr reader
/// threads only hold the pipes until EOF: after the child exits we wait at
/// most [`READER_GRACE`] for their data and drop (never join) handles that
/// are still blocked on an inherited pipe. Each stream keeps at most
/// [`MAX_CAPTURED_OUTPUT_BYTES`] bytes — the tail of the output.
///
/// With an external cancel token the same wait loop (every 5 ms) also checks
/// the token: once it is cancelled the child's process group is killed
/// exactly like on timeout and the call returns [`AnalysisError::Cancelled`].
pub(crate) fn run_command_status_cancellable(
    program: &Path,
    args: &[String],
    timeout: Duration,
    provider: &str,
    cancel: Option<&CancelToken>,
) -> Result<(CommandOutput, bool)> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(AnalysisError::Cancelled);
    }
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP (winbase.h): keeps a console Ctrl+C from
        // reaching the child. std does not name the constant and the `windows`
        // crate is not a dependency of this crate.
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    let mut child = command
        .spawn()
        .map_err(|error| AnalysisError::Io(format!("spawn {}: {error}", program.display())))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    let stdout_reader = std::thread::spawn(move || {
        let data = read_bounded(stdout_pipe, MAX_CAPTURED_OUTPUT_BYTES);
        let _ = stdout_tx.send(data);
    });
    let stderr_reader = std::thread::spawn(move || {
        let data = read_bounded(stderr_pipe, MAX_CAPTURED_OUTPUT_BYTES);
        let _ = stderr_tx.send(data);
    });
    let started = Instant::now();
    let mut timed_out = false;
    let mut cancelled = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    cancelled = true;
                    kill_process_group(child.id());
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                if started.elapsed() >= timeout {
                    timed_out = true;
                    kill_process_group(child.id());
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => {
                kill_process_group(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Err(AnalysisError::Io(format!(
                    "wait {}: {error}",
                    program.display()
                )));
            }
        }
    };
    if cancelled {
        // Same as the timeout path: do not join the reader threads; the
        // child's group is dead and its pipes close on their own.
        drop(stdout_reader);
        drop(stderr_reader);
        return Err(AnalysisError::Cancelled);
    }
    if timed_out {
        // Do not join the reader threads: a grandchild outside our group (or
        // a pipe still held open) must not block the timeout path.
        drop(stdout_reader);
        drop(stderr_reader);
        return Err(AnalysisError::Timeout {
            provider: provider.to_owned(),
            after_secs: timeout.as_secs_f64(),
        });
    }
    let stdout = match stdout_rx.recv_timeout(READER_GRACE) {
        Ok(data) => {
            let _ = stdout_reader.join();
            data
        }
        Err(_) => {
            drop(stdout_reader);
            Vec::new()
        }
    };
    let stderr = match stderr_rx.recv_timeout(READER_GRACE) {
        Ok(data) => {
            let _ = stderr_reader.join();
            data
        }
        Err(_) => {
            drop(stderr_reader);
            Vec::new()
        }
    };
    let Some(status) = status else {
        return Err(AnalysisError::Timeout {
            provider: provider.to_owned(),
            after_secs: timeout.as_secs_f64(),
        });
    };
    let stdout = String::from_utf8_lossy(&stdout).into_owned();
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    let code = (!status.success()).then(|| {
        status
            .code()
            .map(|code| code.to_string())
            .unwrap_or_else(|| "signal".to_owned())
    });
    Ok((
        CommandOutput {
            stdout,
            stderr,
            code,
        },
        status.success(),
    ))
}

/// Most output kept from each child stream (the tail is preserved).
const MAX_CAPTURED_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
/// How long to wait for the reader threads after the child exits.
const READER_GRACE: Duration = Duration::from_millis(1_000);
/// Largest HTTP response accepted from a local tagger endpoint.
const MAX_HTTP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// Largest single chunk accepted in a chunked HTTP response.
const MAX_CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// The argv used to kill a child's process group: `kill -KILL -- -<pid>`.
///
/// `--` is required: GNU/procps kill (Ubuntu 24.04, procps-ng 4.0.4) parses
/// the bare `-<pid>` after `-KILL` as more options and ends up SIGKILLing its
/// own process group (the cargo test runner / shell — observed as exit 137 on
/// Linux). BSD kill (macOS) accepts `--` as well.
#[cfg(unix)]
fn kill_process_group_args(pid: u32) -> [String; 4] {
    [
        "kill".to_owned(),
        "-KILL".to_owned(),
        "--".to_owned(),
        format!("-{pid}"),
    ]
}

/// Kills the whole process group a child was spawned into.
#[cfg(unix)]
fn kill_process_group(pid: u32) {
    let argv = kill_process_group_args(pid);
    let _ = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The argv that ends a child's process tree on Windows: `taskkill /PID <pid>
/// /T /F` (`/T` also ends every child of `<pid>`; `/F` forces it). The
/// program run is `taskkill_program()` (`%SystemRoot%\System32\taskkill.exe`
/// when present); `argv[1..]` are its arguments.
///
/// Windows has no POSIX process groups, so this is not the same guarantee
/// as Unix `kill -KILL -- -<pgid>` (see [`kill_process_group_args`]): the
/// tree is walked through the parent–child relation at the moment of the
/// call, so a grandchild whose parent already exited (orphaned) is not
/// reached. The child is spawned with `CREATE_NEW_PROCESS_GROUP` so a
/// Ctrl+C in our console does not reach it either.
#[cfg(not(unix))]
fn kill_process_tree_args(pid: u32) -> [String; 5] {
    [
        "taskkill".to_owned(),
        "/PID".to_owned(),
        pid.to_string(),
        "/T".to_owned(),
        "/F".to_owned(),
    ]
}

/// The `taskkill.exe` to run: `%SystemRoot%\System32\taskkill.exe` when
/// that file exists, else the bare name. CreateProcess searches the current
/// directory before System32, and the current directory can be any project
/// folder the user opened.
#[cfg(not(unix))]
fn taskkill_program() -> std::path::PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let candidate = std::path::PathBuf::from(root)
            .join("System32")
            .join("taskkill.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    std::path::PathBuf::from("taskkill")
}

/// Kills the whole process tree a child spawned (Windows: `taskkill /T /F`).
#[cfg(not(unix))]
fn kill_process_group(pid: u32) {
    let argv = kill_process_tree_args(pid);
    let _ = Command::new(taskkill_program())
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Reads a pipe until EOF, keeping at most the last `cap` bytes.
fn read_bounded<R: Read>(pipe: Option<R>, cap: usize) -> Vec<u8> {
    let Some(mut pipe) = pipe else {
        return Vec::new();
    };
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => push_bounded(&mut buffer, &chunk[..read], cap),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    buffer
}

/// Appends `chunk` keeping only the trailing `cap` bytes.
fn push_bounded(buffer: &mut Vec<u8>, chunk: &[u8], cap: usize) {
    if cap == 0 {
        buffer.clear();
        return;
    }
    if chunk.len() >= cap {
        buffer.clear();
        buffer.extend_from_slice(&chunk[chunk.len() - cap..]);
        return;
    }
    let total = buffer.len().saturating_add(chunk.len());
    if total > cap {
        let overflow = (total - cap).min(buffer.len());
        buffer.drain(..overflow);
    }
    buffer.extend_from_slice(chunk);
    if buffer.len() > cap {
        let overflow = buffer.len() - cap;
        buffer.drain(..overflow);
    }
}

/// The last `limit` bytes of `text` (on a character boundary where possible).
pub(crate) fn tail_of(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut start = text.len() - limit;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &text[start..])
}

/// Placeholders the whisper argument expander substitutes (matches the
/// `analysis.whisperArgs` row of `docs/SETTINGS.md`).
pub(crate) const WHISPER_PLACEHOLDERS: &[&str] =
    &["input", "model", "language", "output_dir", "output_base"];

/// Placeholders the tagger argument expander substitutes (matches the
/// `analysis.taggerArgs` row of `docs/SETTINGS.md`).
pub(crate) const TAGGER_PLACEHOLDERS: &[&str] = &["input", "duration", "times", "frames"];

/// Whether `token` contains `{name}` for one of `names`. Each provider passes
/// its own placeholder list, so e.g. a tagger argument containing `{model}`
/// is not mistaken for a full tagger template (and vice versa).
pub(crate) fn contains_placeholder(token: &str, names: &[&str]) -> bool {
    names
        .iter()
        .any(|name| token.contains(&format!("{{{name}}}")))
}

/// Expands `{name}` placeholders in `template` in a single pass. Values are
/// inserted verbatim and never rescanned, so an input path containing
/// `{model}` cannot trigger a second substitution.
pub(crate) fn expand_placeholders(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find('}') {
            let name = &after_open[..close];
            if let Some((_, value)) = vars.iter().find(|(key, _)| *key == name) {
                out.push_str(value);
                rest = &after_open[close + 1..];
                continue;
            }
        }
        out.push('{');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

/// A parsed loopback HTTP endpoint. `host_header` is rebuilt from the parsed
/// IP and port — never copied from the input URL — so no control characters
/// can reach the request headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalHttpEndpoint {
    pub addr: SocketAddr,
    pub path: String,
    pub host_header: String,
}

/// Parses a tagger URL, accepting only plain `http://` to a loopback host
/// (`localhost`, `127.0.0.0/8` or `[::1]`). Any other host, scheme, userinfo
/// or control/whitespace character is rejected with a reason.
pub(crate) fn parse_loopback_http_url(url: &str) -> Result<LocalHttpEndpoint> {
    if url.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(AnalysisError::InvalidInput(
            "tagger URL contains control or whitespace characters".to_owned(),
        ));
    }
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        AnalysisError::InvalidInput(
            "only http:// loopback endpoints are supported (https and other schemes are rejected)"
                .to_owned(),
        )
    })?;
    if rest.is_empty() {
        return Err(AnalysisError::InvalidInput("empty tagger URL".to_owned()));
    }
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "tagger URL has no host".to_owned(),
        ));
    }
    if authority.contains('@') {
        return Err(AnalysisError::InvalidInput(
            "userinfo is not allowed in a tagger URL".to_owned(),
        ));
    }
    let (host, port_text) = if let Some(inner) = authority.strip_prefix('[') {
        let (host, after) = inner.split_once(']').ok_or_else(|| {
            AnalysisError::InvalidInput("unterminated IPv6 host in tagger URL".to_owned())
        })?;
        let port_text = if let Some(port) = after.strip_prefix(':') {
            Some(port)
        } else if after.is_empty() {
            None
        } else {
            return Err(AnalysisError::InvalidInput(
                "bad authority after IPv6 host in tagger URL".to_owned(),
            ));
        };
        (host.to_owned(), port_text)
    } else if authority.matches(':').count() > 1 {
        return Err(AnalysisError::InvalidInput(
            "IPv6 hosts must be bracketed in a tagger URL".to_owned(),
        ));
    } else if let Some((host, port)) = authority.split_once(':') {
        (host.to_owned(), Some(port))
    } else {
        (authority.to_owned(), None)
    };
    let port = match port_text {
        Some(text) => text
            .parse::<u16>()
            .map_err(|_| AnalysisError::InvalidInput("bad port in tagger URL".to_owned()))?,
        None => 80,
    };
    if port == 0 {
        return Err(AnalysisError::InvalidInput(
            "port 0 is not a valid tagger endpoint".to_owned(),
        ));
    }
    let host_lower = host.to_ascii_lowercase();
    let ip: IpAddr = if host_lower == "localhost" {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        host_lower.parse::<IpAddr>().map_err(|_| {
            AnalysisError::InvalidInput(format!(
                "tagger endpoint host {host:?} is not a loopback address (use localhost, 127.0.0.0/8 or [::1])"
            ))
        })?
    };
    if !ip.is_loopback() {
        return Err(AnalysisError::InvalidInput(format!(
            "tagger endpoint host {host:?} is not loopback; only 127.0.0.0/8, ::1 or localhost are allowed"
        )));
    }
    let host_header = match ip {
        IpAddr::V4(v4) => format!("{v4}:{port}"),
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
    };
    Ok(LocalHttpEndpoint {
        addr: SocketAddr::new(ip, port),
        path: path.to_owned(),
        host_header,
    })
}

/// How often the HTTP read loop wakes to check the cancel token (also the
/// per-read socket timeout, so a stalled endpoint cannot pin the thread for
/// the whole `timeout`).
const HTTP_CANCEL_POLL: Duration = Duration::from_millis(50);

/// POSTs `body` as JSON to a local loopback `http://` endpoint and returns
/// the body of a 2xx response. Only plain HTTP to a loopback address is
/// accepted; the response body is read with a 4 MiB cap, chunked transfer
/// decoding works on bytes (so multi-byte UTF-8 split across chunks stays
/// intact) and a non-2xx status becomes a provider error carrying the body.
///
/// `timeout` is the total budget for connecting, writing and reading the
/// response; with an optional cancel token the read loop wakes every
/// [`HTTP_CANCEL_POLL`] (50 ms) so a cancelled call returns
/// [`AnalysisError::Cancelled`] within one poll step even while a slow or
/// dripping loopback endpoint is sending nothing.
///
/// Cancellation takes precedence: if the token has fired by the time the
/// call would return, `Cancelled` is returned instead of the payload, a
/// connect/write/read I/O error, a malformed-response provider error or a
/// non-2xx status.
pub(crate) fn http_post_json_cancellable(
    url: &str,
    body: &str,
    timeout: Duration,
    provider: &str,
    cancel: Option<&CancelToken>,
) -> Result<String> {
    let result = http_post_json_inner(url, body, timeout, provider, cancel);
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(AnalysisError::Cancelled);
    }
    result
}

/// The body of [`http_post_json_cancellable`] (the caller re-checks the
/// token on the way out so cancellation wins over a success or any error).
fn http_post_json_inner(
    url: &str,
    body: &str,
    timeout: Duration,
    provider: &str,
    cancel: Option<&CancelToken>,
) -> Result<String> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(AnalysisError::Cancelled);
    }
    let endpoint = parse_loopback_http_url(url)?;
    // One deadline for connect + write + read: `timeout` is the whole call's
    // budget, not a per-operation timeout. Capped like the whisper deadline
    // so an absurd timeout cannot overflow `Instant`.
    let now = Instant::now();
    let deadline = now
        .checked_add(timeout)
        .unwrap_or(now + Duration::from_secs(30 * 24 * 60 * 60));
    let remaining = || deadline.saturating_duration_since(Instant::now());
    if remaining().is_zero() {
        return Err(AnalysisError::Io(format!(
            "connect {url}: timed out after {:.2} s",
            timeout.as_secs_f64()
        )));
    }
    let mut stream = TcpStream::connect_timeout(&endpoint.addr, remaining())
        .map_err(|error| AnalysisError::Io(format!("connect {}: {error}", endpoint.addr)))?;
    if remaining().is_zero() {
        return Err(AnalysisError::Io(format!(
            "write {url}: timed out after {:.2} s",
            timeout.as_secs_f64()
        )));
    }
    let _ = stream.set_write_timeout(Some(remaining()));
    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        endpoint.path,
        endpoint.host_header,
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| AnalysisError::Io(format!("write {url}: {error}")))?;
    let _ = stream.flush();
    let mut response = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(AnalysisError::Cancelled);
        }
        let left = remaining();
        if left.is_zero() {
            return Err(AnalysisError::Io(format!(
                "read {url}: timed out after {:.2} s",
                timeout.as_secs_f64()
            )));
        }
        let _ = stream.set_read_timeout(Some(left.min(HTTP_CANCEL_POLL)));
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                if response.len().saturating_add(read) > MAX_HTTP_RESPONSE_BYTES {
                    return Err(AnalysisError::Provider {
                        provider: provider.to_owned(),
                        message: format!(
                            "HTTP response exceeds the {MAX_HTTP_RESPONSE_BYTES} byte limit"
                        ),
                    });
                }
                response.extend_from_slice(&chunk[..read]);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                // No bytes this poll step: the loop re-checks the token and
                // the total deadline.
            }
            Err(error) => {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    return Err(AnalysisError::Cancelled);
                }
                return Err(AnalysisError::Io(format!("read {url}: {error}")));
            }
        }
    }
    let header_end = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| AnalysisError::Provider {
            provider: provider.to_owned(),
            message: "HTTP response has no header terminator".to_owned(),
        })?;
    let head = String::from_utf8_lossy(&response[..header_end]).into_owned();
    let raw_body = &response[header_end + 4..];
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    let chunked = head.lines().any(|line| {
        let lower = line.to_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });
    let payload_bytes = if chunked {
        decode_chunked(raw_body, provider)?
    } else {
        raw_body.to_vec()
    };
    let payload = String::from_utf8(payload_bytes).map_err(|error| AnalysisError::Provider {
        provider: provider.to_owned(),
        message: format!("HTTP response body is not UTF-8: {error}"),
    })?;
    if !(200..300).contains(&status) {
        return Err(AnalysisError::Provider {
            provider: provider.to_owned(),
            message: format!("HTTP {status}: {}", tail_of(payload.trim(), 500)),
        });
    }
    Ok(payload)
}

/// Decodes an HTTP/1.1 chunked body from bytes, enforcing per-chunk and total
/// limits. Works on bytes so a UTF-8 sequence split across two chunks is
/// still decoded correctly once the caller converts the assembled body.
fn decode_chunked(body: &[u8], provider: &str) -> Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut rest = body;
    loop {
        let line_end = rest
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| AnalysisError::Provider {
                provider: provider.to_owned(),
                message: "chunked response has no chunk-size line".to_owned(),
            })?;
        let line = std::str::from_utf8(&rest[..line_end]).map_err(|_| AnalysisError::Provider {
            provider: provider.to_owned(),
            message: "chunk-size line is not ASCII".to_owned(),
        })?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16).map_err(|_| AnalysisError::Provider {
            provider: provider.to_owned(),
            message: format!("bad chunk size: {size_text:?}"),
        })?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            break;
        }
        if size > MAX_CHUNK_BYTES {
            return Err(AnalysisError::Provider {
                provider: provider.to_owned(),
                message: format!("chunk size {size} exceeds the {MAX_CHUNK_BYTES} byte limit"),
            });
        }
        if out.len().saturating_add(size) > MAX_HTTP_RESPONSE_BYTES {
            return Err(AnalysisError::Provider {
                provider: provider.to_owned(),
                message: format!(
                    "chunked response exceeds the {MAX_HTTP_RESPONSE_BYTES} byte limit"
                ),
            });
        }
        if rest.len() < size {
            return Err(AnalysisError::Provider {
                provider: provider.to_owned(),
                message: "chunked response is truncated".to_owned(),
            });
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size..];
        rest = rest
            .strip_prefix(b"\r\n")
            .ok_or_else(|| AnalysisError::Provider {
                provider: provider.to_owned(),
                message: "chunk is not followed by CRLF".to_owned(),
            })?;
    }
    Ok(out)
}

/// The absolute path of `program`'s executable file on `PATH`.
pub(crate) fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default()
}

/// Platform executable suffix for a bare program name.
pub(crate) fn executable_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

/// Whether `path` is an existing executable file.
pub(crate) fn is_executable(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(pairs: &[(&str, f64, &[f64])]) -> AssetTags {
        let list = pairs
            .iter()
            .map(|(name, confidence, times)| Tag {
                name: (*name).to_owned(),
                confidence: *confidence,
                times: times.to_vec(),
                kind: TagKind::Scene,
                source: "test".to_owned(),
            })
            .collect();
        AssetTags::new(list, "test", "1")
    }

    #[test]
    fn aliases_find_everyday_words() {
        let pool = tags(&[("swimming pool", 0.8, &[1.0]), ("portal", 0.6, &[2.0])]);
        assert!(pool.shows("pool", false));
        assert!(pool.shows("swim", false));
        assert!(pool.shows("door", false));
        assert!(pool.shows("doors", false));
        assert!(!pool.shows("beach", false));
        assert!(pool.shows("swimming pool", false));
        assert!(pool.shows("swimming po", true));
        assert!(!pool.shows("swimming po", false));
        assert!(!pool.shows("golden hour", false)); // no sunset tag here
    }

    #[test]
    fn typing_prefix_matches_and_short_queries_do_not() {
        let pool = tags(&[("sunset sunrise", 0.9, &[])]);
        assert!(pool.shows("sun", true));
        assert!(!pool.shows("sun", false));
        assert!(!pool.shows("s", true));
        assert!(pool.shows("golden hour", false));
    }

    #[test]
    fn stems_and_singulars_match() {
        assert!(same_stem("laughing", "laughter"));
        assert!(same_stem("smiling", "smile"));
        assert!(!same_stem("dog", "cat"));
        assert_eq!(singular("dogs"), "dog");
        assert_eq!(singular("glass"), "glass");
    }

    #[test]
    fn top_sorts_by_confidence_and_merges_duplicates() {
        let mut set = AssetTags::new(
            vec![
                Tag {
                    name: "Dog".into(),
                    confidence: 0.5,
                    times: vec![1.0],
                    kind: TagKind::Scene,
                    source: String::new(),
                },
                Tag {
                    name: "cat".into(),
                    confidence: 0.9,
                    times: vec![],
                    kind: TagKind::Scene,
                    source: String::new(),
                },
                Tag {
                    name: "dog".into(),
                    confidence: 0.7,
                    times: vec![1.0, 2.0],
                    kind: TagKind::Object,
                    source: "clip".into(),
                },
            ],
            "p",
            "1",
        );
        set.add_tag(Tag {
            name: "swimming_pool".into(),
            confidence: 0.4,
            times: vec![],
            kind: TagKind::Other,
            source: String::new(),
        });
        assert_eq!(set.top(2), vec!["cat", "dog"]);
        let dog = set.matching("dog");
        assert_eq!(dog.len(), 1);
        assert_eq!(dog[0].confidence, 0.7);
        assert_eq!(dog[0].times, vec![1.0, 2.0]);
        assert_eq!(dog[0].kind, TagKind::Object);
        assert!(set.shows("pool", false));
    }

    #[test]
    fn parse_tags_accepts_wrappers_and_tolerates_scores() {
        let parsed = parse_tags_json(
            r#"{"tags":[{"label":"Beach","score":87,"at":[0.5,1.5],"kind":"scene"},{"name":"dog","confidence":0.4,"source":"clip"}]}"#,
            "fake",
            "v1",
        )
        .expect("parse");
        assert_eq!(parsed.provider, "fake");
        assert_eq!(parsed.version, "v1");
        assert_eq!(parsed.tags.len(), 2);
        let beach = parsed.matching("beach");
        assert_eq!(beach[0].confidence, 0.87);
        assert_eq!(beach[0].times, vec![0.5, 1.5]);
        let bare = parse_tags_json(r#"[{"name":"sunset"}]"#, "fake", "v1").expect("bare");
        assert_eq!(bare.top(1), vec!["sunset"]);
        assert!(parse_tags_json(r#"{"nope":1}"#, "fake", "v1").is_err());
    }

    #[test]
    fn sample_times_follow_the_original_grid() {
        let request = TagRequest::new("/x.mp4").duration(10.0).frames(4);
        let times = request.sample_times();
        assert_eq!(times, vec![1.25, 3.75, 6.25, 8.75]);
        let explicit = TagRequest::new("/x.mp4").times(vec![1.0, 2.0]);
        assert_eq!(explicit.sample_times(), vec![1.0, 2.0]);
        assert!(TagRequest::new("/x.mp4").sample_times().is_empty());
    }

    #[test]
    fn loopback_url_parser_rejects_remote_and_injection() {
        assert!(parse_loopback_http_url("http://127.0.0.1:8080/tag").is_ok());
        assert!(parse_loopback_http_url("http://127.0.0.2/tag").is_ok());
        let local = parse_loopback_http_url("http://localhost:9000/tag?x=1").expect("localhost");
        assert_eq!(local.host_header, "127.0.0.1:9000");
        assert_eq!(local.path, "/tag?x=1");
        let v6 = parse_loopback_http_url("http://[::1]:7000/t").expect("ipv6 loopback");
        assert_eq!(v6.host_header, "[::1]:7000");
        assert!(parse_loopback_http_url("https://127.0.0.1/tag").is_err());
        assert!(parse_loopback_http_url("http://example.com/tag").is_err());
        assert!(parse_loopback_http_url("http://192.168.1.10:80/tag").is_err());
        assert!(parse_loopback_http_url("http://[2001:db8::1]/tag").is_err());
        assert!(parse_loopback_http_url("http://user@127.0.0.1/tag").is_err());
        assert!(parse_loopback_http_url("http://127.0.0.1:8080/tag\r\nX-Evil: 1").is_err());
        let tagger = ExternalCmdTagger::http("http://example.com/tag");
        assert!(!tagger.available());
        assert!(tagger.status().reason.unwrap().contains("loopback"));
        assert!(matches!(
            tagger.tag(&TagRequest::new("/x.mp4")),
            Err(AnalysisError::Unavailable(_))
        ));
    }

    #[test]
    fn placeholders_expand_in_one_pass() {
        let vars = [
            ("input", "/media/{model}/clip.mp4"),
            ("model", "/models/m.bin"),
        ];
        assert_eq!(
            expand_placeholders("-f {input} -m {model}", &vars),
            "-f /media/{model}/clip.mp4 -m /models/m.bin"
        );
        assert_eq!(expand_placeholders("plain", &vars), "plain");
        assert_eq!(
            expand_placeholders("{unknown} {input}", &vars),
            "{unknown} /media/{model}/clip.mp4"
        );
    }

    #[test]
    fn captured_output_keeps_the_tail_and_respects_the_cap() {
        let mut buffer = Vec::new();
        push_bounded(&mut buffer, b"abc", 4);
        assert_eq!(buffer, b"abc");
        push_bounded(&mut buffer, b"def", 4);
        assert_eq!(buffer, b"cdef");
        push_bounded(&mut buffer, b"123456", 4);
        assert_eq!(buffer, b"3456");
        let mut cleared = Vec::new();
        push_bounded(&mut cleared, b"x", 0);
        assert!(cleared.is_empty());
    }

    #[test]
    fn sample_times_filters_non_finite_entries() {
        let request = TagRequest::new("/x.mp4").times(vec![0.5, f64::NAN, f64::INFINITY, 1.5]);
        assert_eq!(request.sample_times(), vec![0.5, 1.5]);
        let only_nan = TagRequest::new("/x.mp4").times(vec![f64::NAN]);
        assert!(only_nan.sample_times().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn kill_process_group_argv_ends_options_before_the_group_id() {
        assert_eq!(
            kill_process_group_args(4242),
            [
                "kill".to_owned(),
                "-KILL".to_owned(),
                "--".to_owned(),
                "-4242".to_owned()
            ]
        );
    }

    #[cfg(not(unix))]
    #[test]
    fn kill_process_tree_argv_forces_the_whole_tree() {
        assert_eq!(
            kill_process_tree_args(4242),
            [
                "taskkill".to_owned(),
                "/PID".to_owned(),
                "4242".to_owned(),
                "/T".to_owned(),
                "/F".to_owned()
            ]
        );
    }

    #[test]
    fn unavailable_tagger_reports_reason_and_errors() {
        let tagger = ExternalCmdTagger::unavailable("no model");
        let status = tagger.status();
        assert!(!status.available);
        assert_eq!(status.reason.as_deref(), Some("no model"));
        assert!(!tagger.available());
        let result = tagger.tag(&TagRequest::new("/x.mp4"));
        assert!(matches!(result, Err(AnalysisError::Unavailable(_))));
    }
}
