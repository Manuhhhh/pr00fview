//! Which files the media viewer shows and within what bounds.
use std::path::Path;

/// The largest frame a video is decoded to.
pub const MAX_FRAME: (u32, u32) = (1280, 720);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Image,
    Video,
    Svg,
}

pub fn media(path: &Path) -> Option<Media> {
    let suffix = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match suffix.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => Media::Image,
        "mp4" | "webm" | "mkv" | "mov" | "avi" => Media::Video,
        "svg" => Media::Svg,
        _ => return None,
    })
}

/// The size a `width` by `height` video is decoded at: within [`MAX_FRAME`], keeping the
/// shape, never enlarged, with even sides.
pub fn frame_size(width: u32, height: u32) -> (u32, u32) {
    let (max_width, max_height) = MAX_FRAME;
    let scale = (f64::from(max_width) / f64::from(width.max(1)))
        .min(f64::from(max_height) / f64::from(height.max(1)))
        .min(1.);
    let even = |side: u32| (((f64::from(side) * scale) as u32) & !1).max(2);
    (even(width), even(height))
}

/// `position` as `m:ss`, or `h:mm:ss` from one hour.
pub fn clock(millis: u64) -> String {
    let seconds = millis / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_suffix_of_the_viewer_is_told_apart_whatever_its_case() {
        for (names, kind) in [
            ("a.png a.jpg a.JPEG a.gif a.webp a.bmp", Media::Image),
            ("a.mp4 a.webm a.MKV a.mov a.avi", Media::Video),
            ("a.svg b.SVG", Media::Svg),
        ] {
            for name in names.split(' ') {
                assert_eq!(media(Path::new(name)), Some(kind), "{name}");
            }
        }
        for name in ["a.rs", "png", "a.png.txt", "a.md"] {
            assert_eq!(media(Path::new(name)), None, "{name}");
        }
    }

    #[test]
    fn a_frame_fits_the_bound_keeping_its_shape_with_even_sides() {
        assert_eq!(frame_size(3840, 2160), (1280, 720));
        assert_eq!(frame_size(1080, 1920), (404, 720));
        assert_eq!(frame_size(640, 480), (640, 480));
        assert_eq!(frame_size(641, 481), (640, 480));
        assert_eq!(frame_size(1, 5000), (2, 720));
    }

    #[test]
    fn a_position_reads_as_a_clock() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(65_999), "1:05");
        assert_eq!(clock(3_725_000), "1:02:05");
    }
}
