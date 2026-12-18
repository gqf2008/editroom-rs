//! The caption track and caption layout, translated from the original
//! `Model/Captions.swift`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::model::Clip;
use crate::text::{Rgba, TextShadow};

/// The caption track: one per sequence, above the video tracks (original
/// `CaptionTrack`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CaptionTrack {
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub style: CaptionStyle,
    /// Fields this crate doesn't model yet, kept verbatim.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

/// Which edge of a caption sits at `x` (original `CaptionAlign`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptionAlign {
    Left,
    Center,
    Right,
}

/// How every caption looks: one style for the whole track (original
/// `CaptionStyle`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptionStyle {
    /// Point size relative to a 1080px frame's shorter side.
    #[serde(default = "default_caption_size")]
    pub size: f64,
    /// Where the captions sit, as a fraction down the frame (their middle).
    #[serde(default = "default_caption_y")]
    pub y: f64,
    /// The word being said lights up.
    #[serde(default = "default_true")]
    pub highlight: bool,
    #[serde(rename = "textColor", default = "white")]
    pub text_color: Rgba,
    #[serde(rename = "highlightColor", default = "default_highlight_color")]
    pub highlight_color: Rgba,
    /// A dark edge around the letters, so they read over anything.
    #[serde(default = "default_true")]
    pub outline: bool,
    #[serde(rename = "outlineColor", default = "black")]
    pub outline_color: Rgba,
    /// Font family; `None` is the heavy system font.
    #[serde(rename = "fontName", default, skip_serializing_if = "Option::is_none")]
    pub font_name: Option<String>,
    /// With a font: its bold face (`None` is bold).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    /// Space added between letters, as a percentage of the size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    /// A soft shadow under the letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TextShadow>,
    /// Which edge of the caption sits at `x`; `None` is its middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<CaptionAlign>,
    /// Where the captions sit across the frame, as a fraction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    /// Words appear as they're said, the caption filling in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal: Option<bool>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

fn default_caption_size() -> f64 {
    64.0
}

fn default_caption_y() -> f64 {
    0.78
}

fn default_true() -> bool {
    true
}

fn white() -> Rgba {
    Rgba::WHITE
}

fn black() -> Rgba {
    Rgba::BLACK
}

fn default_highlight_color() -> Rgba {
    Rgba {
        r: 1.0,
        g: 0.84,
        b: 0.25,
        a: 1.0,
    }
}

impl Default for CaptionStyle {
    fn default() -> Self {
        CaptionStyle {
            size: 64.0,
            y: 0.78,
            highlight: true,
            text_color: Rgba::WHITE,
            highlight_color: default_highlight_color(),
            outline: true,
            outline_color: Rgba::BLACK,
            font_name: None,
            bold: None,
            tracking: None,
            shadow: None,
            align: None,
            x: None,
            reveal: None,
            other: BTreeMap::new(),
        }
    }
}

impl CaptionStyle {
    pub const SIZE_RANGE: (f64, f64) = (28.0, 400.0);
    pub const TRACKING_RANGE: (f64, f64) = (-50.0, 100.0);

    pub fn is_bold(&self) -> bool {
        self.bold.unwrap_or(true)
    }

    pub fn alignment(&self) -> CaptionAlign {
        self.align.unwrap_or(CaptionAlign::Center)
    }

    pub fn across(&self) -> f64 {
        self.x
            .unwrap_or_else(|| Self::resting_across(self.alignment()))
    }

    /// Where captions sit until they're moved (original `restingAcross`).
    pub fn resting_across(align: CaptionAlign) -> f64 {
        match align {
            CaptionAlign::Left => 0.07,
            CaptionAlign::Right => 0.93,
            CaptionAlign::Center => 0.5,
        }
    }

    pub fn reveals(&self) -> bool {
        self.reveal == Some(true)
    }

    pub fn shows_shadow(&self) -> bool {
        self.shadow.as_ref().is_some_and(|s| s.on)
    }
}

/// A change to one word of a file's transcript, made on a caption (original
/// `CaptionFix`). Kept by file, so a fix shows wherever that file is used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptionFix {
    /// The word's start in the file, which identifies it.
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub text: String,
    /// Joined to the word before: its time goes to that word, whose text
    /// says them both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<bool>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

/// A word from a file's transcript (original `Transcript.Word`).
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptWord {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// One word of a caption block (original `CaptionBlock.Word`).
#[derive(Debug, Clone, PartialEq)]
pub struct CaptionWord {
    /// Timeline times.
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// The word's start in its file, for fixes.
    pub source: f64,
    /// The words in the file it stands for.
    pub covers: Vec<f64>,
}

/// One caption: a few words shown together (original `CaptionBlock`).
#[derive(Debug, Clone, PartialEq)]
pub struct CaptionBlock {
    pub clip_id: Uuid,
    pub asset_id: Uuid,
    pub start: f64,
    pub end: f64,
    pub words: Vec<CaptionWord>,
}

impl CaptionBlock {
    /// The block's stable id: clip id and the first word's file time in
    /// milliseconds, truncated as Swift's `Int((source) * 1000)` does.
    pub fn id(&self) -> String {
        format!(
            "{}@{}",
            self.clip_id.to_string().to_uppercase(),
            (self.words.first().map(|w| w.source).unwrap_or(0.0) * 1000.0) as i64
        )
    }

    pub fn text(&self) -> String {
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The words in the file the caption stands for, in order.
    pub fn covered(&self) -> Vec<f64> {
        let mut out: Vec<f64> = Vec::new();
        for w in &self.words {
            for c in &w.covers {
                if out.last() != Some(c) && !out.contains(c) {
                    out.push(*c);
                }
            }
        }
        out
    }
}

/// Which words come out of a file's transcript for a caption fix list.
pub fn caption_words_in_clip(
    clip: &Clip,
    words: &[TranscriptWord],
    fixes: &[CaptionFix],
) -> Vec<CaptionWord> {
    let s0 = clip.source_start;
    let s1 = s0 + clip.source_length();
    let at = |s: f64| (clip.start + clip.timeline_span(s0, s)).clamp(clip.start, clip.end());
    let mut entries: Vec<CaptionWord> = Vec::new();
    let mut previous: Option<f64> = None;
    for w in words {
        let mid = (w.start + w.end) / 2.0;
        if !(mid >= s0 && mid < s1) {
            continue;
        }
        let prev = previous;
        previous = Some(w.start);
        let fix = fixes.iter().find(|f| (f.start - w.start).abs() < 0.0005);
        let a = at(w.start.max(s0));
        let b = at(w.end.min(s1));
        if fix.and_then(|f| f.merged) == Some(true) {
            if let Some(p) = prev
                && let Some(last) = entries.last_mut()
                && last.covers.last() == Some(&p)
            {
                last.end = last.end.max(b);
                last.covers.push(w.start);
            }
            continue;
        }
        let text = fix
            .map(|f| f.text.clone())
            .unwrap_or_else(|| w.text.clone());
        if text.trim().is_empty() || b <= a {
            continue;
        }
        entries.push(CaptionWord {
            start: a,
            end: b,
            text,
            source: w.start,
            covers: vec![w.start],
        });
    }
    // A retyped word with several words in it: they share its time, by length.
    let mut heard: Vec<CaptionWord> = Vec::new();
    for e in entries {
        let parts: Vec<&str> = e.text.split_whitespace().collect();
        if parts.len() <= 1 {
            heard.push(e);
            continue;
        }
        let weights: Vec<f64> = parts
            .iter()
            .map(|p| p.chars().count() as f64 + 1.0)
            .collect();
        let total: f64 = weights.iter().sum();
        let mut t = e.start;
        for (part, wt) in parts.iter().zip(weights) {
            let d = (e.end - e.start) * wt / total;
            heard.push(CaptionWord {
                start: t,
                end: t + d,
                text: (*part).to_owned(),
                source: e.source,
                covers: e.covers.clone(),
            });
            t += d;
        }
    }
    heard
}

/// Lays out the captions: each captioned clip's words, where they're said on
/// the timeline, in short phrases that read at a glance (original
/// `CaptionLayout`).
pub struct CaptionLayout;

impl CaptionLayout {
    pub const MAX_CHARS: usize = 26;
    pub const MAX_SECONDS: f64 = 2.6;
    pub const PAUSE: f64 = 0.5;

    /// All captions for the project, using `transcript` to look up a file's
    /// words (original `CaptionLayout.blocks`).
    pub fn blocks(
        project: &crate::Project,
        transcript: &dyn Fn(Uuid) -> Option<Vec<TranscriptWord>>,
    ) -> Vec<CaptionBlock> {
        let mut out: Vec<CaptionBlock> = Vec::new();
        for clip in project.captioned_clips() {
            let Some(asset_id) = clip.asset_id else {
                continue;
            };
            let Some(words) = transcript(asset_id) else {
                continue;
            };
            if words.is_empty() {
                continue;
            }
            let fixes = project
                .caption_fixes
                .as_ref()
                .and_then(|m| m.get(&asset_id))
                .cloned()
                .unwrap_or_default();
            out.extend(Self::blocks_for_clip(clip, asset_id, &words, &fixes));
        }
        out.sort_by(|a, b| {
            a.start
                .partial_cmp(&b.start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for i in 0..out.len().saturating_sub(1) {
            if out[i].end > out[i + 1].start {
                let next = out[i + 1].start;
                // Original: `out[i].end = max(out[i].start + 0.05, out[i + 1].start)`.
                out[i].end = (out[i].start + 0.05).max(next);
            }
        }
        out
    }

    fn phrases(run: &[CaptionWord]) -> Vec<Vec<CaptionWord>> {
        let Some(first) = run.first() else {
            return Vec::new();
        };
        let last = run.last().expect("non-empty");
        let mut ends: Vec<usize> = Vec::new();
        let mut total = 0usize;
        for (i, w) in run.iter().enumerate() {
            total += w.text.chars().count() + usize::from(i > 0);
            ends.push(total);
        }
        let by_chars = total.div_ceil(Self::MAX_CHARS);
        let by_time = ((last.end - first.start) / Self::MAX_SECONDS).ceil() as usize;
        let n = run.len().min(by_chars.max(by_time).max(1));
        if n <= 1 {
            return vec![run.to_vec()];
        }
        let mut cuts: Vec<usize> = Vec::new();
        let mut from = 0usize;
        for k in 1..n {
            let target = total as f64 * k as f64 / n as f64;
            let limit = run.len().saturating_sub(n - k).saturating_sub(1);
            let mut best: Option<usize> = None;
            let mut best_score = f64::INFINITY;
            if from <= limit {
                for i in from..=limit {
                    if run[i].source == run[i + 1].source {
                        continue;
                    }
                    let mut score = (ends[i] as f64 - target).abs();
                    if run[i].text.ends_with(',') {
                        score -= 6.0;
                    }
                    if score < best_score {
                        best_score = score;
                        best = Some(i);
                    }
                }
            }
            match best {
                None => break,
                Some(b) => {
                    cuts.push(b);
                    from = b + 1;
                    if from >= run.len() {
                        break;
                    }
                }
            }
        }
        let mut out: Vec<Vec<CaptionWord>> = Vec::new();
        let mut start = 0usize;
        for c in cuts.into_iter().chain(std::iter::once(run.len() - 1)) {
            out.push(run[start..=c].to_vec());
            start = c + 1;
        }
        out
    }

    /// The caption blocks for one captioned clip (original `blocks(for:...)`).
    pub fn blocks_for_clip(
        clip: &Clip,
        asset_id: Uuid,
        words: &[TranscriptWord],
        fixes: &[CaptionFix],
    ) -> Vec<CaptionBlock> {
        let heard = caption_words_in_clip(clip, words, fixes);
        // Runs of talking: broken by a pause or the end of a sentence.
        let mut runs: Vec<Vec<CaptionWord>> = Vec::new();
        for w in heard {
            let joins = runs.last().and_then(|r| r.last()).is_some_and(|last| {
                w.start - last.end < Self::PAUSE
                    && !(last.text.ends_with('.')
                        || last.text.ends_with('?')
                        || last.text.ends_with('!'))
            });
            if joins {
                runs.last_mut().expect("non-empty").push(w);
            } else {
                runs.push(vec![w]);
            }
        }
        let groups: Vec<Vec<CaptionWord>> = runs.iter().flat_map(|r| Self::phrases(r)).collect();
        let mut out: Vec<CaptionBlock> = Vec::new();
        for (i, g) in groups.iter().enumerate() {
            let (Some(first), Some(last)) = (g.first(), g.last()) else {
                continue;
            };
            let next = if i + 1 < groups.len() {
                groups[i + 1][0].start
            } else {
                clip.end()
            };
            let held = (last.end + 0.25).max(first.start + 0.6);
            let end = next.min(clip.end()).min(held);
            out.push(CaptionBlock {
                clip_id: clip.id,
                asset_id,
                start: first.start,
                end: end.max(last.end),
                words: g.clone(),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(start: f64, end: f64, text: &str) -> TranscriptWord {
        TranscriptWord {
            start,
            end,
            text: text.to_owned(),
        }
    }

    fn clip_fixture(track: Uuid, kind: crate::ClipKind, start: f64, duration: f64) -> Clip {
        Clip {
            id: Uuid::new_v4(),
            track_id: track,
            kind,
            start,
            duration,
            ..Clip::default()
        }
    }

    #[test]
    fn caption_style_defaults_and_helpers() {
        let style: CaptionStyle = serde_json::from_str(r#"{"size":48,"future":1}"#).expect("style");
        assert_eq!(style.size, 48.0);
        assert_eq!(style.y, 0.78);
        assert!(style.highlight);
        assert!(style.outline);
        assert!(style.is_bold());
        assert_eq!(style.alignment(), CaptionAlign::Center);
        assert_eq!(style.across(), 0.5);
        assert_eq!(CaptionStyle::resting_across(CaptionAlign::Left), 0.07);
        assert_eq!(CaptionStyle::resting_across(CaptionAlign::Right), 0.93);
        assert!(!style.reveals());
        assert!(!style.shows_shadow());
        assert_eq!(style.other.get("future"), Some(&Value::from(1)));
        let json = serde_json::to_value(&style).expect("json");
        assert!(
            json.get("fontName").is_none(),
            "unset optional stays absent"
        );
        assert_eq!(json["textColor"]["a"], 1.0);
        assert_eq!(json["highlightColor"]["g"], 0.84);

        let track: CaptionTrack = serde_json::from_str(r#"{"hidden":true}"#).expect("track");
        assert!(track.hidden);
        assert_eq!(track.style, CaptionStyle::default());
    }

    #[test]
    fn caption_fixes_inside_layout_split_join_and_retype() {
        let clip = clip_fixture(Uuid::nil(), crate::ClipKind::Audio, 0.0, 10.0);
        let words = vec![
            word(0.0, 0.5, "hello"),
            word(0.6, 1.0, "world"),
            word(1.2, 1.5, "again"),
        ];
        let fixes = vec![
            CaptionFix {
                start: 0.0,
                text: "hi".into(),
                merged: None,
                other: BTreeMap::new(),
            },
            CaptionFix {
                start: 1.2,
                text: "".into(),
                merged: None,
                other: BTreeMap::new(),
            },
        ];
        let heard = caption_words_in_clip(&clip, &words, &fixes);
        assert_eq!(heard.len(), 2, "the deleted word is left out");
        assert_eq!(heard[0].text, "hi");
        assert_eq!(heard[1].text, "world");
        assert!(heard[0].covers == vec![0.0]);

        let merged = vec![CaptionFix {
            start: 0.6,
            text: "".into(),
            merged: Some(true),
            other: BTreeMap::new(),
        }];
        let heard = caption_words_in_clip(&clip, &words, &merged);
        assert_eq!(heard.len(), 2);
        assert_eq!(heard[0].text, "hello");
        assert_eq!(heard[0].end, 1.0, "joined word shares its time");
        assert_eq!(heard[0].covers, vec![0.0, 0.6]);

        // A retyped word with several words shares its time by length.
        let retyped = vec![CaptionFix {
            start: 0.6,
            text: "big world".into(),
            merged: None,
            other: BTreeMap::new(),
        }];
        let heard = caption_words_in_clip(&clip, &words, &retyped);
        assert_eq!(heard.len(), 4);
        assert_eq!(heard[1].text, "big");
        assert_eq!(heard[2].text, "world");
        assert!(heard[1].end <= heard[2].start + 1e-12);
    }

    #[test]
    fn block_id_truncates_the_source_time_like_swift() {
        let clip_id = Uuid::parse_str("AAAAAAAA-0000-4000-8000-000000000001").expect("uuid");
        let block = CaptionBlock {
            clip_id,
            asset_id: Uuid::nil(),
            start: 0.0,
            end: 1.0,
            words: vec![CaptionWord {
                start: 0.0,
                end: 1.0,
                text: "x".into(),
                source: 0.5005,
                covers: vec![0.5005],
            }],
        };
        assert_eq!(
            block.id(),
            "AAAAAAAA-0000-4000-8000-000000000001@500",
            "Swift Int(0.5005 * 1000) truncates to 500"
        );
    }

    #[test]
    fn overlapping_captions_give_way_but_keep_fifty_milliseconds() {
        let mut project = crate::Project::new(1920, 1080, 30.0);
        let track = project.audio_tracks[0].id;
        let mut clips = Vec::new();
        let mut asset_ids = Vec::new();
        for start in [0.0_f64, 0.02] {
            let asset_id = Uuid::new_v4();
            let mut c = clip_fixture(track, crate::ClipKind::Audio, start, 3.0);
            c.asset_id = Some(asset_id);
            c.captioned = Some(true);
            asset_ids.push(asset_id);
            clips.push(c);
        }
        project.clips.extend(clips);
        project.captions = Some(CaptionTrack::default());
        let blocks = CaptionLayout::blocks(&project, &|id| {
            if asset_ids.contains(&id) {
                Some(vec![word(0.0, 1.0, "hi")])
            } else {
                None
            }
        });
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].start, 0.0);
        assert_eq!(blocks[1].start, 0.02);
        assert_eq!(
            blocks[0].end, 0.05,
            "overlap: max(start + 0.05, next.start) = 0.05 even past the next block's start"
        );
    }

    #[test]
    fn layout_breaks_runs_on_pauses_and_sentences() {
        let mut project = crate::Project::new(1920, 1080, 30.0);
        let audio_track = project.audio_tracks[0].id;
        let asset_id = Uuid::new_v4();
        let mut clip = clip_fixture(audio_track, crate::ClipKind::Audio, 0.0, 10.0);
        clip.asset_id = Some(asset_id);
        clip.captioned = Some(true);
        let clip_id = clip.id;
        project.clips.push(clip);
        project.captions = Some(CaptionTrack::default());

        let words = vec![
            word(0.0, 0.3, "one"),
            word(0.4, 0.8, "two."),
            word(1.4, 1.8, "three"),
            word(2.0, 2.4, "four"),
        ];
        let blocks = CaptionLayout::blocks(&project, &|id| {
            if id == asset_id {
                Some(words.clone())
            } else {
                None
            }
        });
        assert!(
            blocks.len() >= 2,
            "sentence break and pause split runs: {blocks:?}"
        );
        let first = &blocks[0];
        assert_eq!(first.clip_id, clip_id);
        assert_eq!(first.text(), "one two.");
        assert!(blocks[1].start >= first.start);
        assert!(first.id().starts_with(&clip_id.to_string().to_uppercase()));
        assert_eq!(first.covered(), vec![0.0, 0.4]);
        assert!(blocks.iter().all(|b| b.start < b.end));
        for pair in blocks.windows(2) {
            assert!(pair[0].end <= pair[1].start + 1e-9, "blocks do not overlap");
        }
    }
}
