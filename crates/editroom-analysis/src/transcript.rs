//! Transcript data and pure search over it.
//!
//! The types mirror the original app's `Transcript` (`Engine/Transcripts.swift`):
//! every word with its time in the file, plus the sentence/segment view, the
//! text, and the phrase-matching helpers (`says`, `snippet`, `occurrences`)
//! with the same tokenisation and "while typing" prefix rule. The original
//! gets its words from Apple's on-device `SpeechTranscriber`; here they come
//! from a whisper-compatible CLI (see `whisper_cli`), kept in the same shape
//! so a transcript cached on one platform is readable on another.

use serde::{Deserialize, Serialize};

/// One recognised word and when it is said (seconds in the file).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// Word confidence (0..=1) when the provider reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

/// A stretch of speech: one provider segment, or one sentence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// A time range in the file, in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeRange {
    pub start: f64,
    pub end: f64,
}

impl TimeRange {
    /// A range `[start, end)`; reversed ends are swapped.
    pub fn new(start: f64, end: f64) -> Self {
        if start <= end {
            TimeRange { start, end }
        } else {
            TimeRange {
                start: end,
                end: start,
            }
        }
    }

    /// Whether `[start, end]` overlaps the range (end-exclusive on `end`).
    pub fn overlaps(&self, start: f64, end: f64) -> bool {
        start < self.end && end > self.start
    }

    /// Whether an instant lies in the range (end-exclusive).
    pub fn contains(&self, t: f64) -> bool {
        t >= self.start && t < self.end
    }
}

/// A whole file's transcript: words (with times), the provider's segments and
/// where it came from.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Transcript {
    #[serde(default)]
    pub language: String,
    /// Provider name, e.g. `"whisper-cli"`.
    #[serde(default)]
    pub provider: String,
    /// Provider version used to make it (part of the cache key).
    #[serde(default)]
    pub provider_version: String,
    #[serde(default)]
    pub words: Vec<Word>,
    #[serde(default)]
    pub segments: Vec<Segment>,
}

/// Why a phrase matched, with a few words either side (`Transcript.snippet`).
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptSnippet {
    /// Words before the phrase, ending in `…` when the match is not at the start.
    pub before: String,
    /// The words that matched.
    pub matched: String,
    /// Words after the phrase, ending in `…` when the match is not at the end.
    pub after: String,
}

/// One place a phrase is said, with its time and surrounding words
/// (`Transcript.occurrences`).
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptOccurrence {
    pub start: f64,
    pub end: f64,
    pub context: String,
}

/// A search hit inside one transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptHit {
    /// Start of the first matched word.
    pub start: f64,
    /// End of the last matched word.
    pub end: f64,
    /// Words around the match (same as [`TranscriptOccurrence::context`]).
    pub context: String,
}

impl Transcript {
    /// Whether there are no words.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// The whole text: words joined by spaces (no space between CJK
    /// neighbours / punctuation), or the segments when a transcript only
    /// carries segment-level timing.
    pub fn text(&self) -> String {
        if !self.words.is_empty() {
            join_words(self.words.iter().map(|word| word.text.as_str()))
        } else {
            join_words(self.segments.iter().map(|segment| segment.text.trim()))
        }
    }

    /// Stretches of talking: words closer than `gap` seconds run together
    /// (`Transcript.speech`).
    pub fn speech(&self, gap: f64) -> Vec<TimeRange> {
        let mut out: Vec<TimeRange> = Vec::new();
        for word in &self.words {
            if let Some(last) = out.last_mut()
                && word.start - last.end < gap
            {
                last.end = last.end.max(word.end);
            } else {
                out.push(TimeRange {
                    start: word.start,
                    end: word.end,
                });
            }
        }
        out
    }

    /// Sentences (or runs of talking when there is no punctuation), with
    /// their times (`Transcript.sentences`).
    pub fn sentences(&self, gap: f64) -> Vec<Segment> {
        let mut out: Vec<(f64, f64, Vec<String>)> = Vec::new();
        for word in &self.words {
            let ended = out
                .last()
                .and_then(|last| last.2.last())
                .map(|text| text.ends_with('.') || text.ends_with('?') || text.ends_with('!'))
                .unwrap_or(true);
            if let Some(last) = out.last_mut()
                && !ended
                && word.start - last.1 < gap
            {
                last.1 = word.end;
                last.2.push(word.text.clone());
            } else {
                out.push((word.start, word.end, vec![word.text.clone()]));
            }
        }
        out.into_iter()
            .map(|(start, end, words)| Segment {
                start,
                end,
                text: join_words(words.iter().map(String::as_str)),
            })
            .collect()
    }

    /// Words that begin in `range` (end-exclusive), in file order.
    pub fn words_in_range(&self, range: TimeRange) -> Vec<&Word> {
        self.words
            .iter()
            .filter(|word| range.overlaps(word.start, word.end))
            .collect()
    }

    /// Segments that overlap `range`, in file order.
    pub fn segments_in_range(&self, range: TimeRange) -> Vec<&Segment> {
        self.segments
            .iter()
            .filter(|segment| range.overlaps(segment.start, segment.end))
            .collect()
    }

    /// Whether the words of `phrase` are said in this order (case and
    /// punctuation aside). With `typing`, the last word may be the start of
    /// one ("gu" finds "guys"), for searching while the query is typed
    /// (`Transcript.says`).
    pub fn says(&self, phrase: &str, typing: bool) -> bool {
        self.says_in(phrase, typing, None)
    }

    /// [`Transcript::says`], restricted to matches that overlap `range`.
    pub fn says_in(&self, phrase: &str, typing: bool, range: Option<TimeRange>) -> bool {
        let want = tokens(phrase);
        if want.is_empty() || self.words.len() < want.len() {
            return false;
        }
        let have: Vec<String> = self
            .words
            .iter()
            .map(|word| tokens(&word.text).into_iter().next().unwrap_or_default())
            .collect();
        for i in 0..=self.words.len() - want.len() {
            let run = &have[i..i + want.len()];
            if phrase_matches(run, &want, typing) {
                if let Some(range) = range {
                    let start = self.words[i].start;
                    let end = self.words[i + want.len() - 1].end;
                    if !range.overlaps(start, end) {
                        continue;
                    }
                }
                return true;
            }
        }
        false
    }

    /// A few words either side of where this is said, for showing why a clip
    /// matched (`Transcript.snippet`).
    pub fn snippet(&self, phrase: &str, typing: bool) -> Option<TranscriptSnippet> {
        let want = tokens(phrase);
        if want.is_empty() || self.words.len() < want.len() {
            return None;
        }
        let have: Vec<String> = self
            .words
            .iter()
            .map(|word| tokens(&word.text).into_iter().next().unwrap_or_default())
            .collect();
        for i in 0..=self.words.len() - want.len() {
            if !phrase_matches(&have[i..i + want.len()], &want, typing) {
                continue;
            }
            let from = i.saturating_sub(3);
            let to = (i + want.len() + 4).min(self.words.len());
            let before = join_words(self.words[from..i].iter().map(|word| word.text.as_str()));
            let matched = join_words(
                self.words[i..i + want.len()]
                    .iter()
                    .map(|word| word.text.as_str()),
            );
            let after = join_words(
                self.words[i + want.len()..to]
                    .iter()
                    .map(|word| word.text.as_str()),
            );
            return Some(TranscriptSnippet {
                before: if from > 0 {
                    format!("…{before}")
                } else {
                    before
                },
                matched,
                after: if to < self.words.len() {
                    format!("{after}…")
                } else {
                    after
                },
            });
        }
        None
    }

    /// Every place these words are said, with their times and context
    /// (`Transcript.occurrences`).
    pub fn occurrences(&self, phrase: &str) -> Vec<TranscriptOccurrence> {
        // The original matches whole tokens; `occurrences` is exact, not
        // prefix ("typing") matching.
        let want = tokens(phrase);
        if want.is_empty() || self.words.len() < want.len() {
            return Vec::new();
        }
        let have: Vec<String> = self
            .words
            .iter()
            .map(|word| tokens(&word.text).into_iter().next().unwrap_or_default())
            .collect();
        let mut out = Vec::new();
        for i in 0..=self.words.len() - want.len() {
            if have[i..i + want.len()] != want[..] {
                continue;
            }
            let from = i.saturating_sub(4);
            let to = (i + want.len() + 5).min(self.words.len());
            out.push(TranscriptOccurrence {
                start: self.words[i].start,
                end: self.words[i + want.len() - 1].end,
                context: join_words(self.words[from..to].iter().map(|word| word.text.as_str())),
            });
        }
        out
    }
}

/// Splits text into lowercase word tokens (letters, digits and `'`), the
/// original's `Transcript.tokens`, with one addition: every CJK ideograph or
/// kana is its own token, because Chinese and Japanese text has no spaces to
/// split on. Latin words are still whole tokens, so existing phrase matching
/// is unchanged; a CJK phrase ("公园") becomes a run of single-character
/// tokens that matches the same run in the transcript.
pub fn tokens(text: &str) -> Vec<String> {
    let lowered = text.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in lowered.chars() {
        if ch.is_alphanumeric() && is_cjk_letter(ch) {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            out.push(ch.to_string());
        } else if ch.is_alphanumeric() || ch == '\'' {
            current.push(ch);
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn phrase_matches(have: &[String], want: &[String], typing: bool) -> bool {
    if have.len() != want.len() {
        return false;
    }
    let (last_have, last_want) = (have.last().unwrap(), want.last().unwrap());
    let whole = have[..have.len() - 1] == want[..want.len() - 1];
    let last = if typing {
        last_have.starts_with(last_want.as_str())
    } else {
        last_have == last_want
    };
    whole && last
}

/// Every place the phrase is said inside `range` (or the whole file), with
/// times and a little context.
pub fn search_transcript(
    transcript: &Transcript,
    phrase: &str,
    range: Option<TimeRange>,
    typing: bool,
) -> Vec<TranscriptHit> {
    let want = tokens(phrase);
    if want.is_empty() || transcript.words.len() < want.len() {
        return Vec::new();
    }
    let have: Vec<String> = transcript
        .words
        .iter()
        .map(|word| tokens(&word.text).into_iter().next().unwrap_or_default())
        .collect();
    let mut hits = Vec::new();
    for i in 0..=transcript.words.len() - want.len() {
        if !phrase_matches(&have[i..i + want.len()], &want, typing) {
            continue;
        }
        let start = transcript.words[i].start;
        let end = transcript.words[i + want.len() - 1].end;
        if let Some(range) = range
            && !range.overlaps(start, end)
        {
            continue;
        }
        let from = i.saturating_sub(4);
        let to = (i + want.len() + 5).min(transcript.words.len());
        hits.push(TranscriptHit {
            start,
            end,
            context: join_words(
                transcript.words[from..to]
                    .iter()
                    .map(|word| word.text.as_str()),
            ),
        });
    }
    hits
}

/// Whether a transcript mentions `phrase` anywhere with the typing rule,
/// without needing the times (a cheap pre-check for search).
pub fn transcript_mentions(transcript: &Transcript, phrase: &str, typing: bool) -> bool {
    transcript.says(phrase, typing)
}

/// Rounds a timestamp to whole milliseconds: provider times are at most
/// millisecond-precise, and rounding keeps derived values (token ticks × 10 ms,
/// proportional word splits) exactly representable after a JSON cache round
/// trip.
pub(crate) fn round_time(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// Splits one timed segment into words with proportional times; used when a
/// provider gives segment-level timing only (plain SRT/VTT, whisper JSON
/// without tokens).
pub(crate) fn split_words(text: &str, start: f64, end: f64) -> Vec<Word> {
    let start = round_time(start);
    let end = round_time(end);
    let parts = word_units(text);
    if parts.is_empty() {
        return Vec::new();
    }
    let weights: Vec<usize> = parts
        .iter()
        .map(|part| {
            part.chars()
                .filter(|ch| ch.is_alphanumeric())
                .count()
                .max(1)
        })
        .collect();
    let total: usize = weights.iter().sum();
    let span = (end - start).max(0.0);
    let mut out = Vec::with_capacity(parts.len());
    let mut cursor = start;
    for (index, part) in parts.iter().enumerate() {
        let share = span * (weights[index] as f64) / (total as f64);
        let word_end = if index + 1 == parts.len() {
            end.max(cursor)
        } else {
            cursor + share
        };
        out.push(Word {
            start: round_time(cursor),
            end: round_time(word_end),
            text: part.clone(),
            confidence: None,
        });
        cursor = word_end;
    }
    out
}

/// Parses a timestamp written as `HH:MM:SS,mmm`, `HH:MM:SS.mmm` or
/// `MM:SS.mmm` into seconds.
pub(crate) fn parse_timestamp(text: &str) -> Option<f64> {
    let cleaned = text.trim().replace(',', ".");
    let parts: Vec<&str> = cleaned.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [minutes, seconds] => (
            0.0,
            minutes.parse::<f64>().ok()?,
            seconds.parse::<f64>().ok()?,
        ),
        [hours, minutes, seconds] => (
            hours.parse::<f64>().ok()?,
            minutes.parse::<f64>().ok()?,
            seconds.parse::<f64>().ok()?,
        ),
        _ => return None,
    };
    if minutes < 0.0 || seconds < 0.0 || hours < 0.0 || minutes >= 60.0 || seconds >= 60.0 {
        return None;
    }
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

/// Whether `ch` is written without spaces between words: CJK ideographs,
/// kana and fullwidth/CJK punctuation. Hangul is deliberately excluded
/// because Korean separates words with spaces.
pub(crate) fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3000..=0x303F // CJK symbols and punctuation
            | 0x3040..=0x30FF // Hiragana and Katakana
            | 0x3400..=0x4DBF // CJK Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFF00..=0xFFEF // Halfwidth and fullwidth forms
            | 0x20000..=0x2FA1F // CJK Extensions B..F, Compatibility Supplement
    )
}

/// Whether `ch` is a CJK ideograph or kana (a unit of word segmentation);
/// CJK punctuation is attached to the neighbouring unit instead.
fn is_cjk_letter(ch: char) -> bool {
    is_cjk_char(ch)
        && !matches!(ch as u32, 0x3000..=0x303F | 0xFF00..=0xFF0F | 0xFF1A..=0xFF20 | 0xFF3B..=0xFF40 | 0xFF5B..=0xFF65)
}

/// Splits text into display words: whitespace-separated Latin words stay
/// whole, each CJK ideograph/kana becomes its own unit (Chinese and
/// Japanese do not use spaces), and punctuation attaches to the word it
/// touches: directly after a word it stays with that word (`Hello.`), while
/// at the start or after a gap it goes with the next word (`(world)`,
/// `Hello (world)` -> `Hello`, `(world)`). A unit always holds at least one
/// alphanumeric character, so no pure-punctuation Word is produced. Used by
/// [`split_words`] and by the whisper token parser.
pub(crate) fn word_units(text: &str) -> Vec<String> {
    let mut units: Vec<String> = Vec::new();
    let mut current = String::new();
    // Punctuation awaiting the next word (leading punctuation, or punctuation
    // after a gap such as `Hello (world)` -> `Hello`, `(world)`).
    let mut pending = String::new();
    // True after whitespace, so punctuation that follows a gap starts the
    // next word instead of sticking to the word before the gap.
    let mut after_gap = false;
    fn flush(units: &mut Vec<String>, current: &mut String, pending: &mut String) {
        if !current.is_empty() {
            let mut unit = std::mem::take(pending);
            unit.push_str(current);
            current.clear();
            units.push(unit);
        }
    }
    for ch in text.chars() {
        if ch.is_whitespace() {
            flush(&mut units, &mut current, &mut pending);
            after_gap = true;
        } else if is_cjk_letter(ch) {
            flush(&mut units, &mut current, &mut pending);
            let mut unit = std::mem::take(&mut pending);
            unit.push(ch);
            units.push(unit);
            after_gap = false;
        } else if is_cjk_char(ch) || !(ch.is_alphanumeric() || ch == '\'') {
            // CJK punctuation and ASCII punctuation attach to the word they
            // touch; after a gap (or at the start) they attach to the next
            // word instead, and when touching a word they attach to it.
            if !current.is_empty() {
                current.push(ch);
            } else if after_gap || units.is_empty() {
                pending.push(ch);
            } else if let Some(last) = units.last_mut() {
                last.push(ch);
            } else {
                pending.push(ch);
            }
        } else {
            current.push(ch);
            after_gap = false;
        }
    }
    flush(&mut units, &mut current, &mut pending);
    if !pending.is_empty()
        && let Some(last) = units.last_mut()
    {
        last.push_str(&pending);
    }
    units
}

/// The kind of the nearest real character on one side of a word, skipping
/// boundary ASCII punctuation and whitespace: `Some(true)` for CJK,
/// `Some(false)` for any other character, `None` when the word has no
/// non-punctuation character at all (a punctuation-only word).
fn side_is_cjk(text: &str, from_end: bool) -> Option<bool> {
    let mut chars: Vec<char> = text.chars().collect();
    if from_end {
        chars.reverse();
    }
    for ch in chars {
        if ch.is_whitespace() || ch.is_ascii_punctuation() {
            continue;
        }
        return Some(is_cjk_char(ch));
    }
    None
}

/// Joins word texts back into a sentence: no space only when the nearest
/// real character on both sides is CJK (boundary ASCII punctuation and
/// whitespace are looked through, so `很好` + `,` + `我们` / `好,` + `我们`
/// stay tight, while `Hello.` + `(world)` and `我们` + `(world)` keep their
/// space). Punctuation-only words attach to the previous output.
pub(crate) fn join_words<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    let mut previous_cjk = false;
    let mut has_word = false;
    for text in words {
        match (side_is_cjk(text, false), side_is_cjk(text, true)) {
            (Some(starts_cjk), Some(ends_cjk)) => {
                if has_word && !(previous_cjk && starts_cjk) {
                    out.push(' ');
                }
                out.push_str(text);
                previous_cjk = ends_cjk;
                has_word = true;
            }
            _ => {
                // Punctuation/whitespace-only text: attach it where it is.
                out.push_str(text);
            }
        }
    }
    out
}

/// Makes a transcript self-consistent after parsing: fills words from the
/// segments when the provider only gave segment timing, and fills segments
/// from the words when it only gave words.
pub(crate) fn normalize_transcript(transcript: &mut Transcript) {
    transcript.words.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let words_ok = transcript
        .words
        .iter()
        .all(|word| word.start.is_finite() && word.end.is_finite());
    if !words_ok {
        transcript
            .words
            .retain(|word| word.start.is_finite() && word.end.is_finite());
    }
    if transcript.words.is_empty() && !transcript.segments.is_empty() {
        for segment in &transcript.segments {
            transcript
                .words
                .extend(split_words(&segment.text, segment.start, segment.end));
        }
    }
    if transcript.segments.is_empty() && !transcript.words.is_empty() {
        transcript.segments = transcript.sentences(0.8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Transcript {
        let words = [
            (0.0, 0.3, "Okay"),
            (0.35, 0.6, "guys,"),
            (0.7, 0.9, "we're"),
            (0.95, 1.1, "on"),
            (1.15, 1.3, "the"),
            (1.35, 1.6, "way."),
            (2.5, 2.8, "Guys"),
            (2.9, 3.1, "wait!"),
        ]
        .into_iter()
        .map(|(start, end, text)| Word {
            start,
            end,
            text: text.to_owned(),
            confidence: None,
        })
        .collect();
        let mut transcript = Transcript {
            language: "en".into(),
            provider: "test".into(),
            provider_version: "1".into(),
            words,
            segments: Vec::new(),
        };
        normalize_transcript(&mut transcript);
        transcript
    }

    #[test]
    fn tokens_match_the_original_rule() {
        assert_eq!(
            tokens("Okay, guys! we're on."),
            vec!["okay", "guys", "we're", "on"]
        );
        assert!(tokens("   ... ").is_empty());
    }

    #[test]
    fn ascii_punctuation_in_cjk_segments_keeps_text_tight_and_searchable() {
        let words = split_words("很好,我们", 0.0, 1.2);
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, vec!["很", "好,", "我", "们"], "{texts:?}");
        let transcript = Transcript {
            language: "zh".into(),
            provider: "test".into(),
            provider_version: "1".into(),
            words,
            segments: Vec::new(),
        };
        assert_eq!(transcript.text(), "很好,我们");
        assert!(transcript.says("很好我们", false));
        assert_eq!(
            search_transcript(&transcript, "很好我们", None, false).len(),
            1
        );
        // Leading punctuation attaches to the next word, not a bare word.
        assert_eq!(word_units(",你好"), vec![",你", "好"]);
        assert_eq!(join_words([",", "你", "好"]), ",你好");
        // A gap before punctuation: the punctuation belongs to the next word.
        let words = split_words("Hello (world)", 0.0, 2.0);
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, vec!["Hello", "(world)"], "{texts:?}");
        let plain = texts.join(" ");
        assert_eq!(plain, "Hello (world)");
    }

    #[test]
    fn cjk_is_tokenised_per_character_and_joined_without_spaces() {
        assert_eq!(
            tokens("今天天气很好，hello world 2026"),
            vec!["今", "天", "天", "气", "很", "好", "hello", "world", "2026"]
        );
        assert_eq!(tokens("公園に行く"), vec!["公", "園", "に", "行", "く"]);
        // word_units keeps Latin words whole and splits CJK characters.
        assert_eq!(
            word_units("hello world，我们"),
            vec!["hello", "world，", "我", "们"]
        );
        assert_eq!(
            join_words(["今", "天", "好，", "hello", "world"]),
            "今天好， hello world"
        );
        // ASCII punctuation between CJK neighbours joins without spaces too.
        assert_eq!(join_words(["很", "好", ",", "我", "们"]), "很好,我们");
        // Latin / mixed text keeps its spaces: boundary ASCII punctuation
        // is looked through to the nearest real character on each side.
        assert_eq!(join_words(["Hello.", "(world)"]), "Hello. (world)");
        assert_eq!(join_words(["我们", "(world)"]), "我们 (world)");
        assert_eq!(join_words(["Hello.", "我们"]), "Hello. 我们");
        assert_eq!(join_words(["好,", "我们"]), "好,我们");
        assert_eq!(join_words(["Hello", ",", "world"]), "Hello, world");
        // Leading/trailing punctuation never produces a punctuation-only unit.
        assert_eq!(word_units(",你好。"), vec![",你", "好。"]);
        assert!(word_units("...").is_empty());
        // Punctuation after a gap starts the next word (`Hello (world)`).
        assert_eq!(word_units("Hello (world)"), vec!["Hello", "(world)"]);
        assert_eq!(
            join_words(word_units("Hello (world)").iter().map(String::as_str)),
            "Hello (world)"
        );
        assert_eq!(word_units("Hello. (world)"), vec!["Hello.", "(world)"]);
    }

    #[test]
    fn chinese_phrase_search_works_on_split_words() {
        let words: Vec<Word> = split_words("今天 天气很好 我们去公园", 0.0, 6.0);
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts[0], "今");
        assert_eq!(texts[1], "天");
        assert!(texts.len() >= 10, "{texts:?}");
        let transcript = Transcript {
            language: "zh".into(),
            provider: "test".into(),
            provider_version: "1".into(),
            words,
            segments: Vec::new(),
        };
        assert_eq!(transcript.text(), "今天天气很好我们去公园");
        assert!(transcript.says("公园", false));
        assert!(transcript.says("天气", false));
        assert!(!transcript.says("公园天气", false));
        let hits = search_transcript(&transcript, "公园", None, false);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].end > hits[0].start);
        assert!(hits[0].context.contains("公"));
        assert_eq!(transcript.occurrences("天气").len(), 1);
        let snippet = transcript.snippet("公园", false).expect("snippet");
        assert!(snippet.matched.contains("公"));
        assert!(snippet.matched.contains("园"));
    }

    #[test]
    fn says_honours_typing_and_order() {
        let transcript = sample();
        assert!(transcript.says("okay guys", false));
        assert!(transcript.says("gu", true));
        assert!(!transcript.says("gu", false));
        assert!(transcript.says("guys we're on", false));
        assert!(!transcript.says("we're guys", false));
    }

    #[test]
    fn snippet_and_occurrences_carry_context_and_times() {
        let transcript = sample();
        let snippet = transcript.snippet("on the way", false).expect("snippet");
        assert!(snippet.matched.contains("way"));
        assert!(!snippet.before.is_empty());
        let occurrences = transcript.occurrences("guys");
        assert_eq!(occurrences.len(), 2);
        assert_eq!(occurrences[0].start, 0.35);
        assert!(occurrences[0].context.contains("guys"));
    }

    #[test]
    fn search_filters_by_time_range() {
        let transcript = sample();
        let all = search_transcript(&transcript, "guys", None, false);
        assert_eq!(all.len(), 2);
        let late = search_transcript(&transcript, "guys", Some(TimeRange::new(2.0, 4.0)), false);
        assert_eq!(late.len(), 1);
        assert!(late[0].start > 2.0);
        let none = search_transcript(&transcript, "guys", Some(TimeRange::new(1.7, 2.3)), false);
        assert!(none.is_empty());
    }

    #[test]
    fn typing_search_matches_prefix_only_on_the_last_word() {
        let transcript = sample();
        assert!(!search_transcript(&transcript, "gu", None, true).is_empty());
        assert!(search_transcript(&transcript, "gu", None, false).is_empty());
        assert!(!search_transcript(&transcript, "wa", None, true).is_empty());
        assert!(search_transcript(&transcript, "wa", None, false).is_empty());
    }

    #[test]
    fn speech_and_sentences_group_words() {
        let transcript = sample();
        let speech = transcript.speech(0.45);
        assert_eq!(speech.len(), 2);
        let sentences = transcript.sentences(0.8);
        assert_eq!(sentences.len(), 2);
        assert!(sentences[0].text.ends_with("way."));
        assert_eq!(transcript.text(), "Okay guys, we're on the way. Guys wait!");
    }

    #[test]
    fn words_in_range_selects_overlapping_words() {
        let transcript = sample();
        let words = transcript.words_in_range(TimeRange::new(0.5, 1.2));
        assert!(words.len() >= 3);
        assert!(words.iter().all(|word| word.end > 0.5 && word.start < 1.2));
        let segments = transcript.segments_in_range(TimeRange::new(0.0, 0.5));
        assert_eq!(segments.len(), 1);
    }

    #[test]
    fn timestamps_parse_srt_and_vtt_forms() {
        assert_eq!(parse_timestamp("00:00:01,500"), Some(1.5));
        assert_eq!(parse_timestamp("01:02:03.250"), Some(3723.25));
        assert_eq!(parse_timestamp("02:03.5"), Some(123.5));
        assert_eq!(parse_timestamp("nope"), None);
    }

    #[test]
    fn split_words_distributes_time_proportionally() {
        let words = split_words("a longerword", 1.0, 5.0);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].start, 1.0);
        assert_eq!(words[1].end, 5.0);
        assert!(words[1].end - words[1].start > words[0].end - words[0].start);
        assert!(split_words("   ", 0.0, 1.0).is_empty());
    }
}
