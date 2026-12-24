//! SQLite, compiled in.
use std::{path::Path, sync::Arc, time::Duration};

use rusqlite::{
    Batch, Connection, OpenFlags, fallible_iterator::FallibleIterator, types::ValueRef,
};

use super::database::{Answer, Cancel, Column, Database, Kind, Object, cut};

/// How long to wait for another program that is writing.
const BUSY: Duration = Duration::from_secs(5);

pub(super) struct Sqlite(Connection);

fn text(value: ValueRef) -> Option<String> {
    Some(match value {
        ValueRef::Null => return None,
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(n) => format!("{n:?}"),
        ValueRef::Text(bytes) => cut(&String::from_utf8_lossy(bytes)),
        ValueRef::Blob(bytes) if bytes.len() <= 32 => {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            format!("x'{hex}'")
        }
        ValueRef::Blob(bytes) => format!("<blob, {} bytes>", bytes.len()),
    })
}

/// The message alone: the statement is on screen already.
fn said(error: rusqlite::Error) -> String {
    match error {
        rusqlite::Error::SqlInputError { msg, .. } => msg,
        other => other.to_string(),
    }
}

impl Sqlite {
    /// Opens the file; it is only created when asked.
    pub(super) fn open(path: &Path, create: bool) -> Result<Self, String> {
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let connection = Connection::open_with_flags(path, flags)
            .and_then(|c| c.busy_timeout(BUSY).map(|()| c))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(connection))
    }

    fn statements(&self, sql: &str, limit: usize, out: &mut Vec<Answer>) -> rusqlite::Result<()> {
        let mut batch = Batch::new(&self.0, sql);
        while let Some(mut statement) = batch.next()? {
            let mut answer = Answer::default();
            let width = statement.column_count();
            if width == 0 {
                let before = self.0.total_changes();
                statement.execute([])?;
                answer.count = self.0.total_changes() - before;
            } else {
                let names = statement.column_names();
                answer.columns = Some(names.into_iter().map(str::to_owned).collect());
                let mut rows = statement.query([])?;
                while let Some(row) = rows.next()? {
                    answer.add(limit, || {
                        (0..width)
                            .map(|at| row.get_ref(at).ok().and_then(text))
                            .collect()
                    });
                }
            }
            out.push(answer);
        }
        Ok(())
    }

    fn read<T>(
        &self,
        sql: &str,
        name: &str,
        each: impl Fn(&rusqlite::Row) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, String> {
        let mut statement = self.0.prepare(sql).map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([name], each)
            .map_err(|e| e.to_string())?;
        Iterator::collect::<rusqlite::Result<_>>(rows).map_err(|e| e.to_string())
    }
}

impl Database for Sqlite {
    fn objects(&mut self) -> Result<Vec<Object>, String> {
        let sql = "SELECT name, type FROM sqlite_schema WHERE type IN ('table', 'view') \
                   AND name NOT LIKE ?1 ESCAPE '\\' ORDER BY type, name COLLATE NOCASE";
        self.read(sql, "sqlite\\_%", |row| {
            let view = row.get::<_, String>(1)? == "view";
            Ok(Object {
                schema: String::new(),
                name: row.get(0)?,
                kind: if view { Kind::View } else { Kind::Table },
            })
        })
    }

    fn columns(&mut self, object: &Object) -> Result<Vec<Column>, String> {
        // Hidden columns of virtual tables are not part of `SELECT *`.
        let sql = "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_xinfo(?1) \
                   WHERE hidden <> 1 ORDER BY cid";
        self.read(sql, &object.name, |row| {
            Ok(Column {
                name: row.get(0)?,
                kind: row.get::<_, String>(1)?.to_lowercase(),
                nullable: !row.get::<_, bool>(2)?,
                default: row.get(3)?,
                key: row.get::<_, i64>(4)? > 0,
            })
        })
    }

    fn details(&mut self, object: &Object) -> Result<Vec<(String, String)>, String> {
        let sql = "SELECT name, sql FROM sqlite_schema WHERE tbl_name = ?1 AND sql IS NOT NULL \
                   ORDER BY type = 'table' DESC, name";
        self.read(sql, &object.name, |row| Ok((row.get(0)?, row.get(1)?)))
    }

    fn run(&mut self, sql: &str, limit: usize) -> (Vec<Answer>, Option<String>) {
        let mut answers = Vec::new();
        let done = self.statements(sql, limit, &mut answers);
        (answers, done.err().map(said))
    }

    fn cancel(&self) -> Cancel {
        let handle = self.0.get_interrupt_handle();
        Arc::new(move || handle.interrupt())
    }

    fn literal(&self, text: &str) -> String {
        format!("'{}'", text.replace('\'', "''"))
    }
}
