//! The command table: everything the original gives a keyboard shortcut to,
//! with its title, where it lives in the UI and its default keys.
//!
//! - [`commands()`] is one static table. An id is the original's
//!   `ShortcutAction.rawValue` (`App/Shortcuts.swift:106`), so a shortcuts
//!   file saved by the original maps onto it key for key — plus the menu
//!   items the original has without a `ShortcutAction` (Clear All Markers,
//!   Filmstrips), which carry an id of their own. The table covers the
//!   commands in P1's scope; the original's P2 commands (dissolves, reverse,
//!   copy/paste grade and properties, captions, tabs) join later and are
//!   listed at the bottom.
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
//!   menu opens or a key runs, with the [`CommandContext`] the document does
//!   not know (the playhead, the selection, the pointer); [`CommandSpec::run`]
//!   performs the command on the editor thread and is one undo step when it
//!   edits. Anything the shell has to do afterwards — move the playhead, ask
//!   for a file, toggle the player or a mode, zoom — comes back as a
//!   [`CommandOutcome`] / [`ShellRequest`], never as a side effect on the
//!   editor.
//! - A key runs only when its command is enabled and the focus is not in a
//!   text field — the original's `KeyCombo.typesText` rule
//!   (`Shortcuts.swift:48`: only keys without ⌘ or ⌃ type text). The
//!   original's plain-key shortcuts live in the editor window's own key
//!   handling (`ContentView.KeyCommands`, `ContentView.swift:158–203`)
//!   rather than in the menu, so in a text field they type instead.
//!
//! # The table
//!
//! Ids, titles, menus and keys are the original's (`ShortcutAction.title`,
//! `Shortcuts.swift:118–170`; the menus, `EditroomApp.swift:242–355`;
//! the toolbar, `TimelinePanel.swift:38–65`; the transport,
//! `PreviewView.swift:384–431`).
//!
//! | id | title | menu | keys | enabled | run |
//! | --- | --- | --- | --- | --- | --- |
//! | `new` | New | File | ⌘N, ⌘T | always | shell: new project |
//! | `open` | Open… | File | ⌘O | always | shell: open panel |
//! | `save` | Save | File | ⌘S | always | `Editor::save` to the open file, else shell: Save As |
//! | `saveAs` | Save As… | File | ⇧⌘S | always | shell: Save As panel |
//! | `importMedia` | Import Media… | File | ⌘I | always | shell: import panel |
//! | `export` | Export… | File | ⌘E | always | shell: export sheet |
//! | `closeTab` | Close | File | ⌘W | always | shell: close the tab |
//! | `undo` | Undo | Edit | ⌘Z | `History::can_undo` | `Editor::undo` |
//! | `redo` | Redo | Edit | ⇧⌘Z | `History::can_redo` | `Editor::redo` |
//! | `playPause` | Play / Pause | Playback | Space | always | shell: toggle the player |
//! | `stepBack` | Back One Frame | Playback | ← | always | playhead − 1 frame (frame grid, ≥ 0) |
//! | `stepForward` | Forward One Frame | Playback | → | always | playhead + 1 frame |
//! | `previousEdit` | Previous Edit | Playback | ↑, ⇧← | always | playhead → previous edit point |
//! | `nextEdit` | Next Edit | Playback | ↓, ⇧→ | always | playhead → next edit point |
//! | `goToStart` | Go to Start | Playback | Home | always | playhead = 0 |
//! | `goToEnd` | Go to End | Playback | End | always | playhead = project duration |
//! | `loop` | Loop Playback | Playback | L | always | shell: toggle loop |
//! | `fullScreenViewer` | Full Screen Viewer | Playback | F | always | shell: toggle the full-screen viewer |
//! | `selectTool` | Select Tool | Timeline | V, A | always | shell: select tool |
//! | `cutTool` | Cut Tool | Timeline | C | always | shell: cut tool |
//! | `snapping` | Snapping | Timeline | S | always | shell: toggle snapping |
//! | `sticky` | Sticky Edges | Timeline | R | always | shell: toggle sticky edges |
//! | `skimming` | Skimming | Timeline | K | always | shell: toggle skimming |
//! | `audioScrubbing` | Audio Scrubbing | Timeline | ⇧S | always | shell: toggle audio scrubbing |
//! | `thumbnails` | Filmstrips | Timeline | — | always | shell: toggle filmstrips |
//! | `split` | Split at Playhead | Clip | ⌘K | a clip under the playhead can split | `Editor::split_at` |
//! | `detachAudio` | Detach Audio | Clip | ⇧⌘L | a selected clip is linked | not yet: the project has no unlink |
//! | `duplicate` | Duplicate | Clip | ⇧⌘D | the unlocked selection is not empty | not yet: the project has no copy |
//! | `freezeFrame` | Freeze Frame | Clip | ⌥F | a selected video clip under the playhead | not yet: the project has no freeze frame |
//! | `revealInMedia` | Reveal in Media | Clip | ⇧F | a selected clip has a library item | shell: reveal the asset |
//! | `delete` | Delete | Clip | ⌫, ⌦ | the selection is not empty | `Editor::delete(…, ripple: false)` |
//! | `rippleDelete` | Ripple Delete | Clip | ⇧⌫, ⇧⌦ | the selection is not empty | `Editor::delete(…, ripple: true)` |
//! | `rippleTrimStart` | Ripple Trim Start to Playhead | Clip | Q | `canRippleTrim` | not yet: the project has no ripple remove |
//! | `rippleTrimEnd` | Ripple Trim End to Playhead | Clip | W | `canRippleTrim` | not yet: the project has no ripple remove |
//! | `addText` | Add Text | Clip | ⌃T | always | not yet: the project has no text clip |
//! | `addMarker` | Add Marker | Marker | M | always | `Editor::add_marker`, or shell: edit the marker already there |
//! | `clearMarkers` | Clear All Markers | Marker | — | there is a marker | clears the markers as one step |
//! | `setIn` | Set In | Marker | I | always | `Editor::set_in_point(Some(playhead))` |
//! | `setOut` | Set Out | Marker | O | always | `Editor::set_out_point(Some(playhead))` |
//! | `clearInOut` | Clear In and Out | Marker | ⇧X | in or out is set | clears both as one step |
//! | `zoomIn` | Zoom In | View | ⌘=, =, ⇧= | always | shell: zoom by 1.4 |
//! | `zoomOut` | Zoom Out | View | ⌘-, - | always | shell: zoom by 1/1.4 |
//! | `zoomToFit` | Zoom to Fit | View | ⌘0, ⇧Z, \ | always | shell: fit the timeline |
//!
//! Notes on the table against the original:
//!
//! - **The original shows the toggles twice**: in the timeline toolbar
//!   (`Strip`, `Snap`, `Sticky`, `Skim`, `Audio`, `TimelinePanel.swift:54–58`)
//!   and in the View menu (`Filmstrips`, `Snapping`, `Sticky Edges`,
//!   `Skimming`, `Audio Scrubbing`, `EditroomApp.swift:342–346`). The table
//!   files them under [`MenuLocation::Timeline`] in the toolbar's order;
//!   the shell may show them in the View menu too.
//! - **The zoom-in keys**: the original's third combo is `+` with shift
//!   (`KeyCombo("+", shift: true)`, `Shortcuts.swift:246`), which on a US
//!   keyboard is Shift+= ; in GPUI's spelling it is `shift-=`.
//! - **The toolbar's Split, Delete and Zoom to Fit buttons** are the
//!   `split`, `delete` and `zoomToFit` commands (same action, shown on the
//!   toolbar in `TimelinePanel.swift:47–49,59`).
//! - **`backspace` is the original's `delete` key** (⌫, key code 51) and
//!   `delete` is `forwardDelete` (⌦, 117), `Shortcuts.swift:26`; GPUI names
//!   them the other way round.
//! - **The playback row's buttons** (`PreviewView.swift:390,420–431`),
//!   in order: Loop, Full Screen Viewer, Previous Edit, Back One Frame,
//!   Play / Pause, Forward One Frame, Next Edit. Go to Start / Go to End
//!   have keys only (the table keeps the `ShortcutAction` order).
//! - **`addMarker`**: when a marker already sits within half a frame of
//!   the playhead the original opens that marker's panel instead of adding
//!   one (`EditorModel.swift:1206–1214`); `run` returns
//!   [`ShellRequest::EditMarker`] for that.
//! - **Commands whose document edit is not in `editroom-project` yet**
//!   (`detachAudio`, `duplicate`, `freezeFrame`, `rippleTrimStart`,
//!   `rippleTrimEnd`, `addText`) are in the table with the original's keys,
//!   titles, menus and enabled condition; `run` answers
//!   [`EditorError::Unimplemented`](crate::EditorError::Unimplemented) so
//!   the status line says what is missing instead of an edit silently not
//!   happening.
//! - **`clearInOut` and `clearMarkers`** each clear as one undo step. The
//!   `Editor` has no dedicated methods for them yet; `run` does the same
//!   one-step bookkeeping as `Editor`'s own edits (see `record_step`).
//!
//! # In the original, not in P1's table
//!
//! Shortcuts (`ShortcutAction`):
//!
//! - `previousTab` / `nextTab` (Show Previous/Next Tab, ⇧⌘[ / ⇧⌘]) — tabs are
//!   P2 (`EditroomApp.swift:348–354`).
//! - `addDissolve` (Add Dissolve, ⌘D) — transitions are P2
//!   (`EditroomApp.swift:274–275`).
//! - `reverse` (Reverse, ⌥R) — P2 (`EditroomApp.swift:283–284`).
//! - `copyProperties` / `pasteProperties` / `copyGrade` / `pasteGrade`
//!   (⌥⌘C, ⌥⌘V, ⇧⌘C, ⇧⌘V) — P2 (`EditroomApp.swift:286–297`).
//! - Captions and the transcript: `captionsFromMenu` (Clip menu,
//!   `EditroomApp.swift:316–317`, `ShortcutAction` has no case for it).
//!
//! Menu items without a `ShortcutAction` (all in the original's menus, none
//! in P1's table because the document has no operation for them yet):
//!
//! - File: Open Recent, Clear Menu (`EditroomApp.swift:250–257`).
//! - Clip: Even Out Audio Levels, Match Sequence to Clip, Close All Gaps,
//!   Add Solid, Add Video Track, Add Audio Track
//!   (`EditroomApp.swift:276,299–300,312,315,319–320`).
//! - Mark: nothing beyond the table (Delete Marker lives in the marker's
//!   panel, not the menu).
//! - Timeline toolbar: the In/Out range readout's seek and Clear buttons
//!   (`TimelinePanel.swift:78–94`) — Clear is `clearInOut`; the readout's
//!   clicks seek to the in/out point without a command.
//! - Playback: the timecode field (seek to a typed time,
//!   `PreviewView.swift:384`).

use std::collections::HashSet;
use std::path::Path;

use editroom_project::{AssetId, ClipId, ClipKind, Marker, Project, TrackId};

use crate::MarkerId;
use crate::error::EditorError;
use crate::interaction::{edit_points, half_frame, linked_in_order, snap_frame, unlocked_in_order};
use crate::timeline_map::is_freeze;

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
    /// The Mark menu: Add Marker, Clear All Markers, Set In, Set Out,
    /// Clear In and Out.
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
    pub selection: Vec<ClipId>,
    /// The pointer over the timeline, as (seconds, view-y pixels); `None`
    /// when it is elsewhere.
    pub pointer: Option<(f64, f64)>,
}

/// What the shell has to do after a command ran: the state the document does
/// not own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CommandOutcome {
    /// Where the playhead moves to, in seconds, when the command moved it
    /// (step, jump to edit, go to start/end). `None` leaves it alone.
    /// The original's `seek(to:)` / `scrub(to:)` hold the playhead at
    /// `max(0, snapFrame(t))` (`EditorModel.swift:1366–1398`); `run`
    /// already snaps to the frame and clamps at zero.
    pub playhead: Option<f64>,
    /// A request for shell state or a shell panel (file dialogs, the
    /// player, the tool, a toggle, the zoom, revealing a library item).
    pub shell: Option<ShellRequest>,
}

impl CommandOutcome {
    /// Nothing for the shell to do: the document changed or nothing moved.
    pub const fn none() -> CommandOutcome {
        CommandOutcome {
            playhead: None,
            shell: None,
        }
    }

    /// The playhead goes to `at` (seconds), nothing else.
    pub const fn playhead(at: f64) -> CommandOutcome {
        CommandOutcome {
            playhead: Some(at),
            shell: None,
        }
    }

    /// The shell is asked to do `request`.
    pub const fn shell(request: ShellRequest) -> CommandOutcome {
        CommandOutcome {
            playhead: None,
            shell: Some(request),
        }
    }
}

/// A request to the shell: the state the document does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellRequest {
    /// File › New (⌘N, ⌘T): open a new project in a tab of its own
    /// (`EditroomApp.swift:248`, `ContentView.swift:207`).
    NewProject,
    /// File › Open… (⌘O): ask for a project file and open it.
    OpenProject,
    /// File › Save As… (⇧⌘S): ask where to save, then `Editor::save`.
    SaveAs,
    /// File › Import Media… (⌘I): ask for media files, then
    /// `Editor::import`.
    ImportMedia,
    /// File › Export… (⌘E): show the export sheet.
    ShowExport,
    /// File › Close (⌘W): close the active tab, asking to save when dirty.
    CloseTab,
    /// Play / Pause (Space): toggle the player (`EditorModel.togglePlay`,
    /// `EditorModel.swift:1281–1283`).
    TogglePlay,
    /// Loop Playback (L): toggle looping (`EditorModel.swift:225`).
    ToggleLoop,
    /// Full Screen Viewer (F): show only the viewer full screen, or go back
    /// (`EditorModel.toggleViewerFullScreen`, `EditorModel.swift:1182–1193`).
    ToggleFullScreenViewer,
    /// Select Tool (V, A): the timeline's arrow tool
    /// (`EditorModel.swift:116`, `ContentView.swift:227`).
    SelectTool,
    /// Cut Tool (C): the timeline's blade (`ContentView.swift:228`).
    CutTool,
    /// Snapping (S, on by default): toggle snapping
    /// (`EditorModel.swift:119,252`). ⌘ turns snapping off while held
    /// (`TimelineCanvas.swift:346–348`).
    ToggleSnapping,
    /// Sticky Edges (R, off by default): toggle sticky trimming
    /// (`EditorModel.swift:158–160,253`).
    ToggleStickyEdges,
    /// Skimming (K, on by default): toggle hover previews of the timeline
    /// (`EditorModel.swift:121–126,254`).
    ToggleSkimming,
    /// Audio Scrubbing (⇧S, off by default): toggle scrub sound
    /// (`EditorModel.swift:135–145,255`).
    ToggleAudioScrubbing,
    /// Filmstrips (on by default): toggle the clip pictures
    /// (`EditorModel.swift:129–131`).
    ToggleFilmstrips,
    /// Zoom In (⌘=, =): zoom by 1.4 around the playhead
    /// (`EditorModel.zoom(by: 1.4)`, `EditorModel.swift:1585–1587`).
    ZoomIn,
    /// Zoom Out (⌘-, -): zoom by 1 / 1.4.
    ZoomOut,
    /// Zoom to Fit (⌘0, ⇧Z, \): fit the whole timeline in the view
    /// (`EditorModel.zoomToFit`, `EditorModel.swift:1589–1592`).
    ZoomToFit,
    /// Reveal in Media (⇧F): pick this library item in the Media panel, in
    /// its folder (`EditorModel.revealInMedia`, `EditorModel.swift:1699–1708`).
    RevealInMedia(AssetId),
    /// Add Marker found a marker already at the playhead: open its panel
    /// (`EditorModel.swift:1208–1210`).
    EditMarker(MarkerId),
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
    /// Whether the command can run on this editor right now — the
    /// original's enabled condition, evaluated with the shell's playhead
    /// and selection.
    pub enabled: fn(&crate::Editor, &CommandContext) -> bool,
    /// Runs the command. Errors surface in the status line; a command that
    /// changes nothing returns `Ok(CommandOutcome::none())`.
    pub run: fn(&mut crate::Editor, &CommandContext) -> Result<CommandOutcome, crate::EditorError>,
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

// ---- Enabled conditions (the original's `can*` and menu `.disabled(…)` checks)

fn enabled_always(_editor: &crate::Editor, _context: &CommandContext) -> bool {
    true
}

/// `canUndo` (`EditorModel.swift:952`): a step is on the undo stack.
fn enabled_undo(editor: &crate::Editor, _context: &CommandContext) -> bool {
    editor.history().can_undo()
}

/// `canRedo` (`EditorModel.swift:953`).
fn enabled_redo(editor: &crate::Editor, _context: &CommandContext) -> bool {
    editor.history().can_redo()
}

/// `selectionIsLinked` (`EditorModel.swift:2326–2328`): a selected clip has a
/// link partner; the Clip menu disables Detach Audio otherwise
/// (`EditroomApp.swift:277–278`).
fn enabled_detach_audio(editor: &crate::Editor, context: &CommandContext) -> bool {
    editor
        .project()
        .clips
        .iter()
        .any(|clip| context.selection.contains(&clip.id) && clip.link_id.is_some())
}

/// `canDuplicate` (`EditorModel.swift:2990,2783–2786`): `selectedForCopy` is
/// `unlocked(linked(selection))` — not empty when something selected (or its
/// partner) sits on an unlocked track. Disabled in the Clip menu otherwise
/// (`EditroomApp.swift:279–280`).
fn enabled_duplicate(editor: &crate::Editor, context: &CommandContext) -> bool {
    !selection_group(editor, &context.selection).is_empty()
}

/// `canFreezeFrame` (`EditorModel.swift:2992,2518–2521`): a selected,
/// unlocked video clip that is not a freeze frame is under the playhead
/// (snapped to the frame). Disabled in the Clip menu otherwise
/// (`EditroomApp.swift:281–282`).
fn enabled_freeze_frame(editor: &crate::Editor, context: &CommandContext) -> bool {
    freeze_target(editor, context).is_some()
}

/// `revealableAsset != nil` (`EditorModel.swift:1692–1695,301–302`): a
/// selected clip has a library item; the earliest clip by start wins.
fn enabled_reveal_in_media(editor: &crate::Editor, context: &CommandContext) -> bool {
    revealable_asset(editor, context).is_some()
}

/// `canDeleteSelected` (`EditorModel.swift:2993`) for the timeline: there is
/// a selected clip. Disabled in the Clip menu for Delete and Ripple Delete
/// otherwise (`EditroomApp.swift:304–307`).
fn enabled_delete(_editor: &crate::Editor, context: &CommandContext) -> bool {
    !context.selection.is_empty()
}

/// `canRippleTrim` (`EditorModel.swift:2188`): `rippleTrimRange(head: true)`
/// or `rippleTrimRange(head: false)` finds something to trim. The original
/// enables both Ripple Trim items with this one check
/// (`EditroomApp.swift:308–311`).
fn enabled_ripple_trim(editor: &crate::Editor, context: &CommandContext) -> bool {
    ripple_trim_range(editor, context, true).is_some()
        || ripple_trim_range(editor, context, false).is_some()
}

/// A clip under the playhead can be split: `splitAtPlayhead`'s targets
/// (`EditorModel.swift:2162–2169`): the selected clips under the playhead
/// and their links and unlocked partners, or — when none of the clips under
/// the playhead is selected — every unlocked clip under it.
fn enabled_split(editor: &crate::Editor, context: &CommandContext) -> bool {
    !split_targets(editor, context).is_empty()
}

/// `project.inPoint == nil && project.outPoint == nil` disables Clear In and
/// Out (`EditroomApp.swift:331–332`).
fn enabled_clear_in_out(editor: &crate::Editor, _context: &CommandContext) -> bool {
    let project = editor.project();
    project.in_point.is_some() || project.out_point.is_some()
}

/// `(model.project.markers ?? []).isEmpty` disables Clear All Markers
/// (`EditroomApp.swift:326–327`).
fn enabled_clear_markers(editor: &crate::Editor, _context: &CommandContext) -> bool {
    !editor.project().markers().is_empty()
}

// ---- Runs

/// File › New: the original makes a new tab (`EditorModel.newProject` →
/// `Workspace.shared.newTab()`, `EditorModel.swift:3141`); the shell owns
/// tabs and windows.
fn run_new(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::NewProject))
}

/// File › Open…: `EditorModel.openProject` (`EditorModel.swift:3169`) shows
/// the Open panel; `Editor::open` reads the file once the shell has a path.
fn run_open(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::OpenProject))
}

/// File › Save: with a file the project was opened from or last saved to,
/// writes it (`EditorModel.save` → `write(to:)`, `EditorModel.swift:3176`,
/// `Editor::save`); without one it asks where to save, as the original's
/// `saveAs()` (`EditorModel.swift:3182`).
fn run_save(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    match editor.project_path().map(Path::to_path_buf) {
        Some(path) => {
            editor.save(&path)?;
            Ok(CommandOutcome::none())
        }
        None => Ok(CommandOutcome::shell(ShellRequest::SaveAs)),
    }
}

/// File › Save As…: always asks for a path (`EditorModel.swift:3182`).
fn run_save_as(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::SaveAs))
}

/// File › Import Media…: `EditorModel.showImportPanel` (`EditorModel.swift:1598`).
fn run_import_media(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ImportMedia))
}

/// File › Export…: `model.showExport = true` (`EditroomApp.swift:263`).
fn run_export(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ShowExport))
}

/// File › Close: `Workspace.shared.closeActive()` (`ContentView.swift:213`).
fn run_close_tab(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::CloseTab))
}

/// Edit › Undo: `EditorModel.undo` (`EditorModel.swift:1035–1050`); one
/// step, `Editor::undo`.
fn run_undo(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.undo();
    Ok(CommandOutcome::none())
}

/// Edit › Redo: `EditorModel.redo` (`EditorModel.swift:1069–1081`).
fn run_redo(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.redo();
    Ok(CommandOutcome::none())
}

/// Play / Pause: `model.togglePlay()` (`EditorModel.swift:1281–1283`); the
/// shell owns the player.
fn run_play_pause(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::TogglePlay))
}

/// Back One Frame: `step(frames: -1)` → `seek(to: playhead - 1/fps)`
/// (`EditorModel.swift:1447–1449`), held at `max(0, snapFrame(t))`
/// (`EditorModel.swift:1375`).
fn run_step_back(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::playhead(step_playhead(editor, context, -1)))
}

/// Forward One Frame: `step(frames: 1)` (`EditorModel.swift:1447–1449`).
fn run_step_forward(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::playhead(step_playhead(editor, context, 1)))
}

/// Previous Edit: `jumpToEdit(forward: false)` (`EditorModel.swift:1451–1459`).
fn run_previous_edit(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome {
        playhead: jump_playhead(editor, context, false),
        shell: None,
    })
}

/// Next Edit: `jumpToEdit(forward: true)` (`EditorModel.swift:1451–1459`).
fn run_next_edit(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome {
        playhead: jump_playhead(editor, context, true),
        shell: None,
    })
}

/// Go to Start: `seek(to: 0)` (`ContentView.swift:223`).
fn run_go_to_start(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::playhead(0.0))
}

/// Go to End: `seek(to: model.project.duration)` (`ContentView.swift:224`),
/// held at `max(0, snapFrame(t))` like every seek (`EditorModel.swift:1375`).
fn run_go_to_end(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    let project = editor.project();
    Ok(CommandOutcome::playhead(seek_playhead(
        project,
        project.duration(),
    )))
}

/// Loop Playback: `model.loop.toggle()` (`ContentView.swift:225`).
fn run_loop(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ToggleLoop))
}

/// Full Screen Viewer: `model.toggleViewerFullScreen()` (`ContentView.swift:226`).
fn run_full_screen_viewer(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ToggleFullScreenViewer))
}

/// Select Tool: `model.tool = .move` (`ContentView.swift:227`).
fn run_select_tool(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::SelectTool))
}

/// Cut Tool: `model.tool = .cut` (`ContentView.swift:228`).
fn run_cut_tool(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::CutTool))
}

/// Snapping: `model.snapping.toggle()` (`ContentView.swift:252`).
fn run_snapping(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ToggleSnapping))
}

/// Sticky Edges: `model.sticky.toggle()` (`ContentView.swift:253`).
fn run_sticky(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ToggleStickyEdges))
}

/// Skimming: `model.skimming.toggle()` (`ContentView.swift:254`).
fn run_skimming(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ToggleSkimming))
}

/// Audio Scrubbing: `model.audioScrub.toggle()` (`ContentView.swift:255`).
fn run_audio_scrubbing(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ToggleAudioScrubbing))
}

/// Filmstrips: `model.thumbnails.toggle()` (`EditroomApp.swift:342`).
fn run_thumbnails(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ToggleFilmstrips))
}

/// Split at Playhead: `EditorModel.splitAtPlayhead` (`EditorModel.swift:2162–2169`)
/// → `Project.split(ids:at:)` (`Project.swift:914`). One undo step labelled
/// `Split at Playhead`; nothing under the playhead is no step at all.
fn run_split(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if split_targets(editor, context).is_empty() {
        return Ok(CommandOutcome::none());
    }
    let _ = editor.split_at(context.playhead, &context.selection)?;
    Ok(CommandOutcome::none())
}

/// Detach Audio: `unlink(ids: selection)` (`EditorModel.swift:2321–2324`,
/// `Project.swift:1289–1292`) — clears the link so the video and its sound
/// move apart. `editroom-project` has no unlink yet.
fn run_detach_audio(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Err(EditorError::Unimplemented(
        "commands: detachAudio: the project crate has no unlink",
    ))
}

/// Duplicate: copies the selection (and links) right after it
/// (`EditorModel.swift:2862–2887`). `editroom-project` has no copy yet.
fn run_duplicate(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Err(EditorError::Unimplemented(
        "commands: duplicate: the project crate has no copy",
    ))
}

/// Freeze Frame: splits at the playhead and holds the frame, shifting what
/// follows (`EditorModel.swift:2523–2545`). `editroom-project` has no freeze
/// frame yet.
fn run_freeze_frame(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Err(EditorError::Unimplemented(
        "commands: freezeFrame: the project crate has no freeze frame",
    ))
}

/// Reveal in Media: the selected clip's library item is picked in the Media
/// panel (`EditorModel.revealInMedia`, `EditorModel.swift:1699–1708`).
fn run_reveal_in_media(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    match revealable_asset(editor, context) {
        Some(asset) => Ok(CommandOutcome::shell(ShellRequest::RevealInMedia(asset))),
        None => Ok(CommandOutcome::none()),
    }
}

/// Delete: `deleteSelection(ripple: false)` (`EditorModel.swift:2154–2160`)
/// → `Project.remove(ids:ripple:)` (`Project.swift:939`), linked partners
/// included and locked tracks left alone; one undo step labelled `Delete`.
fn run_delete(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if !context.selection.is_empty() {
        editor.delete(&context.selection, false)?;
    }
    Ok(CommandOutcome::none())
}

/// Ripple Delete: `deleteSelection(ripple: true)`
/// (`EditorModel.swift:2154–2160`); one undo step labelled `Ripple Delete`.
fn run_ripple_delete(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if !context.selection.is_empty() {
        editor.delete(&context.selection, true)?;
    }
    Ok(CommandOutcome::none())
}

/// Ripple Trim Start to Playhead: `rippleTrim(head: true)`
/// (`EditorModel.swift:2175–2186`) removes from the nearest edit before the
/// playhead up to the playhead on the tracks involved and closes the gap,
/// then `seek(to: a)` — the playhead lands on the new edit. Neede
/// `Project.rippleRemove` (`Project.swift:953`), which `editroom-project`
/// does not have yet.
fn run_ripple_trim_start(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Err(EditorError::Unimplemented(
        "commands: rippleTrimStart: the project crate has no ripple remove",
    ))
}

/// Ripple Trim End to Playhead: `rippleTrim(head: false)`
/// (`EditorModel.swift:2175–2186`); the playhead stays put.
fn run_ripple_trim_end(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Err(EditorError::Unimplemented(
        "commands: rippleTrimEnd: the project crate has no ripple remove",
    ))
}

/// Add Text: `addAtPlayhead(.text)` (`EditorModel.swift:2127–2143`,
/// `ContentView.swift:244`) puts a title clip at the first free spot from
/// the playhead. `editroom-project` has no clip insertion yet.
fn run_add_text(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Err(EditorError::Unimplemented(
        "commands: addText: the project crate has no text clip",
    ))
}

/// Add Marker: `addMarker` (`EditorModel.swift:1206–1214`) — at the nearest
/// frame, named `Marker N`; when a marker already sits within half a frame
/// of the playhead, open that marker's panel instead.
fn run_add_marker(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    let project = editor.project();
    let t = snap_frame(project.fps, context.playhead);
    let half_frame = half_frame(project.fps);
    if let Some(existing) = project
        .markers()
        .iter()
        .find(|marker| (marker.time - t).abs() < half_frame)
    {
        return Ok(CommandOutcome::shell(ShellRequest::EditMarker(existing.id)));
    }
    if !project.fps.is_finite() || project.fps <= 0.0 {
        // `Project::add_marker` snaps again through `Project::snap_frame`,
        // which has no guard for a zero frame rate: record the marker at the
        // un-snapped playhead directly, still as one undo step.
        let before = editor.project.clone();
        let name = format!("Marker {}", before.markers().len() + 1);
        editor
            .project
            .markers
            .get_or_insert_with(Vec::new)
            .push(Marker::new(t, name));
        record_step(editor, before, LABEL_ADD_MARKER);
        return Ok(CommandOutcome::none());
    }
    editor.add_marker(t, "")?;
    Ok(CommandOutcome::none())
}

/// Clear All Markers: `clearMarkers` (`EditorModel.swift:1254–1258`) removes
/// every marker as one undo step; removing the last empties the list.
fn run_clear_markers(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if editor.project().markers().is_empty() {
        return Ok(CommandOutcome::none());
    }
    let before = editor.project.clone();
    editor.project.markers = None;
    record_step(editor, before, LABEL_CLEAR_MARKERS);
    Ok(CommandOutcome::none())
}

/// Set In: `setInPoint` (`EditorModel.swift:1260–1266`) — the playhead to
/// the nearest frame, clearing an out point at or before it; one undo step
/// labelled `Set In` (`Editor::set_in_point`).
fn run_set_in(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.set_in_point(Some(context.playhead));
    Ok(CommandOutcome::none())
}

/// Set Out: `setOutPoint` (`EditorModel.swift:1268–1274`); one undo step
/// labelled `Set Out` (`Editor::set_out_point`).
fn run_set_out(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.set_out_point(Some(context.playhead));
    Ok(CommandOutcome::none())
}

/// Clear In and Out: `clearRange` (`EditorModel.swift:1276–1279`) — one
/// `mutate`, so one undo step for both; labelled `Clear In and Out`.
fn run_clear_in_out(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    let project = editor.project();
    if project.in_point.is_none() && project.out_point.is_none() {
        return Ok(CommandOutcome::none());
    }
    let before = editor.project.clone();
    editor.project.in_point = None;
    editor.project.out_point = None;
    record_step(editor, before, LABEL_CLEAR_IN_OUT);
    Ok(CommandOutcome::none())
}

/// Zoom In: `model.zoom(by: 1.4)` (`ContentView.swift:249`,
/// `EditorModel.swift:1585–1587`) — around the playhead, within the zoom
/// range; the view's zoom is the shell's.
fn run_zoom_in(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ZoomIn))
}

/// Zoom Out: `model.zoom(by: 1 / 1.4)` (`ContentView.swift:250`).
fn run_zoom_out(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ZoomOut))
}

/// Zoom to Fit: `model.zoomToFit()` (`ContentView.swift:251`,
/// `EditorModel.swift:1589–1592`).
fn run_zoom_to_fit(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::ZoomToFit))
}

// ---- Helpers

const LABEL_CLEAR_MARKERS: &str = "Clear All Markers";
const LABEL_CLEAR_IN_OUT: &str = "Clear In and Out";
const LABEL_ADD_MARKER: &str = "Add Marker";

/// Records a change made directly on `editor.project` as one undo step,
/// with the same bookkeeping as `Editor`'s own edits (`document.rs`,
/// `changed_since`): the state before the change goes on the undo stack,
/// the document becomes dirty and the revision moves. Used only by
/// `clearInOut` and `clearMarkers`, which the `Editor` has no method for
/// yet.
fn record_step(editor: &mut crate::Editor, before: Project, label: &str) {
    if editor.project == before {
        return;
    }
    editor.history.push(&before, label);
    editor.dirty = true;
    editor.revision += 1;
}

/// The clips a selection really means: them, their linked partners, less
/// anything on a locked track (original `Project.unlocked(Project.linked(ids))`,
/// `Project.swift:685–689,718–722`), in document order.
fn selection_group(editor: &crate::Editor, selection: &[ClipId]) -> Vec<ClipId> {
    let project = editor.project();
    unlocked_clip_ids(project, &linked_clip_ids(project, selection))
}

/// Expands clip ids to include everything sharing their link group
/// (`Project.linked`, `Project.swift:718–722`), in document order and
/// without duplicates — the same rule the timeline snapshot uses
/// (`interaction::selectable_group`), over the project's clips.
fn linked_clip_ids(project: &Project, ids: &[ClipId]) -> Vec<ClipId> {
    linked_in_order(
        project.clips.iter().map(|clip| (clip.id, clip.link_id)),
        ids,
    )
}

/// The clips on unlocked tracks among `ids` (`Project.unlocked`,
/// `Project.swift:685–689`), in document order and without duplicates.
fn unlocked_clip_ids(project: &Project, ids: &[ClipId]) -> Vec<ClipId> {
    unlocked_in_order(
        project.clips.iter().map(|clip| (clip.id, clip.track_id)),
        |track| project.is_locked(track),
        ids,
    )
}

/// The clip Freeze Frame would hold (`EditorModel.swift:2518–2521`): the
/// first selected, unlocked video clip under the snapped playhead that is
/// not already a freeze frame.
fn freeze_target(editor: &crate::Editor, context: &CommandContext) -> Option<ClipId> {
    let project = editor.project();
    let t = snap_frame(project.fps, context.playhead);
    project
        .clips
        .iter()
        .find(|clip| {
            context.selection.contains(&clip.id)
                && clip.kind == ClipKind::Video
                && !is_freeze(clip)
                && !project.is_locked(clip.track_id)
                && t >= clip.start
                && t < clip.end()
        })
        .map(|clip| clip.id)
}

/// The library item Reveal in Media picks (`EditorModel.revealableAsset`,
/// `EditorModel.swift:1692–1695`): the earliest selected clip by start that
/// has a library item.
fn revealable_asset(editor: &crate::Editor, context: &CommandContext) -> Option<AssetId> {
    let project = editor.project();
    let mut selected: Vec<_> = project
        .clips
        .iter()
        .filter(|clip| context.selection.contains(&clip.id))
        .collect();
    selected.sort_by(|a, b| a.start.total_cmp(&b.start));
    selected
        .into_iter()
        .filter_map(|clip| clip.asset_id)
        .find(|id| project.asset(*id).is_some())
}

/// What Split at Playhead will actually split (`EditorModel.splitAtPlayhead`,
/// `EditorModel.swift:2162–2169`, and `Project.split_at_playhead` /
/// `Project.split_ids`): the clips under the playhead, the selected ones
/// among them when any is selected, expanded to links and dropped on locked
/// tracks, then only the clips the splitter accepts — not playing through a
/// speed ramp and more than half a frame from `t` at both ends. `enabled_split`
/// and `run_split` both read this one function, so the menu can never offer a
/// split that runs and does nothing.
fn split_targets(editor: &crate::Editor, context: &CommandContext) -> Vec<ClipId> {
    let project = editor.project();
    if !project.fps.is_finite() || project.fps <= 0.0 {
        // `Project.split_ids` works out its half-frame window as `0.5 / fps`
        // (infinite or NaN without a frame rate) and splits nothing, so the
        // command must not claim it can either.
        return Vec::new();
    }
    let t = context.playhead;
    let under: Vec<ClipId> = project
        .clips
        .iter()
        .filter(|clip| clip.start < t && clip.end() > t)
        .map(|clip| clip.id)
        .collect();
    let selected: Vec<ClipId> = under
        .iter()
        .copied()
        .filter(|id| context.selection.contains(id))
        .collect();
    let chosen = if selected.is_empty() { under } else { selected };
    let half = half_frame(project.fps);
    unlocked_clip_ids(project, &linked_clip_ids(project, &chosen))
        .into_iter()
        .filter(|id| {
            project.clip(*id).is_some_and(|clip| {
                !clip_is_ramped(clip) && t > clip.start + half && t < clip.end() - half
            })
        })
        .collect()
}

/// Whether the clip plays through a speed ramp (`Clip.isRamped`,
/// `Project.swift`: the ramp lives in the clip's unmodelled `other` fields;
/// `null` or absent means no ramp). Mirrors `editroom_project`'s rule over
/// the project's public fields; `Project.split_at_playhead` leaves ramped
/// clips unsplit this phase.
fn clip_is_ramped(clip: &editroom_project::Clip) -> bool {
    match clip.other.get("ramp") {
        None => false,
        Some(value) => !value.is_null(),
    }
}

/// `rippleTrimRange(head:)` (`EditorModel.swift:2190–2208`): the stretch
/// `[a, b]` Ripple Trim removes on `tracks` — the nearest edit from the
/// playhead on the unlocked clips under it, on the selected clips' tracks
/// (and their linked partners') when any clip under the playhead is
/// selected, otherwise on every track — and the tracks that may change.
/// `None` when nothing is under the playhead or the stretch is shorter than
/// half a frame.
fn ripple_trim_range(
    editor: &crate::Editor,
    context: &CommandContext,
    head: bool,
) -> Option<(f64, f64, Vec<TrackId>)> {
    let project = editor.project();
    let t = context.playhead;
    let under: Vec<_> = project
        .clips
        .iter()
        .filter(|clip| clip.start < t && clip.end() > t && !project.is_locked(clip.track_id))
        .collect();
    let selected: Vec<_> = under
        .iter()
        .copied()
        .filter(|clip| context.selection.contains(&clip.id))
        .collect();
    let tracks: HashSet<TrackId> = if selected.is_empty() {
        project
            .video_tracks
            .iter()
            .chain(&project.audio_tracks)
            .map(|track| track.id)
            .collect()
    } else {
        let ids: Vec<ClipId> = selected.iter().map(|clip| clip.id).collect();
        let linked = linked_clip_ids(project, &ids);
        project
            .clips
            .iter()
            .filter(|clip| linked.contains(&clip.id))
            .map(|clip| clip.track_id)
            .collect()
    };
    let edges: Vec<_> = under
        .iter()
        .copied()
        .filter(|clip| tracks.contains(&clip.track_id))
        .collect();
    if edges.is_empty() {
        return None;
    }
    let (a, b) = if head {
        let a = edges
            .iter()
            .map(|clip| clip.start)
            .fold(f64::NEG_INFINITY, f64::max);
        (a, t)
    } else {
        let b = edges
            .iter()
            .map(|clip| clip.end())
            .fold(f64::INFINITY, f64::min);
        (t, b)
    };
    if b <= a || b - a < half_frame(project.fps) {
        return None;
    }
    let unlocked_tracks: Vec<TrackId> = tracks
        .into_iter()
        .filter(|track| !project.is_locked(*track))
        .collect();
    Some((a, b, unlocked_tracks))
}

/// `seek(to:)` (`EditorModel.swift:1366–1398`): the playhead is held at
/// `max(0, snapFrame(t))` wherever a command moves it.
fn seek_playhead(project: &Project, t: f64) -> f64 {
    snap_frame(project.fps, t).max(0.0)
}

/// `step(frames:)` (`EditorModel.swift:1447–1449`) → `seek(to:)`
/// (`EditorModel.swift:1375`): `max(0, snapFrame(playhead + frames / fps))`.
/// With no usable frame rate the step is zero frames and nothing snaps.
fn step_playhead(editor: &crate::Editor, context: &CommandContext, frames: i32) -> f64 {
    let project = editor.project();
    let t = if project.fps.is_finite() && project.fps > 0.0 {
        context.playhead + f64::from(frames) / project.fps
    } else {
        context.playhead
    };
    seek_playhead(project, t)
}

/// `jumpToEdit(forward:)` (`EditorModel.swift:1451–1459`): the first edit
/// point more than half a frame after the playhead (or the last one before
/// it, going back), moved to `seek(to:)` — snapped to the frame grid and
/// clamped at zero; `None` when there is none, leaving the playhead alone.
fn jump_playhead(editor: &crate::Editor, context: &CommandContext, forward: bool) -> Option<f64> {
    let project = editor.project();
    let points = edit_points(&editor.timeline_snapshot());
    let eps = half_frame(project.fps);
    let found = if forward {
        points.into_iter().find(|t| *t > context.playhead + eps)
    } else {
        points
            .into_iter()
            .rev()
            .find(|t| *t < context.playhead - eps)
    };
    found.map(|t| seek_playhead(project, t))
}

macro_rules! command {
    ($id:literal, $title:literal, $menu:expr, [$($key:literal),* $(,)?], $enabled:ident, $run:ident) => {
        CommandSpec {
            id: CommandId($id),
            title: $title,
            menu: $menu,
            shortcuts: &[$($key),*],
            enabled: $enabled,
            run: $run,
        }
    };
}

/// GPUI's `delete` is the forward-delete key (⌦); `backspace` is ⌫.
static TABLE: &[CommandSpec] = &[
    // File (`CommandGroup(replacing: .newItem)`, `EditroomApp.swift:247–267`)
    command!(
        "new",
        "New",
        MenuLocation::File,
        ["cmd-n", "cmd-t"],
        enabled_always,
        run_new
    ),
    command!(
        "open",
        "Open…",
        MenuLocation::File,
        ["cmd-o"],
        enabled_always,
        run_open
    ),
    command!(
        "save",
        "Save",
        MenuLocation::File,
        ["cmd-s"],
        enabled_always,
        run_save
    ),
    command!(
        "saveAs",
        "Save As…",
        MenuLocation::File,
        ["shift-cmd-s"],
        enabled_always,
        run_save_as
    ),
    command!(
        "importMedia",
        "Import Media…",
        MenuLocation::File,
        ["cmd-i"],
        enabled_always,
        run_import_media
    ),
    command!(
        "export",
        "Export…",
        MenuLocation::File,
        ["cmd-e"],
        enabled_always,
        run_export
    ),
    command!(
        "closeTab",
        "Close",
        MenuLocation::File,
        ["cmd-w"],
        enabled_always,
        run_close_tab
    ),
    // Edit (`CommandGroup(replacing: .undoRedo)`, `EditroomApp.swift:268–271`)
    command!(
        "undo",
        "Undo",
        MenuLocation::Edit,
        ["cmd-z"],
        enabled_undo,
        run_undo
    ),
    command!(
        "redo",
        "Redo",
        MenuLocation::Edit,
        ["shift-cmd-z"],
        enabled_redo,
        run_redo
    ),
    // The transport under the viewer (keys only in the original: `inMenu` is
    // false for all of these, `Shortcuts.swift:190–195`)
    command!(
        "playPause",
        "Play / Pause",
        MenuLocation::Playback,
        ["space"],
        enabled_always,
        run_play_pause
    ),
    command!(
        "stepBack",
        "Back One Frame",
        MenuLocation::Playback,
        ["left"],
        enabled_always,
        run_step_back
    ),
    command!(
        "stepForward",
        "Forward One Frame",
        MenuLocation::Playback,
        ["right"],
        enabled_always,
        run_step_forward
    ),
    command!(
        "previousEdit",
        "Previous Edit",
        MenuLocation::Playback,
        ["up", "shift-left"],
        enabled_always,
        run_previous_edit
    ),
    command!(
        "nextEdit",
        "Next Edit",
        MenuLocation::Playback,
        ["down", "shift-right"],
        enabled_always,
        run_next_edit
    ),
    command!(
        "goToStart",
        "Go to Start",
        MenuLocation::Playback,
        ["home"],
        enabled_always,
        run_go_to_start
    ),
    command!(
        "goToEnd",
        "Go to End",
        MenuLocation::Playback,
        ["end"],
        enabled_always,
        run_go_to_end
    ),
    command!(
        "loop",
        "Loop Playback",
        MenuLocation::Playback,
        ["l"],
        enabled_always,
        run_loop
    ),
    command!(
        "fullScreenViewer",
        "Full Screen Viewer",
        MenuLocation::Playback,
        ["f"],
        enabled_always,
        run_full_screen_viewer
    ),
    // The timeline toolbar's tools and toggles (`TimelinePanel.swift:38–65`):
    // Select, Cut, then the toggles in the toolbar's order — Strip, Snap,
    // Sticky, Skim, Audio.
    command!(
        "selectTool",
        "Select Tool",
        MenuLocation::Timeline,
        ["v", "a"],
        enabled_always,
        run_select_tool
    ),
    command!(
        "cutTool",
        "Cut Tool",
        MenuLocation::Timeline,
        ["c"],
        enabled_always,
        run_cut_tool
    ),
    command!(
        "thumbnails",
        "Filmstrips",
        MenuLocation::Timeline,
        [],
        enabled_always,
        run_thumbnails
    ),
    command!(
        "snapping",
        "Snapping",
        MenuLocation::Timeline,
        ["s"],
        enabled_always,
        run_snapping
    ),
    command!(
        "sticky",
        "Sticky Edges",
        MenuLocation::Timeline,
        ["r"],
        enabled_always,
        run_sticky
    ),
    command!(
        "skimming",
        "Skimming",
        MenuLocation::Timeline,
        ["k"],
        enabled_always,
        run_skimming
    ),
    command!(
        "audioScrubbing",
        "Audio Scrubbing",
        MenuLocation::Timeline,
        ["shift-s"],
        enabled_always,
        run_audio_scrubbing
    ),
    // The Clip menu (`CommandMenu("Clip")`, `EditroomApp.swift:272–321`)
    command!(
        "split",
        "Split at Playhead",
        MenuLocation::Clip,
        ["cmd-k"],
        enabled_split,
        run_split
    ),
    command!(
        "detachAudio",
        "Detach Audio",
        MenuLocation::Clip,
        ["shift-cmd-l"],
        enabled_detach_audio,
        run_detach_audio
    ),
    command!(
        "duplicate",
        "Duplicate",
        MenuLocation::Clip,
        ["shift-cmd-d"],
        enabled_duplicate,
        run_duplicate
    ),
    command!(
        "freezeFrame",
        "Freeze Frame",
        MenuLocation::Clip,
        ["alt-f"],
        enabled_freeze_frame,
        run_freeze_frame
    ),
    command!(
        "revealInMedia",
        "Reveal in Media",
        MenuLocation::Clip,
        ["shift-f"],
        enabled_reveal_in_media,
        run_reveal_in_media
    ),
    command!(
        "delete",
        "Delete",
        MenuLocation::Clip,
        ["backspace", "delete"],
        enabled_delete,
        run_delete
    ),
    command!(
        "rippleDelete",
        "Ripple Delete",
        MenuLocation::Clip,
        ["shift-backspace", "shift-delete"],
        enabled_delete,
        run_ripple_delete
    ),
    command!(
        "rippleTrimStart",
        "Ripple Trim Start to Playhead",
        MenuLocation::Clip,
        ["q"],
        enabled_ripple_trim,
        run_ripple_trim_start
    ),
    command!(
        "rippleTrimEnd",
        "Ripple Trim End to Playhead",
        MenuLocation::Clip,
        ["w"],
        enabled_ripple_trim,
        run_ripple_trim_end
    ),
    command!(
        "addText",
        "Add Text",
        MenuLocation::Clip,
        ["ctrl-t"],
        enabled_always,
        run_add_text
    ),
    // The Mark menu (`CommandMenu("Mark")`, `EditroomApp.swift:324–333`)
    command!(
        "addMarker",
        "Add Marker",
        MenuLocation::Marker,
        ["m"],
        enabled_always,
        run_add_marker
    ),
    command!(
        "clearMarkers",
        "Clear All Markers",
        MenuLocation::Marker,
        [],
        enabled_clear_markers,
        run_clear_markers
    ),
    command!(
        "setIn",
        "Set In",
        MenuLocation::Marker,
        ["i"],
        enabled_always,
        run_set_in
    ),
    command!(
        "setOut",
        "Set Out",
        MenuLocation::Marker,
        ["o"],
        enabled_always,
        run_set_out
    ),
    command!(
        "clearInOut",
        "Clear In and Out",
        MenuLocation::Marker,
        ["shift-x"],
        enabled_clear_in_out,
        run_clear_in_out
    ),
    // The View menu (`CommandGroup(after: .toolbar)`, `EditroomApp.swift:334–347`).
    // `+` is shift-= on a US keyboard.
    command!(
        "zoomIn",
        "Zoom In",
        MenuLocation::View,
        ["cmd-=", "=", "shift-="],
        enabled_always,
        run_zoom_in
    ),
    command!(
        "zoomOut",
        "Zoom Out",
        MenuLocation::View,
        ["cmd--", "-"],
        enabled_always,
        run_zoom_out
    ),
    command!(
        "zoomToFit",
        "Zoom to Fit",
        MenuLocation::View,
        ["cmd-0", "shift-z", "\\"],
        enabled_always,
        run_zoom_to_fit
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
        const NAMED_KEYS: [&str; 16] = [
            "space",
            "backspace",
            "delete",
            "left",
            "right",
            "up",
            "down",
            "home",
            "end",
            "return",
            "tab",
            "escape",
            "pageup",
            "pagedown",
            "enter",
            "insert",
        ];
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
            let mut seen = HashSet::new();
            for modifier in modifiers {
                assert!(seen.insert(*modifier), "{shortcut}: {modifier} twice");
            }
            if key != [""] {
                let key = key[0];
                assert!(
                    NAMED_KEYS.contains(&key.to_ascii_lowercase().as_str())
                        || (key.chars().count() == 1 && !key.chars().next().unwrap().is_control()),
                    "{shortcut}: {key} is neither a named key nor one character"
                );
            }
        }
        assert!(all_shortcuts().any(|shortcut| shortcut == "cmd--"));
    }

    #[test]
    fn no_two_commands_share_a_shortcut() {
        // The original's `ShortcutStore.action(for:)` returns the first
        // `ShortcutAction` whose combos contain the key (`Shortcuts.swift:288–290`);
        // none of the defaults collide, so the table must not either.
        let mut owners: Vec<(&str, &str)> = Vec::new();
        for spec in commands() {
            for shortcut in spec.shortcuts {
                owners.push((shortcut, spec.id.0));
            }
        }
        owners.sort();
        for pair in owners.windows(2) {
            assert_ne!(
                pair[0].0, pair[1].0,
                "{} is on both {} and {}",
                pair[0].0, pair[0].1, pair[1].1
            );
        }
    }

    #[test]
    fn menus_keep_the_originals_order() {
        let ids_in = |menu: MenuLocation| -> Vec<&'static str> {
            commands()
                .iter()
                .filter(|spec| spec.menu == menu)
                .map(|spec| spec.id.0)
                .collect()
        };
        // EditroomApp.swift:247–267 (File), 268–271 (Edit), 272–321 (Clip),
        // 324–333 (Mark), 334–347 (View); TimelinePanel.swift:38–65; the
        // ShortcutAction order for the transport.
        assert_eq!(
            ids_in(MenuLocation::File),
            [
                "new",
                "open",
                "save",
                "saveAs",
                "importMedia",
                "export",
                "closeTab"
            ]
        );
        assert_eq!(ids_in(MenuLocation::Edit), ["undo", "redo"]);
        assert_eq!(
            ids_in(MenuLocation::Clip),
            [
                "split",
                "detachAudio",
                "duplicate",
                "freezeFrame",
                "revealInMedia",
                "delete",
                "rippleDelete",
                "rippleTrimStart",
                "rippleTrimEnd",
                "addText"
            ]
        );
        assert_eq!(
            ids_in(MenuLocation::Marker),
            ["addMarker", "clearMarkers", "setIn", "setOut", "clearInOut"]
        );
        assert_eq!(
            ids_in(MenuLocation::View),
            ["zoomIn", "zoomOut", "zoomToFit"]
        );
        assert_eq!(
            ids_in(MenuLocation::Timeline),
            [
                "selectTool",
                "cutTool",
                "thumbnails",
                "snapping",
                "sticky",
                "skimming",
                "audioScrubbing"
            ],
            "the toolbar's order: Select, Cut, Strip, Snap, Sticky, Skim, Audio"
        );
        assert_eq!(
            ids_in(MenuLocation::Playback),
            [
                "playPause",
                "stepBack",
                "stepForward",
                "previousEdit",
                "nextEdit",
                "goToStart",
                "goToEnd",
                "loop",
                "fullScreenViewer"
            ]
        );
        assert!(ids_in(MenuLocation::None).is_empty());
    }

    #[test]
    fn defaults_follow_the_original() {
        let shortcut = |id: &'static str| -> Vec<&'static str> {
            find(CommandId(id))
                .unwrap_or_else(|| panic!("{id} is in the table"))
                .shortcuts
                .to_vec()
        };
        assert_eq!(shortcut("new"), ["cmd-n", "cmd-t"]);
        assert_eq!(shortcut("split"), ["cmd-k"]);
        assert_eq!(shortcut("redo"), ["shift-cmd-z"]);
        assert_eq!(shortcut("delete"), ["backspace", "delete"]);
        assert_eq!(
            shortcut("rippleDelete"),
            ["shift-backspace", "shift-delete"]
        );
        assert_eq!(shortcut("zoomToFit"), ["cmd-0", "shift-z", "\\"]);
        assert_eq!(shortcut("zoomIn"), ["cmd-=", "=", "shift-="]);
        assert_eq!(shortcut("previousEdit"), ["up", "shift-left"]);
        assert_eq!(shortcut("nextEdit"), ["down", "shift-right"]);
        assert_eq!(shortcut("selectTool"), ["v", "a"]);
        assert_eq!(shortcut("thumbnails"), Vec::<&str>::new());
        assert_eq!(shortcut("clearMarkers"), Vec::<&str>::new());
        assert_eq!(
            find(CommandId("split")).map(|spec| spec.menu),
            Some(MenuLocation::Clip)
        );
        assert_eq!(
            find(CommandId("addMarker")).map(|spec| spec.title),
            Some("Add Marker")
        );
        assert_eq!(
            find(CommandId("rippleTrimStart")).map(|spec| spec.title),
            Some("Ripple Trim Start to Playhead")
        );
        assert_eq!(
            find(CommandId("audioScrubbing")).map(|spec| spec.title),
            Some("Audio Scrubbing")
        );
        assert!(find(CommandId("nope")).is_none());
    }

    #[test]
    fn all_shortcuts_are_unique_and_complete() {
        let all: Vec<&str> = all_shortcuts().collect();
        let total = all.len();
        let unique: HashSet<&str> = all.into_iter().collect();
        assert_eq!(unique.len(), total);
        let expected: usize = commands().iter().map(|spec| spec.shortcuts.len()).sum();
        assert_eq!(unique.len(), expected);
    }
}
