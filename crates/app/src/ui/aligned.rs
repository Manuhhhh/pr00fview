//! How an editor lays its document out beside another text. Rows that hold no line of the
//! document are only painted: nothing here ever reaches the text.
use super::style::Highlights;
use gpui::SharedString;
use proofview_core::domain::compare::{Row, Shown};
use std::{collections::HashMap, ops::Range, rc::Rc};

/// The old side of a comparison, ready to paint: one entry per line.
#[derive(Default)]
pub struct Side {
    pub lines: Vec<SharedString>,
    pub styles: Vec<Highlights>,
}

/// The bytes that changed inside a line, by line, for each side.
#[derive(Default)]
pub struct Words {
    pub old: HashMap<usize, Vec<Range<usize>>>,
    pub new: HashMap<usize, Vec<Range<usize>>>,
}

/// The color of a whole row of one column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tint {
    Added,
    Removed,
    /// Nothing is there: a blank facing the other side, or a fold.
    Blank,
}

pub struct Aligned {
    pub shown: Vec<Shown>,
    /// Two columns; otherwise removed lines are rows of the only one.
    pub split: bool,
    pub old: Rc<Side>,
    pub words: Rc<Words>,
    /// Visual row of each line of the document.
    row_of: Vec<usize>,
    /// For each fold, by visual row, the first document line it hides.
    folds: HashMap<usize, usize>,
}

impl Aligned {
    /// `rows` are the ones `shown` was folded from.
    pub fn new(
        rows: &[Row],
        shown: Vec<Shown>,
        split: bool,
        old: Rc<Side>,
        words: Rc<Words>,
    ) -> Self {
        let mut row_of = Vec::new();
        let mut folds = HashMap::new();
        let mut place = |line: usize, visual: usize| {
            if row_of.len() <= line {
                row_of.resize(line + 1, visual);
            }
            row_of[line] = visual;
        };
        for (visual, slot) in shown.iter().enumerate() {
            match *slot {
                Shown::Row(row) => {
                    if let Some(line) = row.new {
                        place(line, visual);
                    }
                }
                Shown::Fold { start, len } => {
                    let hidden = rows[start..start + len].iter().filter_map(|r| r.new);
                    for (at, line) in hidden.enumerate() {
                        place(line, visual);
                        if at == 0 {
                            folds.insert(visual, line);
                        }
                    }
                }
            }
        }
        Self {
            shown,
            split,
            old,
            words,
            row_of,
            folds,
        }
    }

    /// The color of the document's column on `visual`, its numbers included.
    pub fn tint(&self, visual: usize) -> Option<Tint> {
        match self.shown.get(visual)? {
            Shown::Fold { .. } => Some(Tint::Blank),
            Shown::Row(row) if !row.changed => None,
            Shown::Row(row) if row.new.is_some() => Some(Tint::Added),
            // In two columns the removed line is on the old side.
            Shown::Row(_) if self.split => Some(Tint::Blank),
            Shown::Row(_) => Some(Tint::Removed),
        }
    }

    /// The color of the old column of a two-column comparison.
    pub fn old_tint(&self, visual: usize) -> Option<Tint> {
        match self.shown.get(visual)? {
            Shown::Row(row) if row.old.is_none() => Some(Tint::Blank),
            Shown::Row(row) if row.changed => Some(Tint::Removed),
            Shown::Row(_) => None,
            Shown::Fold { .. } => Some(Tint::Blank),
        }
    }

    /// The line numbers of `visual` in the old and in the new file, counted from 1. Blanks
    /// and folds have none.
    pub fn numbers(&self, visual: usize) -> (Option<usize>, Option<usize>) {
        self.row(visual).map_or((None, None), |row| {
            (row.old.map(|n| n + 1), row.new.map(|n| n + 1))
        })
    }

    pub fn row_of(&self, line: usize) -> usize {
        self.row_of.get(line).copied().unwrap_or(line)
    }

    pub fn row(&self, visual: usize) -> Option<Row> {
        match self.shown.get(visual) {
            Some(Shown::Row(row)) => Some(*row),
            _ => None,
        }
    }

    /// The first line a fold at `visual` hides.
    pub fn fold_at(&self, visual: usize) -> Option<usize> {
        self.folds.get(&visual).copied()
    }

    /// The document line on `visual`, or the closest one below it, then above it.
    pub fn nearest_line(&self, visual: usize) -> Option<usize> {
        let at = visual.min(self.shown.len());
        let line = |v: usize| self.row(v).and_then(|r| r.new);
        (at..self.shown.len())
            .find_map(line)
            .or_else(|| (0..at).rev().find_map(line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proofview_core::domain::compare::{align, unified};

    fn aligned(split: bool) -> Aligned {
        let rows = align("a\nb\nc", "a\nB\nB2\nc");
        let rows = if split { rows } else { unified(&rows) };
        let shown = rows.iter().copied().map(Shown::Row).collect();
        Aligned::new(&rows, shown, split, Rc::default(), Rc::default())
    }

    #[test]
    fn whole_rows_are_tinted_and_blanks_are_not_numbered() {
        use Tint::*;
        let split = aligned(true);
        let row = |a: &Aligned, v| (a.old_tint(v), a.tint(v), a.numbers(v));
        assert_eq!(row(&split, 0), (None, None, (Some(1), Some(1))));
        assert_eq!(
            row(&split, 1),
            (Some(Removed), Some(Added), (Some(2), Some(2)))
        );
        assert_eq!(row(&split, 2), (Some(Blank), Some(Added), (None, Some(3))));
        assert_eq!(row(&split, 3), (None, None, (Some(3), Some(4))));
        let one = aligned(false);
        assert_eq!(
            (one.tint(1), one.numbers(1)),
            (Some(Removed), (Some(2), None))
        );
        assert_eq!(
            (one.tint(2), one.numbers(2)),
            (Some(Added), (None, Some(2)))
        );
    }
}
