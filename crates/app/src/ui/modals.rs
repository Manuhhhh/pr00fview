//! The confirmation modals: what they ask, their keys and how they are answered.

use super::*;

/// What a key does to an open confirmation modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModalKey {
    Step(isize),
    Press,
    Cancel,
    Swallow,
}

fn modal_key(key: &str, modifiers: &Modifiers) -> ModalKey {
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    let plain = *modifiers == Modifiers::default();
    match key {
        "tab" if *modifiers == shift => ModalKey::Step(-1),
        "tab" | "right" | "down" if plain => ModalKey::Step(1),
        "left" | "up" if plain => ModalKey::Step(-1),
        "enter" if plain => ModalKey::Press,
        "escape" if plain => ModalKey::Cancel,
        _ => ModalKey::Swallow,
    }
}

/// The place of «Guardar» in the question before closing an edited file.
pub(super) const SAVE_CHOICE: usize = 2;

/// What the confirmation modal is asking about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Pending {
    /// «Descartar cambios…», from the File menu.
    Discard,
    /// Closing this file's window would drop its draft.
    CloseFile(windows::WindowRef),
    /// Opening this workspace would drop the draft.
    OpenWorkspace(PathBuf),
    /// Closing the open workspace and taking it off the recent list.
    CloseWorkspace {
        root: PathBuf,
        name: String,
        unsaved: bool,
    },
    /// Confirmation of one run in a folder that is not trusted.
    Run(execution::Trust),
    /// Trusting the open folder.
    Trust(trust::Ask),
    /// Sending an entry of the explorer to the trash. `unsaved`: the draft is under it.
    Delete {
        path: PathBuf,
        folder: bool,
        unsaved: bool,
    },
    /// Editing this change inside the comparison would drop the draft.
    Compare(navigation::Key),
    /// Saving would replace what another process wrote.
    Overwrite {
        path: PathBuf,
        /// What is on disk now.
        theirs: String,
        /// The window that was being closed when the save was asked for.
        closing: Option<windows::WindowRef>,
    },
}

impl Pending {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Discard => tr("¿Descartar los cambios?", "Discard changes?"),
            Self::CloseFile(_) => tr("Hay cambios sin guardar", "Unsaved changes"),
            Self::Run(_) => tr("¿Confiás en este proyecto?", "Trust this project?"),
            Self::Trust(_) => trust::title(),
            Self::Delete { .. } => tr("¿Enviar a la papelera?", "Move to the trash?"),
            Self::CloseWorkspace { .. } => tr(
                "¿Cerrar y quitar este proyecto?",
                "Close and remove this project?",
            ),
            Self::Overwrite { .. } => tr(
                "El archivo cambió mientras lo editabas",
                "The file changed while you were editing it",
            ),
            Self::OpenWorkspace(_) | Self::Compare(_) => {
                tr("Hay cambios sin guardar", "Unsaved changes")
            }
        }
    }

    pub(super) fn body(&self, file: &str) -> String {
        match self {
            Self::Run(trust) => trust.prompt(),
            Self::Trust(ask) => trust::body(ask),
            Self::Delete {
                path,
                folder,
                unsaved,
            } => {
                let path = path.display();
                let kind = if *folder {
                    tr("La carpeta", "The folder")
                } else {
                    tr("El archivo", "The file")
                };
                let mut body = localize!(
                    "{kind} {path} irá a la papelera del sistema.",
                    "{kind} {path} will be moved to the system trash."
                );
                if *unsaved {
                    body.push(' ');
                    body.push_str(&localize!(
                        "Se perderán los cambios sin guardar de {file}.",
                        "Unsaved changes to {file} will be lost."
                    ));
                }
                body
            }
            Self::CloseWorkspace { name, unsaved, .. } => {
                let mut body = localize!(
                    "{name} se cerrará y saldrá de la lista. La carpeta no se toca y las \
                     terminales siguen abiertas.",
                    "{name} will be closed and taken off the list. The folder is not touched and \
                     the terminals stay open."
                );
                if *unsaved {
                    body.push(' ');
                    body.push_str(&localize!(
                        "Cerrar sin guardar descarta todos los cambios. Guardar conserva el proyecto abierto y guarda {file}.",
                        "Closing without saving discards all edits. Save keeps the project open and saves {file}."
                    ));
                }
                body
            }
            Self::Overwrite { .. } => localize!(
                "Otro proceso modificó {file} mientras lo editabas. Si guardás igual, se pierden \
                 esos cambios.",
                "Another process changed {file} while you were editing it. Saving anyway loses \
                 those changes."
            ),
            Self::CloseFile(window) => windows::close_body(window),
            Self::Discard => localize!(
                "Se perderán los cambios sin guardar de {file}.",
                "Unsaved changes to {file} will be lost."
            ),
            Self::OpenWorkspace(_) | Self::Compare(_) => {
                localize!(
                    "Se descartarán los cambios sin guardar de {file} si abrís otro archivo.",
                    "Opening another file will discard unsaved changes to {file}."
                )
            }
        }
    }

    fn offers_save(&self) -> bool {
        matches!(
            self,
            Self::CloseFile(_) | Self::CloseWorkspace { unsaved: true, .. }
        )
    }

    pub(super) fn confirm_label(&self) -> &'static str {
        match self {
            Self::Discard => tr("Descartar", "Discard"),
            Self::CloseFile(_) => windows::close_label(),
            Self::Run(_) => tr("Confiar y ejecutar", "Trust and run"),
            Self::Trust(ask) if ask.then.is_none() => tr("Confiar", "Trust"),
            Self::Trust(_) => tr("Confiar y ejecutar", "Trust and run"),
            Self::Delete { .. } => tr("Enviar a la papelera", "Move to trash"),
            Self::CloseWorkspace { .. } => tr("Cerrar y quitar", "Close and remove"),
            Self::Overwrite { .. } => tr("Guardar igual", "Save anyway"),
            Self::OpenWorkspace(_) | Self::Compare(_) => {
                tr("Descartar y abrir", "Discard and open")
            }
        }
    }
}

impl ReviewView {
    /// Opens the confirmation modal and takes the keyboard back so `Escape` cancels it.
    pub(super) fn ask(&mut self, pending: Pending, cx: &mut Context<Self>) {
        // Closing a file starts on «Guardar», which loses nothing; the rest on «Cancelar».
        self.modal_choice = match pending {
            Pending::CloseFile(_) => SAVE_CHOICE,
            _ => 0,
        };
        self.discard = Some(pending);
        self.refocus = true;
        cx.notify();
    }

    /// «Cancelar» or `Escape`: the draft stays as it is.
    pub(super) fn cancel_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pending) = self.discard.take() {
            // The first answer is kept, so the folder is not asked about on every opening.
            if let Pending::Trust(ask) = &pending
                && ask.then.is_none()
            {
                self.remember_trust(ask, false, cx);
            }
            if let Some(draft) = &self.editor {
                window.focus(&draft.editor.focus_handle(cx), cx);
            }
            cx.notify();
        }
    }

    /// The confirming button of the modal.
    pub(super) fn confirm_discard(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.discard.take() else {
            return;
        };
        match pending {
            Pending::Discard => {
                if self.activity != Activity::Idle {
                    cx.notify();
                    return;
                }
                if let Some(draft) = &self.editor {
                    draft.editor.update(cx, |editor, cx| editor.discard(cx));
                }
                self.apply_review_colors(cx);
            }
            Pending::CloseFile(window) => self.drop_file(&window, cx),
            Pending::OpenWorkspace(root) => self.open_workspace(root, cx),
            Pending::CloseWorkspace { root, .. } => self.close_workspace(root, cx),
            Pending::Run(trust) => self.confirm_execution(trust, cx),
            // Needs the window: `confirm_modal` handles it.
            Pending::Trust(_) => {}
            Pending::Delete { path, .. } => self.trash_entry(path, cx),
            Pending::Compare(change) => self.git_replace_draft(change, cx),
            Pending::Overwrite {
                path,
                theirs,
                closing,
            } => self.save_draft(path, Some(theirs), closing, cx),
        }
        cx.notify();
    }

    pub(super) fn save_from_modal(&mut self, cx: &mut Context<Self>) {
        if let Some(Pending::CloseWorkspace { root, .. }) = &self.discard {
            if self.root.as_ref() == Some(root)
                && let Some(path) = self.unsaved_file(cx)
            {
                self.discard = None;
                self.save_draft(path, None, None, cx);
                cx.notify();
            }
        } else {
            self.save_and_close(cx);
        }
    }

    /// Every key while a confirmation modal is open: arrows and Tab move between its
    /// buttons, Enter presses the one selected and Escape cancels.
    pub(super) fn modal_keystroke(
        &mut self,
        stroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminals.to_worker.is_some() {
            return self.worker_question_key(modal_key(&stroke.key, &stroke.modifiers), cx);
        }
        let closing = self.discard.is_none();
        let answers = self.close_answers();
        let buttons = match &self.discard {
            None => answers.len(),
            Some(pending) if pending.offers_save() => SAVE_CHOICE + 1,
            Some(_) => 2,
        };
        match modal_key(&stroke.key, &stroke.modifiers) {
            ModalKey::Step(step) => {
                let from = match closing {
                    true => self.close_place(),
                    false => self.modal_choice,
                };
                let next = (from as isize + step).rem_euclid(buttons as isize) as usize;
                match closing {
                    true => self.terminals.closing_choice = answers[next],
                    false => self.modal_choice = next,
                }
                cx.notify();
            }
            ModalKey::Press if closing => self.answer_close(answers[self.close_place()], cx),
            ModalKey::Press if self.modal_choice == SAVE_CHOICE => self.save_from_modal(cx),
            ModalKey::Press if self.modal_choice == 1 => self.confirm_modal(window, cx),
            ModalKey::Press => self.cancel_discard(window, cx),
            ModalKey::Cancel if closing => self.answer_close(CloseAnswer::Cancel, cx),
            ModalKey::Cancel => self.cancel_discard(window, cx),
            ModalKey::Swallow => {}
        }
    }

    /// The overlay that asks before dropping the draft.
    pub(super) fn discard_modal(
        &self,
        pending: &Pending,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let asked = match pending {
            Pending::Overwrite { path, .. } => Some(path.clone()),
            _ => self.unsaved_file(cx),
        };
        let file = asked
            .or_else(|| self.editor.as_ref().map(|d| d.path.clone()))
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let save = pending.offers_save().then(|| {
            reply_button(
                "discard-save",
                tr("Guardar", "Save"),
                Reply::Accept,
                self.modal_choice == SAVE_CHOICE,
            )
            .on_click(cx.listener(|this, _, _, cx| this.save_from_modal(cx)))
        });
        modal_box(
            "discard-modal",
            pending.title(),
            pending.body(&file),
            [
                reply_button(
                    "discard-cancel",
                    match pending {
                        Pending::Trust(ask) if ask.then.is_none() => {
                            tr("No confiar", "Don't trust")
                        }
                        _ => tr("Cancelar", "Cancel"),
                    },
                    Reply::Cancel,
                    self.modal_choice == 0,
                )
                .on_click(cx.listener(|this, _, window, cx| this.cancel_discard(window, cx))),
                reply_button(
                    "discard-confirm",
                    pending.confirm_label(),
                    Reply::Accept,
                    self.modal_choice == 1,
                )
                .on_click(cx.listener(|this, _, window, cx| this.confirm_modal(window, cx))),
            ]
            .into_iter()
            .chain(save),
        )
    }
}
