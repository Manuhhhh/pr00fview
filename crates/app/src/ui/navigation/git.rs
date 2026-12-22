//! The Git panel: the changes of the index and of the working tree, and the comparison
//! of the chosen one in the centre.
use super::*;
use gpui::AnyElement;
use proofview_core::ports::git::{Entry, Group, Status};

#[derive(Default)]
pub(super) struct GitState {
    pub(super) status: Status,
    /// `None` until the first read answers.
    pub(super) read: Option<Result<(), String>>,
    /// The last read found no repository: initializing one is offered.
    pub(super) missing: bool,
    pub(super) epoch: u64,
    selected: Option<(Group, PathBuf)>,
    pub(super) view: Option<GitView>,
    /// The next read opens a comparison even with none open.
    open_next: bool,
    view_epoch: u64,
}

pub(super) struct GitView {
    pub(super) entry: Entry,
    pub(super) lines: Vec<SharedString>,
    list: ListState,
}

fn group_label(group: Group) -> &'static str {
    match group {
        Group::Conflict => tr("Conflictos", "Conflicts"),
        Group::Staged => tr("Preparados", "Staged"),
        Group::Unstaged => tr("Sin preparar", "Unstaged"),
        Group::Untracked => tr("Nuevos", "New"),
    }
}

fn counts(entry: &Entry) -> Div {
    let (added, removed) = entry.lines.unwrap_or_default();
    row()
        .flex_none()
        .ml_auto()
        .gap(px(6.))
        .text_size(px(12.))
        .when(added > 0, |el| {
            el.child(div().text_color(rgb(GREEN)).child(format!("+{added}")))
        })
        .when(removed > 0, |el| {
            el.child(div().text_color(rgb(RED)).child(format!("−{removed}")))
        })
}

fn title(entry: &Entry) -> String {
    match &entry.old_path {
        Some(old) => format!("{} → {}", old.display(), entry.path.display()),
        None => entry.path.display().to_string(),
    }
}

impl ReviewView {
    /// A comparison covers the code: nothing typed or saved may reach the editor.
    pub(in crate::ui) fn git_view_shown(&self) -> bool {
        self.nav.shows(Panel::Git) && self.nav.git.view.is_some()
    }

    /// Reads the repository and opens the last chosen change, or the first one.
    pub(super) fn open_git(&mut self, cx: &mut Context<Self>) {
        self.nav.git.open_next = true;
        self.load_changes(cx);
    }

    /// Reads again while the panel is the one shown.
    pub(in crate::ui) fn reload_git(&mut self, cx: &mut Context<Self>) {
        if self.nav.shows(Panel::Git) {
            self.load_changes(cx);
        }
    }

    pub(in crate::ui) fn load_changes(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let ws = self.workspace;
        self.nav.git.epoch += 1;
        let epoch = self.nav.git.epoch;
        let service = self.services.git.clone();
        let job = cx
            .background_executor()
            .spawn(async move { service.status(&root) });
        cx.spawn(async move |this, cx| {
            let status = job.await;
            this.update(cx, |v, cx| {
                if v.workspace != ws || v.nav.git.epoch != epoch {
                    return;
                }
                let git = &mut v.nav.git;
                git.missing = status
                    .as_ref()
                    .is_err_and(|e| e.kind() == io::ErrorKind::Unsupported);
                match status {
                    Ok(status) => {
                        git.status = status;
                        git.read = Some(Ok(()));
                    }
                    Err(e) => {
                        git.status = Status::default();
                        git.read = Some(Err(git_error(&e)));
                    }
                }
                v.follow_selection(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After a read: the open comparison follows its file, which may have changed group.
    fn follow_selection(&mut self, cx: &mut Context<Self>) {
        let git = &mut self.nav.git;
        if !std::mem::take(&mut git.open_next) && git.view.is_none() {
            return;
        }
        let entries = &git.status.entries;
        let selected = git.selected.as_ref();
        let found = entries
            .iter()
            .position(|e| selected.is_some_and(|(g, p)| e.group == *g && e.path == *p))
            .or_else(|| {
                entries
                    .iter()
                    .position(|e| selected.is_some_and(|(_, p)| e.path == *p))
            });
        match found.or((!entries.is_empty()).then_some(0)) {
            Some(index) => self.open_change(index, cx),
            None => git.view = None,
        }
    }

    /// Compares the listed change `index` in the centre.
    pub(super) fn open_change(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(root), Some(entry)) = (
            self.root.clone(),
            self.nav.git.status.entries.get(index).cloned(),
        ) else {
            return;
        };
        let git = &mut self.nav.git;
        // Only a comparison that covers the code takes the keyboard from the editor.
        let opening = git.view.is_none();
        git.selected = Some((entry.group, entry.path.clone()));
        git.view_epoch += 1;
        let epoch = git.view_epoch;
        // Reading the same comparison again keeps what is on screen until it answers.
        let same = git
            .view
            .as_ref()
            .is_some_and(|v| v.entry.group == entry.group && v.entry.path == entry.path);
        if !same {
            git.view = Some(GitView {
                entry: entry.clone(),
                lines: vec![tr("Cargando…", "Loading…").into()],
                list: ListState::new(1, ListAlignment::Top, px(100.)),
            });
        }
        let ws = self.workspace;
        let service = self.services.git.clone();
        let job = cx.background_executor().spawn(async move {
            let lines = service
                .patch(&root, &entry)
                .map(|text| text.lines().map(SharedString::new).collect::<Vec<_>>());
            (entry, lines)
        });
        cx.spawn(async move |this, cx| {
            let (entry, lines) = job.await;
            this.update(cx, |v, cx| {
                if v.workspace != ws || v.nav.git.view_epoch != epoch {
                    return;
                }
                let Some(view) = &mut v.nav.git.view else {
                    return;
                };
                let lines = match lines {
                    Ok(lines) if lines.is_empty() => vec![tr("Sin contenido", "Empty file").into()],
                    Ok(lines) => lines,
                    Err(e) => {
                        vec![localize!("No se pudo abrir: {e}", "Could not open: {e}").into()]
                    }
                };
                view.entry = entry;
                if view.lines != lines {
                    let top = view.list.logical_scroll_top();
                    view.list.reset(lines.len());
                    view.list.scroll_to(top);
                    view.lines = lines;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        self.refocus |= opening;
        cx.notify();
    }

    pub(in crate::ui) fn close_git_view(&mut self, cx: &mut Context<Self>) {
        self.nav.git.view = None;
        self.nav.git.view_epoch += 1;
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn changes(&self, cx: &mut Context<Self>) -> Div {
        let git = &self.nav.git;
        let filter = self.nav.query(Field::Changes, cx).trim().to_lowercase();
        let message = match &git.read {
            _ if git.missing => Some(git_missing_text().to_string()),
            None => Some(tr("Consultando Git…", "Checking Git…").to_string()),
            Some(Err(e)) => Some(localize!(
                "No se pudo leer Git: {e}",
                "Could not read Git: {e}"
            )),
            Some(Ok(())) if git.status.entries.is_empty() => {
                Some(tr("Sin cambios", "No changes").to_string())
            }
            Some(Ok(())) => None,
        };
        let branch = matches!(git.read, Some(Ok(()))).then(|| {
            git.status
                .branch
                .clone()
                .unwrap_or_else(|| tr("HEAD separado", "Detached HEAD").into())
        });
        let matching = |e: &Entry| title(e).to_lowercase().contains(&filter);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut group = None;
        for (i, entry) in git.status.entries.iter().enumerate() {
            if !matching(entry) {
                continue;
            }
            if group != Some(entry.group) {
                group = Some(entry.group);
                // The whole group, also what the filter hides.
                let total = git
                    .status
                    .entries
                    .iter()
                    .filter(|e| e.group == entry.group)
                    .count();
                rows.push(
                    row()
                        .px(px(12.))
                        .pt(px(8.))
                        .pb(px(3.))
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child(group_label(entry.group))
                        .child(total.to_string())
                        .into_any_element(),
                );
            }
            let open = git
                .view
                .as_ref()
                .is_some_and(|v| v.entry.group == entry.group && v.entry.path == entry.path);
            rows.push(
                row()
                    .id(("diff", i))
                    .px(px(12.))
                    .py(px(4.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .when(open, |el| el.bg(rgb(SELECTED)))
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .child(
                        div()
                            .font_family(self.mono)
                            .text_color(rgb(match entry.status {
                                'A' | '?' => GREEN,
                                'D' | 'U' => RED,
                                _ => AMBER,
                            }))
                            .child(entry.status.to_string()),
                    )
                    .child(file_icon(&entry.path))
                    .child(widgets::path_line(&entry.path))
                    .child(counts(entry))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.leave_terminal(cx);
                        v.open_change(i, cx);
                    }))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when_some(branch, |el, branch| {
                el.child(
                    row()
                        .flex_none()
                        .px(px(12.))
                        .pb(px(6.))
                        .gap(px(8.))
                        .child(icon(Icon::Git, MUTED))
                        .child(div().truncate().font_family(self.mono).child(branch)),
                )
                .child(
                    row()
                        .flex_none()
                        .px(px(10.))
                        .pb(px(4.))
                        .child(self.search_box(
                            Field::Changes,
                            tr("Buscar cambios", "Find changes"),
                            cx,
                        )),
                )
            })
            .child(
                div()
                    .id("git-files")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when_some(message, |el, message| {
                        el.child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .text_color(rgb(MUTED))
                                .child(message),
                        )
                    })
                    .when(git.missing, |el| {
                        el.child(self.init_git_button(self.root.clone(), cx))
                    })
                    .children(rows),
            )
    }

    /// The comparison of the chosen change, in place of the code.
    pub(in crate::ui) fn git_diff(&self, cx: &mut Context<Self>) -> Div {
        let panel = div().flex().flex_col().flex_1().min_w_0().min_h_0();
        let Some(view) = &self.nav.git.view else {
            return panel;
        };
        let entry = &view.entry;
        let sides = match entry.group {
            Group::Staged => tr("Último commit → Índice", "Last commit → Index"),
            Group::Unstaged => tr("Índice → Trabajo", "Index → Working tree"),
            Group::Untracked => tr("Vacío → Trabajo", "Empty → Working tree"),
            Group::Conflict => tr("Conflicto sin resolver", "Unresolved conflict"),
        };
        panel
            .child(
                row()
                    .flex_none()
                    .h(px(40.))
                    .px(px(14.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(file_icon(&entry.path))
                    .child(div().min_w_0().truncate().child(title(entry)))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(sides),
                    )
                    .child(counts(entry))
                    .when(entry.status != 'D', |el| {
                        let path = entry.path.clone();
                        el.child(
                            small_button("git-open", tr("Abrir archivo", "Open file").into(), true)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if let Some(root) = v.root.clone() {
                                        v.close_git_view(cx);
                                        v.open_diff_file(root, path.clone(), cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        small_button("git-close", tr("Cerrar · Esc", "Close · Esc").into(), true)
                            .on_click(cx.listener(|v, _, _, cx| v.close_git_view(cx))),
                    ),
            )
            .child(
                div().flex_1().min_h_0().font_family(self.mono).child(
                    list(
                        view.list.clone(),
                        cx.processor(|v, i: usize, _, _| {
                            let line = v.nav.git.view.as_ref().and_then(|d| d.lines.get(i));
                            match line {
                                Some(line) => widgets::patch_line(line, true).into_any_element(),
                                None => div().into_any_element(),
                            }
                        }),
                    )
                    .size_full(),
                ),
            )
    }
}
