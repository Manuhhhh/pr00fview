//! The mark of a working agent in the closed side bar: a charge running around the border.
use std::{f32::consts::FRAC_PI_2, time::Duration};

use gpui::{
    Animation, AnimationExt as _, Bounds, Pixels, Window, canvas, div, fill, point, prelude::*, px,
    rgba, size,
};

use crate::ui::theme::ink;

/// Dots of the tail, and the part of the border it covers.
const DOTS: usize = 36;
const TAIL: f32 = 0.45;

/// The point `turn` of the way around a square of `side` with corners of `radius`, clockwise
/// from the start of its top edge.
fn around(turn: f32, side: f32, radius: f32) -> (f32, f32) {
    let quarters = turn.rem_euclid(1.) * 4.;
    let straight = side - 2. * radius;
    let along = quarters.fract() * (straight + radius * FRAC_PI_2);
    // The top edge and its corner; the other three are the same, turned.
    let (mut x, mut y) = if along <= straight {
        (radius + along, 0.)
    } else {
        let angle = (along - straight) / radius;
        (
            side - radius + radius * angle.sin(),
            radius - radius * angle.cos(),
        )
    };
    for _ in 0..quarters as usize % 4 {
        (x, y) = (side - y, x);
    }
    (x, y)
}

fn paint(turn: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    let side = f32::from(bounds.size.width);
    // The border of the initial: 6 of its 28 pixels, at any zoom.
    let radius = side * 6. / 28.;
    let thick = side / 14.;
    let mut dot = |at: (f32, f32), width: f32, color: u32, alpha: f32| {
        let corner = bounds.origin + point(px(at.0 - width / 2.), px(at.1 - width / 2.));
        let shape = Bounds::new(corner, size(px(width), px(width)));
        let color = rgba(color << 8 | (alpha.clamp(0., 1.) * 255.) as u32);
        window.paint_quad(fill(shape, color).corner_radii(px(width / 2.)));
    };
    // From the faint end of the tail to the head, so the head stays on top.
    for i in (0..DOTS).rev() {
        let strength = 1. - i as f32 / DOTS as f32;
        let at = around(turn - TAIL * i as f32 / DOTS as f32, side, radius);
        dot(at, thick * 3., ink::blue(), 0.07 * strength);
        dot(at, thick * (0.6 + 0.6 * strength), ink::blue(), strength);
    }
    let head = around(turn, side, radius);
    dot(head, thick * 4., ink::blue(), 0.3);
    dot(head, thick * 1.3, ink::white(), 1.);
}

/// Laid over the initial of `id`, on its border.
pub(super) fn charge(id: u64) -> gpui::AnyElement {
    let room = div().absolute().inset(px(-1.));
    if crate::ui::settings::reduced_motion() {
        return room.into_any_element();
    }
    room.with_animation(
        ("rail-charge", id as usize),
        Animation::new(Duration::from_millis(1100)).repeat(),
        |el, turn| {
            el.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| paint(turn, bounds, window),
                )
                .size_full(),
            )
        },
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::around;

    #[test]
    fn a_turn_follows_the_rounded_border_and_comes_back() {
        let (side, radius) = (28., 6.);
        let close = |(x, y): (f32, f32), (ex, ey): (f32, f32)| {
            assert!(
                (x - ex).abs() < 0.01 && (y - ey).abs() < 0.01,
                "{x},{y} != {ex},{ey}"
            );
        };
        close(around(0., side, radius), (6., 0.));
        close(around(0.25, side, radius), (28., 6.));
        close(around(0.5, side, radius), (22., 28.));
        close(around(0.75, side, radius), (0., 22.));
        close(around(1., side, radius), (6., 0.));
        close(around(-0.25, side, radius), (0., 22.));
    }
}
