//! The values of `.env` files: covered until the footer button asks for them, unless the
//! extension's card in Settings says otherwise.
use std::path::Path;

use super::settings::{self, zpx};
use super::style::*;
use super::terminals::footer_button;
use super::theme::ink;
use super::{Context, ReviewView, tr};
use gpui::{Div, SharedString, Stateful, div, prelude::*, rgb};
use pr00fview_core::{domain::dotenv::is_dotenv, ports::git::Entry};

/// Whether either name of a change is a `.env` file: a renamed one keeps its old values.
pub(super) fn touches_env(entry: &Entry) -> bool {
    is_dotenv(&entry.path) || entry.old_path.as_deref().is_some_and(is_dotenv)
}

impl ReviewView {
    pub(super) fn env_covered(&self, path: &Path) -> bool {
        settings::env_hidden() && !self.env_shown && is_dotenv(path)
    }

    pub(super) fn env_section_covered(&self, entry: &Entry) -> bool {
        settings::env_hidden() && !self.env_shown && touches_env(entry)
    }

    /// Whether the code pane shows a `.env` file, alone or in a comparison.
    fn env_on_screen(&self) -> bool {
        if self.settings_shown() {
            return false;
        }
        match self.compared() {
            Some(mut entries) => entries.any(touches_env),
            None => self.editor.as_ref().is_some_and(|d| is_dotenv(&d.path)),
        }
    }

    pub(super) fn toggle_env(&mut self, cx: &mut Context<Self>) {
        self.env_shown = !self.env_shown;
        cx.notify();
    }

    /// The footer button that shows and covers the values.
    pub(super) fn env_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !settings::env_hidden() || !self.env_on_screen() {
            return None;
        }
        let (label, color) = match self.env_shown {
            true => (tr("Ocultar valores", "Hide values"), ink::amber()),
            false => (tr("Mostrar valores", "Show values"), ink::muted()),
        };
        Some(
            footer_button("footer-env", Icon::Eye, label, color)
                .on_click(cx.listener(|v, _, _, cx| v.toggle_env(cx))),
        )
    }

    pub(super) fn choose_env_hidden(&mut self, on: bool, cx: &mut Context<Self>) {
        settings::set_env_hidden(on);
        self.env_shown = false;
        self.persist(settings::HIDE_ENV, settings::switch_code(on).into(), cx);
        cx.refresh_windows();
    }

    /// What the card of the extension lets one choose.
    pub(super) fn env_setting(&self, cx: &mut Context<Self>) -> Div {
        let on = settings::env_hidden();
        row()
            .gap(zpx(8.))
            .child(
                switch(SharedString::from("env-hide-values"), on)
                    .on_click(cx.listener(move |v, _, _, cx| v.choose_env_hidden(!on, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(tr(
                        "Ocultar los valores al abrir un .env o .env.*",
                        "Hide the values when a .env or .env.* file opens",
                    )),
            )
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::super::editor_regressions::{FileStep, with_open_file};
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn values_are_covered_on_opening_and_shown_by_the_button_until_another_file_opens() {
        let open = |name: &'static str| -> FileStep {
            Box::new(move |v, _, cx| {
                v.open_document(None, PathBuf::from("demo").join(name), None, cx);
                true
            })
        };
        let shown = |name: &'static str, then: fn(&mut ReviewView, &mut Context<ReviewView>)| {
            let step: FileStep = Box::new(move |v, _, cx| {
                let on_screen = v.editor.as_ref().is_some_and(|d| d.path.ends_with(name));
                if on_screen {
                    then(v, cx);
                }
                on_screen
            });
            step
        };
        with_open_file(
            PathBuf::from("demo"),
            "K=v\n",
            false,
            vec![
                shown("Proof.lean", |v, cx| assert!(v.env_button(cx).is_none())),
                open(".env"),
                shown(".env", |v, cx| {
                    let path = v.editor.as_ref().unwrap().path.clone();
                    assert!(v.env_covered(&path) && v.env_button(cx).is_some());
                    v.toggle_env(cx);
                    assert!(!v.env_covered(&path) && v.env_button(cx).is_some());
                }),
                open(".env.example"),
                shown(".env.example", |v, cx| {
                    let path = v.editor.as_ref().unwrap().path.clone();
                    assert!(v.env_covered(&path));
                    // Switched off in the settings, nothing is covered nor offered.
                    settings::set_env_hidden(false);
                    assert!(!v.env_covered(&path) && v.env_button(cx).is_none());
                    settings::set_env_hidden(true);
                }),
            ],
        );
    }
}
