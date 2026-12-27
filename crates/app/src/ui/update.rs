//! The header button that installs a newer release and then restarts into it.
use std::{io, path::PathBuf, sync::Arc, time::Duration};

use gpui::{Context, Div, Stateful, div, prelude::*, rgb};

use super::style::{Reply, modal_box, reply_button};
use super::{ReviewView, localize, settings::zpx, theme::ink, tr};
use pr00fview_core::ports::terminal::Command;

/// The blocking operations of an update; never called on the GPUI thread.
pub type CheckUpdate = Arc<dyn Fn() -> io::Result<Option<String>> + Send + Sync>;
pub type InstallUpdate = Arc<dyn Fn(&str) -> io::Result<PathBuf> + Send + Sync>;

#[derive(Clone)]
pub struct Updates {
    /// The version of a later release, if there is one.
    pub check: CheckUpdate,
    /// Verifies and installs it, returning the program to start.
    pub install: InstallUpdate,
}

#[derive(Default)]
pub(super) enum Update {
    #[default]
    None,
    Available(String),
    Installing,
    Ready(PathBuf),
    /// Restart was pressed: it ends what runs, so it is asked first.
    Confirming(PathBuf),
    /// The terminal service is ending; the window restarts once it has.
    Stopping(PathBuf),
}

/// How long a service that does not end is waited for.
const STOP: Duration = Duration::from_secs(8);

impl ReviewView {
    /// Asks once, at start. Not finding out is not worth interrupting anyone.
    pub(super) fn check_update(&mut self, cx: &mut Context<Self>) {
        let Some(updates) = &self.services.updates else {
            return;
        };
        let check = updates.check.clone();
        let job = cx.background_executor().spawn(async move { check() });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(version)) = job.await {
                this.update(cx, |v, cx| {
                    v.update = Update::Available(version);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn press_update(&mut self, cx: &mut Context<Self>) {
        self.install_update(cx);
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let (Update::Available(version), Some(updates)) = (&self.update, &self.services.updates)
        else {
            return;
        };
        let (version, install) = (version.clone(), updates.install.clone());
        self.update = Update::Installing;
        let tag = version.clone();
        let job = cx.background_executor().spawn(async move { install(&tag) });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                v.update = match done {
                    Ok(program) => Update::Ready(program),
                    Err(e) => {
                        v.notice = Some(localize!(
                            "No se pudo actualizar: {e}",
                            "Could not update: {e}"
                        ));
                        Update::Available(version)
                    }
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn ask_restart(&mut self, cx: &mut Context<Self>) {
        if let Update::Ready(program) = &self.update {
            self.update = Update::Confirming(program.clone());
            cx.notify();
        }
    }

    pub(super) fn cancel_restart(&mut self, cx: &mut Context<Self>) {
        if let Update::Confirming(program) = &self.update {
            self.update = Update::Ready(program.clone());
            cx.notify();
        }
    }

    pub(super) fn confirming_restart(&self) -> bool {
        matches!(self.update, Update::Confirming(_))
    }

    /// Ends the terminal service, so the new version serves too, then restarts.
    fn restart_updated(&mut self, cx: &mut Context<Self>) {
        let Update::Confirming(program) = &self.update else {
            return;
        };
        self.update = Update::Stopping(program.clone());
        // What is being written is kept for the next start.
        self.flush_drafts(cx);
        self.flush_notes();
        if !self.terminals.served() {
            return self.restart_now(cx);
        }
        self.terminals.command(Command::Shutdown);
        let late = cx.background_executor().timer(STOP);
        cx.spawn(async move |this, cx| {
            late.await;
            this.update(cx, |v, cx| v.restart_now(cx)).ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn restart_now(&mut self, cx: &mut Context<Self>) {
        if let Update::Stopping(program) = &self.update {
            cx.set_restart_path(program.clone());
            cx.restart();
        }
    }

    pub(super) fn restart_modal(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.confirming_restart() {
            return None;
        }
        let cancel = reply_button(
            "restart-cancel",
            tr("Cancelar", "Cancel"),
            Reply::Cancel,
            false,
        )
        .on_click(cx.listener(|v, _, _, cx| v.cancel_restart(cx)));
        let restart = reply_button(
            "restart-confirm",
            tr("Reiniciar", "Restart"),
            Reply::Accept,
            true,
        )
        .on_click(cx.listener(|v, _, _, cx| v.restart_updated(cx)));
        Some(modal_box(
            "restart-modal",
            tr("¿Reiniciar Pr00fview?", "Restart Pr00fview?"),
            tr(
                "Se cierran todas las terminales, los agentes y los comandos en curso, de \
                 todas las ventanas. Las conversaciones del chat integrado se pierden.",
                "Every terminal, agent and running command of every window ends. \
                 Conversations of the integrated chat are lost.",
            )
            .into(),
            [cancel, restart],
        ))
    }

    /// Update, then Restart; nothing while there is no later release.
    pub(super) fn update_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let label = match &self.update {
            Update::None => return None,
            Update::Available(version) => {
                localize!("Actualizar a {version}", "Update to {version}")
            }
            Update::Installing => tr("Actualizando…", "Updating…").into(),
            Update::Ready(_) | Update::Confirming(_) => tr("Reiniciar", "Restart").into(),
            Update::Stopping(_) => tr("Reiniciando…", "Restarting…").into(),
        };
        Some(
            div()
                .id("update")
                .flex_none()
                .px(zpx(12.))
                .line_height(zpx(22.))
                .rounded(zpx(4.))
                .text_size(zpx(12.))
                .bg(rgb(ink::active()))
                .text_color(rgb(ink::white()))
                .cursor_pointer()
                .on_click(cx.listener(|v, _, _, cx| match v.update {
                    Update::Ready(_) => v.ask_restart(cx),
                    _ => v.install_update(cx),
                }))
                .child(label),
        )
    }
}
