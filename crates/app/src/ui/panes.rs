//! The source and contract panes share the same selected function index.
use super::{
    EMPTY_FILTERED, ReviewView, StatementFilter, StatementsView, View, filter_label,
    may_accept_one, may_revoke, offers_accept, offers_revoke, source_detail, style::*,
    theorem_shown,
};
use gpui::{
    Context, Div, FontWeight, Pixels, SharedString, Stateful, StyledText, div, list, prelude::*,
    px, relative, rgb, uniform_list,
};
use proofview_core::domain::{
    standing::{ContractState, FunctionState},
    symbols::Theorem,
};
use std::{ops::Range, path::Path};

fn filename(path: &str) -> &str {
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
    fn colored(&self, text: SharedString, styles: Option<&Highlights>) -> StyledText {
        let styles = styles.filter(|_| self.colors).cloned().unwrap_or_default();
        StyledText::new(text).with_highlights(styles)
    }

    fn heading(&self, glyph: Icon, path: &str, detail: String) -> Div {
        row()
            .flex_none()
            .h(px(44.))
            .gap(px(12.))
            .px(px(20.))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(icon(glyph, TEXT))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(WHITE))
                    .font_family(self.mono)
                    .child(filename(path).to_owned()),
            )
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .text_size(px(12.))
                    .child(detail),
            )
    }

    /// The source pane, or the editable draft in its place.
    pub(super) fn source(&self, cx: &mut Context<Self>) -> Div {
        match self.editor.as_ref().filter(|_| self.editing) {
            Some(draft) => self.draft_pane(draft, cx),
            None => self.read_only_source(cx),
        }
    }

    fn draft_pane(&self, draft: &super::Draft, cx: &mut Context<Self>) -> Div {
        let editor = draft.editor.read(cx);
        let detail = source_detail(editor.line_count(), editor.modified());
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .child(self.heading(Icon::Source, &self.rust_label(), detail))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .py(px(16.))
                    .px(px(20.))
                    .font_family(self.mono)
                    .line_height(px(23.))
                    .child(draft.editor.clone()),
            )
    }

    /// One read-only source row; `i` is the zero-based line.
    fn source_row(&self, i: usize, gutter: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        let line = i + 1;
        let index = self.function_at.get(i).copied().flatten();
        let active = index == Some(self.selected);
        let mark = index.and_then(|i| self.states.functions.get(i).copied());
        div()
            .id(("line", i))
            .flex()
            .w_full()
            .h(px(23.))
            .pr(px(16.))
            .border_l_2()
            .border_color(if active { rgb(WHITE) } else { rgb(PAGE) })
            .when(active, |el| el.bg(rgb(SELECTED)).text_color(rgb(WHITE)))
            .when_some(index, |el, index| {
                el.cursor_pointer()
                    .when(!active, |el| el.hover(|s| s.bg(rgb(PANEL))))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(index, View::Lean, cx)))
            })
            .child(
                div()
                    .flex_none()
                    .w(gutter)
                    .text_right()
                    .text_size(px(12.))
                    .text_color(rgb(if active { WHITE } else { MUTED }))
                    .child(line.to_string()),
            )
            .child(
                row()
                    .flex_none()
                    .justify_center()
                    .w(px(32.))
                    .h(px(23.))
                    .children(mark.map(marker)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(self.colored(self.lines[i].clone(), self.line_styles.get(i))),
            )
    }

    fn read_only_source(&self, cx: &mut Context<Self>) -> Div {
        let count = self.lines.len();
        let gutter = px(18. + count.to_string().len().max(2) as f32 * 8.);
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .py(px(16.))
            .font_family(self.mono)
            .line_height(px(23.));
        let body = if count == 0 {
            body.child(div().px(px(20.)).child("Archivo vacío"))
        } else {
            body.child(
                uniform_list(
                    "code",
                    count,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter(|&i| i < this.lines.len())
                            .map(|i| this.source_row(i, gutter, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(self.code.clone())
                .flex_1()
                .min_h_0(),
            )
        };
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .child(
                self.heading(
                    Icon::Source,
                    &self.rust_label(),
                    source_detail(
                        count,
                        self.editor
                            .as_ref()
                            .is_some_and(|d| d.editor.read(cx).modified()),
                    ),
                ),
            )
            .child(body)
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
            .border_color(rgb(LINE))
            .child(
                row()
                    .id(("function", index))
                    .px(px(20.))
                    .py(px(11.))
                    .gap(px(10.))
                    .cursor_pointer()
                    .bg(rgb(PANEL))
                    .when(active, |el| el.bg(rgb(SELECTED)))
                    .when(!active, |el| el.hover(|s| s.bg(rgb(0x191919))))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(index, View::Rust, cx)))
                    .child(
                        div()
                            .font_family(self.mono)
                            .text_color(rgb(MUTED))
                            .child("fn"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(self.mono)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(WHITE))
                            .child(linked.function.name.clone()),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .text_size(px(12.))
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
                    .filter(|(_, contract)| {
                        theorem_shown(self.filtered, self.statements.state_of(&contract.name))
                    })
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

    pub(super) fn lean(&self, stacked: bool, cx: &mut Context<Self>) -> Div {
        let body = if self.review.linked.is_empty() {
            div().flex_1().min_h_0().child(
                div()
                    .p(px(20.))
                    .text_color(rgb(MUTED))
                    .child("No se encontraron funciones en Rust."),
            )
        } else if self.visible.is_empty() {
            // Only reachable with the filter on: nothing is pending.
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.))
                .text_color(rgb(MUTED))
                .child(EMPTY_FILTERED)
        } else {
            div().flex_1().min_h_0().child(
                list(
                    self.contracts.clone(),
                    cx.processor(
                        |this, position: usize, _, cx| match this.visible.get(position) {
                            Some(&index) if index < this.review.linked.len() => {
                                this.group(index, cx).into_any_element()
                            }
                            _ => div().into_any_element(),
                        },
                    ),
                )
                .size_full(),
            )
        };
        let detail = match self.statements.heading_note() {
            Some(note) => format!("Contratos · {note}"),
            None => "Contratos".into(),
        };
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .when(self.view == View::Both && !stacked, |el| {
                el.w(relative(0.48)).border_l_1()
            })
            .when(self.view == View::Both && stacked, |el| {
                el.h(relative(0.50)).border_t_1()
            })
            .when(self.view == View::Lean, |el| el.flex_1())
            .border_color(rgb(LINE))
            .bg(rgb(0x0d0d0d))
            .child(self.heading(Icon::Theorem, &self.lean_label(), detail))
            .child(self.filter_selector(cx))
            .when_some(self.statements.removed_note(), |el, removed| {
                el.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px(px(20.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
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
                                .gap(px(8.))
                                .child(
                                    small_button(
                                        SharedString::from(format!("accept-one-{name}")),
                                        "Aceptar".into(),
                                        enabled,
                                    )
                                    .when(enabled, |el| {
                                        el.on_click(cx.listener(move |this, _, _, cx| {
                                            this.start_accept_one(target.clone(), cx)
                                        }))
                                    }),
                                )
                                .child(div().min_w_0().truncate().child(name))
                        })),
                )
            })
            .child(body)
    }

    /// «Todos | Pendientes» under the Lean heading. Enabled only with a ready check; otherwise
    /// the list shows everything.
    fn filter_selector(&self, cx: &mut Context<Self>) -> Div {
        let enabled = matches!(self.statements, StatementsView::Ready(_));
        row()
            .flex_none()
            .px(px(20.))
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .flex_none()
                    .p(px(2.))
                    .rounded(px(6.))
                    .bg(rgb(0x171717))
                    .children(
                        [StatementFilter::All, StatementFilter::Pending].map(|filter| {
                            let selected = filter == self.statement_filter;
                            div()
                                .id(SharedString::from(format!(
                                    "filter-{}",
                                    filter_label(filter)
                                )))
                                .px(px(10.))
                                .line_height(px(20.))
                                .rounded(px(4.))
                                .text_size(px(11.))
                                .text_color(rgb(if !enabled {
                                    0x606060
                                } else if selected {
                                    WHITE
                                } else {
                                    MUTED
                                }))
                                .when(selected, |el| el.bg(rgb(0x363636)))
                                .when(enabled, |el| {
                                    el.cursor_pointer()
                                        .when(!selected, |el| {
                                            el.hover(|s| s.bg(rgb(SELECTED)).text_color(rgb(WHITE)))
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_statement_filter(filter, cx)
                                        }))
                                })
                                .child(filter_label(filter))
                        }),
                    ),
            )
    }

    /// «Aceptar» for one theorem or disappeared name. Enabled state is read at render time.
    fn accept_one_button(&self, name: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = may_accept_one(self.root.is_some(), &self.statements, self.activity, name);
        let target = name.to_string();
        small_button(
            SharedString::from(format!("accept-one-{name}")),
            "Aceptar".into(),
            enabled,
        )
        .when(enabled, |el| {
            el.on_click(
                cx.listener(move |this, _, _, cx| this.start_accept_one(target.clone(), cx)),
            )
        })
    }

    /// «Quitar» for one theorem with an entry in the baseline. Enabled state is read at render time.
    fn revoke_button(&self, name: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = may_revoke(self.root.is_some(), &self.statements, self.activity, name);
        let target = name.to_string();
        small_button(
            SharedString::from(format!("revoke-one-{name}")),
            "Quitar".into(),
            enabled,
        )
        .when(enabled, |el| {
            el.on_click(cx.listener(move |this, _, _, cx| this.start_revoke(target.clone(), cx)))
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
        let name = div()
            .flex_1()
            .min_w_0()
            .font_family(self.mono)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(WHITE))
            .child(contract.name.clone());
        let label = row()
            .gap(px(10.))
            .child(name)
            .when_some(state.as_ref(), |el, state| {
                el.child(
                    row()
                        .gap(px(6.))
                        .text_size(px(12.))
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
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(format!("L{}", contract.line)),
            );

        div()
            .mx(px(20.))
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(!first, |el| el.border_t_1().border_color(rgb(LINE)))
            .child(label)
            .when_some(state.filter(|s| !s.detail.is_empty()), |el, state| {
                el.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child(state.detail),
                )
            })
            .child(
                div().font_family(self.mono).line_height(px(22.)).child(
                    self.colored(
                        contract.statement.clone().into(),
                        self.statement_styles
                            .get(function)
                            .and_then(|c| c.get(index)),
                    ),
                ),
            )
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
