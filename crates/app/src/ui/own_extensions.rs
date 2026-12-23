//! The user's own extensions: installing one from its folder, and the prompt that asks an
//! agent to create one.
use std::path::PathBuf;

use gpui::{ClipboardItem, Context, Div, PathPromptOptions, div, prelude::*};

use super::{ReviewView, settings::zpx, style::*};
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
    pub(super) fn own_extension_buttons(&self, cx: &mut Context<Self>) -> Div {
        row()
            .flex_none()
            .flex_wrap()
            .gap(zpx(6.))
            .px(zpx(12.))
            .py(zpx(6.))
            .child(
                small_button("add-extension", tr("Instalar…", "Install…").into(), true)
                    .on_click(cx.listener(|v, _, _, cx| v.pick_extension(cx))),
            )
            .child(
                small_button("create-extension", tr("Crear", "Create").into(), true)
                    .on_click(cx.listener(|v, _, _, cx| v.copy_extension_prompt(cx))),
            )
            .child(div().flex_1())
    }

    fn pick_extension(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("Instalar extensión", "Install extension").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(folder) = paths.into_iter().next()
            {
                this.update(cx, |v, cx| v.add_extension(folder, cx)).ok();
            }
        })
        .detach();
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
