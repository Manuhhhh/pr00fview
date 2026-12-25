//! Notes on diffs kept between runs. Every method blocks.
use crate::domain::note::Note;
use std::{io, path::Path};

pub trait Notes: Send + Sync {
    /// The notes kept for the diffs of the folder at `root`.
    fn load(&self, root: &Path) -> io::Result<Vec<Note>>;
    /// Replaces what is kept for `root`; no notes removes it.
    fn save(&self, root: &Path, notes: &[Note]) -> io::Result<()>;
}
