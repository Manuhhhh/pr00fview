use super::*;
use crate::ui::theme::ink;

#[derive(Default)]
pub(in crate::ui) struct Layout {
    side: Option<f32>,
    lean: Option<f32>,
    diff: Option<f32>,
    /// Scroll of the tests panel, kept here for its scrollbar.
    pub(in crate::ui) panel_scroll: gpui::ScrollHandle,
    pub(in crate::ui) drag: Option<Divider>,
    pub(in crate::ui) checks: crate::ui::checks_side::ChecksSlide,
    pub(in crate::ui) commands: crate::ui::commands::Card,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Divider {
    Side,
    Lean,
    /// Between the terminal and its diff.
    Diff,
}

pub(in crate::ui) struct Widths {
    pub side: f32,
    pub lean: f32,
    pub stacked: bool,
}

pub(super) const RAIL: f32 = 42.;
pub(in crate::ui) const HANDLE: f32 = 5.;
/// The share of the panel beside the main one, the diff or the contracts, until dragged.
const SIDE_SHARE: f32 = 0.3;

/// Width taken at the left of the content by the rail and a sidebar `side` wide.
pub(in crate::ui) fn layout_left(side: f32) -> f32 {
    zf(RAIL) + if side > 0. { side + zf(HANDLE) } else { 0. }
}

impl Layout {
    /// Width of the diff beside a terminal when both share `available` points.
    pub(in crate::ui) fn diff_width(&self, available: f32) -> f32 {
        self.diff
            .unwrap_or(available * SIDE_SHARE)
            .clamp(zf(280.), (available - zf(300. + HANDLE)).max(zf(280.)))
    }

    /// Dragged widths are real pixels: they grow and shrink with the zoom.
    pub(in crate::ui) fn rescale(&mut self, ratio: f32) {
        for width in [&mut self.side, &mut self.lean, &mut self.diff] {
            *width = width.map(|w| w * ratio);
        }
    }

    pub(in crate::ui) fn widths(&self, width: f32, rail: bool, open: bool) -> Widths {
        let available = width - if rail { zf(RAIL) } else { 0. };
        let side = if rail && open {
            self.side
                .unwrap_or(zf(228.))
                .clamp(zf(172.), (available - zf(300. + HANDLE)).max(zf(172.)))
        } else {
            0.
        };
        let remaining = available - side - if side > 0. { zf(HANDLE) } else { 0. };
        let lean = self
            .lean
            .unwrap_or(remaining * SIDE_SHARE)
            .clamp(zf(315.), (remaining - zf(300. + HANDLE)).max(zf(315.)));
        Widths {
            side,
            lean,
            stacked: remaining < zf(640.),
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
        if self.layout.commands.drag(event, window) {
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
            Divider::Side => self.layout.side = Some(x - zf(RAIL + HANDLE / 2.)),
            Divider::Lean => {
                self.layout.lean =
                    Some(f32::from(window.viewport_size().width) - x - zf(HANDLE / 2.))
            }
            Divider::Diff => {
                self.layout.diff =
                    Some(f32::from(window.viewport_size().width) - x - zf(HANDLE / 2.))
            }
        }
        let sizes = self.widths(window);
        match drag {
            Divider::Side => self.layout.side = Some(sizes.side),
            Divider::Lean => self.layout.lean = Some(sizes.lean),
            Divider::Diff => {
                let width = f32::from(window.viewport_size().width);
                let available = width - layout_left(sizes.side);
                self.layout.diff = Some(self.layout.diff_width(available));
            }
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
            .id(match which {
                Divider::Side => "resize-side",
                Divider::Lean => "resize-lean",
                Divider::Diff => "resize-diff",
            })
            .w(zpx(HANDLE))
            .flex_none()
            .h_full()
            .flex()
            .justify_center()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .when(self.layout.drag == Some(which), |el| {
                el.bg(rgb(ink::muted()))
            })
            .hover(|s| s.bg(rgb(ink::muted())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        match which {
                            Divider::Side => v.layout.side = None,
                            Divider::Lean => v.layout.lean = None,
                            Divider::Diff => v.layout.diff = None,
                        }
                    } else {
                        v.layout.drag = Some(which);
                    }
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(div().w(zpx(1.)).h_full().bg(rgb(ink::line())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_terminal_is_the_largest_pane_by_default() {
        let layout = Layout::default();
        assert_eq!(layout.diff_width(1600.).round(), 480.);
        assert_eq!(layout.diff_width(700.), 280.);
    }

    #[test]
    fn code_takes_seven_tenths_like_the_terminal_and_the_contracts_keep_their_minimum() {
        let layout = Layout::default();
        assert_eq!(layout.widths(1642., true, false).lean.round(), 480.);
        assert_eq!(layout.widths(900., true, false).lean, 315.);
    }

    #[test]
    fn split_sizes_leave_room_for_code_and_recover_after_a_narrow_window() {
        let layout = Layout {
            side: Some(300.),
            lean: Some(600.),
            drag: None,
            ..Default::default()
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
