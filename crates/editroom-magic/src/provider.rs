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
//!   local endpoint with `EDITROOM_MAGIC_BASE_URL` (loopback or private LAN
//!   over `http://`, e.g. a local relay or Strata box), and optionally pick
//!   the model with `EDITROOM_MAGIC_MODEL` (or the per-provider variable).
//! - **Remote Claude / OpenAI are off by default.** They only appear when
//!   `EDITROOM_MAGIC_REMOTE=1` is set *and* the provider's key is in the
//!   environment (`ANTHROPIC_API_KEY` / `OPENAI_API_KEY`). Keys are read
//!   from the environment only, are never logged or shown in `Debug`, never
//!   written to the history file, and never appear in error messages. The
//!   built-in HTTP/1.1 client is plain `http://` only (no TLS crate is
//!   added, AGENTS.md §8), so the default `https://api.openai.com` /
//!   `https://api.anthropic.com` endpoints are reported unavailable with
//!   that reason; use a local http relay via `EDITROOM_MAGIC_BASE_URL`.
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
                    json!({"kind": "folder", "path": path, "only_direct": only})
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
                body: response.body,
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
                body: response.body,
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

impl ProviderSettings {
    /// Reads the settings from the environment:
    /// `EDITROOM_MAGIC_BASE_URL`, `EDITROOM_MAGIC_MODEL`,
    /// `EDITROOM_MAGIC_OPENAI_MODEL`, `EDITROOM_MAGIC_ANTHROPIC_MODEL`,
    /// `EDITROOM_MAGIC_REMOTE`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`,
    /// `EDITROOM_MAGIC_TIMEOUT` (seconds).
    pub fn from_env() -> ProviderSettings {
        let remote_enabled = env_nonempty("EDITROOM_MAGIC_REMOTE").is_some_and(|value| {
            value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
        });
        let timeout = env_nonempty("EDITROOM_MAGIC_TIMEOUT")
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|seconds| (1..=600).contains(seconds))
            .map(Duration::from_secs)
            .unwrap_or(Duration::from_secs(60));
        ProviderSettings {
            base_url: env_nonempty("EDITROOM_MAGIC_BASE_URL"),
            model: env_nonempty("EDITROOM_MAGIC_MODEL"),
            openai_model: env_nonempty("EDITROOM_MAGIC_OPENAI_MODEL"),
            anthropic_model: env_nonempty("EDITROOM_MAGIC_ANTHROPIC_MODEL"),
            remote_enabled,
            openai_key: env_nonempty("OPENAI_API_KEY"),
            anthropic_key: env_nonempty("ANTHROPIC_API_KEY"),
            timeout,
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
        key: &Option<String>,
    ) -> (bool, Option<String>) {
        let url = self.effective_base_url(default_url);
        let configured = self.base_url.is_some();
        let off_by_default = || {
            (
                false,
                Some(format!(
                    "{remote_name}: remote endpoints are off by default (privacy); set EDITROOM_MAGIC_REMOTE=1 and {key_env}, or point EDITROOM_MAGIC_BASE_URL at a local http endpoint"
                )),
            )
        };
        if !configured && !self.remote_enabled {
            return off_by_default();
        }
        if url.starts_with("https://") {
            return (
                false,
                Some(format!(
                    "{remote_name}: {} is https; the built-in HTTP/1.1 client has no TLS (set EDITROOM_MAGIC_BASE_URL to a local http endpoint or relay)",
                    if configured {
                        "the configured endpoint"
                    } else {
                        "the default endpoint"
                    }
                )),
            );
        }
        if crate::http::is_local_endpoint(&url) {
            return (true, None);
        }
        if !self.remote_enabled {
            return off_by_default();
        }
        if key.is_none() {
            return (
                false,
                Some(format!(
                    "{remote_name}: set {key_env} in the environment (keys are never stored or printed)"
                )),
            );
        }
        (true, None)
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
        let (openai_ok, openai_reason) = self.compat_availability(
            "openai-compat",
            "OPENAI_API_KEY",
            "https://api.openai.com",
            &self.openai_key,
        );
        out.push(ProviderInfo {
            name: "openai-compat".to_string(),
            remote: self
                .base_url
                .as_ref()
                .map(|url| !crate::http::is_local_endpoint(url))
                .unwrap_or(true),
            requires_key: self.base_url.is_none(),
            available: openai_ok,
            default_model: self
                .openai_model
                .clone()
                .or_else(|| self.model.clone())
                .unwrap_or_else(|| "gpt-4o-mini".to_string()),
            note: "OpenAI-compatible /v1/chat/completions endpoint; set EDITROOM_MAGIC_BASE_URL for a local endpoint; remote needs EDITROOM_MAGIC_REMOTE=1 and OPENAI_API_KEY; http:// only".to_string(),
            unavailable_reason: openai_reason,
        });
        let (anthropic_ok, anthropic_reason) = self.compat_availability(
            "anthropic-compat",
            "ANTHROPIC_API_KEY",
            "https://api.anthropic.com",
            &self.anthropic_key,
        );
        out.push(ProviderInfo {
            name: "anthropic-compat".to_string(),
            remote: self
                .base_url
                .as_ref()
                .map(|url| !crate::http::is_local_endpoint(url))
                .unwrap_or(true),
            requires_key: self.base_url.is_none(),
            available: anthropic_ok,
            default_model: self
                .anthropic_model
                .clone()
                .or_else(|| self.model.clone())
                .unwrap_or_else(|| "claude-sonnet-4-5".to_string()),
            note: "Anthropic-compatible /v1/messages endpoint; set EDITROOM_MAGIC_BASE_URL for a local endpoint; remote needs EDITROOM_MAGIC_REMOTE=1 and ANTHROPIC_API_KEY; http:// only".to_string(),
            unavailable_reason: anthropic_reason,
        });
        #[cfg(all(target_os = "macos", feature = "apple-local"))]
        out.push(ProviderInfo {
            name: "apple-local".to_string(),
            remote: false,
            requires_key: false,
            available: true,
            default_model: String::new(),
            note: "macOS FoundationModels placeholder: returns Unsupported (Apple-only API)"
                .to_string(),
            unavailable_reason: None,
        });
        out
    }

    /// Builds the named provider, or an error that says why it is not
    /// available (the same reasons as [`ProviderSettings::available`]).
    pub fn build(&self, name: &str) -> Result<Box<dyn MagicProvider>> {
        match name {
            "local" => Ok(Box::new(LocalRules)),
            "openai-compat" => {
                let (ok, reason) = self.compat_availability(
                    "openai-compat",
                    "OPENAI_API_KEY",
                    "https://api.openai.com",
                    &self.openai_key,
                );
                if !ok {
                    return Err(MagicError::Unsupported(
                        reason.unwrap_or_else(|| "openai-compat is unavailable".to_string()),
                    ));
                }
                let base_url = self.effective_base_url("https://api.openai.com");
                let model = self
                    .openai_model
                    .clone()
                    .or_else(|| self.model.clone())
                    .unwrap_or_else(|| "gpt-4o-mini".to_string());
                let mut client = OpenAiCompat::new(base_url, model, self.openai_key.clone());
                client.timeout = self.timeout;
                Ok(Box::new(client))
            }
            "anthropic-compat" => {
                let (ok, reason) = self.compat_availability(
                    "anthropic-compat",
                    "ANTHROPIC_API_KEY",
                    "https://api.anthropic.com",
                    &self.anthropic_key,
                );
                if !ok {
                    return Err(MagicError::Unsupported(
                        reason.unwrap_or_else(|| "anthropic-compat is unavailable".to_string()),
                    ));
                }
                let base_url = self.effective_base_url("https://api.anthropic.com");
                let model = self
                    .anthropic_model
                    .clone()
                    .or_else(|| self.model.clone())
                    .unwrap_or_else(|| "claude-sonnet-4-5".to_string());
                let mut client = AnthropicCompat::new(base_url, model, self.anthropic_key.clone());
                client.timeout = self.timeout;
                Ok(Box::new(client))
            }
            #[cfg(all(target_os = "macos", feature = "apple-local"))]
            "apple-local" => Ok(Box::new(AppleLocal)),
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
    fn a_provider_http_error_is_reported_with_its_status() {
        let capture = Arc::new(Mutex::new(String::new()));
        let base = mock_server("401 Unauthorized", r#"{"error":"bad key"}"#, capture);
        let provider = AnthropicCompat::new(base, "m", Some("secret-key".to_string()));
        let context = MagicContext::from_project(sample_project(), "x", 0.0, Vec::new());
        let error = provider.plan("x", &context).expect_err("http error");
        match error {
            MagicError::Http { status, body } => {
                assert_eq!(status, 401);
                assert!(body.contains("bad key"));
            }
            other => panic!("expected Http, got {other:?}"),
        }
        assert!(!format!("{provider:?}").contains("secret-key"));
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

    #[test]
    fn remote_providers_are_off_by_default_and_local_endpoints_need_no_remote_flag() {
        let settings = ProviderSettings::default();
        let providers = settings.available();
        let local = providers
            .iter()
            .find(|info| info.name == "local")
            .expect("local");
        assert!(local.available && !local.remote);
        let openai = providers
            .iter()
            .find(|info| info.name == "openai-compat")
            .expect("openai");
        assert!(!openai.available);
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
        assert!(
            !with_key
                .available()
                .iter()
                .find(|info| info.name == "openai-compat")
                .expect("openai")
                .available
        );
        // A local endpoint works without a key or the remote flag.
        let local_settings = ProviderSettings {
            base_url: Some("http://127.0.0.1:8080".to_string()),
            ..ProviderSettings::default()
        };
        let info = local_settings
            .available()
            .into_iter()
            .find(|info| info.name == "openai-compat")
            .expect("openai");
        assert!(info.available);
        assert!(local_settings.build("openai-compat").is_ok());
        // Remote enabled + key + local relay endpoint is available.
        let remote_relay = ProviderSettings {
            base_url: Some("http://172.20.0.5:8000".to_string()),
            remote_enabled: true,
            anthropic_key: Some("ant-key".to_string()),
            ..ProviderSettings::default()
        };
        assert!(
            remote_relay
                .available()
                .iter()
                .find(|info| info.name == "anthropic-compat")
                .expect("anthropic")
                .available
        );
        assert!(remote_relay.build("anthropic-compat").is_ok());
        // The default https endpoints are refused by the plain-http client.
        let https = ProviderSettings {
            remote_enabled: true,
            openai_key: Some("test-bearer-value".to_string()),
            ..ProviderSettings::default()
        };
        let info = https
            .available()
            .into_iter()
            .find(|info| info.name == "openai-compat")
            .expect("openai");
        assert!(!info.available);
        assert!(
            info.unavailable_reason
                .as_deref()
                .unwrap_or("")
                .contains("https")
        );
        // Settings' Debug never prints a key.
        assert!(!format!("{with_key:?}").contains("test-bearer-value"));
        assert!(!format!("{https:?}").contains("test-bearer-value"));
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
}
