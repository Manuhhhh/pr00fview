//! Theorem selection and structured, bilingual contract summaries.
use super::*;
use crate::ui::theme::ink;
use gpui::{StyledText, relative};
use std::ops::Range;

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub(super) enum Key {
    Linked {
        target: usize,
        function: usize,
        contract: usize,
    },
    Declaration(PathBuf, usize),
}

// Keys are independent of the filtered list position and the selected language.
#[derive(Default)]
pub(super) struct Selection(Option<Key>);

impl Selection {
    pub fn contains(&self, key: &Key) -> bool {
        self.0.as_ref() == Some(key)
    }

    fn select(&mut self, key: Key) -> bool {
        if self.contains(&key) {
            return false;
        }
        self.0 = Some(key);
        true
    }
}

fn section(label: &'static str, ty: Option<&str>, body: Div) -> Div {
    div()
        .flex()
        .items_start()
        .border_t_1()
        .border_color(rgb(ink::line()))
        .py(zpx(6.))
        .gap(zpx(8.))
        .child(
            div()
                .w(zpx(88.))
                .flex_none()
                .text_size(zpx(12.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                .when_some(ty, |el, ty| {
                    el.child(div().text_color(rgb(ink::muted())).child(ty.to_owned()))
                }),
        )
        .child(body.flex_1().min_w_0())
}

impl ReviewView {
    pub(super) fn activate_theorem(&mut self, key: &Key, position: usize, cx: &mut Context<Self>) {
        self.session.begin_open();
        if self.nav.catalog.preview.select(key.clone()) {
            self.remeasure_theorems();
        }
        match *key {
            Key::Linked { function, .. } => self.jump_to_function(function, cx),
            Key::Declaration(..) => self.follow_declaration(position, cx),
        }
        cx.notify();
    }

    // When moving from a Lean file to its Rust counterpart, the same theorem
    // is now displayed under its function instead of in the declaration list.
    pub(super) fn reveal_definition(
        &mut self,
        function: usize,
        contract: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.using_catalog()
            && let Some(target) = self.current
        {
            self.nav.catalog.preview.select(Key::Linked {
                target,
                function,
                contract,
            });
            self.select(function, View::Lean, cx);
        }
        self.jump_to_function(function, cx);
    }

    fn jump_to_function(&mut self, function: usize, cx: &mut Context<Self>) {
        let Some(linked) = self.review.linked.get(function) else {
            return;
        };
        self.selected = function;
        if !self.draft_modified(cx) {
            self.reveal_line(Some(linked.function.line), cx);
            return;
        }
        // Never use saved offsets against an edited buffer.
        let Some(draft) = &self.editor else { return };
        let text = draft.editor.read(cx).text().to_owned();
        let scan = self.services.functions;
        let name = linked.function.name.clone();
        let epoch = self.session.open_epoch();
        let job = cx.background_executor().spawn(async move {
            let mut matches = scan(&text).into_iter().filter(|f| f.name == name);
            let first = matches.next()?;
            matches.next().is_none().then_some(first.line)
        });
        cx.spawn(async move |this, cx| {
            if let Some(line) = job.await {
                this.update(cx, |v, cx| {
                    if v.session.open_epoch() == epoch {
                        v.reveal_line(Some(line), cx);
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    // Both views always render the entire statement. Only the preview depends
    // on selection. A repeated click keeps the same heights and scroll position.
    pub(super) fn theorem_row(
        &self,
        key: Key,
        position: usize,
        title: Div,
        body: Div,
        reading: Option<&Summary>,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected = self.nav.catalog.preview.contains(&key);
        let row = div()
            .id(SharedString::from(format!("theorem-{key:?}")))
            .w_full()
            .border_l_2()
            .border_color(if selected { rgb(ink::blue()) } else { rgba(0) })
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::hover_row())))
            .on_click(cx.listener(move |v, _, w, cx| {
                w.focus(&v.focus, cx);
                v.activate_theorem(&key, position, cx);
            }))
            .child(title.when(selected, |el| el.bg(rgb(ink::selected()))))
            .child(body.when(selected, |el| {
                el.child(match reading {
                    Some(summary) => self.summary(summary),
                    None => div()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(tr(
                            "Resumen no disponible para esta sintaxis.",
                            "No summary available for this syntax.",
                        )),
                })
            }));
        div().w_full().child(row)
    }

    fn summary(&self, summary: &Summary) -> Div {
        let lang = Language::current();
        let parts = summary.sections(lang);
        let text = summary.text(lang);
        let fragment = |range: &Range<usize>| {
            let styled = StyledText::new(text[range.clone()].to_owned());
            if self.colors {
                styled.with_highlights(variable_highlights(summary.variables(lang), range))
            } else {
                styled
            }
        };
        let panel = div()
            .flex()
            .flex_col()
            .min_w_0()
            .line_height(zpx(19.))
            .child(
                row()
                    .gap(zpx(10.))
                    .py(zpx(4.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(zpx(12.))
                            .text_color(rgb(ink::muted()))
                            .child(tr("Resumen", "Summary")),
                    )
                    .when_some(parts.call.as_ref(), |el, call| {
                        let name = &text[call.clone()];
                        el.child(
                            div()
                                .min_w_0()
                                .font_family(self.mono)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ink::white()))
                                .child(name.split_whitespace().next().unwrap_or(name).to_owned()),
                        )
                    }),
            );
        let common_type = parts
            .parameters
            .first()
            .map(|p| p.ty.as_str())
            .filter(|ty| parts.parameters.iter().all(|p| p.ty == *ty));
        let formulas = |ranges: &[Range<usize>]| {
            div()
                .flex()
                .flex_col()
                .gap(zpx(2.))
                .font_family(self.mono)
                .children(ranges.iter().map(|range| div().child(fragment(range))))
        };
        panel
            .when_some(parts.description, |el, sentence| {
                el.child(div().pt(zpx(2.)).pb(zpx(7.)).child(sentence))
            })
            .when(parts.description.is_none(), |el| {
                el.when_some(parts.call.as_ref(), |el, range| {
                    el.child(section(
                        tr("Llamada", "Call"),
                        None,
                        formulas(std::slice::from_ref(range)),
                    ))
                })
            })
            .when(!parts.parameters.is_empty(), |el| {
                let parameters =
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_y(zpx(2.))
                        .children(parts.parameters.iter().map(|param| {
                            row()
                                .flex_basis(relative(0.5))
                                .min_w(zpx(146.))
                                .flex_grow(1.)
                                .gap(zpx(6.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .font_family(self.mono)
                                        .child(fragment(&param.name)),
                                )
                                .when_some(param.role, |el, role| {
                                    el.child(
                                        div()
                                            .min_w_0()
                                            .text_size(zpx(12.))
                                            .text_color(rgb(ink::muted()))
                                            .child(role),
                                    )
                                })
                                .when(common_type.is_none(), |el| {
                                    el.child(
                                        div()
                                            .text_color(rgb(ink::muted()))
                                            .text_size(zpx(12.))
                                            .child(param.ty.clone()),
                                    )
                                })
                        }));
                el.child(section(
                    tr("Parámetros", "Parameters"),
                    common_type,
                    parameters,
                ))
            })
            .when(!parts.requirements.is_empty(), |el| {
                el.child(section(
                    tr("Requiere", "Requires"),
                    None,
                    formulas(&parts.requirements),
                ))
            })
            .when_some(parts.returns.as_ref(), |el, range| {
                el.child(section(
                    tr("Devuelve", "Returns"),
                    None,
                    div()
                        .rounded(zpx(4.))
                        .bg(rgb(ink::selected()))
                        .px(zpx(9.))
                        .py(zpx(5.))
                        .font_family(self.mono)
                        .text_color(rgb(ink::white()))
                        .child(fragment(range)),
                ))
            })
            .when(!parts.guarantees.is_empty(), |el| {
                el.child(section(
                    tr("Garantiza", "Ensures"),
                    None,
                    formulas(&parts.guarantees),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_last_clicked_theorem_has_a_preview_even_after_repeat_clicks() {
        let mut selection = Selection::default();
        let a = Key::Declaration("A.lean".into(), 12);
        let b = Key::Declaration("B.lean".into(), 12);
        assert!(!selection.contains(&a));
        selection.select(a.clone());
        assert!(selection.contains(&a));
        assert!(!selection.contains(&b));
        assert!(selection.select(b.clone()));
        assert!(!selection.contains(&a) && selection.contains(&b));
        assert!(!selection.select(b.clone()));
        assert!(!selection.contains(&a) && selection.contains(&b));
        let c = Key::Linked {
            target: 0,
            function: 0,
            contract: 1,
        };
        let d = Key::Linked {
            target: 0,
            function: 0,
            contract: 2,
        };
        selection.select(c.clone());
        selection.select(d.clone());
        selection.select(d.clone());
        assert!(!selection.contains(&c) && selection.contains(&d));
    }
}
