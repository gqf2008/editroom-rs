//! Errors of the render crate: bad specs, unreadable LUTs, missing fonts,
//! decode failures and export failures. Every variant carries enough context
//! to name the file or layer involved (no silent fallbacks).

use std::fmt;
use std::path::PathBuf;

/// Everything the compositor and its export path can fail with.
#[derive(Debug)]
pub enum RenderError {
    /// A spec or timeline value is unusable (zero size, negative duration, …).
    InvalidSpec(String),
    /// A `.cube` LUT could not be read or parsed.
    Lut {
        path: Option<PathBuf>,
        message: String,
    },
    /// Text could not be rasterised (no font, font parse failure, bad layout).
    Text(String),
    /// Decoding a source frame failed.
    Decode(String),
    /// The encoder subprocess could not be started or failed.
    Export(String),
    /// The caller flipped the cancel flag; nothing was written.
    Cancelled,
    /// An underlying I/O operation failed.
    Io(std::io::Error),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::InvalidSpec(message) => write!(f, "invalid render spec: {message}"),
            RenderError::Lut { path, message } => match path {
                Some(path) => write!(f, "LUT {}: {message}", path.display()),
                None => write!(f, "LUT: {message}"),
            },
            RenderError::Text(message) => write!(f, "text: {message}"),
            RenderError::Decode(message) => write!(f, "decode: {message}"),
            RenderError::Export(message) => write!(f, "export: {message}"),
            RenderError::Cancelled => write!(f, "cancelled"),
            RenderError::Io(error) => write!(f, "I/O: {error}"),
        }
    }
}

impl std::error::Error for RenderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RenderError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for RenderError {
    fn from(error: std::io::Error) -> Self {
        RenderError::Io(error)
    }
}

/// Convenience alias used throughout the crate.
pub type Result<T> = std::result::Result<T, RenderError>;
