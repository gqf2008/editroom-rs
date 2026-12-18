//! `@` mentions, clip/marker/folder labels and the request's typed times
//! (`Magic/MagicMentions.swift`).
//!
//! What someone is pointing at in the Magic box:
//!
//! - `@playhead`, `@selected`, `@in-out`;
//! - `@` + a library item's name (`@clip-a`, `@clip-a.mp4`, `@media:clip-a`);
//! - `@clip:` + one clip on the timeline (a title's words, a solid, one use
//!   of a file);
//! - `@marker:` + a marker's name, or just `@` + its name;
//! - `@folder:` + a folder in Media (from the project's `folders` list),
//!   with `:only` for the files directly in it.
//!
//! Times: `0:05`, `00:05`, `1:02:30`, `00:00:05:12` (frames at the
//! project's rate) and `5s` / `5 seconds` / `5秒` (a duration, or a place
//! only inside a span like "from 5s to 8s"). Matching is hand-written — no
//! regex crate is added.

use editroom_project::{AssetId, Clip, ClipId, MediaKind, Project};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What the interface holds that the document doesn't, read when the
/// request is planned (`MagicPointers` in the original).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MagicPointers {
    /// The playhead, in seconds.
    pub playhead: f64,
    /// Selected clips, in timeline order.
    #[serde(default)]
    pub selected: Vec<ClipId>,
    /// The in/out range, when both ends are set.
    #[serde(default)]
    pub range: Option<(f64, f64)>,
}

impl MagicPointers {
    /// Reads the pointers from a project and the interface state.
    pub fn from_project(project: &Project, playhead: f64, selected: Vec<ClipId>) -> MagicPointers {
        let range = match (project.in_point, project.out_point) {
            (Some(start), Some(end)) if end > start => Some((start, end)),
            _ => None,
        };
        // Selected clips in timeline order, as the original sorts them.
        let mut selected: Vec<ClipId> = selected
            .into_iter()
            .filter(|id| project.clips.iter().any(|clip| clip.id == *id))
            .collect();
        selected.sort_by(|a, b| {
            let clip_a = project.clips.iter().find(|clip| clip.id == *a);
            let clip_b = project.clips.iter().find(|clip| clip.id == *b);
            match (clip_a, clip_b) {
                (Some(x), Some(y)) => (x.start, track_order(project, x.track_id))
                    .partial_cmp(&(y.start, track_order(project, y.track_id)))
                    .unwrap_or(std::cmp::Ordering::Equal),
                _ => std::cmp::Ordering::Equal,
            }
        });
        MagicPointers {
            playhead: if playhead.is_finite() { playhead } else { 0.0 },
            selected,
            range,
        }
    }
}

/// Where a track sits for sorting: video tracks top to bottom, then audio
/// (original `Project.trackOrder`).
fn track_order(project: &Project, track: editroom_project::TrackId) -> usize {
    if let Some(index) = project.video_tracks.iter().position(|t| t.id == track) {
        return project.video_tracks.len() - index;
    }
    project.video_tracks.len()
        + 1
        + project
            .audio_tracks
            .iter()
            .position(|t| t.id == track)
            .unwrap_or(0)
}

/// A clip on the timeline as `@clip:` names it (original
/// `MagicMention.ClipLabel`).
#[derive(Clone, Debug, PartialEq)]
pub struct ClipLabel {
    pub id: ClipId,
    pub name: String,
    pub kind: editroom_project::ClipKind,
    /// "V1", "A2", …
    pub track: String,
    pub start: f64,
}

/// A marker as `@marker:` names it.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerLabel {
    pub id: uuid::Uuid,
    pub name: String,
    pub time: f64,
    pub tint: String,
}

/// A folder in Media as `@folder:` names it.
#[derive(Clone, Debug, PartialEq)]
pub struct FolderLabel {
    pub path: String,
    pub name: String,
    pub label: String,
    /// Every file in it and in the folders inside it.
    pub files: Vec<AssetId>,
    /// Just the files directly in it.
    pub direct: Vec<AssetId>,
}

impl FolderLabel {
    /// Whether folders inside it hold some of its files (`:only` offered).
    pub fn has_subfolders(&self) -> bool {
        !self.direct.is_empty() && self.direct.len() < self.files.len()
    }

    /// The files a request means by this folder.
    pub fn files_for(&self, request: &str, only: bool) -> Vec<AssetId> {
        if (only || only_direct(request)) && !self.direct.is_empty() {
            self.direct.clone()
        } else {
            self.files.clone()
        }
    }
}

/// "only the clips in this folder, not the sub-folders" (original
/// `MagicMention.onlyDirect`).
pub fn only_direct(request: &str) -> bool {
    let t = request
        .to_lowercase()
        .replace('-', " ")
        .replace("sub folder", "subfolder");
    let phrases = [
        "directly in",
        "top level",
        "only this folder",
        "only the folder",
        "only in this folder",
        "only in the folder",
        "just this folder",
        "just the folder",
        "just in this folder",
        "not the subfolder",
        "no subfolder",
        "without subfolder",
        "without the subfolder",
        "exclude subfolder",
        "excluding subfolder",
        "excluding the subfolder",
        "skip the subfolder",
        "skip subfolder",
        "ignore the subfolder",
        "ignore subfolder",
        "not subfolder",
        "not in subfolder",
        "not in the subfolder",
        "not the nested",
        "no nested",
        "not nested",
        "直接在这",
        "不要子文件夹",
        "不含子文件夹",
        "只这一层",
        "只当前文件夹",
    ];
    phrases.iter().any(|phrase| t.contains(phrase))
}

/// What a mention points at (`MagicMention` in the original).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MagicMention {
    Playhead,
    Selected,
    Range,
    Media(AssetId),
    Clip(ClipId),
    Marker(uuid::Uuid),
    Folder(String, bool),
}

/// A mention found in the text: byte range in the request and what it means.
#[derive(Clone, Debug, PartialEq)]
pub struct MentionHit {
    pub start: usize,
    pub end: usize,
    pub mention: MagicMention,
}

/// A time as a clock the parser reads back to the same place
/// (`MagicMention.clock`).
pub fn clock(t: f64) -> String {
    let t = (t.max(0.0) * 100.0).round() / 100.0;
    let whole = t.trunc() as i64;
    let hours = whole / 3600;
    let minutes = (whole % 3600) / 60;
    let seconds = t - (hours * 3600 + minutes * 60) as f64;
    let mut sec = format!("{seconds:05.2}");
    while sec.ends_with('0') {
        sec.pop();
    }
    if sec.ends_with('.') {
        sec.pop();
    }
    if hours > 0 {
        format!("{hours}:{minutes:02}:{sec}")
    } else {
        format!("{minutes}:{sec}")
    }
}

/// A clip's display name from the project: the asset's name, a title's
/// words cut short, or the kind ("Solid").
pub fn clip_name(project: &Project, clip: &Clip) -> String {
    match clip.kind {
        editroom_project::ClipKind::Text => {
            let text = clip
                .other
                .get("text")
                .and_then(|t| t.get("string"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                "Text".to_string()
            } else {
                text.to_string()
            }
        }
        editroom_project::ClipKind::Solid => "Solid".to_string(),
        editroom_project::ClipKind::Image => clip
            .asset_id
            .and_then(|id| project.asset(id))
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| "Image".to_string()),
        editroom_project::ClipKind::Audio => clip
            .asset_id
            .and_then(|id| project.asset(id))
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| "Audio".to_string()),
        editroom_project::ClipKind::Video => clip
            .asset_id
            .and_then(|id| project.asset(id))
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| "Video".to_string()),
    }
}

/// Labels for every clip on the timeline (`MagicMention.clipLabels`): a
/// video's own sound is not listed apart from it, and repeated names get
/// `·2`, `·3`… in time order.
pub fn clip_labels(project: &Project) -> Vec<ClipLabel> {
    let linked_video_links: std::collections::HashSet<uuid::Uuid> = project
        .clips
        .iter()
        .filter(|clip| clip.kind != editroom_project::ClipKind::Audio)
        .filter_map(|clip| clip.link_id)
        .collect();
    let mut clips: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|clip| {
            !(clip.kind == editroom_project::ClipKind::Audio
                && clip
                    .link_id
                    .is_some_and(|link| linked_video_links.contains(&link)))
        })
        .collect();
    clips.sort_by(|a, b| {
        (a.start, track_order(project, a.track_id))
            .partial_cmp(&(b.start, track_order(project, b.track_id)))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    clips
        .into_iter()
        .map(|clip| {
            let mut base = clip_name(project, clip).trim().to_string();
            if clip.kind == editroom_project::ClipKind::Text && base.chars().count() > 24 {
                base = base.chars().take(22).collect::<String>().trim().to_string() + "…";
            }
            let count = seen.entry(base.to_lowercase()).or_insert(0);
            *count += 1;
            let name = if *count == 1 {
                base
            } else {
                format!("{base}·{count}")
            };
            ClipLabel {
                id: clip.id,
                name,
                kind: clip.kind,
                track: track_label(project, clip.track_id),
                start: clip.start,
            }
        })
        .collect()
}

fn track_label(project: &Project, track: editroom_project::TrackId) -> String {
    if let Some(index) = project.video_tracks.iter().position(|t| t.id == track) {
        return format!("V{}", index + 1);
    }
    let index = project
        .audio_tracks
        .iter()
        .position(|t| t.id == track)
        .unwrap_or(0);
    format!("A{}", index + 1)
}

/// Labels for the project's markers (`MagicMention.markerLabels`).
pub fn marker_labels(project: &Project) -> Vec<MarkerLabel> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    project
        .markers()
        .iter()
        .map(|marker| {
            let own = marker.name.trim();
            let base = if own.is_empty() {
                format!("{} marker", marker_tint(marker.tint))
            } else {
                own.to_string()
            };
            let count = seen.entry(base.to_lowercase()).or_insert(0);
            *count += 1;
            let name = if *count == 1 {
                base
            } else {
                format!("{base}·{count}")
            };
            MarkerLabel {
                id: marker.id,
                name,
                time: marker.time,
                tint: marker_tint(marker.tint),
            }
        })
        .collect()
}

fn marker_tint(tint: editroom_project::MarkerTint) -> String {
    let text = format!("{tint:?}");
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Yellow".to_string(),
    }
}

/// Labels for the linked folders in the project (`MagicMention.folderLabels`).
/// Linked folders live verbatim in `project.other["folders"]` (the original
/// `MediaFolder` array: `{id, path, relativePath, bookmark}`).
pub fn folder_labels(project: &Project) -> Vec<FolderLabel> {
    let Some(Value::Array(folders)) = project.other.get("folders") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for folder in folders {
        let Some(path) = folder.get("path").and_then(Value::as_str) else {
            continue;
        };
        let name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        let prefix = format!("{}/", path.trim_end_matches('/'));
        let mut files = Vec::new();
        let mut direct = Vec::new();
        for asset in &project.assets {
            if asset.path == path || asset.path.starts_with(&prefix) {
                files.push(asset.id);
                let parent = std::path::Path::new(&asset.path)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if parent == path.trim_end_matches('/') {
                    direct.push(asset.id);
                }
            }
        }
        if files.is_empty() {
            continue;
        }
        out.push(FolderLabel {
            path: path.to_string(),
            name: name.clone(),
            label: name,
            files,
            direct,
        });
    }
    // Two folders with the same name: fall back to their path as the label,
    // as the original does.
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for folder in &out {
        *counts.entry(folder.name.to_lowercase()).or_insert(0) += 1;
    }
    for folder in &mut out {
        if counts
            .get(&folder.name.to_lowercase())
            .copied()
            .unwrap_or(0)
            > 1
        {
            folder.label = folder.path.clone();
        }
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `hay` starts with `needle` ignoring case, returning how many
/// bytes of `hay` the match spans.
fn starts_with_ci(hay: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let mut h = hay.chars();
    let mut consumed = 0usize;
    for n in needle.chars() {
        let hc = h.next()?;
        if hc.to_lowercase().eq(n.to_lowercase()) {
            consumed += hc.len_utf8();
        } else {
            return None;
        }
    }
    Some(consumed)
}

fn char_before(text: &str, index: usize) -> Option<char> {
    text[..index].chars().next_back()
}

fn char_at(text: &str, index: usize) -> Option<char> {
    text[index..].chars().next()
}

/// Whether the lowercased text contains any of the words (keyword rules).
pub fn contains_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

/// Every mention in the text, in order, with where it is (byte range in
/// the UTF-8 string). A file's name counts with or without its extension;
/// the longest name that fits wins (`MagicMention.find`).
pub fn find(text: &str, project: &Project) -> Vec<MentionHit> {
    let mut out = Vec::new();
    if !text.contains('@') {
        return out;
    }
    let media = &project.assets;
    let clips = clip_labels(project);
    let markers = marker_labels(project);
    let folders = folder_labels(project);

    let mut generic: Vec<(String, MagicMention)> = vec![
        ("playhead".to_string(), MagicMention::Playhead),
        ("selected".to_string(), MagicMention::Selected),
        ("in-out".to_string(), MagicMention::Range),
    ];
    for asset in media {
        generic.push((asset.name.clone(), MagicMention::Media(asset.id)));
        let bare = std::path::Path::new(&asset.name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !bare.is_empty() && bare != asset.name {
            generic.push((bare, MagicMention::Media(asset.id)));
        }
    }
    // Markers by name too ("@Jump"); a file of the same name wins on ties.
    let mut with_markers: Vec<(String, MagicMention)> = generic.clone();
    for marker in &markers {
        with_markers.push((marker.name.clone(), MagicMention::Marker(marker.id)));
    }
    let sort_pool = |pool: &mut Vec<(String, MagicMention)>| {
        pool.sort_by(|a, b| {
            b.0.chars()
                .count()
                .cmp(&a.0.chars().count())
                .then_with(|| a.0.cmp(&b.0))
        });
    };
    sort_pool(&mut with_markers);
    let mut media_only: Vec<(String, MagicMention)> = generic
        .iter()
        .filter(|(_, mention)| matches!(mention, MagicMention::Media(_)))
        .cloned()
        .collect();
    sort_pool(&mut media_only);
    let mut marker_only: Vec<(String, MagicMention)> = markers
        .iter()
        .map(|m| (m.name.clone(), MagicMention::Marker(m.id)))
        .collect();
    sort_pool(&mut marker_only);
    let mut clip_only: Vec<(String, MagicMention)> = clips
        .iter()
        .map(|c| (c.name.clone(), MagicMention::Clip(c.id)))
        .collect();
    sort_pool(&mut clip_only);
    let mut folder_pool: Vec<(String, MagicMention)> = folders
        .iter()
        .flat_map(|folder| {
            let mut names = vec![(
                folder.name.clone(),
                MagicMention::Folder(folder.path.clone(), false),
            )];
            if folder.has_subfolders() {
                names.push((
                    format!("{}:only", folder.name),
                    MagicMention::Folder(folder.path.clone(), true),
                ));
            }
            names
        })
        .collect();
    sort_pool(&mut folder_pool);

    let mut i = 0usize;
    while i < text.len() {
        let Some(rel) = text[i..].find('@') else {
            break;
        };
        let at = i + rel;
        i = at + 1;
        // Not the middle of an address ("me@example.com").
        if let Some(prev) = char_before(text, at)
            && is_word_char(prev)
        {
            continue;
        }
        let mut from = i;
        let mut pool: &[(String, MagicMention)] = &with_markers;
        let after = &text[i..];
        if starts_with_ci(after, "marker:").is_some() {
            from += "marker:".len();
            pool = &marker_only;
        } else if starts_with_ci(after, "media:").is_some() {
            from += "media:".len();
            pool = &media_only;
        } else if starts_with_ci(after, "clip:").is_some() {
            from += "clip:".len();
            pool = &clip_only;
        } else if starts_with_ci(after, "folder:").is_some() {
            from += "folder:".len();
            pool = &folder_pool;
        }
        for (name, mention) in pool {
            let Some(len) = starts_with_ci(&text[from..], name) else {
                continue;
            };
            let end = from + len;
            if let Some(next) = char_at(text, end)
                && is_word_char(next)
            {
                continue;
            }
            out.push(MentionHit {
                start: at,
                end,
                mention: mention.clone(),
            });
            i = end;
            break;
        }
    }
    out
}

/// The request in plain words, for a provider that has no idea what a
/// mention is (`MagicMention.plain`).
pub fn plain(text: &str, project: &Project) -> String {
    let hits = find(text, project);
    if hits.is_empty() {
        return text.to_string();
    }
    let clips = clip_labels(project);
    let markers = marker_labels(project);
    let folders = folder_labels(project);
    let mut out = text.to_string();
    for hit in hits.iter().rev() {
        let words: String = match &hit.mention {
            MagicMention::Playhead => "the playhead".to_string(),
            MagicMention::Selected => "the selected clips".to_string(),
            MagicMention::Range => "the marked range".to_string(),
            MagicMention::Media(id) => project
                .asset(*id)
                .map(|asset| asset.name.clone())
                .unwrap_or_else(|| out[hit.start..hit.end].to_string()),
            MagicMention::Clip(id) => {
                let name = clips
                    .iter()
                    .find(|label| label.id == *id)
                    .map(|label| label.name.clone())
                    .unwrap_or_default();
                format!("the clip {name}")
            }
            MagicMention::Marker(id) => markers
                .iter()
                .find(|label| label.id == *id)
                .map(|label| clock(label.time))
                .unwrap_or_else(|| out[hit.start..hit.end].to_string()),
            MagicMention::Folder(path, only) => folders
                .iter()
                .find(|folder| folder.path == *path)
                .map(|folder| {
                    let ids = folder.files_for(text, *only);
                    let names: Vec<String> = ids
                        .iter()
                        .filter_map(|id| project.asset(*id).map(|asset| asset.name.clone()))
                        .take(20)
                        .collect();
                    let more = if ids.len() > 20 {
                        format!(", and {} more", ids.len() - 20)
                    } else {
                        String::new()
                    };
                    format!(
                        "the files {}in the folder {} ({}{})",
                        if *only { "directly " } else { "" },
                        folder.label,
                        names.join(", "),
                        more
                    )
                })
                .unwrap_or_else(|| out[hit.start..hit.end].to_string()),
        };
        out.replace_range(hit.start..hit.end, &words);
    }
    out
}

/// A typed time (`MagicTimes.Typed` in the original).
#[derive(Clone, Debug, PartialEq)]
pub struct TypedTime {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub seconds: f64,
    /// "5s" or "5 seconds": only a place when it is part of a span.
    pub unit_only: bool,
}

fn parse_unit(rest: &str) -> Option<(f64, usize)> {
    // Chinese units first (no word boundary needed).
    for (unit, seconds) in [("秒钟", 1.0), ("秒", 1.0), ("分钟", 60.0), ("分", 60.0)] {
        if rest.starts_with(unit) {
            return Some((seconds, unit.len()));
        }
    }
    let lower = rest.to_ascii_lowercase();
    let units = [
        ("seconds", 1.0),
        ("second", 1.0),
        ("secs", 1.0),
        ("sec", 1.0),
        ("minutes", 60.0),
        ("minute", 60.0),
        ("mins", 60.0),
        ("min", 60.0),
        ("hours", 3600.0),
        ("hour", 3600.0),
        ("hrs", 3600.0),
        ("hr", 3600.0),
        ("s", 1.0),
        ("m", 60.0),
        ("h", 3600.0),
    ];
    for (unit, seconds) in units {
        if lower.starts_with(unit) {
            let boundary = rest[unit.len()..].chars().next();
            if boundary.is_none_or(|c| !is_word_char(c)) {
                return Some((seconds, unit.len()));
            }
        }
    }
    None
}

/// Every time typed in the text: clock times, and numbers with a time unit
/// (`MagicTimes.times`).
pub fn times(text: &str, fps: f64) -> Vec<TypedTime> {
    let fps = if fps > 0.0 { fps } else { 30.0 };
    let bytes = text.as_bytes();
    let mut out: Vec<TypedTime> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = text[i..].chars().next().expect("char boundary");
        if !ch.is_ascii_digit() {
            i += ch.len_utf8();
            continue;
        }
        if let Some(prev) = char_before(text, i)
            && (prev.is_ascii_digit() || prev == ':' || prev == '.')
        {
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        // Clock forms: m:ss, h:mm:ss and the viewer's h:mm:ss:ff.
        if j < bytes.len() && bytes[j] == b':' {
            let mut parts = vec![text[start..j].to_string()];
            let mut k = j;
            let mut ok = true;
            while k < bytes.len() && bytes[k] == b':' {
                k += 1;
                let part_start = k;
                while k < bytes.len() && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k == part_start {
                    ok = false;
                    break;
                }
                parts.push(text[part_start..k].to_string());
            }
            // A clock may end in a fractional second ("1:02:03.5").
            if ok
                && k < bytes.len()
                && bytes[k] == b'.'
                && k + 1 < bytes.len()
                && bytes[k + 1].is_ascii_digit()
            {
                let mut m = k + 1;
                while m < bytes.len() && bytes[m].is_ascii_digit() {
                    m += 1;
                }
                if let Some(last) = parts.last_mut() {
                    last.push_str(&text[k..m]);
                }
                k = m;
            }
            if ok && (parts.len() == 2 || parts.len() == 3 || parts.len() == 4) {
                let next_ok = match char_at(text, k) {
                    Some(c) => !(c.is_ascii_digit() || c == ':' || c == '.'),
                    None => true,
                };
                if next_ok {
                    let seconds = match parts.len() {
                        2 => {
                            parts[0].parse::<f64>().unwrap_or(0.0) * 60.0
                                + parts[1].parse::<f64>().unwrap_or(0.0)
                        }
                        3 => {
                            parts[0].parse::<f64>().unwrap_or(0.0) * 3600.0
                                + parts[1].parse::<f64>().unwrap_or(0.0) * 60.0
                                + parts[2].parse::<f64>().unwrap_or(0.0)
                        }
                        _ => {
                            parts[0].parse::<f64>().unwrap_or(0.0) * 3600.0
                                + parts[1].parse::<f64>().unwrap_or(0.0) * 60.0
                                + parts[2].parse::<f64>().unwrap_or(0.0)
                                + parts[3].parse::<f64>().unwrap_or(0.0) / fps
                        }
                    };
                    if seconds.is_finite() {
                        out.push(TypedTime {
                            start,
                            end: k,
                            text: text[start..k].to_string(),
                            seconds,
                            unit_only: false,
                        });
                    }
                    i = k;
                    continue;
                }
            }
        }
        // A number with a fraction and a unit: 5s, 1.5 min, 10秒.
        let mut num_end = j;
        if num_end < bytes.len()
            && bytes[num_end] == b'.'
            && num_end + 1 < bytes.len()
            && bytes[num_end + 1].is_ascii_digit()
        {
            let mut k = num_end + 1;
            while k < bytes.len() && bytes[k].is_ascii_digit() {
                k += 1;
            }
            num_end = k;
        }
        let number: f64 = text[start..num_end].parse().unwrap_or(f64::NAN);
        let mut k = num_end;
        while k < bytes.len() && (bytes[k] == b' ' || bytes[k] == b'\t') {
            k += 1;
        }
        if let Some((seconds_per_unit, consumed)) = parse_unit(&text[k..]) {
            if number.is_finite() {
                out.push(TypedTime {
                    start,
                    end: k + consumed,
                    text: text[start..k + consumed].to_string(),
                    seconds: number * seconds_per_unit,
                    unit_only: true,
                });
            }
            i = k + consumed;
            continue;
        }
        i = num_end;
    }
    out
}

fn gap_is_span_word(gap: &str) -> bool {
    let gap = gap.trim().to_lowercase();
    [
        "and", "to", "-", "–", "—", "through", "until", "till", "到", "至", "~", "～",
    ]
    .contains(&gap.as_str())
}

/// A span they typed: "between A and B", "from A to B", "从 A 到 B" (or
/// "A to B" with two clock times) (`MagicTimes.span`).
pub fn span(text: &str, fps: f64) -> Option<(f64, f64, String)> {
    let found = times(text, fps);
    for pair in found.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if b.start < a.end {
            continue;
        }
        let gap = &text[a.end..b.start];
        if !gap_is_span_word(gap) {
            continue;
        }
        // Character-safe look-back: byte arithmetic like `start - 12` can
        // land inside a multibyte character and panic.
        let before = context_before(text, a.start, 12);
        let before_lower = before.to_lowercase();
        let introduced = before_lower.ends_with("between ")
            || before_lower.ends_with("from ")
            || before.ends_with('从')
            || before.ends_with('在')
            || before.ends_with("从 ")
            || before.ends_with("在 ");
        if !introduced && (a.unit_only || b.unit_only) {
            continue;
        }
        if b.seconds <= a.seconds {
            continue;
        }
        let mut whole_start = a.start;
        if before_lower.ends_with("between ") {
            whole_start = step_back_chars(text, a.start, "between ".len());
        } else if before_lower.ends_with("from ") {
            whole_start = step_back_chars(text, a.start, "from ".len());
        } else if before.ends_with('从') || before.ends_with('在') {
            whole_start = step_back_chars(text, a.start, 1);
        } else if before.ends_with("从 ") || before.ends_with("在 ") {
            whole_start = step_back_chars(text, a.start, 2);
        }
        let whole = text[whole_start..b.end].to_string();
        return Some((a.seconds, b.seconds, whole));
    }
    None
}

/// Steps `count` characters back from the char boundary `index` (stopping
/// at the start of the string).
fn step_back_chars(text: &str, index: usize, count: usize) -> usize {
    let mut position = index;
    for _ in 0..count {
        let Some((previous, _)) = text[..position].char_indices().next_back() else {
            return 0;
        };
        position = previous;
    }
    position
}

/// The first quoted phrase in the text (`LocalBrain.quotedWords`): `"…"`,
/// `“…”`, `『…』`, `「…」`, or a paired `'…'` / `‘…’` around words.
pub fn quoted_words(text: &str) -> Option<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let (start_byte, ch) = chars[index];
        let close = match ch {
            '"' => Some('"'),
            '“' => Some('”'),
            '『' => Some('』'),
            '「' => Some('」'),
            '‘' => Some('’'),
            '\'' => Some('\''),
            _ => None,
        };
        if let Some(close) = close {
            let is_ascii_quote = ch == '\'';
            let prev_ok = !is_ascii_quote
                || index == 0
                || chars[index - 1].1.is_whitespace()
                || "，。！？；：,.!?;:".contains(chars[index - 1].1);
            if prev_ok {
                // Find the matching close quote.
                let mut j = index + 1;
                while j < chars.len() {
                    if chars[j].1 == close {
                        let content_start = start_byte + ch.len_utf8();
                        let content_end = chars[j].0;
                        let content = &text[content_start..content_end];
                        let next_ok = !is_ascii_quote
                            || chars.get(j + 1).is_none_or(|(_, c)| {
                                c.is_whitespace() || "，。！？；：,.!?;:".contains(*c)
                            });
                        if next_ok {
                            let trimmed = content.trim();
                            if !trimmed.is_empty() && trimmed.chars().count() <= 120 {
                                return Some(trimmed.to_string());
                            }
                        }
                        break;
                    }
                    j += 1;
                }
            }
        }
        index += 1;
    }
    None
}

/// The text before `index`, up to `n` characters (for keyword context).
pub fn context_before(text: &str, index: usize, n: usize) -> &str {
    let chars: Vec<(usize, char)> = text[..index].char_indices().collect();
    let from = chars.len().saturating_sub(n);
    match chars.get(from) {
        Some((byte, _)) => &text[*byte..index],
        None => &text[..index],
    }
}

/// The text after `index`, up to `n` characters.
pub fn context_after(text: &str, index: usize, n: usize) -> &str {
    let mut end = index;
    for (count, (byte, ch)) in text[index..].char_indices().enumerate() {
        if count >= n {
            end = index + byte;
            return &text[index..end];
        }
        end = index + byte + ch.len_utf8();
    }
    &text[index..end]
}

/// The media asset a library item names, when `name` is audio (for the
/// music rule).
pub fn is_audio(project: &Project, asset: AssetId) -> bool {
    project
        .asset(asset)
        .is_some_and(|asset| asset.kind == MediaKind::Audio)
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_project::{ClipKind, Marker, MediaAsset, Project};
    use uuid::Uuid;

    fn project_with_media() -> (Project, Uuid, Uuid) {
        let mut project = Project::new(1920, 1080, 30.0);
        let video_id = Uuid::new_v4();
        let music_id = Uuid::new_v4();
        project.assets.push(MediaAsset {
            id: video_id,
            path: "/media/clip-a.mp4".to_string(),
            relative_path: None,
            playable_path: None,
            name: "clip-a".to_string(),
            kind: MediaKind::Video,
            duration: 12.0,
            width: 1280,
            height: 720,
            fps: 30.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        project.assets.push(MediaAsset {
            id: music_id,
            path: "/media/music.m4a".to_string(),
            relative_path: None,
            playable_path: None,
            name: "music".to_string(),
            kind: MediaKind::Audio,
            duration: 20.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        let video_track = project.video_tracks[0].id;
        let audio_track = project.audio_tracks[0].id;
        let mut clip = Clip {
            id: Uuid::new_v4(),
            track_id: video_track,
            kind: ClipKind::Video,
            asset_id: Some(video_id),
            start: 0.0,
            duration: 12.0,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            link_id: Some(Uuid::new_v4()),
            other: Default::default(),
            ..Clip::default()
        };
        let link = clip.link_id;
        let title_id = Uuid::new_v4();
        project.clips.push(clip.clone());
        let mut audio = Clip {
            id: Uuid::new_v4(),
            track_id: audio_track,
            kind: ClipKind::Audio,
            asset_id: Some(video_id),
            start: 0.0,
            duration: 12.0,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            link_id: link,
            other: Default::default(),
            ..Clip::default()
        };
        audio.link_id = link;
        project.clips.push(audio);
        project.clips.push(Clip {
            id: title_id,
            track_id: project.video_tracks[1].id,
            kind: ClipKind::Text,
            asset_id: None,
            start: 0.0,
            duration: 2.0,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            link_id: None,
            other: Default::default(),
            ..Clip::default()
        });
        project.markers = Some(vec![Marker::new(3.0, "Jump")]);
        clip.start = 0.0;
        (project, video_id, music_id)
    }

    #[test]
    fn media_and_keyword_mentions_are_found() {
        let (project, video_id, music_id) = project_with_media();
        let hits = find("@clip-a and @music and @playhead", &project);
        let mentions: Vec<&MagicMention> = hits.iter().map(|h| &h.mention).collect();
        assert!(mentions.contains(&&MagicMention::Media(video_id)));
        assert!(mentions.contains(&&MagicMention::Media(music_id)));
        assert!(mentions.contains(&&MagicMention::Playhead));
        let with_ext = find("@clip-a.mp4", &project);
        assert_eq!(with_ext.len(), 1);
        assert!(matches!(with_ext[0].mention, MagicMention::Media(id) if id == video_id));
    }

    #[test]
    fn clip_marker_and_folder_mentions_are_found() {
        let (mut project, video_id, _) = project_with_media();
        project.other.insert(
            "folders".to_string(),
            serde_json::json!([{"id": Uuid::new_v4().to_string(), "path": "/media"}]),
        );
        let hits = find("@clip:clip-a @marker:Jump @folder:media", &project);
        let mentions: Vec<MagicMention> = hits.into_iter().map(|h| h.mention).collect();
        assert!(mentions.iter().any(|m| matches!(m, MagicMention::Clip(_))));
        assert!(
            mentions
                .iter()
                .any(|m| matches!(m, MagicMention::Marker(_)))
        );
        assert!(
            mentions
                .iter()
                .any(|m| matches!(m, MagicMention::Folder(path, false) if path == "/media"))
        );
        let _ = video_id;
        // An address is not a mention.
        assert!(find("me@example.com", &project).is_empty());
    }

    #[test]
    fn a_name_must_end_at_a_word_boundary() {
        let (project, _, _) = project_with_media();
        assert!(
            find("@clip-abc", &project)
                .iter()
                .all(|hit| !matches!(hit.mention, MagicMention::Media(_)))
        );
    }

    #[test]
    fn times_parse_clocks_and_units() {
        let found = times("剪成 10 秒，在 00:10 切开，between 0:05 and 0:06", 30.0);
        let secs: Vec<f64> = found.iter().map(|t| t.seconds).collect();
        assert_eq!(secs, vec![10.0, 10.0, 5.0, 6.0]);
        assert!(found[0].unit_only);
        assert!(!found[1].unit_only);
        let long = times("1:02:03.5 and 00:00:05:15", 30.0);
        assert!((long[0].seconds - 3723.5).abs() < 1e-9);
        assert!((long[1].seconds - 5.5).abs() < 1e-9);
        assert!(times("15 min", 30.0)[0].seconds == 900.0);
        assert_eq!(clock(65.25), "1:05.25");
        assert_eq!(clock(0.0), "0:00");
    }

    #[test]
    fn spans_need_introducers_for_unit_times() {
        let fps = 30.0;
        assert_eq!(
            span("from 5s to 8s", fps).map(|(a, b, _)| (a, b)),
            Some((5.0, 8.0))
        );
        assert!(span("5s to 8s", fps).is_none());
        assert_eq!(
            span("0:05 to 0:06", fps).map(|(a, b, _)| (a, b)),
            Some((5.0, 6.0))
        );
        assert_eq!(
            span("从 0:05 到 0:08", fps).map(|(a, b, _)| (a, b)),
            Some((5.0, 8.0))
        );
    }

    #[test]
    fn a_chinese_span_does_not_panic_on_a_multibyte_look_back() {
        // Byte arithmetic on `start - 12` used to land in the middle of a
        // Chinese character and panic (CLI exit 101).
        let request = "把视频从 5 秒到 8 秒剪掉";
        let found = span(request, 30.0).expect("span");
        assert_eq!((found.0, found.1), (5.0, 8.0));
        assert!(found.2.contains("5 秒"));
        assert_eq!(
            span("从 5 秒到 8 秒", 30.0).map(|s| (s.0, s.1)),
            Some((5.0, 8.0))
        );
        assert_eq!(
            span("在 5 秒到 8 秒之间", 30.0).map(|s| (s.0, s.1)),
            Some((5.0, 8.0))
        );
        // A long Chinese prefix before the span is fine too.
        let long = "把这段很长的中文视频从 5 秒到 8 秒剪掉";
        assert_eq!(span(long, 30.0).map(|s| (s.0, s.1)), Some((5.0, 8.0)));
    }

    #[test]
    fn quoted_words_handles_every_quote_style() {
        assert_eq!(quoted_words("开头加标题『Trip』").as_deref(), Some("Trip"));
        assert_eq!(
            quoted_words("add a title \"Summer\"").as_deref(),
            Some("Summer")
        );
        assert_eq!(quoted_words("“你好”").as_deref(), Some("你好"));
        assert_eq!(quoted_words("doesn't have quotes").as_deref(), None);
        assert_eq!(
            quoted_words("call it 'Day one' now").as_deref(),
            Some("Day one")
        );
    }

    #[test]
    fn pointers_sort_selection_and_read_range() {
        let (mut project, _, _) = project_with_media();
        project.in_point = Some(1.0);
        project.out_point = Some(3.5);
        let clips: Vec<ClipId> = project.clips.iter().map(|c| c.id).collect();
        let pointers =
            MagicPointers::from_project(&project, 2.0, vec![clips[2], clips[0], Uuid::new_v4()]);
        assert_eq!(pointers.selected.len(), 2);
        // Video tracks sort top to bottom: V2 (the title) before V1.
        assert_eq!(pointers.selected[0], clips[2]);
        assert_eq!(pointers.selected[1], clips[0]);
        assert_eq!(pointers.range, Some((1.0, 3.5)));
    }
}
