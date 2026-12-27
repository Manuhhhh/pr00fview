//! Local images for the backgrounds, decoded within fixed bounds.
use image::{ImageReader, Limits};
use pr00fview_core::ports::picture::{BUILT_IN_PREFIX, Picture, Pictures};
use std::{
    fs::{self, File},
    io::{self, Cursor, Read},
    path::Path,
};

/// Larger files are refused before anything is decoded.
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Images with a longer side are refused.
pub const MAX_SOURCE_SIDE: u32 = 8192;
/// Longer sides are scaled down to this, keeping the shape.
pub const MAX_SIDE: u32 = 2560;

pub struct LocalPictures;

impl Pictures for LocalPictures {
    fn load(&self, path: &Path) -> io::Result<Picture> {
        if let Some(name) = path.to_str().and_then(|p| p.strip_prefix(BUILT_IN_PREFIX)) {
            let bytes = built_in(name).ok_or_else(|| io::Error::other("no such built-in image"))?;
            return decode(bytes.to_vec());
        }
        decode(read(path)?)
    }
}

/// The bytes of a regular file no larger than [`MAX_FILE_BYTES`].
pub(crate) fn read(path: &Path) -> io::Result<Vec<u8>> {
    // Checked before opening: opening a pipe would wait for a writer.
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::other("the file is too large"));
    }
    Ok(bytes)
}

fn built_in(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "Hexagonal" => include_bytes!("../assets/backgrounds/hexagonal.jpg"),
        "Flora" => include_bytes!("../assets/backgrounds/flora.jpg"),
        "2000s" => include_bytes!("../assets/backgrounds/2000s.jpg"),
        "Mooncat" => include_bytes!("../assets/backgrounds/mooncat.jpg"),
        "Astral" => include_bytes!("../assets/backgrounds/astral.jpg"),
        "Blown Away" => include_bytes!("../assets/backgrounds/blown-away.jpg"),
        _ => return None,
    })
}

pub(crate) fn decode(bytes: Vec<u8>) -> io::Result<Picture> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    reader.limits(limits);
    let mut image = reader.decode().map_err(io::Error::other)?;
    if image.width().max(image.height()) > MAX_SIDE {
        image = image.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    let image = image.into_rgba8();
    let (width, height) = image.dimensions();
    let mut bgra = image.into_raw();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Picture {
        width,
        height,
        bgra,
    })
}

#[cfg(test)]
mod built_in_tests {
    use super::*;
    use pr00fview_core::ports::picture::BUILT_IN;

    #[test]
    fn every_built_in_image_can_be_read() {
        for name in BUILT_IN.iter().flatten() {
            let path = format!("{BUILT_IN_PREFIX}{name}");
            let picture = LocalPictures.load(path.as_ref()).expect(name);
            assert!(picture.width > 0 && picture.height > 0, "{name}");
        }
        assert!(LocalPictures.load("builtin:Missing".as_ref()).is_err());
    }
}
