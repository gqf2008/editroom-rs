//! Offline analysis for editroom-rs: transcripts, content tags, search with
//! graceful degradation, contact sheets, and the verification helpers around
//! them.
//!
//! The original app leans on Apple frameworks for this (`Engine/Transcripts.swift`
//! uses `SpeechTranscriber`; `Engine/SceneTags.swift` uses Vision; `Engine/MediaAnalyzer.swift`
//! uses Vision for faces and aesthetics). Those are not portable, so this
//! crate builds a cross-platform, degrade-don't-fail framework around
//! external local tools the user installs themselves:
//!
//! - **Transcripts** ([`transcript`], [`whisper_cli`], [`store::TranscriptStore`]):
//!   a [`Provider`] trait plus [`WhisperCli`], which drives a whisper.cpp /
//!   whisper-ctranslate2 / openai-whisper CLI the user already has, parses its
//!   JSON (or SRT/VTT fallback), caches the transcript on disk keyed by the
//!   asset's path + size + mtime and the provider's version, and exposes the
//!   original's word/phrase search (`says`, `snippet`, `occurrences`,
//!   [`search_transcript`] with a time range).
//! - **Content tags** ([`tags`]): [`AssetTags`] with the original Vision
//!   vocabulary's aliases, singular/stem matching and typing rule; an
//!   optional [`ExternalCmdTagger`] that runs a user-configured local command
//!   (ONNX/CLIP wrapper) or talks to a local HTTP endpoint. No weights are
//!   bundled and nothing is sent off the machine.
//! - **Search** ([`search`]): [`SearchIndex`] searches tags when a tagger is
//!   available and otherwise degrades to metadata, file names and transcript
//!   text, flagging `degraded: true` with the reason on the response and
//!   every hit.
//! - **Contact sheets** ([`contact_sheet`]): a grid of frames (or one photo)
//!   as a JPEG, laid out like `MCP/ContactSheet.swift`.
//!
//! Every provider reports availability as [`ProviderStatus`] (`available` +
//! `reason`), and cached calls return [`Outcome`] (`Ready` / `Unavailable` /
//! `Failed`) — no panic when no CLI, model or tagger is installed.
//!
//! No model weights are shipped in this repository; see `README.md` for
//! installing whisper.cpp and pointing the providers at local models.
//!
//! The integration tests under `tests/` drive fake CLIs (shell scripts that
//! print known JSON), real FFmpeg-generated fixtures for the format matrix
//! and contact sheets, and a 400-clip project for the long-project stress
//! example (`examples/stress.rs`).

#![forbid(unsafe_code)]

pub mod cache;
pub mod cancel;
pub mod captions;
pub mod config;
pub mod contact_sheet;
pub mod error;
pub mod provider;
pub mod search;
pub mod store;
pub mod tags;
pub mod transcript;
pub mod whisper_cli;

pub use cache::{AssetFingerprint, JsonCache, default_cache_dir};
pub use cancel::CancelToken;
pub use captions::{
    CaptionBlocksReport, CaptionFailure, CaptionTranscripts, caption_blocks, caption_blocks_report,
    caption_blocks_report_with, caption_blocks_with, caption_transcripts, caption_transcripts_with,
};
pub use config::AnalysisConfig;
pub use contact_sheet::{ContactSheet, ContactSheetOptions, contact_sheet};
pub use error::{AnalysisError, Result};
pub use provider::{
    Outcome, Provider, ProviderStatus, TagResult, TranscribeResult, TranscriptRequest,
};
pub use search::{
    MatchSource, SearchEntry, SearchHit, SearchIndex, SearchOptions, SearchResponse, TagMatch,
    match_tags,
};
pub use store::{TagStore, TranscriptStore};
pub use tags::{
    AssetTags, ExternalCmdTagger, Tag, TagKind, TagRequest, Tagger, TaggerBackend, aliases,
    parse_tags_json, same_stem, singular,
};
pub use transcript::{
    Segment, TimeRange, Transcript, TranscriptHit, TranscriptOccurrence, TranscriptSnippet, Word,
    search_transcript, tokens,
};
pub use whisper_cli::{
    CliFlavor, WhisperCli, WhisperCliConfig, detect_program_in, parse_srt, parse_transcript_json,
    parse_vtt, parse_whisper_json,
};
