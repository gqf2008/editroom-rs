//! The command table: everything the original gives a keyboard shortcut to,
//! with its title, where it lives in the UI and its default keys.
//!
//! **Contract (skeleton — implemented by the next team member).**
//!
//! - [`commands()`] is one static table. An id is the original's
//!   `ShortcutAction.rawValue` (`App/Shortcuts.swift:106`), so a shortcuts
//!   file saved by the original maps onto it key for key. The table covers
//!   the commands in P1's scope; the original's P2 commands (dissolves,
//!   reverse, copy/paste grade and properties, captions, tabs) join later.
//! - [`CommandSpec::shortcuts`] are GPUI keystroke strings
//!   (`gpui::Keystroke::parse` syntax: `cmd-k`, `shift-cmd-z`, `space`,
//!   `backspace`, `delete`, `left`, `home`, `\`), the original's defaults in
//!   the original's order (`ShortcutAction.defaults`, `Shortcuts.swift:198`).
//!   `cmd-` is written as macOS spells it; on another platform the shell
//!   binds `ctrl-` in its place. A person's own keys replace the defaults
//!   (the original's `ShortcutStore`); that store lives with the shell.
//! - [`CommandSpec::menu`] is where the command shows: a menu-bar menu
//!   (`File`, `Edit`, `Clip`, `Marker`, `View` — the original's menus, with
//!   `Mark` spelled `Marker`), a toolbar (`Timeline`: the timeline toolbar's
//!   tool and toggle buttons; `Playback`: the transport controls under the
//!   viewer), or `None` for keys only. Entries sharing a menu keep the
//!   original's order; dividers are the shell's business.
//! - [`CommandSpec::enabled`] is evaluated on the editor thread before a
//!   menu opens or a key runs; [`CommandSpec::run`] performs the command on
//!   the editor thread and must be one undo step when it edits. What the
//!   document doesn't know — the playhead, the selection, the pointer —
//!   arrives in [`CommandContext`]; what the command needs beyond that
//!   (a file dialog, a marker name) is the shell's to supply before `run`.
//! - A key runs only when its command is enabled and the focus is not in a
//!   text field — the original's `KeyCombo.typesText` rule.

/// A command's id: the original's `ShortcutAction.rawValue`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CommandId(pub &'static str);

/// Where in the UI a command lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuLocation {
    /// The File menu: New, Open, Save, Import, Export, Close.
    File,
    /// The Edit menu: Undo, Redo.
    Edit,
    /// The Clip menu: Split, Detach Audio, Duplicate, Delete, Ripple Delete,
    /// Ripple Trim, Reveal in Media, Add Text.
    Clip,
    /// The timeline toolbar: the tools and its toggles (Snapping, Sticky
    /// Edges, Skimming, Audio Scrubbing, Filmstrips).
    Timeline,
    /// The Mark menu: Add Marker, Set In, Set Out, Clear In and Out.
    Marker,
    /// The transport controls under the viewer: Play, step, jump, loop, full
    /// screen — keys and buttons, no menu.
    Playback,
    /// The View menu: the zooms.
    View,
    /// A key only.
    None,
}

/// What the interface knows and the document doesn't: where the playhead
/// is, what is selected, where the pointer is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandContext {
    /// The playhead, in seconds.
    pub playhead: f64,
    /// The selected clips (timeline clips; the shell keeps the set, here
    /// it is a list in no particular order).
    pub selection: Vec<crate::ClipId>,
    /// The pointer over the timeline, as (seconds, view-y pixels); `None`
    /// when it is elsewhere.
    pub pointer: Option<(f64, f64)>,
}

/// One command of the table.
#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    pub id: CommandId,
    /// The menu or button title, as the original spells it.
    pub title: &'static str,
    pub menu: MenuLocation,
    /// The default keys, in the original's order; empty for a button only.
    pub shortcuts: &'static [&'static str],
    /// Whether the command can run on this editor right now.
    pub enabled: fn(&crate::Editor) -> bool,
    /// Runs the command. Errors surface in the status line; a command that
    /// changes nothing returns `Ok(())`.
    pub run: fn(&mut crate::Editor, &CommandContext) -> Result<(), crate::EditorError>,
}

/// The commands, in the order the original lists them (`ShortcutAction`).
pub fn commands() -> &'static [CommandSpec] {
    TABLE
}

/// The command with this id.
pub fn find(id: CommandId) -> Option<&'static CommandSpec> {
    TABLE.iter().find(|spec| spec.id == id)
}

/// Every shortcut string in the table, each once — what the shell binds.
pub fn all_shortcuts() -> impl Iterator<Item = &'static str> {
    TABLE.iter().flat_map(|spec| spec.shortcuts.iter().copied())
}

/// Not implemented yet: every `run` until the next member fills the table in.
fn not_implemented(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<(), crate::EditorError> {
    Err(crate::EditorError::Unimplemented(
        "commands: the table's enabled/run functions",
    ))
}

/// Disabled until implemented, so nothing greyed-out can run.
fn not_yet(_editor: &crate::Editor) -> bool {
    false
}

macro_rules! command {
    ($id:literal, $title:literal, $menu:expr, [$($key:literal),* $(,)?]) => {
        CommandSpec {
            id: CommandId($id),
            title: $title,
            menu: $menu,
            shortcuts: &[$($key),*],
            enabled: not_yet,
            run: not_implemented,
        }
    };
}

/// GPUI's `delete` is the forward-delete key (⌦); `backspace` is ⌫.
static TABLE: &[CommandSpec] = &[
    // File (`CommandGroup(replacing: .newItem)`, `EditroomApp.swift:247`)
    command!("new", "New", MenuLocation::File, ["cmd-n", "cmd-t"]),
    command!("open", "Open…", MenuLocation::File, ["cmd-o"]),
    command!("save", "Save", MenuLocation::File, ["cmd-s"]),
    command!("saveAs", "Save As…", MenuLocation::File, ["shift-cmd-s"]),
    command!(
        "importMedia",
        "Import Media…",
        MenuLocation::File,
        ["cmd-i"]
    ),
    command!("export", "Export…", MenuLocation::File, ["cmd-e"]),
    command!("closeTab", "Close", MenuLocation::File, ["cmd-w"]),
    // Edit (`CommandGroup(replacing: .undoRedo)`)
    command!("undo", "Undo", MenuLocation::Edit, ["cmd-z"]),
    command!("redo", "Redo", MenuLocation::Edit, ["shift-cmd-z"]),
    // The transport under the viewer (keys only in the original: `inMenu` is false)
    command!(
        "playPause",
        "Play / Pause",
        MenuLocation::Playback,
        ["space"]
    ),
    command!(
        "stepBack",
        "Back One Frame",
        MenuLocation::Playback,
        ["left"]
    ),
    command!(
        "stepForward",
        "Forward One Frame",
        MenuLocation::Playback,
        ["right"]
    ),
    command!(
        "previousEdit",
        "Previous Edit",
        MenuLocation::Playback,
        ["up", "shift-left"]
    ),
    command!(
        "nextEdit",
        "Next Edit",
        MenuLocation::Playback,
        ["down", "shift-right"]
    ),
    command!("goToStart", "Go to Start", MenuLocation::Playback, ["home"]),
    command!("goToEnd", "Go to End", MenuLocation::Playback, ["end"]),
    command!("loop", "Loop Playback", MenuLocation::Playback, ["l"]),
    command!(
        "fullScreenViewer",
        "Full Screen Viewer",
        MenuLocation::Playback,
        ["f"]
    ),
    // The timeline toolbar's tools and toggles
    command!(
        "selectTool",
        "Select Tool",
        MenuLocation::Timeline,
        ["v", "a"]
    ),
    command!("cutTool", "Cut Tool", MenuLocation::Timeline, ["c"]),
    command!("snapping", "Snapping", MenuLocation::Timeline, ["s"]),
    command!("sticky", "Sticky Edges", MenuLocation::Timeline, ["r"]),
    command!("skimming", "Skimming", MenuLocation::Timeline, ["k"]),
    command!(
        "audioScrubbing",
        "Audio Scrubbing",
        MenuLocation::Timeline,
        ["shift-s"]
    ),
    command!("thumbnails", "Filmstrips", MenuLocation::Timeline, []),
    // The Clip menu (`CommandMenu("Clip")`, `EditroomApp.swift:272`)
    command!("split", "Split at Playhead", MenuLocation::Clip, ["cmd-k"]),
    command!(
        "detachAudio",
        "Detach Audio",
        MenuLocation::Clip,
        ["shift-cmd-l"]
    ),
    command!(
        "duplicate",
        "Duplicate",
        MenuLocation::Clip,
        ["shift-cmd-d"]
    ),
    command!("freezeFrame", "Freeze Frame", MenuLocation::Clip, ["alt-f"]),
    command!(
        "revealInMedia",
        "Reveal in Media",
        MenuLocation::Clip,
        ["shift-f"]
    ),
    command!(
        "delete",
        "Delete",
        MenuLocation::Clip,
        ["backspace", "delete"]
    ),
    command!(
        "rippleDelete",
        "Ripple Delete",
        MenuLocation::Clip,
        ["shift-backspace", "shift-delete"]
    ),
    command!(
        "rippleTrimStart",
        "Ripple Trim Start to Playhead",
        MenuLocation::Clip,
        ["q"]
    ),
    command!(
        "rippleTrimEnd",
        "Ripple Trim End to Playhead",
        MenuLocation::Clip,
        ["w"]
    ),
    command!("addText", "Add Text", MenuLocation::Clip, ["ctrl-t"]),
    // The Mark menu (`CommandMenu("Mark")`)
    command!("addMarker", "Add Marker", MenuLocation::Marker, ["m"]),
    command!("setIn", "Set In", MenuLocation::Marker, ["i"]),
    command!("setOut", "Set Out", MenuLocation::Marker, ["o"]),
    command!(
        "clearInOut",
        "Clear In and Out",
        MenuLocation::Marker,
        ["shift-x"]
    ),
    // The View menu (`CommandGroup(after: .toolbar)`): `+` is shift-= on a US keyboard
    command!(
        "zoomIn",
        "Zoom In",
        MenuLocation::View,
        ["cmd-=", "=", "shift-="]
    ),
    command!("zoomOut", "Zoom Out", MenuLocation::View, ["cmd--", "-"]),
    command!(
        "zoomToFit",
        "Zoom to Fit",
        MenuLocation::View,
        ["cmd-0", "shift-z", "\\"]
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<CommandId> = commands().iter().map(|spec| spec.id).collect();
        let total = ids.len();
        ids.sort_by_key(|id| id.0);
        ids.dedup();
        assert_eq!(ids.len(), total);
    }

    #[test]
    fn every_shortcut_is_a_well_formed_gpui_keystroke() {
        // Mirrors `gpui::Keystroke::parse`: every piece but the last is a
        // modifier (`ctrl`, `alt`, `shift`, `fn`, `cmd`), the last is the key,
        // and the minus key itself is written as a trailing `-`.
        const MODIFIERS: [&str; 5] = ["ctrl", "alt", "shift", "fn", "cmd"];
        for shortcut in all_shortcuts() {
            let pieces: Vec<&str> = shortcut.split('-').collect();
            let (front, key) = pieces.split_at(pieces.len() - 1);
            let modifiers = if key == [""] {
                assert!(key.len() == 1 && front.last() == Some(&""), "{shortcut}");
                &front[..front.len() - 1]
            } else {
                assert!(!key[0].is_empty(), "{shortcut} names no key");
                front
            };
            for modifier in modifiers {
                assert!(
                    MODIFIERS.contains(modifier),
                    "{shortcut}: unknown piece {modifier}"
                );
            }
        }
        assert!(all_shortcuts().any(|shortcut| shortcut == "cmd--"));
    }

    #[test]
    fn defaults_follow_the_original() {
        let shortcut = |id: &'static str| -> Vec<&'static str> {
            find(CommandId(id))
                .unwrap_or_else(|| panic!("{id} is in the table"))
                .shortcuts
                .to_vec()
        };
        assert_eq!(shortcut("split"), ["cmd-k"]);
        assert_eq!(shortcut("redo"), ["shift-cmd-z"]);
        assert_eq!(shortcut("delete"), ["backspace", "delete"]);
        assert_eq!(shortcut("zoomToFit"), ["cmd-0", "shift-z", "\\"]);
        assert_eq!(shortcut("thumbnails"), Vec::<&str>::new());
        assert_eq!(
            find(CommandId("split")).map(|spec| spec.menu),
            Some(MenuLocation::Clip)
        );
        assert_eq!(
            find(CommandId("addMarker")).map(|spec| spec.title),
            Some("Add Marker")
        );
        assert!(find(CommandId("nope")).is_none());
    }
}
