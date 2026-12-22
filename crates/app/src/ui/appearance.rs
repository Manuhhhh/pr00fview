//! The fonts of Settings: choosing them, applying them at once, and saying when one is gone.
use super::settings::{remeasure, zpx};
use super::style::*;
use super::theme::{self, ACTIVE, Face, MAX_LEADING, MAX_SIZE, MIN_LEADING, MIN_SIZE, Typeface};
use super::{Context, ReviewView, localize, tr};
use gpui::{Div, FontWeight, Stateful, TextSystem, div, font, prelude::*, px, rgb};
use std::cell::Cell;

/// The list of installed fonts open under one face, and the last family it refused.
pub(super) struct FontList {
    pub(super) face: Face,
    pub(super) refused: Option<String>,
}

thread_local! {
    /// The warning about a font that is gone was read.
    static DISMISSED: Cell<bool> = const { Cell::new(false) };
}

/// Both faces draw on a fixed grid of cells, which only a monospace font fills.
fn is_monospace(text: &TextSystem, family: &str) -> bool {
    let id = text.resolve_font(&font(family.to_owned()));
    let width = |c| text.advance(id, px(100.), c).map(|a| f32::from(a.width));
    match (width('i'), width('m')) {
        (Ok(narrow), Ok(wide)) => (narrow - wide).abs() < 0.5,
        _ => false,
    }
}

/// The installed families to offer, those named like monospace fonts first.
fn offered(mut families: Vec<String>) -> Vec<String> {
    const HINTS: [&str; 6] = ["mono", "code", "courier", "consol", "hack", "iosevka"];
    families.retain(|name| !name.starts_with('.'));
    families.sort_by_cached_key(|name| {
        let lower = name.to_lowercase();
        (!HINTS.iter().any(|hint| lower.contains(hint)), lower)
    });
    families.dedup();
    families
}

fn missing_text(family: &str) -> String {
    localize!(
        "La fuente «{family}» no está instalada; se usa la predeterminada.",
        "The font “{family}” is not installed; the default is used."
    )
}

fn setting(label: &'static str) -> Div {
    row()
        .flex_wrap()
        .gap(zpx(8.))
        .child(div().flex_1().child(label))
}

impl ReviewView {
    /// Applies a change to one face to everything on screen and stores it.
    pub(super) fn change_typeface(
        &mut self,
        face: Face,
        change: impl FnOnce(&mut Typeface),
        cx: &mut Context<Self>,
    ) {
        let before = theme::current();
        let mut after = before.clone();
        change(after.face_mut(face));
        if after == before {
            return;
        }
        let line = theme::text_line(1.);
        theme::set(after);
        // Positions kept in real pixels follow the new row height.
        let ratio = theme::text_line(1.) / line;
        if ratio != 1. {
            if let Some(draft) = &self.editor {
                draft.editor.update(cx, |e, _| e.rescale(ratio));
            }
            self.nav.rescale(ratio);
        }
        self.remeasure_theorems();
        for list in self.nav.lists().chain([self.terminals.diff.list()]) {
            remeasure(list);
        }
        self.persist(theme::APPEARANCE, theme::current().to_stored(), cx);
    }

    fn choose_family(&mut self, face: Face, family: Option<String>, cx: &mut Context<Self>) {
        let refused = family
            .clone()
            .filter(|family| !is_monospace(cx.text_system(), family));
        if refused.is_none() {
            self.nav.font_list = None;
            self.change_typeface(face, |t| t.family = family, cx);
        } else {
            self.nav.font_list = Some(FontList { face, refused });
        }
        cx.notify();
    }

    fn toggle_fonts(&mut self, face: Face, cx: &mut Context<Self>) {
        let open = self.nav.font_list.as_ref().is_some_and(|l| l.face == face);
        self.nav.font_list = (!open).then_some(FontList {
            face,
            refused: None,
        });
        cx.notify();
    }

    pub(super) fn font_settings(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(zpx(20.))
            .child(self.face_settings(Face::Text, tr("Fuente del texto", "Text font"), cx))
            .child(self.face_settings(
                Face::Terminal,
                tr("Fuente de la terminal", "Terminal font"),
                cx,
            ))
    }

    fn face_settings(&self, face: Face, title: &'static str, cx: &mut Context<Self>) -> Div {
        let chosen = theme::current().face(face).clone();
        let default = match face {
            Face::Text => Typeface::TEXT,
            Face::Terminal => Typeface::TERMINAL,
        };
        let name = theme::family(face, self.mono);
        let at = face as usize;
        let list = self.nav.font_list.as_ref().filter(|l| l.face == face);
        div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                setting(tr("Familia", "Family"))
                    .child(
                        small_button(("font-family", at), format!("{name} ▾"), true)
                            .on_click(cx.listener(move |v, _, _, cx| v.toggle_fonts(face, cx))),
                    )
                    .child(self.reset_button(
                        ("font-family-reset", at),
                        chosen.family.is_some(),
                        face,
                        |t| t.family = None,
                        cx,
                    )),
            )
            .when_some(theme::missing(face), |el, family| {
                el.child(div().text_color(rgb(AMBER)).child(missing_text(&family)))
            })
            .when_some(list, |el, list| {
                el.when_some(list.refused.as_ref(), |el, family| {
                    el.child(div().text_color(rgb(AMBER)).child(localize!(
                        "«{family}» no es monoespaciada.",
                        "“{family}” is not monospace."
                    )))
                })
                .child(self.font_list(face, cx))
            })
            .child(
                setting(tr("Tamaño", "Size"))
                    .child(self.step_button(
                        ("font-size-less", at),
                        "−",
                        chosen.size > MIN_SIZE,
                        face,
                        |t| t.size -= 1,
                        cx,
                    ))
                    .child(format!("{} px", chosen.size))
                    .child(self.step_button(
                        ("font-size-more", at),
                        "+",
                        chosen.size < MAX_SIZE,
                        face,
                        |t| t.size += 1,
                        cx,
                    ))
                    .child(self.reset_button(
                        ("font-size-reset", at),
                        chosen.size != default.size,
                        face,
                        |t| t.size = theme::DEFAULT_SIZE,
                        cx,
                    )),
            )
            .child(
                setting(tr("Interlineado", "Line height"))
                    .child(self.step_button(
                        ("font-line-less", at),
                        "−",
                        chosen.leading > MIN_LEADING,
                        face,
                        |t| t.leading -= 1,
                        cx,
                    ))
                    .child(format!("{} px", chosen.line()))
                    .child(self.step_button(
                        ("font-line-more", at),
                        "+",
                        chosen.leading < MAX_LEADING,
                        face,
                        |t| t.leading += 1,
                        cx,
                    ))
                    .child(self.reset_button(
                        ("font-line-reset", at),
                        chosen.leading != default.leading,
                        face,
                        move |t| t.leading = default.leading,
                        cx,
                    )),
            )
    }

    fn step_button(
        &self,
        id: (&'static str, usize),
        label: &'static str,
        enabled: bool,
        face: Face,
        change: impl Fn(&mut Typeface) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        small_button(id, label.into(), enabled).when(enabled, |el| {
            el.on_click(cx.listener(move |v, _, _, cx| v.change_typeface(face, &change, cx)))
        })
    }

    fn reset_button(
        &self,
        id: (&'static str, usize),
        enabled: bool,
        face: Face,
        change: impl Fn(&mut Typeface) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = tr("Restablecer", "Reset");
        small_button(id, label.into(), enabled).when(enabled, |el| {
            el.on_click(cx.listener(move |v, _, _, cx| v.change_typeface(face, &change, cx)))
        })
    }

    fn font_list(&self, face: Face, cx: &mut Context<Self>) -> Stateful<Div> {
        let chosen = theme::current().face(face).family.clone();
        let default = self.mono;
        let entries =
            std::iter::once(None).chain(offered(theme::installed()).into_iter().map(Some));
        div()
            .id(("font-list", face as usize))
            .max_h(zpx(160.))
            .overflow_y_scroll()
            .border_1()
            .border_color(rgb(LINE))
            .rounded(zpx(4.))
            .children(entries.enumerate().map(|(at, family)| {
                let label = family.clone().unwrap_or_else(|| {
                    localize!("Predeterminada ({default})", "Default ({default})")
                });
                div()
                    .id(("font", at))
                    .px(zpx(10.))
                    .py(zpx(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .when(family == chosen, |el| {
                        el.bg(rgb(ACTIVE)).text_color(rgb(WHITE))
                    })
                    .child(label)
                    .on_click(
                        cx.listener(move |v, _, _, cx| v.choose_family(face, family.clone(), cx)),
                    )
            }))
    }

    /// Says once, until pressed, that a chosen font is not installed.
    pub(super) fn font_warning(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let family = [Face::Text, Face::Terminal]
            .into_iter()
            .find_map(theme::missing)
            .filter(|_| !DISMISSED.get())?;
        Some(
            div()
                .id("font-warning")
                .absolute()
                .left(zpx(56.))
                .bottom(zpx(54.))
                .max_w(zpx(420.))
                .px(zpx(14.))
                .py(zpx(10.))
                .bg(rgb(PANEL))
                .border_1()
                .border_l_4()
                .border_color(rgb(AMBER))
                .rounded(zpx(6.))
                .text_color(rgb(WHITE))
                .cursor_pointer()
                .occlude()
                .child(missing_text(&family))
                .on_click(cx.listener(|_, _, _, cx| {
                    DISMISSED.set(true);
                    cx.notify();
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monospace_looking_families_are_offered_first() {
        let names = [
            "Zed Sans",
            ".SystemUI",
            "Fira Code",
            "Arial",
            "DejaVu Sans Mono",
        ];
        assert_eq!(
            offered(names.map(String::from).to_vec()),
            ["DejaVu Sans Mono", "Fira Code", "Arial", "Zed Sans"]
        );
    }
}
