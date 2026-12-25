//! The user's own extensions: installing them from a folder or from a repository on GitHub, and
//! the prompt that asks an agent to create one.
use std::{io, path::PathBuf, time::Duration};

use gpui::{
    ClipboardItem, Context, Div, Focusable, FontWeight, MouseDownEvent, PathPromptOptions,
    Stateful, Window, div, prelude::*, rgb, rgba,
};
use pr00fview_core::domain::remote::{
    ExtensionLink, NewerRelease, Offer, ReleaseCheck, extension_link,
};

use super::{
    ReviewView,
    extensions::{InstallOffer, Listed, category_label},
    glide::Height,
    navigation::Field,
    settings::zpx,
    style::*,
    theme::ink,
};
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

/// How long nobody types before a link is looked up; a pasted one waits as little.
const TYPING: Duration = Duration::from_millis(400);

/// The window where a link is written.
#[derive(Default)]
pub(super) struct Linking {
    /// The link written, once it is one.
    link: Option<ExtensionLink>,
    /// It was accepted without being a link to GitHub.
    pub bad: bool,
    pub found: Found,
    /// The room of what is shown below the link.
    height: Height,
}

#[derive(Default)]
pub(super) enum Found {
    #[default]
    Nothing,
    Loading,
    Failed(String),
    Offer(Shown, InstallOffer),
}

/// What a link offers, with its logos ready to draw.
pub(super) struct Shown {
    pub offer: Offer,
    logos: Vec<Option<Logo>>,
}

impl Shown {
    fn new(offer: Offer) -> Self {
        let logos = offer.extensions.iter();
        let logos = logos.map(|e| e.logo.as_deref().map(Logo::new)).collect();
        Self { offer, logos }
    }

    fn draw(&self) -> Div {
        let offer = &self.offer;
        let muted = |text: String| {
            div()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let cover = self.logos.iter().flatten().next();
        let from = match &offer.reference {
            Some(name) => name.clone(),
            None => tr("Sin releases: último commit", "No releases: last commit").into(),
        };
        let heading = div()
            .flex()
            .gap(zpx(14.))
            .child(logo_square(cover, 64.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(zpx(4.))
                    .child(
                        div()
                            .text_size(zpx(15.))
                            .font_weight(FontWeight::BOLD)
                            .child(offer.title.clone()),
                    )
                    .child(muted(from))
                    .when(!offer.description.is_empty(), |el| {
                        el.child(offer.description.clone())
                    }),
            );
        let parts = offer.extensions.iter().zip(&self.logos).map(|(one, logo)| {
            let mut brings: Vec<&str> = one.brings.iter().map(|b| category_label(b)).collect();
            if one.runs {
                brings.push(tr(
                    "ejecuta un programa, con tu permiso",
                    "runs a program, with your permission",
                ));
            }
            row()
                .gap(zpx(10.))
                .py(zpx(6.))
                .child(logo_square(logo.as_ref(), 24.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(one.name.clone()))
                        .child(muted(brings.join(" · "))),
                )
        });
        div().flex().flex_col().gap(zpx(12.)).child(heading).child(
            div()
                .id("link-extensions")
                .max_h(zpx(260.))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(rgb(ink::line()))
                .children(parts),
        )
    }
}

/// What a look for later releases found, for who asked for it.
fn told(found: &ReleaseCheck) -> String {
    if !found.problems.is_empty() {
        let problems = found.problems.join("; ");
        return localize!(
            "No se pudieron revisar todas: {problems}",
            "Not all of them could be checked: {problems}"
        );
    }
    if found.repositories == 0 {
        return tr(
            "Ninguna extensión se instaló desde GitHub: no hay releases que revisar.",
            "No extension was installed from GitHub: there are no releases to check.",
        )
        .into();
    }
    if found.newer.is_empty() {
        return tr(
            "No hay releases nuevas de tus extensiones.",
            "There are no newer releases of your extensions.",
        )
        .into();
    }
    let releases: Vec<_> = found
        .newer
        .iter()
        .map(|n| format!("{} {}", n.repository, n.tag))
        .collect();
    let releases = releases.join(", ");
    localize!(
        "Hay releases nuevas: {releases}",
        "Newer releases: {releases}"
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
                cx.notify();
            }));
        let menu = open.then(|| {
            let entry = |id, label| menu_entry(id, label, true);
            let panel = menu_panel("own-extension-menu").on_mouse_down_out(cx.listener(
                |v, e: &MouseDownEvent, _, cx| {
                    // The «+» opens and closes by itself.
                    if !v.ext.plus.bounds().contains(&e.position) {
                        v.ext.adding = false;
                        cx.notify();
                    }
                },
            ));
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
                            "check-extensions",
                            tr("Buscar actualizaciones", "Check for updates"),
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.ext.adding = false;
                            v.check_releases(true, cx);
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

    /// Opens the window where a link is written and what it names is seen before installing.
    pub(super) fn ask_extension_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ext.adding = false;
        let input = self.nav.field(Field::ExtensionLink).clone();
        input.update(cx, |input, cx| input.clear_query(cx));
        self.ext.linking = Some(Linking::default());
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    /// Closing it throws away what was downloaded.
    pub(super) fn close_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ext.linking = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Looks up what is written once it is a link and nobody types.
    pub(super) fn link_changed(&mut self, cx: &mut Context<Self>) {
        let written = self.nav.field(Field::ExtensionLink).read(cx).text();
        let link = extension_link(written);
        let Some(linking) = &mut self.ext.linking else {
            return;
        };
        linking.bad = false;
        if linking.link != link {
            linking.link = link;
            self.look_up(TYPING, cx);
        }
        cx.notify();
    }

    /// Downloads what the written link names after `wait`, to show it.
    fn look_up(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.ext.link_epoch += 1;
        let epoch = self.ext.link_epoch;
        let Some(linking) = &mut self.ext.linking else {
            return;
        };
        let Some(link) = linking.link.clone() else {
            linking.found = Found::Nothing;
            return;
        };
        linking.found = Found::Loading;
        let fetch = self.services.external.fetch_link.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // Another link was written meanwhile, or the window was closed.
            let wanted = |v: &Self| v.ext.link_epoch == epoch && v.ext.linking.is_some();
            if !this.read_with(cx, |v, _| wanted(v)).unwrap_or(false) {
                return;
            }
            let job = cx
                .background_executor()
                .spawn(async move { fetch(&link) })
                .await;
            this.update(cx, |v, cx| {
                if !wanted(v) {
                    return;
                }
                if let Some(linking) = &mut v.ext.linking {
                    linking.found = match job {
                        Ok((offer, install)) => Found::Offer(Shown::new(offer), install),
                        Err(e) => Found::Failed(e.to_string()),
                    };
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Installs what is shown. Before that, says what is wrong with the link or tries it again.
    pub(super) fn confirm_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(linking) = &self.ext.linking else {
            return;
        };
        let install = match &linking.found {
            Found::Nothing => {
                if let Some(linking) = &mut self.ext.linking {
                    linking.bad = true;
                }
                return cx.notify();
            }
            Found::Loading => return,
            Found::Failed(_) => {
                self.look_up(Duration::ZERO, cx);
                return cx.notify();
            }
            Found::Offer(shown, install) => {
                if !self.already_installed(&shown.offer).is_empty() {
                    return;
                }
                install.clone()
            }
        };
        if !self.start_download(cx) {
            return;
        }
        self.close_link(window, cx);
        self.install_extensions(true, move || install(), cx);
    }

    /// The names of those of `offer` that are here: one is enough for none to be installed.
    fn already_installed(&self, offer: &Offer) -> Vec<String> {
        let listed = self.listed_extensions("");
        let here: Vec<&str> = listed.iter().flat_map(Listed::folders).collect();
        let offered = offer.extensions.iter();
        let there = offered.filter(|e| here.contains(&e.folder.as_str()));
        there.map(|e| e.name.clone()).collect()
    }

    /// The window over the window where a link is written.
    pub(super) fn link_modal(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let linking = self.ext.linking.as_ref()?;
        let muted = |text: String| div().text_color(rgb(ink::muted())).child(text);
        let warning = |text: String| div().text_color(rgb(ink::amber())).child(text);
        let mut ready = false;
        let body = match &linking.found {
            Found::Nothing if linking.bad => warning(
                tr(
                    "No es un link a un repositorio de GitHub o a una carpeta suya.",
                    "Not a link to a GitHub repository or to one of its folders.",
                )
                .into(),
            ),
            Found::Nothing => muted(
                tr(
                    "Pegá el link de un repositorio para ver qué trae.",
                    "Paste the link of a repository to see what it brings.",
                )
                .into(),
            ),
            Found::Loading => muted(tr("Cargando…", "Loading…").into()),
            Found::Failed(why) => warning(localize!(
                "No se pudo cargar: {why}",
                "Could not load it: {why}"
            )),
            Found::Offer(shown, _) => {
                let here = self.already_installed(&shown.offer);
                ready = here.is_empty();
                let here = here.join(", ");
                shown.draw().when(!ready, |el| {
                    el.child(warning(localize!(
                        "Ya está instalada: {here}",
                        "Already installed: {here}"
                    )))
                })
            }
        };
        let failed = matches!(linking.found, Found::Failed(_));
        let label = match failed {
            true => tr("Reintentar", "Try again"),
            false => tr("Instalar", "Install"),
        };
        let enabled = ready || failed;
        let buttons = [
            small_button("link-cancel", tr("Cancelar", "Cancel").into(), true)
                .on_click(cx.listener(|v, _, window, cx| v.close_link(window, cx))),
            small_button("link-install", label.into(), enabled).when(enabled, |el| {
                el.on_click(cx.listener(|v, _, window, cx| v.confirm_link(window, cx)))
            }),
        ];
        let panel = div()
            .flex()
            .flex_col()
            .gap(zpx(14.))
            .w(zpx(520.))
            .max_w_full()
            .p(zpx(22.))
            .rounded(zpx(8.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::panel()))
            .child(
                div()
                    .text_size(zpx(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(
                        "Instalar extensión desde GitHub",
                        "Install extension from GitHub",
                    )),
            )
            .child(div().flex().child(self.search_box(
                Field::ExtensionLink,
                "https://github.com/owner/repository",
                cx,
            )))
            .child(linking.height.room(body))
            .child(row().justify_end().gap(zpx(8.)).children(buttons));
        Some(
            div()
                .id("link-modal")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(ink::scrim()))
                .child(panel),
        )
    }

    /// Whether an extension of a repository can be installed or updated now. One at a time: two
    /// could be writing in the same folder.
    fn start_download(&mut self, cx: &mut Context<Self>) -> bool {
        let busy = std::mem::replace(&mut self.ext.downloading, true);
        if busy {
            self.notice = Some(
                tr(
                    "Ya se está instalando otra. Probá de nuevo cuando termine.",
                    "Another one is being installed. Try again when it ends.",
                )
                .into(),
            );
        }
        cx.notify();
        !busy
    }

    /// The later release of an extension of the list, or of a part of it.
    pub(super) fn newer_release(&self, entry: &Listed) -> Option<&NewerRelease> {
        let folders = entry.folders();
        let here = |p: &PathBuf| {
            p.file_name()
                .is_some_and(|n| folders.iter().any(|f| n == *f))
        };
        let mut newer = self.ext.newer.iter();
        newer.find(|newer| newer.installed.iter().any(here))
    }

    /// Looks for later releases of what came from GitHub. At start nobody `asked`: what cannot
    /// be found out is not worth interrupting anyone.
    pub(super) fn check_releases(&mut self, asked: bool, cx: &mut Context<Self>) {
        self.ext.release_epoch += 1;
        let epoch = self.ext.release_epoch;
        if asked {
            self.notice = Some(tr("Buscando actualizaciones…", "Checking for updates…").into());
            cx.notify();
        }
        let check = self.services.external.check_releases.clone();
        let job = cx.background_executor().spawn(async move { check() });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                if v.ext.release_epoch != epoch {
                    return;
                }
                if asked {
                    v.notice = Some(match &done {
                        Ok(found) => told(found),
                        Err(e) => localize!(
                            "No se pudieron buscar actualizaciones: {e}",
                            "Could not check for updates: {e}"
                        ),
                    });
                }
                let problems = match done {
                    Ok(found) => {
                        v.ext.newer = found.newer;
                        found.problems
                    }
                    Err(e) => vec![e.to_string()],
                };
                for problem in problems {
                    eprintln!("pr00fview: updates of extensions not looked up: {problem}");
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Installs a later release in the place of every extension that came from its repository.
    pub(super) fn update_extensions(&mut self, newer: &NewerRelease, cx: &mut Context<Self>) {
        if !self.start_download(cx) {
            return;
        }
        let repository = &newer.repository;
        self.notice = Some(localize!(
            "Descargando {repository}…",
            "Downloading {repository}…"
        ));
        // A look that began before would offer it again.
        self.ext.release_epoch += 1;
        let (install, newer) = (
            self.services.external.install_release.clone(),
            newer.clone(),
        );
        let wanted = newer.clone();
        let job = cx
            .background_executor()
            .spawn(async move { install(&wanted) });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                v.ext.downloading = false;
                let NewerRelease {
                    repository, tag, ..
                } = &newer;
                v.notice = Some(match done {
                    Ok(()) => {
                        v.ext.newer.retain(|other| *other != newer);
                        v.reload_extensions(cx);
                        localize!(
                            "{repository} está en {tag}. Los programas que cambiaron vuelven a pedir permiso.",
                            "{repository} is at {tag}. Programs that changed ask for permission again."
                        )
                    }
                    Err(e) => localize!(
                        "No se pudo actualizar {repository}: {e}",
                        "Could not update {repository}: {e}"
                    ),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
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
