use super::*;

#[derive(Default)]
pub(in crate::ui) struct Layout {
    side: Option<f32>,
    lean: Option<f32>,
    pub(in crate::ui) drag: Option<Divider>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Divider {
    Side,
    Lean,
}

pub(in crate::ui) struct Widths {
    pub side: f32,
    pub lean: f32,
    pub stacked: bool,
}

pub(super) const RAIL: f32 = 42.;
const HANDLE: f32 = 5.;

impl Layout {
    pub(in crate::ui) fn widths(&self, width: f32, rail: bool, open: bool) -> Widths {
        let available = width - if rail { RAIL } else { 0. };
        let side = if rail && open {
            self.side
                .unwrap_or(228.)
                .clamp(172., (available - 300. - HANDLE).max(172.))
        } else {
            0.
        };
        let remaining = available - side - if side > 0. { HANDLE } else { 0. };
        let lean = self
            .lean
            .unwrap_or(remaining * 0.48)
            .clamp(315., (remaining - 300. - HANDLE).max(315.));
        Widths {
            side,
            lean,
            stacked: remaining < 640.,
        }
    }
}

impl ReviewView {
    pub(in crate::ui) fn widths(&self, window: &Window) -> Widths {
        self.layout.widths(
            window.viewport_size().width.into(),
            true,
            self.nav.panel.is_some(),
        )
    }

    pub(in crate::ui) fn resize(
        &mut self,
        event: &gpui::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminals.grabbed.is_some() {
            if event.pressed_button == Some(MouseButton::Left) {
                self.terminals.drag_to(
                    event.position.y.into(),
                    window.viewport_size().height.into(),
                );
            } else {
                self.terminals.grabbed = None;
            }
            cx.notify();
            return;
        }
        let Some(drag) = self.layout.drag else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            self.layout.drag = None;
            cx.notify();
            return;
        }
        let x = f32::from(event.position.x);
        match drag {
            Divider::Side => self.layout.side = Some(x - RAIL - HANDLE / 2.),
            Divider::Lean => {
                self.layout.lean = Some(f32::from(window.viewport_size().width) - x - HANDLE / 2.)
            }
        }
        let sizes = self.widths(window);
        match drag {
            Divider::Side => self.layout.side = Some(sizes.side),
            Divider::Lean => self.layout.lean = Some(sizes.lean),
        }
        self.remeasure_theorems();
        cx.notify();
    }

    pub(in crate::ui) fn divider(
        &self,
        which: Divider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(if which == Divider::Side {
                "resize-side"
            } else {
                "resize-lean"
            })
            .w(px(HANDLE))
            .flex_none()
            .h_full()
            .flex()
            .justify_center()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .when(self.layout.drag == Some(which), |el| el.bg(rgb(MUTED)))
            .hover(|s| s.bg(rgb(MUTED)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        match which {
                            Divider::Side => v.layout.side = None,
                            Divider::Lean => v.layout.lean = None,
                        }
                    } else {
                        v.layout.drag = Some(which);
                    }
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(div().w(px(1.)).h_full().bg(rgb(LINE)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_sizes_leave_room_for_code_and_recover_after_a_narrow_window() {
        let layout = Layout {
            side: Some(300.),
            lean: Some(600.),
            drag: None,
        };
        let narrow = layout.widths(820., true, true);
        assert!(narrow.stacked);
        let wide = layout.widths(1400., true, true);
        assert!(!wide.stacked);
        assert_eq!((wide.side, wide.lean), (300., 600.));
        assert_eq!(layout.widths(1100., true, true).lean, 448.);
        assert_eq!(layout.widths(1100., true, false).side, 0.);
    }
}
