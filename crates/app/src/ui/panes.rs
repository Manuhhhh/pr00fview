//! The source and contract panes share the same selected function index.
use super::{ReviewView, View, source_detail, style::*};
use gpui::{
    Context, Div, FontWeight, SharedString, StyledText, div, prelude::*, px, relative, rgb,
};
use proofview_core::domain::{
    standing::{ContractState, FunctionState},
    symbols::Theorem,
};
use std::path::Path;

fn filename(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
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

    fn read_only_source(&self, cx: &mut Context<Self>) -> Div {
        let count = self.lines.len();
        let gutter = px(18. + count.to_string().len().max(2) as f32 * 8.);
        let mut functions = self.review.linked.iter().enumerate().peekable();
        let code = self.lines.iter().enumerate().map(|(i, text)| {
            let line = i + 1;
            let index = functions
                .next_if(|(_, l)| l.function.line == line)
                .map(|(i, _)| i);
            let active = index == Some(self.selected);
            let mark = index.and_then(|i| self.states.functions.get(i).copied());
            div()
                .id(("line", i))
                .flex()
                .w_full()
                .pr(px(16.))
                .border_l_2()
                .border_color(if active { rgb(WHITE) } else { rgb(PAGE) })
                .when(active, |el| el.bg(rgb(SELECTED)).text_color(rgb(WHITE)))
                .when_some(index, |el, index| {
                    el.cursor_pointer()
                        .when(!active, |el| el.hover(|s| s.bg(rgb(PANEL))))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select(index, View::Lean, cx)),
                        )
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
                        .child(self.colored(text.clone(), self.line_styles.get(i))),
                )
        });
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
            .child(
                div()
                    .id("code")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.code)
                    .py(px(16.))
                    .font_family(self.mono)
                    .line_height(px(23.))
                    .children(code)
                    .when(count == 0, |el| {
                        el.child(div().px(px(20.)).child("Archivo vacío"))
                    }),
            )
    }

    pub(super) fn lean(&self, stacked: bool, cx: &mut Context<Self>) -> Div {
        let groups =
            self.review
                .linked
                .iter()
                .enumerate()
                .map(|(index, linked)| {
                    let active = index == self.selected;
                    let mark = self
                        .states
                        .functions
                        .get(index)
                        .copied()
                        .unwrap_or(FunctionState::NoContract);
                    div()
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
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select(index, View::Rust, cx)
                                }))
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
                                        .child(function_label(mark)),
                                ),
                        )
                        .children(linked.contracts.iter().enumerate().map(|(i, contract)| {
                            let state = self
                                .states
                                .contracts
                                .get(index)
                                .and_then(|c| c.get(i))
                                .cloned();
                            self.theorem(contract, state, index, i)
                        }))
                });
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
            .child(self.heading(Icon::Theorem, &self.lean_label(), "Contratos".into()))
            .child(
                div()
                    .id("contracts")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.contracts)
                    .children(groups)
                    .when(self.review.linked.is_empty(), |el| {
                        el.child(
                            div()
                                .p(px(20.))
                                .text_color(rgb(MUTED))
                                .child("No se encontraron funciones en Rust."),
                        )
                    }),
            )
    }

    fn theorem(
        &self,
        contract: &Theorem,
        state: Option<ContractState>,
        function: usize,
        index: usize,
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
                        .child(standing_label(state.standing)),
                )
            })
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
            .when(index > 0, |el| el.border_t_1().border_color(rgb(LINE)))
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
