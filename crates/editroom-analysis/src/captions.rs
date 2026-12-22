//! Caption transcripts and laid-out caption blocks for one project.
//!
//! One shared pipeline for the places that draw captions outside the app's
//! live caption worker: `editroom-mcp` (export and `get_frame`),
//! `editroom-magic` (its composed export) and the app's headless `--export`.
//! They all need the project's caption blocks before they render: the words
//! of each captioned clip's asset from the transcript cache (a fresh local
//! whisper run only for a cache miss when a provider is available), laid out
//! by [`CaptionLayout::blocks`].
//!
//! The provider and the cache directory come from the same
//! [`AnalysisConfig`] the app's Search panel and caption worker read
//! (`analysis.*` settings, hot-reloaded), so a transcript cached by the GUI
//! is reused by the CLI/MCP and vice versa. Assets whose file is offline or
//! that have no audio are skipped, like the app's worker does. Nothing runs
//! when no audio asset is captioned; an unavailable or failing provider
//! degrades to whatever the cache holds plus the reason.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use editroom_project::captions::{CaptionBlock, CaptionLayout, TranscriptWord};
use editroom_project::{AssetId, Project};

use crate::cache::default_cache_dir;
use crate::config::AnalysisConfig;
use crate::provider::{Outcome, Provider, TranscriptRequest};
use crate::store::TranscriptStore;
use crate::transcript::Transcript;

/// Transcript words per captioned asset (the `CaptionLayout::blocks` input).
pub type CaptionTranscripts = HashMap<AssetId, Vec<TranscriptWord>>;

/// A captioned audio asset whose transcript could not be obtained although
/// its file is online: the provider was unavailable or its transcription
/// failed. (Assets that are offline or have no audio are skipped by design,
/// not recorded as failures.)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionFailure {
    /// The asset whose transcript is missing.
    pub asset_id: AssetId,
    /// The asset's display name (for notes).
    pub name: String,
    /// Why the transcript could not be obtained.
    pub reason: String,
}

/// The captioned project's laid-out blocks plus what could not be
/// transcribed: `unavailable` is the legacy "why transcripts were
/// unavailable" reason (the first failure; also set when the provider is
/// unavailable while cached transcripts still draw), and `failures` names
/// every captioned audio asset whose transcript could not be obtained —
/// non-empty with non-empty `blocks` when only some assets failed.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionBlocksReport {
    pub blocks: Vec<CaptionBlock>,
    pub unavailable: Option<String>,
    pub failures: Vec<CaptionFailure>,
}

fn words_of(transcript: &Transcript) -> Vec<TranscriptWord> {
    transcript
        .words
        .iter()
        .map(|word| TranscriptWord {
            start: word.start,
            end: word.end,
            text: word.text.clone(),
        })
        .collect()
}

/// The transcript words of `project`'s captioned clips, using the settings
/// file (`analysis.*`) for the provider and the cache directory, plus the
/// reason transcripts were unavailable when a captioned asset could not be
/// transcribed.
pub fn caption_transcripts(project: &Project) -> (CaptionTranscripts, Option<String>) {
    caption_transcripts_with(project, &AnalysisConfig::load())
}

/// [`caption_transcripts`] with an explicit configuration (tests, and
/// callers that already loaded the settings).
pub fn caption_transcripts_with(
    project: &Project,
    config: &AnalysisConfig,
) -> (CaptionTranscripts, Option<String>) {
    let (map, reason, _failures) = caption_transcripts_detailed(project, config);
    (map, reason)
}

/// [`caption_transcripts_with`] plus the per-asset failures (see
/// [`CaptionFailure`]), in project order.
fn caption_transcripts_detailed(
    project: &Project,
    config: &AnalysisConfig,
) -> (CaptionTranscripts, Option<String>, Vec<CaptionFailure>) {
    let provider = config.whisper_cli();
    let status = provider.status();
    let cache_dir = config.cache_dir.clone().unwrap_or_else(default_cache_dir);
    let store = TranscriptStore::new(cache_dir);
    let mut map: CaptionTranscripts = HashMap::new();
    let mut reason: Option<String> = None;
    let mut failures: Vec<CaptionFailure> = Vec::new();
    let mut seen: HashSet<AssetId> = HashSet::new();
    for clip in project.captioned_clips() {
        let Some(asset_id) = clip.asset_id else {
            continue;
        };
        if !seen.insert(asset_id) {
            continue;
        }
        let Some(asset) = project.asset(asset_id) else {
            continue;
        };
        if !asset.has_audio {
            continue;
        }
        let path = PathBuf::from(asset.url());
        if !path.is_file() {
            continue;
        }
        let name = if asset.name.is_empty() {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "asset".to_owned())
        } else {
            asset.name.clone()
        };
        let request = TranscriptRequest::new(&path);
        let mut failure: Option<String> = None;
        let transcript = if let Some(cached) = store.cached(&provider, &request) {
            Some(cached)
        } else if status.available {
            match store.transcribe(&provider, &request) {
                Outcome::Ready(transcript) => Some(transcript),
                other => {
                    let text = other.reason().unwrap_or("transcription failed").to_owned();
                    failure = Some(text);
                    None
                }
            }
        } else {
            let text = status
                .reason
                .clone()
                .or_else(|| Some("provider unavailable".to_owned()))
                .expect("just filled in");
            failure = Some(text);
            None
        };
        if let Some(text) = failure {
            if reason.is_none() {
                reason = Some(text.clone());
            }
            failures.push(CaptionFailure {
                asset_id,
                name,
                reason: text,
            });
        }
        if let Some(transcript) = transcript {
            map.insert(asset_id, words_of(&transcript));
        }
    }
    if !status.available && reason.is_none() && !map.is_empty() {
        reason = status.reason.clone();
    }
    (map, reason, failures)
}

/// The project's caption blocks laid out from its captioned clips'
/// transcripts: [`caption_transcripts`] then [`CaptionLayout::blocks`] (the
/// same layout the app's caption worker and the MCP tools use). Empty when
/// no transcript words are cached or obtainable; the second value is the
/// reason transcripts were unavailable.
pub fn caption_blocks(project: &Project) -> (Vec<CaptionBlock>, Option<String>) {
    caption_blocks_with(project, &AnalysisConfig::load())
}

/// [`caption_blocks`] with an explicit configuration.
pub fn caption_blocks_with(
    project: &Project,
    config: &AnalysisConfig,
) -> (Vec<CaptionBlock>, Option<String>) {
    let report = caption_blocks_report_with(project, config);
    (report.blocks, report.unavailable)
}

/// [`caption_blocks`] plus the per-asset transcript failures: with several
/// captioned assets, some may produce blocks while others could not be
/// transcribed (provider unavailable or transcription failed); the caller
/// can then say the captions are partial instead of suppressing every note.
pub fn caption_blocks_report(project: &Project) -> CaptionBlocksReport {
    caption_blocks_report_with(project, &AnalysisConfig::load())
}

/// [`caption_blocks_report`] with an explicit configuration.
pub fn caption_blocks_report_with(
    project: &Project,
    config: &AnalysisConfig,
) -> CaptionBlocksReport {
    let (words, unavailable, failures) = caption_transcripts_detailed(project, config);
    let blocks = CaptionLayout::blocks(project, &|id| words.get(&id).cloned());
    CaptionBlocksReport {
        blocks,
        unavailable,
        failures,
    }
}
