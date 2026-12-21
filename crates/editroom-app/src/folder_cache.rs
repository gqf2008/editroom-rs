//! Cached directory-existence probes for linked media folders.
//!
//! The Media panel draws every linked folder (and every subfolder row/tile
//! inside it) on each frame; asking the filesystem `is_dir()` from the
//! render/snapshot path does one `stat` per folder per frame. [`DirCache`]
//! remembers the answer per path until the folder state changes (folder
//! switch, refresh/reload, disk sync, project reset): those call
//! [`DirCache::invalidate`] (or [`DirCache::forget_under`] for one subtree),
//! so the next frame probes the disk once and every following frame is a
//! memory lookup.
//!
//! The probe is injectable so tests can count filesystem calls without a
//! real directory and observe exactly when revalidation happens.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The directory probe: a `Path::is_dir`-like predicate (injected in tests).
type Probe = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// A memoised "is this path a directory?" lookup.
pub struct DirCache {
    probe: Probe,
    entries: Mutex<HashMap<String, bool>>,
    probes: AtomicUsize,
}

impl Default for DirCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DirCache {
    /// The production cache: real `Path::is_dir` probes.
    pub fn new() -> Self {
        Self::from_probe(Box::new(|path| Path::new(path).is_dir()))
    }

    /// A cache over an injected probe (tests count calls and control answers).
    #[cfg(test)]
    pub fn with_probe(probe: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        Self::from_probe(Box::new(probe))
    }

    fn from_probe(probe: Probe) -> Self {
        DirCache {
            probe,
            entries: Mutex::new(HashMap::new()),
            probes: AtomicUsize::new(0),
        }
    }

    /// Whether `path` is a directory. The probe runs only on a miss (the
    /// first lookup after construction or an invalidation).
    pub fn is_dir(&self, path: &str) -> bool {
        if let Ok(entries) = self.entries.lock()
            && let Some(&cached) = entries.get(path)
        {
            return cached;
        }
        let exists = (self.probe)(path);
        self.probes.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut entries) = self.entries.lock() {
            entries.insert(path.to_string(), exists);
        }
        exists
    }

    /// Drops every cached answer: the next lookup re-probes the disk.
    pub fn invalidate(&self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.clear();
        }
    }

    /// Drops one path's answer (tests / targeted invalidation).
    #[cfg(test)]
    pub fn forget(&self, path: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(path);
        }
    }

    /// Drops `prefix` and everything under it (`prefix/…`): a folder switch
    /// or reload needs only that subtree re-probed.
    pub fn forget_under(&self, prefix: &str) {
        let prefix = prefix.trim_end_matches(['/', '\\']);
        if prefix.is_empty() {
            self.invalidate();
            return;
        }
        if let Ok(mut entries) = self.entries.lock() {
            entries.retain(|path, _| {
                if path == prefix {
                    return false;
                }
                !path
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('\\'))
            });
        }
    }

    /// How many filesystem probes this cache has performed (test
    /// observability: proves the steady-state path does no filesystem work).
    #[cfg(test)]
    pub fn probe_count(&self) -> usize {
        self.probes.load(Ordering::Relaxed)
    }

    /// Number of cached entries.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .map(|entries| entries.len())
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn repeated_lookups_probe_once_until_invalidated() {
        let is_dir = Arc::new(AtomicBool::new(true));
        let flag = is_dir.clone();
        let cache = DirCache::with_probe(move |_| flag.load(Ordering::SeqCst));
        assert!(cache.is_dir("/media/A"));
        assert!(cache.is_dir("/media/A"));
        assert!(cache.is_dir("/media/B"));
        assert_eq!(cache.probe_count(), 2, "one probe per unique path");
        assert_eq!(cache.len(), 2);

        // The disk changed but the cache holds the old answer until told.
        is_dir.store(false, Ordering::SeqCst);
        assert!(cache.is_dir("/media/A"));
        assert_eq!(cache.probe_count(), 2);

        cache.invalidate();
        assert!(cache.is_empty());
        assert!(!cache.is_dir("/media/A"));
        assert_eq!(cache.probe_count(), 3, "invalidation re-probes");
    }

    #[test]
    fn forget_under_drops_only_the_subtree() {
        let cache = DirCache::with_probe(|_| true);
        cache.is_dir("/media/A");
        cache.is_dir("/media/A/Sub");
        cache.is_dir("/media/AB");
        assert_eq!(cache.probe_count(), 3);

        cache.forget_under("/media/A");
        assert_eq!(cache.len(), 1, "/media/AB is not under /media/A");
        assert!(cache.is_dir("/media/A"));
        assert!(cache.is_dir("/media/A/Sub"));
        assert!(cache.is_dir("/media/AB"));
        assert_eq!(cache.probe_count(), 5, "only the subtree re-probed");

        cache.forget("/media/AB");
        assert_eq!(cache.len(), 2, "A and A/Sub stay cached");
        assert!(!cache.is_empty());
        cache.forget_under("/");
        assert!(cache.is_empty(), "the root prefix clears everything");
        cache.is_dir("/x");
        cache.forget_under("/");
        assert!(cache.is_empty(), "the root prefix clears everything");
    }
}
