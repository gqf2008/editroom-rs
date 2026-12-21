//! Linked media folders and the Media panel's folder tree, translated from
//! the original `Model/MediaFolders.swift`.
//!
//! A linked folder is a folder on disk brought into the project whole: the
//! Media panel mirrors it — what is in it, and in the folders inside it, is
//! shown there, and where an item sits in Media is where its file sits on
//! disk. Folders inside it are not stored; they are worked out from where
//! its files are (`MediaTree`).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::Project;
use crate::model::MediaAsset;

/// A folder on disk brought into the project whole (original `MediaFolder`).
///
/// JSON keys match the original's synthesized `Codable`: `id`, `path`,
/// `relativePath` (omitted when absent), `bookmark` (base64 bookmark data,
/// kept verbatim, omitted when absent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    #[serde(with = "crate::serde_uuid")]
    pub id: Uuid,
    /// Where the folder sits on disk.
    pub path: String,
    /// `path` as seen from the project file's folder, written on save (as
    /// for media); lets a project folder moved as a whole find it again.
    #[serde(
        rename = "relativePath",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub relative_path: Option<String>,
    /// Finds the folder again after it is renamed or moved on its drive
    /// (base64 bookmark data, kept verbatim).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark: Option<String>,
    /// Fields this crate does not model yet, kept verbatim for the original.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Folder {
    /// A fresh linked folder with a new id (`MediaFolder(path:)`).
    pub fn new(path: impl Into<String>) -> Folder {
        Folder {
            id: Uuid::new_v4(),
            path: path.into(),
            relative_path: None,
            bookmark: None,
            other: BTreeMap::new(),
        }
    }

    /// The folder's name: the last path component (`MediaFolder.name`).
    pub fn name(&self) -> String {
        folder_name(&self.path)
    }

    /// Whether `path` is `folder` or inside it (`MediaFolder.contains`).
    pub fn contains(folder: &str, path: &str) -> bool {
        if path == folder {
            return true;
        }
        let prefix = if folder.ends_with('/') {
            folder.to_string()
        } else {
            format!("{folder}/")
        };
        path.starts_with(&prefix)
    }

    /// Whether `path` is a directory on disk (`MediaFolder.isFolder`).
    pub fn is_folder(path: &str) -> bool {
        Path::new(path).is_dir()
    }

    /// Whether the directory `path` is a package: an app bundle or photo
    /// library the system treats as one file (original `URLResourceKey
    /// .isPackageKey`, used by `mediaFiles` to skip package descendants and
    /// by `importFiles` not to link one as a folder).
    ///
    /// Without a platform call this is an approximation: a directory whose
    /// extension is one of the system's package kinds (`.app`, `.bundle`,
    /// `.framework`, `.photoslibrary`, …) or that carries a bundle's
    /// `Contents/Info.plist`.
    pub fn is_package(path: &str) -> bool {
        let path = Path::new(path);
        if !path.is_dir() {
            return false;
        }
        if let Some(ext) = path.extension()
            && PACKAGE_EXTENSIONS.contains(&ext.to_string_lossy().to_ascii_lowercase().as_str())
        {
            return true;
        }
        path.join("Contents/Info.plist").is_file()
    }

    /// The media files in a folder and the folders inside it (not hidden
    /// files, not inside packages such as app bundles or photo libraries), in
    /// name order (`MediaFolder.mediaFiles(in:)`, `MediaFolders.swift:29`).
    ///
    /// Files keep `path`'s own spelling: the folder as given and the relative
    /// parts under it, so files and folder always line up.
    ///
    /// Unreadable folders and entries are skipped and logged to stderr; use
    /// [`Folder::media_files_reporting`] to get them back as a list.
    pub fn media_files(path: &str) -> Vec<String> {
        let (files, unreadable) = Self::media_files_reporting(path);
        for warning in &unreadable {
            eprintln!("editroom-project: {warning}");
        }
        files
    }

    /// Like [`Folder::media_files`], and also returns what could not be
    /// read: each unreadable folder or entry as a message naming the path
    /// and the error (what [`Folder::media_files`] only logs to stderr).
    /// The files are the same and in the same order.
    pub fn media_files_reporting(path: &str) -> (Vec<String>, Vec<String>) {
        let root = path.trim_end_matches('/');
        let root = if root.is_empty() { path } else { root };
        let mut files = Vec::new();
        let mut unreadable = Vec::new();
        collect_media_files(root, &mut files, &mut unreadable);
        files.sort_by(|a, b| by_path(a, b));
        (files, unreadable)
    }
}

/// Extensions macOS treats as packages (app bundles, plug-ins, photo and
/// video libraries, document packages, project bundles); compared
/// lowercased. See [`Folder::is_package`].
pub const PACKAGE_EXTENSIONS: &[&str] = &[
    "app",
    "appex",
    "action",
    "band",
    "bundle",
    "dsym",
    "fcpbundle",
    "framework",
    "imovielibrary",
    "kext",
    "keynote",
    "logicx",
    "mdimporter",
    "musiclibrary",
    "numbers",
    "osax",
    "pages",
    "photolibrary",
    "photoslibrary",
    "playground",
    "plugin",
    "prefpane",
    "qlgenerator",
    "rtfd",
    "saver",
    "scptd",
    "systemextension",
    "tvlibrary",
    "workflow",
    "xcarchive",
    "xcodeproj",
    "xcworkspace",
];

/// The macOS Finder "hidden" flag (`UF_HIDDEN`, `stat.st_flags`).
#[cfg(target_os = "macos")]
const UF_HIDDEN: u32 = 0x8000;

/// Whether a directory entry is hidden: a dot-name on every platform, and on
/// macOS also the Finder hidden flag (`NSURLIsHiddenKey` /
/// `.skipsHiddenFiles`).
fn entry_hidden(metadata: &std::fs::Metadata, name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        if metadata.st_flags() & UF_HIDDEN != 0 {
            return true;
        }
    }
    let _ = metadata;
    false
}

/// Walks `dir` (under `root`, spelled as given) collecting regular media
/// files. Hidden entries and package directories are skipped; directories
/// are walked recursively, symlinks are not followed (`DirEntry::metadata`
/// reports the link itself), unreadable folders and entries are pushed to
/// `unreadable` (the caller logs them or returns them) and skipped.
fn collect_media_files(dir: &str, out: &mut Vec<String>, unreadable: &mut Vec<String>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            unreadable.push(format!("cannot read folder {dir}: {error}"));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                unreadable.push(format!("cannot read a folder entry in {dir}: {error}"));
                continue;
            }
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                unreadable.push(format!("cannot inspect {dir}/{name}: {error}"));
                continue;
            }
        };
        if entry_hidden(&metadata, &name) {
            continue;
        }
        let child = if dir.ends_with('/') {
            format!("{dir}{name}")
        } else {
            format!("{dir}/{name}")
        };
        if metadata.is_dir() {
            if !Folder::is_package(&child) {
                collect_media_files(&child, out, unreadable);
            }
        } else if metadata.is_file() && is_media_path(Path::new(&child)) {
            out.push(child);
        }
    }
}

/// What Editroom imports: anything AVFoundation reads, and formats ffmpeg
/// converts (original `MediaFolder.types`, `MediaFolders.swift:57–63`).
pub const MEDIA_EXTENSIONS: &[&str] = &[
    "mov", "mp4", "m4v", "mkv", "webm", "avi", "flv", "wmv", "mts", "m2ts", "ts", "mxf", "ogv",
    "3gp", "mpg", "mpeg", "vob", "f4v", "m4a", "mp3", "aac", "wav", "aiff", "aif", "flac", "ogg",
    "opus", "caf",
    // Still images (the same list as `IMAGE_EXTENSIONS`, spelled out: const
    // arrays cannot be concatenated in stable Rust).
    "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "heif", "avif",
];

/// File extensions the original treats as still images (any `UTType`
/// conforming to `.image`, `MediaFolders.swift:57`): they become image items
/// with no length, not one-frame videos.
pub const IMAGE_EXTENSIONS: &[&str] = &[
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

/// The path rebuilt from its lexical components, as Swift's
/// `URL.standardizedFileURL.path` would.
pub fn standardized_path(path: &str) -> String {
    crate::project::standardized(path)
}

/// `path` as seen from the folder `project_dir` (original
/// `stampRelativePaths`): shared leading components drop out, `..` climbs
/// out of the rest of `project_dir`.
pub fn relative_path_from(project_dir: &str, path: &str) -> String {
    crate::project::relative_path(project_dir, path)
}

/// Case-insensitive, then case-sensitive, ordering of whole paths (a stable
/// stand-in for `localizedStandardCompare` without a locale dependency).
fn by_path(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// The last path component of a folder path (`URL.lastPathComponent`),
/// ignoring trailing slashes; the whole string when there is none.
pub fn folder_name(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return path.to_string();
    }
    trimmed
        .rsplit('/')
        .next()
        .map(str::to_owned)
        .unwrap_or_else(|| path.to_string())
}

/// The Media panel's folders, worked out from the project: the linked
/// folders at the top, and inside each the folders its files are in. A
/// folder is named by its path (original `MediaTree`).
#[derive(Debug, Clone, Default)]
pub struct MediaTree {
    /// The linked folders, in name order.
    roots: Vec<Folder>,
    /// For each library item in a linked folder, the folder its file is in,
    /// keyed by the item's path (the same file is never listed twice).
    place: HashMap<String, String>,
}

/// Case-insensitive, then case-sensitive, name ordering (a stable stand-in
/// for `localizedStandardCompare` without a locale dependency).
fn by_name(a: &str, b: &str) -> std::cmp::Ordering {
    folder_name(a)
        .to_lowercase()
        .cmp(&folder_name(b).to_lowercase())
        .then_with(|| a.cmp(b))
}

impl MediaTree {
    /// Works out the tree from the project's linked folders and assets
    /// (`MediaTree.init(_:)`).
    pub fn new(project: &Project) -> MediaTree {
        let mut tree = MediaTree::from_folders(project.folders.as_deref().unwrap_or(&[]));
        tree.place_assets(project.assets.iter().map(|asset| asset.path.as_str()));
        tree
    }

    /// A tree over the given linked folders, in name order, with no items
    /// placed yet ([`MediaTree::place_assets`] places them).
    pub fn from_folders(folders: &[Folder]) -> MediaTree {
        let mut roots = folders.to_vec();
        roots.sort_by(|a, b| by_name(&a.path, &b.path));
        MediaTree {
            roots,
            place: HashMap::new(),
        }
    }

    /// Places each of `paths` inside the innermost linked folder holding it,
    /// when there is one.
    pub fn place_assets<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>) {
        for path in paths {
            let inside = self
                .roots
                .iter()
                .filter(|root| Folder::contains(&root.path, path))
                .max_by_key(|root| root.path.len())
                .is_some();
            if inside {
                self.place.insert(path.to_string(), parent_folder(path));
            }
        }
    }

    /// The linked folders at the top.
    pub fn roots(&self) -> &[Folder] {
        &self.roots
    }

    /// The folder an item's file is shown in; `None` for the top of the
    /// panel.
    pub fn folder_of_path(&self, path: &str) -> Option<&str> {
        self.place.get(path).map(String::as_str)
    }

    /// The linked folder `folder` sits in (the innermost when nested).
    pub fn root_of(&self, folder: &str) -> Option<&Folder> {
        self.roots
            .iter()
            .filter(|root| Folder::contains(&root.path, folder))
            .max_by_key(|root| root.path.len())
    }

    /// Whether a folder can be shown: a linked folder, or a folder with
    /// something in it.
    pub fn exists(&self, folder: &str) -> bool {
        self.roots.iter().any(|root| root.path == folder)
            || self.place.values().any(|at| Folder::contains(folder, at))
    }

    /// The folders shown inside `folder` (`None`: the top), in name order.
    pub fn folders_in(&self, folder: Option<&str>) -> Vec<String> {
        let Some(folder) = folder else {
            return self.roots.iter().map(|root| root.path.clone()).collect();
        };
        let prefix = format!("{}/", folder.trim_end_matches('/'));
        let mut names = std::collections::BTreeSet::new();
        for path in self.place.values() {
            if let Some(rest) = path.strip_prefix(&prefix)
                && let Some(first) = rest.split('/').next()
                && !first.is_empty()
            {
                names.insert(first.to_string());
            }
        }
        let mut list: Vec<String> = names
            .into_iter()
            .map(|name| format!("{prefix}{name}"))
            .collect();
        list.sort_by(|a, b| by_name(a, b));
        list
    }

    /// The items shown directly in `folder` (`None`: the top), in the
    /// library's order.
    pub fn assets_in<'a>(
        &self,
        folder: Option<&str>,
        all: &'a [MediaAsset],
    ) -> Vec<&'a MediaAsset> {
        let want = folder.map(|f| f.trim_end_matches('/'));
        all.iter()
            .filter(|asset| {
                self.folder_of_path(&asset.path)
                    .map(|p| Some(p.trim_end_matches('/')) == want)
                    .unwrap_or(want.is_none())
            })
            .collect()
    }

    /// The items in a folder and every folder inside it.
    pub fn assets_under<'a>(&self, folder: &str, all: &'a [MediaAsset]) -> Vec<&'a MediaAsset> {
        all.iter()
            .filter(|asset| {
                self.folder_of_path(&asset.path)
                    .is_some_and(|at| Folder::contains(folder, at))
            })
            .collect()
    }

    /// How many items are in `folder` and every folder inside it.
    pub fn count_under(&self, folder: &str) -> usize {
        self.place
            .values()
            .filter(|at| Folder::contains(folder, at))
            .count()
    }

    /// The folder's path in the panel: its linked folder's name and the
    /// folders inside, "B-roll / Drone".
    pub fn label(&self, folder: &str) -> String {
        let Some(root) = self.root_of(folder) else {
            return folder_name(folder);
        };
        let mut parts = vec![root.name()];
        if let Some(rest) = folder.strip_prefix(&root.path) {
            parts.extend(
                rest.split('/')
                    .filter(|part| !part.is_empty())
                    .map(str::to_owned),
            );
        }
        parts.join(" / ")
    }

    /// The folders from the top down to `folder`, for the path above the
    /// items.
    pub fn trail(&self, folder: &str) -> Vec<String> {
        let Some(root) = self.root_of(folder) else {
            return vec![folder.to_string()];
        };
        let mut out = vec![root.path.clone()];
        let mut path = root.path.clone();
        if let Some(rest) = folder.strip_prefix(&root.path) {
            for part in rest.split('/').filter(|part| !part.is_empty()) {
                path = format!("{path}/{part}");
                out.push(path.clone());
            }
        }
        out
    }

    /// The folder's own name: the last path component.
    pub fn name(&self, folder: &str) -> String {
        folder_name(folder)
    }
}

/// The folder a file sits in (`deletingLastPathComponent`): everything
/// before the last `/`, without trailing slashes (the root keeps its `/`).
fn parent_folder(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => "/".to_string(),
        Some(index) => trimmed[..index].to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-project-tests").join(format!(
            "folders-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn media_files_walk_subfolders_and_skip_hidden_and_packages() {
        let dir = scratch("scan");
        let root = dir.join("Media");
        std::fs::create_dir_all(root.join("Sub/Deep")).expect("dirs");
        std::fs::create_dir_all(root.join("Hidden.app/Contents")).expect("app");
        std::fs::create_dir_all(root.join(".dotdir")).expect("dotdir");
        std::fs::create_dir_all(root.join("Bundle").join("Contents")).expect("bundle");
        for (rel, body) in [
            ("clip.mov", "x"),
            ("Sub/voice.WAV", "x"),
            ("Sub/Deep/poster.PNG", "x"),
            ("notes.txt", "x"),
            ("Sub/readme.md", "x"),
            (".hidden.mov", "x"),
            ("Sub/.secret.wav", "x"),
            ("Hidden.app/Contents/inside.mov", "x"),
            (".dotdir/inside.mov", "x"),
            ("Bundle/Contents/Info.plist", "<plist/>"),
            ("Bundle/Contents/inside.mov", "x"),
        ] {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("parents");
            std::fs::write(&path, body).expect("write");
        }
        let root_text = root.to_string_lossy().into_owned();
        let files = Folder::media_files(&root_text);
        let names: Vec<&str> = files
            .iter()
            .map(|file| file.strip_prefix(&format!("{root_text}/")).unwrap_or(file))
            .collect();
        assert_eq!(
            names,
            ["clip.mov", "Sub/Deep/poster.PNG", "Sub/voice.WAV"],
            "media files in subfolders, no hidden files, punctuation-only or package contents"
        );
        assert!(Folder::media_files(&dir.join("Missing").to_string_lossy()).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn media_files_reporting_returns_unreadable_subfolders() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("unreadable");
        let root = dir.join("Media");
        let locked = root.join("Locked");
        std::fs::create_dir_all(&locked).expect("dirs");
        std::fs::write(root.join("clip.mov"), "x").expect("write");
        std::fs::write(locked.join("inside.mov"), "x").expect("write inside");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000))
            .expect("lock subfolder");
        if std::fs::read_dir(&locked).is_ok() {
            // Running as a user that can still read the folder (root): skip.
            let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!("SKIPPED: permissions did not lock the folder (running as root?)");
            return;
        }
        let root_text = root.to_string_lossy().into_owned();
        let (files, unreadable) = Folder::media_files_reporting(&root_text);
        // The logging wrapper scans the same tree (still locked here).
        let plain = Folder::media_files(&root_text);
        let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755));
        assert_eq!(
            files,
            vec![root.join("clip.mov").to_string_lossy().into_owned()],
            "readable files still come back"
        );
        assert_eq!(
            plain, files,
            "media_files is the same scan, minus the warnings"
        );
        assert_eq!(unreadable.len(), 1, "{unreadable:?}");
        assert!(
            unreadable[0].contains("cannot read folder"),
            "{unreadable:?}"
        );
        assert!(
            unreadable[0].contains(&locked.to_string_lossy().into_owned()),
            "{unreadable:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn packages_are_detected_by_extension_or_bundle_layout() {
        let dir = scratch("package");
        let app = dir.join("Player.app");
        let bundle = dir.join("Library");
        let plain = dir.join("Clips");
        std::fs::create_dir_all(&app).expect("app");
        std::fs::create_dir_all(bundle.join("Contents")).expect("bundle");
        std::fs::write(bundle.join("Contents/Info.plist"), "<plist/>").expect("plist");
        std::fs::create_dir_all(&plain).expect("plain");
        std::fs::write(dir.join("not-a-dir.mp4"), "x").expect("file");
        assert!(Folder::is_package(&app.to_string_lossy()));
        assert!(Folder::is_package(&bundle.to_string_lossy()));
        assert!(!Folder::is_package(&plain.to_string_lossy()));
        assert!(!Folder::is_package(
            &dir.join("not-a-dir.mp4").to_string_lossy()
        ));
        assert!(Folder::is_folder(&app.to_string_lossy()));
        assert!(!Folder::is_folder(
            &dir.join("not-a-dir.mp4").to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_folder_unhides_nests_and_prunes() {
        let mut project = Project::new(1920, 1080, 30.0);
        project.hidden_media = Some(vec![
            "/media/B-roll/kept-out.mov".into(),
            "/media/B-roll".into(),
            "/elsewhere/other.mov".into(),
        ]);
        // Linking B-roll brings back everything left out of it (inside or
        // holding it), but not another folder's hidden entry.
        let (folder, nested) = project.link_folder("/media/B-roll", Some("booky".into()));
        let folder = folder.expect("linked");
        assert!(!nested);
        assert_eq!(folder.path, "/media/B-roll");
        assert_eq!(folder.bookmark.as_deref(), Some("booky"));
        assert_eq!(
            project.hidden_media,
            Some(vec!["/elsewhere/other.mov".to_string()])
        );

        // A folder inside a linked one is not linked again.
        let (again, nested) = project.link_folder("/media/B-roll/Drone", None);
        assert!(again.is_none());
        assert!(nested);
        assert_eq!(project.folders.as_ref().map(Vec::len), Some(1));

        // Linking a parent merges linked folders inside it; one elsewhere
        // stays on its own.
        project
            .folders
            .as_mut()
            .unwrap()
            .push(Folder::new("/media/B-roll/Drone"));
        project
            .folders
            .as_mut()
            .unwrap()
            .push(Folder::new("/media/Other"));
        project
            .folders
            .as_mut()
            .unwrap()
            .push(Folder::new("/elsewhere/Other"));
        let (parent, nested) = project.link_folder("/media", None);
        assert!(parent.is_some());
        assert!(!nested);
        let paths: Vec<String> = project
            .folders
            .as_ref()
            .unwrap()
            .iter()
            .map(|f| f.path.clone())
            .collect();
        assert_eq!(paths, ["/elsewhere/Other", "/media"]);

        // Pruning lets go of folders with no media in them and of hidden
        // entries outside every remaining folder.
        project.prune_folders();
        assert!(project.folders.is_none());
        assert!(project.hidden_media.is_none());
    }

    #[test]
    fn standardized_and_relative_paths_match_saves_rule() {
        assert_eq!(standardized_path("/a/./b/../c/"), "/a/c");
        assert_eq!(
            relative_path_from("/Users/me/Films/Project", "/Users/me/Media/a.mov"),
            "../../Media/a.mov"
        );
        assert_eq!(relative_path_from("/a/b", "/a/b/c"), "c");
    }

    #[test]
    fn unhide_path_drops_holding_entries_only() {
        let mut project = Project::new(1920, 1080, 30.0);
        project.hidden_media = Some(vec![
            "/media/B-roll".into(),
            "/media/B-roll/a.mov".into(),
            "/media/Other/b.mov".into(),
        ]);
        project.unhide_path("/media/B-roll/a.mov");
        assert_eq!(
            project.hidden_media,
            Some(vec!["/media/Other/b.mov".to_string()]),
            "the holding folder and the file itself come back; unrelated entries stay"
        );
        project.unhide_path("/nope.mov");
        assert_eq!(
            project.hidden_media,
            Some(vec!["/media/Other/b.mov".to_string()])
        );
    }

    #[test]
    fn contains_matches_the_folder_and_its_descendants() {
        assert!(Folder::contains("/a/b", "/a/b"));
        assert!(Folder::contains("/a/b", "/a/b/c.mov"));
        assert!(Folder::contains("/a/b/", "/a/b/c/d.mov"));
        assert!(!Folder::contains("/a/b", "/a/bc/d.mov"));
        assert!(!Folder::contains("/a/b", "/a"));
    }

    #[test]
    fn names_are_last_components() {
        assert_eq!(folder_name("/Users/x/Drone"), "Drone");
        assert_eq!(folder_name("/Users/x/Drone/"), "Drone");
        assert_eq!(folder_name("Drone"), "Drone");
    }

    #[test]
    fn tree_mirrors_linked_folders_and_their_subfolders() {
        let mut project = Project::new(1920, 1080, 30.0);
        project.folders = Some(vec![
            Folder::new("/media/B-roll"),
            Folder::new("/media/Other"),
        ]);
        let asset = |path: &str| MediaAsset {
            id: Uuid::new_v4(),
            path: path.to_string(),
            relative_path: None,
            playable_path: None,
            name: "a".into(),
            kind: crate::MediaKind::Video,
            duration: 1.0,
            width: 320,
            height: 180,
            fps: 30.0,
            has_audio: false,
            bookmark: None,
            other: BTreeMap::new(),
        };
        project.assets = vec![
            asset("/media/B-roll/top.mov"),
            asset("/media/B-roll/Drone/sky.mov"),
            asset("/media/B-roll/Drone/ISO/low.mov"),
            asset("/media/Other/o.mov"),
            asset("/elsewhere/loose.mov"),
        ];
        let tree = MediaTree::new(&project);
        let roots: Vec<_> = tree.roots().iter().map(|r| r.path.as_str()).collect();
        assert_eq!(roots, ["/media/B-roll", "/media/Other"]);
        // Top of the panel: no loose assets (the loose file is not in a
        // linked folder, so it only shows at the top).
        assert_eq!(tree.folders_in(None).len(), 2);
        assert_eq!(
            tree.folders_in(Some("/media/B-roll")),
            ["/media/B-roll/Drone"]
        );
        assert_eq!(
            tree.folders_in(Some("/media/B-roll/Drone")),
            ["/media/B-roll/Drone/ISO"]
        );
        assert_eq!(tree.count_under("/media/B-roll"), 3);
        assert_eq!(tree.count_under("/media/B-roll/Drone"), 2);
        assert_eq!(
            tree.label("/media/B-roll/Drone/ISO"),
            "B-roll / Drone / ISO"
        );
        assert_eq!(
            tree.trail("/media/B-roll/Drone/ISO"),
            [
                "/media/B-roll",
                "/media/B-roll/Drone",
                "/media/B-roll/Drone/ISO"
            ]
        );
        assert!(tree.exists("/media/B-roll/Drone"));
        assert!(!tree.exists("/media/B-roll/Nope"));
        assert!(tree.exists("/media/Other"));
        // Direct assets of a folder only; the top shows the loose file.
        let top = tree.assets_in(None, &project.assets);
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].path, "/elsewhere/loose.mov");
        let broll = tree.assets_in(Some("/media/B-roll"), &project.assets);
        assert_eq!(broll.len(), 1);
        assert_eq!(broll[0].path, "/media/B-roll/top.mov");
        assert_eq!(tree.assets_under("/media/B-roll", &project.assets).len(), 3);
        assert_eq!(
            tree.folder_of_path("/media/B-roll/Drone/sky.mov"),
            Some("/media/B-roll/Drone")
        );
        assert_eq!(tree.folder_of_path("/elsewhere/loose.mov"), None);
        assert_eq!(
            project
                .linked_folder("/media/B-roll/Drone/sky.mov")
                .map(|f| f.path.as_str()),
            Some("/media/B-roll")
        );
        assert!(!project.is_hidden("/media/B-roll/top.mov"));
    }
}
