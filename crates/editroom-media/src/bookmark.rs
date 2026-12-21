//! Finding a file or folder again after it is renamed or moved on its drive
//! (original `Bookmark`, `MediaFolders.swift:66–82`).
//!
//! macOS stores a minimal `NSURL` bookmark (base64 in the project JSON, as
//! Swift's `Data` does); other platforms have no equivalent and return
//! `None`, so the editor falls back to paths and `relativePath`.
//!
//! The platform calls need `objc2`'s `unsafe` glue; they live here because
//! `editroom-media` is the crate that owns platform FFI (VideoToolbox, audio
//! devices) and the other crates keep `#![forbid(unsafe_code)]`.

/// A bookmark for `path`, base64-encoded `NSURL` bookmark data, for the
/// project's `folder.bookmark` / `asset.bookmark`. `None` when the platform
/// has no bookmark support or the system refused to make one.
pub fn make(path: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos::make(path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        None
    }
}

/// Where the bookmarked file or folder is now: its path when the bookmark
/// resolves to something that still exists and is not in the Trash
/// (original `Bookmark.resolve`, `MediaFolders.swift:73–81`). The path is
/// returned as the system reports it; callers standardize it lexically.
/// `None` when it is gone, in the Trash, not a bookmark, or on a platform
/// without bookmarks.
pub fn resolve(bookmark: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos::resolve(bookmark)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = bookmark;
        None
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use base64::Engine as _;
    use objc2_foundation::{
        NSData, NSString, NSURL, NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions,
    };

    pub(super) fn make(path: &str) -> Option<String> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        let data = url
            .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
                NSURLBookmarkCreationOptions::MinimalBookmark,
                None,
                None,
            )
            .ok()?;
        Some(base64::engine::general_purpose::STANDARD.encode(data.to_vec()))
    }

    pub(super) fn resolve(bookmark: &str) -> Option<String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(bookmark.trim())
            .ok()?;
        let data = NSData::with_bytes(&bytes);
        let options = NSURLBookmarkResolutionOptions::WithoutUI
            | NSURLBookmarkResolutionOptions::WithoutMounting;
        // SAFETY: `NSData::with_bytes` copies the bytes, the relative URL is
        // none, and a null `is_stale` pointer is allowed by Foundation (the
        // stale flag is not needed: a resolved URL that exists is used as
        // it is, as in the original).
        let url = unsafe {
            NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
                &data,
                options,
                None,
                core::ptr::null_mut(),
            )
        }
        .ok()?;
        let path = url.path()?.to_string();
        if path.contains("/.Trash/") || !std::path::Path::new(&path).exists() {
            return None;
        }
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbage_bookmarks_resolve_to_nothing() {
        assert_eq!(resolve("not base64 !!!"), None);
        assert_eq!(resolve(""), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_bookmark_follows_a_renamed_file() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-media-tests"));
        let dir = base.join(format!(
            "bookmark-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let before = dir.join("before.mov");
        std::fs::write(&before, b"x").expect("write");
        let before_text = before.to_string_lossy().into_owned();
        let bookmark = make(&before_text).expect("bookmark");
        assert!(!bookmark.is_empty());
        let resolved = resolve(&bookmark);
        assert!(
            resolved.as_deref() == Some(before_text.as_str())
                || resolved
                    .as_deref()
                    .is_some_and(|path| path.ends_with("/before.mov")),
            "{resolved:?}"
        );
        let after = dir.join("after.mov");
        std::fs::rename(&before, &after).expect("rename");
        let moved = resolve(&bookmark).expect("found after the rename");
        assert!(moved.ends_with("/after.mov"), "{moved}");
        // A deleted file resolves to nothing.
        std::fs::remove_file(&after).expect("delete");
        assert_eq!(resolve(&bookmark), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
