//! Which panel the right pane offers. Lean and the gathered providers each add a category;
//! with none, only the editor remains.
use super::*;
use gpui::{FontWeight, SharedString, Stateful, div, prelude::*, px, relative, rgb};
use proofview_core::{
    application::panel::{Gathered, Layout as PanelLayout, gather},
    domain::panel::{Category, Declaration, Relation},
};

fn category_name(category: Category) -> &'static str {
    match category {
        Category::Tests => "Tests",
        Category::Properties => tr("Propiedades", "Properties"),
        Category::Theorems => tr("Teoremas", "Theorems"),
    }
}

/// A tab's text: its category and the number of declarations it counts.
pub(super) fn tab_label(category: Category, count: usize) -> String {
    format!("{} {count}", category_name(category))
}

/// The relation as text with its own glyph, so color is never the only cue.
pub(super) fn relation_text(relation: Relation) -> &'static str {
    match relation {
        Relation::DeclaredHere => tr("● declarado aquí", "● declared here"),
        Relation::Explicit => tr("◆ vínculo explícito", "◆ explicit link"),
        Relation::Possible => tr("◇ posible relación", "◇ possible relation"),
        Relation::Unlinked => tr("○ sin vínculo", "○ no link"),
    }
}

/// One line with the providers' partial reads and, when asked, their failures.
pub(super) fn notice_line(gathered: &Gathered, failures: bool) -> Option<String> {
    let failed = gathered
        .failures
        .iter()
        .filter(|_| failures)
        .map(|f| format!("{}: {}", f.provider, f.message));
    let partial = gathered
        .warnings
        .iter()
        .map(|(provider, warning)| format!("{provider}: {warning}"));
    let parts: Vec<String> = failed.chain(partial).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Categories with something to show: the gathered ones plus Lean's theorems.
pub(super) fn active_categories(lean: bool, gathered: &Gathered) -> Vec<Category> {
    let mut active = gathered.categories();
    if lean {
        active.push(Category::Theorems);
    }
    active
}

impl ReviewView {
    pub(super) fn panel_layout(&self) -> PanelLayout {
        PanelLayout::of(&active_categories(self.has_theorems(), &self.gathered))
    }

    /// The panel tab on show, if the panel is offered at all.
    pub(super) fn current_category(&self) -> Option<Category> {
        self.panel
            .current(&active_categories(self.has_theorems(), &self.gathered))
    }

    /// The current tab when a provider (not Lean) owns it.
    pub(super) fn provider_tab(&self) -> Option<Category> {
        self.current_category().filter(|c| *c != Category::Theorems)
    }

    /// Declarations of a provider category inside the chosen scope.
    fn rows(&self, category: Category) -> Vec<&Declaration> {
        let scope = self.panel.scope();
        self.gathered
            .declarations(category)
            .iter()
            .filter(|d| d.in_scope(scope))
            .collect()
    }

    /// What a tab counts. Lean keeps its own number and is never added to the tests.
    pub(super) fn tab_count(&self, category: Category) -> usize {
        match category {
            Category::Theorems if self.using_catalog() => self.nav.catalog.visible.len(),
            Category::Theorems => self.review.linked.iter().map(|l| l.contracts.len()).sum(),
            _ => self.rows(category).len(),
        }
    }

    /// Only the panel changes: the editor, cursor and draft stay as they are.
    pub(super) fn choose_tab(&mut self, category: Category, cx: &mut Context<Self>) {
        self.panel.choose(category);
        cx.notify();
    }

    /// Verify, accept and undo act on Lean theorems, so they stay off while a provider tab owns
    /// the panel: the reviewer would be acting on rows that are not on screen.
    pub(super) fn lean_actions_on(&self) -> bool {
        self.provider_tab().is_none()
    }

    /// Arrow keys on a provider tab move its selection, clamped to the rows.
    pub(super) fn step_provider_row(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(category) = self.provider_tab() else {
            return;
        };
        let last = self.rows(category).len().saturating_sub(1);
        let next = self
            .panel
            .selected(category)
            .saturating_add_signed(step)
            .min(last);
        self.panel.select(category, next);
        cx.notify();
    }

    /// Selects a row and opens its declaration; `browse` asks before dropping a draft.
    pub(super) fn pick_row(&mut self, category: Category, index: usize, cx: &mut Context<Self>) {
        let Some(found) = self
            .rows(category)
            .get(index)
            .map(|d| (d.identity.root.join(&d.identity.path), d.line))
        else {
            return;
        };
        self.panel.select(category, index);
        self.browse(found.0, Some(found.1), cx);
    }

    /// Tabs for the layout with several categories; none otherwise.
    pub(super) fn tab_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let PanelLayout::Tabs(tabs) = self.panel_layout() else {
            return None;
        };
        let current = self.current_category();
        Some(
            row()
                .flex_none()
                .gap(px(4.))
                .px(px(12.))
                .h(px(44.))
                .border_b_1()
                .border_color(rgb(LINE))
                .children(tabs.into_iter().map(|category| {
                    let active = current == Some(category);
                    let label = tab_label(category, self.tab_count(category));
                    div()
                        .id(SharedString::from(format!(
                            "tab-{}",
                            category_name(category)
                        )))
                        .px(px(10.))
                        .line_height(px(28.))
                        .text_size(px(12.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_color(rgb(if active { WHITE } else { MUTED }))
                        // Weight and underline mark the active tab besides its color.
                        .when(active, |el| {
                            el.font_weight(FontWeight::BOLD)
                                .bg(rgb(0x363636))
                                .border_b_2()
                                .border_color(rgb(WHITE))
                        })
                        .when(!active, |el| el.hover(|s| s.bg(rgb(SELECTED))))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_tab(category, cx)))
                        .child(label)
                })),
        )
    }

    fn provider_row(
        &self,
        category: Category,
        index: usize,
        declaration: &Declaration,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.panel.selected(category) == index;
        row()
            .id(("declaration", index))
            .gap(px(10.))
            .px(px(20.))
            .py(px(6.))
            .cursor_pointer()
            .when(selected, |el| el.bg(rgb(SELECTED)))
            .hover(|s| s.bg(rgb(SELECTED)))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_row(category, index, cx)))
            .child(div().w(px(10.)).child(if selected { "›" } else { "" }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(self.mono)
                    .text_color(rgb(WHITE))
                    .child(declaration.label.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(declaration.identity.provider.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .text_size(px(11.))
                    .child(relation_text(declaration.relation)),
            )
    }

    fn provider_body(&self, category: Category, cx: &mut Context<Self>) -> Div {
        let rows = self.rows(category);
        let empty = rows.is_empty();
        let failure = notice_line(&self.gathered, true).filter(|_| empty);
        let notice = notice_line(&self.gathered, !empty);
        let items: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, d)| self.provider_row(category, i, d, cx))
            .collect();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when_some(notice, |el, line| {
                el.child(
                    div()
                        .flex_none()
                        .px(px(20.))
                        .py(px(6.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .child(line),
                )
            })
            .when(!empty, |el| {
                el.child(
                    div()
                        .id("provider-rows")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(items),
                )
            })
            .when(empty, |el| {
                el.child(
                    div()
                        .p(px(20.))
                        .text_color(rgb(MUTED))
                        .child(failure.unwrap_or_else(|| {
                            tr(
                                "No hay declaraciones en este archivo.",
                                "No declarations in this file.",
                            )
                            .to_owned()
                        })),
                )
            })
    }

    /// The right pane for a provider category: tabs or a heading, then its list.
    pub(super) fn provider_pane(
        &self,
        category: Category,
        stacked: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .when(self.view == View::Both && !stacked, |el| {
                el.w(px(width)).flex_none()
            })
            .when(self.view == View::Both && stacked, |el| {
                el.h(relative(0.50)).border_t_1()
            })
            .when(self.view == View::Lean, |el| el.flex_1())
            .border_color(rgb(LINE))
            .bg(rgb(0x0d0d0d))
            .child(match self.tab_strip(cx) {
                Some(tabs) => tabs,
                None => {
                    self.heading_with(Icon::Theorem, category_name(category), String::new(), None)
                }
            })
            .child(self.provider_body(category, cx))
    }

    /// Whether the right pane (and the 1/2/3 view choice) is offered at all.
    pub(super) fn panel_offered(&self) -> bool {
        self.panel_layout() != PanelLayout::Editor
    }

    /// Asks the providers about the open file off the GPUI thread. An answer that arrives
    /// after another file, a save or another project began is dropped.
    pub(super) fn load_panel(&mut self, cx: &mut Context<Self>) {
        self.gather_epoch += 1;
        let epoch = self.gather_epoch;
        let ws = self.workspace;
        let providers = self.services.providers.clone();
        let Some(file) = self.editor.as_ref().map(|d| d.path.clone()) else {
            self.gathered = Gathered::default();
            return;
        };
        if providers.is_empty() {
            self.gathered = Gathered::default();
            return;
        }
        let file = match &self.root {
            Some(root) => file.strip_prefix(root).map_or(file.clone(), Path::to_owned),
            None => file,
        };
        let job = cx
            .background_executor()
            .spawn(async move { gather(&providers, &file) });
        cx.spawn(async move |this, cx| {
            let gathered = job.await;
            this.update(cx, |v, cx| {
                if ws != v.workspace || v.gather_epoch != epoch {
                    return;
                }
                v.gathered = gathered;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_active_category_leaves_only_the_editor() {
        let none = Gathered::default();
        assert_eq!(
            PanelLayout::of(&active_categories(false, &none)),
            PanelLayout::Editor
        );
    }

    #[test]
    fn lean_alone_shows_the_theorem_list_directly() {
        let none = Gathered::default();
        assert_eq!(
            PanelLayout::of(&active_categories(true, &none)),
            PanelLayout::List(Category::Theorems)
        );
    }
}
