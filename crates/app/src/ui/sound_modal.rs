//! The window over the window where an audio file is cut: its waveform, the selection
//! dragged over it, and how much of it is in sight.
use gpui::{
    Context, Div, Focusable, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    ScrollEvent, Stateful, Window, canvas, div, fill, point, prelude::*, px, rgb, rgba, size,
};
use pr00fview_core::{domain::clip::MAX_MILLIS, ports::sound::Waveform};

use super::{ReviewView, navigation::Field, settings::zpx, sounds::Cutting, style::*, theme::ink};
use crate::language::{localize, tr};

/// The millisecond under `x`.
fn millis_at(cutting: &Cutting, x: Pixels) -> u64 {
    let bounds = cutting.bounds.get();
    let (start, len) = cutting.clip.view();
    let across = f32::from(x - bounds.origin.x) / f32::from(bounds.size.width).max(1.);
    start + (across.clamp(0., 1.) * len as f32) as u64
}

fn time(millis: u64) -> String {
    let (seconds, tenths) = (millis / 1000, millis % 1000 / 100);
    format!("{}:{:02}.{tenths}", seconds / 60, seconds % 60)
}

fn waveform(cutting: &Cutting) -> impl IntoElement {
    let (peaks, clip, bounds) = (
        cutting.peaks.clone(),
        cutting.clip.clone(),
        cutting.bounds.clone(),
    );
    let (inside, outside, shade) = (ink::white(), ink::muted(), ink::selected());
    canvas(
        move |area, _, _| bounds.set(area),
        move |area, _, window, _| {
            let (view_start, view_len) = clip.view();
            let (start, end) = clip.selection();
            let width = f32::from(area.size.width);
            let height = f32::from(area.size.height);
            let x =
                |millis: u64| (millis as f32 - view_start as f32) / view_len.max(1) as f32 * width;
            let mut rect = |left: f32, top: f32, w: f32, h: f32, color: u32| {
                let origin = area.origin + point(px(left), px(top));
                window.paint_quad(fill(
                    gpui::Bounds::new(origin, size(px(w), px(h))),
                    rgb(color),
                ));
            };
            let (from, to) = (x(start).clamp(0., width), x(end).clamp(0., width));
            rect(from, 0., to - from, height, shade);
            // One bar every three pixels, as loud as its loudest moment.
            let bars = (width / 3.) as u64;
            for bar in 0..bars {
                let first = view_start + bar * view_len / bars.max(1);
                let next = view_start + (bar + 1) * view_len / bars.max(1);
                let a = (first / Waveform::STEP) as usize;
                let b = ((next / Waveform::STEP) as usize).max(a + 1);
                let loud = peaks
                    .get(a..b.min(peaks.len()))
                    .map_or(0., |s| s.iter().copied().fold(0., f32::max));
                let tall = (loud * height).max(1.);
                let chosen = first >= start && first < end;
                rect(
                    bar as f32 * 3.,
                    (height - tall) / 2.,
                    2.,
                    tall,
                    if chosen { inside } else { outside },
                );
            }
            for edge in [start, end] {
                let at = x(edge);
                if (0. ..=width).contains(&at) {
                    rect((at - 1.).max(0.), 0., 2., height, inside);
                }
            }
        },
    )
    .size_full()
}

impl ReviewView {
    fn with_cutting(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Cutting)) {
        if let Some(cutting) = &mut self.nav.audio.cutting {
            change(cutting);
            cx.notify();
        }
    }

    pub(super) fn sound_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if std::mem::take(&mut self.nav.audio.focus) {
            window.focus(&self.nav.field(Field::SoundName).focus_handle(cx), cx);
        }
        let cutting = self.nav.audio.cutting.as_ref()?;
        let (start, end) = cutting.clip.selection();
        let (view_start, view_len) = cutting.clip.view();
        let total = cutting.clip.total();
        let seconds = format!("{:.1}", (end - start) as f32 / 1000.);
        let most = MAX_MILLIS / 1000;
        let zoom = |id: &'static str, label: &'static str, enabled: bool, percent: u64| {
            small_button(id, label.into(), enabled).when(enabled, |el| {
                el.on_click(cx.listener(move |v, _, _, cx| {
                    v.with_cutting(cx, |c| {
                        let (start, end) = c.clip.selection();
                        c.clip.zoom(percent, start + (end - start) / 2);
                    })
                }))
            })
        };
        // Where the part in sight lies in the whole file.
        let part = |millis: u64| millis as f32 / total.max(1) as f32;
        let position = div()
            .h(zpx(6.))
            .relative()
            .rounded_full()
            .bg(rgb(ink::page()))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::relative(part(view_start)))
                    .w(gpui::relative(part(view_len)))
                    .rounded_full()
                    .bg(rgb(ink::muted())),
            );
        let wave = div()
            .id("waveform")
            .h(zpx(120.))
            .bg(rgb(ink::page()))
            .rounded(zpx(4.))
            .overflow_hidden()
            .cursor_crosshair()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &MouseDownEvent, _, cx| {
                    v.with_cutting(cx, |c| {
                        let at = millis_at(c, e.position.x);
                        c.clip.press(at);
                        c.dragging = true;
                    })
                }),
            )
            .on_scroll(cx.listener(|v, e: &ScrollEvent, window, cx| {
                let delta = e.delta.pixel_delta(window.line_height());
                let (x, y) = (f32::from(delta.x), f32::from(delta.y));
                let by = if x.abs() > y.abs() { x } else { y };
                cx.stop_propagation();
                v.with_cutting(cx, |c| {
                    let width = f32::from(c.bounds.get().size.width).max(1.);
                    let len = c.clip.view().1 as f32;
                    c.clip.scroll((-by / width * len) as i64);
                })
            }))
            .child(waveform(cutting));
        let release = |v: &mut Self, cx: &mut Context<Self>| {
            v.with_cutting(cx, |c| {
                if std::mem::take(&mut c.dragging) {
                    c.clip.release();
                }
            })
        };
        let panel = div()
            .flex()
            .flex_col()
            .gap(zpx(12.))
            .w(zpx(640.))
            .max_w_full()
            .p(zpx(22.))
            .rounded(zpx(8.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::panel()))
            .child(
                div()
                    .text_size(zpx(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Recortar sonido", "Cut sound")),
            )
            .child(div().text_color(rgb(ink::muted())).child(localize!(
                "Arrastrá sobre las ondas para elegir hasta {most} segundos. Rueda: moverse.",
                "Drag over the waveform to choose up to {most} seconds. Wheel: move along."
            )))
            .child(wave)
            .child(position)
            .child(
                row()
                    .flex_wrap()
                    .gap(zpx(8.))
                    .child(div().flex_1().child(format!(
                        "{} – {} · {seconds} s",
                        time(start),
                        time(end)
                    )))
                    .child(div().text_color(rgb(ink::muted())).child(format!(
                        "{} {} / {}",
                        tr("Se ven", "In sight"),
                        time(view_len),
                        time(total)
                    )))
                    .child(zoom("clip-closer", "+", view_len > 1000.min(total), 50))
                    .child(zoom("clip-farther", "−", view_len < total, 200)),
            )
            .child(self.search_box(Field::SoundName, tr("Nombre", "Name"), cx))
            .when_some(cutting.error.clone(), |el, error| {
                el.child(div().text_color(rgb(ink::amber())).child(error))
            })
            .child(
                row()
                    .gap(zpx(8.))
                    .child(
                        small_button("clip-play", tr("Escuchar", "Play").into(), true)
                            .on_click(cx.listener(|v, _, _, cx| v.preview_clip(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        small_reply_button(
                            "clip-cancel",
                            tr("Cancelar", "Cancel").into(),
                            Reply::Cancel,
                            true,
                        )
                        .on_click(cx.listener(|v, _, w, cx| v.cancel_clip(w, cx))),
                    )
                    .child(
                        small_reply_button(
                            "clip-save",
                            tr("Guardar", "Save").into(),
                            Reply::Accept,
                            !cutting.saving,
                        )
                        .on_click(cx.listener(|v, _, w, cx| v.save_clip(w, cx))),
                    ),
            );
        Some(
            div()
                .id("sound-modal")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(ink::scrim()))
                // The drag is followed even when it leaves the waveform.
                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                    let held = e.pressed_button == Some(MouseButton::Left);
                    v.with_cutting(cx, |c| {
                        // Let go where no release was seen, as outside the window.
                        if c.dragging && !held {
                            c.dragging = false;
                            c.clip.release();
                        }
                        if c.dragging {
                            let at = millis_at(c, e.position.x);
                            c.clip.drag(at);
                        }
                    })
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |v, _, _, cx| release(v, cx)),
                )
                .child(panel),
        )
    }
}
