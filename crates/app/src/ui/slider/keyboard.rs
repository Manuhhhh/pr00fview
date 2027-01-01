use super::*;
use gpui::{KeyDownEvent, Modifiers};

impl ReviewView {
    pub(super) fn slider_key(
        &mut self,
        slider: Slider,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        let editing = self.nav.look.typing == Some(slider);
        if editing || stroke.modifiers != Modifiers::default() || self.nav.look.slider.is_some() {
            return;
        } else if key == "enter" {
            self.type_slider(slider, window, cx);
        } else if key == "escape" {
            window.focus(&self.focus, cx);
        } else if let Some(next) = slider.stepped(key, slider.value()) {
            if next != slider.value() {
                self.set_slider(slider, next, cx);
            }
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}
