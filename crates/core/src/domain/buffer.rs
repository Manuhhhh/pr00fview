//! A multi-line text buffer with a selection and undo history. Pure: no I/O, no UI.
//!
//! Offsets are byte offsets that always sit on a `char` boundary. Lines and columns are
//! zero-based and counted in `char`s.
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

#[derive(Debug, Clone)]
pub struct Buffer {
    text: String,
    anchor: usize,
    head: usize,
    /// Column kept across vertical moves, so short lines do not drag the cursor left.
    goal_column: Option<usize>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// Text opened from disk or most recently written, independent of undo history.
    persisted: String,
}

impl Buffer {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            persisted: text.clone(),
            text,
            anchor: 0,
            head: 0,
            goal_column: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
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
        self.text.matches('\n').count() + 1
    }

    /// Zero-based line and column (in chars) of the cursor.
    pub fn line_col(&self) -> (usize, usize) {
        let before = &self.text[..self.head];
        let line = before.matches('\n').count();
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        (line, before[start..].chars().count())
    }

    /// True when the draft differs from the persisted snapshot.
    pub fn modified(&self) -> bool {
        self.text != self.persisted
    }

    /// The baseline for the next compare-before-write.
    pub fn persisted(&self) -> &str {
        &self.persisted
    }

    /// Records the bytes actually written, leaving the draft and its history untouched.
    pub fn mark_persisted(&mut self, written: String) {
        self.persisted = written;
    }

    pub fn mark_saved(&mut self) {
        self.mark_persisted(self.text.clone());
    }

    pub fn set_cursor(&mut self, offset: usize) {
        let at = self.clamp(offset);
        self.anchor = at;
        self.head = at;
        self.goal_column = None;
    }

    pub fn select(&mut self, range: Range<usize>) {
        self.anchor = self.clamp(range.start);
        self.head = self.clamp(range.end);
        self.goal_column = None;
    }

    /// Replaces the selection with `text` and puts the cursor after it.
    pub fn insert(&mut self, text: &str) {
        let range = self.selection();
        self.edit(range, text);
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

    pub fn move_home(&mut self, extend: bool) {
        let start = self.text[..self.head].rfind('\n').map_or(0, |i| i + 1);
        self.move_to(start, extend, true);
    }

    pub fn move_end(&mut self, extend: bool) {
        let end = self.text[self.head..]
            .find('\n')
            .map_or(self.text.len(), |i| self.head + i);
        self.move_to(end, extend, true);
    }

    /// Moves the head to `offset` and keeps the anchor: the drag of a mouse selection.
    pub fn select_to(&mut self, offset: usize) {
        self.head = self.clamp(offset);
        self.goal_column = None;
    }

    pub fn select_all(&mut self) {
        self.select(0..self.text.len());
    }

    /// Reverts the last edit. False when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(edit) = self.undo.pop() else {
            return false;
        };
        let end = edit.at + edit.inserted.len();
        self.text.replace_range(edit.at..end, &edit.removed);
        (self.anchor, self.head) = edit.before;
        self.goal_column = None;
        self.redo.push(edit);
        true
    }

    /// Reapplies the last undone edit. False when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        let end = edit.at + edit.removed.len();
        self.text.replace_range(edit.at..end, &edit.inserted);
        (self.anchor, self.head) = edit.after;
        self.goal_column = None;
        self.undo.push(edit);
        true
    }

    fn edit(&mut self, range: Range<usize>, inserted: &str) {
        if range.is_empty() && inserted.is_empty() {
            return;
        }
        let before = (self.anchor, self.head);
        let removed = self.text[range.clone()].to_string();
        self.text.replace_range(range.clone(), inserted);
        let cursor = range.start + inserted.len();
        (self.anchor, self.head) = (cursor, cursor);
        self.goal_column = None;
        self.redo.clear();
        self.undo.push(Edit {
            at: range.start,
            removed,
            inserted: inserted.to_string(),
            before,
            after: (cursor, cursor),
        });
    }

    fn move_to(&mut self, target: usize, extend: bool, reset_goal: bool) {
        self.head = target;
        if !extend {
            self.anchor = target;
        }
        if reset_goal {
            self.goal_column = None;
        }
    }

    /// Offset of `column` on `line`, clamped to the end of that line.
    fn offset_at(&self, line: usize, column: usize) -> usize {
        let mut start = 0;
        for _ in 0..line {
            start += self.text[start..].find('\n').map_or(0, |i| i + 1);
        }
        let rest = &self.text[start..];
        let line_len = rest.find('\n').unwrap_or(rest.len());
        let within = rest[..line_len]
            .char_indices()
            .nth(column)
            .map_or(line_len, |(i, _)| i);
        start + within
    }

    fn clamp(&self, offset: usize) -> usize {
        let mut at = offset.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn prev_boundary(&self, offset: usize) -> usize {
        self.text[..offset]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.text[offset..]
            .chars()
            .next()
            .map_or(offset, |c| offset + c.len_utf8())
    }
}
