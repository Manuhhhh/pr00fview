//! Reading a local image to draw behind a view.
use std::{io, path::Path};

/// A decoded image: `width * height` pixels of blue, green, red and straight alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// What a path to an image that comes with the app starts with, before its name.
pub const BUILT_IN_PREFIX: &str = "builtin:";

/// The images that come with the app: those for file text, then those for the terminal.
pub const BUILT_IN: [[&str; 3]; 2] = [
    ["Hexagonal", "Flora", "2000s"],
    ["Mooncat", "Astral", "Blown Away"],
];

/// Reads and decodes a local image, bounded in file and pixel size. Blocking.
pub trait Pictures: Send + Sync {
    fn load(&self, path: &Path) -> io::Result<Picture>;
}
