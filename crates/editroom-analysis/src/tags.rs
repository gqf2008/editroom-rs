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
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::cache::fnv1a64;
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
        if !self.times.is_empty() {
            return self.times.clone();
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
    /// POST a JSON request to a local HTTP endpoint (`http://host:port/path`)
    /// and read JSON tags from the response.
    Http { url: String, timeout: Duration },
}

/// A tagger backed by a locally installed command or HTTP endpoint
/// (compatible with ONNX/CLIP wrapper scripts). Discovered from
/// `EDITROOM_TAGGER_CMD` / `EDITROOM_TAGGER_URL` / `editroom-tagger` on PATH;
/// no model is bundled and no remote service is contacted.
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

    /// Discovers a tagger from the environment: `EDITROOM_TAGGER_CMD` (a
    /// program path) and optional `EDITROOM_TAGGER_ARGS` (whitespace-split
    /// argument template), else `EDITROOM_TAGGER_URL` (a local HTTP
    /// endpoint), else `editroom-tagger` on `PATH`. With none of those the
    /// tagger reports itself unavailable with a reason, which is the signal
    /// for degraded search.
    pub fn discover() -> Self {
        Self::discover_in(&path_dirs())
    }

    /// [`ExternalCmdTagger::discover`] searching only `dirs` for the
    /// `editroom-tagger` executable (tests pass a private folder).
    pub fn discover_in(dirs: &[PathBuf]) -> Self {
        if let Some(cmd) = std::env::var_os("EDITROOM_TAGGER_CMD")
            && !cmd.is_empty()
        {
            let program = PathBuf::from(cmd);
            if !program.is_file() {
                return Self::unavailable(format!(
                    "EDITROOM_TAGGER_CMD points to {} which does not exist",
                    program.display()
                ));
            }
            let args = match std::env::var("EDITROOM_TAGGER_ARGS") {
                Ok(text) if !text.trim().is_empty() => {
                    text.split_whitespace().map(str::to_owned).collect()
                }
                _ => DEFAULT_TAGGER_ARGS
                    .iter()
                    .map(|arg| (*arg).to_owned())
                    .collect(),
            };
            return Self::command_with_args(program, args, Duration::from_secs(120));
        }
        if let Ok(url) = std::env::var("EDITROOM_TAGGER_URL")
            && !url.trim().is_empty()
        {
            return Self::http(url.trim());
        }
        for dir in dirs {
            let candidate = dir.join(executable_name("editroom-tagger"));
            if is_executable(&candidate) {
                return Self::command(candidate);
            }
        }
        Self::unavailable(
            "no local tagger configured: set EDITROOM_TAGGER_CMD or EDITROOM_TAGGER_URL, or install editroom-tagger on PATH; searching metadata, file names and transcripts only",
        )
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
            }
            Some(TaggerBackend::Http { url, .. }) => {
                hasher_input.push_str("http\n");
                hasher_input.push_str(url);
            }
            None => hasher_input.push_str("none"),
        }
        let version = format!(
            "external-cmd-tagger/v1/{:016x}",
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
        args.iter()
            .map(|arg| {
                arg.replace("{input}", &request.asset_path.to_string_lossy())
                    .replace("{duration}", &duration)
                    .replace("{times}", &times.join(","))
                    .replace("{frames}", &request.frames.to_string())
            })
            .collect()
    }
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
        let body = match backend {
            TaggerBackend::Command {
                program,
                args,
                timeout,
            } => {
                let expanded = self.expand_args(request, args);
                let output = run_command(program, &expanded, *timeout, &self.name)?;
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
                http_post_json(url, &payload.to_string(), *timeout, &self.name)?
            }
        };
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

/// Runs a program with a timeout, capturing stdout/stderr (each drained on
/// its own thread so a chatty child cannot deadlock on a full pipe). Kills
/// the child when the deadline passes.
pub(crate) fn run_command(
    program: &Path,
    args: &[String],
    timeout: Duration,
    provider: &str,
) -> Result<CommandOutput> {
    let (output, success) = run_command_status(program, args, timeout, provider)?;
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

/// [`run_command`], but returning the exit status instead of treating a
/// non-zero exit as an error (used to probe `--help` of a candidate binary).
pub(crate) fn run_command_status(
    program: &Path,
    args: &[String],
    timeout: Duration,
    provider: &str,
) -> Result<(CommandOutput, bool)> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| AnalysisError::Io(format!("spawn {}: {error}", program.display())))?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(pipe) = stdout_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_reader.join();
                    let _ = stderr_reader.join();
                    return Err(AnalysisError::Timeout {
                        provider: provider.to_owned(),
                        after_secs: timeout.as_secs_f64(),
                    });
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(AnalysisError::Io(format!(
                    "wait {}: {error}",
                    program.display()
                )));
            }
        }
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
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

/// POSTs `body` as JSON to a local `http://` URL and returns the body of a
/// 2xx response. Only plain HTTP is supported (the endpoint is local); a
/// non-2xx status becomes a provider error carrying the body.
pub(crate) fn http_post_json(
    url: &str,
    body: &str,
    timeout: Duration,
    provider: &str,
) -> Result<String> {
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        AnalysisError::InvalidInput(format!(
            "only http:// local endpoints are supported, got {url}"
        ))
    })?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (
            host,
            port.parse::<u16>().map_err(|_| {
                AnalysisError::InvalidInput(format!("bad port in tagger URL: {url}"))
            })?,
        ),
        None => (authority, 80),
    };
    let address = (host, port)
        .to_socket_addrs()
        .map_err(|error| AnalysisError::Io(format!("resolve {host}:{port}: {error}")))?
        .next()
        .ok_or_else(|| AnalysisError::Io(format!("no address for {host}:{port}")))?;
    let mut stream = TcpStream::connect_timeout(&address, timeout)
        .map_err(|error| AnalysisError::Io(format!("connect {host}:{port}: {error}")))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| AnalysisError::Io(format!("write {url}: {error}")))?;
    let _ = stream.flush();
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|error| AnalysisError::Io(format!("read {url}: {error}")))?;
    let text = String::from_utf8_lossy(&response).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| AnalysisError::Provider {
            provider: provider.to_owned(),
            message: "HTTP response has no header terminator".to_owned(),
        })?;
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
    let payload = if chunked {
        decode_chunked(body)
    } else {
        body.to_owned()
    };
    if !(200..300).contains(&status) {
        return Err(AnalysisError::Provider {
            provider: provider.to_owned(),
            message: format!("HTTP {status}: {}", tail_of(payload.trim(), 500)),
        });
    }
    Ok(payload)
}

fn decode_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some((size_line, after)) = rest.split_once("\r\n") {
        let size = usize::from_str_radix(size_line.trim().split(';').next().unwrap_or("0"), 16)
            .unwrap_or(0);
        if size == 0 {
            break;
        }
        if after.len() < size {
            out.push_str(after);
            break;
        }
        out.push_str(&after[..size]);
        rest = after[size..].strip_prefix("\r\n").unwrap_or(&after[size..]);
    }
    out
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
