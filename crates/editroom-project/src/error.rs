//! Errors returned by project loading and editing operations.

use std::fmt;

use crate::{AssetId, ClipId, TrackId, TrackKind};

/// Why a load, save or editing operation failed. Messages name the clip,
/// track, asset or value at fault.
#[derive(Debug)]
pub enum EditError {
    /// No clip with this id is in the project.
    ClipNotFound(ClipId),
    /// No asset with this id is in the project.
    AssetNotFound(AssetId),
    /// No track with this id is in the project.
    TrackNotFound(TrackId),
    /// The track is locked, so its clips can't be edited.
    TrackLocked { track_id: TrackId },
    /// The track exists but isn't the kind the operation needs.
    WrongTrackKind {
        track_id: TrackId,
        expected: TrackKind,
    },
    /// The trim would leave the clip shorter than the minimum length.
    TrimTooShort {
        clip_id: ClipId,
        to: f64,
        min_duration: f64,
    },
    /// The trim would run the clip past the end of its source media.
    TrimBeyondSource {
        clip_id: ClipId,
        to: f64,
        source_limit: f64,
    },
    /// The trim would make the clip overlap a neighbour on its track (or,
    /// for a head trim, run before time zero).
    TrimOverlap {
        clip_id: ClipId,
        to: f64,
        limit: f64,
    },
    /// The clip plays through a speed ramp, which this operation can't
    /// preserve yet (kept for operations that truly cannot handle ramps).
    SpeedRampUnsupported { clip_id: ClipId },
    /// Moving a clip by this many tracks would leave the track list.
    TrackOutOfRange { track_id: TrackId, offset: i32 },
    /// A value is outside the range the operation accepts.
    InvalidValue { what: &'static str },
    /// No unlocked track of this kind is available for a new clip.
    NoUnlockedTrack { kind: TrackKind },
    /// A marker already sits within half a frame of this time.
    MarkerAlreadyAt { time: f64 },
    /// The file exists but isn't shaped like an Editroom project document.
    BadDocument(String),
    /// Reading or writing the file failed.
    Io(std::io::Error),
    /// The file's JSON didn't match the project schema.
    Json(serde_json::Error),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::ClipNotFound(id) => write!(f, "clip {id} is not in the project"),
            EditError::AssetNotFound(id) => write!(f, "asset {id} is not in the project"),
            EditError::TrackNotFound(id) => write!(f, "track {id} is not in the project"),
            EditError::TrackLocked { track_id } => {
                write!(
                    f,
                    "track {track_id} is locked, so its clips can't be edited"
                )
            }
            EditError::WrongTrackKind { track_id, expected } => {
                write!(f, "track {track_id} is not a {expected} track")
            }
            EditError::TrimTooShort {
                clip_id,
                to,
                min_duration,
            } => write!(
                f,
                "trim of clip {clip_id} to {to:.6}s would leave it shorter than the minimum {min_duration:.6}s"
            ),
            EditError::TrimBeyondSource {
                clip_id,
                to,
                source_limit,
            } => write!(
                f,
                "trim of clip {clip_id} to {to:.6}s runs past the end of its source at {source_limit:.6}s"
            ),
            EditError::TrimOverlap { clip_id, to, limit } => write!(
                f,
                "trim of clip {clip_id} to {to:.6}s would overlap a neighbouring clip or run before the start at {limit:.6}s"
            ),
            EditError::SpeedRampUnsupported { clip_id } => write!(
                f,
                "clip {clip_id} plays through a speed ramp, which this operation cannot preserve"
            ),
            EditError::TrackOutOfRange { track_id, offset } => write!(
                f,
                "moving track {track_id} by {offset} track(s) would leave the track list"
            ),
            EditError::InvalidValue { what } => write!(f, "{what} is not a valid value"),
            EditError::NoUnlockedTrack { kind } => {
                write!(f, "there is no unlocked {kind} track to place the clip on")
            }
            EditError::MarkerAlreadyAt { time } => {
                write!(f, "a marker already sits within half a frame of {time:.6}s")
            }
            EditError::BadDocument(detail) => {
                write!(f, "not a valid Editroom project document: {detail}")
            }
            EditError::Io(e) => fmt::Display::fmt(e, f),
            EditError::Json(e) => fmt::Display::fmt(e, f),
        }
    }
}

impl std::error::Error for EditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EditError::Io(e) => Some(e),
            EditError::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for EditError {
    fn from(e: std::io::Error) -> Self {
        EditError::Io(e)
    }
}

impl From<serde_json::Error> for EditError {
    fn from(e: serde_json::Error) -> Self {
        EditError::Json(e)
    }
}
