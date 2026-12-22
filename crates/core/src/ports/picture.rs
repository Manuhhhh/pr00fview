//! Reading a local image to draw behind a view.
use std::{io, path::Path};

/// A decoded image: `width * height` pixels of blue, green, red and straight alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Reads and decodes a local image, bounded in file and pixel size. Blocking.
pub trait Pictures: Send + Sync {
    fn load(&self, path: &Path) -> io::Result<Picture>;
}
