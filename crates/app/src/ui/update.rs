//! The header button that installs a newer release and then restarts into it.
use std::{io, path::PathBuf, sync::Arc};

use gpui::{Context, Div, Stateful, div, prelude::*, rgb};

use super::{ReviewView, localize, settings::zpx, theme::ink, tr};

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
}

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

    fn restart_updated(&mut self, cx: &mut Context<Self>) {
        let Update::Ready(program) = &self.update else {
            return;
        };
        let program = program.clone();
        // What is being written is kept for the next start.
        self.flush_drafts(cx);
        self.flush_notes();
        cx.set_restart_path(program);
        cx.restart();
    }

    /// Update, then Restart; nothing while there is no later release.
    pub(super) fn update_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let label = match &self.update {
            Update::None => return None,
            Update::Available(version) => {
                localize!("Actualizar a {version}", "Update to {version}")
            }
            Update::Installing => tr("Actualizando…", "Updating…").into(),
            Update::Ready(_) => tr("Reiniciar", "Restart").into(),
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
                    Update::Ready(_) => v.restart_updated(cx),
                    _ => v.install_update(cx),
                }))
                .child(label),
        )
    }
}
