//! The sounds of the agents: which file each event plays, chosen in Settings.
use super::navigation::Field;
use super::preferences_view::{segment, segments};
use super::settings::zpx;
use super::style::{Press, row, select_box, small_button};
use super::theme::ink;
use super::{Context, ReviewView, localize, tr};
use gpui::{Bounds, Div, PathPromptOptions, Pixels, ScrollHandle, Window, div, prelude::*, rgb};
use pr00fview_core::{
    domain::{
        agent::{Chime, Hearing, Role},
        clip::Clip,
    },
    ports::sound::Library,
};
use std::{
    cell::{Cell, RefCell},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

/// The file being cut in the modal.
pub(super) struct Cutting {
    source: PathBuf,
    pub(super) clip: Clip,
    pub(super) peaks: Arc<[f32]>,
    /// Where the waveform was last drawn.
    pub(super) bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) dragging: bool,
    pub(super) saving: bool,
    pub(super) error: Option<String>,
}

/// What the sound settings are showing.
#[derive(Default)]
pub(super) struct Audio {
    library: Library,
    /// The event whose select is open.
    picking: Option<usize>,
    selects: [ScrollHandle; 4],
    deleting: Option<PathBuf>,
    reading: bool,
    pub(super) cutting: Option<Cutting>,
    /// The name in the modal takes the keyboard at the next draw.
    pub(super) focus: bool,
}

/// The stored preference.
pub(super) const SOUNDS: &str = "sounds";

/// Each event with the desktop's sound for it.
#[cfg(windows)]
const EVENTS: [(Chime, &str); 2] = [
    (
        Chime::Finished,
        r"C:\Windows\Media\Windows Notify System Generic.wav",
    ),
    (
        Chime::Question,
        r"C:\Windows\Media\Windows Notify Messaging.wav",
    ),
];
#[cfg(not(windows))]
const EVENTS: [(Chime, &str); 2] = [
    (
        Chime::Finished,
        "/usr/share/sounds/freedesktop/stereo/complete.oga",
    ),
    (
        Chime::Question,
        "/usr/share/sounds/freedesktop/stereo/window-question.oga",
    ),
];

/// The file of each event of each role, in the order of [`slot`]; `None` is silent.
type Chosen = [Option<PathBuf>; 4];

/// The role and the event, as an index of [`EVENTS`], of the choice at `at`.
fn slot(at: usize) -> (Role, usize) {
    (Role::ALL[at / EVENTS.len()], at % EVENTS.len())
}

thread_local! {
    /// Read and written on the GPUI thread only.
    static CHOSEN: RefCell<Chosen> = const { RefCell::new([None, None, None, None]) };
    static HEARING: Cell<Hearing> = const { Cell::new(Hearing::Unseen) };
}

fn chosen() -> Chosen {
    CHOSEN.with_borrow(Chosen::clone)
}

pub(super) fn set_stored(stored: &str) {
    CHOSEN.set(from_stored(stored));
    HEARING.set(Hearing::from_stored(stored));
}

/// Reads stored lines into the file of each choice.
fn from_stored(stored: &str) -> Chosen {
    std::array::from_fn(|at| {
        let (role, event) = slot(at);
        let found = EVENTS[event].0.sound(role, stored);
        found.map(Path::to_path_buf)
    })
}

fn to_stored(chosen: &Chosen, hearing: Hearing) -> String {
    let when =
        (hearing != Hearing::default()).then(|| format!("{}={}", Hearing::KEY, hearing.name()));
    let sounds = chosen.iter().enumerate().filter_map(|(at, path)| {
        let (role, event) = slot(at);
        let key = EVENTS[event].0.key(role);
        match path.as_ref().and_then(|path| path.to_str()) {
            Some(path) => Some(format!("{key}={path}")),
            // Said, or a subagent would fall back to the orchestrator's.
            None => (role == Role::Subagent).then(|| format!("{key}=")),
        }
    });
    when.into_iter()
        .chain(sounds)
        .collect::<Vec<_>>()
        .join("\n")
}

impl ReviewView {
    /// Plays what was chosen for `chime` of `role`, if anything. `on_screen`: the user is
    /// looking at the terminal it comes from.
    pub(super) fn chime(
        &mut self,
        role: Role,
        chime: Chime,
        on_screen: bool,
        cx: &mut Context<Self>,
    ) {
        if !HEARING.get().hears(on_screen) {
            return;
        }
        let found = (chosen().into_iter().enumerate()).find(|(at, _)| {
            let (of, event) = slot(*at);
            of == role && EVENTS[event].0 == chime
        });
        if let Some(path) = found.and_then(|(_, path)| path) {
            self.play_sound(path, cx);
        }
    }

    pub(super) fn play_sound(&mut self, path: PathBuf, cx: &mut Context<Self>) {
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

    fn store_sound(&mut self, at: usize, path: Option<PathBuf>, cx: &mut Context<Self>) {
        let mut next = chosen();
        next[at] = path;
        let stored = to_stored(&next, HEARING.get());
        CHOSEN.set(next);
        self.persist(SOUNDS, stored, cx);
    }

    pub(super) fn hearing_choice(&self, cx: &mut Context<Self>) -> Div {
        segments(
            Hearing::ALL
                .map(|hearing| {
                    let (id, name) = match hearing {
                        Hearing::Never => ("sounds-never", tr("Desactivados", "Off")),
                        Hearing::Unseen => (
                            "sounds-unseen",
                            tr("Terminales sin foco", "Unfocused terminals"),
                        ),
                        Hearing::Always => ("sounds-always", tr("Siempre", "Always")),
                    };
                    segment(id, name, HEARING.get() == hearing).on_click(cx.listener(
                        move |v, _, _, cx| {
                            HEARING.set(hearing);
                            v.persist(SOUNDS, to_stored(&chosen(), hearing), cx);
                        },
                    ))
                })
                .into(),
        )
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
        self.store_sound(at, path.clone(), cx);
        if let Some(path) = path {
            self.play_sound(path, cx);
        }
    }

    /// Reads what there is to choose from.
    pub(super) fn load_sounds(&mut self, cx: &mut Context<Self>) {
        let sounds = self.services.sounds.clone();
        let job = cx
            .background_executor()
            .spawn(async move { sounds.library() });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                match found {
                    Ok(library) => v.nav.audio.library = library,
                    Err(e) if e.kind() == io::ErrorKind::Unsupported => {}
                    Err(e) => v.sound_failed(&e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn sound_failed(&mut self, e: &io::Error) {
        self.notice = Some(localize!(
            "No se pudo con el sonido: {e}",
            "Sound failed: {e}"
        ));
    }

    /// Asks for an audio file and opens it to be cut.
    fn pick_sound(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Elegir audio", "Choose audio").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |v, cx| v.open_clip(path, cx)).ok();
            }
        })
        .detach();
    }

    pub(super) fn open_clip(&mut self, source: PathBuf, cx: &mut Context<Self>) {
        self.nav.audio.reading = true;
        let sounds = self.services.sounds.clone();
        let file = source.clone();
        let job = cx
            .background_executor()
            .spawn(async move { sounds.waveform(&file) });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            this.update(cx, |v, cx| {
                v.nav.audio.reading = false;
                match read {
                    Ok(wave) => {
                        let stem = source.file_stem().unwrap_or_default();
                        let stem = stem.to_string_lossy().into_owned();
                        let input = v.nav.field(Field::SoundName).clone();
                        input.update(cx, |input, cx| {
                            input.clear_query(cx);
                            input.type_text(&stem, cx);
                        });
                        v.nav.audio.cutting = Some(Cutting {
                            source,
                            clip: Clip::new(wave.millis),
                            peaks: wave.peaks.into(),
                            bounds: Rc::default(),
                            dragging: false,
                            saving: false,
                            error: None,
                        });
                        v.nav.audio.focus = true;
                    }
                    Err(e) => v.sound_failed(&e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_clip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.audio.cutting = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Plays the selection, without keeping it.
    pub(super) fn preview_clip(&mut self, cx: &mut Context<Self>) {
        let Some(cutting) = &self.nav.audio.cutting else {
            return;
        };
        let (source, (start, end)) = (cutting.source.clone(), cutting.clip.selection());
        let sounds = self.services.sounds.clone();
        let job = cx.background_executor().spawn(async move {
            let piece = sounds.cut(&source, start, end, None)?;
            sounds.play(&piece)
        });
        cx.spawn(async move |this, cx| {
            if let Err(e) = job.await {
                this.update(cx, |v, cx| {
                    v.sound_failed(&e);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn save_clip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.nav.field(Field::SoundName).read(cx).text().to_owned();
        let Some(cutting) = &mut self.nav.audio.cutting else {
            return;
        };
        if std::mem::replace(&mut cutting.saving, true) {
            return;
        }
        let (source, (start, end)) = (cutting.source.clone(), cutting.clip.selection());
        let sounds = self.services.sounds.clone();
        let job = cx
            .background_executor()
            .spawn(async move { sounds.cut(&source, start, end, Some(&name)) });
        window.focus(&self.focus, cx);
        cx.spawn(async move |this, cx| {
            let saved = job.await;
            this.update(cx, |v, cx| {
                match saved {
                    Ok(_) => {
                        v.nav.audio.cutting = None;
                        v.load_sounds(cx);
                    }
                    Err(e) => {
                        if let Some(cutting) = &mut v.nav.audio.cutting {
                            cutting.saving = false;
                            cutting.error = Some(match e.kind() {
                                io::ErrorKind::AlreadyExists => tr(
                                    "Ya hay un sonido con ese nombre.",
                                    "A sound already has that name.",
                                )
                                .into(),
                                _ => e.to_string(),
                            });
                            v.nav.audio.focus = true;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn delete_sound(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.nav.audio.deleting.as_ref() != Some(&path) {
            self.nav.audio.deleting = Some(path);
            cx.notify();
            return;
        }
        self.nav.audio.deleting = None;
        // What played it goes silent.
        for (at, chosen) in chosen().into_iter().enumerate() {
            if chosen.as_ref() == Some(&path) {
                self.store_sound(at, None, cx);
            }
        }
        let sounds = self.services.sounds.clone();
        let job = cx
            .background_executor()
            .spawn(async move { sounds.remove(&path) });
        cx.spawn(async move |this, cx| {
            let removed = job.await;
            this.update(cx, |v, cx| {
                if let Err(e) = removed {
                    v.sound_failed(&e);
                }
                v.load_sounds(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// One select per role and event, then the user's own sounds.
    pub(super) fn sound_settings(&self, cx: &mut Context<Self>) -> Div {
        let chosen = chosen();
        let events: Vec<Div> = chosen
            .into_iter()
            .enumerate()
            .map(|(at, path)| {
                let (role, event) = slot(at);
                let title = match EVENTS[event].0 {
                    Chime::Finished => tr("Cuando termina", "When it finishes"),
                    Chime::Question => tr("Cuando tiene una duda", "When it asks"),
                };
                let heading = (event == 0).then(|| match role {
                    Role::Orchestrator => tr(
                        "Orquestadores y demás terminales",
                        "Orchestrators and other terminals",
                    ),
                    Role::Subagent => tr("Subagentes", "Workers"),
                });
                let choice = row()
                    .flex_wrap()
                    .gap(zpx(8.))
                    .child(div().w(zpx(180.)).child(title))
                    .child(self.sound_select(at, path.clone(), cx))
                    .child(
                        small_button(
                            ("sound-test", at),
                            tr("Probar", "Play").into(),
                            path.is_some(),
                        )
                        .when_some(path, |el, path| {
                            el.on_click(
                                cx.listener(move |v, _, _, cx| v.play_sound(path.clone(), cx)),
                            )
                        }),
                    );
                div()
                    .flex()
                    .flex_col()
                    .gap(zpx(8.))
                    .when_some(heading, |el, heading| {
                        el.child(div().text_color(rgb(ink::muted())).child(heading))
                    })
                    .child(choice)
            })
            .collect();
        let own: Vec<Div> = self
            .nav
            .audio
            .library
            .custom
            .iter()
            .enumerate()
            .map(|(at, path)| {
                let deleting = self.nav.audio.deleting.as_ref() == Some(path);
                let label = if deleting {
                    tr("Confirmar borrado", "Confirm deletion")
                } else {
                    tr("Borrar", "Delete")
                };
                let (play, remove) = (path.clone(), path.clone());
                row()
                    .gap(zpx(8.))
                    .child(div().flex_1().min_w_0().truncate().child(stem(path)))
                    .child(
                        small_button(("own-play", at), tr("Probar", "Play").into(), true).on_click(
                            cx.listener(move |v, _, _, cx| v.play_sound(play.clone(), cx)),
                        ),
                    )
                    .child(
                        small_button(("own-delete", at), label.into(), true)
                            .when(deleting, |el| el.text_color(rgb(ink::red())))
                            .on_click(
                                cx.listener(move |v, _, _, cx| v.delete_sound(remove.clone(), cx)),
                            ),
                    )
            })
            .collect();
        let reading = self.nav.audio.reading;
        let add = if reading {
            tr("Leyendo el audio…", "Reading the audio…")
        } else {
            tr("Agregar sonido propio…", "Add your own sound…")
        };
        div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .children(events)
            .children(own)
            .child(row().child(
                small_button("sound-add", add.into(), !reading).when(!reading, |el| {
                    el.on_click(cx.listener(|v, _, _, cx| v.pick_sound(cx)))
                }),
            ))
    }

    fn sound_select(
        &self,
        at: usize,
        chosen: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let library = &self.nav.audio.library;
        let mut options: Vec<(String, Option<PathBuf>)> = vec![
            (tr("Ninguno", "None").into(), None),
            (
                tr("Del sistema", "System").into(),
                Some(EVENTS[slot(at).1].1.into()),
            ),
        ];
        options
            .extend((library.built_in.iter()).map(|p| (built_in_name(&stem(p)), Some(p.clone()))));
        options.extend((library.custom.iter()).map(|p| (stem(p), Some(p.clone()))));
        let label = options.iter().find(|o| o.1 == chosen).map_or_else(
            // A file chosen before there was a list.
            || chosen.as_deref().map(stem).unwrap_or_default(),
            |o| o.0.clone(),
        );
        let choices = (self.nav.audio.picking == Some(at)).then(|| {
            options
                .into_iter()
                .map(|(name, path)| {
                    let current = path == chosen;
                    let pick: Press = Box::new(cx.listener(move |v, _, _, cx| {
                        v.nav.audio.picking = None;
                        v.choose_sound(at, path.clone(), cx);
                    }));
                    (name, current, pick)
                })
                .collect()
        });
        let view = cx.entity().downgrade();
        select_box(
            [
                "sound-finished",
                "sound-question",
                "worker-sound-finished",
                "worker-sound-question",
            ][at],
            label,
            &self.nav.audio.selects[at],
            choices,
            Box::new(cx.listener(move |v, _, _, cx| {
                v.nav.audio.picking = (v.nav.audio.picking != Some(at)).then_some(at);
                cx.notify();
            })),
            Box::new(move |_, cx| {
                view.update(cx, |v, cx| {
                    v.nav.audio.picking = None;
                    cx.notify();
                })
                .ok();
            }),
        )
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn built_in_name(stem: &str) -> String {
    match stem {
        "bell" => tr("Campana", "Bell"),
        "drop" => tr("Gota", "Drop"),
        "rise" => tr("Ascenso", "Rise"),
        "double" => tr("Doble", "Double"),
        _ => return stem.into(),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn the_sounds_of_windows_are_there_and_can_be_stored() {
        let chosen: Chosen = std::array::from_fn(|at| Some(PathBuf::from(EVENTS[slot(at).1].1)));
        assert!(chosen.iter().flatten().all(|file| file.is_file()));
        assert_eq!(from_stored(&to_stored(&chosen, Hearing::Unseen)), chosen);
    }

    #[test]
    fn chosen_sounds_are_stored_and_read_back() {
        let file = std::path::absolute("/sounds/a b=c.oga").unwrap();
        let chosen = [None, Some(file.clone()), Some(file.clone()), None];
        let stored = to_stored(&chosen, Hearing::Unseen);
        assert_eq!(
            stored,
            format!(
                "question={0}\nsubagent.finished={0}\nsubagent.question=",
                file.display()
            )
        );
        assert_eq!(from_stored(&stored), chosen);
        // Off, the sounds are remembered for when they are back.
        let off = to_stored(&chosen, Hearing::Never);
        assert_eq!(from_stored(&off), chosen);
        assert_eq!(Hearing::from_stored(&off), Hearing::Never);
        assert_eq!(
            from_stored("finished=relative.oga\nother=/x\n"),
            [None, None, None, None]
        );
    }

    #[test]
    fn a_preference_from_before_is_heard_by_both_roles() {
        let file = std::path::absolute("/sounds/done.oga").unwrap();
        let chosen = from_stored(&format!("finished={}", file.display()));
        assert_eq!(chosen, [Some(file.clone()), None, Some(file), None]);
    }
}
