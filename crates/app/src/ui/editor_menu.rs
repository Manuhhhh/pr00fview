//! The right-click menu of a file being edited, and renaming a symbol from it.
use std::{ops::Range, path::PathBuf};

use crate::ui::keys;
use gpui::{App, Entity, Focusable, MouseButton, Pixels, Point, Window, div, prelude::*, rgb};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::{domain::completion, ports::lsp::Renamed};

use super::editor::Editor;
use super::settings::zpx;
use super::style::*;
use super::theme::ink;
use super::{Context, ReviewView, localize, tr};

pub(super) struct Menu {
    at: Point<Pixels>,
    offset: usize,
    selection: bool,
    /// Whether what was pressed leads to a definition; known a moment after opening.
    definition: bool,
}

pub(super) struct Renaming {
    at: Point<Pixels>,
    offset: usize,
    field: Entity<Editor>,
}

#[derive(Default)]
pub(super) struct EditorMenu {
    menu: Option<Menu>,
    renaming: Option<Renaming>,
    /// Answers to an older menu or rename are dropped.
    epoch: u64,
}

#[derive(Clone, Copy)]
pub(super) enum Entry {
    Definition,
    Rename,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl ReviewView {
    pub(super) fn open_editor_menu(
        &mut self,
        offset: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_ref().map(|d| d.editor.clone()) else {
            return;
        };
        self.close_file_menu();
        self.close_explorer_menu();
        self.editing.renaming = None;
        self.editing.epoch += 1;
        let epoch = self.editing.epoch;
        self.editing.menu = Some(Menu {
            at,
            offset,
            selection: !editor.read(cx).selection().is_empty(),
            definition: false,
        });
        let word = completion::word_at(editor.read(cx).text(), offset);
        if !word.is_empty() {
            let leads = self.leads_somewhere(word, cx);
            cx.spawn(async move |this, cx| {
                if leads.await {
                    this.update(cx, |v, cx| {
                        if v.editing.epoch == epoch
                            && let Some(menu) = &mut v.editing.menu
                        {
                            menu.definition = true;
                            cx.notify();
                        }
                    })
                    .ok();
                }
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn editor_menu_open(&self) -> bool {
        self.editing.menu.is_some()
    }

    pub(super) fn close_editor_menu(&mut self) {
        self.editing.menu = None;
    }

    pub(super) fn renaming(&self) -> bool {
        self.editing.renaming.is_some()
    }

    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing.renaming = None;
        self.editing.epoch += 1;
        if let Some(draft) = &self.editor {
            window.focus(&draft.editor.focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub(super) fn choose_editor_entry(
        &mut self,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.editing.menu.take() else {
            return;
        };
        let Some(editor) = self.editor.as_ref().map(|d| d.editor.clone()) else {
            return;
        };
        window.focus(&editor.focus_handle(cx), cx);
        match entry {
            Entry::Definition => self.lsp_definition(menu.offset, cx),
            Entry::Rename => self.ask_new_name(menu, window, cx),
            Entry::Cut => editor.update(cx, |e, cx| e.cut(cx)),
            Entry::Copy => editor.update(cx, |e, cx| e.copy(cx)),
            Entry::Paste => editor.update(cx, |e, cx| e.paste(cx)),
            Entry::SelectAll => editor.update(cx, |e, cx| e.select_all(cx)),
        }
        cx.notify();
    }

    fn ask_new_name(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.editor else {
            return;
        };
        let text = draft.editor.read(cx).text();
        let name = text[completion::word_at(text, menu.offset)].to_owned();
        let field = cx.new(|cx| {
            let mut field = Editor::search_input(cx);
            field.type_text(&name, cx);
            field.select_all(cx);
            field
        });
        window.focus(&field.focus_handle(cx), cx);
        self.editing.renaming = Some(Renaming {
            at: menu.at,
            offset: menu.offset,
            field,
        });
    }

    /// Asks the servers for the rename written in the field.
    pub(super) fn confirm_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.editing.renaming.take() else {
            return;
        };
        let name = renaming.field.read(cx).text().trim().to_owned();
        if let Some(draft) = &self.editor {
            window.focus(&draft.editor.focus_handle(cx), cx);
        }
        if !name.is_empty() {
            self.lsp_rename(renaming.offset, name, cx);
        }
        cx.notify();
    }

    /// Puts a rename in the drafts. Nothing is written to disk: the user saves each file.
    pub(super) fn apply_rename(&mut self, changes: Vec<Renamed>, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if changes.is_empty() {
            self.notice = Some(tr("Nada para renombrar", "Nothing to rename").into());
            cx.notify();
            return;
        }
        let changes: Vec<(PathBuf, Renamed)> = changes
            .into_iter()
            .map(|c| (root.join(&c.path), c))
            .collect();
        // All or nothing: a text that is not the one the server read would be damaged.
        let stale = changes.iter().find(|(path, change)| {
            self.draft_of(path)
                .is_some_and(|d| d.editor.read(cx).text() != change.before)
        });
        if let Some((_, change)) = stale {
            let file = change.path.display();
            self.notice = Some(localize!(
                "No se renombró: {file} tiene cambios sin guardar",
                "Not renamed: {file} has unsaved changes"
            ));
            cx.notify();
            return;
        }
        let count = changes.len();
        for (path, change) in changes {
            match self.draft_of(&path).map(|d| d.editor.clone()) {
                Some(editor) => editor.update(cx, |e, cx| e.rewrite(&change.after, cx)),
                None => {
                    let draft =
                        self.make_draft(path.clone(), change.before, Some(&change.after), cx);
                    self.windows.parked.push(draft);
                    self.restored_window(path);
                }
            }
        }
        self.notice = Some(localize!(
            "Renombrado en {count} archivo(s), sin guardar",
            "Renamed in {count} file(s), not saved yet"
        ));
        cx.notify();
    }

    pub(super) fn editor_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.editing.menu.as_ref()?;
        let draft = self.editor.as_ref()?;
        let text = draft.editor.read(cx).text();
        let word: Range<usize> = completion::word_at(text, menu.offset);
        let renames = !word.is_empty() && self.lsp_renames();
        let code = [
            menu.definition.then(|| {
                let label = tr("Ir a la definición", "Go to Definition");
                (
                    Entry::Definition,
                    "editor-definition",
                    label,
                    keys::label(Command::GoToDefinition),
                )
            }),
            renames.then(|| {
                let label = tr("Renombrar símbolo", "Rename Symbol");
                (Entry::Rename, "editor-rename", label, String::new())
            }),
        ];
        let clipboard = [
            (
                Entry::Cut,
                "editor-cut",
                tr("Cortar", "Cut"),
                keys::label(Command::Cut),
                menu.selection,
            ),
            (
                Entry::Copy,
                "editor-copy",
                tr("Copiar", "Copy"),
                keys::label(Command::Copy),
                menu.selection,
            ),
            (
                Entry::Paste,
                "editor-paste",
                tr("Pegar", "Paste"),
                keys::label(Command::Paste),
                true,
            ),
            (
                Entry::SelectAll,
                "editor-select-all",
                tr("Seleccionar todo", "Select all"),
                keys::label(Command::SelectAll),
                !text.is_empty(),
            ),
        ];
        let entry = |entry, id, label: &'static str, keys: String, on: bool| {
            menu_entry(id, label, on)
                .flex()
                .justify_between()
                .gap(zpx(28.))
                .child(div().text_color(rgb(ink::muted())).child(keys))
                .when(on, |el| {
                    el.on_click(cx.listener(move |v, _, w, cx| v.choose_editor_entry(entry, w, cx)))
                })
        };
        let code: Vec<_> = code
            .into_iter()
            .flatten()
            .map(|(what, id, label, keys)| entry(what, id, label, keys, true))
            .collect();
        let grouped = !code.is_empty();
        let panel = menu_panel("editor-menu")
            .min_w(zpx(240.))
            .on_mouse_down(MouseButton::Left, |_, window: &mut Window, _: &mut App| {
                window.prevent_default()
            })
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.close_editor_menu();
                cx.notify();
            }))
            .children(code)
            .when(grouped, |el| {
                el.child(div().my(zpx(4.)).h(zpx(1.)).bg(rgb(ink::line())))
            })
            .children(
                clipboard
                    .into_iter()
                    .map(|(what, id, label, keys, on)| entry(what, id, label, keys, on)),
            );
        Some(context_menu(menu.at, panel))
    }

    pub(super) fn rename_field(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let renaming = self.editing.renaming.as_ref()?;
        let panel = menu_panel("editor-renaming")
            .w(zpx(260.))
            .px(zpx(10.))
            .py(zpx(6.))
            .on_mouse_down_out(cx.listener(|v, _, window, cx| v.cancel_rename(window, cx)))
            .child(renaming.field.clone());
        Some(context_menu(renaming.at, panel))
    }
}
