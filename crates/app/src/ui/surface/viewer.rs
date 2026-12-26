//! One file viewer at a time. Its process and the last image leave together.
use super::*;
use crate::ui::backdrop::render_image;
use gpui::{MouseMoveEvent, ObjectFit, Pixels, Point, RenderImage, ScrollEvent, StyledImage, img};
use pr00fview_core::{
    domain::{files::claims, panel::Mode},
    ports::picture::Picture,
};
use std::path::PathBuf;

#[derive(Clone)]
pub struct ViewerInfo {
    pub id: String,
    pub name: String,
    pub suffixes: Vec<String>,
}

pub(super) struct Viewer {
    pub id: String,
    pub path: PathBuf,
    pub(super) image: Option<Arc<RenderImage>>,
    drag: Option<Point<Pixels>>,
}

impl Viewer {
    pub fn frame(&mut self, width: u32, height: u32, bgra: Vec<u8>, cx: &mut App) {
        self.release(cx);
        self.image = render_image(Picture {
            width,
            height,
            bgra,
        });
    }

    pub fn release(&mut self, cx: &mut App) {
        if let Some(old) = self.image.take() {
            cx.drop_image(old, None);
        }
    }
}

impl ReviewView {
    pub(in crate::ui) fn open_viewer(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        if self.root.is_none() || !pr00fview_core::domain::explorer::is_inside(path) {
            return false;
        }
        let found = self.services.external.viewers.iter().find(|info| {
            self.extension_mode(&info.id) != Mode::Off
                && info.suffixes.iter().any(|suffix| claims(suffix, path))
        });
        let Some(id) = found.map(|v| v.id.clone()) else {
            return false;
        };
        self.nav.settings = false;
        self.find.open = false;
        self.nav.reveal(path, cx);
        self.surface_behind(cx);
        self.start_program(&id, false, Some(path.to_owned()), cx);
        self.surfaces.viewer = Some(Viewer {
            id,
            path: path.to_owned(),
            image: None,
            drag: None,
        });
        true
    }

    pub(super) fn close_viewer(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = &self.surfaces.viewer {
            self.stop_surface(&viewer.id.clone(), cx);
        }
    }

    pub(in crate::ui) fn viewer_waiting(&self, id: &str) -> bool {
        self.surfaces.viewer.as_ref().is_some_and(|v| v.id == id)
            && matches!(
                self.surfaces.open.get(id).map(|s| &s.state),
                Some(State::Denied)
            )
    }

    pub(super) fn gesture(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(viewer) = &self.surfaces.viewer else {
            return;
        };
        let Some(State::Running(session)) = self.surfaces.open.get(&viewer.id).map(|s| &s.state)
        else {
            return;
        };
        if let Err(why) = session.send(Event {
            place: Place::Main,
            revision: 0,
            id: "viewer".into(),
            action,
            fields: Default::default(),
        }) {
            self.notice = Some(why);
            cx.notify();
        }
    }

    pub(super) fn viewer_view(&self, body: Div, viewer: &Viewer, cx: &mut Context<Self>) -> Div {
        let bar = row()
            .flex_none()
            .h(zpx(36.))
            .px(zpx(12.))
            .gap(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(viewer.path.display().to_string()),
            )
            .when(viewer.image.is_some(), |bar| {
                bar.child(
                    tool_button(
                        "viewer-reset",
                        Icon::Refresh,
                        tr("Restablecer vista", "Reset view"),
                        ink::white(),
                        true,
                    )
                    .on_click(cx.listener(|v, _, _, cx| v.gesture(Action::Reset, cx))),
                )
            })
            .child(
                tool_button(
                    "viewer-close",
                    Icon::Close,
                    tr("Cerrar · Esc", "Close · Esc"),
                    ink::white(),
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.close_surface(cx))),
            );
        let area = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_center()
            .justify_center()
            .overflow_hidden();
        let content = match self.surfaces.open.get(&viewer.id).map(|s| &s.state) {
            Some(State::Denied) => {
                area.p(zpx(16.))
                    .child(self.permission_line(&viewer.id, false, Runs::Viewer, cx))
            }
            Some(State::Stopped(why)) => area
                .p(zpx(16.))
                .text_color(rgb(ink::red()))
                .child(why.clone()),
            Some(State::Running(_)) if let Some(image) = &viewer.image => area
                .child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, e: &MouseDownEvent, _, _| {
                        if let Some(viewer) = &mut v.surfaces.viewer {
                            viewer.drag = Some(e.position);
                        }
                    }),
                )
                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                    let Some(viewer) = &mut v.surfaces.viewer else {
                        return;
                    };
                    if e.pressed_button != Some(MouseButton::Left) {
                        viewer.drag = None;
                        return;
                    }
                    if let Some(last) = viewer.drag.replace(e.position) {
                        let dx = f32::from(e.position.x - last.x).round() as i32;
                        let dy = f32::from(e.position.y - last.y).round() as i32;
                        if dx != 0 || dy != 0 {
                            v.gesture(Action::Drag { dx, dy }, cx);
                        }
                    }
                }))
                .on_scroll(cx.listener(|v, e: &ScrollEvent, window, cx| {
                    let dy = f32::from(e.delta.pixel_delta(window.line_height()).y).round() as i32;
                    if dy != 0 {
                        v.gesture(Action::Scroll(dy), cx);
                    }
                    cx.stop_propagation();
                })),
            _ => area.child(tr("Abriendo…", "Opening…")),
        };
        body.child(bar).child(content)
    }
}
