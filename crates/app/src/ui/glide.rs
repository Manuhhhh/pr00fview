//! Sizes that move from what they were to what they are, instead of jumping.
use std::{cell::RefCell, rc::Rc, time::Instant};

use gpui::{Div, canvas, div, ease_in_out, prelude::*, px};

use super::{settings::reduced_motion, terminal_diff::SLIDE};

/// Values on their way to others.
#[derive(Clone, Copy)]
pub(super) struct Glide<const N: usize> {
    from: [f32; N],
    to: [f32; N],
    started: Option<Instant>,
}

impl<const N: usize> Glide<N> {
    pub(super) fn at(values: [f32; N]) -> Self {
        Self {
            from: values,
            to: values,
            started: None,
        }
    }

    /// Goes to `to` from wherever they are, even halfway; at once with reduced motion.
    pub(super) fn go(&mut self, to: [f32; N], now: Instant) {
        *self = Self {
            from: self.now(now),
            to,
            started: (!reduced_motion()).then_some(now),
        };
    }

    pub(super) fn moving(&self, now: Instant) -> bool {
        self.started
            .is_some_and(|started| now.saturating_duration_since(started) < SLIDE)
    }

    pub(super) fn now(&self, now: Instant) -> [f32; N] {
        let Some(started) = self.started.filter(|_| self.moving(now)) else {
            return self.to;
        };
        let done = now.saturating_duration_since(started).as_secs_f32() / SLIDE.as_secs_f32();
        let done = ease_in_out(done);
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * done)
    }
}

/// Asks for another frame; put it in what is drawn while something moves.
pub(super) fn next_frame() -> impl IntoElement {
    canvas(
        |_, window, _| window.request_animation_frame(),
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// The height of something whose content changes; unknown until it is drawn.
#[derive(Clone, Default)]
pub(super) struct Height(Rc<RefCell<Option<Glide<1>>>>);

impl Height {
    /// `content` in a room that grows or shrinks to its height.
    pub(super) fn room(&self, content: Div) -> Div {
        let now = Instant::now();
        let known = *self.0.borrow();
        let height = self.0.clone();
        div()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when_some(known, |el, glide| el.h(px(glide.now(now)[0])))
            .on_children_prepainted(move |bounds, window, _| {
                let Some(content) = bounds.first() else {
                    return;
                };
                let wanted = f32::from(content.size.height);
                let mut height = height.borrow_mut();
                match &mut *height {
                    None => *height = Some(Glide::at([wanted])),
                    Some(glide) if (glide.to[0] - wanted).abs() > 0.5 => {
                        glide.go([wanted], Instant::now());
                        window.request_animation_frame();
                    }
                    Some(_) => {}
                }
            })
            .child(content.flex_none())
            .when(known.is_some_and(|glide| glide.moving(now)), |el| {
                el.child(next_frame())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::set_reduced_motion;

    #[test]
    fn it_turns_back_from_where_it_is_and_jumps_with_reduced_motion() {
        let start = Instant::now();
        let mut glide = Glide::at([0., 100.]);
        assert!(!glide.moving(start));
        glide.go([100., 0.], start);
        assert_eq!(glide.now(start), [0., 100.]);
        let half = start + SLIDE / 2;
        assert_eq!(glide.now(half), [50., 50.]);
        glide.go([0., 100.], half);
        assert_eq!(glide.now(half), [50., 50.]);
        assert_eq!(glide.now(half + SLIDE), [0., 100.]);
        assert!(!glide.moving(half + SLIDE));

        set_reduced_motion(true);
        glide.go([100., 0.], start);
        assert_eq!(glide.now(start), [100., 0.]);
        assert!(!glide.moving(start));
    }
}
