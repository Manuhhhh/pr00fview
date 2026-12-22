//! Playing a short sound the user chose.
use std::{io, path::Path};

pub trait Sounds: Send + Sync {
    /// Plays the audio file at `path` to its end. Blocking.
    fn play(&self, path: &Path) -> io::Result<()>;
}
