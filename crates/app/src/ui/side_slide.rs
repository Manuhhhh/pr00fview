//! The side bar sliding in and out, and the terminal initials fading the other way.
use gpui::{Animation, AnimationExt as _, AnyElement, Context, div, ease_in_out, prelude::*, rgb};

use super::{
    ReviewView,
    navigation::{Divider, HANDLE, Panel},
    settings::{zf, zpx},
    terminal_diff::SLIDE,
    theme::ink,
};

#[derive(Default)]
pub(super) struct SideSlide {
    /// Whether the bar was open at the last look; unknown before the first one.
    seen: Option<bool>,
    pub(super) open: bool,
    pub(super) sliding: bool,
    /// Slides so far: a slide ends only itself, and each one animates from its start.
    slides: usize,
    /// What the bar showed last, so it keeps showing it while it leaves.
    pub(super) panel: Option<Panel>,
}

impl ReviewView {
    /// Starts a slide when the bar was opened or closed, however that happened.
    pub(super) fn follow_side(&mut self, cx: &mut Context<Self>) {
        let open = self.nav.open_panel().is_some();
        self.side.panel = self.nav.open_panel().or(self.side.panel);
        self.side.open = open;
        if self.side.seen.replace(open).is_none_or(|was| was == open) {
            return;
        }
        self.side.sliding = !super::settings::reduced_motion();
        self.side.slides += 1;
        let slide = self.side.slides;
        let arrived = cx.background_executor().timer(SLIDE);
        cx.spawn(async move |this, cx| {
            arrived.await;
            this.update(cx, |v, cx| {
                if v.side.slides == slide {
                    v.side.sliding = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The side bar and its divider, at the width the slide has reached.
    pub(super) fn sliding_side(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let full = width + zf(HANDLE);
        let room = div()
            .flex_none()
            .flex()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(ink::panel()))
            .child(self.sidebar(width, cx))
            .child(self.divider(Divider::Side, cx));
        if !self.side.sliding {
            return room.into_any_element();
        }
        let open = self.side.open;
        room.with_animation(
            ("side-slide", self.side.slides),
            Animation::new(SLIDE).with_easing(ease_in_out),
            move |room, done| {
                room.w(zpx(0.) + gpui::px(full * if open { done } else { 1. - done }))
            },
        )
        .into_any_element()
    }

    /// The initials of the closed bar: they fade in as it leaves and out as it returns.
    pub(super) fn fading_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let room = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.terminal_rail(cx));
        if !self.side.sliding {
            return room.into_any_element();
        }
        let open = self.side.open;
        room.with_animation(
            ("rail-fade", self.side.slides),
            Animation::new(SLIDE).with_easing(ease_in_out),
            move |room, done| room.opacity(if open { 1. - done } else { done }),
        )
        .into_any_element()
    }
}
