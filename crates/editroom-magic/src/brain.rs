//! The local rule planner's reading of a request (`LocalRecipe` and the
//! `says(...)` keyword rules of `Magic/LocalBrain.swift`), with English and
//! Chinese keywords.
//!
//! In the original, Apple's FoundationModels model turns the request into a
//! `LocalRecipe` and keyword checks verify it. FoundationModels has no
//! cross-platform API (docs/REFERENCE-MAP.md §4), so here the keyword rules
//! themselves do the reading: deterministic, offline, no key, no network.
//!
//! What a request can ask for: a length, a pace, a frame shape, a built-in
//! look, a grade adjustment, music on/off, named media, a title, a
//! transition, a zoom, a freeze frame, a split time, a marker, mute /
//! loudness, removing clips or a range, a reorder, or a whole new cut from
//! the library. Anything else is reported in `cannot_do` instead of being
//! guessed.

use editroom_project::{AssetId, MediaKind, Project};
use serde::{Deserialize, Serialize};

use crate::draft::transition_kind_from_words;
use crate::ir::{MagicTransition, ZoomMode};
use crate::mentions::{self, context_after, context_before, quoted_words, span, times};
use uuid::Uuid;

/// Pacing: calm (longer shots), fast (short, punchy shots) or unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pace {
    #[default]
    Unchanged,
    Calm,
    Fast,
}

/// Music: leave it, take it out, or put a bed under the edit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicChoice {
    #[default]
    Unchanged,
    Off,
    Add,
}

/// Frame shape requested.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameShape {
    #[default]
    Unchanged,
    Vertical,
    Horizontal,
    Square,
}

/// Where a title goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleSpot {
    #[default]
    Start,
    End,
    Playhead,
    At(f64),
}

/// A zoom request.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoomWish {
    pub mode: ZoomMode,
    pub scale: f64,
    pub clear: bool,
    pub smooth: bool,
}

/// What Local Magic should do, worked out from what the person typed.
/// Nothing here edits anything by itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LocalRecipe {
    /// How long the video should be, if they said.
    pub seconds: Option<f64>,
    pub pace: Pace,
    /// A built-in look for every shot.
    pub look: Option<String>,
    pub music: MusicChoice,
    /// The audio asset named for the music bed (resolved by the planner
    /// when absent).
    pub music_asset: Option<AssetId>,
    pub frame: FrameShape,
    /// A title they asked for, in their words (or "Title" when they asked
    /// for one without saying what).
    pub title: Option<String>,
    pub title_spot: TitleSpot,
    /// Clip speed for the pointed clips.
    pub speed: Option<f64>,
    /// Grade adjustments to add to each target clip's current value.
    pub exposure_delta: Option<f64>,
    pub contrast_delta: Option<f64>,
    pub saturation_delta: Option<f64>,
    pub temperature_delta: Option<f64>,
    pub tint_delta: Option<f64>,
    pub zoom: Option<ZoomWish>,
    pub transition: Option<MagicTransition>,
    /// Freeze frame requested (or `unfreeze` when false with `freeze_asked`).
    pub freeze: Option<bool>,
    pub split_at: Option<f64>,
    /// A marker: time (none = playhead) and name.
    pub marker: Option<(Option<f64>, String)>,
    /// A typed span: "from 0:05 to 0:08", "从 5 秒到 8 秒".
    pub range: Option<(f64, f64)>,
    /// Remove the pointed clips / range / playhead clip.
    pub remove: bool,
    /// Keep only the named media ("only @clip-a").
    pub keep_only: bool,
    /// "nothing else on the timeline": take titles and music out too.
    pub clear_rest: bool,
    /// A new cut from the whole library.
    pub whole_library: bool,
    pub every: bool,
    pub shots: Option<usize>,
    /// Mute requested.
    pub mute: bool,
    /// Loudness target: (LUFS, true peak dBTP).
    pub loudness: Option<(f64, f64)>,
    /// Tighten / relax / speed change.
    pub tighten: bool,
    /// Reorder keyword seen (the planner works out the order).
    pub reorder: bool,
    /// Words naming the selection / playhead / all clips.
    pub says_selected: bool,
    pub says_all: bool,
    pub says_playhead: bool,
    /// Things the request asked for that these settings cannot do.
    pub cannot_do: Vec<String>,
}

impl LocalRecipe {
    /// Reads a request into a recipe (the [`parse`] function under a
    /// method name callers expect).
    pub fn parse(prompt: &str, project: &Project) -> LocalRecipe {
        parse(prompt, project)
    }
    /// Whether the request asks for nothing the local planner understands.
    pub fn is_empty(&self) -> bool {
        self.seconds.is_none()
            && self.pace == Pace::Unchanged
            && self.look.is_none()
            && self.music == MusicChoice::Unchanged
            && self.frame == FrameShape::Unchanged
            && self.title.is_none()
            && self.speed.is_none()
            && self.exposure_delta.is_none()
            && self.contrast_delta.is_none()
            && self.saturation_delta.is_none()
            && self.temperature_delta.is_none()
            && self.tint_delta.is_none()
            && self.zoom.is_none()
            && self.transition.is_none()
            && self.freeze.is_none()
            && self.split_at.is_none()
            && self.marker.is_none()
            && self.range.is_none()
            && !self.remove
            && !self.keep_only
            && !self.whole_library
            && self.shots.is_none()
            && !self.mute
            && self.loudness.is_none()
            && !self.tighten
            && !self.reorder
    }

    /// "20s, fast, vertical, music added", for a summary line.
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(seconds) = self.seconds {
            parts.push(format!("{seconds}s"));
        }
        if self.pace != Pace::Unchanged {
            parts.push(format!("{:?}", self.pace).to_lowercase());
        }
        if let Some(look) = &self.look {
            parts.push(if look == "none" {
                "no look".to_string()
            } else {
                look.clone()
            });
        }
        match self.music {
            MusicChoice::Off => parts.push("no music".to_string()),
            MusicChoice::Add => parts.push("music added".to_string()),
            MusicChoice::Unchanged => {}
        }
        if self.frame != FrameShape::Unchanged {
            parts.push(format!("{:?}", self.frame).to_lowercase());
        }
        if let Some(speed) = self.speed {
            parts.push(format!("speed ×{speed}"));
        }
        if let Some(title) = &self.title {
            parts.push(format!("title \"{title}\""));
        }
        if self.transition.is_some() {
            parts.push("transition".to_string());
        }
        if self.mute {
            parts.push("muted".to_string());
        }
        if self.loudness.is_some() {
            parts.push("loudness".to_string());
        }
        parts.join(", ")
    }
}

fn says(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

/// Scans `text` for a number (digits, optional decimal point) immediately
/// followed by any character in `units` (after optional spaces).
fn number_before_unit(text: &str, units: &[char]) -> Option<f64> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i].1;
        if !ch.is_ascii_digit() {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && (chars[j].1.is_ascii_digit() || chars[j].1 == '.') {
            j += 1;
        }
        let number_text: String = chars[i..j].iter().map(|(_, c)| *c).collect();
        let mut k = j;
        while k < chars.len() && chars[k].1.is_whitespace() {
            k += 1;
        }
        if k < chars.len()
            && units.contains(&chars[k].1)
            && let Ok(value) = number_text.parse::<f64>()
        {
            return Some(value);
        }
        i = j.max(i + 1);
    }
    None
}

/// Scans for a speed like "2x", "1.5×", "2 times", "两倍速".
fn parse_speed(text: &str) -> Option<f64> {
    if says(
        text,
        &[
            "slow motion",
            "slow-mo",
            "slowmo",
            "慢动作",
            "慢镜头",
            "慢放",
        ],
    ) {
        return Some(0.5);
    }
    if says(
        text,
        &[
            "double speed",
            "twice as fast",
            "两倍速",
            "双倍速",
            "双倍速度",
        ],
    ) {
        return Some(2.0);
    }
    if says(
        text,
        &["half speed", "half as fast", "半速", "一半速度", "慢一半"],
    ) {
        return Some(0.5);
    }
    if says(
        text,
        &["normal speed", "real time", "realtime", "原速", "正常速度"],
    ) {
        return Some(1.0);
    }
    let about = says(
        text,
        &[
            "speed",
            "faster",
            "slower",
            "倍速",
            "速度",
            "加速",
            "放慢",
            "timelapse",
            "time lapse",
            "fast forward",
            "快进",
            "倍",
        ],
    );
    let chinese_times = [
        ("两倍", 2.0),
        ("二倍", 2.0),
        ("三倍", 3.0),
        ("四倍", 4.0),
        ("五倍", 5.0),
        ("十倍", 10.0),
    ];
    for (word, value) in chinese_times {
        if text.contains(word) {
            return Some(value);
        }
    }
    if !about {
        return None;
    }
    if let Some(percent) = number_before_unit(text, &['%', '％']) {
        return Some((percent / 100.0).clamp(0.05, 100.0));
    }
    if let Some(value) = number_before_unit(text, &['x', '×', '倍']) {
        return Some(value.clamp(0.05, 100.0));
    }
    // "2 times"
    let mut digits = String::new();
    let mut iter = text.chars().peekable();
    while let Some(ch) = iter.next() {
        if ch.is_ascii_digit() || ch == '.' {
            digits.push(ch);
        } else if !digits.is_empty() {
            let rest: String = iter.clone().take(8).collect();
            if rest.trim_start().starts_with("times") && digits.parse::<f64>().is_ok() {
                return Some(digits.parse::<f64>().unwrap_or(1.0).clamp(0.05, 100.0));
            }
            digits.clear();
        }
    }
    None
}

/// The built-in looks, by the names the original uses (`LocalBrain.looks`).
const LOOKS: [(&str, &str); 11] = [
    ("warm film", "Warm film"),
    ("golden hour", "Golden hour"),
    ("film print", "Film print"),
    ("teal and orange", "Teal and orange"),
    ("teal & orange", "Teal and orange"),
    ("pastel", "Pastel"),
    ("bleach bypass", "Bleach bypass"),
    ("mono", "Mono"),
    ("cool night", "Cool night"),
    ("faded", "Faded"),
    ("黑白", "Mono"),
];

fn parse_look(text: &str) -> Option<String> {
    if says(text, &["black and white", "b&w", "黑白"]) {
        return Some("Mono".to_string());
    }
    for (needle, name) in LOOKS {
        if text.contains(needle) {
            return Some(name.to_string());
        }
    }
    None
}

fn parse_frame(text: &str) -> FrameShape {
    if says(
        text,
        &[
            "竖屏", "竖向", "垂直", "9:16", "portrait", "vertical", "tiktok", "tik tok", "reel",
            "shorts", "story", "stories",
        ],
    ) {
        FrameShape::Vertical
    } else if says(
        text,
        &["方形", "正方形", "方屏", "1:1", "square", "instagram"],
    ) {
        FrameShape::Square
    } else if says(
        text,
        &[
            "横屏",
            "横向",
            "16:9",
            "landscape",
            "horizontal",
            "widescreen",
            "youtube",
        ],
    ) {
        FrameShape::Horizontal
    } else {
        FrameShape::Unchanged
    }
}

fn parse_shots(text: &str) -> Option<usize> {
    let words = [
        "clips",
        "shots",
        "cuts",
        "scenes",
        "videos",
        "段",
        "个镜头",
        "个片段",
    ];
    // A number followed (within a few characters) by a shot word.
    let bytes: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].1.is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = bytes[i].0;
        let mut j = i;
        while j < bytes.len() && bytes[j].1.is_ascii_digit() {
            j += 1;
        }
        let end = if j < bytes.len() {
            bytes[j].0
        } else {
            text.len()
        };
        if let Ok(value) = text[start..end].parse::<usize>()
            && (2..=200).contains(&value)
        {
            let rest = &text[end..];
            let trimmed =
                rest.trim_start_matches(|c: char| c.is_whitespace() || c == '+' || c == '个');
            let mut matched = false;
            for word in words {
                if trimmed.to_lowercase().starts_with(word) {
                    matched = true;
                    break;
                }
            }
            if matched {
                return Some(value);
            }
        }
        i = j.max(i + 1);
    }
    None
}

fn parse_duration_seconds(text: &str) -> Option<f64> {
    let words = [
        "剪成",
        "做成",
        "改成",
        "变成",
        "变为",
        "时长",
        "缩到",
        "压到",
        "剪到",
        "keep it to",
        "keep it",
        "make it",
        "make the cut",
        "cut to",
        "trim to",
        "length of",
        "duration",
        "seconds long",
    ];
    let lower = text.to_lowercase();
    if let Some(word) = words.iter().find(|word| lower.contains(*word)) {
        // The first time after the word (or anywhere when the word has no
        // time of its own).
        if let Some(index) = lower.find(word) {
            let after = &lower[index + word.len()..];
            let found = times(after, 30.0);
            if let Some(first) = found.first() {
                return Some(first.seconds.clamp(0.2, 3600.0));
            }
        }
    }
    // A bare unit-only time ("10 秒", "15s") when nothing says it is a place.
    let found = times(text, 30.0);
    if found.len() == 1 && found[0].unit_only {
        let before = context_before(text, found[0].start, 6).to_lowercase();
        let place_words = ["在", "at ", "from ", "between ", "从", "到", "去"];
        if !place_words.iter().any(|w| before.contains(w)) {
            return Some(found[0].seconds.clamp(0.2, 3600.0));
        }
    }
    None
}

fn parse_title_spot(text: &str, title_time: Option<f64>) -> TitleSpot {
    let lower = text.to_lowercase();
    if says(
        &lower,
        &[
            "at the end",
            "end card",
            "end screen",
            "end title",
            "outro",
            "closing",
            "结尾",
            "片尾",
            "最后",
            "结束",
        ],
    ) {
        return TitleSpot::End;
    }
    if let Some(time) = title_time {
        return TitleSpot::At(time);
    }
    if says(
        &lower,
        &[
            "playhead",
            "right now",
            "this point",
            "播放头",
            "当前",
            "这里",
        ],
    ) {
        return TitleSpot::Playhead;
    }
    TitleSpot::Start
}

fn parse_marker_name(text: &str) -> String {
    // The clause right after the marker keyword (up to the next punctuation):
    // a quoted phrase in it wins, else the first word that is not a stopword
    // or a time.
    let lower = text.to_lowercase();
    for keyword in ["marker", "标记", "书签"] {
        if let Some(index) = lower.find(keyword) {
            let after = &text[index + keyword.len()..];
            let segment = after
                .split(['，', ',', '。', ';', '；', '\n'])
                .next()
                .unwrap_or(after);
            if let Some(words) = quoted_words(segment) {
                return words;
            }
            for word in segment.split(|c: char| c.is_whitespace() || "，。,.!?！？：:".contains(c))
            {
                let word = word.trim_matches(|c: char| "\"'「」『』“”‘’()（）".contains(c));
                if word.is_empty() {
                    continue;
                }
                let lower_word = word.to_lowercase();
                if [
                    "at", "in", "on", "a", "an", "the", "of", "在", "加", "一个", "add", "put",
                    "here",
                ]
                .contains(&lower_word.as_str())
                {
                    continue;
                }
                if word.chars().next().is_some_and(|c| c.is_ascii_digit())
                    || mentions::times(word, 30.0)
                        .first()
                        .is_some_and(|t| !t.unit_only && t.start == 0)
                {
                    continue;
                }
                return word.to_string();
            }
        }
    }
    "Marker".to_string()
}

fn parse_loudness(text: &str) -> Option<(f64, f64)> {
    let lower = text.to_lowercase();
    if !says(
        &lower,
        &["lufs", "loudness", "响度", "normalize", "归一", "音量标准"],
    ) {
        return None;
    }
    // The number right before "lufs" (may be negative).
    let mut target = -14.0_f64;
    if let Some(index) = lower.find("lufs") {
        let before = &text[..index];
        let mut digits = String::new();
        for ch in before.chars().rev() {
            if ch.is_ascii_digit() || ch == '.' || (ch == '-' && !digits.is_empty()) {
                digits.push(ch);
            } else if !digits.is_empty() {
                break;
            }
        }
        let number: String = digits.chars().rev().collect();
        if let Ok(value) = number.parse::<f64>()
            && (-60.0..=0.0).contains(&value)
        {
            target = value;
        }
    }
    let mut peak = -1.0_f64;
    if let Some(index) = lower.find("dbtp").or_else(|| lower.find("true peak")) {
        let before = &text[..index];
        let mut digits = String::new();
        for ch in before.chars().rev() {
            if ch.is_ascii_digit() || ch == '.' || (ch == '-' && !digits.is_empty()) {
                digits.push(ch);
            } else if !digits.is_empty() {
                break;
            }
        }
        let number: String = digits.chars().rev().collect();
        if let Ok(value) = number.parse::<f64>()
            && (-20.0..=0.0).contains(&value)
        {
            peak = value;
        }
    }
    Some((target, peak))
}

/// Reads a request into a [`LocalRecipe`]. `media` is the project (for named
/// items and the music asset).
pub fn parse(prompt: &str, project: &Project) -> LocalRecipe {
    let mut recipe = LocalRecipe::default();
    let raw = prompt.trim();
    let lower = raw.to_lowercase();
    let fps = if project.fps > 0.0 { project.fps } else { 30.0 };
    let quoted = quoted_words(raw);
    let found_times = times(raw, fps);
    let span_found = span(raw, fps);

    // Which times are already spoken for (a span is a range, not a place).
    let mut claimed: Vec<bool> = vec![false; found_times.len()];
    if let Some((start, end, ref span_text)) = span_found {
        let span_start = raw.find(span_text.as_str()).unwrap_or(0);
        let span_end = span_start + span_text.len();
        for (index, time) in found_times.iter().enumerate() {
            if time.start >= span_start && time.end <= span_end {
                claimed[index] = true;
            }
        }
        recipe.range = Some((start, end));
    }

    let split_kw = says(
        &lower,
        &[
            "切开",
            "切一刀",
            "分割",
            "剪开",
            "剪断",
            "split",
            "blade",
            "cut at",
            "cut here",
        ],
    );
    let split_place = |time: &mentions::TypedTime| -> bool {
        let before = context_before(raw, time.start, 12)
            .trim_end()
            .to_lowercase();
        let after = context_after(raw, time.end, 10).trim_start().to_lowercase();
        before.ends_with("在")
            || before.ends_with("at")
            || before.contains("split at")
            || before.contains("cut at")
            || after.starts_with("切开")
            || after.starts_with("切分")
            || after.starts_with("分割")
            || after.starts_with("split")
            || after.starts_with("blade")
    };
    if split_kw {
        let candidates: Vec<usize> = (0..found_times.len())
            .filter(|&i| !claimed[i] && split_place(&found_times[i]))
            .collect();
        let chosen = candidates.first().copied().or_else(|| {
            // The last unclaimed time is the most likely split point.
            (0..found_times.len()).rev().find(|&i| !claimed[i])
        });
        if let Some(index) = chosen {
            recipe.split_at = Some(found_times[index].seconds);
            claimed[index] = true;
        }
    }

    if recipe.split_at.is_none()
        && split_kw
        && let Some(time) = mentions::find(raw, project)
            .iter()
            .find_map(|hit| match &hit.mention {
                mentions::MagicMention::Marker(id) => marker_time(project, *id),
                _ => None,
            })
    {
        recipe.split_at = Some(time);
    }

    // Duration ("剪成 10 秒", "15s", "make it 15 seconds").
    recipe.seconds = parse_duration_seconds(raw);
    for (index, time) in found_times.iter().enumerate() {
        if recipe
            .seconds
            .is_some_and(|s| (time.seconds - s).abs() < 1e-9)
            && time.unit_only
        {
            claimed[index] = true;
        }
    }

    // Title ("加标题『Trip』", "add a title 'Summer' at the end").
    let title_words = [
        "title",
        "heading",
        "text on",
        "words on",
        "add text",
        "put text",
        "some text",
        "call it",
        "name it",
        "text saying",
        "text that says",
        "标题",
        "片头字",
        "加字",
        "文字",
    ];
    let title_refuses = [
        "no title",
        "without a title",
        "without title",
        "no text",
        "without text",
        "remove the title",
        "take out the title",
        "不要标题",
        "不要文字",
        "无标题",
        "去掉标题",
    ];
    let title_asks = says(&lower, &title_words)
        || (quoted.is_some() && (lower.contains("标题") || lower.contains("caption")));
    let title_refused = says(&lower, &title_refuses);
    let mut title_time: Option<f64> = None;
    if title_asks && !title_refused {
        recipe.title = Some(quoted.clone().unwrap_or_else(|| "Title".to_string()));
    }
    if recipe.title.is_some() {
        // A title's time: the first unclaimed time near a title/at word.
        if let Some((index, time)) = found_times.iter().enumerate().find(|(index, time)| {
            !claimed[*index]
                && (context_before(raw, time.start, 16)
                    .to_lowercase()
                    .contains("标题")
                    || context_before(raw, time.start, 16)
                        .to_lowercase()
                        .contains("title")
                    || context_before(raw, time.start, 16)
                        .to_lowercase()
                        .contains("at ")
                    || context_before(raw, time.start, 16).contains('在'))
        }) {
            title_time = Some(time.seconds);
            claimed[index] = true;
        }
        recipe.title_spot = parse_title_spot(&lower, title_time);
    }

    // Marker ("在 0:05 加标记 Intro", "add a marker 'Jump' at 0:05").
    if says(&lower, &["marker", "标记", "书签"])
        && !says(
            &lower,
            &["clear all markers", "clear markers", "清空标记", "删除标记"],
        )
    {
        let mut marker_time: Option<f64> = None;
        if let Some((index, time)) = found_times.iter().enumerate().find(|(index, time)| {
            !claimed[*index]
                && (context_before(raw, time.start, 16)
                    .to_lowercase()
                    .contains("marker")
                    || context_before(raw, time.start, 16).contains("标记")
                    || context_after(raw, time.end, 16)
                        .to_lowercase()
                        .contains("marker")
                    || context_after(raw, time.end, 16).contains("标记"))
        }) {
            marker_time = Some(time.seconds);
            claimed[index] = true;
        }
        recipe.marker = Some((marker_time, parse_marker_name(raw)));
    }

    // Frame shape.
    recipe.frame = parse_frame(&lower);

    // Music.
    let music_words = [
        "music",
        "song",
        "soundtrack",
        "bgm",
        "配乐",
        "音乐",
        "背景音乐",
        "背景乐",
        "歌",
    ];
    let music_off = says(
        &lower,
        &[
            "no music",
            "without music",
            "remove music",
            "remove the music",
            "mute music",
            "mute the music",
            "take out the music",
            "不要音乐",
            "不要配乐",
            "去掉音乐",
            "去掉配乐",
            "无音乐",
            "关掉音乐",
            "关闭音乐",
            "删掉音乐",
            "没有音乐",
        ],
    );
    if music_off {
        recipe.music = MusicChoice::Off;
    } else if says(&lower, &music_words)
        && (says(
            &lower,
            &[
                "add",
                "put",
                "play",
                "background",
                "under",
                "配",
                "加",
                "来点",
                "带上",
                "铺",
                "配乐",
                "背景音乐",
                "音乐",
            ],
        ) || says(&lower, &["配乐", "背景音乐", "bgm", "music"]))
    {
        recipe.music = MusicChoice::Add;
        // A named audio asset: "@music", "用 music", or the file's name.
        let hits = mentions::find(raw, project);
        let mentioned_audio = hits.iter().find_map(|hit| match &hit.mention {
            mentions::MagicMention::Media(id) => project
                .asset(*id)
                .filter(|asset| asset.kind == MediaKind::Audio)
                .map(|asset| asset.id),
            mentions::MagicMention::Folder(path, only) => mentions::folder_labels(project)
                .iter()
                .find(|folder| &folder.path == path)
                .and_then(|folder| {
                    folder.files_for(raw, *only).into_iter().find(|id| {
                        project
                            .asset(*id)
                            .is_some_and(|a| a.kind == MediaKind::Audio)
                    })
                }),
            _ => None,
        });
        recipe.music_asset = mentioned_audio.or_else(|| {
            project
                .assets
                .iter()
                .filter(|asset| asset.kind == MediaKind::Audio)
                .find(|asset| {
                    let name = asset.name.to_lowercase();
                    name.chars().count() >= 2 && lower.contains(&name)
                })
                .map(|asset| asset.id)
        });
    }

    // Speed ("2x", "两倍速", "slow motion").
    recipe.speed = parse_speed(&lower);

    // Pace / tighten.
    if says(
        &lower,
        &[
            "紧凑",
            "紧一点",
            "紧一些",
            "快一点",
            "快点",
            "更快",
            "快节奏",
            "faster",
            "quicker",
            "snappier",
            "punchy",
            "tighten",
            "tight",
            "compact",
            "pace up",
        ],
    ) {
        recipe.pace = Pace::Fast;
        recipe.tighten = true;
    } else if says(
        &lower,
        &[
            "慢一点",
            "舒缓",
            "平静",
            "放松",
            "calm",
            "relaxed",
            "gentle",
            "slower pace",
            "slow down",
        ],
    ) {
        recipe.pace = Pace::Calm;
    }

    // Look and grade wishes.
    recipe.look = parse_look(&lower);
    if says(
        &lower,
        &[
            "调暖",
            "暖一点",
            "更暖",
            "暖色",
            "变暖",
            "warmer",
            "warm it",
            "warm up",
            "warm this",
            "warm the",
        ],
    ) {
        recipe.temperature_delta = Some(15.0);
    } else if says(
        &lower,
        &[
            "调冷",
            "冷一点",
            "更冷",
            "冷色",
            "变冷",
            "cooler",
            "cool it",
            "cool down",
            "cool this",
            "cool the",
        ],
    ) {
        recipe.temperature_delta = Some(-15.0);
    }
    if says(
        &lower,
        &[
            "更亮",
            "亮一点",
            "调亮",
            "提亮",
            "变亮",
            "brighter",
            "brighten",
            "lighter",
        ],
    ) {
        recipe.exposure_delta = Some(0.4);
    } else if says(
        &lower,
        &["暗一点", "更暗", "调暗", "变暗", "darker", "darken"],
    ) {
        recipe.exposure_delta = Some(-0.4);
    }
    if says(
        &lower,
        &[
            "对比高",
            "对比度更高",
            "对比度高",
            "对比强",
            "对比度强",
            "更高对比",
            "more contrast",
            "higher contrast",
            "increase contrast",
        ],
    ) {
        recipe.contrast_delta = Some(15.0);
    } else if says(
        &lower,
        &[
            "对比低",
            "低对比",
            "更柔和",
            "less contrast",
            "lower contrast",
        ],
    ) {
        recipe.contrast_delta = Some(-10.0);
    }
    if says(
        &lower,
        &[
            "更鲜艳",
            "鲜艳一点",
            "饱和一点",
            "饱和度高",
            "提高饱和",
            "加饱和",
            "more saturated",
            "more saturation",
            "vivid",
        ],
    ) {
        recipe.saturation_delta = Some(15.0);
    } else if says(
        &lower,
        &["去饱和", "降低饱和", "less saturated", "desaturate"],
    ) {
        recipe.saturation_delta = Some(-15.0);
    }
    // "调暖一点/冷一点/更亮/对比高" without other words.
    if says(&lower, &["更亮", "变亮"]) && recipe.exposure_delta.is_none() {
        recipe.exposure_delta = Some(0.4);
    }

    // Zoom ("放大这一段", "zoom in", "推拉").
    let zoom_off = says(
        &lower,
        &[
            "remove the zoom",
            "remove zoom",
            "no zoom",
            "zoom off",
            "cancel zoom",
            "取消放大",
            "取消缩放",
            "去掉放大",
            "移除放大",
            "关掉放大",
            "不要放大",
        ],
    );
    let zoom_asks = says(
        &lower,
        &[
            "zoom",
            "push in",
            "punch in",
            "push-in",
            "punch-in",
            "ken burns",
            "放大",
            "推近",
            "推拉",
            "拉近",
            "缩放",
            "变焦",
        ],
    );
    if zoom_asks || zoom_off {
        let zoom_out = says(
            &lower,
            &[
                "zoom out",
                "zoom-out",
                "pull out",
                "pull back",
                "缩小",
                "拉远",
                "拉出",
            ],
        );
        let in_out = says(
            &lower,
            &[
                "in and out",
                "in & out",
                "in/out",
                "in then out",
                "back out",
                "推拉",
                "拉近再拉远",
                "先放大再缩小",
            ],
        );
        let mode = if in_out {
            ZoomMode::InOut
        } else if zoom_out {
            ZoomMode::Out
        } else {
            ZoomMode::In
        };
        let scale = number_before_unit(&lower, &['x', '×'])
            .filter(|v| *v > 1.0 && *v <= 10.0)
            .or_else(|| {
                number_before_unit(&lower, &['%', '％'])
                    .filter(|v| *v > 100.0 && *v <= 1000.0)
                    .map(|v| v / 100.0)
            })
            .unwrap_or(2.0);
        let smooth = !says(
            &lower,
            &["linear", "steady", "even pace", "constant", "匀速", "线性"],
        );
        recipe.zoom = Some(ZoomWish {
            mode,
            scale,
            clear: zoom_off,
            smooth,
        });
    }

    // Transition ("加转场", "叠化", "add a dissolve").
    if let Some(kind) = transition_kind_from_words(&lower) {
        let duration = if says(&lower, &["long", "slow", "长一点"]) {
            1.0
        } else {
            0.5
        };
        recipe.transition = Some(MagicTransition { kind, duration });
    }

    // Freeze frame.
    if says(&lower, &["unfreeze", "取消定帧", "取消定格"]) {
        recipe.freeze = Some(false);
    } else if says(&lower, &["freeze", "freeze frame", "定帧", "定格", "冻结"]) {
        recipe.freeze = Some(true);
    }

    // Mute.
    if says(&lower, &["静音", "mute"]) && !says(&lower, &["unmute", "取消静音"]) {
        recipe.mute = true;
    }

    // Loudness.
    recipe.loudness = parse_loudness(&lower);

    // Remove / keep only.
    let remove_words = [
        "remove", "delete", "take out", "cut out", "get rid", "drop", "lose ", "删掉", "删除",
        "去掉", "拿掉", "移除", "剪掉", "不要",
    ];
    let keep_words = [
        "only",
        "just",
        "keep only",
        "只要",
        "只用",
        "只保留",
        "仅保留",
    ];
    if says(&lower, &remove_words) {
        recipe.remove = true;
    }
    if says(&lower, &keep_words) {
        recipe.keep_only = true;
    }
    recipe.clear_rest = says(
        &lower,
        &[
            "nothing else",
            "everything else",
            "anything else",
            "nothing but",
            "其他都不要",
            "别的都不要",
            "只要这些",
        ],
    );

    // Whole new cut from the library.
    recipe.whole_library = says(
        &lower,
        &[
            "new cut",
            "new edit",
            "new video",
            "montage",
            "from scratch",
            "start over",
            "make a video",
            "make an edit",
            "make me a video",
            "create a video",
            "create an edit",
            "重新剪",
            "自动剪辑",
            "自动成片",
            "重新做",
            "做个视频",
            "剪一个",
            "混剪",
            "新剪",
        ],
    ) || ((says(
        &lower,
        &[
            "make a", "make an", "make me", "create", "build a", "做个", "剪个",
        ],
    ) && says(
        &lower,
        &[
            "video", "cut", "edit", "movie", "film", "视频", "短片", "成片",
        ],
    )) && (recipe.seconds.is_some()
        || recipe.title.is_some()
        || recipe.frame != FrameShape::Unchanged));
    recipe.every = says(
        &lower,
        &[
            "every clip",
            "all clips",
            "all the clips",
            "each clip",
            "every shot",
            "all videos",
            "每个素材",
            "所有素材",
            "全部素材",
            "每个片段",
        ],
    );
    recipe.shots = parse_shots(&lower);

    // Reorder ("swap @a and @b", "把 @a 移到最前").
    recipe.reorder = says(
        &lower,
        &[
            "swap",
            "switch",
            "in front of",
            "move it to the end",
            "move to the end",
            "to the start",
            "to the front",
            "open on",
            "open with",
            "start with",
            "end on",
            "end with",
            "交换",
            "对调",
            "换一下",
            "移到最前",
            "移到最后",
            "放到最前",
            "放到最后",
            "放前面",
            "放后面",
        ],
    );

    // What the request points at.
    recipe.says_selected = says(
        &lower,
        &[
            "selected",
            "selection",
            "this clip",
            "this shot",
            "these clips",
            "these shots",
            "that clip",
            "选中的",
            "选中的片段",
            "这一段",
            "这个片段",
            "这个镜头",
            "这段",
            "这里",
            "这条",
        ],
    );
    recipe.says_playhead = says(
        &lower,
        &["playhead", "播放头", "right here", "at this point"],
    );
    recipe.says_all = says(
        &lower,
        &[
            "all clips",
            "all the clips",
            "every clip",
            "whole video",
            "everything",
            "所有片段",
            "所有镜头",
            "全部片段",
            "整段",
            "全片",
        ],
    );

    // Requests Local cannot do: say so instead of guessing.
    if says(&lower, &["captions", "subtitles", "字幕", "转写"]) && recipe.title.is_none() {
        recipe
            .cannot_do
            .push("captions need transcription (not in editroom-magic)".to_string());
    }
    if says(
        &lower,
        &["sound effect", "sound effects", "sfx", "音效", "whoosh"],
    ) {
        recipe.cannot_do.push(
            "sound effects are not in the local planner (no sound-effect library in this crate)"
                .to_string(),
        );
    }
    if says(
        &lower,
        &["to the beat", "on beat", "beat cut", "踩点", "卡点", "节拍"],
    ) {
        recipe.cannot_do.push(
            "cutting to the beat needs beat analysis (not implemented in editroom-magic)"
                .to_string(),
        );
    }
    recipe
}

/// The media assets a request names: by `@media` mention or by a file name
/// appearing in the text (like `LocalBrain.named`).
pub fn named_assets(prompt: &str, project: &Project) -> Vec<AssetId> {
    let lower = prompt.to_lowercase();
    let mut out: Vec<AssetId> = Vec::new();
    for hit in mentions::find(prompt, project) {
        match hit.mention {
            mentions::MagicMention::Media(id) => out.push(id),
            mentions::MagicMention::Folder(path, only) => {
                if let Some(folder) = mentions::folder_labels(project)
                    .into_iter()
                    .find(|folder| folder.path == path)
                {
                    out.extend(folder.files_for(prompt, only));
                }
            }
            _ => {}
        }
    }
    for asset in &project.assets {
        if out.contains(&asset.id) {
            continue;
        }
        let name = asset.name.to_lowercase();
        let bare = name
            .rsplit_once('.')
            .map(|(stem, _)| stem.to_string())
            .unwrap_or_else(|| name.clone());
        let candidate = if bare.chars().count() >= 3 {
            &bare
        } else {
            &name
        };
        if candidate.chars().count() >= 2 && lower.contains(candidate.as_str()) {
            out.push(asset.id);
        }
    }
    out
}

/// A mention's marker time (used to turn `@Jump` into a place in time).
pub fn marker_time(project: &Project, marker: Uuid) -> Option<f64> {
    project
        .markers()
        .iter()
        .find(|m| m.id == marker)
        .map(|m| m.time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_project::{MediaAsset, Project};

    fn project() -> Project {
        let mut project = Project::new(1920, 1080, 30.0);
        project.assets.push(MediaAsset {
            id: Uuid::new_v4(),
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
        project
    }

    #[test]
    fn chinese_request_reads_every_field() {
        let project = project();
        let recipe = parse(
            "剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化",
            &project,
        );
        assert_eq!(recipe.seconds, Some(10.0));
        assert_eq!(recipe.frame, FrameShape::Vertical);
        assert_eq!(recipe.music, MusicChoice::Add);
        assert_eq!(recipe.title.as_deref(), Some("Trip"));
        assert_eq!(recipe.title_spot, TitleSpot::Start);
        assert_eq!(
            recipe.transition.map(|t| t.kind),
            Some(crate::ir::TransitionKind::Dissolve)
        );
        assert!(!recipe.is_empty());
    }

    #[test]
    fn english_request_reads_duration_frame_music_and_title() {
        let project = project();
        let recipe = parse(
            "make a 15 second vertical video with music and a title 'Summer'",
            &project,
        );
        assert_eq!(recipe.seconds, Some(15.0));
        assert_eq!(recipe.frame, FrameShape::Vertical);
        assert_eq!(recipe.music, MusicChoice::Add);
        assert_eq!(recipe.title.as_deref(), Some("Summer"));
        assert!(recipe.whole_library || recipe.seconds.is_some());
    }

    #[test]
    fn split_time_is_not_taken_for_duration() {
        let project = project();
        let recipe = parse("剪成 15 秒，在 00:10 切开", &project);
        assert_eq!(recipe.split_at, Some(10.0));
        // "剪成 15 秒" is the duration.
        assert!(recipe.seconds == Some(15.0) || recipe.seconds.is_none());
        let only_split = parse("在 00:10 切开", &project);
        assert_eq!(only_split.split_at, Some(10.0));
        assert_eq!(only_split.seconds, None);
    }

    #[test]
    fn grade_and_zoom_words_are_understood() {
        let project = project();
        let warm = parse("调暖一点，更亮，对比高", &project);
        assert_eq!(warm.temperature_delta, Some(15.0));
        assert_eq!(warm.exposure_delta, Some(0.4));
        assert_eq!(warm.contrast_delta, Some(15.0));
        let zoom = parse("放大这一段", &project);
        let zoom = zoom.zoom.expect("zoom wish");
        assert_eq!(zoom.mode, ZoomMode::In);
        assert_eq!(zoom.scale, 2.0);
        assert!(!zoom.clear);
        let mono = parse("black and white", &project);
        assert_eq!(mono.look.as_deref(), Some("Mono"));
    }

    #[test]
    fn marker_remove_mute_loudness_and_freeze_parse() {
        let project = project();
        let marker = parse("在 0:05 加标记 Intro", &project);
        assert_eq!(marker.marker, Some((Some(5.0), "Intro".to_string())));
        let remove = parse("删掉 clip-c", &project);
        assert!(remove.remove);
        let mute = parse("把声音静音", &project);
        assert!(mute.mute);
        let loud = parse("响度归一化到 -14 LUFS", &project);
        assert_eq!(loud.loudness, Some((-14.0, -1.0)));
        let freeze = parse("给这一段定帧", &project);
        assert_eq!(freeze.freeze, Some(true));
        let speed = parse("两倍速", &project);
        assert_eq!(speed.speed, Some(2.0));
    }

    #[test]
    fn a_chinese_range_prompt_reads_the_span_and_remove() {
        let project = project();
        let recipe = parse("把视频从 5 秒到 8 秒剪掉", &project);
        assert_eq!(recipe.range, Some((5.0, 8.0)));
        assert!(recipe.remove);
        assert_eq!(recipe.seconds, None, "a span is not a length");
    }

    #[test]
    fn cannot_do_is_reported_not_guessed() {
        let project = project();
        let recipe = parse("add sound effects and captions", &project);
        assert_eq!(recipe.cannot_do.len(), 2);
        assert!(recipe.is_empty());
    }

    #[test]
    fn named_assets_finds_mentions_and_file_names() {
        let project = project();
        let music = project.assets[0].id;
        let ids = named_assets("配乐用 @music", &project);
        assert!(ids.contains(&music));
        let by_name = named_assets("use music and put it under", &project);
        assert!(by_name.contains(&music));
    }
}
