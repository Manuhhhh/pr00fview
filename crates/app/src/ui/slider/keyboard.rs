use super::*;
use gpui::{EntityId, FocusHandle, KeyDownEvent, Keystroke, Modifiers};

#[derive(Default)]
struct SliderFocus {
    handles: HashMap<Slider, FocusHandle>,
    restore: Option<gpui::Subscription>,
}

thread_local! {
    /// Focus survives redraws and belongs to one review window.
    static HANDLES: RefCell<HashMap<EntityId, SliderFocus>> = RefCell::default();
}

fn is_tab(stroke: &Keystroke) -> bool {
    stroke.key == "tab"
        && (stroke.modifiers == Modifiers::default() || stroke.modifiers == Modifiers::shift())
}

impl ReviewView {
    // The single-line editor consumes Tab as an action. Observe it after
    // dispatch so Tab works from the search field, number and track alike.
    fn slider_tab(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if !is_tab(stroke) || !self.settings_shown() || self.discard.is_some() || self.menus_open()
        {
            return;
        }
        let on_track = HANDLES.with_borrow(|all| {
            all[&cx.entity_id()]
                .handles
                .values()
                .any(|h| h.is_focused(window))
        });
        if let Some(slider) = self.nav.look.typing
            && self
                .nav
                .field(Field::SliderValue)
                .focus_handle(cx)
                .is_focused(window)
        {
            self.finish_typing(true, cx);
            window.focus(&self.slider_focus(slider, cx), cx);
        } else if !on_track
            && !self.focus.is_focused(window)
            && !self
                .nav
                .field(Field::Settings)
                .focus_handle(cx)
                .is_focused(window)
        {
            return;
        }
        if stroke.modifiers.shift {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
    }

    pub(super) fn slider_focus(&self, slider: Slider, cx: &mut Context<Self>) -> FocusHandle {
        let id = cx.entity_id();
        HANDLES.with_borrow_mut(|handles| {
            handles
                .entry(id)
                .or_insert_with(|| {
                    let subscription = cx.observe_keystrokes(|v, event, window, cx| {
                        v.slider_tab(&event.keystroke, window, cx);
                    });
                    cx.on_release(move |_, _| {
                        drop(subscription);
                        HANDLES.with_borrow_mut(|all| all.remove(&id));
                    })
                    .detach();
                    SliderFocus::default()
                })
                .handles
                .entry(slider)
                .or_insert_with(|| cx.focus_handle().tab_stop(true))
                .clone()
        })
    }

    // Navigation handles Enter/Escape before the editor receives them. When it
    // disappears, return to its track unless the user already focused elsewhere.
    pub(super) fn restore_slider_focus(
        &self,
        slider: Slider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.slider_focus(slider, cx);
        let restore = cx.on_focus_lost(window, move |_, window, cx| {
            if window.focus_lost_restore_target(cx).as_ref() == Some(&focus) {
                window.focus(&focus, cx);
            }
        });
        HANDLES.with_borrow_mut(|all| {
            all.get_mut(&cx.entity_id()).unwrap().restore = Some(restore);
        });
    }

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
