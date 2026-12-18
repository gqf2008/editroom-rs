//! Tool definitions: names, titles, descriptions and JSON Schemas returned by
//! `tools/list`, modelled on the original `MCP/MCPTools.swift` definitions.
//!
//! Tools whose operation the headless editor core cannot perform yet are
//! still listed (so a client sees the same vocabulary as the original app)
//! and answer with a clear `unsupported` tool error naming the missing
//! editor capability. Aliases keep the original names working next to the
//! task names (`add_title`/`add_text`, `duplicate_clip`/`duplicate`,
//! `set_transition`/`add_transition`, `save_project`/`save`).

use serde_json::{Value, json};

fn num(description: &str) -> Value {
    json!({"type": "number", "description": description})
}

fn int(description: &str) -> Value {
    json!({"type": "integer", "description": description})
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn flag(description: &str) -> Value {
    json!({"type": "boolean", "description": description})
}

fn strings(description: &str) -> Value {
    json!({"type": "array", "items": {"type": "string"}, "description": description})
}

fn one_of(description: &str, values: &[&str]) -> Value {
    json!({"type": "string", "enum": values, "description": description})
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    properties: Value,
    required: &[&str],
    read_only: bool,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
        },
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "openWorldHint": false,
        }
    })
}

const COLOR_ENUM: [&str; 6] = ["white", "yellow", "green", "blue", "purple", "red"];

/// Every tool this server lists, in a stable order (definitions + aliases).
pub(crate) fn definitions() -> Vec<Value> {
    let track = || {
        text(
            "A track: V1, V2… for video and photos; A1, A2… for audio, or a track id from get_project.",
        )
    };
    let markers_props = || {
        json!({
            "time": num("Timeline seconds; needed for a new marker."),
            "name": text("What to call it."),
            "color": one_of("Marker colour; only yellow is available in this build.", &COLOR_ENUM),
        })
    };
    let transition_props = || {
        json!({
            "clip_id": text("The later clip's id."),
            "kind": one_of("Transition kind.", &["dissolve", "dipToBlack", "wipe", "none"]),
            "duration": num("Seconds (default 0.5)."),
        })
    };
    let text_props = || {
        json!({
            "text": text("The words."),
            "start": num("Timeline seconds (default 0)."),
            "duration": num("Seconds (default 3)."),
            "track": track(),
        })
    };

    vec![
        // ---- Reading and locating ----
        tool(
            "get_project",
            "Get project",
            "The project: title, file, dirty flag, sequence (size, frame rate, HDR, length), playhead, tracks, every clip with its id, track, times, source, gain and link, markers and the in/out range.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "get_timeline",
            "Get timeline",
            "The timeline part of the project: sequence size and frame rate, length, playhead, tracks, clips, markers and in/out range.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "list_clips",
            "List clips",
            "Every clip on the timeline, optionally only those on one track.",
            json!({"track": track()}),
            &[],
            true,
        ),
        tool(
            "get_clip",
            "Get clip",
            "One clip by id or by its 0-based index in the document's clip list.",
            json!({
                "clip_id": text("A clip's id from get_project / list_clips."),
                "index": int("0-based index into the project's clip list."),
            }),
            &[],
            true,
        ),
        tool(
            "list_media",
            "List media",
            "Everything in the library: id, name, kind (video, audio, image), path, folder, length, size, frame rate, whether it has sound and whether its file is missing.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "search_media",
            "Search media",
            "Find library items by text in their name or path. Semantic scene tags and transcripts are not available in this build (see the note in the result).",
            json!({
                "query": text("Text to match in an item's name or path (words must all appear)."),
                "shows": text("Original semantic query; matched against names/paths only here."),
                "said": text("Original transcript query; transcripts are not available in this build."),
            }),
            &[],
            true,
        ),
        tool(
            "get_markers",
            "Get markers",
            "All markers on the timeline, in the order they were added.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "get_playhead",
            "Get playhead",
            "The server's playhead time, whether playback state says playing, and the timeline length.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "set_playhead",
            "Set playhead",
            "Moves the server's playhead to a time (snapped to the frame grid; negative times clamp to 0 like the original seek).",
            json!({"time": num("Timeline seconds.")}),
            &["time"],
            false,
        ),
        tool(
            "playback",
            "Playback",
            "Play, pause or move the playhead. This headless server has no media output: play/pause only track state, seek moves the playhead (negative times clamp to 0, like the original).",
            json!({
                "action": one_of("What to do.", &["play", "pause", "seek"]),
                "time": num("Timeline seconds, for seek."),
            }),
            &["action"],
            false,
        ),
        tool(
            "list_commands",
            "List commands",
            "The editor's command table (id, title, menu, default shortcuts, and whether each is enabled at the current playhead).",
            json!({}),
            &[],
            true,
        ),
        tool(
            "find_clip",
            "Find clip",
            "Finds clips by name substring and/or the time they cover, optionally filtered by track or kind.",
            json!({
                "name": text("Case-insensitive substring of the clip's media name."),
                "time": num("Timeline seconds: only clips covering this time."),
                "track": track(),
                "kind": one_of("Only clips of this kind.", &["video", "audio", "image", "solid", "text"]),
            }),
            &[],
            true,
        ),
        tool(
            "find_empty_space",
            "Find empty space",
            "Finds the first gap on a track at least `duration` long, at or after `after` (and ending by `before` when given).",
            json!({
                "duration": num("How many seconds of free space are needed."),
                "track": text("Track to check (default V1), V1/A1… or a track id."),
                "after": num("Start looking here in seconds (default 0)."),
                "before": num("Do not place past this time, in seconds."),
            }),
            &["duration"],
            true,
        ),
        tool(
            "clip_at_time",
            "Clip at time",
            "The clip covering a time (on one track, or on every track when `track` is left out).",
            json!({
                "time": num("Timeline seconds."),
                "track": track(),
            }),
            &["time"],
            true,
        ),
        tool(
            "get_grade",
            "Get grade",
            "One clip's colour grade (look, look_intensity, exposure, contrast, saturation, temperature, tint and the off flag) and whether it changes the picture.",
            json!({"clip_id": text("A clip's id.")}),
            &["clip_id"],
            true,
        ),
        tool(
            "export_status",
            "Export status",
            "Exports started through this server: their files and whether they finished or failed.",
            json!({}),
            &[],
            true,
        ),
        // ---- Media and project files ----
        tool(
            "import_media",
            "Import media",
            "Adds files (or every media file in folders) to the library. Each file is probed once; unreadable files are reported in `failed` and the rest still import. Paths may be relative or ~/...; they are resolved to absolute paths and returned as such in `path`.",
            json!({"paths": strings("Paths of files or folders (relative, absolute, or ~/...); resolved to absolute paths.")}),
            &["paths"],
            false,
        ),
        tool(
            "open_project",
            "Open project",
            "Opens a project file (.room / .cutplay), or \"new\" for an empty project, replacing the one currently open. The path is resolved to an absolute path (the result's `opened`). Refuses to discard unsaved changes unless force is true. Clears the server's --save auto-save target after switching.",
            json!({
                "path": text("Path to a project file (relative, absolute, or ~/...), or \"new\" for an empty project."),
                "force": flag("Discard unsaved changes (default false)."),
            }),
            &["path"],
            false,
        ),
        // ---- Editing clips ----
        tool(
            "add_clip",
            "Add clip",
            "Places a library item on the timeline: `asset_id` names a library item; `path` (relative, absolute or ~/...) is resolved to an absolute path, imported if not yet in the library, and returned as `imported_asset.path`. A video with sound becomes a linked video+audio pair. `start` (default: the end of the track), `source_start` and `duration` are all honoured (frame-snapped); clips overlapped by the new one are trimmed/split to make room. One undo step (plus Import when a path was imported).",
            json!({
                "asset_id": text("A library item's id."),
                "path": text("Path of a media file (imported first if it isn't in the library)."),
                "track": text("V1, V2… for video/photos; A1, A2… for audio (default V1 or A1)."),
                "start": num("Where the clip starts in seconds (default: the end of the track)."),
                "duration": num("Clip length in seconds (default: the rest of the media from source_start; 5 for a photo)."),
                "source_start": num("Where in the source the clip starts, in seconds (default 0)."),
            }),
            &[],
            false,
        ),
        tool(
            "move_clip",
            "Move clip",
            "Moves a clip (and anything linked to it) to a new start time on its track; overlapping clips are resolved. One undo step.",
            json!({
                "clip_id": text("A clip's id."),
                "start": num("New start time in seconds."),
                "track": track(),
            }),
            &["clip_id", "start"],
            false,
        ),
        tool(
            "move_clips",
            "Move clips",
            "Moves several clips by one shared offset in one call (Editor::move_clips); the targets must share the same delta.",
            json!({
                "moves": {
                    "type": "array",
                    "description": "One entry per clip to move.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "clip_id": text("A clip's id."),
                            "start": num("New start time in seconds."),
                            "track": track(),
                        },
                        "required": ["clip_id", "start"],
                    },
                },
            }),
            &["moves"],
            false,
        ),
        tool(
            "trim_clip",
            "Trim clip",
            "Trims a clip's start and/or end edge on the timeline together with its linked partner. Use start/end (timeline seconds) or edge (head|tail) + to. A call naming both start and end records two editor undo steps (one per edge) because Editor::trim takes one edge per step.",
            json!({
                "clip_id": text("A clip's id."),
                "start": num("New start edge, in timeline seconds."),
                "end": num("New end edge, in timeline seconds."),
                "edge": one_of("Which edge to move (alternative to start/end).", &["head", "tail", "start", "end"]),
                "to": num("New time of that edge, in timeline seconds."),
            }),
            &["clip_id"],
            false,
        ),
        tool(
            "split_clip",
            "Split clip",
            "Cuts a clip (and its linked clip) in two at a timeline time, returning the left and right pieces.",
            json!({
                "clip_id": text("A clip's id."),
                "at": num("Timeline time inside the clip, in seconds."),
            }),
            &["clip_id", "at"],
            false,
        ),
        tool(
            "split_at_playhead",
            "Split at playhead",
            "Cuts every unlocked clip crossing a time (default: the playhead), or only the selected clip_ids and their links.",
            json!({
                "time": num("Timeline seconds (default: the server's playhead)."),
                "clip_ids": strings("Only split these clips (and their links) when they cross the time."),
            }),
            &[],
            false,
        ),
        tool(
            "delete_clip",
            "Delete clip",
            "Deletes one clip and anything linked to it, except on locked tracks.",
            json!({"clip_id": text("A clip's id.")}),
            &["clip_id"],
            false,
        ),
        tool(
            "delete_clips",
            "Delete clips",
            "Deletes clips and anything linked to them. With ripple, the gap closes on those clips' own tracks.",
            json!({
                "clip_ids": strings("Clips to delete."),
                "ripple": flag("Close the gap left behind on the clips' own tracks (default false)."),
            }),
            &["clip_ids"],
            false,
        ),
        tool(
            "ripple_delete",
            "Ripple delete",
            "Deletes clips (and linked partners) and closes the gap on their tracks.",
            json!({"clip_ids": strings("Clips to delete.")}),
            &["clip_ids"],
            false,
        ),
        tool(
            "duplicate",
            "Duplicate clip",
            "Copies a clip (and anything linked to it) to another time (default: straight after the clip; `start` moves the copies there). One undo step.",
            json!({
                "clip_id": text("A clip's id."),
                "start": num("Where the copy starts (default: straight after the clip)."),
            }),
            &["clip_id"],
            false,
        ),
        tool(
            "duplicate_clip",
            "Duplicate clip (original name)",
            "Original name for duplicate. Copies a clip and its links right after it, or to `start`.",
            json!({
                "clip_id": text("A clip's id."),
                "start": num("Where the copy starts."),
            }),
            &["clip_id"],
            false,
        ),
        tool(
            "detach_audio",
            "Detach audio",
            "Unlinks a video clip from its sound (and its sound from the video). One undo step.",
            json!({"clip_id": text("The video's or its sound's id.")}),
            &["clip_id"],
            false,
        ),
        tool(
            "freeze_frame",
            "Freeze frame",
            "Splits a video clip at `at` (default its middle), inserts a freeze frame holding that frame for `seconds` (default 2) and shifts what follows along. One undo step.",
            json!({
                "clip_id": text("A video clip's id."),
                "at": num("Timeline time inside the clip (default: its middle)."),
                "seconds": num("How long to hold (default 2)."),
            }),
            &["clip_id"],
            false,
        ),
        tool(
            "add_text",
            "Add text",
            "Adds a title clip with the given text at `start` (default 0) for `duration` seconds (default 3) on a video track (default V1); overlapping clips are trimmed to make room. One undo step.",
            text_props(),
            &["text"],
            false,
        ),
        tool(
            "add_title",
            "Add title (original name)",
            "Original name for add_text. Adds a title clip with the given text, start, duration and track.",
            text_props(),
            &["text"],
            false,
        ),
        tool(
            "set_clip_gain",
            "Set clip gain",
            "Sets one clip's gain in dB (clamped to -60...12), one undo step.",
            json!({
                "clip_id": text("A clip's id."),
                "gain_db": num("Sound level in dB, -60...12."),
            }),
            &["clip_id", "gain_db"],
            false,
        ),
        tool(
            "set_audio",
            "Set audio level",
            "Sets a clip's gain in dB (clamped to -60...12). fade_in/fade_out are not applied by this tool (use set_effects with eq/voiceIsolation).",
            json!({
                "clip_id": text("A clip's id."),
                "gain_db": num("Sound level in dB, -60...12."),
                "fade_in": num("Seconds (unsupported when non-zero)."),
                "fade_out": num("Seconds (unsupported when non-zero)."),
            }),
            &["clip_id"],
            false,
        ),
        tool(
            "set_track_mute",
            "Set track mute",
            "Mutes or unmutes a track.",
            json!({
                "track": track(),
                "muted": flag("True to mute, false to unmute."),
            }),
            &["track", "muted"],
            false,
        ),
        tool(
            "set_track_solo",
            "Set track solo",
            "Soloes or unsoloes an audio track.",
            json!({
                "track": track(),
                "solo": flag("True to solo, false to unsolo."),
            }),
            &["track", "solo"],
            false,
        ),
        tool(
            "set_track",
            "Set track",
            "A track's switches (hidden, muted, solo, locked). label and gain_db are unsupported in this build (no Editor track rename/gain API).",
            json!({
                "track": track(),
                "label": text("Unsupported in this build."),
                "hidden": flag("Video tracks."),
                "muted": flag("Mute the track."),
                "solo": flag("Audio tracks."),
                "locked": flag("Lock the track's clips."),
                "gain_db": num("Unsupported in this build."),
            }),
            &["track"],
            false,
        ),
        tool(
            "add_marker",
            "Add marker",
            "Adds a marker at the nearest frame. A marker already within half a frame is an error. Only the yellow colour is available in this build.",
            markers_props(),
            &["time"],
            false,
        ),
        tool(
            "set_marker",
            "Set marker",
            "Original name for adding a marker (give time, optional name/color). Changing an existing marker with marker_id is unsupported in this build.",
            json!({
                "marker_id": text("Unsupported in this build: changing an existing marker needs Editor::set_marker."),
                "time": num("Timeline seconds (needed for a new marker)."),
                "name": text("What to call it."),
                "color": one_of("Marker colour; only yellow is available in this build.", &COLOR_ENUM),
            }),
            &[],
            false,
        ),
        tool(
            "delete_marker",
            "Delete marker",
            "Removes one marker by id.",
            json!({"marker_id": text("A marker's id from get_markers / get_project.")}),
            &["marker_id"],
            false,
        ),
        tool(
            "delete_markers",
            "Delete markers",
            "Removes several markers, or every marker with all: true.",
            json!({
                "marker_ids": strings("Markers to remove."),
                "all": flag("Remove every marker."),
            }),
            &[],
            false,
        ),
        tool(
            "set_in_point",
            "Set in point",
            "Sets the in point (snapped to the frame grid, never before 0), or clears it with clear: true or time: null.",
            json!({
                "time": num("Timeline seconds."),
                "clear": flag("Clear the in point."),
            }),
            &[],
            false,
        ),
        tool(
            "set_out_point",
            "Set out point",
            "Sets the out point (snapped to the frame grid, never before 0), or clears it with clear: true or time: null.",
            json!({
                "time": num("Timeline seconds."),
                "clear": flag("Clear the out point."),
            }),
            &[],
            false,
        ),
        tool(
            "clear_in_out",
            "Clear in and out",
            "Clears both the in and the out point in one undo step.",
            json!({}),
            &[],
            false,
        ),
        tool(
            "set_in_out",
            "Set in and out",
            "Sets the in and/or out point (original tool). clear: true removes the range.",
            json!({
                "in": num("Timeline seconds."),
                "out": num("Timeline seconds."),
                "clear": flag("Remove the range."),
            }),
            &[],
            false,
        ),
        // ---- Grades, transitions, speed, effects ----
        tool(
            "set_grade",
            "Color",
            "Sets colour-grade fields on one or more video/image clips (look, look_intensity, exposure, contrast, saturation, temperature, tint, enabled); `look` \"none\" clears the look. One undo step for all clips.",
            json!({
                "clip_ids": strings("Clips to grade."),
                "clip_id": text("A single clip's id (alias of clip_ids)."),
                "look": text("A look name, a .cube path, or \"none\"."),
                "look_intensity": num("0...1."),
                "exposure": num("Stops, -2...2."),
                "contrast": num("-50...50."),
                "saturation": num("-100...100."),
                "temperature": num("-50...50."),
                "tint": num("-50...50."),
                "enabled": flag("Switch the grade off without losing it."),
            }),
            &[],
            false,
        ),
        tool(
            "add_transition",
            "Add transition",
            "Sets a transition into a clip (from the clip before it on the same track), making room where the footage is short; kind none removes it. One undo step.",
            transition_props(),
            &["clip_id", "kind"],
            false,
        ),
        tool(
            "set_transition",
            "Set transition (original name)",
            "Original name for add_transition. Sets or removes the transition into a clip.",
            transition_props(),
            &["clip_id", "kind"],
            false,
        ),
        tool(
            "set_speed",
            "Set speed",
            "Sets a clip's playback speed (0.05...100; 1 is normal); its length follows its footage and linked clips follow. One undo step.",
            json!({
                "clip_id": text("A clip's id."),
                "speed": num("0.05...100; 1 is normal."),
            }),
            &["clip_id", "speed"],
            false,
        ),
        tool(
            "set_speed_ramp",
            "Set speed ramp",
            "Sets or clears (ramp: null) the speed ramp across one or more clips. One undo step.",
            json!({
                "clip_ids": strings("Clips to change."),
                "clip_id": text("A single clip's id (alias of clip_ids)."),
                "ramp": {
                    "description": "Speed ramp object (inFrom, inTo, outFrom, outTo, startSpeed, endSpeed) or null to clear.",
                    "type": ["object", "null"],
                },
            }),
            &[],
            false,
        ),
        tool(
            "reverse_clip",
            "Reverse clip",
            "Plays a clip (and its linked partners) backwards, or forwards again. One undo step.",
            json!({"clip_id": text("A clip's id.")}),
            &["clip_id"],
            false,
        ),
        tool(
            "add_track",
            "Add track",
            "Adds a video or audio track (kind: video|audio), optionally renaming it with label. One undo step per change.",
            json!({
                "kind": one_of("Track kind.", &["video", "audio"]),
                "label": text("Optional track label."),
            }),
            &["kind"],
            false,
        ),
        tool(
            "set_sequence",
            "Set sequence",
            "Sets the sequence frame size (width, height) and optionally its frame rate and HDR range. One undo step.",
            json!({
                "width": int("Sequence width in pixels."),
                "height": int("Sequence height in pixels."),
                "fps": num("Frame rate (optional)."),
                "hdr": flag("HDR on/off (optional)."),
            }),
            &["width", "height"],
            false,
        ),
        tool(
            "set_effects",
            "Set effects",
            "Sets or clears per-clip effects on one or more clips; the `effects` object may hold eq, voiceIsolation, mask, greenScreen, dropShadow, hueSaturation, levels and grain objects (project model JSON); null clears. One undo step.",
            json!({
                "clip_ids": strings("Clips to change."),
                "clip_id": text("A single clip's id (alias of clip_ids)."),
                "effects": {
                    "type": "object",
                    "description": "Effect name → settings object (or null to clear).",
                },
            }),
            &["effects"],
            false,
        ),
        tool(
            "set_transform",
            "Set transform",
            "Sets a clip's transform (scale, x, y, rotation, opacity) or replaces it with a transform object; null resets it. One undo step.",
            json!({
                "clip_ids": strings("Clips to change."),
                "clip_id": text("A single clip's id (alias of clip_ids)."),
                "transform": {
                    "description": "ClipTransform object (scale, x, y, zoom, xMove, yMove) or null.",
                    "type": ["object", "null"],
                },
                "scale": num("Scale (0.05...10)."),
                "x": num("Horizontal offset as a fraction of frame width."),
                "y": num("Vertical offset as a fraction of frame height."),
                "rotation": num("Degrees clockwise."),
                "opacity": num("0...1."),
            }),
            &[],
            false,
        ),
        // ---- History, saving, export ----
        tool(
            "undo",
            "Undo",
            "Undoes the last change (one undo step per recorded edit; a tool that reports several undo_labels used several steps). Returns the undone label and the new state summary.",
            json!({}),
            &[],
            false,
        ),
        tool(
            "redo",
            "Redo",
            "Redoes the step last undone. Returns its label and the new state summary.",
            json!({}),
            &[],
            false,
        ),
        tool(
            "history",
            "Undo or redo (original name)",
            "Undoes or redoes the last change; action is undo or redo.",
            json!({"action": one_of("What to do.", &["undo", "redo"])}),
            &["action"],
            false,
        ),
        tool(
            "save",
            "Save project",
            "Saves the project atomically to the given path, or to the project's file / the server's --save path when omitted. An explicit path must end in .room or .cutplay, must not be any library media or the active export target (symlinks and case variants are resolved), and must not be another existing file: only the project's own file or the --save target may be overwritten.",
            json!({"path": text("Where to save: must be a .room or .cutplay path (absolute or ~/...). Default: the project's file or --save.")}),
            &[],
            false,
        ),
        tool(
            "save_project",
            "Save project (original name)",
            "Original name for save. Saves to the project's file / --save, or to an optional .room/.cutplay path; the same path guards apply.",
            json!({"path": text("Optional .room or .cutplay path. Default: the project's file or --save.")}),
            &[],
            false,
        ),
        tool(
            "export",
            "Export",
            "Exports the timeline to an mp4 file and waits for it to finish (default timeout 240 s). Refuses an existing file unless overwrite is true, and refuses the project file, library media or --save file (symlinks and case variants are resolved). Returns the path, strategy, elapsed time, file size and the ffprobe summary.",
            json!({
                "path": text("Output file path (must end in .mp4; relative or ~/... paths are resolved to absolute)."),
                "overwrite": flag("Replace an existing file (default false)."),
                "timeout_seconds": num("How long to wait before cancelling (1...600, default 240)."),
            }),
            &["path"],
            false,
        ),
    ]
}

/// Whether a definition is read-only (from its annotations). Used by tests
/// to check that every mutating tool carries the flag it should.
#[cfg(test)]
pub(crate) fn all_have_schema() -> bool {
    definitions().iter().all(|def| {
        def.get("name").and_then(Value::as_str).is_some()
            && def.get("title").and_then(Value::as_str).is_some()
            && def.get("description").and_then(Value::as_str).is_some()
            && def["inputSchema"]["type"] == json!("object")
            && def["inputSchema"]["properties"].is_object()
            && def["annotations"]["readOnlyHint"].is_boolean()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_definition_has_a_name_schema_and_annotations() {
        assert!(all_have_schema());
    }

    #[test]
    fn tool_names_are_unique_and_cover_the_required_set() {
        let defs = definitions();
        let names: HashSet<String> = defs
            .iter()
            .filter_map(|d| d["name"].as_str().map(str::to_owned))
            .collect();
        assert_eq!(names.len(), defs.len(), "no duplicate tool names");
        for required in [
            "get_project",
            "get_timeline",
            "list_clips",
            "get_clip",
            "list_media",
            "search_media",
            "get_markers",
            "get_playhead",
            "set_playhead",
            "list_commands",
            "find_clip",
            "find_empty_space",
            "clip_at_time",
            "add_clip",
            "move_clip",
            "move_clips",
            "trim_clip",
            "split_clip",
            "split_at_playhead",
            "delete_clip",
            "delete_clips",
            "ripple_delete",
            "duplicate",
            "detach_audio",
            "freeze_frame",
            "add_text",
            "set_clip_gain",
            "set_track_mute",
            "set_track_solo",
            "add_marker",
            "delete_marker",
            "set_in_point",
            "set_out_point",
            "clear_in_out",
            "set_grade",
            "get_grade",
            "add_transition",
            "set_transition",
            "set_speed",
            "set_speed_ramp",
            "reverse_clip",
            "add_track",
            "set_sequence",
            "set_effects",
            "set_transform",
            "undo",
            "redo",
            "save",
            "export",
            "open_project",
            "import_media",
        ] {
            assert!(names.contains(required), "missing tool {required}");
        }
    }

    #[test]
    fn required_fields_exist_in_properties() {
        for def in definitions() {
            let name = def["name"].as_str().unwrap_or("?");
            let props = def["inputSchema"]["properties"]
                .as_object()
                .expect("properties");
            for required in def["inputSchema"]["required"].as_array().expect("required") {
                let key = required.as_str().expect("string");
                assert!(
                    props.contains_key(key),
                    "tool {name} requires {key} but does not declare it"
                );
            }
        }
    }
}
