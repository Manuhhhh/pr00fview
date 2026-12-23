//! A brief message that rises from the bottom center and leaves by itself.
use std::time::Duration;

use gpui::{Animation, AnimationExt as _, AnyElement, Context, div, ease_in_out, prelude::*, rgb};

use super::{ReviewView, settings, settings::zpx, style::*, theme::ink};

/// How long it rises or leaves, and how long it stays still.
const MOVE: u64 = 180;
const STAY: u64 = 1_000;
/// Where it comes to rest above the bottom edge.
const REST: f32 = 54.;

impl ReviewView {
    pub(super) fn flash(&mut self, text: String, cx: &mut Context<Self>) {
        self.nav.banners += 1;
        let shown = self.nav.banners;
        self.nav.banner = Some(text);
        let gone = cx
            .background_executor()
            .timer(Duration::from_millis(STAY + 2 * MOVE));
        cx.spawn(async move |this, cx| {
            gone.await;
            this.update(cx, |v, cx| {
                if v.nav.banners == shown {
                    v.nav.banner = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn flash_message(&self) -> Option<AnyElement> {
        let text = self.nav.banner.clone()?;
        let message = row()
            .gap(zpx(8.))
            .px(zpx(14.))
            .py(zpx(10.))
            .bg(rgb(ink::panel()))
            .border_1()
            .border_color(rgb(ink::line()))
            .rounded(zpx(6.))
            .shadow_lg()
            .text_color(rgb(ink::white()))
            .child(icon(Icon::Check, ink::green()))
            .child(text);
        let room = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(zpx(REST))
            .flex()
            .justify_center()
            .child(message);
        if settings::reduced_motion() {
            return Some(gpui::deferred(room).into_any_element());
        }
        let total = (STAY + 2 * MOVE) as f32;
        let edge = MOVE as f32 / total;
        let moving = room.with_animation(
            ("flash", self.nav.banners as usize),
            Animation::new(Duration::from_millis(total as u64)),
            move |room, done| {
                // 0 below the window, 1 at rest.
                let up = ease_in_out((done.min(1. - done) / edge).min(1.));
                room.bottom(zpx(REST * up)).opacity(up)
            },
        );
        Some(gpui::deferred(moving).into_any_element())
    }
}
