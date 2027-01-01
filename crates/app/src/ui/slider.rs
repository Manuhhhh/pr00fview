//! Sliders for the adjustable settings. A press on a track keeps moving its value anywhere
//! in the window until the button is let go.
use super::navigation::Field;
use super::settings::{self, MAX_ZOOM, MIN_ZOOM, Zoom, zpx};
use super::theme::{
    self, Face, MAX_BRIGHTNESS, MAX_LEADING, MAX_OPACITY, MAX_SIZE, MIN_LEADING, MIN_OPACITY,
    MIN_SIZE, ink,
};
use super::{Context, ReviewView, style::Hint, tr};
mod keyboard;
use gpui::{
    Bounds, Div, Focusable, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, SharedString,
    Stateful, Window, canvas, div, prelude::*, rgb,
};
use std::{cell::RefCell, collections::HashMap};

const TRACK: f32 = 120.;

thread_local! {
    /// Where each track was last painted. Read and written on the GPUI thread only.
    static TRACKS: RefCell<HashMap<Slider, Bounds<Pixels>>> = RefCell::default();
}

/// What a slider adjusts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Slider {
    Size(Face),
    Leading(Face),
    Brightness(Face),
    ColorOpacity(Face),
    ImageOpacity(Face),
    Zoom,
}

impl Slider {
    /// The least and most it takes, and how far apart its values are.
    fn range(self) -> (i32, i32, i32) {
        match self {
            Slider::Size(_) => (MIN_SIZE.into(), MAX_SIZE.into(), 1),
            Slider::Leading(_) => (MIN_LEADING.into(), MAX_LEADING.into(), 1),
            Slider::Brightness(_) => (-i32::from(MAX_BRIGHTNESS), MAX_BRIGHTNESS.into(), 1),
            Slider::ColorOpacity(_) => (0, 100, 1),
            Slider::ImageOpacity(_) => (MIN_OPACITY.into(), MAX_OPACITY.into(), 1),
            Slider::Zoom => (MIN_ZOOM.into(), MAX_ZOOM.into(), 10),
        }
    }

    /// The value `fraction` of the way along the track, however far past it that is.
    fn at(self, fraction: f32) -> i32 {
        let (min, max, step) = self.range();
        let steps = (fraction.clamp(0., 1.) * (max - min) as f32 / step as f32).round();
        (min + steps as i32 * step).min(max)
    }

    fn stepped(self, key: &str, value: i32) -> Option<i32> {
        let (min, max, step) = self.range();
        Some(match key {
            "left" | "down" => (value - step).max(min),
            "right" | "up" => (value + step).min(max),
            "home" => min,
            "end" => max,
            _ => return None,
        })
    }

    fn value(self) -> i32 {
        let look = theme::current();
        match self {
            Slider::Size(face) => look.face(face).size.into(),
            Slider::Leading(face) => look.face(face).leading.into(),
            Slider::Brightness(face) => look.backdrop(face).brightness.into(),
            Slider::ColorOpacity(face) => look.backdrop(face).color_opacity.into(),
            Slider::ImageOpacity(face) => look.backdrop(face).opacity.into(),
            Slider::Zoom => settings::zoom().into(),
        }
    }

    /// How much more the number shown is than the value: the line height shows the whole
    /// line and keeps only what is over the text.
    fn shown_over(self) -> i32 {
        match self {
            Slider::Leading(face) => {
                let face = theme::current().face(face).clone();
                i32::from(face.line()) - i32::from(face.leading)
            }
            _ => 0,
        }
    }

    /// The value for a number typed as it is shown, within range.
    fn typed(self, text: &str) -> Option<i32> {
        let unit = match self {
            Self::Size(_) | Self::Leading(_) => "px",
            _ => "%",
        };
        let text = text.trim();
        let number: i32 = text
            .strip_suffix(unit)
            .unwrap_or(text)
            .trim_end()
            .parse()
            .ok()?;
        let (min, max, step) = self.range();
        let value = number.saturating_sub(self.shown_over()).clamp(min, max);
        let steps = ((value - min) as f32 / step as f32).round();
        Some((min + steps as i32 * step).min(max))
    }

    fn text(self, value: i32) -> String {
        match self {
            Slider::Size(_) | Slider::Leading(_) => format!("{} px", value + self.shown_over()),
            Slider::Brightness(_) => format!("{value:+} %"),
            _ => format!("{value} %"),
        }
    }
}

impl ReviewView {
    fn set_slider(&mut self, slider: Slider, value: i32, cx: &mut Context<Self>) {
        // Within range, and every range fits both.
        let (unsigned, signed) = (value.max(0) as u16, value as i16);
        match slider {
            Slider::Size(face) => self.change_typeface(face, |t| t.size = unsigned, cx),
            Slider::Leading(face) => self.change_typeface(face, |t| t.leading = unsigned, cx),
            Slider::Brightness(face) => {
                self.change_appearance(|a| a.backdrop_mut(face).brightness = signed, cx)
            }
            Slider::ColorOpacity(face) => {
                self.change_appearance(|a| a.backdrop_mut(face).color_opacity = unsigned, cx)
            }
            Slider::ImageOpacity(face) => {
                self.change_appearance(|a| a.backdrop_mut(face).opacity = unsigned, cx)
            }
            Slider::Zoom => {
                let by = if value > i32::from(settings::zoom()) {
                    Zoom::In
                } else {
                    Zoom::Out
                };
                for _ in 0..(value - i32::from(settings::zoom())).abs() / 10 {
                    self.apply_zoom(by, cx);
                }
            }
        }
    }

    fn type_slider(&mut self, slider: Slider, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.look.typing = Some(slider);
        let input = self.nav.field(Field::SliderValue).clone();
        input.update(cx, |input, cx| {
            input.reload((slider.value() + slider.shown_over()).to_string(), cx);
            input.select_all(cx);
        });
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn finish_slider_key(
        &mut self,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(slider) = self.nav.look.typing {
            self.finish_typing(keep, cx);
            window.focus(&self.nav.preferences.track(slider, cx), cx);
        }
    }

    /// Closes the number being typed, taking it when `keep`.
    pub(super) fn finish_typing(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(slider) = self.nav.look.typing.take() else {
            return;
        };
        let text = self
            .nav
            .field(Field::SliderValue)
            .read(cx)
            .text()
            .to_owned();
        if keep
            && let Some(value) = slider.typed(&text)
            && value != slider.value()
        {
            self.set_slider(slider, value, cx);
        }
        cx.notify();
    }

    /// Moves the held slider to the pointer. The zoom waits for the release: applying it
    /// would move the track away from under the pointer.
    fn follow_slider(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some((slider, held)) = self.nav.look.slider else {
            return;
        };
        let Some(track) = TRACKS.with_borrow(|t| t.get(&slider).copied()) else {
            return;
        };
        let value = slider.at(f32::from(x - track.left()) / f32::from(track.size.width));
        if value != held {
            self.nav.look.slider = Some((slider, value));
            if slider != Slider::Zoom {
                self.set_slider(slider, value, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn drag_slider(
        &mut self,
        e: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.look.slider.is_none() {
            return;
        }
        // Let go where no release was seen, as outside the window.
        if e.pressed_button != Some(MouseButton::Left) {
            return self.release_slider(cx);
        }
        self.follow_slider(e.position.x, cx);
    }

    pub(crate) fn release_slider(&mut self, cx: &mut Context<Self>) {
        if let Some((slider, value)) = self.nav.look.slider.take() {
            if slider == Slider::Zoom {
                self.set_slider(slider, value, cx);
            }
            cx.notify();
        }
    }

    /// The number of `slider`: a click selects it for replacement.
    fn slider_number(&self, slider: Slider, value: i32, cx: &mut Context<Self>) -> Stateful<Div> {
        let number = div()
            .id(SharedString::from(format!("number-{slider:?}")))
            .w(zpx(56.))
            .flex_none();
        if self.nav.look.typing == Some(slider) {
            return number
                .h(zpx(26.))
                .px(zpx(3.))
                .overflow_hidden()
                .bg(rgb(ink::page()))
                .border_1()
                .border_color(rgb(ink::blue()))
                .cursor_text()
                .child(self.nav.field(Field::SliderValue).clone())
                .on_mouse_down_out(cx.listener(|v, _, _, cx| v.finish_typing(true, cx)));
        }
        number
            .cursor_text()
            .hover(|s| s.bg(rgb(ink::selected())))
            .on_click(cx.listener(move |v, _, w, cx| v.type_slider(slider, w, cx)))
            .child(slider.text(value))
    }

    /// The track of `slider` and its value.
    pub(super) fn slider(&self, slider: Slider, cx: &mut Context<Self>) -> Div {
        let (min, max, _) = slider.range();
        let value = match self.nav.look.slider {
            Some((held, value)) if held == slider => value,
            _ => slider.value(),
        };
        let done = (value - min) as f32 / (max - min) as f32;
        let id = SharedString::from(format!("slider-{slider:?}"));
        let line = || {
            div()
                .absolute()
                .top(zpx(8.))
                .left_0()
                .h(zpx(4.))
                .rounded_full()
        };
        let focus = self.nav.preferences.track(slider, cx);
        div().child(
            div()
                .id(id)
                .track_focus(&focus)
                .rounded(zpx(4.))
                .border_1()
                .border_color(gpui::transparent_black())
                .focus(|s| s.border_color(rgb(ink::blue())))
                .tooltip(|_, cx| {
                    cx.new(|_| {
                        Hint(tr(
                            "Flechas para ajustar · Intro para escribir · Esc para cancelar",
                            "Arrows to adjust · Enter to type · Esc to cancel",
                        ))
                    })
                    .into()
                })
                .on_key_down(cx.listener(move |v, e, w, cx| v.slider_key(slider, e, w, cx)))
                .flex()
                .items_center()
                .gap(zpx(8.))
                .child(
                    div()
                        .id("track")
                        .relative()
                        .w(zpx(TRACK))
                        .h(zpx(20.))
                        .cursor_pointer()
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    TRACKS.with_borrow_mut(|t| t.insert(slider, bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(line().w(zpx(TRACK)).bg(rgb(ink::line())))
                        .child(line().w(zpx(TRACK * done)).bg(rgb(ink::blue())))
                        .child(
                            div()
                                .absolute()
                                .top(zpx(3.))
                                .left(zpx((TRACK - 14.) * done))
                                .size(zpx(14.))
                                .rounded_full()
                                .bg(rgb(ink::white())),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |v, e: &MouseDownEvent, window, cx| {
                                window.focus(&focus, cx);
                                v.nav.look.slider = Some((slider, slider.value()));
                                v.follow_slider(e.position.x, cx);
                                cx.stop_propagation();
                            }),
                        ),
                )
                .child(self.slider_number(slider, value, cx)),
        )
    }
}

#[cfg(test)]
mod tests;
