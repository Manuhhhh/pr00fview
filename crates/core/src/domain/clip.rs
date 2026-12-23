//! The piece being cut out of an audio file, and the part of the file in sight.

/// The longest piece that can be kept.
pub const MAX_MILLIS: u64 = 10_000;
/// A shorter drag is a click.
const MIN_MILLIS: u64 = 100;
/// The closest and the first view of a file.
const MIN_VIEW: u64 = 1_000;
const FIRST_VIEW: u64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    total: u64,
    start: u64,
    end: u64,
    view_start: u64,
    view_len: u64,
    /// The end of the selection that stays put while the other is dragged.
    anchor: u64,
}

impl Clip {
    pub fn new(total: u64) -> Self {
        Self {
            total,
            start: 0,
            end: total.min(MAX_MILLIS),
            view_start: 0,
            view_len: total.min(FIRST_VIEW),
            anchor: 0,
        }
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    /// Start and end of the piece.
    pub fn selection(&self) -> (u64, u64) {
        (self.start, self.end)
    }

    /// Start and length of the part in sight.
    pub fn view(&self) -> (u64, u64) {
        (self.view_start, self.view_len)
    }

    /// Starts a selection at `at`, or takes hold of the edge near it.
    pub fn press(&mut self, at: u64) {
        let near = self.view_len / 50;
        self.anchor = if at.abs_diff(self.start) <= near {
            self.end
        } else if at.abs_diff(self.end) <= near {
            self.start
        } else {
            at.min(self.total)
        };
        self.drag(at);
    }

    /// Stretches the selection to `at`, never past the longest piece.
    pub fn drag(&mut self, at: u64) {
        let at = at.min(self.total);
        (self.start, self.end) = if at >= self.anchor {
            (self.anchor, at.min(self.anchor + MAX_MILLIS))
        } else {
            (at.max(self.anchor.saturating_sub(MAX_MILLIS)), self.anchor)
        };
    }

    /// A click without a drag keeps the longest piece from there on.
    pub fn release(&mut self) {
        if self.end - self.start < MIN_MILLIS {
            self.start = self.anchor.min(self.total.saturating_sub(MIN_MILLIS));
            self.end = self.total.min(self.start + MAX_MILLIS);
        }
    }

    pub fn scroll(&mut self, by: i64) {
        let last = self.total - self.view_len;
        self.view_start = self.view_start.saturating_add_signed(by).min(last);
    }

    /// Shows `percent` of what is in sight, keeping `center` where it is.
    pub fn zoom(&mut self, percent: u64, center: u64) {
        let len = (self.view_len * percent / 100).clamp(MIN_VIEW.min(self.total), self.total);
        let before = center.saturating_sub(self.view_start).min(self.view_len);
        let offset = before * len / self.view_len.max(1);
        self.view_len = len;
        self.view_start = center.saturating_sub(offset).min(self.total - len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_is_never_longer_than_ten_seconds() {
        let mut clip = Clip::new(60_000);
        assert_eq!(clip.selection(), (0, 10_000));
        clip.press(20_000);
        clip.drag(50_000);
        assert_eq!(clip.selection(), (20_000, 30_000));
        clip.drag(1_000);
        assert_eq!(clip.selection(), (10_000, 20_000));
    }

    #[test]
    fn a_click_keeps_ten_seconds_from_there_and_an_edge_can_be_dragged() {
        let mut clip = Clip::new(60_000);
        clip.press(25_000);
        clip.release();
        assert_eq!(clip.selection(), (25_000, 35_000));
        clip.press(35_100);
        clip.drag(28_000);
        clip.release();
        assert_eq!(clip.selection(), (25_000, 28_000));
    }

    #[test]
    fn zooming_and_scrolling_stay_inside_the_file() {
        let mut clip = Clip::new(60_000);
        assert_eq!(clip.view(), (0, 30_000));
        clip.scroll(100_000);
        assert_eq!(clip.view(), (30_000, 30_000));
        clip.zoom(50, 45_000);
        assert_eq!(clip.view(), (37_500, 15_000));
        clip.zoom(1_000, 45_000);
        assert_eq!(clip.view(), (0, 60_000));
        clip.scroll(-5);
        assert_eq!(clip.view(), (0, 60_000));
        let mut short = Clip::new(400);
        short.zoom(10, 0);
        assert_eq!((short.view(), short.selection()), ((0, 400), (0, 400)));
    }
}
