//! The user's own extensions: installing one from its folder, and the prompt that asks an
//! agent to create one.
use std::path::PathBuf;

use gpui::{ClipboardItem, Context, Div, MouseDownEvent, PathPromptOptions, div, prelude::*, rgb};

use super::{ReviewView, settings::zpx, style::*, theme::ink};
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
    /// The «+» beside the categories, and the two ways of getting an extension of one's own.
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
                cx.notify();
            }));
        let menu = open.then(|| {
            let entry = |id, label| menu_entry(id, label, true);
            dropdown(
                menu_panel("own-extension-menu")
                    .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, _, cx| {
                        // The «+» opens and closes by itself.
                        if !v.ext.plus.bounds().contains(&e.position) {
                            v.ext.adding = false;
                            cx.notify();
                        }
                    }))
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
        let job = cx.background_executor().spawn(async move { add(&folder) });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                v.notice = Some(match done {
                    Ok(installed) => {
                        let installed = installed.display();
                        localize!(
                            "Instalada en {installed}. Reiniciá Pr00fview para cargarla.",
                            "Installed in {installed}. Restart Pr00fview to load it."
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
        self.notice = Some(
            tr(
                "Prompt copiado: pegalo en tu agente.",
                "Prompt copied: paste it into your agent.",
            )
            .into(),
        );
        cx.notify();
    }
}
