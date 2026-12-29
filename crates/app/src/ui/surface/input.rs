//! The keyboard in the fields of a panel.
use super::*;

impl ReviewView {
    /// The field that has the keyboard.
    pub(super) fn surface_field(&self, window: &Window, cx: &App) -> Option<(Spot, String)> {
        let spots = [
            self.spot(Place::Side),
            self.spot(Place::Main),
            self.spot_below(),
        ];
        spots.into_iter().flatten().find_map(|spot| {
            let mut fields = self.surface_of(spot.panel)?.fields.iter();
            fields.find_map(|((place, id), field)| match field {
                Field::Text(_, editor)
                    if *place == spot.place && editor.focus_handle(cx).is_focused(window) =>
                {
                    Some((spot, id.clone()))
                }
                _ => None,
            })
        })
    }

    pub(in crate::ui) fn surface_captures(&self, window: &Window, cx: &App) -> bool {
        self.surface_field(window, cx).is_some()
    }

    /// `Some(true)`: the key was the panel's. `Some(false)`: it is text for one of its fields.
    pub(in crate::ui) fn surface_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let (key, modifiers) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let Some((spot, id)) = self.surface_field(window, cx) else {
            let closes = key == "escape"
                && modifiers == Modifiers::default()
                && self.surface_shown()
                && !self.settings_shown()
                && !self.terminals.shown
                && self.nav.focused(window, cx).is_none();
            if closes {
                self.close_surface(cx);
            }
            return closes.then_some(true);
        };
        let here = self.surface_of(spot.panel);
        let Some(shown) = here.and_then(|s| s.shown(spot.place)) else {
            return Some(false);
        };
        let inputs = shown.view.each().filter_map(|block| match block {
            Block::Input(input) => Some((input.id.clone(), several_lines(input))),
            _ => None,
        });
        let inputs: Vec<_> = inputs.collect();
        let Some(at) = inputs.iter().position(|(other, _)| *other == id) else {
            return Some(false);
        };
        let several = inputs[at].1;
        match key {
            "escape" => window.focus(&self.focus, cx),
            _ if keys::pressed(Command::Submit, &event.keystroke)
                || key == "enter" && !several && !modifiers.modified() =>
            {
                self.surface_act(spot, &id, Action::Submit, cx);
            }
            "tab" if !several && (!modifiers.modified() || modifiers == Modifiers::shift()) => {
                let step = if modifiers.shift { inputs.len() - 1 } else { 1 };
                let next = &inputs[(at + step) % inputs.len()].0;
                let field = self
                    .surface_of(spot.panel)
                    .and_then(|s| s.fields.get(&(spot.place, next.clone())));
                if let Some(Field::Text(_, editor)) = field {
                    let editor = editor.clone();
                    window.focus(&editor.focus_handle(cx), cx);
                    editor.update(cx, |e, cx| e.select_all(cx));
                }
            }
            _ => return Some(false),
        }
        cx.notify();
        Some(true)
    }

    /// Gives the keyboard to the field that just arrived, and takes it from a hidden draft.
    pub(in crate::ui) fn surface_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (gone, editor) in std::mem::take(&mut self.surfaces.replaced) {
            if gone.focus_handle(cx).is_focused(window) {
                window.focus(&editor.focus_handle(cx), cx);
            }
        }
        if let Some(editor) = self.surfaces.focus.take()
            && self.surface_shown()
        {
            window.focus(&editor.focus_handle(cx), cx);
        }
        let hidden = |d: &crate::ui::Draft| d.editor.focus_handle(cx).is_focused(window);
        if self.surface_shown() && self.editor.as_ref().is_some_and(hidden) {
            window.focus(&self.focus, cx);
        }
    }
}
