//! The source and contract panes share the same selected function index.
use super::settings::zpx;
use super::{
    EMPTY_FILTERED, Field, ReviewView, StatementFilter, StatementsView, View, editor::Mark,
    filter_label, localize, may_accept_one, may_revoke, offers_accept, offers_revoke, scrollbar,
    style::*, tr, unread_text,
};
use crate::ui::theme::ink;
use crate::ui::theme::{self, Face};
use gpui::{
    Context, Div, FontWeight, SharedString, StyledText, div, list, prelude::*, px, relative, rgb,
};
use pr00fview_core::application::review::UnreadLean;
use pr00fview_core::domain::{
    standing::{ContractState, FunctionState},
    symbols::Theorem,
};
use std::path::Path;

pub(super) fn filename(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

/// Function index starting on each of `count` source lines (line `n` is index `n - 1`).
/// Lines outside the file are ignored; if two functions share a line, the first wins.
pub(super) fn function_at_line(
    count: usize,
    lines: impl IntoIterator<Item = usize>,
) -> Vec<Option<usize>> {
    let mut at = vec![None; count];
    for (function, line) in lines.into_iter().enumerate() {
        if let Some(slot) = line.checked_sub(1).and_then(|i| at.get_mut(i))
            && slot.is_none()
        {
            *slot = Some(function);
        }
    }
    at
}

impl ReviewView {
    /// `text` with its precomputed highlights, or plain when color is off.
    pub(super) fn colored(&self, text: SharedString, styles: Option<&Highlights>) -> StyledText {
        let styles = styles.filter(|_| self.colors).cloned().unwrap_or_default();
        // Judged against the lightest background of a theorem row.
        StyledText::new(text).with_highlights(theme::recolored_on(styles, ink::selected()))
    }

    /// A pane heading with optional actions after the detail, at its right edge.
    pub(super) fn heading_with(
        &self,
        glyph: Icon,
        path: &str,
        detail: String,
        actions: Option<Div>,
    ) -> Div {
        row()
            .flex_none()
            .h(zpx(44.))
            .gap(zpx(8.))
            .px(zpx(12.))
            .bg(rgb(ink::panel()))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(icon(glyph, ink::text()))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .line_height(zpx(17.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ink::white()))
                            .font_family(self.mono)
                            .child(filename(path).to_owned()),
                    )
                    .when(!detail.is_empty(), |el| {
                        el.child(
                            div()
                                .truncate()
                                .text_color(rgb(ink::muted()))
                                .text_size(zpx(11.))
                                .child(detail.clone()),
                        )
                    }),
            )
            .child(div().flex_1())
            .children(actions)
    }

    /// The source pane: the editor of the open file.
    pub(super) fn source(&self, cx: &mut Context<Self>) -> Div {
        match &self.editor {
            Some(draft) => self.draft_pane(draft, cx),
            None => div().flex_1().min_w_0(),
        }
    }

    /// What the gutter shows per line: the state of the function starting there. Present only
    /// where there are contracts and while the draft still lines up with the review.
    fn marks(&self, modified: bool) -> Vec<Option<Mark>> {
        if modified || !self.contracts_shown() {
            return Vec::new();
        }
        self.function_at
            .iter()
            .map(|at| {
                let index = (*at)?;
                let state = *self.states.functions.get(index)?;
                Some(Mark {
                    glyph: match state {
                        FunctionState::NoContract => "○",
                        FunctionState::Contracts(standing) => glyph_text(standing),
                    },
                    color: function_state_color(state),
                    active: index == self.selected,
                    function: Some(index),
                })
            })
            .collect()
    }

    /// What concerns the file on screen: coverage, length and its actions.
    pub(super) fn file_actions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let draft = self.editor.as_ref()?;
        let modified = draft.editor.read(cx).modified();
        let lintable = !modified && self.lintable(&draft.path);
        // With nothing to say, its padding would still draw an empty box beside the bar.
        if !lintable && !self.contracts_shown() {
            return None;
        }
        let coverage = self.contracts_shown().then(|| {
            row()
                .gap(zpx(6.))
                .font_family(self.mono)
                .text_size(zpx(11.))
                .children(
                    super::coverage_parts(&self.states.coverage())
                        .map(|(label, color)| div().text_color(rgb(color)).child(label)),
                )
        });
        Some(row().gap(zpx(8.)).children(coverage).when(lintable, |el| {
            el.child(
                small_button("lint", "Lint".into(), true)
                    .on_click(cx.listener(|v, _, _, cx| v.lint_open(cx))),
            )
        }))
    }

    fn draft_pane(&self, draft: &super::Draft, cx: &mut Context<Self>) -> Div {
        let modified = draft.editor.read(cx).modified();
        let mut marks = self.marks(modified);
        self.lint_marks(draft, cx, &mut marks);
        self.lsp_marks(draft, cx, &mut marks);
        let squiggles = self.lsp_squiggles(draft, cx);
        let colored = self.colors;
        // Set before the editor renders in this same frame; no repaint of its own is needed.
        let covered = self.env_covered(&draft.path);
        let project = self.nav.searched(cx).to_owned();
        let find = self.find.open.then(|| self.find.query.read(cx).text());
        let find = find.unwrap_or_default().to_owned();
        draft.editor.update(cx, |editor, _| {
            editor.set_view(marks, colored);
            editor.set_covered(covered);
            editor.set_squiggles(squiggles);
            editor.set_searches([&project, &find]);
            editor.set_diff(None);
        });
        let reading = self.markdown_shown();
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .when(self.find.open && !reading, |el| el.child(self.find_bar(cx)))
            .child(if reading {
                self.markdown_page(cx)
            } else {
                self.text_surface(ink::page(), div().flex_1().min_h_0())
                    .py(zpx(16.))
                    .font_family(theme::family(Face::Text, self.mono))
                    .text_size(zpx(theme::text_size(13.)))
                    .line_height(zpx(theme::text_line(23.)))
                    .child(draft.editor.clone())
            })
            .children(self.lint_panel(draft, cx))
            .children(self.lsp_panel(draft))
    }

    /// One function with its contracts, read at render time.
    fn group(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let linked = &self.review.linked[index];
        let active = index == self.selected;
        let mark = self
            .states
            .functions
            .get(index)
            .copied()
            .unwrap_or(FunctionState::NoContract);
        div()
            .w_full()
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                row()
                    .id(("function", index))
                    .px(zpx(20.))
                    .py(zpx(11.))
                    .gap(zpx(10.))
                    .cursor_pointer()
                    .bg(rgb(ink::panel()))
                    .when(active, |el| el.bg(rgb(ink::selected())))
                    .when(!active, |el| el.hover(|s| s.bg(rgb(ink::hover_faint()))))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(index, View::Rust, cx)))
                    .child(
                        div()
                            .font_family(self.mono)
                            .text_color(rgb(ink::muted()))
                            .child("fn"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(self.mono)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ink::white()))
                            .child(linked.function.name.clone()),
                    )
                    .child(
                        row()
                            .gap(zpx(8.))
                            .text_size(zpx(12.))
                            .child(marker(mark))
                            .child(
                                div()
                                    .text_color(rgb(function_state_color(mark)))
                                    .child(function_label(mark)),
                            ),
                    ),
            )
            // Under the filter only the pending theorems are listed; the header above keeps the
            // function's real state. `i` stays the contract's own index for its highlights.
            .children(
                linked
                    .contracts
                    .iter()
                    .enumerate()
                    .filter(|(_, contract)| self.matches_theorem(contract))
                    .enumerate()
                    .map(|(shown, (i, contract))| {
                        let state = self
                            .states
                            .contracts
                            .get(index)
                            .and_then(|c| c.get(i))
                            .cloned();
                        self.theorem(contract, state, index, i, shown == 0, cx)
                    }),
            )
    }

    pub(super) fn lean(&self, stacked: bool, width: f32, cx: &mut Context<Self>) -> Div {
        if let Some(category) = self.provider_tab() {
            return self.provider_pane(category, stacked, width, cx);
        }
        let body = if self.using_catalog() {
            self.catalog_body(cx)
        } else if self.review.linked.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .child(div().p(zpx(20.)).text_color(rgb(ink::muted())).child(tr(
                    "No se encontraron funciones en Rust.",
                    "No Rust functions found.",
                )))
        } else if self.visible.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .p(zpx(20.))
                .text_color(rgb(ink::muted()))
                .child(if self.nav.theorem_query.is_empty() {
                    tr(EMPTY_FILTERED, "Nothing pending acceptance")
                } else {
                    tr("No hay teoremas que coincidan.", "No matching theorems.")
                })
        } else {
            let bar = scrollbar::scrollbar(
                "contracts-bar",
                scrollbar::Scrolled::List(self.contracts.clone()),
            );
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    list(
                        self.contracts.clone(),
                        cx.processor(|this, position: usize, _, cx| {
                            match this.visible.get(position) {
                                Some(&index) if index < this.review.linked.len() => {
                                    this.group(index, cx).into_any_element()
                                }
                                _ => div().into_any_element(),
                            }
                        }),
                    )
                    .size_full(),
                )
                .child(bar)
        };
        let label = self.lean_label();
        let detail = match self.statements.heading_note() {
            Some(note) => localize!("Contratos · {note}", "Contracts · {note}"),
            None => tr("Contratos", "Contracts").into(),
        };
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
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::card()))
            .children(self.tab_strip(cx))
            .child(self.heading_with(
                Icon::Theorem,
                if self.nav.catalog.all {
                    tr("Teoremas", "Theorems")
                } else if self.using_catalog() {
                    tr("Enunciados", "Statements")
                } else {
                    &label
                },
                if self.using_catalog() {
                    String::new()
                } else {
                    detail
                },
                Some(self.theorem_tools(cx)),
            ))
            .child(self.filter_selector(cx))
            .when(!self.unread().is_empty(), |el| {
                el.child(self.unread_block())
            })
            .when_some(
                self.statements
                    .unconfirmed_note()
                    .filter(|_| !self.using_catalog()),
                |el, note| {
                    el.child(
                        div()
                            .flex_none()
                            .px(zpx(20.))
                            .py(zpx(8.))
                            .border_b_1()
                            .border_color(rgb(ink::line()))
                            .text_size(zpx(12.))
                            .text_color(rgb(ink::muted()))
                            .font_family(self.mono)
                            .child(note),
                    )
                },
            )
            .when_some(
                self.statements
                    .removed_note()
                    .filter(|_| !self.using_catalog()),
                |el, removed| {
                    el.child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(zpx(6.))
                            .px(zpx(20.))
                            .py(zpx(8.))
                            .border_b_1()
                            .border_color(rgb(ink::line()))
                            .text_size(zpx(12.))
                            .text_color(rgb(ink::muted()))
                            .font_family(self.mono)
                            .child(div().truncate().child(removed))
                            .children(self.statements.removed_offered().into_iter().map(|name| {
                                let enabled = may_accept_one(
                                    self.root.is_some(),
                                    &self.statements,
                                    self.activity,
                                    &name,
                                );
                                let target = name.clone();
                                row()
                                    .gap(zpx(8.))
                                    .child(
                                        small_button(
                                            SharedString::from(format!("accept-one-{name}")),
                                            tr("Aceptar", "Accept").into(),
                                            enabled,
                                        )
                                        .when(
                                            enabled,
                                            |el| {
                                                el.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.start_accept_one(target.clone(), cx)
                                                }))
                                            },
                                        ),
                                    )
                                    .child(div().min_w_0().truncate().child(name))
                            })),
                    )
                },
            )
            .child(body)
    }

    /// The gaps of whichever list is on show.
    fn unread(&self) -> &[UnreadLean] {
        if self.using_catalog() {
            &self.nav.catalog.unread
        } else {
            &self.review.unread
        }
    }

    /// What the Lean files hold that the list leaves out. All of it can be scrolled to.
    fn unread_block(&self) -> impl IntoElement {
        let unread = self.unread();
        let stopped = unread.iter().any(|gap| gap.stops);
        div()
            .id("lean-unread")
            .flex_none()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .max_h(zpx(120.))
            .overflow_y_scroll()
            .px(zpx(20.))
            .py(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .text_size(zpx(12.))
            .text_color(rgb(ink::muted()))
            .font_family(self.mono)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(ink::white()))
                    .child(if stopped {
                        tr("Lista incompleta", "Incomplete list")
                    } else {
                        tr("Sin listar", "Not listed")
                    }),
            )
            .children(
                unread
                    .iter()
                    // Where reading stopped goes first.
                    .filter(|gap| gap.stops)
                    .chain(unread.iter().filter(|gap| !gap.stops))
                    .map(|gap| div().child(unread_text(gap, self.root.as_deref()))),
            )
    }

    /// «Todos | Pendientes» under the Lean heading. Enabled only with a ready check; otherwise
    /// the list shows everything.
    fn filter_selector(&self, cx: &mut Context<Self>) -> Div {
        let enabled = matches!(self.statements, StatementsView::Ready(_));
        row()
            .flex_none()
            .px(zpx(12.))
            .py(zpx(6.))
            .gap(zpx(8.))
            .child(self.search_box(Field::Theorems, tr("Buscar teoremas", "Find theorems"), cx))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .when(!self.using_catalog(), |el| {
                el.child(
                    row()
                        .flex_none()
                        .p(zpx(2.))
                        .rounded(zpx(6.))
                        .bg(rgb(ink::segments()))
                        .children(
                            [StatementFilter::All, StatementFilter::Pending].map(|filter| {
                                let selected = filter == self.statement_filter;
                                div()
                                    .id(SharedString::from(format!(
                                        "filter-{}",
                                        filter_label(filter)
                                    )))
                                    .px(zpx(10.))
                                    .line_height(zpx(20.))
                                    .rounded(zpx(4.))
                                    .text_size(zpx(11.))
                                    .text_color(rgb(if !enabled {
                                        ink::disabled()
                                    } else if selected {
                                        ink::white()
                                    } else {
                                        ink::muted()
                                    }))
                                    .when(selected, |el| el.bg(rgb(ink::active())))
                                    .when(enabled, |el| {
                                        el.cursor_pointer()
                                            .when(!selected, |el| {
                                                el.hover(|s| {
                                                    s.bg(rgb(ink::selected()))
                                                        .text_color(rgb(ink::white()))
                                                })
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_statement_filter(filter, cx)
                                            }))
                                    })
                                    .child(filter_label(filter))
                            }),
                        ),
                )
            })
    }

    /// «Aceptar» for one theorem or disappeared name. Enabled state is read at render time.
    fn accept_one_button(&self, name: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = may_accept_one(self.root.is_some(), &self.statements, self.activity, name);
        let target = name.to_string();
        small_button(
            SharedString::from(format!("accept-one-{name}")),
            tr("Aceptar", "Accept").into(),
            enabled,
        )
        .when(enabled, |el| {
            el.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.start_accept_one(target.clone(), cx);
            }))
        })
    }

    /// «Quitar» for one theorem with an entry in the baseline. Enabled state is read at render time.
    fn revoke_button(&self, name: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = may_revoke(self.root.is_some(), &self.statements, self.activity, name);
        let target = name.to_string();
        small_button(
            SharedString::from(format!("revoke-one-{name}")),
            tr("Quitar", "Remove").into(),
            enabled,
        )
        .when(enabled, |el| {
            el.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.start_revoke(target.clone(), cx);
            }))
        })
    }

    fn theorem(
        &self,
        contract: &Theorem,
        state: Option<ContractState>,
        function: usize,
        index: usize,
        first: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = super::summary::Key::Linked {
            target: self.current.unwrap_or_default(),
            function,
            contract: index,
        };
        let title = row()
            .px(zpx(14.))
            .py(zpx(8.))
            .gap(zpx(7.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(self.mono)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(ink::white()))
                    .child(contract.name.clone()),
            )
            .child(
                div()
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(format!("L{}", contract.line)),
            );
        let label = row()
            .flex_wrap()
            .gap_x(zpx(10.))
            .gap_y(zpx(5.))
            .when_some(state.as_ref(), |el, state| {
                el.child(
                    row()
                        .gap(zpx(6.))
                        .text_size(zpx(12.))
                        .child(standing_marker(state.standing))
                        .child(
                            div()
                                .text_color(rgb(standing_color(state.standing)))
                                .child(standing_label(state.standing)),
                        ),
                )
            })
            .when_some(self.statements.state_of(&contract.name), |el, state| {
                el.child(statement_badge(state))
            })
            .when(
                self.statements
                    .state_of(&contract.name)
                    .is_some_and(offers_accept),
                |el| el.child(self.accept_one_button(&contract.name, cx)),
            )
            .when(
                self.statements
                    .state_of(&contract.name)
                    .is_some_and(offers_revoke),
                |el| el.child(self.revoke_button(&contract.name, cx)),
            );

        let body = div()
            .mx(zpx(14.))
            .pt(zpx(4.))
            .pb(zpx(12.))
            .flex()
            .flex_col()
            .gap(zpx(6.))
            .child(label)
            .when_some(state.filter(|s| !s.detail.is_empty()), |el, state| {
                el.child(
                    div()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(state.detail),
                )
            })
            .child(
                div()
                    .font_family(theme::family(Face::Text, self.mono))
                    .text_size(zpx(theme::text_size(13.)))
                    .line_height(zpx(theme::text_line(21.)))
                    .child(
                        self.colored(
                            contract.statement.clone().into(),
                            self.statement_styles
                                .get(function)
                                .and_then(|c| c.get(index)),
                        ),
                    ),
            );
        let reading = self
            .readings
            .get(function)
            .and_then(|row| row.get(index))
            .and_then(Option::as_ref);
        self.theorem_row(key, function, title, body, reading, cx)
            .when(!first, |el| el.border_t_1().border_color(rgb(ink::line())))
    }
}

#[cfg(test)]
mod tests {
    use super::function_at_line;

    #[test]
    fn functions_map_to_their_exact_lines_only() {
        assert_eq!(
            function_at_line(5, [2, 4]),
            [None, Some(0), None, Some(1), None]
        );
        assert_eq!(function_at_line(2, [0, 3]), [None, None]);
        assert!(function_at_line(0, [1]).is_empty());
        assert!(function_at_line(0, []).is_empty());
    }
}
