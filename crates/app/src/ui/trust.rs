//! Whether the open folder may run its own code. Asked when a folder is first opened; after a
//! "no", asked again by each action that would run it.
use std::path::PathBuf;

use gpui::{Context, Window};

use super::{Pending, ReviewView};
use crate::language::tr;

/// What was about to run when trust was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Then {
    Verify,
    Tests,
    Command { folder: PathBuf, line: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ask {
    pub(super) root: PathBuf,
    /// `None`: the question of a folder opened for the first time.
    pub(super) then: Option<Then>,
}

impl ReviewView {
    /// Whether `then` may run now. When it may not, asks, and confirming runs it.
    pub(super) fn trusted_for(&mut self, then: Then, cx: &mut Context<Self>) -> bool {
        // A command is of the workspace on screen; the rest is always of the project.
        let visited = self.ext.visited.as_ref();
        let visited = visited.filter(|_| matches!(then, Then::Command { .. }));
        if visited.map_or(self.folder_trusted, |v| v.trusted) {
            return true;
        }
        let root = visited.map(|v| &v.folder).or(self.root.as_ref()).cloned();
        if self.discard.is_none()
            && let Some(root) = root
        {
            self.ask(
                Pending::Trust(Ask {
                    root,
                    then: Some(then),
                }),
                cx,
            );
        }
        false
    }

    pub(super) fn remember_trust(&mut self, ask: &Ask, trusted: bool, cx: &mut Context<Self>) {
        let visited = self.ext.visited.as_mut();
        match visited.filter(|v| v.folder == ask.root) {
            Some(visited) => visited.trusted = trusted,
            None => self.folder_trusted = trusted && self.root.as_ref() == Some(&ask.root),
        }
        let (store, root) = (
            self.services.external.remember_trust.clone(),
            ask.root.clone(),
        );
        // A failed write leaves the folder to be asked again.
        let stored = cx
            .background_executor()
            .spawn(async move { store(&root, trusted) });
        cx.spawn(async move |this, cx| {
            // The project's own toolchain counts from now on.
            if stored.await.is_ok() && trusted {
                this.update(cx, |v, cx| v.lsp_open(cx)).ok();
            }
        })
        .detach();
    }

    /// The confirming button of the modal. Running a command needs the window.
    pub(super) fn confirm_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Pending::Trust(_)) = self.discard else {
            return self.confirm_discard(cx);
        };
        let Some(Pending::Trust(ask)) = self.discard.take() else {
            return;
        };
        if self.root.as_ref() == Some(&ask.root) || self.scoped_root() == Some(&ask.root) {
            self.remember_trust(&ask, true, cx);
            match ask.then {
                Some(Then::Verify) => self.start_verify(cx),
                Some(Then::Tests) => self.run_all_tests(cx),
                Some(Then::Command { folder, line }) => self.run_line(&folder, line, window, cx),
                None => {}
            }
        }
        cx.notify();
    }
}

pub(super) fn title() -> &'static str {
    tr("¿Confiás en esta carpeta?", "Trust this folder?")
}

pub(super) fn body(ask: &Ask) -> String {
    let folder = ask.root.display();
    crate::language::localize!(
        "Verificar, ejecutar, chequear y testear corren código de {folder} con tus permisos. \
         Confiá solo en carpetas cuyo origen conocés.",
        "Verify, run, check and test run code from {folder} with your permissions. Only trust \
         folders whose origin you know."
    )
}
