//! The sounds of the agents: which file each event plays, chosen in Settings.
use super::settings::zpx;
use super::style::small_button;
use super::{Context, ReviewView, localize, tr};
use gpui::{Div, PathPromptOptions, div, prelude::*};
use pr00fview_core::domain::agent::Chime;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

/// The stored preference.
pub(super) const SOUNDS: &str = "sounds";

/// Each event with its stored name and the desktop's sound for it.
const EVENTS: [(Chime, &str, &str); 2] = [
    (
        Chime::Finished,
        "finished",
        "/usr/share/sounds/freedesktop/stereo/complete.oga",
    ),
    (
        Chime::Question,
        "question",
        "/usr/share/sounds/freedesktop/stereo/window-question.oga",
    ),
];

/// The file of each event, in the order of [`EVENTS`]; `None` is silent.
type Chosen = [Option<PathBuf>; 2];

thread_local! {
    /// Read and written on the GPUI thread only.
    static CHOSEN: RefCell<Chosen> = const { RefCell::new([None, None]) };
}

fn chosen() -> Chosen {
    CHOSEN.with_borrow(Chosen::clone)
}

pub(super) fn set_stored(stored: &str) {
    CHOSEN.set(from_stored(stored));
}

/// Reads stored lines; anything that is not an absolute path leaves the event silent.
fn from_stored(stored: &str) -> Chosen {
    let mut read = Chosen::default();
    for (name, path) in stored.lines().filter_map(|line| line.split_once('=')) {
        if let Some(at) = EVENTS.iter().position(|e| e.1 == name)
            && Path::new(path).is_absolute()
        {
            read[at] = Some(path.into());
        }
    }
    read
}

fn to_stored(chosen: &Chosen) -> String {
    EVENTS
        .iter()
        .zip(chosen)
        .filter_map(|((_, name, _), path)| Some(format!("{name}={}", path.as_ref()?.to_str()?)))
        .collect::<Vec<_>>()
        .join("\n")
}

impl ReviewView {
    /// Plays what was chosen for `chime`, if anything.
    pub(super) fn chime(&mut self, chime: Chime, cx: &mut Context<Self>) {
        let at = EVENTS.iter().position(|e| e.0 == chime);
        if let Some(path) = at.and_then(|at| chosen()[at].clone()) {
            self.play_sound(path, cx);
        }
    }

    fn play_sound(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let sounds = self.services.sounds.clone();
        let file = path.clone();
        let job = cx
            .background_executor()
            .spawn(async move { sounds.play(&file) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = job.await {
                this.update(cx, |v, cx| {
                    let path = path.display();
                    v.notice = Some(localize!(
                        "No se pudo reproducir {path}: {e}",
                        "Cannot play {path}: {e}"
                    ));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Chooses, stores and plays once the file of the event at `at`.
    fn choose_sound(&mut self, at: usize, path: Option<PathBuf>, cx: &mut Context<Self>) {
        // Stored as one line of text.
        let storable = |p: &PathBuf| {
            p.to_str()
                .is_some_and(|p| !p.contains(['\n', '\r']) && p.trim() == p)
        };
        if path.as_ref().is_some_and(|p| !storable(p)) {
            self.notice = Some(
                tr(
                    "Esa ruta de sonido no se puede guardar.",
                    "That sound path cannot be stored.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let mut next = chosen();
        next[at] = path.clone();
        let stored = to_stored(&next);
        CHOSEN.set(next);
        self.persist(SOUNDS, stored, cx);
        if let Some(path) = path {
            self.play_sound(path, cx);
        }
    }

    fn pick_sound(&mut self, at: usize, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Elegir sonido", "Choose sound").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |v, cx| v.choose_sound(at, Some(path), cx))
                    .ok();
            }
        })
        .detach();
    }

    pub(super) fn sound_settings(&self, cx: &mut Context<Self>) -> Div {
        let rows = EVENTS
            .iter()
            .zip(chosen())
            .enumerate()
            .map(|(at, (event, path))| {
                let title = match event.0 {
                    Chime::Finished => tr("Cuando termina", "When it finishes"),
                    Chime::Question => tr("Cuando tiene una duda", "When it asks"),
                };
                let name = path.as_deref().and_then(Path::file_name).map_or_else(
                    || tr("Ninguno", "None").into(),
                    |n| n.to_string_lossy().into_owned(),
                );
                let set = path.is_some();
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(zpx(8.))
                    .child(title)
                    .child(div().max_w(zpx(160.)).truncate().child(name))
                    .child(
                        small_button(
                            ("sound-default", at),
                            tr("Del sistema", "System").into(),
                            true,
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.choose_sound(at, Some(EVENTS[at].2.into()), cx)
                        })),
                    )
                    .child(
                        small_button(("sound-choose", at), tr("Elegir…", "Choose…").into(), true)
                            .on_click(cx.listener(move |v, _, _, cx| v.pick_sound(at, cx))),
                    )
                    .child(
                        small_button(("sound-test", at), tr("Probar", "Play").into(), set)
                            .when_some(path, |el, path| {
                                el.on_click(
                                    cx.listener(move |v, _, _, cx| v.play_sound(path.clone(), cx)),
                                )
                            }),
                    )
                    .child(
                        small_button(("sound-remove", at), tr("Quitar", "Remove").into(), set)
                            .when(set, |el| {
                                el.on_click(
                                    cx.listener(move |v, _, _, cx| v.choose_sound(at, None, cx)),
                                )
                            }),
                    )
            });
        div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr("Sonidos de los agentes", "Agent sounds")),
            )
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chosen_sounds_are_stored_and_read_back() {
        let chosen = [None, Some(PathBuf::from("/sounds/a b=c.oga"))];
        let stored = to_stored(&chosen);
        assert_eq!(stored, "question=/sounds/a b=c.oga");
        assert_eq!(from_stored(&stored), chosen);
        assert_eq!(
            from_stored("finished=relative.oga\nother=/x\n"),
            [None, None]
        );
    }
}
