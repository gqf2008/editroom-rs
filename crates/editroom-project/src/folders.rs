//! Linked media folders and the Media panel's folder tree, translated from
//! the original `Model/MediaFolders.swift`.
//!
//! A linked folder is a folder on disk brought into the project whole: the
//! Media panel mirrors it — what is in it, and in the folders inside it, is
//! shown there, and where an item sits in Media is where its file sits on
//! disk. Folders inside it are not stored; they are worked out from where
//! its files are (`MediaTree`).

use std::collections::{BTreeMap, HashMap};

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
