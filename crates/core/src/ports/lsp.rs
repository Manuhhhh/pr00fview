//! Port: a language server that stays alive while files of its language are open. What it
//! says is never verification evidence.

use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use crate::domain::{completion::Completion, diagnostic::Diagnostic};

/// A place in an open text, as the editor counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// Counted from 1.
    pub line: usize,
    /// Bytes from the start of the line.
    pub column: usize,
}

/// Where a definition is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// Relative to the workspace when it is inside it, absolute otherwise.
    pub path: PathBuf,
    pub at: Position,
}

/// One file as a rename leaves it. Nothing has been written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    /// Relative to the workspace.
    pub path: PathBuf,
    /// The text the edits were made on.
    pub before: String,
    pub after: String,
}

pub trait LanguageServer: Send + Sync {
    /// The id its permission is stored under.
    fn id(&self) -> &str;

    fn name(&self) -> &str;

    /// Whether it serves files like `file`. Runs nothing.
    fn handles(&self, file: &Path) -> bool;

    /// Starts the server and shakes hands. Blocking; refuses without permission. Setting
    /// `cancel` gives up and stops what was started.
    fn start(&self, cancel: &AtomicBool) -> Result<Box<dyn LanguageSession>, String>;
}

/// Why the server did not get a text. It still has the one before, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    /// It is not reading yet: give the same text again later.
    Busy,
    /// Giving it again would not help.
    Refused(String),
}

/// A running server. Files are relative to the workspace. Dropping it stops the server.
pub trait LanguageSession: Send + Sync {
    /// Opens `file` with `text`, or replaces the text it has. Never blocks. On an error
    /// nothing was sent.
    fn sync(&self, file: &Path, text: &str) -> Result<(), SyncError>;

    /// The text last given for `file` is now on disk. Never blocks.
    fn saved(&self, file: &Path);

    /// Forgets `file` and what was said about it. Never blocks.
    fn close(&self, file: &Path);

    /// The latest findings about an open `file`, ordered by line. Never blocks.
    fn diagnostics(&self, file: &Path) -> Vec<Diagnostic>;

    /// Why the server stopped answering, if it did.
    fn problem(&self) -> Option<String>;

    /// What the server says about a position. Blocking, with a time limit.
    fn hover(&self, file: &Path, at: Position) -> Result<Option<String>, String>;

    /// Where what is at a position is defined. Blocking, with a time limit.
    fn definition(&self, file: &Path, at: Position) -> Result<Option<Location>, String>;

    /// What could be written at a position, best first. Blocking, with a time limit.
    fn completion(&self, _file: &Path, _at: Position) -> Result<Vec<Completion>, String> {
        Ok(Vec::new())
    }

    /// Whether the server can rename symbols. Never blocks.
    fn renames(&self) -> bool {
        false
    }

    /// The files that change when what is at a position is renamed. Blocking, with a time
    /// limit. Writes nothing.
    fn rename(&self, _file: &Path, _at: Position, _name: &str) -> Result<Vec<Renamed>, String> {
        Ok(Vec::new())
    }

    /// Kills the server and its process group. Safe to call twice.
    fn stop(&self);
}
