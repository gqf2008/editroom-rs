//! Same-file path comparison shared by the export guards.
//!
//! Two paths name the same file when:
//! - both exist and (on Unix) have the same device and inode — this catches
//!   symlinks, hard links and case variants of one file; on other platforms
//!   it falls through to the canonical comparison below;
//! - otherwise both canonicalise to the same path;
//! - otherwise (one or both missing) their canonical parent directory plus
//!   file name are equal, case-folded only on macOS and Windows (whose
//!   default volumes are case-insensitive) and compared exactly on Linux.

use std::path::{Path, PathBuf};

/// Whether `a` and `b` refer to the same file.
pub fn paths_same(a: &Path, b: &Path) -> bool {
    if let (Ok(_ma), Ok(_mb)) = (std::fs::metadata(a), std::fs::metadata(b)) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            return _ma.dev() == _mb.dev() && _ma.ino() == _mb.ino();
        }
    }
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return fold(ca) == fold(cb);
    }
    let normalized = |p: &Path| -> Option<PathBuf> {
        let abs = std::path::absolute(p).ok()?;
        let parent = abs.parent()?;
        let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        Some(parent.join(abs.file_name()?))
    };
    match (normalized(a), normalized(b)) {
        (Some(a), Some(b)) => fold(a) == fold(b),
        _ => false,
    }
}

fn fold(path: PathBuf) -> String {
    #[cfg(any(target_os = "macos", windows))]
    {
        path.to_string_lossy().to_lowercase()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        path.to_string_lossy().into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_path_missing_targets_compare_parent_and_name() {
        let dir =
            std::env::temp_dir().join(format!("editroom-export-paths-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let missing = dir.join("out.mp4");
        assert!(paths_same(&missing, &missing));
        assert!(paths_same(&dir.join(".").join("out.mp4"), &missing));
        assert!(!paths_same(&missing, &dir.join("other.mp4")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_and_symlinks_name_the_same_file() {
        let dir = std::env::temp_dir().join(format!(
            "editroom-export-paths-links-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let original = dir.join("media.mp4");
        std::fs::write(&original, b"x").expect("write");
        let hard = dir.join("hard.mp4");
        std::fs::hard_link(&original, &hard).expect("hard link");
        let link = dir.join("link.mp4");
        std::os::unix::fs::symlink(&original, &link).expect("symlink");
        assert!(paths_same(&original, &hard), "hard link is the same file");
        assert!(
            paths_same(&original, &link),
            "symlink resolves to the same file"
        );
        let other = dir.join("other.mp4");
        std::fs::write(&other, b"y").expect("write");
        assert!(!paths_same(&original, &other));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
