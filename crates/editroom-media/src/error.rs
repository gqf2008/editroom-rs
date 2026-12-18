//! Error type shared by the whole media engine.

use std::path::PathBuf;

/// Everything the media engine can fail with. `Display` is meant for UI
/// status lines: short, no backtraces, no raw FFmpeg codes.
#[derive(Debug)]
pub enum Error {
    /// The file does not exist (checked before FFmpeg opens it).
    NotFound(PathBuf),
    /// Opening, demuxing or reading metadata failed.
    Probe(String),
    /// Decoding video failed.
    Decode(String),
    /// Decoding or resampling audio failed.
    Audio(String),
    /// The media does not support the operation (e.g. thumbnails of an
    /// audio-only file, or a backend that is not available yet).
    Unsupported(String),
    Io(std::io::Error),
    /// Reserved for the step-2 playback engine stubs.
    Unimplemented(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound(path) => write!(f, "media file not found: {}", path.display()),
            Error::Probe(why) => write!(f, "probe failed: {why}"),
            Error::Decode(why) => write!(f, "video decode failed: {why}"),
            Error::Audio(why) => write!(f, "audio decode failed: {why}"),
            Error::Unsupported(why) => write!(f, "unsupported: {why}"),
            Error::Io(error) => write!(f, "io error: {error}"),
            Error::Unimplemented(what) => write!(f, "not implemented yet: {what}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// "More input needed" / "no more output" are not errors in ffmpeg-next 9:
/// EAGAIN arrives as the *positive* POSIX code (35 on macOS, 11 on Linux),
/// EOF as `Error::Eof`. Reading it as the negative AVERROR would turn "needs
/// more input" into a failure (P0, `docs/ARCHITECTURE.md` §4.1).
pub(crate) fn is_retryable(error: &ffmpeg_next::Error) -> bool {
    matches!(
        error,
        ffmpeg_next::Error::Eof
            | ffmpeg_next::Error::Other {
                errno: libc::EAGAIN
            }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ffmpeg-next hands EAGAIN back as the *positive* POSIX code. Reading it
    /// as the negative AVERROR would turn "needs more input" into a failure.
    /// Carried over from the P0 spikes; now in one place for the whole crate.
    #[test]
    fn only_eagain_and_eof_are_retryable() {
        assert!(is_retryable(&ffmpeg_next::Error::Eof));
        assert!(is_retryable(&ffmpeg_next::Error::Other {
            errno: libc::EAGAIN
        }));
        assert!(!is_retryable(&ffmpeg_next::Error::Other {
            errno: -libc::EAGAIN
        }));
        assert!(!is_retryable(&ffmpeg_next::Error::Other {
            errno: libc::EINVAL
        }));
        assert!(!is_retryable(&ffmpeg_next::Error::InputChanged));
    }
}
