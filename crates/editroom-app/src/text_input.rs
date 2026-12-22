//! Reusable multi-line text-editing buffer and its display-line layout.
//!
//! The shell's text fields used to be plain `String`s that only appended or
//! popped at the end. The caption text field (original `CaptionTextField`,
//! `InspectorView.swift:4000–4055`: a `TextField(axis: .vertical)` with
//! `lineLimit(1...4)`) needs a cursor that moves, selections (⇧ with
//! arrows/Home/End/Up/Down), copy/cut/paste/select-all and explicit newlines
//! (⇧↩; plain ↩ keeps the original `.onSubmit` commit).
//!
//! Offsets are UTF-8 byte positions that always sit on a character boundary
//! (like `String` indexing in GPUI). Everything here is pure so the editing
//! rules and the line layout are unit-tested without a window; the caption
//! field's key handler and renderer in `content.rs` / `inspector.rs` only
//! translate key events and paint the buffer.

/// How many lines the caption text field shows before it scrolls with the
/// cursor (SwiftUI `lineLimit(1...4)`).
pub const MAX_VISIBLE_LINES: usize = 4;

/// A text buffer with a cursor and an optional selection anchor.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextInput {
    pub text: String,
    /// Cursor position, a byte offset on a char boundary.
    pub cursor: usize,
    /// Selection anchor (byte offset) while a selection is active. The
    /// selection runs between `anchor` and `cursor`; `None` means no
    /// selection (a collapsed cursor).
    pub anchor: Option<usize>,
    /// The character column Up/Down keeps across consecutive vertical moves
    /// (cleared by horizontal moves and edits).
    desired_col: Option<usize>,
}

impl TextInput {
    /// A buffer with the cursor at the end (what focusing a field does).
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        TextInput {
            text,
            cursor,
            anchor: None,
            desired_col: None,
        }
    }

    /// Replaces the text and puts the cursor at its end.
    pub fn set_text(&mut self, text: impl Into<String>) {
        *self = TextInput::new(text);
    }

    /// Replaces the cursor position (clamped to a char boundary), with no
    /// selection.
    #[cfg(test)]
    pub fn set_cursor(&mut self, cursor: usize) {
        self.cursor = clamp_boundary(&self.text, cursor);
        self.anchor = None;
        self.desired_col = None;
    }

    /// Moves the cursor to a byte offset (clamped to a char boundary):
    /// `extend` grows the selection from its anchor (or from the old cursor
    /// when there is none), like ⇧-click / dragging with the mouse; `false`
    /// is a plain click that collapses any selection. Used by the caption
    /// text field's mouse handlers.
    pub fn place_cursor(&mut self, pos: usize, extend: bool) {
        self.move_to(pos, extend);
        self.desired_col = None;
    }

    /// Selects `[start, end)` (byte offsets, clamped to char boundaries):
    /// a collapsed range leaves no selection and puts the cursor at the
    /// (clamped) end. Used by the caption text field's double/triple-click
    /// word and line selection; a plain drag keeps using [`Self::place_cursor`].
    pub fn select_range(&mut self, start: usize, end: usize) {
        let start = clamp_boundary(&self.text, start);
        let end = clamp_boundary(&self.text, end);
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        self.cursor = end;
        self.anchor = (start != end).then_some(start);
        self.desired_col = None;
    }

    /// Double-click: selects the word (or punctuation / whitespace run) at
    /// byte offset `pos` (see [`word_range_at`]); an empty buffer leaves the
    /// cursor put and returns false.
    pub fn select_word_at(&mut self, pos: usize) -> bool {
        let (start, end) = word_range_at(&self.text, pos);
        if start == end {
            self.place_cursor(pos, false);
            return false;
        }
        self.select_range(start, end);
        true
    }

    /// Triple-click: selects the logical line around byte offset `pos` (the
    /// text between two explicit newlines); an empty line only places the
    /// cursor on it and returns false.
    pub fn select_line_at(&mut self, pos: usize) -> bool {
        let (start, end) = logical_line_bounds(&self.text, pos);
        if start == end {
            self.place_cursor(start, false);
            return false;
        }
        self.select_range(start, end);
        true
    }

    /// The selection as a sorted byte range, when one is active.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            None
        } else {
            Some((anchor.min(self.cursor), anchor.max(self.cursor)))
        }
    }

    /// The selected text, when a selection is active.
    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selection()?;
        self.text.get(start..end)
    }

    /// Selects the whole buffer (⌘A). An empty buffer has nothing to select.
    pub fn select_all(&mut self) {
        self.anchor = (!self.text.is_empty()).then_some(0);
        self.cursor = self.text.len();
        self.desired_col = None;
    }

    fn move_to(&mut self, pos: usize, extend: bool) {
        let pos = clamp_boundary(&self.text, pos);
        if extend {
            if self.anchor.is_none() && pos != self.cursor {
                self.anchor = Some(self.cursor);
            }
            self.cursor = pos;
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else {
            self.cursor = pos;
            self.anchor = None;
        }
    }

    /// Replaces the selection (or inserts at the cursor) with `text`.
    /// Returns true when anything changed. Newlines are kept (`\r\n` and
    /// `\r` become `\n`); other control characters are dropped.
    pub fn insert(&mut self, text: &str) -> bool {
        let clean = sanitize(text);
        if clean.is_empty() {
            return false;
        }
        self.delete_selection();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
        self.anchor = None;
        self.desired_col = None;
        true
    }

    fn delete_selection(&mut self) -> bool {
        if let Some((start, end)) = self.selection() {
            self.text.drain(start..end);
            self.cursor = start;
            self.anchor = None;
            self.desired_col = None;
            true
        } else {
            false
        }
    }

    /// Deletes the selection, or the character before the cursor.
    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let prev = prev_boundary(&self.text, self.cursor);
        self.text.drain(prev..self.cursor);
        self.cursor = prev;
        self.desired_col = None;
        true
    }

    /// Deletes the selection, or the character after the cursor.
    pub fn delete_forward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = next_boundary(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
        self.desired_col = None;
        true
    }

    /// ← / →. Without ⇧ a selection collapses to its start (←) or end (→),
    /// like a native text field.
    pub fn move_horizontal(&mut self, left: bool, extend: bool) -> bool {
        let called_cursor = self.cursor;
        let called_anchor = self.anchor;
        self.desired_col = None;
        if !extend && let Some((start, end)) = self.selection() {
            self.anchor = None;
            self.cursor = if left { start } else { end };
            return true;
        }
        let target = if left {
            prev_boundary(&self.text, self.cursor)
        } else {
            next_boundary(&self.text, self.cursor)
        };
        if target == self.cursor {
            self.anchor = if extend { called_anchor } else { None };
            return false;
        }
        self.move_to(target, extend);
        self.cursor != called_cursor || self.anchor != called_anchor
    }

    /// Home / End: the start or end of the cursor's logical line (the text
    /// between two `\n`s).
    pub fn move_line_edge(&mut self, start: bool, extend: bool) -> bool {
        let (line_start, line_end) = logical_line_bounds(&self.text, self.cursor);
        let target = if start { line_start } else { line_end };
        let before = (self.cursor, self.anchor);
        self.desired_col = None;
        if target == self.cursor {
            if !extend {
                self.anchor = None;
            }
            return (self.cursor, self.anchor) != before;
        }
        self.move_to(target, extend);
        (self.cursor, self.anchor) != before
    }

    /// Up / Down over the given display lines (see [`wrapped_lines`]). Keeps
    /// the character column across consecutive moves and clamps it to
    /// shorter lines.
    pub fn move_vertical(&mut self, down: bool, extend: bool, lines: &[(usize, usize)]) -> bool {
        if lines.is_empty() {
            return false;
        }
        let Some(index) = line_index_at(lines, self.cursor) else {
            return false;
        };
        let (start, end) = lines[index];
        let col = self.text[start..self.cursor.clamp(start, end)]
            .chars()
            .count();
        let target_index = if down {
            (index + 1).min(lines.len() - 1)
        } else {
            index.saturating_sub(1)
        };
        let desired = self.desired_col.unwrap_or(col);
        let before = (self.cursor, self.anchor);
        if target_index == index {
            self.desired_col = Some(desired);
            if !extend {
                self.anchor = None;
            }
            return (self.cursor, self.anchor) != before;
        }
        let (ts, te) = lines[target_index];
        let target_chars = self.text[ts..te].chars().count();
        let target_col = desired.min(target_chars);
        let target = ts
            + self.text[ts..te]
                .char_indices()
                .nth(target_col)
                .map(|(i, _)| i)
                .unwrap_or(te - ts);
        self.move_to(target, extend);
        self.desired_col = Some(desired);
        (self.cursor, self.anchor) != before
    }

    /// Cuts the selected text out of the buffer (⌘X).
    pub fn cut(&mut self) -> Option<String> {
        let (start, end) = self.selection()?;
        let text = self.text[start..end].to_string();
        self.text.drain(start..end);
        self.cursor = start;
        self.anchor = None;
        self.desired_col = None;
        Some(text)
    }
}

/// Keeps only printable text and newlines: `\r\n`/`\r` become `\n`, tabs
/// become spaces, other control characters are dropped.
pub fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' => out.push('\n'),
            '\t' => out.push(' '),
            ch if ch.is_control() => {}
            ch => out.push(ch),
        }
    }
    out
}

fn clamp_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn prev_boundary(text: &str, index: usize) -> usize {
    let index = clamp_boundary(text, index);
    text[..index]
        .char_indices()
        .next_back()
        .map(|(i, _)| i)
        .unwrap_or(0)
}

fn next_boundary(text: &str, index: usize) -> usize {
    let index = clamp_boundary(text, index);
    text[index..]
        .chars()
        .next()
        .map(|ch| index + ch.len_utf8())
        .unwrap_or(text.len())
}

/// The logical line around a byte offset: (start of line, end before `\n`).
pub fn logical_line_bounds(text: &str, cursor: usize) -> (usize, usize) {
    let cursor = clamp_boundary(text, cursor);
    let start = text[..cursor].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = text[cursor..]
        .find('\n')
        .map(|i| cursor + i)
        .unwrap_or(text.len());
    (start, end)
}

/// How a character is grouped by double-click word selection.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WordClass {
    /// Latin letters, digits and `_` (any non-CJK alphanumeric).
    Word,
    /// CJK ideographs and kana (Han, Hiragana, Katakana, Hangul): a
    /// contiguous run is one word, since these scripts do not separate
    /// words with spaces.
    Cjk,
    /// Whitespace (a contiguous run, newlines included).
    Whitespace,
    /// Punctuation and symbols (a contiguous run).
    Punct,
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF        // Hiragana + Katakana
            | 0x3400..=0x4DBF  // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF  // CJK Unified Ideographs
            | 0xAC00..=0xD7AF  // Hangul Syllables
            | 0xF900..=0xFAFF  // CJK Compatibility Ideographs
            | 0x20000..=0x2A6DF // Extension B
            | 0x2A700..=0x2EBEF // Extensions C-F
            | 0x30000..=0x323AF // Extensions G-H
    )
}

fn word_class(ch: char) -> WordClass {
    if ch.is_whitespace() {
        WordClass::Whitespace
    } else if ch == '_' || (!is_cjk(ch) && ch.is_alphanumeric()) {
        WordClass::Word
    } else if is_cjk(ch) {
        WordClass::Cjk
    } else {
        WordClass::Punct
    }
}

/// The byte range of the word under `pos` (a char boundary): the maximal
/// run of the same [`WordClass`] around the character at `pos` (the last
/// character when `pos` is the end of the text). Plain alphanumerics and
/// `_` form a word (`snake_case`), punctuation and whitespace form their
/// own runs, and a contiguous CJK run (Han/kana/Hangul) is one word
/// (`你好世界`); a CJK run next to Latin letters splits from them
/// (`abc世界` -> `abc` / `世界`). An empty text returns `(0, 0)`.
///
/// The caption field's double-click finds the character cell under the
/// pointer first (`inspector::caption_text_char_hit`), so clicking either
/// half of a character selects that character's word.
pub fn word_range_at(text: &str, pos: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let pos = clamp_boundary(text, pos);
    let start = if pos < text.len() {
        pos
    } else {
        text.char_indices().next_back().map(|(i, _)| i).unwrap_or(0)
    };
    let Some(ch) = text[start..].chars().next() else {
        return (start, start);
    };
    let class = word_class(ch);
    let mut from = start;
    while let Some((i, c)) = text[..from].char_indices().next_back() {
        if word_class(c) != class {
            break;
        }
        from = i;
    }
    let mut to = start + ch.len_utf8();
    while let Some(c) = text[to..].chars().next() {
        if word_class(c) != class {
            break;
        }
        to += c.len_utf8();
    }
    (from, to)
}

/// Wraps `text` into display lines no wider than `max_width`: explicit `\n`s
/// break a line and long lines break between characters (at least one
/// character per line). Each range is (start, end) in bytes and excludes the
/// newline at the line's end. An empty text is one empty line, and a
/// trailing newline ends with an empty line (where the cursor sits).
pub fn wrapped_lines(
    text: &str,
    max_width: f32,
    mut width_of: impl FnMut(char) -> f32,
) -> Vec<(usize, usize)> {
    let max_width = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        f32::MAX
    };
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    let mut width = 0.0_f32;
    for (i, ch) in text.char_indices() {
        if ch == '\n' {
            lines.push((line_start, i));
            line_start = i + 1;
            width = 0.0;
            continue;
        }
        let w = width_of(ch).max(0.0);
        if i > line_start && width + w > max_width {
            lines.push((line_start, i));
            line_start = i;
            width = 0.0;
        }
        width += w;
    }
    lines.push((line_start, text.len()));
    lines
}

/// The display line holding `cursor`: the last line starting at or before
/// it. A soft-wrapped boundary is shared by two ranges (the end of one is
/// the next one's start), so the later line wins there; an explicit newline
/// sits between its line's end and the next line's start, so the cursor on
/// the newline stays on the line before it.
pub fn line_index_at(lines: &[(usize, usize)], cursor: usize) -> Option<usize> {
    lines
        .iter()
        .rposition(|&(start, _)| start <= cursor)
        .or_else(|| (!lines.is_empty()).then_some(0))
}

/// The display lines shown by a field with a cursor: normally the first
/// [`MAX_VISIBLE_LINES`], but a longer text scrolls so the cursor's line is
/// always visible.
pub fn visible_line_window(lines: &[(usize, usize)], cursor: usize) -> (usize, usize) {
    let total = lines.len();
    let max = MAX_VISIBLE_LINES;
    if total <= max {
        return (0, total);
    }
    let lane = line_index_at(lines, cursor).unwrap_or(0);
    let mut start = lane.saturating_sub(max / 2);
    if lane >= start + max {
        start = lane + 1 - max;
    }
    let start = start.min(total - max);
    (start, start + max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono(_: char) -> f32 {
        1.0
    }

    #[test]
    fn cursor_moves_by_character_and_keeps_utf8_boundaries() {
        let mut input = TextInput::new("héllo 世界");
        assert_eq!(input.cursor, input.text.len());
        assert!(input.move_horizontal(true, false));
        assert_eq!(input.cursor, input.text.len() - 3, "one char (界) back");
        assert!(input.text.is_char_boundary(input.cursor));
        // A new input starts at the end; Home/End stay on the logical line.
        let mut input = TextInput::new("one\ntwo");
        assert!(input.move_line_edge(true, false));
        assert_eq!(input.cursor, 4, "start of the second line");
        assert!(input.move_line_edge(false, false));
        assert_eq!(input.cursor, 7);
        input.set_cursor(2);
        assert!(input.move_line_edge(true, false));
        assert_eq!(input.cursor, 0);
        assert!(input.move_line_edge(false, false));
        assert_eq!(input.cursor, 3, "end of the first line, before the newline");
        // Right at the newline steps onto the next line's start.
        assert!(input.move_horizontal(false, false));
        assert_eq!(input.cursor, 4);
        // At the end of the text a further → does nothing.
        input.set_cursor(7);
        assert!(!input.move_horizontal(false, false));
        assert_eq!(input.cursor, 7);
    }

    #[test]
    fn mouse_placement_collapses_extends_and_clamps_to_char_boundaries() {
        // "héllo world": bytes h(0) é(1..3) l(3) l(4) o(5) space(6) w(7)…
        let mut input = TextInput::new("héllo world");
        // A plain click collapses any selection and places the cursor.
        input.select_all();
        input.place_cursor(6, false);
        assert_eq!(input.cursor, 6);
        assert_eq!(input.selection(), None);
        // A byte inside a multi-byte character clamps back to its boundary.
        input.place_cursor(2, false);
        assert_eq!(input.cursor, 1);
        assert!(input.text.is_char_boundary(input.cursor));
        // Dragging (extend) anchors at the press position and grows the
        // selection from there; moving back to the anchor collapses it.
        input.place_cursor(1, false);
        input.place_cursor(7, true);
        assert_eq!(input.selection(), Some((1, 7)));
        assert_eq!(input.selected_text(), Some("éllo "));
        input.place_cursor(4, true);
        assert_eq!(input.selection(), Some((1, 4)));
        assert_eq!(input.selected_text(), Some("él"));
        input.place_cursor(1, true);
        assert_eq!(input.selection(), None, "back at the anchor");
        input.place_cursor(4, true);
        assert_eq!(input.selection(), Some((1, 4)));
        // A ⇧-click on an existing selection keeps its anchor.
        input.place_cursor(9, true);
        assert_eq!(input.selection(), Some((1, 9)));
        // A plain click on a selection collapses it to the clicked point.
        input.place_cursor(5, false);
        assert_eq!(input.cursor, 5);
        assert_eq!(input.selection(), None);
    }

    #[test]
    fn shift_selection_extends_collapses_and_replaces() {
        let mut input = TextInput::new("hello world");
        input.set_cursor(11);
        // ⇧Home selects back to the line start; moving back collapses it.
        assert!(input.move_line_edge(true, true));
        assert_eq!(input.selection(), Some((0, 11)));
        assert_eq!(input.selected_text(), Some("hello world"));
        assert_eq!(input.cursor, 0, "⇧Home leaves the cursor at the line start");
        // ⇧→ extends from the cursor (0 -> 1), keeping the anchor at 11.
        assert!(input.move_horizontal(false, true));
        assert_eq!(input.selection(), Some((1, 11)));
        // A plain → collapses the selection to its end.
        assert!(input.move_horizontal(false, false));
        assert_eq!(input.selection(), None);
        assert_eq!(input.cursor, 11);
        assert!(input.move_horizontal(true, false));
        assert_eq!(input.cursor, 10);
        // Typing replaces the selection.
        input.set_cursor(6);
        input.move_line_edge(true, true);
        assert_eq!(input.selected_text(), Some("hello "));
        assert!(input.insert("hi "));
        assert_eq!(input.text, "hi world");
        assert_eq!(input.cursor, 3);
        assert_eq!(input.selection(), None);
        // Select-all covers the whole buffer; Backspace empties it.
        input.select_all();
        assert_eq!(input.selection(), Some((0, input.text.len())));
        assert!(input.backspace());
        assert_eq!(input.text, "");
        assert_eq!(input.cursor, 0);
        assert_eq!(input.selection(), None);
    }

    #[test]
    fn up_and_down_follow_display_lines_and_keep_the_column() {
        let mut input = TextInput::new("abcdefgh\nxy\n12345");
        // Width 5 wraps the first line into "abcde"/"fgh".
        let lines = wrapped_lines(&input.text, 5.0, mono);
        assert_eq!(lines.len(), 4);
        assert_eq!(&input.text[lines[0].0..lines[0].1], "abcde");
        assert_eq!(&input.text[lines[1].0..lines[1].1], "fgh");
        assert_eq!(&input.text[lines[2].0..lines[2].1], "xy");
        assert_eq!(&input.text[lines[3].0..lines[3].1], "12345");
        input.set_cursor(lines[0].0 + 4); // column 4 on "abcde"
        assert!(input.move_vertical(true, false, &lines));
        assert_eq!(
            input.cursor,
            lines[1].0 + 3,
            "column 4 clamps to fgh's 3 chars"
        );
        // Going back up remembers the desired column (4), not the clamped 3.
        assert!(input.move_vertical(false, false, &lines));
        assert_eq!(input.cursor, lines[0].0 + 4);
        // Down past the end stays on the last line, clamped.
        input.set_cursor(lines[3].0 + 5);
        assert!(!input.move_vertical(true, false, &lines));
        assert_eq!(input.cursor, lines[3].0 + 5);
        // ⇧Down selects from the old cursor to the new one.
        input.set_cursor(1);
        assert!(input.move_vertical(true, true, &lines));
        assert_eq!(input.selection(), Some((1, lines[1].0 + 1)));
        assert_eq!(input.selected_text(), Some("bcdef"));
    }

    #[test]
    fn explicit_newlines_cut_copy_paste_and_the_visible_window() {
        assert_eq!(sanitize("a\r\nb\rc\td\u{7}"), "a\nb\nc d");
        let mut input = TextInput::new("line one");
        input.move_line_edge(false, false);
        assert!(input.insert("\nline two"));
        assert_eq!(input.text, "line one\nline two");
        let lines = wrapped_lines(&input.text, 80.0, mono);
        assert_eq!(lines.len(), 2);
        assert_eq!(&input.text[lines[1].0..lines[1].1], "line two");
        // A trailing newline leaves an empty line for the cursor.
        assert!(input.insert("\n"));
        let lines = wrapped_lines(&input.text, 80.0, mono);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2], (input.text.len(), input.text.len()));
        assert_eq!(line_index_at(&lines, input.cursor), Some(2));
        // Cut removes only the selection and returns its text.
        input.select_all();
        let cut = input.cut().expect("selected");
        assert_eq!(cut, "line one\nline two\n");
        assert_eq!(input.text, "");
        input.insert(&cut);
        assert_eq!(input.text, "line one\nline two\n");
        assert_eq!(input.cursor, input.text.len());
        // Delete-forward removes the character under the cursor.
        input.set_cursor(0);
        assert!(input.delete_forward());
        assert_eq!(input.text, "ine one\nline two\n");
        // A long buffer shows at most four lines around the cursor.
        let long = (0..10)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut input = TextInput::new(long);
        let lines = wrapped_lines(&input.text, 80.0, mono);
        assert_eq!(lines.len(), 10);
        let (start, end) = visible_line_window(&lines, input.cursor);
        assert_eq!(end - start, MAX_VISIBLE_LINES);
        assert!(end == 10 && start == 6, "cursor on the last line");
        input.set_cursor(0);
        assert_eq!(visible_line_window(&lines, input.cursor), (0, 4));
    }

    #[test]
    fn word_selection_groups_unicode_words_cjk_runs_punctuation_and_whitespace() {
        // Latin words, `_` joins, digits, accented letters.
        assert_eq!(word_range_at("hello world", 2), (0, 5));
        assert_eq!(word_range_at("hello world", 7), (6, 11));
        assert_eq!(word_range_at("hello world", 5), (5, 6), "the space run");
        assert_eq!(word_range_at("snake_case_2", 4), (0, 12));
        assert_eq!(word_range_at("h\u{e9}llo 世界", 1), (0, 6));
        // A click at the end of the text takes the last character's run.
        assert_eq!(word_range_at("hello world", 11), (6, 11));
        // Punctuation is its own run, separate from words.
        assert_eq!(word_range_at("foo-bar!", 1), (0, 3));
        assert_eq!(word_range_at("foo-bar!", 3), (3, 4));
        assert_eq!(word_range_at("foo-bar!", 5), (4, 7));
        assert_eq!(word_range_at("x, !?", 4), (3, 5), "a contiguous run");
        // CJK runs are one word (Han and kana alike); Latin next to CJK
        // splits into a Latin word and a CJK word.
        assert_eq!(word_range_at("你好世界", 0), (0, 12));
        assert_eq!(word_range_at("你好世界", 4), (0, 12));
        assert_eq!(word_range_at("abc世界def", 1), (0, 3));
        assert_eq!(word_range_at("abc世界def", 4), (3, 9));
        assert_eq!(word_range_at("abc世界def", 10), (9, 12));
        assert_eq!(word_range_at("こんにちは 世界", 2), (0, 15));
        assert_eq!(word_range_at("こんにちは 世界", 16), (16, 22));
        // A byte inside a multi-byte character clamps back to its start.
        assert_eq!(word_range_at("你好 世界", 1), (0, 6));
        // Empty text has no word.
        assert_eq!(word_range_at("", 0), (0, 0));
    }

    #[test]
    fn select_word_line_and_range_set_anchor_and_cursor() {
        let mut input = TextInput::new("hello world\nsecond line");
        assert!(input.select_word_at(7));
        assert_eq!(input.cursor, 11);
        assert_eq!(input.anchor, Some(6));
        assert_eq!(input.selected_text(), Some("world"));
        // A double-click is a full selection: a second word replaces it.
        assert!(input.select_word_at(14));
        assert_eq!(input.selected_text(), Some("second"));
        // Triple-click selects the logical line around the offset.
        assert!(input.select_line_at(14));
        assert_eq!(input.selected_text(), Some("second line"));
        assert_eq!((input.anchor, input.cursor), (Some(12), 23));
        // select_range normalises reversed and out-of-bounds offsets and
        // collapses an empty range.
        input.select_range(23, 19);
        assert_eq!(input.selected_text(), Some("line"));
        input.select_range(5, 5);
        assert_eq!(input.selection(), None);
        assert_eq!(input.cursor, 5);
        input.select_range(0, 999);
        assert_eq!(input.selected_text(), Some("hello world\nsecond line"));
        // An empty line has no line text: the cursor still lands on it.
        let mut empty_line = TextInput::new("a\n\nb");
        assert!(!empty_line.select_line_at(2));
        assert_eq!(empty_line.cursor, 2);
        assert_eq!(empty_line.selection(), None);
        // An empty buffer has no word either.
        let mut empty = TextInput::new("");
        assert!(!empty.select_word_at(0));
        assert_eq!(empty.selection(), None);
    }
}
