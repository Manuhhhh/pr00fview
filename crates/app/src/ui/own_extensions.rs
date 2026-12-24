//! The user's own extensions: installing them from a folder or from a repository on GitHub, and
//! the prompt that asks an agent to create one.
use std::{io, path::PathBuf};

use gpui::{
    ClipboardItem, Context, Div, Focusable, MouseDownEvent, PathPromptOptions, Window, div,
    prelude::*, rgb,
};
use pr00fview_core::domain::remote::extension_link;

use super::{ReviewView, navigation::Field, settings::zpx, style::*, theme::ink};
use crate::language::{localize, tr};

/// The skill as published, so any agent can read it without this repository.
const SKILL: &str =
    "https://raw.githubusercontent.com/Manuhhhh/pr00fview/main/skills/pr00fview-extension/SKILL.md";

pub(super) fn prompt() -> String {
    localize!(
        "Quiero crear una extensión para Pr00fview. Leé la skill en {SKILL} y seguila. \
         Antes de escribir código, haceme sus preguntas de a una y esperá cada respuesta.",
        "I want to create a Pr00fview extension. Read the skill at {SKILL} and follow it. \
         Before writing code, ask me its questions one at a time and wait for each answer."
    )
}

impl ReviewView {
    /// The «+» beside the categories, and the ways of getting an extension of one's own.
    pub(super) fn add_menu(&self, cx: &mut Context<Self>) -> Div {
        let open = self.ext.adding;
        let button = plus_button("own-extension", tr("Agregar extensión", "Add extension"))
            .size(zpx(26.))
            .border_1()
            .border_color(rgb(ink::line()))
            .track_scroll(&self.ext.plus)
            .when(open, |el| el.bg(rgb(ink::selected())))
            .on_click(cx.listener(|v, _, _, cx| {
                v.ext.adding = !v.ext.adding;
                v.ext.linking = false;
                cx.notify();
            }));
        let menu = open.then(|| {
            let entry = |id, label| menu_entry(id, label, true);
            let panel = menu_panel("own-extension-menu").on_mouse_down_out(cx.listener(
                |v, e: &MouseDownEvent, _, cx| {
                    // The «+» opens and closes by itself.
                    if !v.ext.plus.bounds().contains(&e.position) {
                        v.ext.adding = false;
                        v.ext.linking = false;
                        cx.notify();
                    }
                },
            ));
            if self.ext.linking {
                return dropdown(panel.child(self.link_form(cx)));
            }
            dropdown(
                panel
                    .child(
                        entry(
                            "add-extension",
                            tr("Instalar desde una carpeta…", "Install from a folder…"),
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.ext.adding = false;
                            v.pick_extension(cx);
                        })),
                    )
                    .child(
                        entry(
                            "link-extension",
                            tr("Instalar desde GitHub…", "Install from GitHub…"),
                        )
                        .on_click(cx.listener(|v, _, window, cx| v.ask_extension_link(window, cx))),
                    )
                    .child(
                        entry(
                            "create-extension",
                            tr("Crear con un agente", "Create with an agent"),
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.ext.adding = false;
                            v.copy_extension_prompt(cx);
                        })),
                    ),
            )
        });
        div().relative().flex_none().child(button).children(menu)
    }

    /// Where the link of a repository is written.
    fn link_form(&self, cx: &mut Context<Self>) -> Div {
        let buttons = row()
            .gap(zpx(8.))
            .child(
                small_button("link-install", tr("Instalar", "Install").into(), true)
                    .on_click(cx.listener(|v, _, window, cx| v.add_extension_link(window, cx))),
            )
            .child(
                small_button("link-cancel", tr("Cancelar", "Cancel").into(), true)
                    .on_click(cx.listener(|v, _, window, cx| v.close_add_menu(window, cx))),
            );
        div()
            .flex()
            .flex_col()
            .w(zpx(300.))
            .px(zpx(10.))
            .py(zpx(6.))
            .gap(zpx(8.))
            .child(div().flex().child(self.search_box(
                Field::ExtensionLink,
                "https://github.com/owner/repository",
                cx,
            )))
            .when(self.ext.bad_link, |el| {
                el.child(div().text_color(rgb(ink::amber())).child(tr(
                    "No es un link a un repositorio de GitHub o a una carpeta suya.",
                    "Not a link to a GitHub repository or to one of its folders.",
                )))
            })
            .child(buttons)
    }

    pub(super) fn ask_extension_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ext.adding = true;
        self.ext.linking = true;
        self.ext.bad_link = false;
        let input = self.nav.field(Field::ExtensionLink).clone();
        input.update(cx, |input, cx| input.clear_query(cx));
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn close_add_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ext.adding = false;
        self.ext.linking = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Installs what the written link names; what is not a link stays there to be corrected.
    pub(super) fn add_extension_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.nav.field(Field::ExtensionLink).read(cx).text();
        let Some(link) = extension_link(written) else {
            self.ext.bad_link = true;
            return cx.notify();
        };
        // One at a time: the same link twice would refuse what the first is installing.
        if self.ext.downloading {
            self.notice = Some(
                tr(
                    "Ya se está descargando un repositorio. Probá de nuevo cuando termine.",
                    "A repository is already being downloaded. Try again when it ends.",
                )
                .into(),
            );
            return cx.notify();
        }
        self.close_add_menu(window, cx);
        self.ext.downloading = true;
        let repository = &link.repository;
        self.notice = Some(localize!(
            "Descargando {repository}…",
            "Downloading {repository}…"
        ));
        let add = self.services.external.add_link.clone();
        self.install_extensions(true, move || add(&link), cx);
    }

    fn pick_extension(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("Instalar extensión", "Install extension").into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match picked.await {
                Ok(picked) => picked.map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            this.update(cx, |v, cx| v.picked_extension(picked, cx)).ok();
        })
        .detach();
    }

    /// What the folder picker answered; closing it without choosing does nothing.
    pub(super) fn picked_extension(
        &mut self,
        picked: Result<Option<Vec<PathBuf>>, String>,
        cx: &mut Context<Self>,
    ) {
        match picked {
            Ok(paths) => {
                if let Some(folder) = paths.into_iter().flatten().next() {
                    self.add_extension(folder, cx);
                }
            }
            Err(e) => {
                self.notice = Some(localize!(
                    "No se pudo abrir el explorador: {e}",
                    "Could not open the file picker: {e}"
                ));
                cx.notify();
            }
        }
    }

    /// Copies the folder where extensions live. Nothing of it runs, and a program still
    /// needs its permission.
    pub(super) fn add_extension(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let add = self.services.external.add.clone();
        self.install_extensions(
            false,
            move || add(&folder).map(|installed| vec![installed]),
            cx,
        );
    }

    /// Runs `install` off the GPUI thread and says where each extension went.
    fn install_extensions(
        &mut self,
        downloads: bool,
        install: impl FnOnce() -> io::Result<Vec<PathBuf>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let job = cx.background_executor().spawn(async move { install() });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                // One of a folder may end while a repository is still on its way.
                v.ext.downloading &= !downloads;
                if done.is_ok() {
                    v.reload_extensions(cx);
                }
                v.notice = Some(match done {
                    Ok(installed) => {
                        let places: Vec<_> =
                            installed.iter().map(|p| p.display().to_string()).collect();
                        let installed = places.join(", ");
                        localize!(
                            "Instalada en {installed}. Ya está en la lista de extensiones.",
                            "Installed in {installed}. It is in the list of extensions now."
                        )
                    }
                    Err(e) => localize!("No se pudo instalar: {e}", "Could not install: {e}"),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn copy_extension_prompt(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(prompt()));
        self.flash(
            tr(
                "Prompt copiado: pegalo en tu agente.",
                "Prompt copied: paste it into your agent.",
            )
            .into(),
            cx,
        );
    }
}
