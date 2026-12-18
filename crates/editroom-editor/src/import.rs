//! Importing: turning files on disk into library items.
//!
//! Mirrors the original's import (`EditorModel.importFiles`,
//! `EditorModel.swift:1611`, and `MediaStore.importFile`, `MediaStore.swift:133`):
//! each file is probed once — nothing decoded — and becomes a `MediaAsset`
//! named after its file, with its length, size, frame rate and whether it
//! has sound. A file that can't be read is reported on its own; the rest
//! still import.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use editroom_media::probe;
use editroom_project::{AssetId, MediaAsset, MediaKind};

use crate::BgraFrame;
use crate::error::EditorError;

/// What one call to [`crate::Editor::import`] did.
#[derive(Debug, Default)]
pub struct ImportOutcome {
    /// The library items the paths resolve to, in the order given: the items
    /// just added, and — for a file already in the library — its existing
    /// item (a file is never imported twice).
    pub added: Vec<AssetId>,
    /// The files that could not be read, each with why, in the order given.
    pub failed: Vec<(PathBuf, EditorError)>,
}

/// One item of the media library, as [`crate::Editor::library`] lists them.
#[derive(Clone, Debug)]
pub struct LibraryItem<'a> {
    /// The library item.
    pub asset: &'a MediaAsset,
    /// Its poster (a frame near the start), once [`crate::Editor::request_thumbnail`]
    /// has produced one; `None` until then and for audio.
    pub thumb: Option<Arc<BgraFrame>>,
}

/// File extensions the original treats as still images (any `UTType`
/// conforming to `.image`, `MediaFolders.swift:57`): they become image items
/// with no length, not one-frame videos.
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "heif", "avif",
];

/// What the original's import panel accepts (`MediaFolder.types`:
/// movies, video, audio, images and the extra containers ffmpeg converts),
/// spelled as file extensions for a file dialog.
pub const MEDIA_EXTENSIONS: &[&str] = &[
    "mov", "mp4", "m4v", "mkv", "webm", "avi", "flv", "wmv", "mts", "m2ts", "ts", "mxf", "ogv",
    "3gp", "mpg", "mpeg", "vob", "f4v", "m4a", "mp3", "aac", "wav", "aiff", "aif", "flac", "ogg",
    "opus", "caf",
    // Still images (the same list as `IMAGE_EXTENSIONS`, spelled out: const
    // arrays cannot be concatenated in stable Rust).
    "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "heif", "avif",
];

/// Whether `path` names a still image, by its extension (case-insensitive).
pub fn is_image_path(path: &Path) -> bool {
    extension_of(path).is_some_and(|ext| IMAGE_EXTENSIONS.contains(&ext.as_str()))
}

/// Whether `path` has one of the extensions the import panel accepts.
pub fn is_media_path(path: &Path) -> bool {
    extension_of(path).is_some_and(|ext| MEDIA_EXTENSIONS.contains(&ext.as_str()))
}

/// The path's extension, lowercased, without the dot.
fn extension_of(path: &Path) -> Option<String> {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
}

/// A fresh library item id.
///
/// The project crate owns the UUID type but exposes no generator; its only
/// public constructor that mints one is `Marker::new`. Until `editroom-project`
/// re-exports `Uuid::new_v4` (asked for in the delivery report), this is the
/// one place an id is minted, and the one line to change.
pub(crate) fn fresh_id() -> AssetId {
    editroom_project::Marker::new(0.0, "").id
}

/// Probes one file and builds its library item: `name` is the file name
/// without extension, `path` the absolute path, and `kind`, `duration`,
/// `width`, `height`, `fps` and `has_audio` what the container reports
/// (original `MediaAsset(id:path:name:kind:duration:width:height:fps:hasAudio:)`).
///
/// Fails for a missing file, a file no demuxer opens, a file with neither a
/// video nor an audio stream, or a path that can't be made absolute.
pub fn probe_asset(path: &Path) -> Result<MediaAsset, EditorError> {
    let absolute = std::path::absolute(path).map_err(EditorError::Io)?;
    let info = probe(&absolute)?;
    let kind = if is_image_path(&absolute) {
        MediaKind::Image
    } else if info.video.is_some() {
        MediaKind::Video
    } else if info.audio.is_some() {
        MediaKind::Audio
    } else {
        return Err(EditorError::Unsupported(format!(
            "{} has neither a video nor an audio stream",
            path.display()
        )));
    };
    let (width, height, fps) = match (&info.video, kind) {
        (Some(video), MediaKind::Video) | (Some(video), MediaKind::Image) => (
            i64::from(video.width),
            i64::from(video.height),
            info.fps().unwrap_or(0.0),
        ),
        _ => (0, 0, 0.0),
    };
    Ok(MediaAsset {
        id: fresh_id(),
        path: absolute.to_string_lossy().into_owned(),
        relative_path: None,
        playable_path: None,
        name: file_stem(&absolute),
        kind,
        duration: info.duration.as_secs_f64(),
        width,
        height,
        fps,
        has_audio: info.audio.is_some(),
        bookmark: None,
        other: Default::default(),
    })
}

/// The file name without its extension, as the original names an item
/// (`url.deletingPathExtension().lastPathComponent`); the whole path when
/// the file has no name to show.
fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_and_media_paths_match_by_extension() {
        assert!(is_image_path(Path::new("/a/b/Poster.PNG")));
        assert!(!is_image_path(Path::new("/a/b/clip.mov")));
        assert!(is_media_path(Path::new("/a/b/clip.MOV")));
        assert!(!is_media_path(Path::new("/a/b/notes.txt")));
        assert!(!is_image_path(Path::new("noextension")));
    }

    #[test]
    fn name_is_the_file_name_without_extension() {
        assert_eq!(file_stem(Path::new("/media/clip-a.mp4")), "clip-a");
        assert_eq!(file_stem(Path::new("/media/archive.tar.gz")), "archive.tar");
    }

    #[test]
    fn fresh_ids_are_distinct() {
        let ids: Vec<AssetId> = (0..64).map(|_| fresh_id()).collect();
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn probing_a_missing_file_reports_it() {
        let error = probe_asset(Path::new("/nonexistent/editroom-rs/no-such-file.mp4"))
            .expect_err("no file");
        assert!(matches!(error, EditorError::Media(_)), "{error:?}");
    }
}
