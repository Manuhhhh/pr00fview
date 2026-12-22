use pr00fview_core::ports::picture::Pictures;
use std::{fs, io, path::Path};
use verify_core::picture::{LocalPictures, MAX_FILE_BYTES, MAX_SIDE};

fn png(path: &Path, width: u32, height: u32, rgba: [u8; 4]) {
    image::RgbaImage::from_pixel(width, height, image::Rgba(rgba))
        .save(path)
        .unwrap();
}

#[test]
fn a_png_is_decoded_to_bgra() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    png(&path, 2, 1, [1, 2, 3, 4]);
    let picture = LocalPictures.load(&path).unwrap();
    assert_eq!((picture.width, picture.height), (2, 1));
    assert_eq!(picture.bgra, [3, 2, 1, 4, 3, 2, 1, 4]);
}

#[test]
fn a_large_image_is_scaled_down_keeping_its_shape() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.png");
    png(&path, MAX_SIDE * 2, 10, [0, 0, 0, 255]);
    let picture = LocalPictures.load(&path).unwrap();
    assert_eq!((picture.width, picture.height), (MAX_SIDE, 5));
}

#[test]
fn a_missing_invalid_or_oversized_file_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let missing = LocalPictures.load(&dir.path().join("none.png"));
    assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
    let text = dir.path().join("text.png");
    fs::write(&text, "not an image").unwrap();
    assert!(LocalPictures.load(&text).is_err());
    assert!(LocalPictures.load(dir.path()).is_err());
    let huge = dir.path().join("huge.png");
    fs::File::create(&huge)
        .unwrap()
        .set_len(MAX_FILE_BYTES + 1)
        .unwrap();
    assert!(
        LocalPictures
            .load(&huge)
            .unwrap_err()
            .to_string()
            .contains("large")
    );
    let tall = dir.path().join("tall.png");
    png(&tall, 1, 9000, [0, 0, 0, 255]);
    assert!(LocalPictures.load(&tall).is_err());
}
