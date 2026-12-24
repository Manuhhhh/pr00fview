//! What the SQL panel needs from a database, whichever it is.
use std::sync::Arc;

/// A longer cell is cut when read.
pub(super) const MAX_CELL: usize = 64 * 1024;
/// Rows stop being kept past this many bytes in one answer.
const MAX_KEPT: usize = 64 * 1024 * 1024;

pub(super) type Row = Vec<Option<String>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Object {
    /// Empty where there is only one.
    pub schema: String,
    pub name: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Table,
    View,
    MaterializedView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Column {
    pub name: String,
    pub kind: String,
    pub nullable: bool,
    pub default: Option<String>,
    /// Part of the primary key.
    pub key: bool,
}

/// What one statement answered.
#[derive(Debug, Default)]
pub(super) struct Answer {
    /// `None` when the statement gives no rows.
    pub columns: Option<Vec<String>>,
    pub rows: Vec<Row>,
    /// Rows given or changed, those not kept included.
    pub count: u64,
    bytes: usize,
}

impl Answer {
    /// Keeps `row` while there is room; the rest is only counted.
    pub(super) fn add(&mut self, limit: usize, row: impl FnOnce() -> Row) {
        self.count += 1;
        if self.rows.len() < limit && self.bytes < MAX_KEPT {
            let row = row();
            self.bytes += row.iter().flatten().map(String::len).sum::<usize>();
            self.rows.push(row);
        }
    }
}

pub(super) fn cut(text: &str) -> String {
    let mut end = text.len().min(MAX_CELL);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Stops what a connection is running, from another thread.
pub(super) type Cancel = Arc<dyn Fn() + Send + Sync>;

pub(super) trait Database: Send {
    fn objects(&mut self) -> Result<Vec<Object>, String>;

    fn columns(&mut self, object: &Object) -> Result<Vec<Column>, String>;

    /// Name and definition of its indexes, constraints and the like.
    fn details(&mut self, object: &Object) -> Result<Vec<(String, String)>, String>;

    /// Runs every statement of `sql` as written. The answers are those before the error, if any.
    fn run(&mut self, sql: &str, limit: usize) -> (Vec<Answer>, Option<String>);

    /// The databases of the server, when there can be several.
    fn databases(&mut self) -> Vec<String> {
        Vec::new()
    }

    fn cancel(&self) -> Cancel;

    fn literal(&self, text: &str) -> String;

    /// One statement expected to answer rows.
    fn rows(&mut self, sql: &str, limit: usize) -> Result<Answer, String> {
        let (answers, problem) = self.run(sql, limit);
        match problem {
            Some(problem) => Err(problem),
            None => Ok(answers.into_iter().next_back().unwrap_or_default()),
        }
    }
}

pub(super) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl Object {
    /// Its name as SQL reads it.
    pub(super) fn sql(&self) -> String {
        match self.schema.is_empty() {
            true => quoted(&self.name),
            false => format!("{}.{}", quoted(&self.schema), quoted(&self.name)),
        }
    }

    pub(super) fn title(&self) -> String {
        match self.schema.is_empty() {
            true => self.name.clone(),
            false => format!("{}.{}", self.schema, self.name),
        }
    }
}
