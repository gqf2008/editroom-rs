//! Small helpers shared by the HTTP, stdio and tool layers.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// Locks a mutex, recovering the guard when another thread panicked while
/// holding it (a poisoned lock must not take the whole server down).
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Times in the protocol are shown to three decimals, like the original.
pub(crate) fn round3(value: f64) -> f64 {
    if !value.is_finite() {
        return value;
    }
    (value * 1000.0).round() / 1000.0
}

/// A UUID as the original writes it: uppercase, hyphenated.
pub(crate) fn uuid_string(id: uuid::Uuid) -> String {
    id.to_string().to_uppercase()
}

/// Expands a leading `~/` (or a bare `~`) against the user's home directory
/// (`$HOME` on Unix, `%USERPROFILE%` on Windows — [`editroom_magic::history::home_dir`]);
/// anything else is returned unchanged. Like the original's
/// `expandingTildeInPath`.
pub(crate) fn expand_tilde(raw: &str) -> PathBuf {
    expand_tilde_with(raw, editroom_magic::history::home_dir().as_deref())
}

/// Pure core of [`expand_tilde`] (the home directory is a parameter so the
/// expansion is testable without the environment).
fn expand_tilde_with(raw: &str, home: Option<&Path>) -> PathBuf {
    let trimmed = raw.trim();
    match home {
        Some(home) if trimmed == "~" => home.to_path_buf(),
        Some(home) => match trimmed.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(trimmed),
        },
        None => PathBuf::from(trimmed),
    }
}

/// Absolute path for a user-supplied path, keeping the error message readable.
pub(crate) fn absolute(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Whether two paths name the same file, robust to case-insensitive volumes,
/// symlinks (including symlinked parent folders), `..` components and a
/// target that does not exist yet.
///
/// Existing files are compared by device + inode on Unix, which catches
/// symlinks and case-folded aliases on APFS. Otherwise both paths are
/// resolved through canonicalized parents and compared by file name
/// (case-insensitively on macOS and Windows).
pub(crate) fn paths_equal(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    if let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) {
        use std::os::unix::fs::MetadataExt;
        if ma.dev() == mb.dev() && ma.ino() == mb.ino() {
            return true;
        }
        // Two existing but different files are not the same file, even if
        // their spellings would compare equal on a case-sensitive volume.
        return false;
    }
    fn key(path: &Path) -> Option<(PathBuf, String)> {
        let abs = std::path::absolute(path).ok()?;
        let resolved = fs::canonicalize(&abs).ok();
        let target = resolved.as_deref().unwrap_or(abs.as_path());
        let parent = target.parent()?;
        let parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        let mut name = target.file_name()?.to_string_lossy().into_owned();
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            name = name.to_lowercase();
        }
        Some((parent, name))
    }
    match (key(a), key(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);

    fn scratch(name: &str) -> PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-mcp-target"));
        let dir = base.join("editroom-mcp-tests").join(format!(
            "util-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn tilde_expands_against_the_platform_home_only() {
        let home = Path::new("/home/u");
        assert_eq!(expand_tilde_with("~", Some(home)), PathBuf::from("/home/u"));
        assert_eq!(
            expand_tilde_with("~/Movies/out.mp4", Some(home)),
            PathBuf::from("/home/u/Movies/out.mp4")
        );
        assert_eq!(
            expand_tilde_with("  ~/a b/c.mp4 ", Some(home)),
            PathBuf::from("/home/u/a b/c.mp4"),
            "surrounding whitespace is trimmed"
        );
        assert_eq!(
            expand_tilde_with("~other/x", Some(home)),
            PathBuf::from("~other/x"),
            "only a bare ~ or ~/ expands"
        );
        assert_eq!(
            expand_tilde_with("~/x", None),
            PathBuf::from("~/x"),
            "no home directory: unchanged"
        );
        assert_eq!(
            expand_tilde_with("rel/path.mp4", Some(home)),
            PathBuf::from("rel/path.mp4")
        );
        assert_eq!(
            expand_tilde_with("/abs/path.mp4", Some(home)),
            PathBuf::from("/abs/path.mp4")
        );
    }

    #[test]
    fn paths_equal_handles_relative_spelling_and_missing_targets() {
        let dir = scratch("spelling");
        let a = dir.join("film.room");
        let b = dir.join("sub").join("..").join("film.room");
        fs::create_dir_all(dir.join("sub")).expect("sub dir");
        assert!(
            paths_equal(&a, &b),
            "dot-dot spellings of a missing target match"
        );
        assert!(paths_equal(&a, &a));
        assert!(!paths_equal(&a, &dir.join("other.room")));
        assert!(!paths_equal(&a, &dir.join("sub").join("film.room")));
    }

    #[cfg(unix)]
    #[test]
    fn paths_equal_resolves_symlinks_and_hard_links() {
        use std::os::unix::fs::symlink;
        let dir = scratch("symlink");
        let real_dir = dir.join("real");
        fs::create_dir_all(&real_dir).expect("real dir");
        let file = real_dir.join("clip.mp4");
        fs::write(&file, b"media").expect("write");
        let file_link = dir.join("alias.room");
        symlink(&file, &file_link).expect("file symlink");
        assert!(
            paths_equal(&file, &file_link),
            "symlink to an existing file"
        );
        assert!(paths_equal(&file, &real_dir.join(".").join("clip.mp4")));
        let dir_link = dir.join("linked");
        symlink(&real_dir, &dir_link).expect("dir symlink");
        // Missing target reached through a symlinked parent directory.
        assert!(paths_equal(
            &real_dir.join("new.room"),
            &dir_link.join("new.room")
        ));
        let hard = real_dir.join("hard.mp4");
        fs::hard_link(&file, &hard).expect("hard link");
        assert!(paths_equal(&file, &hard), "hard links share the inode");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn paths_equal_case_folds_on_case_insensitive_volumes() {
        let dir = scratch("case");
        let file = dir.join("Clip.MP4");
        fs::write(&file, b"media").expect("write");
        assert!(paths_equal(&file, &dir.join("clip.mp4")));
        assert!(paths_equal(&dir.join("New.Room"), &dir.join("new.room")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn paths_equal_is_case_sensitive_on_linux() {
        let dir = scratch("case-linux");
        let file = dir.join("Clip.MP4");
        fs::write(&file, b"media").expect("write");
        // Targets that do not exist yet are compared by name, which is
        // case-sensitive on Linux whatever volume the scratch folder is on.
        assert!(!paths_equal(&dir.join("New.Room"), &dir.join("new.room")));
        // Existing files are matched through the volume: on a case-folding
        // volume (a virtiofs share of APFS, vfat, ...) "clip.mp4" resolves
        // to the same file as "Clip.MP4", so the property under test only
        // exists on a case-sensitive volume. Say so and skip instead of
        // failing on the mount's attribute (the colima container's
        // CARGO_TARGET_DIR sits on virtiofs; the same binary passes with an
        // ext4 target dir).
        if dir.join("clip.mp4").exists() {
            eprintln!(
                "SKIPPED: scratch folder {} is on a case-insensitive volume",
                dir.display()
            );
            assert!(
                paths_equal(&file, &dir.join("clip.mp4")),
                "on a case-folding volume both spellings are the same file"
            );
            return;
        }
        assert!(!paths_equal(&file, &dir.join("clip.mp4")));
    }
}
