//! Use case: save an edited file without overwriting what changed on disk since it was opened.
use std::{fmt, io, path::Path};

use crate::ports::files::{FileReader, FileWriter};

#[derive(Debug)]
pub enum SaveError {
    /// The file on disk differs from the text the editor opened. Nothing was written.
    ChangedOnDisk,
    /// The current file could not be read, so it cannot be compared. Nothing was written.
    Unreadable(io::Error),
    /// The write failed; carries the adapter's error unchanged.
    Write(io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChangedOnDisk => {
                write!(
                    f,
                    "El archivo cambió en disco desde que se abrió; no se guardó"
                )
            }
            Self::Unreadable(e) => write!(f, "No se pudo leer el archivo para comparar: {e}"),
            Self::Write(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// Writes `edited` to `path` only when the file on disk still holds exactly `opened`.
pub fn save_file<F: FileReader + FileWriter + ?Sized>(
    files: &F,
    path: &Path,
    opened: &str,
    edited: &str,
) -> Result<(), SaveError> {
    let current = files.read(path).map_err(SaveError::Unreadable)?;
    if current != opened.as_bytes() {
        return Err(SaveError::ChangedOnDisk);
    }
    files
        .write(path, edited.as_bytes())
        .map_err(SaveError::Write)
}
