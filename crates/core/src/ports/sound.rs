//! Playing the short sounds of the application and keeping the user's own.
use std::{
    io,
    path::{Path, PathBuf},
};

/// How loud a file is along its length.
#[derive(Debug, Clone, PartialEq)]
pub struct Waveform {
    /// One peak from 0 to 1 for each [`Waveform::STEP`] milliseconds.
    pub peaks: Vec<f32>,
    pub millis: u64,
}

impl Waveform {
    pub const STEP: u64 = 10;
}

/// The sounds there are to choose from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    /// Those that come with the application, each named by its file stem.
    pub built_in: Vec<PathBuf>,
    /// Those the user cut, each named by its file stem.
    pub custom: Vec<PathBuf>,
}

fn unsupported<T>() -> io::Result<T> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Everything but playing is unsupported unless said otherwise. All of it blocks.
pub trait Sounds: Send + Sync {
    /// Plays the audio file at `path` to its end.
    fn play(&self, path: &Path) -> io::Result<()>;

    fn library(&self) -> io::Result<Library> {
        unsupported()
    }

    fn waveform(&self, _path: &Path) -> io::Result<Waveform> {
        unsupported()
    }

    /// Copies from `start` to `end`, in milliseconds, into a sound of the user called
    /// `name`, or into a throwaway one to listen to when there is none.
    fn cut(
        &self,
        _source: &Path,
        _start: u64,
        _end: u64,
        _name: Option<&str>,
    ) -> io::Result<PathBuf> {
        unsupported()
    }

    /// Deletes a sound of the user; anything else is refused.
    fn remove(&self, _path: &Path) -> io::Result<()> {
        unsupported()
    }
}
