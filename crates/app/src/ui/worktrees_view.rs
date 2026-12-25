//! How the worktrees of a repository are drawn: the list, the form and the question before
//! removing one.
use super::style::*;
use super::theme::ink;
use super::worktrees::{Removal, Row, Sheet, short, some_of};
use super::*;
use gpui::{Div, FontWeight, SharedString, Stateful};
use pr00fview_core::domain::agent::Agent;

/// Branches shown at once: typing leaves fewer.
const STARTS: usize = 8;

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_color(rgb(ink::muted())).child(text.into())
}

fn warning(text: impl Into<SharedString>) -> Div {
    div().text_color(rgb(ink::amber())).child(text.into())
}

/// An option that is on or off.
fn choice(id: impl Into<gpui::ElementId>, label: String, on: bool) -> Stateful<Div> {
    let mark = if on { "✓ " } else { "" };
    small_button(id, format!("{mark}{label}"), true)
        .when(on, |el| el.border_color(rgb(ink::blue())))
}

impl ReviewView {
    pub(super) fn worktrees_modal(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let sheet = self.worktrees.open.as_ref()?;
        let body = match &sheet.removing {
            Some(removal) => self.removal_question(sheet, removal, cx),
            None => self.worktrees_sheet(sheet, cx),
        };
        let panel = div()
            .id("worktrees")
            .flex()
            .flex_col()
            .gap(zpx(12.))
            .w(zpx(620.))
            .max_w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p(zpx(22.))
            .rounded(zpx(8.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::panel()))
            .text_size(zpx(12.))
            .child(body);
        Some(
            div()
                .id("worktrees-modal")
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

    fn worktrees_sheet(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let title = |text: &'static str| {
            div()
                .text_size(zpx(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let list = match &sheet.rows {
            None => muted(tr("Consultando Git…", "Checking Git…")),
            Some(Err(why)) => warning(why.clone()),
            Some(Ok(rows)) => div().flex().flex_col().children(
                rows.iter()
                    .enumerate()
                    .map(|(at, row)| self.worktree_row(at, row, sheet.busy, cx)),
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap(zpx(12.))
            .child(title("Worktrees"))
            .child(list)
            // Without a repository there is nothing to add to.
            .when(matches!(sheet.rows, Some(Ok(_))), |el| {
                el.child(title(tr("Nuevo worktree…", "New worktree…")))
                    .child(self.worktree_form(sheet, cx))
            })
            .children(sheet.error.clone().map(warning))
            .children(sheet.left.as_ref().map(|left| self.leftovers(left, cx)))
            .child(self.worktree_buttons(sheet, cx))
    }

    fn worktree_row(
        &self,
        at: usize,
        row_of: &Row,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tree = &row_of.tree;
        let name = match (&tree.branch, &tree.head) {
            (Some(branch), _) => branch.clone(),
            (None, Some(head)) => localize!(
                "sin rama, en {}",
                "no branch, at {}",
                head.get(..8).unwrap_or(head)
            ),
            (None, None) => tr("sin rama", "no branch").into(),
        };
        let state = match &row_of.changed {
            _ if tree.missing => tr("su carpeta ya no está", "its folder is gone").into(),
            None => "…".into(),
            Some(Err(why)) => why.clone(),
            Some(Ok(0)) => tr("sin cambios", "no changes").into(),
            Some(Ok(1)) => tr("1 archivo cambiado", "1 changed file").into(),
            Some(Ok(n)) => localize!("{n} archivos cambiados", "{n} changed files"),
        };
        let sessions = self.terminals.sessions.all().iter();
        let agents: Vec<&str> = sessions
            .filter(|s| s.cwd == tree.folder)
            .filter_map(|s| self.terminals.session_agent(s))
            .map(|presence| presence.agent.name())
            .collect();
        let mark = match () {
            () if tree.main => Some(tr("principal", "main")),
            () if tree.locked => Some(tr("bloqueado", "locked")),
            () => None,
        };
        let (visited, removed) = (tree.clone(), tree.clone());
        row()
            .id(("worktree", at))
            .flex_none()
            .gap(zpx(8.))
            .px(zpx(8.))
            .py(zpx(5.))
            .rounded(zpx(4.))
            .when(!tree.missing, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::hover())))
                    .on_click(cx.listener(move |v, _, w, cx| v.visit_worktree(&visited, w, cx)))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        row()
                            .gap(zpx(8.))
                            .child(div().min_w_0().truncate().child(name))
                            .children(mark.map(|mark| muted(mark).flex_none()))
                            .children((!agents.is_empty()).then(|| {
                                div()
                                    .flex_none()
                                    .text_color(rgb(ink::blue()))
                                    .child(agents.join(", "))
                            })),
                    )
                    .child(
                        muted(tree.folder.display().to_string())
                            .truncate()
                            .text_size(zpx(11.)),
                    ),
            )
            .child(muted(state).flex_none())
            .when(!tree.main && !tree.locked && !tree.missing, |el| {
                let label = tr("Quitar…", "Remove…").into();
                el.child(
                    small_button(("remove-worktree", at), label, !busy).when(!busy, |el| {
                        el.on_click(cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.ask_remove_worktree(removed.clone(), cx);
                        }))
                    }),
                )
            })
    }

    fn worktree_form(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let start = match &sheet.start {
            Some(name) => short(name).to_owned(),
            None => tr("el commit actual", "the current commit").into(),
        };
        let start = localize!("Empieza en: {start}", "Starts at: {start}");
        let agents = std::iter::once(None).chain(Agent::ALL.map(Some));
        let agents = agents.enumerate().map(|(at, agent)| {
            let label = agent.map_or(tr("Sin agente", "No agent"), Agent::name);
            choice(("worktree-agent", at), label.into(), sheet.agent == agent).on_click(
                cx.listener(move |v, _, _, cx| {
                    if let Some(sheet) = &mut v.worktrees.open {
                        sheet.agent = agent;
                    }
                    cx.notify();
                }),
            )
        });
        let agents: Vec<_> = agents.collect();
        div()
            .flex()
            .flex_col()
            .gap(zpx(10.))
            .child(div().flex().child(self.search_box(
                Field::Worktree,
                tr("Nombre de la rama nueva", "Name of the new branch"),
                cx,
            )))
            .child(row().child(
                small_button("worktree-start", start, true).on_click(cx.listener(|v, _, w, cx| {
                    if let Some(sheet) = &mut v.worktrees.open {
                        sheet.choosing = !sheet.choosing;
                        let field = match sheet.choosing {
                            true => Field::WorktreeStart,
                            false => Field::Worktree,
                        };
                        w.focus(&v.nav.field(field).focus_handle(cx), cx);
                    }
                    cx.notify();
                })),
            ))
            .children(sheet.choosing.then(|| self.worktree_starts(sheet, cx)))
            .child(row().flex_wrap().gap(zpx(6.)).children(agents))
            .children((!sheet.private.is_empty()).then(|| self.private_choices(sheet, cx)))
            .child(self.worktree_plan(sheet))
    }

    /// The branches that match what is written, the latest first.
    fn worktree_starts(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let written = self.nav.field(Field::WorktreeStart).read(cx).text();
        let query = written.trim().to_lowercase();
        let named = sheet.starts.iter();
        let mut named = named.filter(|name| short(name).to_lowercase().contains(&query));
        let shown: Vec<_> = named.by_ref().take(STARTS).cloned().collect();
        let more = named.count();
        let current = query.is_empty().then(|| {
            (
                None,
                tr("El commit actual", "The current commit").to_owned(),
            )
        });
        let branches = shown.into_iter().map(|name| {
            let label = short(&name).to_owned();
            (Some(name), label)
        });
        let entries = current.into_iter().chain(branches).enumerate();
        div()
            .flex()
            .flex_col()
            .child(div().flex().child(self.search_box(
                Field::WorktreeStart,
                tr("Buscar una rama…", "Search a branch…"),
                cx,
            )))
            .children(entries.map(|(at, (start, label))| {
                menu_entry(("worktree-from", at), label, true).on_click(cx.listener(
                    move |v, _, w, cx| {
                        w.focus(&v.nav.field(Field::Worktree).focus_handle(cx), cx);
                        v.start_worktree_at(start.clone(), cx);
                    },
                ))
            }))
            .children(
                (more > 0)
                    .then(|| muted(localize!("y {more} más", "and {more} more")).px(zpx(14.))),
            )
    }

    /// The ignored files that a new folder lacks, to be chosen by name.
    fn private_choices(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let files = sheet.private.iter().enumerate();
        div()
            .flex()
            .flex_col()
            .gap(zpx(6.))
            .child(muted(tr(
                "Git ignora estos archivos y la carpeta nueva no los tendrá. Elegí los que quieras copiar; pueden tener claves.",
                "Git ignores these files, so the new folder will not have them. Choose the ones to copy; they may hold keys.",
            )))
            .child(
                row()
                    .id("worktree-private")
                    .flex_wrap()
                    .gap(zpx(6.))
                    .max_h(zpx(120.))
                    .overflow_y_scroll()
                    .children(files.map(|(at, (file, on))| {
                        choice(("private-file", at), file.display().to_string(), *on).on_click(
                            cx.listener(move |v, _, _, cx| {
                                let sheet = v.worktrees.open.as_mut();
                                if let Some((_, on)) = sheet.and_then(|s| s.private.get_mut(at)) {
                                    *on = !*on;
                                }
                                cx.notify();
                            }),
                        )
                    })),
            )
    }

    /// What pressing the button would create.
    fn worktree_plan(&self, sheet: &Sheet) -> Div {
        let plan = match &sheet.plan {
            None => return div(),
            Some(Err(why)) => return warning(why.clone()),
            Some(Ok(plan)) => plan,
        };
        let folder = plan.folder.display();
        let hook = plan.hook.then(|| match self.worktree_hooks(&sheet.base) {
            true => muted(tr(
                "El hook post-checkout del repositorio se va a ejecutar.",
                "The post-checkout hook of the repository will run.",
            )),
            false => warning(tr(
                "El hook post-checkout del repositorio no se va a ejecutar: la carpeta no es de confianza.",
                "The post-checkout hook of the repository will not run: the folder is not trusted.",
            )),
        });
        div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .child(localize!("Carpeta: {folder}", "Folder: {folder}"))
            .child(muted(tr(
                "La carpeta de compilación empieza vacía: la primera compilación es completa.",
                "Its build folder starts empty: the first build is a full one.",
            )))
            .children(hook)
    }

    /// What a creation that failed halfway left, and the button that removes only that.
    fn leftovers(
        &self,
        left: &pr00fview_core::ports::worktree::Left,
        cx: &mut Context<Self>,
    ) -> Div {
        let folder = left.folder.iter().map(|f| f.display().to_string());
        let branch = left.branch.iter();
        let branch = branch.map(|b| localize!("la rama {b}", "the branch {b}"));
        let what = folder.chain(branch).collect::<Vec<_>>().join(", ");
        let label = tr("Quitar lo que quedó", "Remove what was left").into();
        row()
            .gap(zpx(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(localize!("Quedó creado: {what}", "Left behind: {what}")),
            )
            .child(
                small_button("worktree-undo", label, true)
                    .on_click(cx.listener(|v, _, _, cx| v.undo_worktree(cx))),
            )
    }

    fn worktree_buttons(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let ready = !sheet.busy && matches!(sheet.plan, Some(Ok(_)));
        let create = match sheet.busy {
            true => tr("Trabajando…", "Working…"),
            false => tr("Crear worktree", "Create worktree"),
        };
        row()
            .justify_end()
            .gap(zpx(8.))
            .child(
                small_button("worktree-create", create.into(), ready).when(ready, |el| {
                    el.on_click(cx.listener(|v, _, w, cx| v.create_worktree(w, cx)))
                }),
            )
            .child(
                small_button("worktrees-close", tr("Cerrar", "Close").into(), true)
                    .on_click(cx.listener(|v, _, w, cx| v.close_worktrees(w, cx))),
            )
    }

    fn removal_question(&self, sheet: &Sheet, removal: &Removal, cx: &mut Context<Self>) -> Div {
        let (tree, loss) = (&removal.tree, &removal.loss);
        let folder = tree.folder.display();
        let terminals = self.sessions_in(&tree.folder);
        let mut lost = Vec::new();
        if !loss.ignored.is_empty() {
            let files = some_of(loss.ignored.iter().map(|f| f.display().to_string()));
            lost.push(localize!(
                "Se borran archivos que Git ignora y no puede recuperar: {files}",
                "Files that Git ignores and cannot bring back are deleted: {files}"
            ));
        }
        if !loss.repositories.is_empty() {
            let names = some_of(loss.repositories.iter().map(|f| f.display().to_string()));
            lost.push(localize!(
                "Entre ellos hay repositorios propios, con sus commits: {names}",
                "Among them are repositories of their own, with their commits: {names}"
            ));
        }
        if !terminals.is_empty() {
            let names = some_of(terminals.into_iter().map(|(_, name)| name));
            lost.push(localize!(
                "Se cierran sus terminales con lo que estén ejecutando: {names}",
                "Its terminals are closed with whatever they run: {names}"
            ));
        }
        let kept = loss.branch.as_ref().map(|branch| {
            let commits = match loss.commits.is_empty() {
                true => String::new(),
                false => localize!(
                    " Estos commits están solo en ella: {}.",
                    " These commits are only on it: {}.",
                    some_of(loss.commits.iter().cloned())
                ),
            };
            localize!(
                "La rama {branch} se conserva.{commits}",
                "The branch {branch} is kept.{commits}"
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(zpx(12.))
            .child(
                div()
                    .text_size(zpx(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("¿Quitar este worktree?", "Remove this worktree?")),
            )
            .child(localize!("Se borra {folder}", "{folder} is deleted"))
            .children(lost.into_iter().map(warning))
            .children(kept.map(muted))
            .child(
                row()
                    .justify_end()
                    .gap(zpx(10.))
                    .child(
                        colored_button(
                            "worktree-remove",
                            tr("Quitar", "Remove"),
                            ink::red(),
                            false,
                        )
                        .when(!sheet.busy, |el| {
                            el.on_click(cx.listener(|v, _, _, cx| v.remove_worktree(cx)))
                        }),
                    )
                    .child(
                        colored_button(
                            "worktree-keep",
                            tr("Cancelar", "Cancel"),
                            ink::blue(),
                            false,
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            if let Some(sheet) = &mut v.worktrees.open {
                                sheet.removing = None;
                            }
                            cx.notify();
                        })),
                    ),
            )
    }
}
