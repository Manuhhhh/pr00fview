//! The code with its checks beside it, and the arrow that shows and hides them.
use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, Div, div, ease_in_out, prelude::*, px,
    relative, rgb,
};

use super::{
    ReviewView, View, navigation::Divider, settings::zpx, terminal_diff::SLIDE, theme::ink, tr,
};

#[derive(Default)]
pub(super) struct ChecksSlide {
    pub(super) sliding: bool,
    /// Slides so far: a slide ends only itself, and each one animates from its start.
    slides: usize,
}

impl ReviewView {
    /// Something checks this file, or this project while no file is open.
    fn checks_offered(&self) -> bool {
        self.panel_offered() || (self.editor.is_none() && self.checks_enabled())
    }

    /// Whether something goes beside the code: its checks, or the drawing of an SVG.
    fn beside_offered(&self) -> bool {
        self.svg_shown() || self.checks_offered()
    }

    /// The view on show. Without something beside the code it is only the code.
    pub(super) fn shown_view(&self) -> View {
        if self.beside_offered() {
            self.view
        } else {
            View::Rust
        }
    }

    /// The arrow: the code alone, or with its checks.
    pub(super) fn toggle_checks(&mut self, cx: &mut Context<Self>) {
        self.confirm_clear = false;
        self.view = match self.view {
            View::Rust => View::Both,
            View::Both | View::Lean => View::Rust,
        };
        let slide = &mut self.layout.checks;
        slide.sliding = !super::settings::reduced_motion();
        slide.slides += 1;
        let number = slide.slides;
        let arrived = cx.background_executor().timer(SLIDE);
        cx.spawn(async move |this, cx| {
            arrived.await;
            this.update(cx, |v, cx| {
                if v.layout.checks.slides == number {
                    v.layout.checks.sliding = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The open file, or the invitation to choose one, and its checks at the side or below.
    pub(super) fn code_and_checks(&self, stacked: bool, width: f32, cx: &mut Context<Self>) -> Div {
        let view = self.shown_view();
        let alone = view == View::Lean;
        let open = view == View::Both;
        // Still there while they slide out.
        let beside =
            !stacked && !alone && self.beside_offered() && (open || self.layout.checks.sliding);
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(stacked, |el| el.flex_col())
            .when(!alone, |el| {
                el.child(match &self.editor {
                    Some(_) => self.source(cx),
                    None => self.empty_state(),
                })
            })
            // Before the handle, which covers the divider's line where they meet.
            .when(beside, |el| el.child(self.divider(Divider::Lean, cx)))
            .when(!alone && self.beside_offered(), |el| {
                let toggle = |v: &mut Self, cx: &mut Context<Self>| v.toggle_checks(cx);
                el.child(self.side_handle("toggle-checks", open, beside, stacked, toggle, cx))
            })
            .when(beside, |el| el.child(self.sliding_checks(width, cx)))
            .when(alone || (open && stacked), |el| {
                el.child(self.checks(stacked, width, cx))
            })
    }

    fn sliding_checks(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        // The panel keeps its width throughout, so its text does not wrap anew each frame.
        let room = div()
            .flex()
            .flex_none()
            .overflow_hidden()
            .child(self.checks(false, width, cx).flex_none().w(px(width)));
        let slide = &self.layout.checks;
        if !slide.sliding {
            return room.into_any_element();
        }
        let open = self.view == View::Both;
        room.with_animation(
            ("checks-slide", slide.slides),
            Animation::new(SLIDE).with_easing(ease_in_out),
            move |room, done| room.w(px(width * if open { done } else { 1. - done })),
        )
        .into_any_element()
    }

    fn checks(&self, stacked: bool, width: f32, cx: &mut Context<Self>) -> Div {
        if self.svg_shown() {
            return self.svg_panel(stacked, width, cx);
        }
        if self.editor.is_some() || self.has_theorems() || self.current_category().is_some() {
            return self.lean(stacked, width, cx);
        }
        div()
            .flex()
            .items_center()
            .justify_center()
            .min_h_0()
            .min_w_0()
            .p(zpx(20.))
            .when(self.view == View::Both && stacked, |el| {
                el.h(relative(0.50)).border_t_1()
            })
            .when(self.view == View::Lean, |el| el.flex_1())
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::card()))
            .text_color(rgb(ink::muted()))
            .child(tr(
                "No hay pruebas en este proyecto.",
                "No checks in this project.",
            ))
    }
}
