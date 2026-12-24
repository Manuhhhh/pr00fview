//! Reading a local image to draw behind a view.
use std::{io, path::Path};

/// A decoded image: `width * height` pixels of blue, green, red and straight alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Picture {
    /// Turned 90 degrees clockwise as many times as `quarters`.
    pub fn turned(mut self, quarters: u8) -> Self {
        let (width, height) = (self.width as usize, self.height as usize);
        if width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(self.bgra.len()) {
            return self;
        }
        for _ in 0..quarters % 4 {
            let (width, height) = (self.width as usize, self.height as usize);
            let mut bgra = Vec::with_capacity(self.bgra.len());
            for x in 0..width {
                for y in (0..height).rev() {
                    let at = (y * width + x) * 4;
                    bgra.extend_from_slice(&self.bgra[at..at + 4]);
                }
            }
            self = Self {
                width: self.height,
                height: self.width,
                bgra,
            };
        }
        self
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_turns_clockwise_and_four_turns_leave_it_as_it_was() {
        let pixels = |names: &[u8]| names.iter().flat_map(|n| [*n; 4]).collect::<Vec<_>>();
        let picture = Picture {
            width: 3,
            height: 2,
            bgra: pixels(b"abcdef"),
        };
        let once = picture.clone().turned(1);
        assert_eq!((once.width, once.height), (2, 3));
        assert_eq!(once.bgra, pixels(b"daebfc"));
        assert_eq!(picture.clone().turned(2).bgra, pixels(b"fedcba"));
        assert_eq!(picture.clone().turned(4), picture);
    }

    #[test]
    fn a_picture_without_all_its_pixels_is_left_alone() {
        let short = Picture {
            width: 3,
            height: 2,
            bgra: vec![0; 5],
        };
        assert_eq!(short.clone().turned(1), short);
    }
}
