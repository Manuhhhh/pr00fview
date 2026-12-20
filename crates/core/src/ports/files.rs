//! File port. Adapters decide what a path is relative to.
use std::{io, path::Path};

pub trait FileReader {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
}
