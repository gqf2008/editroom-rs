//! Provider abstraction and privacy switches.
//!
//! [`MagicProvider`] turns a request and a [`MagicContext`] into a
//! [`MagicPlan`]. The providers:
//!
//! - [`LocalRules`] (the default): the offline rule planner in
//!   [`crate::planner`]. No key, no network, deterministic.
//! - [`OpenAiCompat`] / [`AnthropicCompat`]: JSON-over-HTTP clients for an
//!   OpenAI-compatible (`POST …/v1/chat/completions`) or
//!   Anthropic-compatible (`POST …/v1/messages`) endpoint. Point them at a
//!   local endpoint with the settings key `magic.baseUrl` (loopback or
//!   private LAN, e.g. a local relay or Strata box), and optionally pick the
//!   model with `magic.model`.
//! - **Remote Claude / OpenAI are off by default.** They only work when the
//!   settings key `magic.remoteEnabled` is on (settings file / Settings
//!   panel — never an environment variable) *and* the provider's key is in
//!   the environment (`ANTHROPIC_API_KEY` / `OPENAI_API_KEY`); the default
//!   `https://api.openai.com` / `https://api.anthropic.com` endpoints go
//!   through the pinned `ureq` 2.12.1 TLS client (rustls 0.23). Keys are
//!   read from the environment only, are never logged or shown in `Debug`,
//!   never written to the history file, and are redacted from any error
//!   body the endpoint echoes back.
//! - A local endpoint **never** receives `OPENAI_API_KEY` /
//!   `ANTHROPIC_API_KEY`: only the explicit `EDITROOM_MAGIC_LOCAL_KEY` is
//!   attached to it. Sending a key over plain `http://` to a host that is
//!   not loopback is refused unless the settings key
//!   `magic.allowInsecureHttp` is on.
//! - `apple-local`: a placeholder behind `cfg(target_os = "macos")` +
//!   the `apple-local` cargo feature; it always returns
//!   [`MagicError::Unsupported`] because the original's FoundationModels
//!   language model has no cross-platform API (docs/REFERENCE-MAP.md §4).
//!
//! The response's plan JSON is parsed strictly: invalid JSON, a missing
//! content field or an unknown edit is an error, never a silent empty plan.

use std::fmt;
use std::time::Duration;

use editroom_project::{AssetId, ClipId, MediaKind, Project};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{MagicError, Result};
use crate::ir::MagicPlan;
use crate::mentions::{self, MagicMention, MagicPointers, MentionHit};
use crate::planner::LocalRules;

/// One library item a provider may refer to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MagicMediaInfo {
    pub id: AssetId,
    pub name: String,
    pub kind: String,
    pub duration: f64,
    pub width: i64,
    pub height: i64,
    pub has_audio: bool,
}

/// One clip on the timeline as a provider sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MagicClipInfo {
    pub id: ClipId,
    pub name: String,
    pub kind: String,
    pub track: String,
    pub start: f64,
    pub duration: f64,
    pub speed: f64,
    pub gain_db: f64,
}

/// The timeline in numbers, for a provider's prompt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineSummary {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub clips: Vec<MagicClipInfo>,
    pub markers: Vec<MarkerSummary>,
    pub in_point: Option<f64>,
    pub out_point: Option<f64>,
}

/// A marker in the summary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarkerSummary {
    pub time: f64,
    pub name: String,
}

/// Everything a provider needs: the project, the interface pointers, the
/// mentions in the request and a serializable summary of the media and
/// timeline.
#[derive(Clone, Debug)]
pub struct MagicContext {
    pub project: Project,
    pub pointers: MagicPointers,
    pub mentions: Vec<MentionHit>,
    pub media: Vec<MagicMediaInfo>,
    pub timeline: TimelineSummary,
}

impl MagicContext {
    /// Builds the context for `prompt` against `project` with the shell's
    /// playhead and selection.
    pub fn from_project(
        project: Project,
        prompt: &str,
        playhead: f64,
        selection: Vec<ClipId>,
    ) -> MagicContext {
        let pointers = MagicPointers::from_project(&project, playhead, selection);
        let mentions = mentions::find(prompt, &project);
        let media: Vec<MagicMediaInfo> = project
            .assets
            .iter()
            .map(|asset| MagicMediaInfo {
                id: asset.id,
                name: asset.name.clone(),
                kind: format!("{:?}", asset.kind).to_lowercase(),
                duration: asset.duration,
                width: asset.width,
                height: asset.height,
                has_audio: asset.has_audio,
            })
            .collect();
        let labels = mentions::clip_labels(&project);
        let timeline = TimelineSummary {
            duration: project.duration(),
            width: project.width,
            height: project.height,
            fps: project.fps,
            clips: project
                .clips
                .iter()
                .map(|clip| {
                    let label = labels
                        .iter()
                        .find(|label| label.id == clip.id)
                        .map(|label| label.name.clone())
                        .unwrap_or_else(|| mentions::clip_name(&project, clip));
                    MagicClipInfo {
                        id: clip.id,
                        name: label,
                        kind: format!("{:?}", clip.kind).to_lowercase(),
                        track: labels
                            .iter()
                            .find(|label| label.id == clip.id)
                            .map(|label| label.track.clone())
                            .unwrap_or_default(),
                        start: clip.start,
                        duration: clip.duration,
                        speed: clip.speed,
                        gain_db: clip.gain_db,
                    }
                })
                .collect(),
            markers: project
                .markers()
                .iter()
                .map(|marker| MarkerSummary {
                    time: marker.time,
                    name: marker.name.clone(),
                })
                .collect(),
            in_point: project.in_point,
            out_point: project.out_point,
        };
        MagicContext {
            project,
            pointers,
            mentions,
            media,
            timeline,
        }
    }

    /// A JSON summary to send to a provider: project shape, media, timeline,
    /// pointers and the mentions resolved. No file paths, no keys.
    pub fn summary_json(&self) -> Value {
        let mention_values: Vec<Value> = self
            .mentions
            .iter()
            .map(|hit| match &hit.mention {
                MagicMention::Playhead => json!({"kind": "playhead"}),
                MagicMention::Selected => json!({"kind": "selected"}),
                MagicMention::Range => json!({"kind": "range", "range": self.pointers.range}),
                MagicMention::Media(id) => json!({"kind": "media", "id": id}),
                MagicMention::Clip(id) => json!({"kind": "clip", "id": id}),
                MagicMention::Marker(id) => json!({"kind": "marker", "id": id}),
                MagicMention::Folder(path, only) => {
                    // Only the folder's own name leaves this machine — never
                    // the absolute path (it can carry the user's name and
                    // project layout).
                    let name = std::path::Path::new(path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("folder");
                    json!({"kind": "folder", "name": name, "only_direct": only})
                }
            })
            .collect();
        json!({
            "project": {
                "width": self.timeline.width,
                "height": self.timeline.height,
                "fps": self.timeline.fps,
                "duration": self.timeline.duration,
            },
            "media": self.media,
            "timeline": self.timeline,
            "pointers": {
                "playhead": self.pointers.playhead,
                "selected": self.pointers.selected,
                "range": self.pointers.range,
            },
            "mentions": mention_values,
        })
    }
}

/// A planner: turns a request and its context into a plan.
pub trait MagicProvider {
    /// The provider's name ("local", "openai-compat", …).
    fn name(&self) -> &str;

    /// Plans `prompt` against `context`.
    fn plan(&self, prompt: &str, context: &MagicContext) -> Result<MagicPlan>;
}

impl MagicProvider for LocalRules {
    fn name(&self) -> &str {
        "local"
    }

    fn plan(&self, prompt: &str, context: &MagicContext) -> Result<MagicPlan> {
        crate::planner::plan(prompt, context)
    }
}

/// The instructions sent to a compatible model: output one JSON object
/// matching [`MagicPlan`], nothing else.
pub const PLAN_PROMPT: &str = r#"You plan edits for a video editor. Reply with ONE JSON object and nothing else (no markdown fences, no prose):
{"steps":[{"edit":{...},"after":[earlier step indices],"delay":0.0}]}
Each "edit" has an "op" field. The operations:
- {"op":"place","clips":[<clip objects>],"asset":"<asset uuid or null>"}   new clips on tracks (use existing track ids from the context)
- {"op":"trim_head","clips":[ids],"from":seconds,"to":seconds}
- {"op":"trim_tail","clips":[ids],"from":seconds,"to":seconds}
- {"op":"move","clips":[ids],"from":seconds,"to":seconds,"tracks":{"<clip uuid>":"<track uuid>"}}
- {"op":"blade","clips":[ids],"at":seconds,"pieces":{"<clip uuid>":"<new uuid>"},"link":"<new uuid or null>"}
- {"op":"remove","clips":[ids],"ripple":bool}
- {"op":"type","clip":"<id>","text":"words"}
- {"op":"gain","clip":"<id>","from":db,"to":db}
- {"op":"fade_in","clip":"<id>","to":seconds} / {"op":"fade_out","clip":"<id>","to":seconds}
- {"op":"look","clip":"<id>","name":"Warm film"|"Golden hour"|"Film print"|"Teal and orange"|"Pastel"|"Bleach bypass"|"Mono"|"Cool night"|"Faded"|"none"}
- {"op":"grade","clip":"<id>","key":"exposure"|"contrast"|"saturation"|"temperature"|"tint","to":number}
- {"op":"transition","clip":"<id>","transition":{"kind":"dissolve"|"dipToBlack"|"wipe","duration":seconds}}
- {"op":"set_speed","clips":[ids],"speed":number}
- {"op":"set_frame","width":1080,"height":1920}
- {"op":"add_marker","time":seconds,"name":"text"}
- {"op":"set_mute","target":{"target":"track","track":"<id>"},"muted":bool}
- {"op":"set_loudness","target_lufs":-14.0,"true_peak_db":-1.0}
Rules: use the exact UUIDs from the context; steps apply in order; "after" lists earlier step indices that must finish first (leave [] when unsure); never invent ids; when the request names nothing to change, return {"steps":[]}."#;

fn user_message(prompt: &str, context: &MagicContext) -> String {
    format!(
        "Request: {prompt}\n\nContext (JSON):\n{}",
        context.summary_json()
    )
}

/// Replaces the configured key in a response body before the body is put
/// in an error message, so an endpoint echoing the key cannot leak it.
fn redact_secret(body: &str, secret: Option<&str>) -> String {
    match secret {
        Some(secret) if !secret.is_empty() => body.replace(secret, "[redacted]"),
        _ => body.to_string(),
    }
}

/// Parses a provider's plan JSON strictly into a [`MagicPlan`] and fills its
/// choreography (labels and timing). Invalid JSON, an unknown field or an
/// unknown edit is an error.
pub fn parse_plan_json(text: &str) -> Result<MagicPlan> {
    let mut plan: MagicPlan =
        serde_json::from_str(text).map_err(|error| MagicError::InvalidJson {
            what: "plan",
            source: error,
        })?;
    plan.choreograph()?;
    Ok(plan)
}

/// An OpenAI-compatible chat-completions client.
#[derive(Clone)]
pub struct OpenAiCompat {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub timeout: Duration,
}

impl fmt::Debug for OpenAiCompat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompat")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl OpenAiCompat {
    /// A client for `base_url` (an `http://` root or full
    /// `…/chat/completions` URL), `model` and optional bearer key.
    pub fn new(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        OpenAiCompat {
            base_url: base_url.into(),
            model: model.into(),
            api_key,
            timeout: Duration::from_secs(60),
        }
    }

    /// The endpoint this client posts to.
    pub fn endpoint(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            base.to_string()
        } else if base.ends_with("/v1") {
            format!("{base}/chat/completions")
        } else {
            format!("{base}/v1/chat/completions")
        }
    }
}

impl MagicProvider for OpenAiCompat {
    fn name(&self) -> &str {
        "openai-compat"
    }

    fn plan(&self, prompt: &str, context: &MagicContext) -> Result<MagicPlan> {
        let body = json!({
            "model": self.model,
            "temperature": 0,
            "messages": [
                { "role": "system", "content": PLAN_PROMPT },
                { "role": "user", "content": user_message(prompt, context) },
            ],
        })
        .to_string();
        let mut headers: Vec<(&str, String)> = Vec::new();
        if let Some(key) = &self.api_key {
            headers.push(("Authorization", format!("Bearer {key}")));
        }
        let response = crate::http::post_json(&self.endpoint(), &headers, &body, self.timeout)?;
        if !(200..300).contains(&response.status) {
            return Err(MagicError::Http {
                status: response.status,
                body: redact_secret(&response.body, self.api_key.as_deref()),
            });
        }
        let value: Value =
            serde_json::from_str(&response.body).map_err(|error| MagicError::InvalidJson {
                what: "openai response",
                source: error,
            })?;
        let content = value
            .get("choices")
            .and_then(|choices| choices.get(0))
            .and_then(|choice| choice.get("message"))
            .and_then(|message| message.get("content"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                MagicError::InvalidResponse(
                    "openai response has no choices[0].message.content string".to_string(),
                )
            })?;
        parse_plan_json(content)
    }
}

/// An Anthropic-compatible messages client.
#[derive(Clone)]
pub struct AnthropicCompat {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub timeout: Duration,
}

impl fmt::Debug for AnthropicCompat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicCompat")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl AnthropicCompat {
    /// A client for `base_url` (an `http://` root or full `…/messages` URL),
    /// `model` and optional `x-api-key` key.
    pub fn new(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        AnthropicCompat {
            base_url: base_url.into(),
            model: model.into(),
            api_key,
            timeout: Duration::from_secs(60),
        }
    }

    /// The endpoint this client posts to.
    pub fn endpoint(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        if base.ends_with("/messages") {
            base.to_string()
        } else if base.ends_with("/v1") {
            format!("{base}/messages")
        } else {
            format!("{base}/v1/messages")
        }
    }
}

impl MagicProvider for AnthropicCompat {
    fn name(&self) -> &str {
        "anthropic-compat"
    }

    fn plan(&self, prompt: &str, context: &MagicContext) -> Result<MagicPlan> {
        let body = json!({
            "model": self.model,
            "max_tokens": 2048,
            "temperature": 0,
            "system": PLAN_PROMPT,
            "messages": [
                { "role": "user", "content": user_message(prompt, context) },
            ],
        })
        .to_string();
        let mut headers: Vec<(&str, String)> =
            vec![("anthropic-version", "2023-06-01".to_string())];
        if let Some(key) = &self.api_key {
            headers.push(("x-api-key", key.clone()));
        }
        let response = crate::http::post_json(&self.endpoint(), &headers, &body, self.timeout)?;
        if !(200..300).contains(&response.status) {
            return Err(MagicError::Http {
                status: response.status,
                body: redact_secret(&response.body, self.api_key.as_deref()),
            });
        }
        let value: Value =
            serde_json::from_str(&response.body).map_err(|error| MagicError::InvalidJson {
                what: "anthropic response",
                source: error,
            })?;
        let blocks = value
            .get("content")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                MagicError::InvalidResponse("anthropic response has no content array".to_string())
            })?;
        let mut text = String::new();
        for block in blocks {
            if block.get("type").and_then(Value::as_str) == Some("text")
                && let Some(part) = block.get("text").and_then(Value::as_str)
            {
                text.push_str(part);
            }
        }
        if text.is_empty() {
            return Err(MagicError::InvalidResponse(
                "anthropic response has no text content".to_string(),
            ));
        }
        parse_plan_json(&text)
    }
}

/// The original's Apple on-device path (FoundationModels): a placeholder
/// that always reports [`MagicError::Unsupported`]. Available only on macOS
/// with the `apple-local` cargo feature.
#[cfg(all(target_os = "macos", feature = "apple-local"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct AppleLocal;

#[cfg(all(target_os = "macos", feature = "apple-local"))]
impl MagicProvider for AppleLocal {
    fn name(&self) -> &str {
        "apple-local"
    }

    fn plan(&self, _prompt: &str, _context: &MagicContext) -> Result<MagicPlan> {
        Err(MagicError::Unsupported(
            "Apple FoundationModels is not usable from this build: it is an Apple-only Swift API with no cross-platform binding (docs/REFERENCE-MAP.md §4); use the local rule planner (provider \"local\") or a configured compatible endpoint".to_string(),
        ))
    }
}

/// The environment-driven provider settings (no file with keys is read).
#[derive(Clone)]
pub struct ProviderSettings {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub openai_model: Option<String>,
    pub anthropic_model: Option<String>,
    pub remote_enabled: bool,
    /// The key for a local endpoint (`EDITROOM_MAGIC_LOCAL_KEY`); the
    /// provider env keys are never sent to a local endpoint.
    pub local_key: Option<String>,
    /// Whether a key may be sent over plain `http://` to a non-loopback
    /// host (settings key `magic.allowInsecureHttp`). Off by default.
    pub allow_insecure_http: bool,
    pub openai_key: Option<String>,
    pub anthropic_key: Option<String>,
    pub timeout: Duration,
}

impl fmt::Debug for ProviderSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderSettings")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("openai_model", &self.openai_model)
            .field("anthropic_model", &self.anthropic_model)
            .field("remote_enabled", &self.remote_enabled)
            .field("local_key", &self.local_key.as_ref().map(|_| "***"))
            .field("allow_insecure_http", &self.allow_insecure_http)
            .field("openai_key", &self.openai_key.as_ref().map(|_| "***"))
            .field("anthropic_key", &self.anthropic_key.as_ref().map(|_| "***"))
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl Default for ProviderSettings {
    fn default() -> Self {
        ProviderSettings {
            base_url: None,
            model: None,
            openai_model: None,
            anthropic_model: None,
            remote_enabled: false,
            local_key: None,
            allow_insecure_http: false,
            openai_key: None,
            anthropic_key: None,
            timeout: Duration::from_secs(60),
        }
    }
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// The availability of one compatible provider, derived once and used for
/// both the provider list (`requires_key`) and `build`.
#[derive(Clone, Debug)]
struct Compatibility {
    available: bool,
    reason: Option<String>,
    requires_key: bool,
    local_endpoint: bool,
}

impl ProviderSettings {
    /// Reads the provider settings: behaviour switches and endpoint
    /// configuration come from the **settings file** (`editroom_settings`,
    /// hot-reloaded, see `docs/SETTINGS.md` — never environment variables
    /// for switches):
    ///
    /// - `magic.remoteEnabled` — let a remote endpoint be contacted;
    /// - `magic.allowInsecureHttp` — allow a key over plain `http://` to a
    ///   non-loopback host;
    /// - `magic.baseUrl`, `magic.model`, `magic.timeoutSeconds` — endpoint,
    ///   model and total deadline.
    ///
    /// Credentials stay in the environment: `OPENAI_API_KEY`,
    /// `ANTHROPIC_API_KEY`, and the local endpoint's key
    /// `EDITROOM_MAGIC_LOCAL_KEY`. The legacy *configuration* variables
    /// (`EDITROOM_MAGIC_BASE_URL`, `EDITROOM_MAGIC_MODEL`,
    /// `EDITROOM_MAGIC_OPENAI_MODEL`, `EDITROOM_MAGIC_ANTHROPIC_MODEL`,
    /// `EDITROOM_MAGIC_TIMEOUT`) are only consulted when the settings file
    /// leaves the corresponding key at its default. `EDITROOM_MAGIC_REMOTE`
    /// and `EDITROOM_MAGIC_ALLOW_INSECURE_HTTP` are **not** read any more.
    pub fn from_env() -> ProviderSettings {
        ProviderSettings::from_settings(editroom_settings::Settings::current())
    }

    /// The same as [`ProviderSettings::from_env`], with an explicit
    /// settings handle (used by tests and by callers that hold one).
    pub fn from_settings(settings: &editroom_settings::Settings) -> ProviderSettings {
        use editroom_settings::{Origin, keys};
        let config_or_env = |key: &str, env: &str| -> Option<String> {
            let value = settings.string(key);
            if !value.trim().is_empty() {
                return Some(value.trim().to_string());
            }
            if settings.origin(key) == Origin::Default {
                return env_nonempty(env);
            }
            None
        };
        let timeout = if settings.origin(keys::magic::TIMEOUT_SECONDS) == Origin::Default {
            env_nonempty("EDITROOM_MAGIC_TIMEOUT")
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|seconds| (1..=600).contains(seconds))
                .unwrap_or_else(|| settings.u64(keys::magic::TIMEOUT_SECONDS))
        } else {
            settings.u64(keys::magic::TIMEOUT_SECONDS)
        };
        let timeout = timeout.clamp(1, 600);
        ProviderSettings {
            base_url: config_or_env(keys::magic::BASE_URL, "EDITROOM_MAGIC_BASE_URL"),
            model: config_or_env(keys::magic::MODEL, "EDITROOM_MAGIC_MODEL"),
            openai_model: env_nonempty("EDITROOM_MAGIC_OPENAI_MODEL"),
            anthropic_model: env_nonempty("EDITROOM_MAGIC_ANTHROPIC_MODEL"),
            remote_enabled: settings.bool(keys::magic::REMOTE_ENABLED),
            local_key: env_nonempty("EDITROOM_MAGIC_LOCAL_KEY"),
            allow_insecure_http: settings.bool(keys::magic::ALLOW_INSECURE_HTTP),
            openai_key: env_nonempty("OPENAI_API_KEY"),
            anthropic_key: env_nonempty("ANTHROPIC_API_KEY"),
            timeout: Duration::from_secs(timeout),
        }
    }

    /// The base URL in effect for the compatible providers: the configured
    /// one, else the provider's public default.
    fn effective_base_url(&self, default: &str) -> String {
        self.base_url.clone().unwrap_or_else(|| default.to_string())
    }

    fn compat_availability(
        &self,
        remote_name: &str,
        key_env: &str,
        default_url: &str,
        env_key: &Option<String>,
    ) -> Compatibility {
        let url = self.effective_base_url(default_url);
        let local_endpoint = crate::http::is_local_endpoint(&url);
        let requires_key = !local_endpoint;
        let refuse = |reason: String, requires_key: bool| Compatibility {
            available: false,
            reason: Some(reason),
            requires_key,
            local_endpoint,
        };
        if let Err(error) = crate::http::validate_url(&url) {
            return refuse(format!("{remote_name}: {error}"), requires_key);
        }
        let https = url.starts_with("https://");
        let off_by_default = || {
            format!(
                "{remote_name}: remote endpoints are off by default (privacy); turn on magic.remoteEnabled in the settings file (Settings panel, Magic) and set {key_env}, or point magic.baseUrl at a local endpoint"
            )
        };
        if local_endpoint {
            // A local endpoint never receives OPENAI_API_KEY /
            // ANTHROPIC_API_KEY: only the explicit EDITROOM_MAGIC_LOCAL_KEY.
            // Sending that key over plain http:// to a non-loopback LAN host
            // needs the settings switch magic.allowInsecureHttp.
            if !https
                && !crate::http::is_loopback_endpoint(&url)
                && self.local_key.is_some()
                && !self.allow_insecure_http
            {
                return refuse(
                    format!(
                        "{remote_name}: refusing to send EDITROOM_MAGIC_LOCAL_KEY over plain http:// to a non-loopback host; use https:// or turn on magic.allowInsecureHttp in the settings file"
                    ),
                    false,
                );
            }
            return Compatibility {
                available: true,
                reason: None,
                requires_key: false,
                local_endpoint: true,
            };
        }
        if !self.remote_enabled {
            return refuse(off_by_default(), true);
        }
        if env_key.is_none() {
            return refuse(
                format!(
                    "{remote_name}: set {key_env} in the environment (keys are never stored or printed)"
                ),
                true,
            );
        }
        if !https && !self.allow_insecure_http {
            return refuse(
                format!(
                    "{remote_name}: refusing to send {key_env} over plain http:// to a non-local host; use https:// or turn on magic.allowInsecureHttp in the settings file"
                ),
                true,
            );
        }
        Compatibility {
            available: true,
            reason: None,
            requires_key: true,
            local_endpoint: false,
        }
    }

    /// The key a request to `url` carries: the local key for a local endpoint
    /// (never the provider env keys), the provider env key for a remote one.
    fn key_for(&self, url: &str, env_key: &Option<String>) -> Option<String> {
        if crate::http::is_local_endpoint(url) {
            self.local_key.clone()
        } else {
            env_key.clone()
        }
    }

    /// The providers this environment offers, with privacy and availability
    /// notes for the CLI and the UI.
    pub fn available(&self) -> Vec<ProviderInfo> {
        let mut out = vec![ProviderInfo {
            name: "local".to_string(),
            remote: false,
            requires_key: false,
            available: true,
            default_model: String::new(),
            note: "offline rule planner; nothing leaves this machine; deterministic".to_string(),
            unavailable_reason: None,
        }];
        let openai = self.compat_availability(
            "openai-compat",
            "OPENAI_API_KEY",
            "https://api.openai.com",
            &self.openai_key,
        );
        out.push(ProviderInfo {
            name: "openai-compat".to_string(),
            remote: !openai.local_endpoint,
            requires_key: openai.requires_key,
            available: openai.available,
            default_model: self
                .openai_model
                .clone()
                .or_else(|| self.model.clone())
                .unwrap_or_else(|| "gpt-4o-mini".to_string()),
            note: "OpenAI-compatible /v1/chat/completions endpoint; a local endpoint (settings magic.baseUrl) is allowed without remote and uses EDITROOM_MAGIC_LOCAL_KEY only; remote needs the settings switch magic.remoteEnabled and OPENAI_API_KEY; https:// (rustls) or local http://".to_string(),
            unavailable_reason: openai.reason,
        });
        let anthropic = self.compat_availability(
            "anthropic-compat",
            "ANTHROPIC_API_KEY",
            "https://api.anthropic.com",
            &self.anthropic_key,
        );
        out.push(ProviderInfo {
            name: "anthropic-compat".to_string(),
            remote: !anthropic.local_endpoint,
            requires_key: anthropic.requires_key,
            available: anthropic.available,
            default_model: self
                .anthropic_model
                .clone()
                .or_else(|| self.model.clone())
                .unwrap_or_else(|| "claude-sonnet-4-5".to_string()),
            note: "Anthropic-compatible /v1/messages endpoint; a local endpoint (settings magic.baseUrl) is allowed without remote and uses EDITROOM_MAGIC_LOCAL_KEY only; remote needs the settings switch magic.remoteEnabled and ANTHROPIC_API_KEY; https:// (rustls) or local http://".to_string(),
            unavailable_reason: anthropic.reason,
        });
        #[cfg(all(target_os = "macos", feature = "apple-local"))]
        out.push(ProviderInfo {
            name: "apple-local".to_string(),
            remote: false,
            requires_key: false,
            available: false,
            default_model: String::new(),
            note: "macOS FoundationModels placeholder: reports Unsupported (Apple-only API)"
                .to_string(),
            unavailable_reason: Some(
                "apple-local is a placeholder: Apple FoundationModels has no cross-platform API and this provider always returns Unsupported; use \"local\" or a configured compatible endpoint".to_string(),
            ),
        });
        out
    }

    /// Builds the named provider, or an error that says why it is not
    /// available (the same reasons as [`ProviderSettings::available`]).
    pub fn build(&self, name: &str) -> Result<Box<dyn MagicProvider>> {
        match name {
            "local" => Ok(Box::new(LocalRules)),
            "openai-compat" => {
                let availability = self.compat_availability(
                    "openai-compat",
                    "OPENAI_API_KEY",
                    "https://api.openai.com",
                    &self.openai_key,
                );
                if !availability.available {
                    return Err(MagicError::Unsupported(
                        availability
                            .reason
                            .unwrap_or_else(|| "openai-compat is unavailable".to_string()),
                    ));
                }
                let base_url = self.effective_base_url("https://api.openai.com");
                let key = self.key_for(&base_url, &self.openai_key);
                let model = self
                    .openai_model
                    .clone()
                    .or_else(|| self.model.clone())
                    .unwrap_or_else(|| "gpt-4o-mini".to_string());
                let mut client = OpenAiCompat::new(base_url, model, key);
                client.timeout = self.timeout;
                Ok(Box::new(client))
            }
            "anthropic-compat" => {
                let availability = self.compat_availability(
                    "anthropic-compat",
                    "ANTHROPIC_API_KEY",
                    "https://api.anthropic.com",
                    &self.anthropic_key,
                );
                if !availability.available {
                    return Err(MagicError::Unsupported(
                        availability
                            .reason
                            .unwrap_or_else(|| "anthropic-compat is unavailable".to_string()),
                    ));
                }
                let base_url = self.effective_base_url("https://api.anthropic.com");
                let key = self.key_for(&base_url, &self.anthropic_key);
                let model = self
                    .anthropic_model
                    .clone()
                    .or_else(|| self.model.clone())
                    .unwrap_or_else(|| "claude-sonnet-4-5".to_string());
                let mut client = AnthropicCompat::new(base_url, model, key);
                client.timeout = self.timeout;
                Ok(Box::new(client))
            }
            #[cfg(all(target_os = "macos", feature = "apple-local"))]
            "apple-local" => Err(MagicError::Unsupported(
                "apple-local is a placeholder: Apple FoundationModels is not available in this build (docs/REFERENCE-MAP.md §4); use \"local\" or a configured compatible endpoint".to_string(),
            )),
            #[cfg(not(all(target_os = "macos", feature = "apple-local")))]
            "apple-local" => Err(MagicError::Unsupported(
                "apple-local is a macOS-only placeholder behind the `apple-local` cargo feature"
                    .to_string(),
            )),
            other => Err(MagicError::Usage(format!(
                "unknown provider \"{other}\" (known: local, openai-compat, anthropic-compat)"
            ))),
        }
    }

    /// Builds a provider by name, defaulting to `local`.
    pub fn build_default(&self, name: Option<&str>) -> Result<Box<dyn MagicProvider>> {
        self.build(name.unwrap_or("local"))
    }
}

/// One entry of the provider list (`--providers`), serializable for JSON
/// output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub name: String,
    pub remote: bool,
    pub requires_key: bool,
    pub available: bool,
    pub default_model: String,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

/// Whether a project has any medium at all (for clear errors).
pub fn project_has_media(project: &Project) -> bool {
    !project.assets.is_empty()
}

/// The media kinds the local planner can put on a timeline.
pub fn has_visual_media(project: &Project) -> bool {
    project
        .assets
        .iter()
        .any(|asset| matches!(asset.kind, MediaKind::Video | MediaKind::Image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn sample_project() -> Project {
        let mut project = Project::new(1920, 1080, 30.0);
        project.assets.push(editroom_project::MediaAsset {
            id: uuid::Uuid::new_v4(),
            path: "/media/music.m4a".to_string(),
            relative_path: None,
            playable_path: None,
            name: "music".to_string(),
            kind: MediaKind::Audio,
            duration: 20.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        project
    }

    fn mock_server(
        status: &'static str,
        body: impl Into<String>,
        capture: Arc<Mutex<String>>,
    ) -> String {
        let body = body.into();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    match stream.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => {
                            request.extend_from_slice(&buffer[..count]);
                            let text = String::from_utf8_lossy(&request).to_string();
                            if let Some(end) = text.find("\r\n\r\n") {
                                let head = text[..end].to_lowercase();
                                let length = head
                                    .lines()
                                    .find_map(|line| line.strip_prefix("content-length:"))
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                                    .unwrap_or(0);
                                if request.len() >= end + 4 + length {
                                    break;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                *capture.lock().expect("capture") = String::from_utf8_lossy(&request).to_string();
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        format!("http://{addr}")
    }

    fn plan_json() -> &'static str {
        r#"{"steps":[{"edit":{"op":"add_marker","time":1.0,"name":"Intro"},"after":[],"delay":0.0}]}"#
    }

    #[test]
    fn openai_compat_sends_the_request_and_parses_the_plan() {
        let capture = Arc::new(Mutex::new(String::new()));
        let base = mock_server(
            "200 OK",
            format!(
                "{{\"choices\":[{{\"message\":{{\"content\":{}}}}}]}}",
                serde_json::to_string(plan_json()).expect("json")
            ),
            Arc::clone(&capture),
        );
        let provider =
            OpenAiCompat::new(&base, "test-model", Some("test-bearer-value".to_string()));
        let project = sample_project();
        let context = MagicContext::from_project(project, "add a marker", 0.0, Vec::new());
        let plan = provider.plan("add a marker", &context).expect("plan");
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].label, "Marker");
        let request = capture.lock().expect("capture").clone();
        assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
        assert!(request.contains("Authorization: Bearer test-bearer-value\r\n"));
        assert!(request.contains("\"model\":\"test-model\""));
        assert!(request.contains("add a marker"));
        // The Debug output never shows the key.
        let debug = format!("{provider:?}");
        assert!(!debug.contains("test-bearer-value"));
        assert!(debug.contains("***"));
    }

    #[test]
    fn anthropic_compat_sends_the_request_and_parses_text_blocks() {
        let capture = Arc::new(Mutex::new(String::new()));
        let base = mock_server(
            "200 OK",
            format!(
                "{{\"content\":[{{\"type\":\"text\",\"text\":{}}}]}}",
                serde_json::to_string(plan_json()).expect("json")
            ),
            Arc::clone(&capture),
        );
        let provider = AnthropicCompat::new(
            format!("{base}/v1"),
            "claude-test",
            Some("ant-key".to_string()),
        );
        assert_eq!(provider.endpoint(), format!("{base}/v1/messages"));
        let context = MagicContext::from_project(sample_project(), "add a marker", 0.0, Vec::new());
        let plan = provider.plan("add a marker", &context).expect("plan");
        assert_eq!(plan.steps.len(), 1);
        let request = capture.lock().expect("capture").clone();
        assert!(request.starts_with("POST /v1/messages HTTP/1.1\r\n"));
        assert!(request.contains("x-api-key: ant-key\r\n"));
        assert!(request.contains("anthropic-version: 2023-06-01\r\n"));
        assert!(request.contains("\"model\":\"claude-test\""));
        assert!(request.contains("\"system\":"));
        assert!(!format!("{provider:?}").contains("ant-key"));
    }

    #[test]
    fn an_invalid_plan_json_from_a_provider_is_an_error() {
        let capture = Arc::new(Mutex::new(String::new()));
        let base = mock_server(
            "200 OK",
            r#"{"choices":[{"message":{"content":"not json"}}]}"#,
            capture,
        );
        let provider = OpenAiCompat::new(base, "m", None);
        let context = MagicContext::from_project(sample_project(), "x", 0.0, Vec::new());
        let error = provider.plan("x", &context).expect_err("invalid json");
        assert!(matches!(error, MagicError::InvalidJson { .. }), "{error:?}");
    }

    #[test]
    fn an_unknown_edit_op_in_a_plan_is_an_error() {
        let error =
            parse_plan_json(r#"{"steps":[{"edit":{"op":"teleport"}}]}"#).expect_err("unknown op");
        assert!(matches!(error, MagicError::InvalidJson { .. }), "{error:?}");
    }

    #[test]
    fn a_plan_waiting_for_a_later_step_is_rejected() {
        let error = parse_plan_json(
            r#"{"steps":[{"edit":{"op":"add_marker","time":1.0,"name":"x"},"after":[0]}]}"#,
        )
        .expect_err("bad dependency");
        assert!(matches!(error, MagicError::InvalidPlan(_)), "{error:?}");
    }

    #[test]
    fn a_provider_http_error_is_reported_with_its_status_and_the_key_redacted() {
        let capture = Arc::new(Mutex::new(String::new()));
        // The endpoint echoes the key back in its error body.
        let base = mock_server(
            "401 Unauthorized",
            r#"{"error":"bad key secret-key-value"}"#,
            capture,
        );
        let provider = AnthropicCompat::new(base, "m", Some("secret-key-value".to_string()));
        let context = MagicContext::from_project(sample_project(), "x", 0.0, Vec::new());
        let error = provider.plan("x", &context).expect_err("http error");
        match &error {
            MagicError::Http { status, body } => {
                assert_eq!(*status, 401);
                assert!(body.contains("bad key"));
                assert!(body.contains("[redacted]"));
                assert!(
                    !body.contains("secret-key-value"),
                    "body echoed the key: {body}"
                );
            }
            other => panic!("expected Http, got {other:?}"),
        }
        assert!(!error.to_string().contains("secret-key-value"));
        assert!(!format!("{provider:?}").contains("secret-key-value"));
    }

    #[test]
    fn the_folder_mention_summary_never_carries_the_absolute_path() {
        let mut project = Project::new(1920, 1080, 30.0);
        project.assets.push(editroom_project::MediaAsset {
            id: uuid::Uuid::new_v4(),
            path: "/Users/alice/Secret/Drone/a.mp4".to_string(),
            relative_path: None,
            playable_path: None,
            name: "a".to_string(),
            kind: MediaKind::Video,
            duration: 4.0,
            width: 1280,
            height: 720,
            fps: 30.0,
            has_audio: false,
            bookmark: None,
            other: Default::default(),
        });
        project.other.insert(
            "folders".to_string(),
            json!([{"id": uuid::Uuid::new_v4().to_string(), "path": "/Users/alice/Secret/Drone"}]),
        );
        let context = MagicContext::from_project(project, "use @folder:Drone", 0.0, Vec::new());
        let text = context.summary_json().to_string();
        assert!(text.contains("\"name\":\"Drone\""), "{text}");
        assert!(!text.contains("/Users"), "absolute path leaked: {text}");
        assert!(!text.contains("alice"), "user name leaked: {text}");
        assert!(!text.contains("Secret"), "path component leaked: {text}");
    }

    #[test]
    fn a_missing_content_field_is_reported() {
        let capture = Arc::new(Mutex::new(String::new()));
        let base = mock_server("200 OK", r#"{"choices":[]}"#, capture);
        let provider = OpenAiCompat::new(base, "m", None);
        let context = MagicContext::from_project(sample_project(), "x", 0.0, Vec::new());
        let error = provider.plan("x", &context).expect_err("no content");
        assert!(matches!(error, MagicError::InvalidResponse(_)), "{error:?}");
    }

    fn find_info(settings: &ProviderSettings, name: &str) -> ProviderInfo {
        settings
            .available()
            .into_iter()
            .find(|info| info.name == name)
            .unwrap_or_else(|| panic!("no provider {name}"))
    }

    #[test]
    fn remote_providers_are_off_by_default_and_local_endpoints_need_no_remote_flag() {
        let settings = ProviderSettings::default();
        let local = find_info(&settings, "local");
        assert!(local.available && !local.remote && !local.requires_key);
        let openai = find_info(&settings, "openai-compat");
        assert!(!openai.available);
        assert!(openai.requires_key);
        assert!(openai.remote);
        assert!(
            openai
                .unavailable_reason
                .as_deref()
                .unwrap_or("")
                .contains("off by default")
        );
        assert!(matches!(
            settings.build("openai-compat"),
            Err(MagicError::Unsupported(_))
        ));
        // A key alone does not enable remote.
        let with_key = ProviderSettings {
            openai_key: Some("test-bearer-value".to_string()),
            ..ProviderSettings::default()
        };
        assert!(!find_info(&with_key, "openai-compat").available);
        assert!(!format!("{with_key:?}").contains("test-bearer-value"));

        // A local endpoint works without a key or the remote flag; it does
        // not require a key and is not reported as remote.
        let local_settings = ProviderSettings {
            base_url: Some("http://127.0.0.1:8080".to_string()),
            ..ProviderSettings::default()
        };
        let info = find_info(&local_settings, "openai-compat");
        assert!(info.available);
        assert!(!info.requires_key);
        assert!(!info.remote);
        assert!(local_settings.build("openai-compat").is_ok());
    }

    #[test]
    fn a_local_endpoint_never_receives_the_provider_env_key() {
        // Env key set, local endpoint, no local key: no Authorization header.
        let capture = Arc::new(Mutex::new(String::new()));
        let base = mock_server(
            "200 OK",
            format!(
                "{{\"choices\":[{{\"message\":{{\"content\":{}}}}}]}}",
                serde_json::to_string(plan_json()).expect("json")
            ),
            Arc::clone(&capture),
        );
        let settings = ProviderSettings {
            base_url: Some(base.clone()),
            openai_key: Some("env-secret-value".to_string()),
            ..ProviderSettings::default()
        };
        let provider = settings
            .build("openai-compat")
            .expect("local provider builds");
        let context = MagicContext::from_project(sample_project(), "add a marker", 0.0, Vec::new());
        provider.plan("add a marker", &context).expect("plan");
        let request = capture.lock().expect("capture").clone();
        assert!(!request.contains("Authorization"), "{request}");
        assert!(!request.contains("env-secret-value"));

        // With EDITROOM_MAGIC_LOCAL_KEY (settings.local_key), that key is
        // the one attached — still never the provider env key.
        let capture2 = Arc::new(Mutex::new(String::new()));
        let base2 = mock_server(
            "200 OK",
            format!(
                "{{\"choices\":[{{\"message\":{{\"content\":{}}}}}]}}",
                serde_json::to_string(plan_json()).expect("json")
            ),
            Arc::clone(&capture2),
        );
        let settings2 = ProviderSettings {
            base_url: Some(base2),
            openai_key: Some("env-secret-value".to_string()),
            local_key: Some("local-key-value".to_string()),
            ..ProviderSettings::default()
        };
        let provider2 = settings2
            .build("openai-compat")
            .expect("local provider builds");
        provider2.plan("add a marker", &context).expect("plan");
        let request2 = capture2.lock().expect("capture").clone();
        assert!(
            request2.contains("Authorization: Bearer local-key-value\r\n"),
            "{request2}"
        );
        assert!(!request2.contains("env-secret-value"));
    }

    #[test]
    fn plain_http_is_refused_for_keys_outside_loopback_without_the_explicit_switch() {
        // Remote public http + key: refused unless the explicit switch is on.
        let insecure = ProviderSettings {
            base_url: Some("http://example.com".to_string()),
            remote_enabled: true,
            openai_key: Some("test-bearer-value".to_string()),
            ..ProviderSettings::default()
        };
        let info = find_info(&insecure, "openai-compat");
        assert!(!info.available);
        assert!(
            info.unavailable_reason
                .as_deref()
                .unwrap_or("")
                .contains("plain http")
        );
        assert!(matches!(
            insecure.build("openai-compat"),
            Err(MagicError::Unsupported(_))
        ));
        let allowed = ProviderSettings {
            allow_insecure_http: true,
            ..insecure.clone()
        };
        assert!(find_info(&allowed, "openai-compat").available);
        assert!(allowed.build("openai-compat").is_ok());

        // Private LAN http + EDITROOM_MAGIC_LOCAL_KEY: same rule.
        let lan = ProviderSettings {
            base_url: Some("http://172.20.0.5:8000".to_string()),
            local_key: Some("lan-key".to_string()),
            ..ProviderSettings::default()
        };
        let info = find_info(&lan, "anthropic-compat");
        assert!(!info.available);
        assert!(
            info.unavailable_reason
                .as_deref()
                .unwrap_or("")
                .contains("non-loopback")
        );
        let lan_allowed = ProviderSettings {
            allow_insecure_http: true,
            ..lan
        };
        assert!(find_info(&lan_allowed, "anthropic-compat").available);
        // Loopback http + local key is fine without the switch.
        let loopback = ProviderSettings {
            base_url: Some("http://127.0.0.1:8080".to_string()),
            local_key: Some("loopback-key".to_string()),
            ..ProviderSettings::default()
        };
        assert!(find_info(&loopback, "anthropic-compat").available);
    }

    #[test]
    fn the_default_https_providers_work_when_remote_is_enabled_with_a_key() {
        let https = ProviderSettings {
            remote_enabled: true,
            openai_key: Some("test-bearer-value".to_string()),
            anthropic_key: Some("test-anthropic-value".to_string()),
            ..ProviderSettings::default()
        };
        let openai = find_info(&https, "openai-compat");
        assert!(openai.available, "{openai:?}");
        assert!(openai.requires_key);
        assert!(openai.remote);
        let anthropic = find_info(&https, "anthropic-compat");
        assert!(anthropic.available, "{anthropic:?}");
        assert!(anthropic.requires_key);
        assert!(https.build("openai-compat").is_ok());
        assert!(https.build("anthropic-compat").is_ok());

        // URL construction for the https defaults (no network involved).
        let openai_client = OpenAiCompat::new(
            "https://api.openai.com",
            "gpt-test",
            Some("test-bearer-value".to_string()),
        );
        assert_eq!(
            openai_client.endpoint(),
            "https://api.openai.com/v1/chat/completions"
        );
        let anthropic_client = AnthropicCompat::new(
            "https://api.anthropic.com",
            "claude-test",
            Some("test-anthropic-value".to_string()),
        );
        assert_eq!(
            anthropic_client.endpoint(),
            "https://api.anthropic.com/v1/messages"
        );
        // https is accepted by the URL validator.
        crate::http::validate_url(&openai_client.endpoint()).expect("https url valid");

        // Remote enabled but no key: unavailable, requiring the key.
        let no_key = ProviderSettings {
            remote_enabled: true,
            ..ProviderSettings::default()
        };
        let info = find_info(&no_key, "openai-compat");
        assert!(!info.available);
        assert!(info.requires_key);
        assert!(
            info.unavailable_reason
                .as_deref()
                .unwrap_or("")
                .contains("OPENAI_API_KEY")
        );
        assert!(!format!("{https:?}").contains("test-bearer-value"));
        assert!(!format!("{https:?}").contains("test-anthropic-value"));
    }

    #[cfg(all(target_os = "macos", feature = "apple-local"))]
    #[test]
    fn apple_local_is_reported_unavailable_and_its_plan_is_unsupported() {
        let settings = ProviderSettings::default();
        let info = find_info(&settings, "apple-local");
        assert!(!info.available);
        assert!(
            info.unavailable_reason
                .as_deref()
                .unwrap_or("")
                .contains("placeholder")
        );
        assert!(matches!(
            settings.build("apple-local"),
            Err(MagicError::Unsupported(_))
        ));
        let context = MagicContext::from_project(sample_project(), "x", 0.0, Vec::new());
        let error = AppleLocal
            .plan("x", &context)
            .expect_err("AppleLocal is a placeholder");
        assert!(matches!(error, MagicError::Unsupported(_)), "{error:?}");
    }

    #[test]
    fn local_rules_implements_the_provider_trait() {
        let mut project = Project::new(1920, 1080, 30.0);
        project.assets.push(editroom_project::MediaAsset {
            id: uuid::Uuid::new_v4(),
            path: "/media/clip.mp4".to_string(),
            relative_path: None,
            playable_path: None,
            name: "clip".to_string(),
            kind: MediaKind::Video,
            duration: 8.0,
            width: 1280,
            height: 720,
            fps: 30.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let context =
            MagicContext::from_project(project, "make a 5 second vertical video", 0.0, Vec::new());
        let plan = LocalRules
            .plan("make a 5 second vertical video", &context)
            .expect("plan");
        assert!(!plan.is_empty());
    }

    fn scratch_settings(name: &str, text: &str) -> std::path::PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-magic-tests"));
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = base
            .join("editroom-magic-tests")
            .join(format!("{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        let path = dir.join("settings.json");
        if !text.is_empty() {
            std::fs::write(&path, text).expect("settings file");
        }
        path
    }

    #[test]
    fn the_settings_file_holds_the_magic_switches_and_hot_reloads() {
        let path = scratch_settings("switches", "{}");
        let settings = editroom_settings::Settings::load_from(&path);
        let off = ProviderSettings::from_settings(&settings);
        assert!(!off.remote_enabled);
        assert!(!off.allow_insecure_http);
        assert_eq!(off.timeout, Duration::from_secs(120));
        let info = find_info(&off, "openai-compat");
        assert!(!info.available);
        let reason = info.unavailable_reason.unwrap_or_default();
        assert!(reason.contains("magic.remoteEnabled"), "{reason}");
        assert!(!reason.contains("EDITROOM_MAGIC_REMOTE"), "{reason}");

        // Editing the file takes effect at the next read — no restart.
        std::fs::write(
            &path,
            r#"{"magic.remoteEnabled": true, "magic.allowInsecureHttp": true, "magic.model": "m1", "magic.timeoutSeconds": 42}"#,
        )
        .expect("rewrite");
        // Give the change a distinct modification time so the hot reload sees it.
        let later = std::time::SystemTime::now() + Duration::from_secs(2);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open");
        file.set_modified(later).expect("mtime");
        let on = ProviderSettings::from_settings(&settings);
        assert!(on.remote_enabled);
        assert!(on.allow_insecure_http);
        assert_eq!(on.model.as_deref(), Some("m1"));
        assert_eq!(on.timeout, Duration::from_secs(42));
    }

    #[test]
    fn a_settings_file_remote_switch_still_needs_the_environment_key() {
        let path = scratch_settings(
            "remote-key",
            r#"{"magic.remoteEnabled": true, "magic.allowInsecureHttp": true}"#,
        );
        let settings = editroom_settings::Settings::load_from(&path);
        let mut ps = ProviderSettings::from_settings(&settings);
        ps.openai_key = None;
        let no_key = find_info(&ps, "openai-compat");
        assert!(!no_key.available);
        assert!(no_key.requires_key);
        assert!(
            no_key
                .unavailable_reason
                .unwrap_or_default()
                .contains("OPENAI_API_KEY")
        );
        ps.openai_key = Some("test-bearer-value".to_string());
        assert!(find_info(&ps, "openai-compat").available);
        assert!(ps.build("openai-compat").is_ok());
    }
}
