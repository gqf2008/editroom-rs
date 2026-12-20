//! Project model for editroom-rs: the data document of an Editroom project and
//! the editing operations on it.
//!
//! Pure data and editing logic — no GUI, no FFmpeg, no audio. The JSON on disk
//! stays compatible with the original app ([Editroom], Swift/AppKit): a file
//! written by it loads here, and a file written here loads there.
//!
//! The envelope is `{"version":1,"project":{…}}` (original `EditorModel.swift`
//! `SavedDocument`), pretty-printed with sorted keys like the original's
//! `JSONEncoder` (`.prettyPrinted`, `.sortedKeys`). Project files use the
//! original extensions `room` and `cutplay`.
//!
//! Fields this crate does not model yet (project `magicHistory` or anything
//! a newer original adds) are collected into each struct's flattened `other`
//! map and written back verbatim on save, so nothing is lost opening a
//! project and saving it again.
//!
//! Times are `f64` seconds, IDs are UUIDs. UUIDs serialize uppercase with
//! hyphens, matching Swift's `uuidString`.
//!
//! [Editroom]: https://github.com/robbietilton/Editroom

#![forbid(unsafe_code)]

use uuid::Uuid;

pub mod captions;
mod edit;
pub mod effects;
pub mod error;
pub mod export;
pub mod fcpxml;
pub mod folders;
pub mod grade;
pub mod history;
pub mod model;
mod ops;
mod project;
mod query;
pub mod ramp;
pub mod render;
mod serde_uuid;
pub mod text;
pub mod transition;

pub use captions::{CaptionBlock, CaptionFix, CaptionStyle, CaptionTrack};
pub use effects::{
    BlendMode, ChromaKey, ClipBlend, ClipMask, ClipTransform, CopiedProperties, Equalizer,
    EqualizerPreset, FadeCurve, FilmGrain, HueSaturation, LevelsAdjust, VoiceIsolation,
};
pub use error::EditError;
pub use export::{
    ExportCodec, ExportFormat, ExportQuality, ExportSettings, ExportShape, NormalizedCrop,
};
pub use folders::{Folder, MediaTree};
pub use grade::{ColorGrade, GradeCopy, WheelPoint};
pub use history::History;
pub use model::{
    Clip, ClipKind, MIN_CLIP, Marker, MarkerTint, MediaAsset, MediaKind, Track, TrackKind,
};
pub use ops::MoveOptions;
pub use project::Project;
pub use ramp::{SourceClock, SpeedRamp};
pub use render::{
    AudioClipPlan, AudioPlan, AudioTrackPlan, DuckSpec, FrameLayer, FramePlan, GradePlan,
    LayerSource, RenderLayerPlan, RenderPlan, RenderTransition,
};
pub use text::{Rgba, TextOutline, TextShadow, TextStyle};
pub use transition::{
    AudioCrossfade, Transition, TransitionEdge, TransitionKind, TransitionPlan, TransitionSpan,
};

/// A clip's id (`Clip.id` in the original).
pub type ClipId = Uuid;
/// A track's id (`Track.id` in the original).
pub type TrackId = Uuid;
/// A media asset's id (`MediaAsset.id` in the original).
pub type AssetId = Uuid;
