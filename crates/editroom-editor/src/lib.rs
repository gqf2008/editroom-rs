//! GUI-free editor core for editroom-rs: everything behind the views.
//!
//! The desktop shell (`editroom-app`, GPUI) owns windows and widgets; this
//! crate owns what they show and change. One [`Editor`] is one open project:
//! the document ([`Project`]) with its undo stack ([`History`]) and dirty
//! flag, the media library with its background caches (thumbnails,
//! filmstrips, waveforms, the viewer's still frame), the project file it was
//! opened from or saved to, and the export job writing an mp4.
//!
//! Layering: this crate sits between the UI and the three engine crates. It
//! adds no media, editing or exporting logic of its own — every edit is a
//! call into `editroom-project`, every decode into `editroom-media`, every
//! export into `editroom-export` — and adds the session duties they don't
//! have: one user action is one undo step with a label, results arrive on a
//! worker pool and are collected by [`Editor::poll_jobs`], and files are
//! saved atomically.
//!
//! Behaviour follows the original editor (`Editroom/Model/EditorModel.swift`,
//! `App/Shortcuts.swift`, `UI/TimelineCanvas.swift`); where this crate
//! knowingly differs, the item's documentation says so.
//!
//! # Threading
//!
//! An `Editor` lives on one thread (the UI thread holds it) and is not
//! `Sync`. Workers never touch it: they get plain values in and send plain
//! values back through a channel that [`Editor::poll_jobs`] drains. Call
//! `poll_jobs` once per frame before drawing; it never blocks.
//!
//! ```no_run
//! use std::path::PathBuf;
//!
//! let mut editor = editroom_editor::Editor::empty();
//! let imported = editor.import(&[PathBuf::from("clip.mp4")]);
//! let ids = editor.append_to_timeline(&imported.added, Default::default()).expect("clips");
//! editor.request_thumbnail(imported.added[0], 480);
//! for clip in &ids {
//!     editor.request_filmstrip(*clip, 12, 62);
//! }
//! // Each frame, before drawing:
//! let arrived = editor.poll_jobs();
//! editor.request_frame(1.5);
//! let still = editor.frame();
//! # let _ = (arrived, still);
//! ```
//!
//! Module map: [`document`] the session and its edits, [`import`] probing
//! files into library items, [`visuals`] the background caches, `jobs`
//! (private) the worker pool, [`timeline_map`] drawing snapshots, [`project_io`]
//! `.room` files, [`export_job`] exporting, [`playback`] the timeline player
//! wrapper, and [`commands`] / [`interaction`] the skeletons the next team
//! member fills in.

#![forbid(unsafe_code)]

pub mod commands;
pub mod composed;
pub mod document;
pub mod error;
pub mod export_job;
pub mod folders;
pub mod import;
pub mod interaction;
pub mod playback;
pub mod preview;
pub mod project_io;
pub mod timeline_map;
pub mod visuals;

mod jobs;

pub use commands::{CommandContext, CommandId, CommandOutcome, CommandSpec, MenuLocation, TabStep};
pub use composed::ComposedExportOptions;
pub use document::{Edge, Editor, ReloadOutcome, TimelineTarget, TrackSwitch, standard_fps};
pub use error::EditorError;
pub use export_job::ExportJob;
pub use folders::{
    FolderApplied, FolderJob, FolderJobContext, FolderPlan, FolderScan, ImportScanPlan,
    ReloadFolderOutcome, SyncOutcome, scan_import_paths,
};
pub use import::{ImportOutcome, LibraryItem};
pub use preview::PreviewFrame;
pub use project_io::{PROJECT_EXTENSIONS, SavePrepared, is_project_file, resolve_open_path};
pub use timeline_map::{ClipRow, MarkerRow, TimelineSnapshot, TrackRow};
pub use visuals::{ClipVisuals, Filmstrip, StillFrame};

pub use editroom_export::{ExportReport, Strategy};
pub use editroom_media::{BgraFrame, PlayerOptions, PlayerStats, VideoBackend, Waveform};
pub use editroom_project::{
    AssetId, ClipId, ColorGrade, Equalizer, ExportFormat, ExportSettings, ExportShape, FadeCurve,
    Folder, GradeCopy, History, Marker, MarkerTint, MediaAsset, MediaTree, MoveOptions,
    NormalizedCrop, Project, RenderPlan, TrackId, Transition, TransitionKind,
};

/// A marker's id (`Marker.id` in the original).
///
/// The project crate hands out its UUIDs under three aliases — [`ClipId`],
/// [`TrackId`] and [`AssetId`] — which are all the same `uuid::Uuid` type; a
/// marker's id is that type too. This alias re-exports it under the marker's
/// name, so callers name the type without a `uuid` dependency of their own.
pub type MarkerId = editroom_project::ClipId;
