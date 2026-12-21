//! The E2E script driver (`editroom-app --script <file> --capture-dir <dir>`).
//!
//! A line-oriented script drives the real `Workspace` (the same core logic
//! the window's key/mouse handlers use) in an offscreen window, takes
//! screenshots through `Window::render_to_image` and asserts against a JSON
//! snapshot of the session. Logs go to stderr; stdout stays clean.
//!
//! Script lines (one per line, `#` comments):
//! ```text
//! key cmd-k                       run the real key handler
//! command addDissolve             run one shared-table command by id
//! click <x> <y>                   window coords: timeline hit test
//! drag <x1> <y1> <x2> <y2>        window coords: lanes drag
//! click-clip <index>              click a clip's centre (hit test + select)
//! drag-edge <index> head|tail <to>   edge trim drag through TrimDrag
//! drag-clip <index> <delta>       move drag + ghost + commit
//! drag-marker <index> <to>        ruler drag of a marker to timeline <to> seconds
//! select <index>                  select a clip by document index
//! grade <field> <value>           inspector grade slider action
//! wheel <shadows|midtones|highlights> <x> <y>  colour-wheel knob (unit disc)
//! look <name|none>                inspector look picker
//! lut <path|none>                 load a .cube LUT file onto the selected clip
//! transition-kind <kind>          transition kind (dissolve/dipToBlack/wipe)
//! transition-duration <seconds>   transition duration action
//! prompt <text> [--apply]         Magic plan (+ Confirm Apply)
//! magic-apply                     Confirm Apply the planned Magic steps
//! magic-check <provider>          check one Magic provider (config/connectivity)
//! seek <seconds>                  move the playhead
//! hover <seconds>                 skim the timeline there (preview, no playhead move)
//! mark <label>                    print a checkpoint line (script MARK <label>)
//! scrub <seconds>                 playhead drag with audio scrubbing (when on)
//! search <query>                  type a Media search query (SearchIndex)
//! export-set <field> <value>      export sheet option (format "video|wav|fcpxml"/
//!                                 container/shape/height/quality/loudness/range/
//!                                 audio/reframex/reframey/reframe "X,Y")
//! reframe-drag <dx> <dy>          drag the export crop window by pixels
//! export <path> [--overwrite]     composed export with the sheet options
//!                                 (existing targets are refused unless --overwrite)
//! save <path>                     Editor::save (worker thread)
//! open <path>                     open a .room project
//! setting-toggle <key>            flip one bool settings key (writes the file)
//! setting-set <key> <value>       set one settings key through the panel path
//! setting-reset <key>             remove one key from the settings file
//! setting-external <key> <value>  write the settings file directly (hot reload)
//! tab-new                         open a new empty project in a new tab
//! tab-switch <index>              activate a project tab by index
//! text-set <field> <value>        title edit: string/font/bold/size/color/x/y/tracking/outline/shadow
//! transform-set <field> <value>   geometry edit: scale/x/y/rotation/opacity/blend/reset
//! caption-style <field> <value>   caption style edit (size/y/x/highlight/color/
//!                                 highlight_color/outline/outline_color/font/bold/
//!                                 tracking/shadow/shadow_color/shadow_opacity/
//!                                 shadow_blur/shadow_distance/shadow_angle/align/
//!                                 reveal) or `caption-style reset`
//! caption-hidden <bool>           show/hide the caption track
//! caption-text <index|id> <text>  replace one caption block's text
//! caption-remove-track            remove the caption track and every fix
//! caption-select <index|id>       pick one caption block (clears clip picks)
//! caption-toggle <index|id>       ⇧-click a caption block (adds or removes it)
//! caption-focus                   click the caption header: show caption style
//! caption-edit <index|id>         double-click a caption: pick, seek, focus text
//! caption-type <text>             type into the focused caption text field
//! caption-commit                  Enter in the caption text field
//! caption-cancel                  Esc in the caption text field (rolls back)
//! caption-delete                  Delete the picked captions' words
//! caption-section <caption|style|shadow|transform> <bool>  fold/unfold a caption panel section
//! caption-menu <index|id|blank>   open the caption block/row context menu
//! caption-menu-pick <entry-id>    run one entry of the open context menu
//! caption-font-open               open the font picker (window's font families)
//! caption-font-close              close the font picker
//! caption-font-search <query>     type in the font picker's search field
//! caption-font-pick <family|system>  pick a family in the open font picker
//! caption-color-open <target>     open a colour row's palette (text/highlight/outline/shadow)
//! caption-color-close             close the open palette
//! caption-color-pick <target> <index>  pick a palette swatch
//! caption-slider-down <field> <ratio>  start a caption slider drag (live style preview)
//! caption-slider-move <field> <ratio>  drag a caption slider (live, no undo step)
//! caption-slider-up <field> <ratio>    release the drag (one undo step)
//! transition-direction <dir>      wipe direction action
//! transition-softness <0..0.95>   wipe softness action
//! export-cancel <path>            start a composed export and cancel it at once
//! relink <library-index> <path>   relink a library item to a new file
//! wait <ms>                       sleep (frames still drawn)
//! panel <settings|magic|search|mcp|none>  open a side panel
//! inspector-scroll <px>           scroll the inspector (for section screenshots)
//! settings-scroll <px>            scroll the Settings panel's key list
//! shot <name>                     capture <capture-dir>/<name>.png
//! compare-shot <name> <min>       current frame vs <name>.png mean abs diff
//! assert <dotted.path=value>      assert the session JSON snapshot
//! assert-exists <path>            assert a file exists
//! ```
//!
//! The parser and the assertion helpers are plain functions tested without
//! a window; the runner is behind the `evidence` feature (like `--capture`).

#![allow(dead_code)]

use std::path::PathBuf;

/// One parsed script line.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptStep {
    Key(String),
    Command(String),
    Click(f32, f32),
    Drag(f32, f32, f32, f32),
    ClickClip(usize),
    DragEdge {
        index: usize,
        head: bool,
        to: f64,
    },
    DragClip {
        index: usize,
        delta: f64,
    },
    DragMarker {
        index: usize,
        to: f64,
    },
    Select(usize),
    Grade {
        field: String,
        value: f64,
    },
    Wheel {
        kind: String,
        x: f64,
        y: f64,
    },
    Look(Option<String>),
    Lut(Option<String>),
    TransitionKind(String),
    TransitionDuration(f64),
    Prompt {
        text: String,
        apply: bool,
    },
    MagicApply,
    MagicCheck(String),
    Seek(f64),
    Hover(f64),
    Mark(String),
    Scrub(f64),
    Search(String),
    ExportSet {
        field: String,
        value: String,
    },
    ReframeDrag(f32, f32),
    Export {
        path: PathBuf,
        overwrite: bool,
    },
    Save(PathBuf),
    Open(PathBuf),
    SettingToggle(String),
    SettingSet {
        key: String,
        value: String,
    },
    SettingReset(String),
    SettingExternal {
        key: String,
        value: String,
    },
    TabNew,
    TabSwitch(usize),
    TextSet {
        field: String,
        value: String,
    },
    TransformSet {
        field: String,
        value: String,
    },
    CaptionStyleSet {
        field: String,
        value: String,
    },
    CaptionStyleReset,
    CaptionHidden(bool),
    CaptionText {
        block: String,
        text: String,
    },
    CaptionRemoveTrack,
    /// Pick one caption block (index or id); `toggle` is ⇧-click.
    CaptionSelect {
        block: String,
        toggle: bool,
    },
    /// The caption header's click: the inspector shows the caption style.
    CaptionFocus,
    /// Double-click a caption block: pick it, seek to its middle and focus
    /// the inspector's text field.
    CaptionEdit {
        block: String,
    },
    /// Replace the focused caption text field's buffer as if typed (drives
    /// the live text edit).
    CaptionType(String),
    /// Enter in the caption text field.
    CaptionCommit,
    /// Esc in the caption text field (rolls the live typing back).
    CaptionCancel,
    /// Delete the picked captions' words (one undo step).
    CaptionDelete,
    /// Fold or unfold one caption inspector section (`caption` / `style` /
    /// `shadow` / `transform`).
    CaptionSection {
        name: String,
        open: bool,
    },
    /// Open the caption block/row context menu (block index/id, or `blank`).
    CaptionMenu(String),
    /// Run one entry of the open caption context menu by its id.
    CaptionMenuPick(String),
    /// Open the font picker popover (the runner supplies the platform's
    /// font families).
    CaptionFontOpen,
    CaptionFontClose,
    CaptionFontSearch(String),
    CaptionFontPick(String),
    /// Open/close a caption colour palette; pick a swatch by index.
    CaptionColorOpen(String),
    CaptionColorClose,
    CaptionColorPick {
        target: String,
        index: usize,
    },
    /// One phase of a caption slider drag (`down` / `move` / `up`).
    CaptionSlider {
        phase: String,
        field: String,
        ratio: f64,
    },
    TransitionDirection(String),
    TransitionSoftness(f64),
    ExportCancel(PathBuf),
    Relink {
        index: usize,
        path: PathBuf,
    },
    Wait(u64),
    Panel(String),
    InspectorScroll(f64),
    SettingsScroll(f32),
    Shot(String),
    CompareShot {
        name: String,
        min: f64,
    },
    Assert {
        path: String,
        expected: String,
    },
    AssertMin {
        path: String,
        expected: f64,
    },
    AssertExists(PathBuf),
}

/// Splits a line into shell-like tokens (quotes group; backslash escapes).
fn split_tokens(line: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    let mut has_token = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    has_token = true;
                }
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if in_quotes {
        return Err("unterminated quote".to_string());
    }
    if has_token {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Shot names must be one safe file-name segment (letters, digits, `_`, `-`):
/// no path separators, no `..`, no extension tricks.
fn safe_shot_name(name: &str, line: usize) -> Result<String, String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!(
            "line {line}: shot name must be one safe file-name segment (A-Za-z0-9_-), got {name:?}"
        ));
    }
    Ok(name.to_string())
}

fn parse_num<T: std::str::FromStr>(raw: &str, what: &str, line: usize) -> Result<T, String> {
    raw.parse()
        .map_err(|_| format!("line {line}: {what} is not a number: {raw:?}"))
}

/// Parses a script file's text into steps; every error names the line.
pub fn parse_script(text: &str) -> Result<Vec<ScriptStep>, String> {
    let mut steps = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let tokens = split_tokens(line).map_err(|e| format!("line {line_no}: {e}"))?;
        if tokens.is_empty() {
            continue;
        }
        let verb = tokens[0].as_str();
        let rest_raw = line[verb.len()..].trim();
        let need = |n: usize| -> Result<(), String> {
            if tokens.len() < n {
                Err(format!("line {line_no}: {verb} needs more arguments"))
            } else {
                Ok(())
            }
        };
        let step = match verb {
            "key" => {
                need(2)?;
                ScriptStep::Key(tokens[1..].join("-"))
            }
            "command" => {
                need(2)?;
                ScriptStep::Command(tokens[1].clone())
            }
            "click" => {
                need(3)?;
                ScriptStep::Click(
                    parse_num(&tokens[1], "x", line_no)?,
                    parse_num(&tokens[2], "y", line_no)?,
                )
            }
            "drag" => {
                need(5)?;
                ScriptStep::Drag(
                    parse_num(&tokens[1], "x1", line_no)?,
                    parse_num(&tokens[2], "y1", line_no)?,
                    parse_num(&tokens[3], "x2", line_no)?,
                    parse_num(&tokens[4], "y2", line_no)?,
                )
            }
            "click-clip" => {
                need(2)?;
                ScriptStep::ClickClip(parse_num(&tokens[1], "index", line_no)?)
            }
            "drag-edge" => {
                need(4)?;
                let head = match tokens[2].as_str() {
                    "head" => true,
                    "tail" => false,
                    other => {
                        return Err(format!(
                            "line {line_no}: edge must be head/tail, got {other:?}"
                        ));
                    }
                };
                ScriptStep::DragEdge {
                    index: parse_num(&tokens[1], "index", line_no)?,
                    head,
                    to: parse_num(&tokens[3], "to", line_no)?,
                }
            }
            "drag-clip" => {
                need(3)?;
                ScriptStep::DragClip {
                    index: parse_num(&tokens[1], "index", line_no)?,
                    delta: parse_num(&tokens[2], "delta", line_no)?,
                }
            }
            "drag-marker" => {
                need(3)?;
                ScriptStep::DragMarker {
                    index: parse_num(&tokens[1], "index", line_no)?,
                    to: parse_num(&tokens[2], "to", line_no)?,
                }
            }
            "select" => {
                need(2)?;
                ScriptStep::Select(parse_num(&tokens[1], "index", line_no)?)
            }
            "grade" => {
                need(3)?;
                ScriptStep::Grade {
                    field: tokens[1].clone(),
                    value: parse_num(&tokens[2], "value", line_no)?,
                }
            }
            "wheel" => {
                need(4)?;
                ScriptStep::Wheel {
                    kind: tokens[1].clone(),
                    x: parse_num(&tokens[2], "x", line_no)?,
                    y: parse_num(&tokens[3], "y", line_no)?,
                }
            }
            "look" => {
                need(2)?;
                let name = rest_raw.trim().trim_matches('"').to_string();
                if name.eq_ignore_ascii_case("none") || name.is_empty() {
                    ScriptStep::Look(None)
                } else {
                    ScriptStep::Look(Some(name))
                }
            }
            "transition-kind" => {
                need(2)?;
                ScriptStep::TransitionKind(tokens[1].clone())
            }
            "transition-duration" => {
                need(2)?;
                ScriptStep::TransitionDuration(parse_num(&tokens[1], "seconds", line_no)?)
            }
            "prompt" => {
                need(2)?;
                let (body, apply) = match rest_raw.strip_suffix("--apply") {
                    Some(prefix) => (prefix.trim(), true),
                    None => (rest_raw, false),
                };
                let text = body.trim().trim_matches('"').to_string();
                if text.is_empty() {
                    return Err(format!("line {line_no}: prompt needs text"));
                }
                ScriptStep::Prompt { text, apply }
            }
            "magic-apply" => ScriptStep::MagicApply,
            "magic-check" => {
                need(2)?;
                ScriptStep::MagicCheck(tokens[1].clone())
            }
            "lut" => {
                need(2)?;
                let path = rest_raw.trim().trim_matches('"').to_string();
                if path.eq_ignore_ascii_case("none") || path.is_empty() {
                    ScriptStep::Lut(None)
                } else {
                    ScriptStep::Lut(Some(path))
                }
            }
            "search" => {
                need(2)?;
                ScriptStep::Search(rest_raw.trim().trim_matches('"').to_string())
            }
            "seek" => {
                need(2)?;
                ScriptStep::Seek(parse_num(&tokens[1], "seconds", line_no)?)
            }
            "hover" => {
                need(2)?;
                ScriptStep::Hover(parse_num(&tokens[1], "seconds", line_no)?)
            }
            "mark" => {
                need(2)?;
                let text = rest_raw.trim().trim_matches('"').to_string();
                if text.is_empty() {
                    return Err(format!("line {line_no}: mark needs a label"));
                }
                ScriptStep::Mark(text)
            }
            "scrub" => {
                need(2)?;
                ScriptStep::Scrub(parse_num(&tokens[1], "seconds", line_no)?)
            }
            "export-set" => {
                need(3)?;
                ScriptStep::ExportSet {
                    field: tokens[1].clone(),
                    value: tokens[2].clone(),
                }
            }
            "reframe-drag" => {
                need(3)?;
                ScriptStep::ReframeDrag(
                    parse_num::<f64>(&tokens[1], "dx", line_no)? as f32,
                    parse_num::<f64>(&tokens[2], "dy", line_no)? as f32,
                )
            }
            "export" => {
                need(2)?;
                let (path_text, overwrite) = match rest_raw.strip_suffix("--overwrite") {
                    Some(prefix) => (prefix.trim(), true),
                    None => (rest_raw.trim(), false),
                };
                if path_text.is_empty() {
                    return Err(format!("line {line_no}: export needs a path"));
                }
                ScriptStep::Export {
                    path: PathBuf::from(path_text.trim_matches('"')),
                    overwrite,
                }
            }
            "save" => {
                need(2)?;
                ScriptStep::Save(PathBuf::from(rest_raw.trim_matches('"')))
            }
            "open" => {
                need(2)?;
                ScriptStep::Open(PathBuf::from(rest_raw.trim_matches('"')))
            }
            "setting-toggle" => {
                need(2)?;
                ScriptStep::SettingToggle(tokens[1].clone())
            }
            "setting-reset" => {
                need(2)?;
                ScriptStep::SettingReset(tokens[1].clone())
            }
            "setting-set" | "setting-external" => {
                need(3)?;
                let key = tokens[1].clone();
                let value = rest_raw
                    .split_once(char::is_whitespace)
                    .map(|(_, rest)| rest.trim().trim_matches('"').to_string())
                    .unwrap_or_default();
                if value.is_empty() {
                    return Err(format!("line {line_no}: {verb} needs a value"));
                }
                if verb == "setting-set" {
                    ScriptStep::SettingSet { key, value }
                } else {
                    ScriptStep::SettingExternal { key, value }
                }
            }
            "text-set" | "transform-set" => {
                need(3)?;
                let field = tokens[1].clone();
                let value = rest_raw
                    .split_once(char::is_whitespace)
                    .map(|(_, rest)| rest.trim().trim_matches('"').to_string())
                    .unwrap_or_default();
                if value.is_empty() {
                    return Err(format!("line {line_no}: {verb} needs a value"));
                }
                if verb == "text-set" {
                    ScriptStep::TextSet { field, value }
                } else {
                    ScriptStep::TransformSet { field, value }
                }
            }
            "caption-style" => {
                need(2)?;
                if tokens[1] == "reset" {
                    ScriptStep::CaptionStyleReset
                } else {
                    need(3)?;
                    let field = tokens[1].clone();
                    let value = rest_raw
                        .split_once(char::is_whitespace)
                        .map(|(_, rest)| rest.trim().trim_matches('"').to_string())
                        .unwrap_or_default();
                    if value.is_empty() {
                        return Err(format!("line {line_no}: caption-style needs a value"));
                    }
                    ScriptStep::CaptionStyleSet { field, value }
                }
            }
            "caption-hidden" => {
                need(2)?;
                let hidden = crate::settings_ui::parse_bool(&tokens[1])
                    .map_err(|error| format!("line {line_no}: {error}"))?;
                ScriptStep::CaptionHidden(hidden)
            }
            "caption-text" => {
                need(3)?;
                let block = tokens[1].clone();
                let text = rest_raw
                    .split_once(char::is_whitespace)
                    .map(|(_, rest)| rest.trim().trim_matches('"').to_string())
                    .unwrap_or_default();
                ScriptStep::CaptionText { block, text }
            }
            "caption-remove-track" => ScriptStep::CaptionRemoveTrack,
            "caption-select" => {
                need(2)?;
                ScriptStep::CaptionSelect {
                    block: tokens[1].clone(),
                    toggle: false,
                }
            }
            "caption-toggle" => {
                need(2)?;
                ScriptStep::CaptionSelect {
                    block: tokens[1].clone(),
                    toggle: true,
                }
            }
            "caption-focus" => ScriptStep::CaptionFocus,
            "caption-edit" => {
                need(2)?;
                ScriptStep::CaptionEdit {
                    block: tokens[1].clone(),
                }
            }
            "caption-type" => ScriptStep::CaptionType(rest_raw.trim_matches('"').to_string()),
            "caption-commit" => ScriptStep::CaptionCommit,
            "caption-cancel" => ScriptStep::CaptionCancel,
            "caption-delete" => ScriptStep::CaptionDelete,
            "caption-section" => {
                need(3)?;
                let open = crate::settings_ui::parse_bool(&tokens[2])
                    .map_err(|error| format!("line {line_no}: {error}"))?;
                ScriptStep::CaptionSection {
                    name: tokens[1].to_ascii_lowercase(),
                    open,
                }
            }
            "caption-menu" => {
                need(2)?;
                ScriptStep::CaptionMenu(tokens[1].clone())
            }
            "caption-menu-pick" => {
                need(2)?;
                ScriptStep::CaptionMenuPick(tokens[1].clone())
            }
            "caption-font-open" => ScriptStep::CaptionFontOpen,
            "caption-font-close" => ScriptStep::CaptionFontClose,
            "caption-font-search" => {
                ScriptStep::CaptionFontSearch(rest_raw.trim().trim_matches('"').to_string())
            }
            "caption-font-pick" => {
                need(2)?;
                ScriptStep::CaptionFontPick(rest_raw.trim().trim_matches('"').to_string())
            }
            "caption-color-open" => {
                need(2)?;
                ScriptStep::CaptionColorOpen(tokens[1].clone())
            }
            "caption-color-close" => ScriptStep::CaptionColorClose,
            "caption-color-pick" => {
                need(3)?;
                ScriptStep::CaptionColorPick {
                    target: tokens[1].clone(),
                    index: parse_num::<usize>(&tokens[2], "palette index", line_no)?,
                }
            }
            "caption-slider-down" | "caption-slider-move" | "caption-slider-up" => {
                need(3)?;
                ScriptStep::CaptionSlider {
                    phase: verb.trim_start_matches("caption-slider-").to_string(),
                    field: tokens[1].clone(),
                    ratio: parse_num(&tokens[2], "ratio", line_no)?,
                }
            }
            "transition-direction" => {
                need(2)?;
                ScriptStep::TransitionDirection(tokens[1].clone())
            }
            "transition-softness" => {
                need(2)?;
                ScriptStep::TransitionSoftness(parse_num(&tokens[1], "softness", line_no)?)
            }
            "export-cancel" => {
                need(2)?;
                ScriptStep::ExportCancel(PathBuf::from(rest_raw.trim().trim_matches('"')))
            }
            "relink" => {
                need(3)?;
                let index = parse_num(&tokens[1], "library index", line_no)?;
                let rest = rest_raw
                    .split_once(char::is_whitespace)
                    .map(|(_, rest)| rest.trim().trim_matches('"').to_string())
                    .unwrap_or_default();
                if rest.is_empty() {
                    return Err(format!("line {line_no}: relink needs a path"));
                }
                ScriptStep::Relink {
                    index,
                    path: PathBuf::from(rest),
                }
            }
            "tab-new" => ScriptStep::TabNew,
            "tab-switch" => {
                need(2)?;
                ScriptStep::TabSwitch(parse_num(&tokens[1], "index", line_no)?)
            }
            "wait" => {
                need(2)?;
                ScriptStep::Wait(parse_num(&tokens[1], "ms", line_no)?)
            }
            "panel" => {
                need(2)?;
                ScriptStep::Panel(tokens[1].clone())
            }
            "inspector-scroll" => {
                need(2)?;
                ScriptStep::InspectorScroll(parse_num(&tokens[1], "px", line_no)?)
            }
            "settings-scroll" => {
                need(2)?;
                ScriptStep::SettingsScroll(parse_num::<f64>(&tokens[1], "px", line_no)? as f32)
            }
            "shot" => {
                need(2)?;
                let name = safe_shot_name(&tokens[1], line_no)?;
                ScriptStep::Shot(name)
            }
            "compare-shot" => {
                need(3)?;
                let name = safe_shot_name(&tokens[1], line_no)?;
                ScriptStep::CompareShot {
                    name,
                    min: parse_num(&tokens[2], "min", line_no)?,
                }
            }
            "assert" => {
                need(2)?;
                let (path, expected) = rest_raw
                    .split_once('=')
                    .ok_or_else(|| format!("line {line_no}: assert expects <path=value>"))?;
                ScriptStep::Assert {
                    path: path.trim().to_string(),
                    expected: expected.trim().trim_matches('"').to_string(),
                }
            }
            "assert-min" => {
                need(2)?;
                let (path, expected) = rest_raw
                    .split_once('=')
                    .ok_or_else(|| format!("line {line_no}: assert-min expects <path=number>"))?;
                ScriptStep::AssertMin {
                    path: path.trim().to_string(),
                    expected: parse_num(expected.trim(), "minimum", line_no)?,
                }
            }
            "assert-exists" => {
                need(2)?;
                ScriptStep::AssertExists(PathBuf::from(rest_raw.trim_matches('"')))
            }
            other => return Err(format!("line {line_no}: unknown script verb {other:?}")),
        };
        steps.push(step);
    }
    Ok(steps)
}

/// Looks up a dotted path (`clips.0.start`, `grade.exposure`) in a JSON value.
pub fn json_path<'a>(value: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut current = value;
    for part in path.split('.') {
        if let Some(index) = part.parse::<usize>().ok()
            && let Some(item) = current.as_array().and_then(|arr| arr.get(index))
        {
            current = item;
            continue;
        }
        current = current.as_object()?.get(part)?;
    }
    Some(current)
}

/// Whether the JSON value matches an expected string (numbers within 0.02,
/// the sub-frame pointer tolerance of a pixel-rounded timeline drag at 30
/// fps; booleans/null/strings as written, JSON arrays/objects parsed).
pub fn value_matches(actual: &serde_json::Value, expected: &str) -> bool {
    let expected = expected.trim();
    if let Ok(number) = expected.parse::<f64>()
        && let Some(a) = actual.as_f64()
    {
        return (a - number).abs() <= 0.02;
    }
    match expected {
        "true" => return actual == &serde_json::Value::Bool(true),
        "false" => return actual == &serde_json::Value::Bool(false),
        "null" => return actual.is_null(),
        _ => {}
    }
    if let Some(s) = actual.as_str() {
        return s == expected;
    }
    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(expected) {
        return *actual == parsed;
    }
    false
}

// ---- runner (evidence feature) ----------------------------------------------

#[cfg(feature = "evidence")]
pub mod runner {
    use super::*;
    use crate::content::ShellGlobal;
    use gpui::AppContext as _;
    use std::path::Path;
    use std::time::Duration;

    pub struct ScriptRun {
        pub opened: gpui::Task<gpui::Result<gpui::WindowHandle<crate::content::Workspace>>>,
        pub script_path: PathBuf,
        pub capture_dir: Option<PathBuf>,
        pub print_stats: bool,
    }

    fn exit_with(cx: &mut gpui::AsyncApp, code: i32) -> ! {
        cx.update(|cx| {
            if let Some(shell) = cx.try_global::<ShellGlobal>() {
                shell.backend.shutdown();
            }
        });
        std::process::exit(code);
    }

    fn is_idle(cx: &mut gpui::AsyncApp) -> bool {
        cx.update(|cx| {
            cx.try_global::<ShellGlobal>()
                .map(|shell| {
                    shell.backend.with(|backend| {
                        let _ = backend.snapshot();
                        backend.script_is_idle()
                    })
                })
                .unwrap_or(true)
        })
    }

    async fn wait_idle(cx: &mut gpui::AsyncApp, timeout: Duration) -> Result<(), String> {
        let started = std::time::Instant::now();
        loop {
            if is_idle(cx) {
                return Ok(());
            }
            if started.elapsed() > timeout {
                return Err(format!(
                    "timed out after {:.0}s waiting for background work",
                    timeout.as_secs_f64()
                ));
            }
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
        }
    }

    fn draw_frame(cx: &mut gpui::AsyncApp, handle: gpui::AnyWindowHandle) -> Result<(), String> {
        cx.update_window(handle, |_root, window, cx| {
            let _ = window.draw(cx);
        })
        .map_err(|error| format!("window closed: {error}"))
    }

    fn capture_frame(
        cx: &mut gpui::AsyncApp,
        handle: gpui::AnyWindowHandle,
    ) -> Result<image::RgbaImage, String> {
        cx.update_window(handle, |_root, window, cx| {
            let _ = window.draw(cx);
            window
                .render_to_image()
                .map_err(|error| format!("render failed: {error:#}"))
        })
        .map_err(|error| format!("window closed: {error}"))?
    }

    fn distinct_colors(image: &image::RgbaImage) -> usize {
        let mut colors = std::collections::HashSet::new();
        for pixel in image.pixels().step_by(7) {
            colors.insert(pixel.0);
        }
        colors.len()
    }

    fn mean_abs_diff(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
        if a.width() != b.width() || a.height() != b.height() {
            return 255.0;
        }
        let mut sum = 0u64;
        let mut count = 0u64;
        for (pa, pb) in a.pixels().zip(b.pixels()).step_by(4) {
            for c in 0..3 {
                sum += u64::from(pa.0[c].abs_diff(pb.0[c]));
            }
            count += 3;
        }
        if count == 0 {
            0.0
        } else {
            sum as f64 / count as f64
        }
    }

    impl ScriptRun {
        pub async fn start(self, cx: &mut gpui::AsyncApp) {
            let handle: gpui::AnyWindowHandle = match self.opened.await {
                Ok(handle) => handle.into(),
                Err(error) => {
                    eprintln!("editroom-app: cannot open the window: {error}");
                    exit_with(cx, 1);
                }
            };
            // The native title bar (and its traffic lights) stays visible:
            // the script drives a real window, so it looks like the app.

            let text = match std::fs::read_to_string(&self.script_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!(
                        "editroom-app: cannot read script {}: {error}",
                        self.script_path.display()
                    );
                    exit_with(cx, 1);
                }
            };
            let steps = match parse_script(&text) {
                Ok(steps) => steps,
                Err(error) => {
                    eprintln!(
                        "editroom-app: script {}: {error}",
                        self.script_path.display()
                    );
                    exit_with(cx, 2);
                }
            };
            let capture_dir = self.capture_dir.clone().unwrap_or_else(|| {
                self.script_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join("captures")
            });
            if let Err(error) = std::fs::create_dir_all(&capture_dir) {
                eprintln!(
                    "editroom-app: cannot create capture dir {}: {error}",
                    capture_dir.display()
                );
                exit_with(cx, 1);
            }
            eprintln!(
                "editroom-app: script {}: {} step(s), captures -> {}",
                self.script_path.display(),
                steps.len(),
                capture_dir.display()
            );
            // Let the initial media decode settle before the first step.
            if let Err(error) = wait_idle(cx, Duration::from_secs(30)).await {
                eprintln!("editroom-app: script: initial settle: {error}");
            }

            let mut failed = false;
            for (index, step) in steps.iter().enumerate() {
                let label = format!("{index:02}");
                let outcome: Result<(), String> = match step {
                    ScriptStep::Wait(ms) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(*ms))
                            .await;
                        Ok(())
                    }
                    ScriptStep::Assert { path, expected } => {
                        wait_idle(cx, Duration::from_secs(20))
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|_| {
                                let mut state = cx.update(|cx| {
                                    cx.try_global::<ShellGlobal>()
                                        .map(|shell| {
                                            shell.backend.with(|backend| backend.script_state())
                                        })
                                        .unwrap_or(serde_json::Value::Null)
                                });
                                let ui_state = cx
                                    .update_window(handle, |root_view, _window, cx| {
                                        root_view
                                            .downcast::<crate::content::Workspace>()
                                            .ok()
                                            .map(|entity| {
                                                entity.update(cx, |ws, _cx| {
                                                    ws.sync_settings_from_file();
                                                    ws.script_ui_state()
                                                })
                                            })
                                            .unwrap_or(serde_json::Value::Null)
                                    })
                                    .unwrap_or(serde_json::Value::Null);
                                if let Some(object) = state.as_object_mut() {
                                    object.insert("ui".into(), ui_state);
                                }
                                match json_path(&state, path) {
                                    Some(actual) if value_matches(actual, expected) => Ok(()),
                                    Some(actual) => Err(format!(
                                        "assert {path}={expected}: actual {actual}"
                                    )),
                                    None => Err(format!(
                                        "assert {path}={expected}: path missing in state: {}",
                                        serde_json::to_string(&state).unwrap_or_default()
                                    )),
                                }
                            })
                    }
                    ScriptStep::AssertMin { path, expected } => {
                        wait_idle(cx, Duration::from_secs(20))
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|_| {
                                let mut state = cx.update(|cx| {
                                    cx.try_global::<ShellGlobal>()
                                        .map(|shell| {
                                            shell.backend.with(|backend| backend.script_state())
                                        })
                                        .unwrap_or(serde_json::Value::Null)
                                });
                                let ui_state = cx
                                    .update_window(handle, |root_view, _window, cx| {
                                        root_view
                                            .downcast::<crate::content::Workspace>()
                                            .ok()
                                            .map(|entity| {
                                                entity.update(cx, |ws, _cx| {
                                                    ws.sync_settings_from_file();
                                                    ws.script_ui_state()
                                                })
                                            })
                                            .unwrap_or(serde_json::Value::Null)
                                    })
                                    .unwrap_or(serde_json::Value::Null);
                                if let Some(object) = state.as_object_mut() {
                                    object.insert("ui".into(), ui_state);
                                }
                                match json_path(&state, path).and_then(|v| v.as_f64()) {
                                    Some(actual) if actual >= *expected - 1e-9 => Ok(()),
                                    Some(actual) => Err(format!(
                                        "assert-min {path}>={expected}: actual {actual}"
                                    )),
                                    None => Err(format!(
                                        "assert-min {path}>={expected}: path missing or not a number"
                                    )),
                                }
                            })
                    }
                    ScriptStep::AssertExists(path) => {
                        wait_idle(cx, Duration::from_secs(30))
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|_| {
                                if path.exists() {
                                    Ok(())
                                } else {
                                    Err(format!("assert-exists {}: missing", path.display()))
                                }
                            })
                    }
                    ScriptStep::Shot(name) => {
                        wait_idle(cx, Duration::from_secs(20))
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|_| draw_frame(cx, handle))
                            .and_then(|_| capture_frame(cx, handle))
                            .and_then(|image| {
                                let path = capture_dir.join(format!("{name}.png"));
                                let colors = distinct_colors(&image);
                                image
                                    .save(&path)
                                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                                eprintln!(
                                    "editroom-app: script shot {name}: {}x{} px, {} colours -> {}",
                                    image.width(),
                                    image.height(),
                                    colors,
                                    path.display()
                                );
                                if colors < 12 {
                                    Err(format!("shot {name} is blank ({colors} colours)"))
                                } else {
                                    Ok(())
                                }
                            })
                    }
                    ScriptStep::CompareShot { name, min } => {
                        wait_idle(cx, Duration::from_secs(20))
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|_| draw_frame(cx, handle))
                            .and_then(|_| capture_frame(cx, handle))
                            .and_then(|image| {
                                let path = capture_dir.join(format!("{name}.png"));
                                let previous = image::open(&path)
                                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?
                                    .to_rgba8();
                                let diff = mean_abs_diff(&previous, &image);
                                eprintln!(
                                    "editroom-app: script compare-shot {name}: mean abs diff {diff:.3} (min {min})"
                                );
                                if diff >= *min {
                                    Ok(())
                                } else {
                                    Err(format!(
                                        "compare-shot {name}: diff {diff:.3} < min {min}"
                                    ))
                                }
                            })
                    }
                    other => {
                        let result = run_step(cx, handle, other);
                        match result {
                            // 300 s: a full 1080x1920 composed export runs the
                            // CPU compositor in the debug app for every
                            // timeline frame (the range export now composes
                            // only its own span, issue 25); under parallel
                            // machine load the 7.5 s e2e timeline alone took
                            // ~100 s, so the old 180 s budget was marginal.
                            Ok(()) => wait_idle(cx, Duration::from_secs(300)).await,
                            Err(error) => Err(error),
                        }
                    }
                };
                match outcome {
                    Ok(()) => {
                        eprintln!("editroom-app: script [{label}] ok: {:?}", step_verb(step));
                    }
                    Err(error) => {
                        eprintln!("editroom-app: script [{label}] FAIL: {error}");
                        failed = true;
                        break;
                    }
                }
                let _ = draw_frame(cx, handle);
            }

            if self.print_stats {
                cx.update(|cx| {
                    if let Some(shell) = cx.try_global::<ShellGlobal>() {
                        shell.backend.with(|backend| {
                            let view = backend.snapshot();
                            if let Some(stats) = view.player_stats {
                                eprintln!(
                                    "editroom-app: stats frames_shown={} frames_late={} audio_underruns={} lateness_p50={:.1}ms p95={:.1}ms",
                                    stats.frames_shown,
                                    stats.frames_late,
                                    stats.audio_underruns,
                                    stats.lateness_p50_ms,
                                    stats.lateness_p95_ms
                                );
                            } else {
                                eprintln!("editroom-app: stats: no player open");
                            }
                        });
                    }
                });
            }
            if failed {
                eprintln!("editroom-app: script FAILED");
                exit_with(cx, 1);
            }
            eprintln!("editroom-app: script OK ({} step(s))", steps.len());
            exit_with(cx, 0);
        }
    }

    fn step_verb(step: &ScriptStep) -> &'static str {
        match step {
            ScriptStep::Key(_) => "key",
            ScriptStep::Command(_) => "command",
            ScriptStep::Click(..) => "click",
            ScriptStep::Drag(..) => "drag",
            ScriptStep::ClickClip(_) => "click-clip",
            ScriptStep::DragEdge { .. } => "drag-edge",
            ScriptStep::DragClip { .. } => "drag-clip",
            ScriptStep::DragMarker { .. } => "drag-marker",
            ScriptStep::Select(_) => "select",
            ScriptStep::Grade { .. } => "grade",
            ScriptStep::Wheel { .. } => "wheel",
            ScriptStep::Look(_) => "look",
            ScriptStep::Lut(_) => "lut",
            ScriptStep::TransitionKind(_) => "transition-kind",
            ScriptStep::TransitionDuration(_) => "transition-duration",
            ScriptStep::Prompt { .. } => "prompt",
            ScriptStep::MagicApply => "magic-apply",
            ScriptStep::MagicCheck(_) => "magic-check",
            ScriptStep::Seek(_) => "seek",
            ScriptStep::Hover(_) => "hover",
            ScriptStep::Mark(_) => "mark",
            ScriptStep::Scrub(_) => "scrub",
            ScriptStep::Search(_) => "search",
            ScriptStep::ExportSet { .. } => "export-set",
            ScriptStep::ReframeDrag(..) => "reframe-drag",
            ScriptStep::Export { .. } => "export",
            ScriptStep::Save(_) => "save",
            ScriptStep::Open(_) => "open",
            ScriptStep::SettingToggle(_) => "setting-toggle",
            ScriptStep::SettingSet { .. } => "setting-set",
            ScriptStep::SettingReset(_) => "setting-reset",
            ScriptStep::SettingExternal { .. } => "setting-external",
            ScriptStep::TabNew => "tab-new",
            ScriptStep::TabSwitch(_) => "tab-switch",
            ScriptStep::TextSet { .. } => "text-set",
            ScriptStep::TransformSet { .. } => "transform-set",
            ScriptStep::CaptionStyleSet { .. } => "caption-style",
            ScriptStep::CaptionStyleReset => "caption-style",
            ScriptStep::CaptionHidden(_) => "caption-hidden",
            ScriptStep::CaptionText { .. } => "caption-text",
            ScriptStep::CaptionRemoveTrack => "caption-remove-track",
            ScriptStep::CaptionSelect { .. } => "caption-select",
            ScriptStep::CaptionFocus => "caption-focus",
            ScriptStep::CaptionEdit { .. } => "caption-edit",
            ScriptStep::CaptionType(_) => "caption-type",
            ScriptStep::CaptionCommit => "caption-commit",
            ScriptStep::CaptionCancel => "caption-cancel",
            ScriptStep::CaptionDelete => "caption-delete",
            ScriptStep::CaptionSection { .. } => "caption-section",
            ScriptStep::CaptionMenu(_) => "caption-menu",
            ScriptStep::CaptionMenuPick(_) => "caption-menu-pick",
            ScriptStep::CaptionFontOpen => "caption-font-open",
            ScriptStep::CaptionFontClose => "caption-font-close",
            ScriptStep::CaptionFontSearch(_) => "caption-font-search",
            ScriptStep::CaptionFontPick(_) => "caption-font-pick",
            ScriptStep::CaptionColorOpen(_) => "caption-color-open",
            ScriptStep::CaptionColorClose => "caption-color-close",
            ScriptStep::CaptionColorPick { .. } => "caption-color-pick",
            ScriptStep::CaptionSlider { .. } => "caption-slider-down",
            ScriptStep::TransitionDirection(_) => "transition-direction",
            ScriptStep::TransitionSoftness(_) => "transition-softness",
            ScriptStep::ExportCancel(_) => "export-cancel",
            ScriptStep::Relink { .. } => "relink",
            ScriptStep::Wait(_) => "wait",
            ScriptStep::Panel(_) => "panel",
            ScriptStep::InspectorScroll(_) => "inspector-scroll",
            ScriptStep::SettingsScroll(_) => "settings-scroll",
            ScriptStep::Shot(_) => "shot",
            ScriptStep::CompareShot { .. } => "compare-shot",
            ScriptStep::Assert { .. } => "assert",
            ScriptStep::AssertMin { .. } => "assert-min",
            ScriptStep::AssertExists(_) => "assert-exists",
        }
    }

    /// Runs one workspace step in the window's entity context.
    fn run_step(
        cx: &mut gpui::AsyncApp,
        handle: gpui::AnyWindowHandle,
        step: &ScriptStep,
    ) -> Result<(), String> {
        cx.update_window(handle, |root_view, window, cx| {
            let Ok(entity) = root_view.downcast::<crate::content::Workspace>() else {
                return Err("the window root is not the Workspace view".to_string());
            };
            entity.update(cx, |ws, _cx| match step {
                ScriptStep::Key(keystroke) => {
                    let static_key: &'static str = Box::leak(keystroke.clone().into_boxed_str());
                    let parsed = gpui::Keystroke::parse(static_key)
                        .map_err(|error| format!("bad keystroke {keystroke:?}: {error}"))?;
                    ws.script_key(&parsed);
                    Ok(())
                }
                ScriptStep::Command(id) => {
                    let found = editroom_editor::commands::commands()
                        .iter()
                        .find(|spec| spec.id.0 == id.as_str())
                        .map(|spec| spec.id.0)
                        .ok_or_else(|| format!("unknown command id {id:?}"))?;
                    ws.script_command(found);
                    Ok(())
                }
                ScriptStep::Click(x, y) => ws.script_click(*x, *y),
                ScriptStep::Drag(x1, y1, x2, y2) => ws.script_drag(*x1, *y1, *x2, *y2),
                ScriptStep::ClickClip(index) => ws.script_click_clip(*index),
                ScriptStep::DragEdge { index, head, to } => ws.script_drag_edge(*index, *head, *to),
                ScriptStep::DragClip { index, delta } => ws.script_drag_clip(*index, *delta),
                ScriptStep::DragMarker { index, to } => ws.script_drag_marker(*index, *to),
                ScriptStep::Select(index) => ws.script_select(*index),
                ScriptStep::Grade { field, value } => ws.script_grade(field, *value),
                ScriptStep::Wheel { kind, x, y } => ws.script_wheel(kind, *x, *y),
                ScriptStep::Look(name) => ws.script_look(name.clone()),
                ScriptStep::Lut(path) => ws.script_lut(path.clone()),
                ScriptStep::TransitionKind(kind) => ws.script_transition_kind(kind),
                ScriptStep::TransitionDuration(duration) => {
                    ws.script_transition_duration(*duration)
                }
                ScriptStep::Prompt { text, apply } => ws.script_magic_prompt(text, *apply),
                ScriptStep::MagicApply => ws.script_magic_apply(),
                ScriptStep::MagicCheck(name) => ws.script_magic_check(name),
                ScriptStep::Seek(t) => {
                    ws.script_seek(*t);
                    Ok(())
                }
                ScriptStep::Hover(t) => ws.script_hover(*t),
                ScriptStep::Mark(text) => {
                    // A named checkpoint the shell can wait for before it
                    // captures the on-screen window (state, not a sleep).
                    eprintln!("editroom-app: script MARK {text}");
                    Ok(())
                }
                ScriptStep::Scrub(t) => {
                    ws.script_scrub(*t);
                    Ok(())
                }
                ScriptStep::Search(query) => {
                    ws.script_search(query);
                    Ok(())
                }
                ScriptStep::ExportSet { field, value } => ws.script_export_set(field, value),
                ScriptStep::ReframeDrag(dx, dy) => ws.script_reframe_drag(*dx, *dy),
                ScriptStep::Export { path, overwrite } => {
                    ws.script_export(path.clone(), *overwrite)
                }
                ScriptStep::Save(path) => ws.script_save(path),
                ScriptStep::Open(path) => ws.script_open(path),
                ScriptStep::SettingToggle(key) => ws.script_setting_toggle(key),
                ScriptStep::SettingSet { key, value } => ws.script_setting_set(key, value),
                ScriptStep::SettingReset(key) => ws.script_setting_reset(key),
                ScriptStep::SettingExternal { key, value } => {
                    ws.script_setting_external(key, value)
                }
                ScriptStep::TabNew => {
                    ws.script_tab_new();
                    Ok(())
                }
                ScriptStep::TabSwitch(index) => ws.script_tab_switch(*index),
                ScriptStep::TextSet { field, value } => ws.script_text_set(field, value),
                ScriptStep::TransformSet { field, value } => ws.script_transform_set(field, value),
                ScriptStep::CaptionStyleSet { field, value } => {
                    ws.script_caption_style(field, value)
                }
                ScriptStep::CaptionStyleReset => ws.script_caption_reset_style(),
                ScriptStep::CaptionHidden(hidden) => ws.script_caption_hidden(*hidden),
                ScriptStep::CaptionText { block, text } => ws.script_caption_text(block, text),
                ScriptStep::CaptionRemoveTrack => ws.script_caption_remove_track(),
                ScriptStep::CaptionSelect { block, toggle } => {
                    ws.script_caption_select(block, *toggle)
                }
                ScriptStep::CaptionFocus => {
                    ws.script_caption_focus();
                    Ok(())
                }
                ScriptStep::CaptionEdit { block } => ws.script_caption_edit(block),
                ScriptStep::CaptionType(text) => ws.script_caption_type(text),
                ScriptStep::CaptionCommit => ws.script_caption_commit(),
                ScriptStep::CaptionCancel => ws.script_caption_cancel(),
                ScriptStep::CaptionDelete => ws.script_caption_delete(),
                ScriptStep::CaptionSection { name, open } => ws.script_caption_section(name, *open),
                ScriptStep::CaptionMenu(block) => ws.script_caption_menu(block),
                ScriptStep::CaptionMenuPick(entry) => ws.script_caption_menu_pick(entry),
                ScriptStep::CaptionFontOpen => {
                    let fonts = window.text_system().all_font_names();
                    ws.script_caption_font_open(fonts);
                    Ok(())
                }
                ScriptStep::CaptionFontClose => ws.script_caption_font_close(),
                ScriptStep::CaptionFontSearch(query) => ws.script_caption_font_search(query),
                ScriptStep::CaptionFontPick(family) => ws.script_caption_font_pick(family),
                ScriptStep::CaptionColorOpen(target) => ws.script_caption_color_open(target),
                ScriptStep::CaptionColorClose => ws.script_caption_color_close(),
                ScriptStep::CaptionColorPick { target, index } => {
                    ws.script_caption_color_pick(target, *index)
                }
                ScriptStep::CaptionSlider {
                    phase,
                    field,
                    ratio,
                } => ws.script_caption_slider(phase, field, *ratio),
                ScriptStep::TransitionDirection(direction) => {
                    ws.script_transition_direction(direction)
                }
                ScriptStep::TransitionSoftness(softness) => {
                    ws.script_transition_softness(*softness)
                }
                ScriptStep::ExportCancel(path) => ws.script_export_cancel(path.clone()),
                ScriptStep::Relink { index, path } => ws.script_relink(*index, path),
                ScriptStep::Panel(name) => ws.script_panel(name),
                ScriptStep::InspectorScroll(px) => {
                    ws.script_inspector_scroll(*px);
                    Ok(())
                }
                ScriptStep::SettingsScroll(px) => {
                    ws.script_settings_scroll(*px);
                    Ok(())
                }
                _ => Ok(()),
            })
        })
        .map_err(|error| format!("window closed: {error}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_script_verbs_and_rejects_bad_lines() {
        let script = r##"
# a comment
key cmd-k
command addDissolve
click 100 200
drag 10 20 30 40
click-clip 1
drag-edge 0 tail 2.5
drag-clip 0 1.5
select 0
grade exposure 0.75
look "Golden hour"
transition-kind wipe
transition-duration 1.2
prompt trim to 3 seconds --apply
export /tmp/out.mp4
export /tmp/again.mp4 --overwrite
save /tmp/a.room
open /tmp/a.room
wait 100
shot main
compare-shot main 0.5
assert clips.0.start=0
assert grade.exposure=0.75
assert-exists /tmp/out.mp4
drag-marker 0 2.5
caption-style size 80
caption-style color "#FF0000"
caption-style reset
caption-hidden true
caption-text 0 "hi there"
caption-remove-track
"##;
        let steps = parse_script(script).expect("parses");
        assert_eq!(steps.len(), 30);
        assert_eq!(steps[0], ScriptStep::Key("cmd-k".into()));
        assert_eq!(steps[1], ScriptStep::Command("addDissolve".into()));
        assert_eq!(
            steps[5],
            ScriptStep::DragEdge {
                index: 0,
                head: false,
                to: 2.5
            }
        );
        assert_eq!(steps[9], ScriptStep::Look(Some("Golden hour".into())));
        assert_eq!(
            steps[12],
            ScriptStep::Prompt {
                text: "trim to 3 seconds".into(),
                apply: true
            }
        );
        assert_eq!(
            steps[13],
            ScriptStep::Export {
                path: "/tmp/out.mp4".into(),
                overwrite: false
            }
        );
        assert_eq!(
            steps[14],
            ScriptStep::Export {
                path: "/tmp/again.mp4".into(),
                overwrite: true
            }
        );
        assert_eq!(
            steps[20],
            ScriptStep::Assert {
                path: "clips.0.start".into(),
                expected: "0".into()
            }
        );
        assert_eq!(steps[23], ScriptStep::DragMarker { index: 0, to: 2.5 });
        assert_eq!(
            steps[24],
            ScriptStep::CaptionStyleSet {
                field: "size".into(),
                value: "80".into()
            }
        );
        assert_eq!(
            steps[25],
            ScriptStep::CaptionStyleSet {
                field: "color".into(),
                value: "#FF0000".into()
            }
        );
        assert_eq!(steps[26], ScriptStep::CaptionStyleReset);
        assert_eq!(steps[27], ScriptStep::CaptionHidden(true));
        assert_eq!(
            steps[28],
            ScriptStep::CaptionText {
                block: "0".into(),
                text: "hi there".into()
            }
        );
        assert_eq!(steps[29], ScriptStep::CaptionRemoveTrack);
        // Shot names cannot escape the capture directory.
        for bad in ["shot ../evil", "shot a/b", "shot /etc/passwd", "shot .."] {
            assert!(
                parse_script(bad).unwrap_err().contains("safe file-name"),
                "{bad}"
            );
        }
        assert!(parse_script("compare-shot ../x 1").is_err());
        assert!(parse_script("shot 01_ok").is_ok());
        assert!(
            parse_script("nope 1")
                .unwrap_err()
                .contains("unknown script verb")
        );
        assert!(parse_script("click 1").unwrap_err().contains("needs more"));
        assert!(
            parse_script("assert noequals")
                .unwrap_err()
                .contains("assert expects")
        );
    }

    #[test]
    fn parses_the_settings_verbs() {
        let steps = parse_script(
            "setting-toggle app.snapping\nsetting-set magic.baseUrl http://127.0.0.1:8080\nsetting-reset mcp.port\nsetting-external app.skimming false\n",
        )
        .expect("parses");
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0], ScriptStep::SettingToggle("app.snapping".into()));
        assert_eq!(
            steps[1],
            ScriptStep::SettingSet {
                key: "magic.baseUrl".into(),
                value: "http://127.0.0.1:8080".into()
            }
        );
        assert_eq!(steps[2], ScriptStep::SettingReset("mcp.port".into()));
        assert_eq!(
            steps[3],
            ScriptStep::SettingExternal {
                key: "app.skimming".into(),
                value: "false".into()
            }
        );
        assert!(parse_script("setting-set app.snapping").is_err());
    }

    #[test]
    fn json_path_and_value_matches_work_for_assertions() {
        let state = serde_json::json!({
            "clips": [{"start": 0.0, "duration": 2.0}, {"start": 2.0, "kind": "text"}],
            "grade": {"exposure": 0.5, "look": "Mono"},
            "dirty": true,
            "export": {"state": "done"},
        });
        assert_eq!(
            json_path(&state, "clips.1.kind"),
            Some(&serde_json::json!("text"))
        );
        assert_eq!(
            json_path(&state, "grade.exposure"),
            Some(&serde_json::json!(0.5))
        );
        assert!(json_path(&state, "clips.9.kind").is_none());
        assert!(value_matches(&serde_json::json!(0.5), "0.5"));
        assert!(value_matches(&serde_json::json!(0.5), "0.5000001"));
        assert!(value_matches(&serde_json::json!(2.503), "2.5"));
        assert!(!value_matches(&serde_json::json!(2.53), "2.5"));
        assert!(!value_matches(&serde_json::json!(0.5), "0.6"));
        assert!(value_matches(&serde_json::json!(true), "true"));
        assert!(value_matches(&serde_json::json!("done"), "done"));
        assert!(!value_matches(&serde_json::json!("done"), "running"));
        assert!(value_matches(&serde_json::json!(null), "null"));
    }

    #[test]
    fn parses_the_caption_interaction_verbs() {
        let steps = parse_script(
            "caption-select 0\ncaption-toggle 1\ncaption-focus\ncaption-edit 0\ncaption-type hello world\ncaption-commit\ncaption-cancel\ncaption-delete\ncaption-section shadow true\ncaption-menu 0\ncaption-menu-pick caption-edit\ncaption-font-open\ncaption-font-search helv\ncaption-font-pick Helvetica Neue\ncaption-font-close\ncaption-color-open text\ncaption-color-pick text 2\ncaption-color-close\ncaption-slider-down size 0.25\ncaption-slider-move size 0.5\ncaption-slider-up size 0.5\n",
        )
        .expect("parses");
        assert_eq!(
            steps,
            vec![
                ScriptStep::CaptionSelect {
                    block: "0".into(),
                    toggle: false
                },
                ScriptStep::CaptionSelect {
                    block: "1".into(),
                    toggle: true
                },
                ScriptStep::CaptionFocus,
                ScriptStep::CaptionEdit { block: "0".into() },
                ScriptStep::CaptionType("hello world".into()),
                ScriptStep::CaptionCommit,
                ScriptStep::CaptionCancel,
                ScriptStep::CaptionDelete,
                ScriptStep::CaptionSection {
                    name: "shadow".into(),
                    open: true
                },
                ScriptStep::CaptionMenu("0".into()),
                ScriptStep::CaptionMenuPick("caption-edit".into()),
                ScriptStep::CaptionFontOpen,
                ScriptStep::CaptionFontSearch("helv".into()),
                ScriptStep::CaptionFontPick("Helvetica Neue".into()),
                ScriptStep::CaptionFontClose,
                ScriptStep::CaptionColorOpen("text".into()),
                ScriptStep::CaptionColorPick {
                    target: "text".into(),
                    index: 2
                },
                ScriptStep::CaptionColorClose,
                ScriptStep::CaptionSlider {
                    phase: "down".into(),
                    field: "size".into(),
                    ratio: 0.25
                },
                ScriptStep::CaptionSlider {
                    phase: "move".into(),
                    field: "size".into(),
                    ratio: 0.5
                },
                ScriptStep::CaptionSlider {
                    phase: "up".into(),
                    field: "size".into(),
                    ratio: 0.5
                },
            ]
        );
    }
}
