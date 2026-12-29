//! Source-order list of actual declarations, independent of Rust links and verification.
use super::*;
use crate::ui::theme::ink;
use crate::ui::theme::{self, Face};
use gpui::list;
use pr00fview_core::{application::review::UnreadLean, domain::symbols::Theorem};

pub(super) struct Catalog {
    pub all: bool,
    pub preview: summary::Selection,
    epoch: u64,
    items: Vec<Entry>,
    /// What the listed files hold that the list leaves out.
    pub unread: Vec<UnreadLean>,
    pub visible: Vec<usize>,
    pub selected: usize,
    pub list: ListState,
    message: String,
}

struct Entry {
    path: PathBuf,
    theorem: Theorem,
    styles: Highlights,
    reading: Option<Summary>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            all: false,
            preview: summary::Selection::default(),
            epoch: 0,
            items: vec![],
            unread: vec![],
            visible: vec![],
            selected: 0,
            list: ListState::new(0, ListAlignment::Top, zpx(250.)),
            message: String::new(),
        }
    }
}

pub(super) fn matches(t: &Theorem, q: &str) -> bool {
    q.is_empty() || t.name.to_lowercase().contains(q) || t.statement.to_lowercase().contains(q)
}

/// A declaration can mention several Rust functions. Only follow a unique link.
pub(super) fn definition(review: &Review, theorem: &Theorem) -> Option<(usize, usize)> {
    let mut links = review
        .linked
        .iter()
        .enumerate()
        .filter_map(|(function, l)| {
            let contract = l.contracts.iter().position(|t| t == theorem)?;
            Some((function, contract))
        });
    let first = links.next()?;
    links.next().is_none().then_some(first)
}

impl Catalog {
    fn filter(&mut self, path: Option<&Path>, query: &str) {
        self.visible = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                (self.all || Some(item.path.as_path()) == path) && matches(&item.theorem, query)
            })
            .map(|(i, _)| i)
            .collect();
        self.selected = 0;
        self.list.reset(self.visible.len());
    }
}

impl ReviewView {
    pub(super) fn has_theorems(&self) -> bool {
        let native = self.nav.has_lean || !self.manual_lean_files().is_empty();
        self.contracts_shown() || (native && self.native_lean_enabled())
    }

    pub(super) fn using_catalog(&self) -> bool {
        self.native_lean_enabled() && (self.nav.catalog.all || !self.contracts_shown())
    }

    /// Reads the list again when it is on show, and drops it when it no longer is.
    pub(super) fn reload_catalog(&mut self, cx: &mut Context<Self>) {
        if self.using_catalog() {
            self.load_catalog(cx);
        } else {
            let catalog = &mut self.nav.catalog;
            catalog.epoch += 1;
            catalog.items.clear();
            catalog.unread.clear();
            catalog.visible.clear();
            catalog.list.reset(0);
            catalog.selected = 0;
        }
        self.remeasure_theorems();
    }

    pub(super) fn filter_catalog(&mut self) {
        let path = self
            .editor
            .as_ref()
            .zip(self.root.as_ref())
            .and_then(|(d, r)| d.path.strip_prefix(r).ok());
        self.nav.catalog.filter(path, &self.nav.theorem_query);
    }

    pub(super) fn load_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        // With the switch on, opening a document should never scan the workspace.
        let manual = self.manual_lean_files();
        let listed =
            |p: &Path| p.extension().is_some_and(|e| e == "lean") || manual.iter().any(|m| m == p);
        let files: Vec<PathBuf> = if self.nav.catalog.all {
            let mut files: Vec<PathBuf> = self
                .nav
                .files
                .iter()
                .map(PathBuf::as_path)
                .filter(|p| listed(p))
                .chain(manual.iter().map(PathBuf::as_path))
                .map(Path::to_owned)
                .collect();
            files.sort();
            files.dedup();
            files
        } else {
            let path = self
                .editor
                .as_ref()
                .and_then(|d| d.path.strip_prefix(&root).ok())
                .filter(|p| listed(p));
            path.into_iter().map(Path::to_owned).collect()
        };
        let ws = self.session.workspace();
        let cat = &mut self.nav.catalog;
        cat.epoch += 1;
        let epoch = cat.epoch;
        cat.items.clear();
        cat.unread.clear();
        cat.visible.clear();
        cat.list.reset(0);
        cat.selected = 0;
        if files.is_empty() {
            cat.message.clear();
            return;
        }
        cat.message = tr("Leyendo teoremas…", "Reading theorems…").into();
        let services = self.services.clone();
        let job = cx.background_executor().spawn(async move {
            let mut items = vec![];
            let mut unread = vec![];
            let mut skipped = 0;
            for path in &files {
                let Ok(text) = services.navigation.read(&root, path) else {
                    skipped += 1;
                    continue;
                };
                let scan = (services.declarations)(&text);
                unread.extend(scan.unsupported.into_iter().map(|gap| UnreadLean {
                    path: path.clone(),
                    line: gap.line,
                    reason: gap.reason,
                    stops: gap.stops,
                }));
                for theorem in scan.theorems {
                    let spans = (services.highlight)("lean", &theorem.statement);
                    let styles = text_highlights(&theorem.statement, &spans);
                    let reading = (services.explain)(&theorem.statement);
                    items.push(Entry {
                        path: path.clone(),
                        theorem,
                        styles,
                        reading,
                    });
                }
            }
            (items, unread, skipped)
        });
        cx.spawn(async move |this, cx| {
            let (items, unread, skipped) = job.await;
            this.update(cx, |v, cx| {
                if ws != v.session.workspace() || v.nav.catalog.epoch != epoch {
                    return;
                }
                v.nav.catalog.items = items;
                v.nav.catalog.unread = unread;
                v.nav.catalog.message = if skipped > 0 {
                    localize!(
                        "Archivos que no se pudieron leer: {skipped}",
                        "Unreadable files: {skipped}"
                    )
                } else {
                    String::new()
                };
                v.filter_catalog();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn catalog_step(&mut self, step: isize, cx: &mut Context<Self>) {
        let cat = &mut self.nav.catalog;
        if let Some(i) = neighbor(cat.selected, cat.visible.len(), step) {
            cat.selected = i;
            cat.list.scroll_to(ListOffset {
                item_ix: i,
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    pub(super) fn open_declaration(&mut self, position: usize, cx: &mut Context<Self>) {
        let cat = &mut self.nav.catalog;
        if let Some(item) = cat.visible.get(position).and_then(|&i| cat.items.get(i)) {
            cat.selected = position;
            let path = item.path.clone();
            let line = item.theorem.line;
            self.browse(path, Some(line), cx);
        }
    }

    pub(super) fn follow_declaration(&mut self, position: usize, cx: &mut Context<Self>) {
        let cat = &mut self.nav.catalog;
        cat.selected = position;
        let Some(item) = cat.visible.get(position).and_then(|&i| cat.items.get(i)) else {
            return;
        };
        let Some(root) = &self.root else { return };
        let path = root.join(&item.path);
        let theorem = item.theorem.clone();
        // Only inspect modules mentioned by this declaration. The actual
        // destination must be confirmed by the same linker used for reviews.
        let candidates: Vec<_> = self
            .targets
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.lean.contains(&path) && theorem.statement.contains(&format!("{}.", t.module))
            })
            .map(|(i, t)| (i, t.clone()))
            .collect();
        if candidates.is_empty() {
            return;
        }
        if let [(index, _)] = candidates.as_slice() {
            if self.current == Some(*index) {
                if let Some((function, contract)) = definition(&self.review, &theorem) {
                    self.reveal_definition(function, contract, cx);
                }
                return;
            }
            if !self.draft_modified(cx) {
                self.open_at(*index, Some(Jump::Definition(theorem)), cx);
                return;
            }
        }
        // Resolve ambiguity before offering to discard anything.
        let epoch = self.session.open_epoch();
        let load = self.services.load_first.clone();
        let job = cx.background_executor().spawn(async move {
            let mut destination = None;
            for (index, target) in candidates {
                let review = load(&target).ok()?;
                for linked in &review.linked {
                    if linked.contracts.contains(&theorem) && destination.replace(index).is_some() {
                        return None;
                    }
                }
            }
            Some((destination?, theorem))
        });
        cx.spawn(async move |this, cx| {
            let Some((index, theorem)) = job.await else {
                return;
            };
            this.update(cx, |v, cx| {
                if v.session.open_epoch() != epoch {
                    return;
                }
                if v.current == Some(index) {
                    if let Some((function, contract)) = definition(&v.review, &theorem) {
                        v.reveal_definition(function, contract, cx);
                    }
                } else {
                    v.open_at(index, Some(Jump::Definition(theorem)), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn catalog_body(&self, cx: &mut Context<Self>) -> Div {
        let cat = &self.nav.catalog;
        let message = if !cat.message.is_empty() {
            Some(cat.message.as_str())
        } else if !cat.visible.is_empty() {
            None
        } else if !self.nav.theorem_query.is_empty() {
            Some(tr(
                "No hay teoremas que coincidan.",
                "No matching theorems.",
            ))
        } else if cat.all {
            Some(tr("No se encontraron teoremas.", "No theorems found."))
        } else {
            Some(tr(
                "Este archivo no tiene teoremas. Desactivá «Solo este archivo» para ver todo el proyecto.",
                "No theorems in this file. Turn off “Current file only” to browse the project.",
            ))
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when_some(message, |el, message| {
                el.child(
                    div()
                        .p(zpx(16.))
                        .text_color(rgb(ink::muted()))
                        .child(message.to_owned()),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        list(
                            cat.list.clone(),
                            cx.processor(|v, pos: usize, _, cx| {
                                v.declaration(pos, cx).into_any_element()
                            }),
                        )
                        .size_full(),
                    )
                    // Too many declarations to measure them all: counted in rows.
                    .child(scrollbar::scrollbar(
                        "catalog-bar",
                        scrollbar::Scrolled::Rows {
                            list: cat.list.clone(),
                            row: 60.,
                        },
                    )),
            )
    }

    fn declaration(&self, pos: usize, cx: &mut Context<Self>) -> Div {
        let cat = &self.nav.catalog;
        let Some(item) = cat.visible.get(pos).and_then(|&i| cat.items.get(i)) else {
            return div();
        };
        let t = &item.theorem;
        let key = summary::Key::Declaration(item.path.clone(), t.line);
        let title = row()
            .px(zpx(14.))
            .py(zpx(8.))
            .gap(zpx(7.))
            .bg(rgb(ink::panel()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_family(self.mono)
                            .text_color(rgb(ink::white()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(zpx(12.))
                            .text_color(rgb(ink::muted()))
                            .child(format!("{} · L{}", item.path.display(), t.line)),
                    ),
            )
            .child(
                small_button(
                    ("open-source", pos),
                    tr("Abrir archivo", "Open file").into(),
                    true,
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    cx.stop_propagation();
                    v.open_declaration(pos, cx);
                })),
            );
        let body = div()
            .flex()
            .flex_col()
            .gap(zpx(6.))
            .px(zpx(14.))
            .py(zpx(12.))
            .child(
                div()
                    .font_family(theme::family(Face::Text, self.mono))
                    .text_size(zpx(theme::text_size(13.)))
                    .line_height(zpx(theme::text_line(21.)))
                    .child(self.colored(t.statement.clone().into(), Some(&item.styles))),
            );
        self.theorem_row(key, pos, title, body, item.reading.as_ref(), cx)
            .border_b_1()
            .border_color(rgb(ink::line()))
    }

    pub(super) fn theorem_tools(&self, cx: &mut Context<Self>) -> Div {
        let only = !self.nav.catalog.all;
        row().flex_none().gap(zpx(10.)).when(
            self.root.is_some() && self.native_lean_enabled(),
            |el| {
                el.child(
                    row()
                        .id("only-file")
                        .gap(zpx(6.))
                        .cursor_pointer()
                        .text_size(zpx(12.))
                        .child(
                            row()
                                .w(zpx(26.))
                                .h(zpx(15.))
                                .rounded(zpx(8.))
                                .px(zpx(2.))
                                .bg(rgb(if only {
                                    ink::white()
                                } else {
                                    ink::switch_off()
                                }))
                                .when(only, |el| el.justify_end())
                                .child(div().size(zpx(11.)).rounded_full().bg(rgb(if only {
                                    ink::panel()
                                } else {
                                    ink::white()
                                }))),
                        )
                        .child(tr("Solo este archivo", "Current file only"))
                        .on_click(cx.listener(move |v, _, w, cx| {
                            w.focus(&v.focus, cx);
                            v.nav.catalog.all = only;
                            v.remeasure_theorems();
                            v.confirm_clear = false;
                            if v.using_catalog() {
                                v.load_catalog(cx);
                            }
                            cx.notify();
                        })),
                )
            },
        )
    }

    pub(super) fn remeasure_theorems(&self) {
        for list in [&self.contracts, &self.nav.catalog.list] {
            let top = list.logical_scroll_top();
            list.reset(list.item_count());
            list.scroll_to(top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_includes_unlinked_and_same_named_theorems_once_per_declaration() {
        let mut catalog = Catalog::default();
        for (path, name) in [("a.lean", "same"), ("b.lean", "same"), ("b.lean", "other")] {
            catalog.items.push(Entry {
                path: path.into(),
                theorem: Theorem {
                    name: name.into(),
                    line: 1,
                    statement: "∀ n".into(),
                    has_sorry: false,
                },
                styles: vec![],
                reading: None,
            });
        }
        catalog.filter(Some(Path::new("a.lean")), "");
        assert_eq!(catalog.visible, [0]);
        catalog.all = true;
        catalog.filter(None, "∀");
        assert_eq!(catalog.visible, [0, 1, 2]);
        catalog.filter(None, "same");
        assert_eq!(catalog.visible, [0, 1]);
    }
}
