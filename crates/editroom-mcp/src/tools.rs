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
            "color": one_of("Marker colour (default yellow).", &COLOR_ENUM),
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
            "Finds library items by what they show (cached scene tags from a local tagger when configured, plus names, paths and cached transcripts) and/or what's said in them (cached transcripts from a local whisper-compatible CLI). Degrades with the reason when the tagger or transcript provider is unavailable.",
            json!({
                "query": text("Text to match in an item's name, path, cached transcript or content tags (an alias for shows)."),
                "shows": text("Words to match; all must match the name, path, cached transcript or a scene tag."),
                "said": text("Words someone says, in order (works on cached transcripts; get_transcript makes one)."),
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
            "get_settings",
            "Get settings",
            "The MCP server's settings from the settings file: mcp.allowDownload (read-only here — changed only in the settings file / Settings panel) and mcp.port (writable through set_setting), with their effective values and whether each is set in the file.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "set_setting",
            "Set setting",
            "Writes one of the settings this server may change (mcp.port, 1..65535) into the settings file; takes effect at once (hot-reloaded, same file the Settings panel shows). mcp.allowDownload is deliberately not writable from MCP clients: the person changes the download gate in the settings file / Settings panel.",
            json!({
                "key": text("The settings key: mcp.port (mcp.allowDownload is refused)."),
                "value": json!({"type": ["boolean", "integer"], "description": "The new value (an integer for mcp.port)."}),
            }),
            &["key", "value"],
            false,
        ),
        // ---- Media analysis, pictures and notes (original MCPTools.swift) ----
        tool(
            "download_media",
            "Download media",
            "Downloads one music or sound file you found online and adds it to the library, ready for add_clip. Give the direct link to the audio file (an .mp3, .m4a or .wav), not a web page. Only for music that's free to use; say where you found it and what its licence allows, which is noted beside the file. Off unless the person turns on mcp.allowDownload in the settings file / Settings panel (not writable through MCP). Redirects are re-checked hop by hop: https to local/private/link-local addresses and plain http outside loopback are refused.",
            json!({
                "url": text("https link to the audio file itself (plain http is accepted only for loopback hosts)."),
                "name": text("What to call it, like the track and artist."),
                "source_page": text("The page you found it on."),
                "licence": text("What the licence says, for example \"Pixabay Content License: free to use, no attribution required\"."),
            }),
            &["url", "source_page", "licence"],
            false,
        ),
        tool(
            "analyze_media",
            "Analyze media",
            "For a video or photo: scene changes, brightness and shot count (best moments, faces and aesthetics need an on-device model this build has no bundled copy of, and are reported as unavailable). For music: tempo, beats and where bars start. Done on this machine; cached.",
            json!({
                "asset_id": text("A library item's id."),
                "moment_length": num("Length of moments to look for, in seconds (default 2)."),
            }),
            &["asset_id"],
            true,
        ),
        tool(
            "get_transcript",
            "Get transcript",
            "What's said in a video or sound file, heard on this machine with a whisper-compatible local CLI (configured by the analysis.* settings): its sentences and pauses with their times in the file (and each word's time if you ask). Reports status ready / no_sound / no_speech / unavailable / failed with a note.",
            json!({
                "asset_id": text("A library item's id."),
                "words": flag("Also every word with its start and end (default false)."),
            }),
            &["asset_id"],
            true,
        ),
        tool(
            "look_at_media",
            "Look at media",
            "Shows you a library item: a photo, or frames from across a video in a grid, each marked with its time in the file. Returns an image block (JPEG) and a text note, like the original.",
            json!({
                "asset_id": text("A library item's id."),
                "frames": int("How many frames from across a video (default 6, at most 12)."),
                "times": json!({"type": "array", "items": {"type": "number"}, "description": "Or exactly which times in the file to show, in seconds (at most 12)."}),
            }),
            &["asset_id"],
            true,
        ),
        tool(
            "note_media",
            "Note what's in media",
            "Saves what you saw in a library item after looking at it, for later edits: what happens and where (times in the file), the people, the place, the light, how steady, and its best and weakest moments. list_media hands it back as \"notes\". Replaces any note it had; kept on this machine, never in the project.",
            json!({
                "asset_id": text("A library item's id."),
                "notes": text("What's in it, with times."),
            }),
            &["asset_id", "notes"],
            false,
        ),
        tool(
            "get_frame",
            "Get frame",
            "A picture of the cut at a time (default: the playhead), 640 pixels on its longer side, composed with grades, transitions, titles, overlays and captions (from the transcript cache or a local whisper run; a hidden caption track draws none). Returns an image block (PNG) and a text note; the note says when transcripts are unavailable or only partially available (some captioned assets failed).",
            json!({"time": num("Seconds (0 or more; default: the playhead).")}),
            &[],
            true,
        ),
        tool(
            "set_captions",
            "Set captions",
            "Captions from what's said: a caption track above the video shows the words of each captioned clip in short phrases, timed to the speech, and follows every trim and move of those clips. Give clip_ids to caption those clips' speech (a video's sound is its linked audio clip); with none, when the caption track is first created every clip of people talking is captioned (once captions exist, calling without clip_ids only restyles/edits the existing track). Also sets the look every caption shares and with edit fixes captions. remove: true takes captions off clip_ids, or removes the caption track with none. Returns the captions (transcript-dependent fields degrade with a note when no local whisper CLI is available).",
            json!({
                "clip_ids": strings("Clips whose speech to caption (or un-caption with remove)."),
                "remove": flag("Take captions off instead."),
                "size": num("Text size, 28...400, in points for a frame 1080 pixels on its shorter side (default 64)."),
                "position": num("Where they sit, 0.1 (top) to 0.95 (bottom) of the frame (default 0.78)."),
                "highlight": flag("Light up each word as it's said (default true)."),
                "font": text("A font family name, or \"system\" (the default)."),
                "bold": flag("Bold (default true)."),
                "tracking": num("Space between letters, as a percentage of the size, -50...100 (default 0)."),
                "color": text("The words' color, hex (default #FFFFFF)."),
                "highlight_color": text("The color of the word being said, hex."),
                "outline": flag("A dark edge around the letters (default true)."),
                "outline_color": text("Hex (default #000000)."),
                "shadow": flag("A drop shadow, on or off (default off)."),
                "shadow_color": text("Hex (default #000000; turns the shadow on)."),
                "shadow_opacity": num("0...1 (default 0.6; turns the shadow on)."),
                "shadow_blur": num("Softness, 0...60 in the size's points (default 14; turns the shadow on)."),
                "shadow_distance": num("How far it falls, 0...60 in the size's points (default 5; turns the shadow on)."),
                "shadow_angle": num("Which way it falls, degrees clockwise from straight up: 90 right, 180 down (default 180; turns the shadow on)."),
                "align": one_of("Where the caption sits across the frame.", &["left", "center", "right"]),
                "x": num("Where they sit across the frame, 0 (left) to 1 (right) (default 0.5, or 0.07 for left and 0.93 for right)."),
                "reveal": flag("Each word appears as it's said (default false)."),
                "hidden": flag("Hide or show the caption track (hidden captions aren't exported)."),
                "edit": json!({"type": "array", "description": "Captions to change, each found by a timeline time inside it: the words it should say, or \"\" to take it out. The caption keeps its time.",
                    "items": {"type": "object", "properties": {"at": {"type": "number", "description": "Timeline seconds inside the caption."}, "text": {"type": "string", "description": "What it should say."}}, "required": ["at", "text"]}}),
            }),
            &[],
            false,
        ),
        tool(
            "remove_range",
            "Remove a stretch of time",
            "Takes the time from start to end out of the sequence and closes the gap on every track (or only the tracks given), so everything after it moves up together and stays in sync, as Ripple Trim does. Clips crossing start or end are cut there. Locked tracks are left alone.",
            json!({
                "start": num("Where the stretch starts, in seconds."),
                "end": num("Where it ends."),
                "tracks": strings("Only these tracks (V1, A1…). Default: every track."),
            }),
            &["start", "end"],
            false,
        ),
        tool(
            "list_looks",
            "List looks",
            "The built-in looks for set_grade.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "auto_edit",
            "Auto edit",
            "Builds a whole cut from the library on its own: best moments, cut to the beat of a song if there is one, titled. Replaces what's on the timeline (one undo brings it back).",
            json!({}),
            &[],
            false,
        ),
        tool(
            "set_title_style",
            "Title style",
            "A title's words and look, or several titles' at once (one undo step). Leave out what shouldn't change.",
            json!({
                "clip_id": text("A title clip's id."),
                "clip_ids": strings("Several title clips' ids, to style alike (instead of clip_id)."),
                "text": text("The words (each title given gets them)."),
                "font": text("A font family installed on this machine, or \"System\"."),
                "size": num("Points, for a 1080-pixel-tall frame (12...600; default 110)."),
                "bold": flag("Bold."),
                "color": text("Hex, like #FFFFFF."),
                "x": num("Its centre across, 0 (left) to 1 (right)."),
                "y": num("Its centre down, 0 (top) to 1 (bottom)."),
                "outline": flag("An outline round the letters, on or off."),
                "outline_color": text("Hex, like #000000 (turns the outline on)."),
                "outline_width": num("Points, for a 1080-pixel-tall frame (1...40; default 6; turns the outline on)."),
                "shadow": flag("A soft drop shadow, on or off."),
                "shadow_color": text("Hex (default #000000; turns the shadow on)."),
                "shadow_opacity": num("0...1 (default 0.6; turns the shadow on)."),
                "shadow_blur": num("Softness in points, for a 1080-pixel-tall frame (0...60; default 14; turns the shadow on)."),
                "shadow_distance": num("How far it falls, in points for a 1080-pixel-tall frame (0...60; default 5; turns the shadow on)."),
                "shadow_angle": num("Which way it falls, degrees clockwise from straight up: 90 right, 180 down (default 180; turns the shadow on)."),
                "tracking": num("Space between letters, as a percentage of the size, on top of the font's kerning (-50...100; 0 is the font's own)."),
            }),
            &[],
            false,
        ),
        tool(
            "add_solid",
            "Add solid",
            "Adds a solid color (a background, a flash, a color card).",
            json!({
                "color": text("Hex, like #000000 (default black)."),
                "start": num("Default 0."),
                "duration": num("Default 3."),
                "track": text("A video track (default: one that's free there)."),
            }),
            &[],
            false,
        ),
        tool(
            "set_solid_color",
            "Solid color",
            "Changes a solid's color.",
            json!({
                "clip_id": text("A solid's id."),
                "color": text("Hex, like #1A1A1A."),
            }),
            &["clip_id", "color"],
            false,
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
            "Adds files (or every media file in folders) to the library. Each file is probed once; unreadable files are reported in `failed` and the rest still import. A folder that cannot be read is reported in `warnings` (its readable files still import); a missing path or an unreadable root folder is an error. Paths may be relative or ~/...; they are resolved to absolute paths and returned as such in `path`.",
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
            "Moves a clip (and anything linked to it) to a new start time, optionally to another track of the same kind (V↔V, A↔A); linked partners follow the track change when free. Overlapping clips are resolved. One undo step.",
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
            "Moves several clips by one shared offset in one call, optionally across tracks (one shared same-kind track change); the targets must share the same delta and track.",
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
            "Adds a title clip with the given text at `start` (default 0) for `duration` seconds (default 3). Without `track`, the first video track above V1 that is free over that span is used (a new video track is added when none is free) and nothing already on the timeline is trimmed; an explicit video `track` makes room by trimming what is there. One undo step.",
            text_props(),
            &["text"],
            false,
        ),
        tool(
            "add_title",
            "Add title (original name)",
            "Original name for add_text. Adds a title clip; without `track` it goes on the first free video track above V1 (or a new track), never trimming V1.",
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
            "Set level and fades",
            "A clip's sound level, and its fades: a sound clip's fade its sound, a video, photo, title or solid's fade its picture (in from black, out to black). Optional fade curve shapes: linear, easeIn (exponential slow start), easeOut (logarithmic fast start) or smooth (S-curve).",
            json!({
                "clip_id": text("A clip's id."),
                "gain_db": num("Sound level in dB, -60...12."),
                "fade_in": num("Seconds."),
                "fade_out": num("Seconds."),
                "fade_in_curve": one_of("Curve of the fade in.", &["linear", "easeIn", "easeOut", "smooth"]),
                "fade_out_curve": one_of("Curve of the fade out.", &["linear", "easeIn", "easeOut", "smooth"]),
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
            "A track's label, switches and level (one undo step).",
            json!({
                "track": track(),
                "label": text("The track's label, shown in its header next to V1/A1 (empty clears it)."),
                "hidden": flag("Video tracks."),
                "muted": flag("Audio tracks."),
                "solo": flag("Audio tracks."),
                "locked": flag("Lock the track's clips."),
                "gain_db": num("Audio tracks, -60...12."),
            }),
            &["track"],
            false,
        ),
        tool(
            "add_marker",
            "Add marker",
            "Adds a marker at the nearest frame. A marker already within half a frame is an error.",
            markers_props(),
            &["time"],
            false,
        ),
        tool(
            "set_marker",
            "Set marker",
            "Adds a marker on the timeline, or changes one (give marker_id, from get_project / get_markers). Use markers when asked to mark moments (beats, highlights, places to cut).",
            json!({
                "marker_id": text("To change an existing marker."),
                "time": num("Timeline seconds (needed for a new marker)."),
                "name": text("What to call it."),
                "color": one_of("Marker colour.", &COLOR_ENUM),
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
            "The Color effect (look, exposure, contrast, saturation, temperature, wheels) for video and photo clips; titles and solids have their own color. Leave out what shouldn't change. `look` is a built-in look name, an existing .cube file path, or \"none\". One undo step for all clips.",
            json!({
                "clip_ids": strings("Clips to grade (video and photo clips)."),
                "clip_id": text("A single clip's id (alias of clip_ids)."),
                "look": text("A built-in look name, a .cube file path, or \"none\"."),
                "look_intensity": num("0...1."),
                "exposure": num("Stops, -2...2."),
                "contrast": num("-50...50."),
                "saturation": num("-100...100."),
                "temperature": num("-50...50, negative is cooler."),
                "tint": num("-50...50, positive is toward magenta."),
                "shadows_level": num("Brightness of the darks, -100...100."),
                "midtones_level": num("Brightness of the middle tones, -100...100."),
                "highlights_level": num("Brightness of the brights, -100...100."),
                "enabled": flag("false switches the grade off without losing it; true switches it back on."),
                "look_expects": one_of("For Apple Log footage with a .cube look: log or rec709.", &["log", "rec709"]),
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
            "A speed ramp on a clip (and its linked sound): it plays at `around` speed, eases into `speed` for the part of the file from `from` to `to`, then eases back. Times are seconds in the file, like source_start. The clip's length changes and clips after it move to stay butted up. remove: true takes the ramp away (its speed stays).",
            json!({
                "clip_id": text("A clip's id."),
                "speed": num("The speed from `from` to `to`, 0.05...100 (1 is normal)."),
                "from": num("Seconds in the file where it reaches `speed` (default: the clip's start, so no ease in)."),
                "to": num("Seconds in the file where it starts easing back (default: the clip's end, so no ease out)."),
                "ease": num("Seconds of the file each ease takes (default 0.4)."),
                "around": num("The speed before and after (default 1)."),
                "remove": flag("Take the clip's ramp away (its speed stays)."),
            }),
            &["clip_id"],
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
            "Adds an empty video or audio track on top of the others of its kind, optionally with a label. One undo step.",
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
            "Hue/saturation, levels, grain, blend mode, mask, green screen and voice isolation",
            "Effects on a video, photo or solid, and Voice Isolation and the equalizer on sound. voice_isolation / equalizer apply to a sound clip or a video's linked sound; hue_saturation / levels are for video and photos; mask, blend, grain and green_screen are for pictures. Give an object to add or change one (leave out what shouldn't change); {\"remove\": true} or false takes it off. Effects the current composed renderer does not draw are listed in the result's `unsupported_effects`.",
            json!({
                "clip_id": text("A video, photo, solid or sound clip's id."),
                "voice_isolation": {
                    "type": "object",
                    "description": "remove, on, amount (0...100, default 100).",
                },
                "equalizer": {
                    "type": "object",
                    "description": "remove, on, preset (clearer_voice, background_music, fuller, crisper, phone_call, flat), bass/mid/treble (dB, -12...12), low_cut (boolean).",
                },
                "hue_saturation": {
                    "type": "object",
                    "description": "remove, on, range (master, reds, yellows, greens, cyans, blues, magentas), hue (-180...180), saturation/lightness (-100...100). Each range keeps its own values.",
                },
                "levels": {
                    "type": "object",
                    "description": "remove, on, black (0...254), white (1...255), midtones (0...255).",
                },
                "mask": {
                    "type": "object",
                    "description": "remove, on, x/y (centre, -1...2), width/height (0.02...2 of the frame), corners (0...100), feather (0...200), shadow (0...100).",
                },
                "blend": {
                    "type": "object",
                    "description": "remove, on, mode (normal, darken, multiply, color_burn, linear_burn, lighten, screen, color_dodge, add, overlay, soft_light, hard_light, difference, exclusion, hue, saturation, color, luminosity; default screen), opacity (0...100).",
                },
                "grain": {
                    "type": "object",
                    "description": "remove, on, amount (0...100, default 45), size (0...100, default 30), roughness (0...100, default 10), chroma (0...100, default 10).",
                },
                "green_screen": {
                    "type": "object",
                    "description": "remove, on, screen (green or blue), threshold (0...100, default 40), feather (0...100, default 10).",
                },
            }),
            &["clip_id"],
            false,
        ),
        tool(
            "set_transform",
            "Position, scale and zoom",
            "Moves and scales a video, photo or solid in the frame, for reframing (keeping a subject in a vertical crop, a picture-in-picture). With zoom, it animates over the clip between the full frame and this scale and framing. A title's place is set with set_title_style.",
            json!({
                "clip_id": text("A clip's id."),
                "scale": num("1 fits the frame; 2 is twice as big (0.05...10). With zoom, how far in it goes (default 2)."),
                "x": num("Offset of its centre across, as a fraction of the frame's width (-5...5)."),
                "y": num("Offset down, as a fraction of the frame's height (-5...5)."),
                "focus_x": num("Instead of x: the point to frame, across the picture (0 left edge, 0.5 centre, 1 right edge)."),
                "focus_y": num("Instead of y: the point to frame, down the picture (0 top, 0.5 centre, 1 bottom)."),
                "zoom": one_of("Animate: in, in_out, out, or off (stay at this framing).", &["in", "in_out", "out", "off"]),
                "zoom_from": num("Starting scale when animating zoom (default 1.0, full frame)."),
                "zoom_seconds": num("How long each move takes (default a quarter of the clip, 0.5 to 2 seconds)."),
                "zoom_start": num("Seconds into the clip when the move starts (default 0; for out, default so it ends with the clip)."),
                "zoom_smooth": flag("Eased in and out (default true), or false for an even pace."),
                "x_move": one_of("Animate X (pan): in, in_out, out or off.", &["in", "in_out", "out", "off"]),
                "x_from": num("Starting X offset when animating X (-5...5; default 0). x_from without x_move enables a full-clip pan."),
                "from_focus_x": num("Instead of x_from: starting focus point across the picture (0...1)."),
                "x_seconds": num("Duration of the X move in seconds."),
                "x_start": num("Seconds into the clip when the X move starts."),
                "x_smooth": flag("Eased X move (default true), or false for constant-speed linear pan."),
                "y_move": one_of("Animate Y (tilt): in, in_out, out or off.", &["in", "in_out", "out", "off"]),
                "y_from": num("Starting Y offset when animating Y (-5...5; default 0). y_from without y_move enables a full-clip pan/tilt."),
                "from_focus_y": num("Instead of y_from: starting focus point down the picture (0...1)."),
                "y_seconds": num("Duration of the Y move in seconds."),
                "y_start": num("Seconds into the clip when the Y move starts."),
                "y_smooth": flag("Eased Y move (default true), or false for constant-speed linear motion."),
                "reset": flag("Back to fitted and centred, with no zoom or position animation (alias: remove)."),
                "remove": flag("Alias of reset."),
            }),
            &["clip_id"],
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
            "Exports the cut (composed render: grade, transitions, overlays, titles, reframe) to an mp4, or a wav of the sound, and waits for it to finish (default timeout 240 s). Options follow the original export sheet: name, format, shape, height, codec (h264, or hevc through Apple's VideoToolbox hardware encoder — a machine without hevc_videotoolbox fails with a clear error; the GPL x265 encoders are never used), quality (high/web: sets the encoder's rate control and the AAC bitrate), include_audio, loudness, range_only, reframe_x/reframe_y, wait; plus path (exact output path), overwrite and timeout_seconds for scripts. format audio writes the DSP audio mix as a 32-bit float WAV, ignores the video-only fields (listed in settings.not_applied) and runs on the same background job as video: wait: false returns started and export_status reports progress, timeout_seconds cancels it. Refuses an existing file unless overwrite is true, and refuses the project file, library media or --save file.",
            json!({
                "path": text("Exact output file path (must end in .mp4, or .wav for format audio; overrides name/folder)."),
                "name": text("File name, without extension (default: the project's); '/', '\\', ':' and control characters become '-', and the final path must stay in the export folder."),
                "format": one_of("An MP4, or a WAV of the sound (default video).", &["video", "audio"]),
                "shape": one_of("Video only (ignored for format audio): original is the sequence's own shape; vertical 9:16, square 1:1 and portrait 4:5 crop it.", &["original", "vertical", "square", "portrait"]),
                "height": int("Video only (ignored for format audio): output height in pixels (for vertical, square and portrait: the short side), 144...4320."),
                "codec": one_of("Video only (ignored for format audio): h264, or hevc (Apple VideoToolbox hevc_videotoolbox; an ffmpeg without it reports HEVC as unavailable).", &["h264", "hevc"]),
                "quality": one_of("Video only (ignored for format audio): high (0.2 bits per pixel budget, VideoToolbox q:v 65, AAC 256k) or web (0.085 bpp, lower constant quality, AAC 160k). Default high.", &["high", "web"]),
                "include_audio": flag("Video only: include the mixed audio stream (default true); must be true for format audio."),
                "loudness": num("Target loudness in LUFS, -40...-5 (like -14). Leave out to keep the levels."),
                "range_only": flag("Just the in/out range (see set_in_out)."),
                "reframe_x": num("Video crop only (ignored for format audio): which part to keep, 0 (left) to 1 (right). Default 0.5."),
                "reframe_y": num("Video crop only (ignored for format audio): 0 (top) to 1 (bottom). Default 0.5."),
                "wait": flag("Wait until done (default true); false returns once started and export_status reports progress and the finished result. Applies to video and audio exports alike."),
                "overwrite": flag("Replace an existing file (default false)."),
                "timeout_seconds": num("How long to wait before cancelling (1...600, default 240); applies to video and audio exports. On timeout the export is cancelled and its partial file removed."),
            }),
            &[],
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
            "download_media",
            "analyze_media",
            "get_transcript",
            "look_at_media",
            "note_media",
            "get_frame",
            "set_captions",
            "remove_range",
            "list_looks",
            "auto_edit",
            "set_title_style",
            "add_solid",
            "set_solid_color",
            "get_settings",
            "set_setting",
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
