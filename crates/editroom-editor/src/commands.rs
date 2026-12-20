//! The command table: everything the original gives a keyboard shortcut or a
//! menu item to, with its title, where it lives in the UI and its default
//! keys.
//!
//! - [`commands()`] is one static table. An id is the original's
//!   `ShortcutAction.rawValue` (`App/Shortcuts.swift:106`), so a shortcuts
//!   file saved by the original maps onto it key for key — plus the menu
//!   items the original has without a `ShortcutAction` (Even Out Audio
//!   Levels, Match Sequence to Clip, Close All Gaps, Add Solid, Add Video /
//!   Audio Track, Captions, Clear All Markers, Filmstrips), which carry an
//!   id of their own.
//! - [`CommandSpec::shortcuts`] are GPUI keystroke strings
//!   (`gpui::Keystroke::parse` syntax: `cmd-k`, `shift-cmd-z`, `space`,
//!   `backspace`, `delete`, `left`, `home`, `\`), the original's defaults in
//!   the original's order (`ShortcutAction.defaults`, `Shortcuts.swift:198`).
//!   `cmd-` is written as macOS spells it; on another platform the shell
//!   binds `ctrl-` in its place. A person's own keys replace the defaults
//!   (the original's `ShortcutStore`); that store lives with the shell.
//! - [`CommandSpec::menu`] is where the command shows: a menu-bar menu
//!   (`File`, `Edit`, `Clip`, `Marker`, `View` — the original's menus, with
//!   `Mark` spelled `Marker`), the tabs (`Tabs`: Show Previous / Next Tab), a
//!   toolbar (`Timeline`: the timeline toolbar's tool and toggle buttons;
//!   `Playback`: the transport controls under the viewer), or `None` for
//!   keys only. Entries sharing a menu keep the original's order; dividers
//!   are the shell's business.
//! - [`CommandSpec::enabled`] is evaluated on the editor thread before a
//!   menu opens or a key runs, with the [`CommandContext`] the document does
//!   not know (the playhead, the selection, the pointer); [`CommandSpec::run`]
//!   performs the command on the editor thread and is one undo step when it
//!   edits. Anything the shell has to do afterwards — move the playhead, ask
//!   for a file, toggle the player or a mode, zoom, switch tabs — comes back
//!   as a [`CommandOutcome`] / [`ShellRequest`], never as a side effect on
//!   the editor.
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
//! | id | title | menu | keys |
//! | --- | --- | --- | --- |
//! | `new` | New | File | ⌘N, ⌘T |
//! | `open` | Open… | File | ⌘O |
//! | `save` | Save | File | ⌘S |
//! | `saveAs` | Save As… | File | ⇧⌘S |
//! | `importMedia` | Import Media… | File | ⌘I |
//! | `export` | Export… | File | ⌘E |
//! | `closeTab` | Close | File | ⌘W |
//! | `previousTab` | Show Previous Tab | Tabs | ⇧⌘[ |
//! | `nextTab` | Show Next Tab | Tabs | ⇧⌘] |
//! | `undo` | Undo | Edit | ⌘Z |
//! | `redo` | Redo | Edit | ⇧⌘Z |
//! | `playPause` | Play / Pause | Playback | Space |
//! | `stepBack` | Back One Frame | Playback | ← |
//! | `stepForward` | Forward One Frame | Playback | → |
//! | `previousEdit` | Previous Edit | Playback | ↑, ⇧← |
//! | `nextEdit` | Next Edit | Playback | ↓, ⇧→ |
//! | `goToStart` | Go to Start | Playback | Home |
//! | `goToEnd` | Go to End | Playback | End |
//! | `loop` | Loop Playback | Playback | L |
//! | `fullScreenViewer` | Full Screen Viewer | Playback | F |
//! | `selectTool` | Select Tool | Timeline | V, A |
//! | `cutTool` | Cut Tool | Timeline | C |
//! | `thumbnails` | Filmstrips | Timeline | — |
//! | `snapping` | Snapping | Timeline | S |
//! | `sticky` | Sticky Edges | Timeline | R |
//! | `skimming` | Skimming | Timeline | K |
//! | `audioScrubbing` | Audio Scrubbing | Timeline | ⇧S |
//! | `split` | Split at Playhead | Clip | ⌘K |
//! | `addDissolve` | Add Dissolve | Clip | ⌘D |
//! | `evenOutLevels` | Even Out Audio Levels | Clip | — |
//! | `cutToBeat` | Cut to Beat | Clip | — |
//! | `detachAudio` | Detach Audio | Clip | ⇧⌘L |
//! | `duplicate` | Duplicate | Clip | ⇧⌘D |
//! | `freezeFrame` | Freeze Frame | Clip | ⌥F |
//! | `reverse` | Reverse | Clip | ⌥R |
//! | `copyProperties` | Copy Properties | Clip | ⌥⌘C |
//! | `pasteProperties` | Paste Properties | Clip | ⌥⌘V |
//! | `copyGrade` | Copy Grade | Clip | ⇧⌘C |
//! | `pasteGrade` | Paste Grade | Clip | ⇧⌘V |
//! | `matchSequence` | Match Sequence to Clip | Clip | — |
//! | `revealInMedia` | Reveal in Media | Clip | ⇧F |
//! | `delete` | Delete | Clip | ⌫, ⌦ |
//! | `rippleDelete` | Ripple Delete | Clip | ⇧⌫, ⇧⌦ |
//! | `rippleTrimStart` | Ripple Trim Start to Playhead | Clip | Q |
//! | `rippleTrimEnd` | Ripple Trim End to Playhead | Clip | W |
//! | `closeAllGaps` | Close All Gaps | Clip | — |
//! | `addText` | Add Text | Clip | ⌃T |
//! | `addSolid` | Add Solid | Clip | — |
//! | `captions` | Add Captions / Remove Captions | Clip | — |
//! | `addVideoTrack` | Add Video Track | Clip | — |
//! | `addAudioTrack` | Add Audio Track | Clip | — |
//! | `addMarker` | Add Marker | Marker | M |
//! | `clearMarkers` | Clear All Markers | Marker | — |
//! | `setIn` | Set In | Marker | I |
//! | `setOut` | Set Out | Marker | O |
//! | `clearInOut` | Clear In and Out | Marker | ⇧X |
//! | `zoomIn` | Zoom In | View | ⌘=, =, ⇧= |
//! | `zoomOut` | Zoom Out | View | ⌘-, - |
//! | `zoomToFit` | Zoom to Fit | View | ⌘0, ⇧Z, \ |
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
//! - **`captions`**: the original's menu title is dynamic (`Add Captions` /
//!   `Remove Captions`); the static title here is `Add Captions` and `run`
//!   toggles like `EditorModel.captionsFromMenu`. Transcript work belongs to
//!   the analysis service; this command only marks/removes the clips.
//! - **`evenOutLevels`** reads the waveforms already cached in the editor;
//!   clips without a waveform yet are left alone, as in the original.
//! - **`previousTab` / `nextTab`** carry a [`TabStep`] in the outcome — the
//!   shell owns tabs, and the original disables them with fewer than two.
//! - **`cutToBeat`** is this port's own command (the original only finds
//!   beats for Magic, `MediaAnalyzer.music`): it asks the shell to detect the
//!   beats of the selected clips' sound and cut them there through
//!   [`Editor::cut_to_beats`](crate::Editor::cut_to_beats), one undo step.

use std::path::Path;

use editroom_project::{AssetId, ClipId, ClipKind, Marker, Project, TrackKind};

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
    /// The tabs: Show Previous / Next Tab.
    Tabs,
    /// The Edit menu: Undo, Redo.
    Edit,
    /// The Clip menu: Split, transitions, detach, duplicate, freeze, reverse,
    /// copy/paste properties and grade, sequence match, reveal, delete,
    /// ripple, trim, gaps, text, solid, captions and tracks.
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

/// A tab switch the shell should perform after a tab command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabStep {
    Previous,
    Next,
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
    /// A tab switch the shell should perform (`Show Previous/Next Tab`).
    pub tab: Option<TabStep>,
}

impl CommandOutcome {
    /// Nothing for the shell to do: the document changed or nothing moved.
    pub const fn none() -> CommandOutcome {
        CommandOutcome {
            playhead: None,
            shell: None,
            tab: None,
        }
    }

    /// The playhead goes to `at` (seconds), nothing else.
    pub const fn playhead(at: f64) -> CommandOutcome {
        CommandOutcome {
            playhead: Some(at),
            shell: None,
            tab: None,
        }
    }

    /// The shell is asked to do `request`.
    pub const fn shell(request: ShellRequest) -> CommandOutcome {
        CommandOutcome {
            playhead: None,
            shell: Some(request),
            tab: None,
        }
    }

    /// The shell switches tabs.
    pub const fn tab(step: TabStep) -> CommandOutcome {
        CommandOutcome {
            playhead: None,
            shell: None,
            tab: Some(step),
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
    /// Cut to Beat (this port's command; the original has none): the shell
    /// detects the beats of the selected clips' sound with the audio
    /// crate's analyser on a worker thread and calls
    /// [`Editor::cut_to_beats`](crate::Editor::cut_to_beats) with them.
    CutToBeat,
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
    editor.can_undo()
}

/// `canRedo` (`EditorModel.swift:953`).
fn enabled_redo(editor: &crate::Editor, _context: &CommandContext) -> bool {
    editor.can_redo()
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

/// `canAddDissolve` (`EditorModel.swift:2989,2968–2979`): a selected cut is
/// available (a non-audio clip with a touching predecessor, on an unlocked
/// track).
fn enabled_add_dissolve(editor: &crate::Editor, context: &CommandContext) -> bool {
    editor
        .project()
        .dissolve_target(context.playhead, &context.selection)
        .is_some()
}

/// `canReverse` (`EditorModel.swift:2991`): a selected clip plays its source
/// on an unlocked track.
fn enabled_reverse(editor: &crate::Editor, context: &CommandContext) -> bool {
    let project = editor.project();
    project.clips.iter().any(|clip| {
        context.selection.contains(&clip.id)
            && clip.plays_source()
            && !project.is_locked(clip.track_id)
    })
}

/// `canCopyProperties` (`EditorModel.swift:2618`): the selection is one clip
/// (a video and its own sound count as one).
fn enabled_copy_properties(editor: &crate::Editor, context: &CommandContext) -> bool {
    editor
        .project()
        .copied_properties(&context.selection)
        .is_some()
}

/// `canPasteProperties` (`EditorModel.swift:2619`).
fn enabled_paste_properties(editor: &crate::Editor, context: &CommandContext) -> bool {
    editor.can_paste_properties(&context.selection)
}

/// `canCopyGrade` (`EditorModel.swift:2760`): exactly one gradable clip
/// (video or image, unlocked).
fn enabled_copy_grade(editor: &crate::Editor, context: &CommandContext) -> bool {
    let project = editor.project();
    let mut count = 0;
    for clip in &project.clips {
        if context.selection.contains(&clip.id)
            && matches!(clip.kind, ClipKind::Video | ClipKind::Image)
            && !project.is_locked(clip.track_id)
        {
            count += 1;
        }
    }
    count == 1
}

/// `canPasteGrade` (`EditorModel.swift:2761`): a grade is on the clipboard
/// and a gradable clip is selected.
fn enabled_paste_grade(editor: &crate::Editor, context: &CommandContext) -> bool {
    editor.can_paste_grade(&context.selection)
}

/// `Match Sequence to Clip` is disabled when the sequence already matches
/// the selected video (`EditroomApp.swift:299–300`).
fn enabled_match_sequence(editor: &crate::Editor, context: &CommandContext) -> bool {
    editor
        .matchable_asset(&context.selection)
        .is_some_and(|asset| !editor.sequence_matches(asset))
}

/// `canCaption` (`EditorModel.swift:2995`): the picked clips have sound to
/// caption (the transcript service availability check belongs to the
/// analysis crate).
fn enabled_captions(editor: &crate::Editor, context: &CommandContext) -> bool {
    editor.can_caption(&context.selection)
}

/// `revealableAsset != nil` (`EditorModel.swift:1692–1695,301–302`): a
/// selected clip has a library item; the earliest clip by start wins.
fn enabled_reveal_in_media(editor: &crate::Editor, context: &CommandContext) -> bool {
    revealable_asset(editor, context).is_some()
}

/// Cut to Beat needs a selected clip that plays sound on an unlocked track
/// (`Editor::can_cut_to_beats`; the original has no such command).
fn enabled_cut_to_beat(editor: &crate::Editor, context: &CommandContext) -> bool {
    editor.can_cut_to_beats(&context.selection)
}

/// Cut to Beat: the shell runs the beat detection (it needs decoded audio)
/// and applies the cuts through `Editor::cut_to_beats`.
fn run_cut_to_beat(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::shell(ShellRequest::CutToBeat))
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
    editor
        .ripple_trim_range(context.playhead, &context.selection, true)
        .is_some()
        || editor
            .ripple_trim_range(context.playhead, &context.selection, false)
            .is_some()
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

/// Show Previous Tab (`EditroomApp.swift:349–350`): the shell owns tabs.
fn run_previous_tab(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::tab(TabStep::Previous))
}

/// Show Next Tab (`EditroomApp.swift:351–352`).
fn run_next_tab(
    _editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    Ok(CommandOutcome::tab(TabStep::Next))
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
        tab: None,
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
        tab: None,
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

/// Add Dissolve: `EditorModel.addTransitionAtPlayhead` (`EditorModel.swift:2972`).
fn run_add_dissolve(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    let _ = editor.add_dissolve(context.playhead, &context.selection)?;
    Ok(CommandOutcome::none())
}

/// Even Out Audio Levels: `EditorModel.evenOutLevels` (`EditorModel.swift:2891`).
fn run_even_out_levels(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.even_out_levels(&context.selection, false)?;
    Ok(CommandOutcome::none())
}

/// Detach Audio: `unlink(ids: selection)` (`EditorModel.swift:2321–2324`,
/// `Project.swift:1289–1292`).
fn run_detach_audio(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if !context.selection.is_empty() {
        editor.detach_audio(&context.selection)?;
    }
    Ok(CommandOutcome::none())
}

/// Duplicate: copies the selection (and links) right after it
/// (`EditorModel.swift:2862–2887`).
fn run_duplicate(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if !context.selection.is_empty() {
        let _ = editor.duplicate(&context.selection)?;
    }
    Ok(CommandOutcome::none())
}

/// Freeze Frame: splits at the playhead and holds the frame, shifting what
/// follows (`EditorModel.swift:2523–2545`).
fn run_freeze_frame(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if let Some(clip) = freeze_target(editor, context) {
        let _ = editor.freeze_frame(clip, context.playhead, 2.0)?;
    }
    Ok(CommandOutcome::none())
}

/// Reverse: `EditorModel.reverseSelection` (`EditorModel.swift:2553–2581`).
fn run_reverse(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if !context.selection.is_empty() {
        let _ = editor.reverse(&context.selection)?;
    }
    Ok(CommandOutcome::none())
}

/// Copy Properties: `EditorModel.copyProperties` (`EditorModel.swift:2621`).
fn run_copy_properties(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.copy_properties(&context.selection);
    Ok(CommandOutcome::none())
}

/// Paste Properties: `EditorModel.pasteProperties` (`EditorModel.swift:2628`).
fn run_paste_properties(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.paste_properties(&context.selection)?;
    Ok(CommandOutcome::none())
}

/// Copy Grade: `EditorModel.copyGrade` (`EditorModel.swift:2764`).
fn run_copy_grade(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.copy_grade(&context.selection);
    Ok(CommandOutcome::none())
}

/// Paste Grade: `EditorModel.pasteGrade` (`EditorModel.swift:2770`).
fn run_paste_grade(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.paste_grade(&context.selection)?;
    Ok(CommandOutcome::none())
}

/// Match Sequence to Clip: `EditorModel.matchSequence(to:)`
/// (`EditorModel.swift:3045`).
fn run_match_sequence(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    if let Some(asset) = editor.matchable_asset(&context.selection) {
        editor.match_sequence(asset)?;
    }
    Ok(CommandOutcome::none())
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
/// then `seek(to: a)` — the playhead lands on the new edit.
fn run_ripple_trim_start(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    match editor.ripple_trim(context.playhead, &context.selection, true)? {
        Some(at) => Ok(CommandOutcome::playhead(at)),
        None => Ok(CommandOutcome::none()),
    }
}

/// Ripple Trim End to Playhead: `rippleTrim(head: false)`
/// (`EditorModel.swift:2175–2186`); the playhead stays put.
fn run_ripple_trim_end(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.ripple_trim(context.playhead, &context.selection, false)?;
    Ok(CommandOutcome::none())
}

/// Close All Gaps: `EditorModel.closeAllGaps` (`EditorModel.swift:2594`).
fn run_close_all_gaps(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.close_all_gaps(&context.selection, None)?;
    Ok(CommandOutcome::none())
}

/// Add Text: `addAtPlayhead(.text)` (`EditorModel.swift:2127–2143`,
/// `ContentView.swift:244`) puts a title clip at the first free spot from
/// the playhead.
fn run_add_text(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.add_text(context.playhead)?;
    Ok(CommandOutcome::none())
}

/// Add Solid: `addAtPlayhead(.solid)` (`EditroomApp.swift:315`).
fn run_add_solid(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.add_solid(context.playhead)?;
    Ok(CommandOutcome::none())
}

/// Captions: `EditorModel.captionsFromMenu` (`EditorModel.swift:2388–2405`).
fn run_captions(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.toggle_captions(&context.selection)?;
    Ok(CommandOutcome::none())
}

/// Add Video Track: `EditorModel.addTrack(.video)` (`EditroomApp.swift:319`).
fn run_add_video_track(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.add_track(TrackKind::Video)?;
    Ok(CommandOutcome::none())
}

/// Add Audio Track: `EditorModel.addTrack(.audio)` (`EditroomApp.swift:320`).
fn run_add_audio_track(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.add_track(TrackKind::Audio)?;
    Ok(CommandOutcome::none())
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
        // un-snapped playhead directly, still as one undo step. Settle any
        // open live session before taking the snapshot, so it is its own
        // earlier step (or dropped when it returned to its start) instead of
        // being committed against the newly added marker.
        editor.end_live_edit();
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
    editor.clear_markers();
    Ok(CommandOutcome::none())
}

/// Set In: `setInPoint` (`EditorModel.swift:1260–1266`) — the playhead to
/// the nearest frame, clearing an out point at or before it; one undo step
/// labelled `Set In` (`Editor::set_in_point`).
fn run_set_in(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.set_in_point(Some(context.playhead))?;
    Ok(CommandOutcome::none())
}

/// Set Out: `setOutPoint` (`EditorModel.swift:1268–1274`); one undo step
/// labelled `Set Out` (`Editor::set_out_point`).
fn run_set_out(
    editor: &mut crate::Editor,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.set_out_point(Some(context.playhead))?;
    Ok(CommandOutcome::none())
}

/// Clear In and Out: `clearRange` (`EditorModel.swift:1276–1279`) — one
/// `mutate`, so one undo step for both; labelled `Clear In and Out`.
fn run_clear_in_out(
    editor: &mut crate::Editor,
    _context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    editor.clear_in_out();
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

const LABEL_ADD_MARKER: &str = "Add Marker";

/// Records a change made directly on `editor.project` as one undo step,
/// with the same bookkeeping as `Editor`'s own edits (`document.rs`,
/// `changed_since`). Used only by the zero-frame-rate Add Marker fallback.
fn record_step(editor: &mut crate::Editor, before: Project, label: &str) {
    // Any pending live edit is its own earlier step (original mutate's
    // `commitLive()` before the change).
    editor.end_live_edit();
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
                !clip.is_ramped() && t > clip.start + half && t < clip.end() - half
            })
        })
        .collect()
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
    // Tabs (`CommandGroup(before: .windowArrangement)`, `EditroomApp.swift:348–354`)
    command!(
        "previousTab",
        "Show Previous Tab",
        MenuLocation::Tabs,
        ["shift-cmd-["],
        enabled_always,
        run_previous_tab
    ),
    command!(
        "nextTab",
        "Show Next Tab",
        MenuLocation::Tabs,
        ["shift-cmd-]"],
        enabled_always,
        run_next_tab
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
        "addDissolve",
        "Add Dissolve",
        MenuLocation::Clip,
        ["cmd-d"],
        enabled_add_dissolve,
        run_add_dissolve
    ),
    command!(
        "evenOutLevels",
        "Even Out Audio Levels",
        MenuLocation::Clip,
        [],
        enabled_always,
        run_even_out_levels
    ),
    command!(
        "cutToBeat",
        "Cut to Beat",
        MenuLocation::Clip,
        [],
        enabled_cut_to_beat,
        run_cut_to_beat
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
        "reverse",
        "Reverse",
        MenuLocation::Clip,
        ["alt-r"],
        enabled_reverse,
        run_reverse
    ),
    command!(
        "copyProperties",
        "Copy Properties",
        MenuLocation::Clip,
        ["alt-cmd-c"],
        enabled_copy_properties,
        run_copy_properties
    ),
    command!(
        "pasteProperties",
        "Paste Properties",
        MenuLocation::Clip,
        ["alt-cmd-v"],
        enabled_paste_properties,
        run_paste_properties
    ),
    command!(
        "copyGrade",
        "Copy Grade",
        MenuLocation::Clip,
        ["shift-cmd-c"],
        enabled_copy_grade,
        run_copy_grade
    ),
    command!(
        "pasteGrade",
        "Paste Grade",
        MenuLocation::Clip,
        ["shift-cmd-v"],
        enabled_paste_grade,
        run_paste_grade
    ),
    command!(
        "matchSequence",
        "Match Sequence to Clip",
        MenuLocation::Clip,
        [],
        enabled_match_sequence,
        run_match_sequence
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
        "closeAllGaps",
        "Close All Gaps",
        MenuLocation::Clip,
        [],
        enabled_always,
        run_close_all_gaps
    ),
    command!(
        "addText",
        "Add Text",
        MenuLocation::Clip,
        ["ctrl-t"],
        enabled_always,
        run_add_text
    ),
    command!(
        "addSolid",
        "Add Solid",
        MenuLocation::Clip,
        [],
        enabled_always,
        run_add_solid
    ),
    command!(
        "captions",
        "Add Captions",
        MenuLocation::Clip,
        [],
        enabled_captions,
        run_captions
    ),
    command!(
        "addVideoTrack",
        "Add Video Track",
        MenuLocation::Clip,
        [],
        enabled_always,
        run_add_video_track
    ),
    command!(
        "addAudioTrack",
        "Add Audio Track",
        MenuLocation::Clip,
        [],
        enabled_always,
        run_add_audio_track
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
    use std::collections::HashSet;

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
    fn the_table_covers_every_portable_shortcut_action() {
        // Every case of `ShortcutAction` in `App/Shortcuts.swift:106–114`.
        let shortcut_actions = [
            "new",
            "open",
            "save",
            "saveAs",
            "importMedia",
            "export",
            "closeTab",
            "previousTab",
            "nextTab",
            "undo",
            "redo",
            "playPause",
            "stepBack",
            "stepForward",
            "previousEdit",
            "nextEdit",
            "goToStart",
            "goToEnd",
            "loop",
            "fullScreenViewer",
            "selectTool",
            "cutTool",
            "split",
            "addDissolve",
            "detachAudio",
            "duplicate",
            "freezeFrame",
            "reverse",
            "copyProperties",
            "pasteProperties",
            "copyGrade",
            "pasteGrade",
            "delete",
            "rippleDelete",
            "rippleTrimStart",
            "rippleTrimEnd",
            "addText",
            "revealInMedia",
            "addMarker",
            "setIn",
            "setOut",
            "clearInOut",
            "zoomIn",
            "zoomOut",
            "zoomToFit",
            "snapping",
            "sticky",
            "skimming",
            "audioScrubbing",
        ];
        assert_eq!(shortcut_actions.len(), 49);
        for id in shortcut_actions {
            assert!(find(CommandId(id)).is_some(), "{id} is missing");
        }
        // Menu items with no ShortcutAction.
        let menu_only = [
            "clearMarkers",
            "thumbnails",
            "evenOutLevels",
            "cutToBeat",
            "matchSequence",
            "closeAllGaps",
            "addSolid",
            "addVideoTrack",
            "addAudioTrack",
            "captions",
        ];
        for id in menu_only {
            assert!(find(CommandId(id)).is_some(), "{id} is missing");
        }
        // 49 ShortcutActions + the 10 menu-only items.
        assert_eq!(commands().len(), 59);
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
        // EditroomApp.swift:247–267 (File), 348–354 (Tabs), 268–271 (Edit),
        // 272–321 (Clip), 324–333 (Mark), 334–347 (View);
        // TimelinePanel.swift:38–65; the ShortcutAction order for transport.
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
        assert_eq!(ids_in(MenuLocation::Tabs), ["previousTab", "nextTab"]);
        assert_eq!(ids_in(MenuLocation::Edit), ["undo", "redo"]);
        assert_eq!(
            ids_in(MenuLocation::Clip),
            [
                "split",
                "addDissolve",
                "evenOutLevels",
                "cutToBeat",
                "detachAudio",
                "duplicate",
                "freezeFrame",
                "reverse",
                "copyProperties",
                "pasteProperties",
                "copyGrade",
                "pasteGrade",
                "matchSequence",
                "revealInMedia",
                "delete",
                "rippleDelete",
                "rippleTrimStart",
                "rippleTrimEnd",
                "closeAllGaps",
                "addText",
                "addSolid",
                "captions",
                "addVideoTrack",
                "addAudioTrack"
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
        // The full-parity commands, against `Shortcuts.swift:198–254`.
        assert_eq!(shortcut("previousTab"), ["shift-cmd-["]);
        assert_eq!(shortcut("nextTab"), ["shift-cmd-]"]);
        assert_eq!(shortcut("addDissolve"), ["cmd-d"]);
        assert_eq!(shortcut("reverse"), ["alt-r"]);
        assert_eq!(shortcut("copyProperties"), ["alt-cmd-c"]);
        assert_eq!(shortcut("pasteProperties"), ["alt-cmd-v"]);
        assert_eq!(shortcut("copyGrade"), ["shift-cmd-c"]);
        assert_eq!(shortcut("pasteGrade"), ["shift-cmd-v"]);
        assert_eq!(shortcut("addText"), ["ctrl-t"]);
        assert_eq!(shortcut("detachAudio"), ["shift-cmd-l"]);
        assert_eq!(shortcut("duplicate"), ["shift-cmd-d"]);
        assert_eq!(shortcut("freezeFrame"), ["alt-f"]);
        assert_eq!(shortcut("rippleTrimStart"), ["q"]);
        assert_eq!(shortcut("rippleTrimEnd"), ["w"]);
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
        assert_eq!(
            find(CommandId("addDissolve")).map(|spec| spec.title),
            Some("Add Dissolve")
        );
        assert_eq!(
            find(CommandId("copyProperties")).map(|spec| spec.title),
            Some("Copy Properties")
        );
        assert_eq!(
            find(CommandId("previousTab")).map(|spec| spec.title),
            Some("Show Previous Tab")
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
    #[test]
    fn zero_fps_add_marker_settles_a_returned_live_session_first() {
        // A zero-frame-rate project cannot use Project::add_marker; build
        // the marker directly. A live rename that returned to its starting
        // value must not be committed against the newly added marker.
        let mut project = Project::new(1920, 1080, 0.0);
        let cue = Marker::new(1.0, "Cue");
        let id = cue.id;
        project.markers = Some(vec![cue]);
        let mut editor = crate::Editor::with_project(project);
        editor.rename_marker(id, "Temp");
        editor.rename_marker(id, "Cue");
        assert!(!editor.is_dirty());
        let context = CommandContext {
            playhead: 1.0,
            selection: Vec::new(),
            pointer: None,
        };
        run_add_marker(&mut editor, &context).expect("add marker");
        assert_eq!(
            editor.history().labels().collect::<Vec<_>>(),
            vec!["Add Marker"],
            "the returned live session records no step"
        );
        assert_eq!(editor.project().markers().len(), 2);
        assert!(editor.is_dirty());
        assert!(editor.undo());
        assert_eq!(editor.project().markers().len(), 1);
    }
}
