//! The error type of the export pipeline.

use std::fmt;
use std::process::ExitStatus;

/// Everything that can go wrong on an export (or a probe).
#[derive(Debug)]
pub enum ExportError {
    /// The timeline holds something this exporter cannot produce this phase.
    /// The message names the clip (by id) and says why.
    Unsupported(String),
    /// No usable `ffmpeg` binary was found (`locate_ffmpeg` returned None, or
    /// the path handed in is not an executable file).
    FfmpegNotFound,
    /// ffmpeg ran and failed. Carries the full argument list it was given
    /// (without the program name), the exit status and whatever it wrote to
    /// stderr.
    Ffmpeg {
        command: Vec<String>,
        status: ExitStatus,
        stderr: String,
    },
    /// The export was cancelled through the cancel flag. The incomplete
    /// output file has been removed.
    Cancelled,
    /// A local file operation failed (spawning the process, removing a
    /// partial output, …).
    Io(std::io::Error),
    /// `ffprobe` could not be run, or its output could not be understood.
    /// The message says which file and what went wrong.
    Probe(String),
    /// Rendering the export's audio mix failed (decoding a clip, an
    /// unmeasurable loudness target, writing the interim WAV, …).
    Audio(String),
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportError::Unsupported(msg) => write!(f, "unsupported for export: {msg}"),
            ExportError::FfmpegNotFound => {
                write!(
                    f,
                    "ffmpeg not found (looked next to this program, then /opt/homebrew/bin, /usr/local/bin, /usr/bin)"
                )
            }
            ExportError::Ffmpeg {
                command,
                status,
                stderr,
            } => {
                write!(f, "ffmpeg failed ({status}): ffmpeg")?;
                for arg in command {
                    write!(f, " {arg}")?;
                }
                let stderr = stderr.trim_end();
                if stderr.is_empty() {
                    Ok(())
                } else {
                    write!(f, "\nffmpeg stderr: {stderr}")
                }
            }
            ExportError::Cancelled => write!(f, "export cancelled"),
            ExportError::Io(err) => write!(f, "io error: {err}"),
            ExportError::Probe(msg) => write!(f, "ffprobe: {msg}"),
            ExportError::Audio(msg) => write!(f, "audio: {msg}"),
        }
    }
}

impl std::error::Error for ExportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ExportError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ExportError {
    fn from(err: std::io::Error) -> Self {
        ExportError::Io(err)
    }
}

/// Result alias for the export pipeline.
pub type Result<T> = std::result::Result<T, ExportError>;

/// The clip-id prefix every per-clip `Unsupported` message carries, so the
/// message always names which clip blocked the export.
pub(crate) fn unsupported_clip(clip_id: editroom_project::ClipId, why: &str) -> ExportError {
    ExportError::Unsupported(format!("clip {clip_id}: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_the_clip_and_the_reason() {
        let id: editroom_project::ClipId = "00000000-0000-0000-0000-000000000000"
            .parse()
            .expect("nil uuid parses");
        let err = unsupported_clip(id, "speed is 2 (only 1 exports this phase)");
        assert!(err.to_string().contains(&id.to_string()));
        assert!(err.to_string().contains("speed is 2"));
    }

    #[test]
    fn display_of_ffmpeg_failure_carries_command_and_stderr() {
        // A real ExitStatus from a finished process keeps the variant honest.
        let status = std::process::Command::new("true")
            .status()
            .expect("true runs");
        let err = ExportError::Ffmpeg {
            command: vec!["-i".into(), "in.mp4".into()],
            status,
            stderr: "boom\n".into(),
        };
        let text = err.to_string();
        assert!(text.contains("in.mp4"));
        assert!(text.contains("boom"));
    }
}
