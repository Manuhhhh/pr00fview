//! The white frame over a background image: drag it to move what is shown, or a corner to
//! zoom. A press keeps working anywhere in the window until the button is let go.
use super::settings::zpx;
use super::style::small_button;
use super::theme::{self, Face, ink};
use super::{Context, ReviewView, tr};
use gpui::{
    Bounds, Div, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point,
    SharedString, Stateful, StyledImage, Window, canvas, div, img, prelude::*, relative, rgb,
};
use pr00fview_core::domain::crop::Crop;
use std::cell::Cell;

/// The room the whole image is shown in.
const MOST_WIDTH: f32 = 280.;
const MOST_HEIGHT: f32 = 160.;
const HANDLE: f32 = 10.;

thread_local! {
    /// Where the whole image of each face was last painted. GPUI thread only.
    static BOXES: [Cell<Option<Bounds<Pixels>>>; 2] = Default::default();
}

/// What is held of a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Grab {
    /// The frame, this far into it.
    Whole { face: Face, into: (f32, f32) },
    /// A corner; the opposite one stays at `anchor`.
    Corner {
        face: Face,
        anchor: (f32, f32),
        corner: (bool, bool),
    },
}

impl ReviewView {
    /// The shape of `face`'s image and of the view it is behind.
    fn shapes(&self, face: Face) -> Option<(f32, f32)> {
        let image = self.nav.look.backdrops[face as usize].image.as_ref()?;
        let size = image.size(0);
        let shape = i32::from(size.width) as f32 / i32::from(size.height).max(1) as f32;
        Some((shape, self.view_shape(face)))
    }

    /// Where `at` is on the whole image of `face`, as fractions of it.
    fn on_image(face: Face, at: Point<Pixels>) -> Option<(f32, f32)> {
        let area = BOXES.with(|boxes| boxes[face as usize].get())?;
        Some((
            f32::from(at.x - area.left()) / f32::from(area.size.width),
            f32::from(at.y - area.top()) / f32::from(area.size.height),
        ))
    }

    pub(crate) fn drag_frame(
        &mut self,
        e: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(grab) = self.nav.look.framing else {
            return;
        };
        // Let go where no release was seen, as outside the window.
        if e.pressed_button != Some(MouseButton::Left) {
            return self.release_frame(cx);
        }
        let (Grab::Whole { face, .. } | Grab::Corner { face, .. }) = grab;
        let (Some(at), Some((image, view))) = (Self::on_image(face, e.position), self.shapes(face))
        else {
            return;
        };
        let crop = theme::current().backdrop(face).crop;
        let next: Crop = match grab {
            Grab::Whole { into, .. } => crop.moved(at.0 - into.0, at.1 - into.1, image, view),
            Grab::Corner { anchor, corner, .. } => crop.resized(anchor, corner, at, image, view),
        };
        self.change_appearance(|a| a.backdrop_mut(face).crop = next, cx);
    }

    pub(crate) fn release_frame(&mut self, cx: &mut Context<Self>) {
        if self.nav.look.framing.take().is_some() {
            cx.notify();
        }
    }

    /// The whole image of `face` with the frame of what is shown, once it has been read.
    pub(super) fn framing(&self, face: Face, cx: &mut Context<Self>) -> Option<Div> {
        let image = self.nav.look.backdrops[face as usize].image.clone()?;
        let (shape, view) = self.shapes(face)?;
        let frame = theme::current().backdrop(face).crop.frame(shape, view);
        let width = MOST_WIDTH.min(MOST_HEIGHT * shape);
        let at = face as usize;
        let handles = [(false, false), (true, false), (false, true), (true, true)];
        let handles = handles.map(|(right, bottom)| {
            // The opposite corner of the frame stays put.
            let anchor = (
                if right { frame.x } else { frame.x + frame.w },
                if bottom { frame.y } else { frame.y + frame.h },
            );
            let id = SharedString::from(format!("frame-{at}-{right}-{bottom}"));
            div()
                .id(id)
                .absolute()
                .map(|el| if right { el.right_0() } else { el.left_0() })
                .map(|el| if bottom { el.bottom_0() } else { el.top_0() })
                .size(zpx(HANDLE))
                .bg(rgb(ink::white()))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, _, _, cx| {
                        v.nav.look.framing = Some(Grab::Corner {
                            face,
                            anchor,
                            corner: (right, bottom),
                        });
                        cx.stop_propagation();
                    }),
                )
        });
        let white: Stateful<Div> = div()
            .id(("frame", at))
            .absolute()
            .left(relative(frame.x))
            .top(relative(frame.y))
            .w(relative(frame.w))
            .h(relative(frame.h))
            .border_2()
            .border_color(rgb(ink::white()))
            .cursor_move()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                    if let Some(point) = Self::on_image(face, e.position) {
                        let into = (point.0 - frame.x, point.1 - frame.y);
                        v.nav.look.framing = Some(Grab::Whole { face, into });
                        cx.stop_propagation();
                    }
                }),
            )
            .children(handles);
        let whole = div()
            .relative()
            .w(zpx(width))
            .h(zpx(width / shape))
            .child(
                canvas(
                    move |bounds, _, _| BOXES.with(|boxes| boxes[at].set(Some(bounds))),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(img(image).size_full().object_fit(ObjectFit::Fill))
            .child(white);
        Some(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(zpx(4.))
                .child(whole)
                .child(
                    small_button(
                        ("image-turn", at),
                        tr("Rotar 90°", "Rotate 90°").into(),
                        true,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.change_appearance(|a| a.backdrop_mut(face).turn(), cx);
                    })),
                )
                .child(
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(tr(
                            "Arrastrá el marco para mover, las esquinas para acercar.",
                            "Drag the frame to move, its corners to zoom.",
                        )),
                ),
        )
    }
}
