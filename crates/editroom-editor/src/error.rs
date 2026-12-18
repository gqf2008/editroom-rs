//! The one error type of the editor core.

use std::fmt;

/// Why an editor operation failed. Messages are meant for status lines:
/// short, naming the clip, track, asset or file at fault.
#[derive(Debug)]
pub enum EditorError {
    /// An edit was refused by the project document (unknown clip, locked
    /// track, a trim past the source, …).
    Edit(editroom_project::EditError),
    /// Probing or decoding media failed.
    Media(editroom_media::Error),
    /// Planning or running an export failed.
    Export(editroom_export::ExportError),
    /// Compositing a preview frame (or a composed export) failed.
    Render(editroom_render::RenderError),
    /// The request can't be honoured by this phase or by this file (an
    /// image asked for a waveform, a clip that plays no media, …). The
    /// message says what and why.
    Unsupported(String),
    /// Reading or writing a file failed.
    Io(std::io::Error),
    /// Something else has to finish first. The message says what.
    Busy(String),
    /// Reserved for the skeleton modules (`commands`, `interaction`,
    /// `playback`) until the next team members implement them.
    Unimplemented(&'static str),
}

impl fmt::Display for EditorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditorError::Edit(error) => fmt::Display::fmt(error, f),
            EditorError::Media(error) => fmt::Display::fmt(error, f),
            EditorError::Export(error) => fmt::Display::fmt(error, f),
            EditorError::Render(error) => fmt::Display::fmt(error, f),
            EditorError::Unsupported(why) => write!(f, "unsupported: {why}"),
            EditorError::Io(error) => fmt::Display::fmt(error, f),
            EditorError::Busy(what) => write!(f, "busy: {what}"),
            EditorError::Unimplemented(what) => write!(f, "not implemented yet: {what}"),
        }
    }
}

impl std::error::Error for EditorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EditorError::Edit(error) => Some(error),
            EditorError::Media(error) => Some(error),
            EditorError::Export(error) => Some(error),
            EditorError::Render(error) => Some(error),
            EditorError::Io(error) => Some(error),
            EditorError::Unsupported(_) | EditorError::Busy(_) | EditorError::Unimplemented(_) => {
                None
            }
        }
    }
}

impl From<editroom_project::EditError> for EditorError {
    fn from(error: editroom_project::EditError) -> Self {
        EditorError::Edit(error)
    }
}

impl From<editroom_media::Error> for EditorError {
    fn from(error: editroom_media::Error) -> Self {
        EditorError::Media(error)
    }
}

impl From<editroom_export::ExportError> for EditorError {
    fn from(error: editroom_export::ExportError) -> Self {
        EditorError::Export(error)
    }
}

impl From<editroom_render::RenderError> for EditorError {
    fn from(error: editroom_render::RenderError) -> Self {
        EditorError::Render(error)
    }
}

impl From<std::io::Error> for EditorError {
    fn from(error: std::io::Error) -> Self {
        EditorError::Io(error)
    }
}

#[cfg(test)]
mod tests {
    use super::EditorError;
    use std::error::Error as _;

    /// Errors cross from the worker threads to the editor thread inside job
    /// results, so the type has to be `Send`.
    #[test]
    fn editor_error_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<EditorError>();
    }

    #[test]
    fn display_of_each_variant() {
        let io = EditorError::Io(std::io::Error::other("disk full"));
        assert_eq!(io.to_string(), "disk full");
        assert!(
            io.source().is_some(),
            "the io error stays reachable as the source"
        );
        let unsupported = EditorError::Unsupported("x.mp3 has no video stream".to_owned());
        assert_eq!(
            unsupported.to_string(),
            "unsupported: x.mp3 has no video stream"
        );
        assert!(unsupported.source().is_none());
        assert_eq!(
            EditorError::Busy("an export is already running".to_owned()).to_string(),
            "busy: an export is already running"
        );
        assert_eq!(
            EditorError::Unimplemented("Playback::play").to_string(),
            "not implemented yet: Playback::play"
        );
    }
}
