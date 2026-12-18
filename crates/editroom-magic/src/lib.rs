//! Magic for editroom-rs: the planning IR, the local rule planner, the
//! preview / confirm / apply flow with one-step undo, and the provider
//! abstraction with privacy switches.
//!
//! Translated from the original `Magic/` directory (Swift, Editroom
//! v1.3.7; docs/REFERENCE-MAP.md §4):
//!
//! - [`ir`] — `MagicEdit`, `MagicTask` / [`ChoreographedStep`],
//!   [`MagicPlan`], `MagicGradeKey`, `MagicTransition`, `SpeedRamp`,
//!   `ZoomMode`, `SeededRandom`, `MagicEase`. JSON-serializable.
//! - [`mentions`] — `@playhead`, `@selected`, `@in-out`, `@clip:`, `@marker:`,
//!   `@folder:`, library names, clip/marker/folder labels, typed times and
//!   spans.
//! - [`brain`] — the rule reading of a request ([`LocalRecipe`]) with
//!   English and Chinese keywords (the original's `says(...)` rules; the
//!   FoundationModels intent model is replaced by rules, see
//!   docs/REFERENCE-MAP.md §4).
//! - [`planner`] — [`LocalRules`] (the default provider), [`AutoPlanner`] +
//!   [`Choreographer`] for a new cut, [`LocalImprover`].
//! - [`draft`] — the hidden project copy (`MCPDraft` equivalent):
//!   [`MagicDraft`], [`apply_edit`], [`plan_from_edits`],
//!   [`apply_plan_draft`], [`apply_plan_with_history`] (one undo step on a
//!   `Project` + [`editroom_project::History`]).
//! - [`apply`] — [`apply_plan`] on an open [`editroom_editor::Editor`]
//!   through its existing public API, reporting each step's outcome and the
//!   undo steps it actually took (the editor has no "replace the project in
//!   one step" API yet).
//! - [`provider`] — [`MagicProvider`], [`MagicContext`], [`OpenAiCompat`],
//!   [`AnthropicCompat`], [`ProviderSettings`] (remote providers off by
//!   default, https through ureq/rustls when enabled, keys from the
//!   environment only, a local endpoint gets only
//!   `EDITROOM_MAGIC_LOCAL_KEY`), and the macOS-only `apple-local`
//!   placeholder behind the `apple-local` cargo feature.
//! - [`history`] — [`MagicHistory`]: the last 20 prompts in a user-level
//!   file (never keys).
//! - [`preview`] — one human-readable line per step.
//! - [`cli`] — the `editroom-magic` command line.
//!
//! Nothing in this crate calls a paid service, opens a socket or touches a
//! file unless the caller asks for it; no API key is stored here or read
//! from anything but the environment.

#![forbid(unsafe_code)]

pub mod apply;
pub mod brain;
pub mod cli;
pub mod draft;
pub mod error;
pub mod history;
pub mod http;
pub mod ir;
pub mod mentions;
pub mod planner;
pub mod preview;
pub mod provider;

pub use apply::{ApplyReport, StepOutcome, apply_plan, step_supported};
pub use brain::{FrameShape, LocalRecipe, MusicChoice, Pace, TitleSpot, ZoomWish};
pub use draft::{
    DraftApplyReport, MagicDraft, apply_edit, apply_plan_draft, apply_plan_with_history,
    new_title_clip, plan_from_edits, project_fingerprint, save_project_atomic,
};
pub use error::{MagicError, Result};
pub use history::{HISTORY_LIMIT, MagicHistory, MagicHistoryEntry};
pub use ir::{
    ChoreographedStep, MagicEdit, MagicGradeKey, MagicPlan, MagicTask, MagicTransition, MuteTarget,
    SeededRandom, SpeedRamp, TransitionKind, ZoomMode, ease,
};
pub use mentions::{MagicMention, MagicPointers, MentionHit};
pub use planner::{
    AutoPlanner, Choreographer, DecisionMusic, DecisionShot, EditDecision, LocalImprover,
    LocalRules,
};
pub use preview::describe_edit;
pub use provider::{
    AnthropicCompat, MagicContext, MagicProvider, OpenAiCompat, ProviderInfo, ProviderSettings,
};
