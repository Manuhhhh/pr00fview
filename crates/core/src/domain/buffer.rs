//! A multi-line text buffer with a selection and undo history. Pure: no I/O, no UI.
//!
//! Offsets are byte offsets that always sit on a `char` boundary. Lines and columns are
//! zero-based and counted in `char`s. `\r\n` is one line break: nothing stops inside it.
use super::{prompt, wrap};
use std::ops::Range;

/// One reversible edit: `removed` replaced by `inserted` at `at`, with the selection around it.
#[derive(Debug, Clone)]
struct Edit {
    at: usize,
    removed: String,
    inserted: String,
    before: (usize, usize),
    after: (usize, usize),
}

/// Single characters typed or erased one after another are one undo step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    Typing,
    Erasing,
}

#[derive(Debug, Clone)]
pub struct Buffer {
    text: String,
    anchor: usize,
    head: usize,
    /// Column kept across vertical moves, so short lines do not drag the cursor left.
    goal_column: Option<usize>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// What the last edit may still grow with.
    run: Option<Run>,
    /// Text opened from disk or most recently written, independent of undo history.
    persisted: String,
    /// Byte offset where each line starts; always begins with 0. Kept in step with `text`.
    line_starts: Vec<usize>,
    /// `text != persisted`, refreshed whenever either changes.
    modified: bool,
    /// Whether nothing stops inside an `[Image#n]` mark nor removes a part of it.
    atomic_marks: bool,
}

impl Buffer {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            persisted: text.clone(),
            line_starts: line_starts_of(&text),
            modified: false,
            text,
            anchor: 0,
            head: 0,
            goal_column: None,
            undo: Vec::new(),
            redo: Vec::new(),
            run: None,
            atomic_marks: false,
        }
    }

    /// `[Image#n]` marks behave as one character each, as in a message with pasted images.
    pub fn with_atomic_marks(mut self) -> Self {
        self.atomic_marks = true;
        self
    }

    /// Replaces the whole text with nothing to undo, keeping how the buffer behaves.
    pub fn restart(&mut self, text: impl Into<String>) {
        *self = Self {
            atomic_marks: self.atomic_marks,
            ..Self::new(text)
        };
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.head
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Zero-based line and column (in chars) of the cursor.
    pub fn line_col(&self) -> (usize, usize) {
        let line = self.line_of(self.head);
        let start = self.line_starts[line];
        (line, self.text[start..self.head].chars().count())
    }

    /// True when the draft differs from the persisted snapshot.
    pub fn modified(&self) -> bool {
        self.modified
    }

    /// The baseline for the next compare-before-write.
    pub fn persisted(&self) -> &str {
        &self.persisted
    }

    /// Records the bytes actually written, leaving the draft and its history untouched.
    pub fn mark_persisted(&mut self, written: String) {
        self.end_run();
        self.persisted = written;
        self.modified = self.text != self.persisted;
    }

    pub fn mark_saved(&mut self) {
        self.mark_persisted(self.text.clone());
    }

    pub fn set_cursor(&mut self, offset: usize) {
        let at = self.clamp(offset);
        self.put_selection(at, at);
        self.goal_column = None;
    }

    pub fn select(&mut self, range: Range<usize>) {
        let range = self.covering(self.boundary(range.start)..self.boundary(range.end));
        self.put_selection(range.start, range.end);
        self.goal_column = None;
    }

    /// Double click: selects the word, or run of symbols, that touches `offset`. A word wins
    /// over symbols on the other side. Between blanks only the cursor moves.
    pub fn select_word(&mut self, offset: usize) {
        let at = self.boundary(offset);
        if let Some(mark) = self.mark_around(at) {
            self.select(mark);
            return;
        }
        let after = self.text[at..].chars().next();
        let before = self.text[..at].chars().next_back();
        let rank = |c: Option<char>| match c.filter(|c| !c.is_whitespace()).map(word_kind) {
            Some(WordKind::Word) => 2,
            Some(WordKind::Symbol) => 1,
            None => 0,
        };
        let (side, seed) = if rank(after) >= rank(before) {
            (after, at)
        } else {
            (before, self.prev_boundary(at))
        };
        let Some(kind) = side.filter(|c| !c.is_whitespace()).map(word_kind) else {
            self.set_cursor(at);
            return;
        };
        let other = |c: char| c.is_whitespace() || word_kind(c) != kind;
        let start = self.text[..seed]
            .char_indices()
            .rev()
            .find(|&(_, c)| other(c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let end = self.text[seed..]
            .find(other)
            .map_or(self.text.len(), |i| seed + i);
        self.select(start..end);
    }

    /// What `clicks` presses on the same spot select. Over text: the word, the line, the
    /// whole text. Away from it there is no word to take, so each step comes one click sooner.
    pub fn select_click(&mut self, offset: usize, clicks: usize, on_text: bool) {
        match clicks + usize::from(!on_text) {
            0 | 1 => self.set_cursor(offset),
            2 => self.select_word(offset),
            3 => self.select(self.line_range(self.line_of(self.clamp(offset)))),
            _ => self.select_all(),
        }
    }

    /// What the keyboard does: `text` takes the place of `range`, which an input method may
    /// put over the letter it is still composing.
    pub fn type_over(&mut self, range: Range<usize>, text: &str) {
        self.edit(self.boundary(range.start)..self.boundary(range.end), text);
    }

    /// The next keystroke starts its own undo step, as after a pause.
    pub fn end_run(&mut self) {
        self.run = None;
    }

    /// Replaces the selection with `text` and puts the cursor after it.
    pub fn insert(&mut self, text: &str) {
        let range = self.selection();
        self.edit(range, text);
    }

    /// Like `insert`, for what the user writes or pastes: its line breaks take the form of the
    /// first one of the text, so that a file does not end up with both.
    pub fn insert_typed(&mut self, text: &str) {
        let first = self.line_starts.get(1);
        if first.is_some_and(|&next| self.text[..next].ends_with("\r\n")) {
            self.insert(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
        } else {
            self.insert(&text.replace("\r\n", "\n"));
        }
    }

    pub fn delete_backward(&mut self) {
        let range = if self.anchor == self.head {
            self.prev_boundary(self.head)..self.head
        } else {
            self.selection()
        };
        self.edit(range, "");
    }

    pub fn delete_forward(&mut self) {
        let range = if self.anchor == self.head {
            self.head..self.next_boundary(self.head)
        } else {
            self.selection()
        };
        self.edit(range, "");
    }

    pub fn move_left(&mut self, extend: bool) {
        let target = if !extend && self.anchor != self.head {
            self.selection().start
        } else {
            self.prev_boundary(self.head)
        };
        self.move_to(target, extend, true);
    }

    pub fn move_right(&mut self, extend: bool) {
        let target = if !extend && self.anchor != self.head {
            self.selection().end
        } else {
            self.next_boundary(self.head)
        };
        self.move_to(target, extend, true);
    }

    /// Ctrl+Left: to the start of the previous word. Whitespace, including line breaks, is
    /// skipped; a word is a run of letters, digits and `_`, or a run of other symbols.
    pub fn move_word_left(&mut self, extend: bool) {
        self.move_to(self.prev_word(self.head), extend, true);
    }

    /// Ctrl+Right: to the end of the next word, with the same word rules as the left move.
    pub fn move_word_right(&mut self, extend: bool) {
        self.move_to(self.next_word(self.head), extend, true);
    }

    /// Ctrl+Backspace: removes the selection, or else back to the start of the previous word.
    pub fn delete_word_backward(&mut self) {
        let range = if self.anchor == self.head {
            self.prev_word(self.head)..self.head
        } else {
            self.selection()
        };
        self.edit(range, "");
    }

    /// Ctrl+Delete: removes the selection, or else up to the end of the next word.
    pub fn delete_word_forward(&mut self) {
        let range = if self.anchor == self.head {
            self.head..self.next_word(self.head)
        } else {
            self.selection()
        };
        self.edit(range, "");
    }

    /// Alt+Up / Alt+Down: swaps the lines the selection touches with the line above or below.
    /// A selection that ends at the very start of a line does not include that line. One undo
    /// step; the selection moves with the text. Nothing happens at the first or last line.
    pub fn move_lines(&mut self, up: bool) {
        let sel = self.selection();
        let first = self.line_of(sel.start);
        let mut last = self.line_of(sel.end);
        if last > first && sel.end == self.line_starts[last] {
            last -= 1;
        }
        let neighbor = if up {
            match first.checked_sub(1) {
                Some(n) => n,
                None => return,
            }
        } else if last + 1 < self.line_count() {
            last + 1
        } else {
            return;
        };
        let block = self.line_starts[first]..self.line_range(last).end;
        let other = self.line_range(neighbor);
        // The break between them stays where it is.
        let gap = &self.text[block.end.min(other.end)..block.start.max(other.start)];
        let (block_text, other_text) = (&self.text[block.clone()], &self.text[other.clone()]);
        let (region, swapped, shift) = if up {
            (
                other.start..block.end,
                format!("{block_text}{gap}{other_text}"),
                -((other.len() + gap.len()) as isize),
            )
        } else {
            (
                block.start..other.end,
                format!("{other_text}{gap}{block_text}"),
                (other.len() + gap.len()) as isize,
            )
        };
        let (anchor, head) = (
            self.anchor.wrapping_add_signed(shift),
            self.head.wrapping_add_signed(shift),
        );
        self.edit(region, &swapped);
        (self.anchor, self.head) = (anchor, head);
        if let Some(edit) = self.undo.last_mut() {
            edit.after = (anchor, head);
        }
    }

    pub fn move_up(&mut self, extend: bool) {
        let (line, col) = self.line_col();
        let column = self.goal_column.unwrap_or(col);
        let target = if line == 0 {
            0
        } else {
            self.offset_at(line - 1, column)
        };
        self.move_to(target, extend, false);
        self.goal_column = Some(column);
    }

    pub fn move_down(&mut self, extend: bool) {
        let (line, col) = self.line_col();
        let column = self.goal_column.unwrap_or(col);
        let target = if line + 1 >= self.line_count() {
            self.text.len()
        } else {
            self.offset_at(line + 1, column)
        };
        self.move_to(target, extend, false);
        self.goal_column = Some(column);
    }

    /// Up or down one screen row of lines wrapped to `columns` cells.
    pub fn move_row(&mut self, down: bool, extend: bool, columns: usize) {
        let line = self.line_of(self.head);
        let range = self.line_range(line);
        let rows = wrap::segments(&self.text[range.clone()], columns);
        let at = wrap::segment_of(&rows, self.head - range.start);
        let column = self
            .goal_column
            .unwrap_or_else(|| wrap::width(&self.text[range.start + rows[at].start..self.head]));
        let row_of = |line: usize, row: Option<usize>| {
            let range = self.line_range(line);
            let text = &self.text[range.clone()];
            let rows = wrap::segments(text, columns);
            let row = row.unwrap_or(rows.len() - 1).min(rows.len() - 1);
            range.start + wrap::offset_in(text, &rows[row], column)
        };
        let target = if down {
            if at + 1 < rows.len() {
                row_of(line, Some(at + 1))
            } else if line + 1 < self.line_count() {
                row_of(line + 1, Some(0))
            } else {
                self.text.len()
            }
        } else if at > 0 {
            row_of(line, Some(at - 1))
        } else if line > 0 {
            row_of(line - 1, None)
        } else {
            0
        };
        self.move_to(target, extend, false);
        self.goal_column = Some(column);
    }

    pub fn move_home(&mut self, extend: bool) {
        let start = self.text[..self.head].rfind('\n').map_or(0, |i| i + 1);
        self.move_to(start, extend, true);
    }

    pub fn move_end(&mut self, extend: bool) {
        let end = self.line_range(self.line_of(self.head)).end;
        self.move_to(end, extend, true);
    }

    /// Moves the head to `offset` and keeps the anchor: the drag of a mouse selection.
    pub fn select_to(&mut self, offset: usize) {
        self.put_selection(self.anchor, self.clamp(offset));
        self.goal_column = None;
    }

    pub fn select_all(&mut self) {
        self.select(0..self.text.len());
    }

    /// Reverts the last edit. False when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        self.end_run();
        let Some(edit) = self.undo.pop() else {
            return false;
        };
        let end = edit.at + edit.inserted.len();
        self.replace(edit.at..end, &edit.removed);
        (self.anchor, self.head) = edit.before;
        self.goal_column = None;
        self.redo.push(edit);
        true
    }

    /// Reapplies the last undone edit. False when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        self.end_run();
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        let end = edit.at + edit.removed.len();
        self.replace(edit.at..end, &edit.inserted);
        (self.anchor, self.head) = edit.after;
        self.goal_column = None;
        self.undo.push(edit);
        true
    }

    fn edit(&mut self, range: Range<usize>, inserted: &str) {
        if range.is_empty() && inserted.is_empty() {
            return;
        }
        let range = self.covering(range);
        let before = (self.anchor, self.head);
        let removed = self.text[range.clone()].to_string();
        let one = |s: &str| s != "\n" && s.chars().count() == 1;
        let run = if one(inserted) {
            Some(Run::Typing)
        } else if inserted.is_empty() && one(&removed) && self.anchor == self.head {
            Some(Run::Erasing)
        } else {
            None
        };
        self.replace(range.clone(), inserted);
        let cursor = range.start + inserted.len();
        (self.anchor, self.head) = (cursor, cursor);
        self.goal_column = None;
        self.redo.clear();
        let grows = std::mem::replace(&mut self.run, run);
        if let Some(last) = self
            .undo
            .last_mut()
            .filter(|_| run.is_some() && grows == run)
        {
            let end = last.at + last.inserted.len();
            // At the end of what was typed, or over the letter still being composed there.
            if run == Some(Run::Typing) && range.end == end && range.start >= last.at {
                last.inserted.truncate(range.start - last.at);
                last.inserted.push_str(inserted);
                last.after = (cursor, cursor);
                return;
            }
            // Backspace eats towards the start, Delete towards the end.
            if run == Some(Run::Erasing) && (range.end == last.at || range.start == last.at) {
                if range.end == last.at {
                    last.removed.insert_str(0, &removed);
                    last.at = range.start;
                } else {
                    last.removed.push_str(&removed);
                }
                last.after = (cursor, cursor);
                return;
            }
        }
        self.undo.push(Edit {
            at: range.start,
            removed,
            inserted: inserted.to_string(),
            before,
            after: (cursor, cursor),
        });
    }

    /// The only place the text changes: keeps the line index and `modified` in step.
    fn replace(&mut self, range: Range<usize>, inserted: &str) {
        self.text.replace_range(range.clone(), inserted);
        // Line starts inside (start, end] vanish; later ones shift; the new text adds its own.
        let first = self.line_starts.partition_point(|&s| s <= range.start);
        let last = self.line_starts.partition_point(|&s| s <= range.end);
        let added = inserted
            .match_indices('\n')
            .map(|(i, _)| range.start + i + 1)
            .collect::<Vec<_>>();
        self.line_starts.splice(first..last, added);
        let tail = first + inserted.matches('\n').count();
        let delta = inserted.len() as isize - (range.end - range.start) as isize;
        for start in &mut self.line_starts[tail..] {
            *start = start.wrapping_add_signed(delta);
        }
        self.modified = self.text != self.persisted;
    }

    /// Byte range of `line` without its line break. `line` must be below `line_count()`.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.line_starts[line];
        let end = self
            .line_starts
            .get(line + 1)
            .map_or(self.text.len(), |next| {
                let line = &self.text[start..next - 1];
                start + line.strip_suffix('\r').unwrap_or(line).len()
            });
        start..end
    }

    /// Zero-based line containing `offset`.
    pub fn line_of(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= offset) - 1
    }

    /// Moving the cursor or the selection ends the run of typing.
    fn put_selection(&mut self, anchor: usize, head: usize) {
        if (anchor, head) != (self.anchor, self.head) {
            self.end_run();
        }
        (self.anchor, self.head) = (anchor, head);
    }

    fn move_to(&mut self, target: usize, extend: bool, reset_goal: bool) {
        let target = self.whole(target);
        let anchor = if extend { self.anchor } else { target };
        self.put_selection(anchor, target);
        if reset_goal {
            self.goal_column = None;
        }
    }

    /// Offset of `column` on `line`, clamped to the end of that line.
    fn offset_at(&self, line: usize, column: usize) -> usize {
        let range = self.line_range(line.min(self.line_starts.len() - 1));
        self.text[range.clone()]
            .char_indices()
            .nth(column)
            .map_or(range.end, |(i, _)| range.start + i)
    }

    /// Where the cursor may rest for `offset`: the nearest edge of a mark it falls in.
    fn clamp(&self, offset: usize) -> usize {
        self.whole(self.boundary(offset))
    }

    fn mark_around(&self, at: usize) -> Option<Range<usize>> {
        self.atomic_marks
            .then(|| prompt::mark_around(&self.text, at))
            .flatten()
    }

    fn whole(&self, at: usize) -> usize {
        self.mark_around(at).map_or(at, |mark| {
            if at - mark.start <= mark.end - at {
                mark.start
            } else {
                mark.end
            }
        })
    }

    /// `range` grown to hold every mark it would cut; a bare cursor moves out of one.
    fn covering(&self, range: Range<usize>) -> Range<usize> {
        if range.is_empty() {
            let at = self.whole(range.start);
            return at..at;
        }
        let start = self
            .mark_around(range.start)
            .map_or(range.start, |m| m.start);
        let end = self.mark_around(range.end).map_or(range.end, |m| m.end);
        start..end
    }

    fn boundary(&self, offset: usize) -> usize {
        let mut at = offset.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        if self.text[..at].ends_with('\r') && self.text[at..].starts_with('\n') {
            at -= 1;
        }
        at
    }

    /// A mark is a word of its own.
    fn prev_word(&self, offset: usize) -> usize {
        let before = self.text[..offset].trim_end();
        if let Some(mark) = self.mark_ending(before.len()) {
            return mark.start;
        }
        let Some(last) = before.chars().next_back() else {
            return 0;
        };
        let kind = word_kind(last);
        let run: usize = before
            .chars()
            .rev()
            .take_while(|&c| !c.is_whitespace() && word_kind(c) == kind)
            .map(char::len_utf8)
            .sum();
        let start = before.len() - run;
        self.mark_around(start).map_or(start, |mark| mark.end)
    }

    fn next_word(&self, offset: usize) -> usize {
        let rest = &self.text[offset..];
        let mut chars = rest.char_indices().peekable();
        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        let Some(&(_, first)) = chars.peek() else {
            return self.text.len();
        };
        let from = offset + rest.len() - rest.trim_start().len();
        if let Some(mark) = self.mark_starting(from) {
            return mark.end;
        }
        let kind = word_kind(first);
        let end = chars
            .find(|&(_, c)| c.is_whitespace() || word_kind(c) != kind)
            .map_or(rest.len(), |(i, _)| i);
        let end = offset + end;
        self.mark_around(end).map_or(end, |mark| mark.start)
    }

    fn mark_starting(&self, at: usize) -> Option<Range<usize>> {
        self.mark_around(at + 1).filter(|mark| mark.start == at)
    }

    fn mark_ending(&self, at: usize) -> Option<Range<usize>> {
        self.mark_around(at.checked_sub(1)?)
            .filter(|mark| mark.end == at)
    }

    fn prev_boundary(&self, offset: usize) -> usize {
        if let Some(mark) = self.mark_ending(offset) {
            return mark.start;
        }
        if self.text[..offset].ends_with("\r\n") {
            return offset - 2;
        }
        self.text[..offset]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        if let Some(mark) = self.mark_starting(offset) {
            return mark.end;
        }
        if self.text[offset..].starts_with("\r\n") {
            return offset + 2;
        }
        self.text[offset..]
            .chars()
            .next()
            .map_or(offset, |c| offset + c.len_utf8())
    }
}

fn line_starts_of(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum WordKind {
    Word,
    Symbol,
}

/// Where `query` appears in `text`, ignoring case, without overlaps.
pub fn occurrences(text: &str, query: &str) -> Vec<Range<usize>> {
    let wanted: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let mut found = Vec::new();
    let mut skip = 0;
    for (start, _) in text.char_indices().filter(|_| !wanted.is_empty()) {
        if start < skip {
            continue;
        }
        let mut matched = 0;
        let mut end = start;
        for c in text[start..].chars() {
            let lower = c.to_lowercase();
            let length = lower.len();
            if !wanted[matched..].iter().copied().take(length).eq(lower) {
                break;
            }
            matched += length;
            end += c.len_utf8();
            if matched == wanted.len() {
                found.push(start..end);
                skip = end;
                break;
            }
        }
    }
    found
}

fn word_kind(c: char) -> WordKind {
    if c.is_alphanumeric() || c == '_' {
        WordKind::Word
    } else {
        WordKind::Symbol
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(buffer: &mut Buffer, text: &str) {
        for c in text.chars() {
            let range = buffer.selection();
            buffer.type_over(range, &c.to_string());
        }
    }

    #[test]
    fn a_run_of_typing_is_one_undo_step() {
        let mut buffer = Buffer::new("");
        typed(&mut buffer, "hola mundo");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "");
        assert!(buffer.redo());
        assert_eq!(buffer.text(), "hola mundo");
    }

    #[test]
    fn moving_a_new_line_a_pause_or_a_save_ends_the_run() {
        let steps: [fn(&mut Buffer); 4] = [
            |b| {
                b.move_left(false);
                b.move_right(false);
            },
            |b| typed(b, "\n"),
            Buffer::end_run,
            Buffer::mark_saved,
        ];
        for step in steps {
            let mut buffer = Buffer::new("");
            typed(&mut buffer, "one");
            step(&mut buffer);
            let kept = buffer.text().to_owned();
            typed(&mut buffer, "two");
            assert!(buffer.undo());
            assert_eq!(buffer.text(), kept);
        }
    }

    #[test]
    fn deletions_run_together_and_apart_from_typing() {
        let mut buffer = Buffer::new("");
        typed(&mut buffer, "hola");
        buffer.delete_backward();
        buffer.delete_backward();
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "hola");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "");
    }

    #[test]
    fn a_composed_letter_stays_in_its_run_and_a_paste_is_its_own_step() {
        let mut buffer = Buffer::new("");
        typed(&mut buffer, "a\u{b4}");
        // The dead key's mark is replaced by the letter it accents.
        buffer.type_over(1..3, "\u{e1}");
        buffer.insert("pasted");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "a\u{e1}");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "");
    }

    #[test]
    fn a_wrapped_line_is_walked_row_by_row_keeping_the_column() {
        let mut buffer = Buffer::new("abcdefgh\nij");
        buffer.set_cursor(2);
        let walk = |b: &mut Buffer, down| {
            b.move_row(down, false, 3);
            b.cursor()
        };
        // Rows: "abc" "def" "gh" "ij".
        assert_eq!(walk(&mut buffer, true), 5);
        assert_eq!(walk(&mut buffer, true), 8);
        assert_eq!(walk(&mut buffer, true), 11);
        assert_eq!(walk(&mut buffer, false), 8);
        assert_eq!(walk(&mut buffer, false), 5);
        assert_eq!(walk(&mut buffer, false), 2);
        assert_eq!(walk(&mut buffer, false), 0);
        buffer.move_row(true, true, 3);
        assert_eq!(buffer.selection(), 0..5);
    }

    /// "a [Image#1] b": the mark is bytes 2..11.
    fn marked() -> Buffer {
        Buffer::new("a [Image#1] b").with_atomic_marks()
    }

    #[test]
    fn the_cursor_jumps_over_a_mark() {
        let mut buffer = marked();
        buffer.set_cursor(2);
        buffer.move_right(false);
        assert_eq!(buffer.cursor(), 11);
        buffer.move_left(true);
        assert_eq!(buffer.selection(), 2..11);
        buffer.set_cursor(13);
        buffer.move_word_left(false);
        buffer.move_word_left(false);
        assert_eq!(buffer.cursor(), 2);
        buffer.move_word_right(false);
        assert_eq!(buffer.cursor(), 11);
    }

    #[test]
    fn a_click_or_a_vertical_move_lands_on_an_edge_of_a_mark() {
        let mut buffer = marked();
        buffer.set_cursor(4);
        assert_eq!(buffer.cursor(), 2);
        buffer.set_cursor(9);
        assert_eq!(buffer.cursor(), 11);
        let mut buffer = Buffer::new("abcd\n[Image#1]").with_atomic_marks();
        buffer.set_cursor(3);
        buffer.move_down(false);
        assert_eq!(buffer.cursor(), 5);
        buffer.set_cursor(3);
        buffer.move_row(true, false, 20);
        assert_eq!(buffer.cursor(), 5);
    }

    #[test]
    fn a_deletion_takes_the_whole_mark_and_nothing_else() {
        type Deletion = (usize, fn(&mut Buffer));
        let deletions: [Deletion; 4] = [
            (11, Buffer::delete_backward),
            (2, Buffer::delete_forward),
            (11, Buffer::delete_word_backward),
            (2, Buffer::delete_word_forward),
        ];
        for (at, delete) in deletions {
            let mut buffer = marked();
            buffer.set_cursor(at);
            delete(&mut buffer);
            assert_eq!((buffer.text(), buffer.cursor()), ("a  b", 2));
            assert!(buffer.undo());
            assert_eq!(buffer.text(), "a [Image#1] b");
        }
        let mut buffer = Buffer::new("([Image#12].").with_atomic_marks();
        buffer.set_cursor(12);
        buffer.move_word_left(false);
        assert_eq!(buffer.cursor(), 11);
        buffer.set_cursor(0);
        buffer.delete_word_forward();
        assert_eq!(buffer.text(), "[Image#12].");
    }

    #[test]
    fn a_selection_never_cuts_a_mark() {
        let mut buffer = marked();
        buffer.select(0..5);
        assert_eq!(buffer.selection(), 0..11);
        buffer.set_cursor(0);
        buffer.select_to(9);
        assert_eq!(buffer.selection(), 0..11);
        buffer.select_word(5);
        assert_eq!(buffer.selection(), 2..11);
        buffer.type_over(4..6, "x");
        assert_eq!(buffer.text(), "a x b");
    }

    #[test]
    fn marks_stay_atomic_after_a_restart_and_are_plain_text_elsewhere() {
        let mut buffer = marked();
        buffer.restart("[Image#2]");
        buffer.set_cursor(9);
        buffer.delete_backward();
        assert_eq!(buffer.text(), "");
        let mut plain = Buffer::new("[Image#1]");
        plain.set_cursor(9);
        plain.delete_backward();
        assert_eq!(plain.text(), "[Image#1");
    }
}
