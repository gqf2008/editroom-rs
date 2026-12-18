//! On-disk JSON caches keyed by an asset fingerprint and a provider version.
//!
//! A cache entry stays valid while the asset path, its size, its modification
//! time and the provider's version (flavor, model, command template) are all
//! unchanged. Any of those changing produces a different key, so a changed
//! file or an upgraded provider is a miss rather than stale data — the cache
//! invalidates itself without a manual purge. Entries are written atomically
//! (temporary file + rename) and a corrupt entry is treated as a miss with a
//! line on stderr.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{AnalysisError, Result};

/// FNV-1a 64-bit: a stable, dependency-free hash for cache keys and versions.
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The crate's cache directory when the caller does not pass one: the
/// configured `analysis.cacheDir` (settings file, else the
/// `EDITROOM_ANALYSIS_CACHE` fallback; see
/// [`AnalysisConfig::load`](crate::config::AnalysisConfig::load)), else
/// `$XDG_CACHE_HOME/editroom-analysis`, else `~/.cache/editroom-analysis`,
/// else the OS temporary directory.
pub fn default_cache_dir() -> PathBuf {
    if let Some(dir) = crate::config::AnalysisConfig::load().cache_dir {
        return dir;
    }
    if let Some(dir) = std::env::var_os("XDG_CACHE_HOME")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("editroom-analysis");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home).join(".cache").join("editroom-analysis");
    }
    std::env::temp_dir().join("editroom-analysis")
}

/// What a cache entry belongs to: one asset file as the provider saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct AssetFingerprint {
    /// The asset path as given (normalised to a string; not canonicalised so
    /// a moved symlink target still invalidates through its mtime/size).
    pub path: String,
    /// File size in bytes.
    pub size: u64,
    /// Modification time, seconds since the Unix epoch (0 when unknown).
    pub modified_secs: i64,
    /// Nanosecond part of the modification time.
    pub modified_nanos: u32,
    /// Provider name, e.g. `"whisper-cli"` or `"external-cmd-tagger"`.
    pub provider: String,
    /// Provider version string (flavor, model, template, ...).
    pub version: String,
}

impl AssetFingerprint {
    /// Reads the asset's metadata and pairs it with the provider identity.
    pub fn new(asset_path: &Path, provider: &str, version: &str) -> Result<Self> {
        let meta = fs::metadata(asset_path)
            .map_err(|error| AnalysisError::Io(format!("{}: {error}", asset_path.display())))?;
        let (modified_secs, modified_nanos) = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|delta| (delta.as_secs() as i64, delta.subsec_nanos()))
            .unwrap_or((0, 0));
        Ok(AssetFingerprint {
            path: asset_path.to_string_lossy().into_owned(),
            size: meta.len(),
            modified_secs,
            modified_nanos,
            provider: provider.to_owned(),
            version: version.to_owned(),
        })
    }

    /// A stable 16-hex-digit key for this fingerprint plus an extra suffix
    /// (request options such as language or sampled frames).
    pub fn key(&self, extra: &str) -> String {
        let mut bytes = Vec::with_capacity(128);
        bytes.extend_from_slice(self.path.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&self.size.to_le_bytes());
        bytes.extend_from_slice(&self.modified_secs.to_le_bytes());
        bytes.extend_from_slice(&self.modified_nanos.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(self.provider.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(self.version.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(extra.as_bytes());
        format!("{:016x}", fnv1a64(&bytes))
    }
}

/// A directory of JSON entries, partitioned into namespaces (`transcripts`,
/// `tags`).
#[derive(Debug, Clone)]
pub struct JsonCache {
    dir: PathBuf,
}

impl JsonCache {
    /// A cache rooted at `dir` (created lazily on the first write).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        JsonCache { dir: dir.into() }
    }

    /// The cache root.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the entry `namespace/key` lives.
    pub fn entry_path(&self, namespace: &str, key: &str) -> PathBuf {
        self.dir.join(namespace).join(format!("{key}.json"))
    }

    /// Reads one entry; `None` when missing or unreadable (the latter is
    /// reported on stderr).
    pub fn read<T: DeserializeOwned>(&self, namespace: &str, key: &str) -> Option<T> {
        let path = self.entry_path(namespace, key);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                eprintln!(
                    "editroom-analysis: cannot read cache {}: {error}",
                    path.display()
                );
                return None;
            }
        };
        match serde_json::from_str(&text) {
            Ok(value) => Some(value),
            Err(error) => {
                eprintln!(
                    "editroom-analysis: ignoring corrupt cache {}: {error}",
                    path.display()
                );
                None
            }
        }
    }

    /// Writes one entry atomically (temporary file in the same folder, then
    /// rename) so an interrupted write never leaves a half entry behind.
    pub fn write<T: Serialize>(&self, namespace: &str, key: &str, value: &T) -> Result<()> {
        let path = self.entry_path(namespace, key);
        let parent = path.parent().ok_or_else(|| {
            AnalysisError::Io(format!("cache path has no parent: {}", path.display()))
        })?;
        fs::create_dir_all(parent)
            .map_err(|error| AnalysisError::Io(format!("{}: {error}", parent.display())))?;
        let text = serde_json::to_string(value)
            .map_err(|error| AnalysisError::Io(format!("serialise cache entry: {error}")))?;
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let temp = parent.join(format!(
            ".{key}.{}.{}.tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&temp, text.as_bytes())
            .map_err(|error| AnalysisError::Io(format!("{}: {error}", temp.display())))?;
        if let Err(error) = fs::rename(&temp, &path) {
            let _ = fs::remove_file(&temp);
            return Err(AnalysisError::Io(format!("{}: {error}", path.display())));
        }
        Ok(())
    }

    /// Removes one entry; missing is fine.
    pub fn invalidate(&self, namespace: &str, key: &str) -> Result<()> {
        let path = self.entry_path(namespace, key);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(AnalysisError::Io(format!("{}: {error}", path.display()))),
        }
    }
}

/// Creates a directory for per-call scratch files (whisper work dir) with
/// mode `0700` on Unix so other local users cannot read the media fragments
/// or outputs written there.
pub(crate) fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// A monotonic unique tag for scratch folders (`<pid>-<nanos>-<n>`).
pub(crate) fn unique_stamp() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_is_stable_and_order_sensitive() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(fnv1a64(b"ab"), fnv1a64(b"ba"));
    }

    #[test]
    fn cache_round_trip_and_corrupt_entry_is_a_miss() {
        let dir =
            std::env::temp_dir().join(format!("editroom-analysis-cache-test-{}", unique_stamp()));
        let cache = JsonCache::new(&dir);
        let value: Vec<u32> = vec![1, 2, 3];
        cache.write("unit", "abc", &value).expect("write");
        let read: Option<Vec<u32>> = cache.read("unit", "abc");
        assert_eq!(read, Some(vec![1, 2, 3]));
        let entry = cache.entry_path("unit", "abc");
        fs::write(&entry, b"{not json").expect("corrupt");
        let read: Option<Vec<u32>> = cache.read("unit", "abc");
        assert!(read.is_none());
        cache.invalidate("unit", "abc").expect("invalidate");
        assert!(!entry.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn private_work_dir_is_0700() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("editroom-analysis-priv-test-{}", unique_stamp()));
        let work = dir.join("work").join("leaf");
        create_private_dir(&work).expect("private dir");
        let mode = fs::metadata(&work).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprint_key_changes_with_provider_and_extra() {
        let dir =
            std::env::temp_dir().join(format!("editroom-analysis-fp-test-{}", unique_stamp()));
        fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("asset.bin");
        fs::write(&file, b"hello").expect("file");
        let a = AssetFingerprint::new(&file, "p", "1").expect("fingerprint");
        let b = AssetFingerprint::new(&file, "p", "2").expect("fingerprint");
        let c = AssetFingerprint::new(&file, "p", "1").expect("fingerprint");
        assert_ne!(a.key(""), b.key(""));
        assert_eq!(a.key("en"), c.key("en"));
        assert_ne!(a.key("en"), a.key("fr"));
        let _ = fs::remove_dir_all(&dir);
    }
}
