//! Errors of the magic crate: every failure has a clear, user-facing
//! message; nothing here panics on bad input.

use std::fmt;

use editroom_editor::EditorError;
use editroom_project::{AssetId, ClipId, EditError, TrackId};

/// What can go wrong in Magic.
#[derive(Debug)]
pub enum MagicError {
    /// The project crate refused an edit.
    Edit(EditError),
    /// The editor crate refused an edit or an export.
    Editor(EditorError),
    /// A step names a clip that is not on the timeline.
    UnknownClip(ClipId),
    /// A step names a track that is not in the project.
    UnknownTrack(TrackId),
    /// A step names a library item that is not in the project.
    UnknownAsset(AssetId),
    /// The timeline has nothing to work on (no clips, or no clip at the
    /// place an explicit request names).
    EmptyTimeline(String),
    /// A plan's steps are malformed (bad `after` index, non-finite number).
    InvalidPlan(String),
    /// The prompt cannot be planned (e.g. an explicit edit has no target).
    NothingToDo(String),
    /// A provider or the local planner failed to produce a usable plan.
    Provider(String),
    /// A local rule could not parse the prompt (reported for clarity).
    InvalidPrompt(String),
    /// The HTTP endpoint could not be reached or failed.
    Network(String),
    /// The endpoint answered with a non-2xx status.
    Http { status: u16, body: String },
    /// The endpoint's response body was not the JSON shape the provider
    /// expects (missing choices/content, or content that is not JSON).
    InvalidResponse(String),
    /// A JSON document could not be parsed or serialized.
    InvalidJson {
        what: &'static str,
        source: serde_json::Error,
    },
    /// The operation is not supported (Apple local model, https, a step the
    /// editor crate has no API for).
    Unsupported(String),
    /// Reading or writing the prompt history failed.
    History(String),
    /// An export started by the CLI failed.
    Export(String),
    /// A file could not be read or written.
    Io(std::io::Error),
    /// Command-line usage error.
    Usage(String),
}

impl fmt::Display for MagicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MagicError::Edit(error) => write!(f, "project edit failed: {error}"),
            MagicError::Editor(error) => write!(f, "editor failed: {error}"),
            MagicError::UnknownClip(id) => write!(f, "no clip with id {id} on the timeline"),
            MagicError::UnknownTrack(id) => write!(f, "no track with id {id} in the project"),
            MagicError::UnknownAsset(id) => write!(f, "no library item with id {id}"),
            MagicError::EmptyTimeline(what) => write!(f, "nothing on the timeline: {what}"),
            MagicError::InvalidPlan(what) => write!(f, "invalid magic plan: {what}"),
            MagicError::NothingToDo(what) => write!(f, "nothing to do: {what}"),
            MagicError::Provider(what) => write!(f, "provider failed: {what}"),
            MagicError::InvalidPrompt(what) => write!(f, "could not read the request: {what}"),
            MagicError::Network(what) => write!(f, "network error: {what}"),
            MagicError::Http { status, body } => {
                let snippet: String = body.chars().take(300).collect();
                write!(f, "endpoint answered HTTP {status}: {snippet}")
            }
            MagicError::InvalidResponse(what) => write!(f, "unexpected response: {what}"),
            MagicError::InvalidJson { what, source } => write!(f, "invalid {what} JSON: {source}"),
            MagicError::Unsupported(what) => write!(f, "unsupported: {what}"),
            MagicError::History(what) => write!(f, "magic history: {what}"),
            MagicError::Export(what) => write!(f, "export failed: {what}"),
            MagicError::Io(error) => write!(f, "I/O error: {error}"),
            MagicError::Usage(what) => write!(f, "usage: {what}"),
        }
    }
}

impl std::error::Error for MagicError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MagicError::Edit(error) => Some(error),
            MagicError::Editor(error) => Some(error),
            MagicError::InvalidJson { source, .. } => Some(source),
            MagicError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<EditError> for MagicError {
    fn from(error: EditError) -> Self {
        MagicError::Edit(error)
    }
}

impl From<EditorError> for MagicError {
    fn from(error: EditorError) -> Self {
        MagicError::Editor(error)
    }
}

impl From<std::io::Error> for MagicError {
    fn from(error: std::io::Error) -> Self {
        MagicError::Io(error)
    }
}

/// Shorthand for magic results.
pub type Result<T> = std::result::Result<T, MagicError>;
