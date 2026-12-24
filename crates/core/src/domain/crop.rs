//! Which part of a background image a view shows: a frame with the view's shape, placed on
//! the image. Positions and sizes of frames are fractions of the image.

/// A frame, kept so that it means the same whatever the shape of the view: `size` is its
/// share of the largest frame that fits, and `left` and `top` of the room left around it,
/// all in thousandths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub left: u16,
    pub top: u16,
    pub size: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// The smallest frame: ten times closer than the whole.
pub const MIN_SIZE: u16 = 100;
const WHOLE: f32 = 1000.;

/// The largest frame of a view shaped `view` on an image shaped `image`, width over height.
fn largest(image: f32, view: f32) -> (f32, f32) {
    if image > view {
        (view / image, 1.)
    } else {
        (1., image / view)
    }
}

/// `at` as a share of `room`; `kept` where there is none to move in.
fn share(at: f32, room: f32, kept: u16) -> u16 {
    if room < 0.001 {
        return kept;
    }
    ((at / room).clamp(0., 1.) * WHOLE).round() as u16
}

impl Crop {
    /// As much of the image as the view's shape takes, from its middle.
    pub const FULL: Self = Self {
        left: 500,
        top: 500,
        size: 1000,
    };

    pub fn frame(self, image: f32, view: f32) -> Frame {
        let (w, h) = largest(image, view);
        let size = f32::from(self.size.clamp(MIN_SIZE, 1000)) / WHOLE;
        let (w, h) = (w * size, h * size);
        Frame {
            x: (1. - w) * f32::from(self.left.min(1000)) / WHOLE,
            y: (1. - h) * f32::from(self.top.min(1000)) / WHOLE,
            w,
            h,
        }
    }

    /// The frame once the image is turned 90 degrees clockwise.
    pub fn turned(self) -> Self {
        Self {
            left: 1000 - self.top.min(1000),
            top: self.left,
            size: self.size,
        }
    }

    /// With the frame's corner taken to `x`, `y`, as far as it stays on the image.
    pub fn moved(self, x: f32, y: f32, image: f32, view: f32) -> Self {
        let frame = self.frame(image, view);
        Self {
            left: share(x, 1. - frame.w, self.left),
            top: share(y, 1. - frame.h, self.top),
            size: self.size,
        }
    }

    /// With one corner dragged to `to` while the opposite one, `anchor`, stays. `right`
    /// and `bottom` say which corner is dragged.
    pub fn resized(
        self,
        anchor: (f32, f32),
        (right, bottom): (bool, bool),
        to: (f32, f32),
        image: f32,
        view: f32,
    ) -> Self {
        let (w, h) = largest(image, view);
        let across = if right {
            to.0 - anchor.0
        } else {
            anchor.0 - to.0
        };
        let down = if bottom {
            to.1 - anchor.1
        } else {
            anchor.1 - to.1
        };
        let room_across = if right { 1. - anchor.0 } else { anchor.0 };
        let room_down = if bottom { 1. - anchor.1 } else { anchor.1 };
        let most = (room_across / w).min(room_down / h).min(1.);
        let least = f32::from(MIN_SIZE) / WHOLE;
        let size = (across / w).max(down / h).min(most).max(least);
        let sized = Self {
            size: (size * WHOLE).round() as u16,
            ..self
        };
        let (w, h) = (w * size, h * size);
        let x = if right { anchor.0 } else { anchor.0 - w };
        let y = if bottom { anchor.1 } else { anchor.1 - h };
        sized.moved(x, y, image, view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.002
    }

    #[test]
    fn a_frame_that_fills_the_image_cannot_move_until_it_is_smaller() {
        let full = Crop::FULL;
        assert_eq!(full.moved(0.4, 0.4, 1.5, 1.5), full);
        let near = full.resized((0., 0.), (true, true), (0.5, 0.5), 1.5, 1.5);
        assert_eq!(near.size, 500);
        let frame = near.moved(0.3, 0.9, 1.5, 1.5).frame(1.5, 1.5);
        assert!(close(frame.x, 0.3) && close(frame.y, 0.5), "{frame:?}");
    }

    #[test]
    fn a_turned_frame_stays_over_the_same_part_and_four_turns_are_none() {
        let crop = Crop {
            left: 200,
            top: 100,
            size: 400,
        };
        let once = crop.turned();
        assert_eq!((once.left, once.top, once.size), (900, 200, 400));
        assert_eq!(once.turned().turned().turned(), crop);
    }

    #[test]
    fn a_wide_image_moves_sideways_only_and_a_corner_stops_at_its_edge() {
        let frame = Crop::FULL.moved(0., 0.7, 2., 1.).frame(2., 1.);
        assert!(close(frame.x, 0.) && close(frame.y, 0.) && close(frame.w, 0.5));
        let small = Crop::FULL.resized((0.25, 0.), (true, true), (0.3, 0.1), 2., 1.);
        let back = small.resized((0.25, 0.), (true, true), (9., 9.), 2., 1.);
        assert_eq!(back.size, 1000);
        let tiny = back.resized((0.25, 0.), (true, true), (-9., -9.), 2., 1.);
        assert_eq!(tiny.size, MIN_SIZE);
    }
}
