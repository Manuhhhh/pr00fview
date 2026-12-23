//! The fonts, colors and backgrounds of Settings: choosing them, applying them at once, and
//! saying when a font or an image is gone.
use super::backdrop::{FACES, Loaded};
use super::navigation::Field;
use super::settings::{remeasure, zpx};
use super::style::*;
use super::theme::{
    self, Appearance, Face, MAX_BRIGHTNESS, MAX_LEADING, MAX_OPACITY, MAX_SIZE, MIN_LEADING,
    MIN_OPACITY, MIN_SIZE, Typeface,
};
use super::{Context, ReviewView, localize, tr};
use crate::ui::theme::ink;
use gpui::{
    Div, Focusable, FontWeight, MouseButton, PathPromptOptions, Stateful, TextSystem, Window, div,
    font, prelude::*, px, rgb, rgba,
};
use std::cell::Cell;

/// The list of installed fonts open under one face, and the last family it refused.
pub(super) struct FontList {
    pub(super) face: Face,
    pub(super) refused: Option<String>,
}

/// One section of colors and backgrounds; one is open at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Editor,
    Syntax,
    Terminal,
    Background(Face),
}

/// What the color and background sections are showing, and the images read for them.
#[derive(Default)]
pub(super) struct Look {
    group: Option<Group>,
    /// The color whose hex digits are being typed.
    editing: Option<String>,
    /// What was typed last is not a color.
    invalid: bool,
    pub(super) backdrops: [Loaded; 2],
    /// The window as last drawn, which sizes the file text's image.
    pub(super) window: gpui::Size<gpui::Pixels>,
}

impl Look {
    pub(super) fn close(&mut self) {
        self.editing = None;
        self.invalid = false;
    }
}

/// The colors a section offers, in order.
fn group_keys(group: Group) -> Vec<String> {
    let keys = Appearance::color_keys();
    match group {
        Group::Editor => keys
            .into_iter()
            .filter(|k| k.starts_with("editor.") && !k.starts_with("editor.syntax."))
            // The background has its own section, with the image.
            .filter(|k| k != "editor.background")
            .collect(),
        Group::Syntax => keys
            .into_iter()
            .filter(|k| k.starts_with("editor.syntax."))
            .collect(),
        Group::Terminal => keys
            .into_iter()
            .filter(|k| k.starts_with("terminal.") && k != "terminal.background")
            .collect(),
        Group::Background(Face::Text) => vec!["editor.background".into()],
        Group::Background(Face::Terminal) => vec!["terminal.background".into()],
    }
}

fn color_label(key: &str) -> String {
    let ansi = [
        tr("Negro", "Black"),
        tr("Rojo", "Red"),
        tr("Verde", "Green"),
        tr("Amarillo", "Yellow"),
        tr("Azul", "Blue"),
        tr("Magenta", "Magenta"),
        tr("Cian", "Cyan"),
        tr("Blanco", "White"),
    ];
    if let Some(index) = key
        .strip_prefix("terminal.ansi")
        .and_then(|n| n.parse::<usize>().ok())
    {
        let name = ansi[index % 8];
        return if index < 8 {
            format!("ANSI {index} · {name}")
        } else {
            format!("ANSI {index} · {name} {}", tr("brillante", "bright"))
        };
    }
    match key {
        "editor.background" | "terminal.background" => tr("Color de fondo", "Background color"),
        "editor.text" | "terminal.text" => tr("Texto", "Text"),
        "editor.selection" => tr("Selección del editor", "Editor selection"),
        "editor.diff-selection" => tr("Selección del diff", "Diff selection"),
        "editor.cursor" | "terminal.cursor" => tr("Cursor", "Cursor"),
        "editor.line-number" => tr("Números de línea", "Line numbers"),
        "editor.current-line" => tr("Línea actual", "Current line"),
        "editor.added" => tr("Líneas agregadas", "Added lines"),
        "editor.removed" => tr("Líneas eliminadas", "Removed lines"),
        "terminal.selection" => tr("Selección", "Selection"),
        "editor.syntax.comment" => tr("Comentarios", "Comments"),
        "editor.syntax.keyword" => tr("Palabras clave", "Keywords"),
        "editor.syntax.string" => tr("Cadenas", "Strings"),
        "editor.syntax.constant" => tr("Números y constantes", "Numbers and constants"),
        "editor.syntax.type" => tr("Tipos", "Types"),
        "editor.syntax.function" => tr("Funciones", "Functions"),
        "editor.syntax.variable" => tr("Variables y etiquetas", "Variables and tags"),
        "editor.syntax.operator" => tr("Operadores y escapes", "Operators and escapes"),
        "editor.syntax.other" => tr("Otros", "Other"),
        _ => return key.into(),
    }
    .into()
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
        self.change_appearance(|a| change(a.face_mut(face)), cx);
    }

    /// Applies a change to everything on screen and stores it.
    pub(super) fn change_appearance(
        &mut self,
        change: impl FnOnce(&mut Appearance),
        cx: &mut Context<Self>,
    ) {
        let before = theme::current();
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return;
        }
        let fonts = (&after.text, &after.terminal_face) != (&before.text, &before.terminal_face);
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
        if fonts {
            self.remeasure_theorems();
            for list in self.nav.lists().chain([self.terminals.diff.list()]) {
                remeasure(list);
            }
        }
        self.refresh_backdrops(cx);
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
                el.child(
                    div()
                        .text_color(rgb(ink::amber()))
                        .child(missing_text(&family)),
                )
            })
            .when_some(list, |el, list| {
                el.when_some(list.refused.as_ref(), |el, family| {
                    el.child(div().text_color(rgb(ink::amber())).child(localize!(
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
            .border_color(rgb(ink::line()))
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
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .when(family == chosen, |el| {
                        el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
                    })
                    .child(label)
                    .on_click(
                        cx.listener(move |v, _, _, cx| v.choose_family(face, family.clone(), cx)),
                    )
            }))
    }

    fn toggle_color_group(&mut self, group: Group, window: &mut Window, cx: &mut Context<Self>) {
        let look = &mut self.nav.look;
        look.group = (look.group != Some(group)).then_some(group);
        // The input being typed in may be gone with its section.
        self.close_color_input(window, cx);
    }

    fn edit_color(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.look.close();
        self.nav.look.editing = Some(key);
        let input = self.nav.field(Field::Color).clone();
        input.update(cx, |input, cx| input.clear_query(cx));
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn close_color_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.look.close();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Applies what was typed; anything that is not a color changes nothing and says so.
    pub(super) fn apply_color_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.nav.look.editing.clone() else {
            return;
        };
        let typed = self.nav.field(Field::Color).read(cx).text().to_owned();
        if theme::current().set_color(&key, &typed) {
            self.change_appearance(
                |a| {
                    a.set_color(&key, &typed);
                },
                cx,
            );
            self.close_color_input(window, cx);
        } else {
            self.nav.look.invalid = true;
            cx.notify();
        }
    }

    fn pick_image(&mut self, face: Face, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Elegir imagen", "Choose image").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |v, cx| v.choose_image(face, &path, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Puts the image at `path` behind `face`; it is read off the GPUI thread.
    pub(super) fn choose_image(
        &mut self,
        face: Face,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        // Stored as one line of text.
        let Some(path) = path
            .to_str()
            .filter(|p| !p.contains(['\n', '\r']) && p.trim() == *p)
        else {
            self.notice = Some(
                tr(
                    "Esa ruta de imagen no se puede guardar.",
                    "That image path cannot be stored.",
                )
                .into(),
            );
            cx.notify();
            return;
        };
        let path = path.to_owned();
        self.forget_backdrop(face);
        self.change_appearance(|a| a.backdrop_mut(face).image = Some(path), cx);
        // The same path again changes nothing above and is still read.
        self.refresh_backdrops(cx);
    }

    /// Draws with another palette, keeping the colors chosen by hand on top of it.
    pub(super) fn choose_palette(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        let stored = theme::current().to_stored();
        theme::choose_palette(name.as_deref());
        theme::set(Appearance::from_stored(&stored));
        self.persist(theme::PALETTE, name.unwrap_or_default(), cx);
        cx.refresh_windows();
    }

    /// The palette presets: the designed one and the installed ones.
    pub(super) fn palette_settings(&self, cx: &mut Context<Self>) -> Div {
        let (names, chosen) = theme::palettes();
        let gone = chosen.clone().filter(|chosen| !names.contains(chosen));
        let designed = tr("Monocroma (predeterminada)", "Monochrome (default)");
        let entries = std::iter::once(None).chain(names.into_iter().map(Some));
        div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Paleta", "Palette")),
            )
            .when_some(gone, |el, name| {
                el.child(div().text_color(rgb(ink::amber())).child(localize!(
                    "La paleta «{name}» no está instalada; se usa la predeterminada.",
                    "The palette “{name}” is not installed; the default is used."
                )))
            })
            .child(
                row()
                    .flex_wrap()
                    .gap(zpx(8.))
                    .children(entries.enumerate().map(|(at, name)| {
                        let label = name.clone().unwrap_or_else(|| designed.into());
                        let on = name == chosen;
                        small_button(("palette", at), label, true)
                            .when(on, |el| {
                                el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
                            })
                            .on_click(
                                cx.listener(move |v, _, _, cx| v.choose_palette(name.clone(), cx)),
                            )
                    })),
            )
    }

    pub(super) fn color_settings(&self, cx: &mut Context<Self>) -> Div {
        let groups = [
            (Group::Editor, tr("Colores del editor", "Editor colors")),
            (Group::Syntax, tr("Colores de sintaxis", "Syntax colors")),
            (
                Group::Terminal,
                tr("Colores de la terminal", "Terminal colors"),
            ),
            (
                Group::Background(FACES[0]),
                tr("Fondo del texto", "Text background"),
            ),
            (
                Group::Background(FACES[1]),
                tr("Fondo de la terminal", "Terminal background"),
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .children(groups.into_iter().enumerate().map(|(at, (group, title))| {
                let open = self.nav.look.group == Some(group);
                div()
                    .flex()
                    .flex_col()
                    .gap(zpx(8.))
                    .child(
                        row()
                            .id(("color-group", at))
                            .gap(zpx(8.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::selected())))
                            .font_weight(FontWeight::SEMIBOLD)
                            .on_click(
                                cx.listener(move |v, _, w, cx| v.toggle_color_group(group, w, cx)),
                            )
                            .child(if open { "⌄" } else { "›" })
                            .child(title),
                    )
                    .when(open, |el| {
                        el.children(
                            group_keys(group)
                                .into_iter()
                                .map(|key| self.color_row(key, cx)),
                        )
                        .when_some(
                            match group {
                                Group::Background(face) => Some(face),
                                _ => None,
                            },
                            |el, face| {
                                el.children(self.shade_rows(face, cx))
                                    .children(self.image_rows(face, cx))
                            },
                        )
                    })
            }))
    }

    fn color_row(&self, key: String, cx: &mut Context<Self>) -> Div {
        let chosen = theme::current();
        let (value, digits) = chosen.color(&key).unwrap_or_default();
        let changed = !chosen.is_default_color(&key);
        let editing = self.nav.look.editing.as_ref() == Some(&key);
        let shown = if key == "terminal.cursor" && !changed {
            tr("Invertido", "Inverted").to_string()
        } else {
            format!("#{value:0digits$x}")
        };
        let swatch = if digits == 8 { rgba(value) } else { rgb(value) };
        let id = |prefix: &str| gpui::ElementId::Name(format!("{prefix}-{key}").into());
        let (edited, reset) = (key.clone(), key.clone());
        let value = if editing {
            self.color_input(digits, cx).into_any_element()
        } else {
            small_button(id("color"), shown, true)
                .on_click(cx.listener(move |v, _, w, cx| v.edit_color(edited.clone(), w, cx)))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .child(
                row()
                    .flex_wrap()
                    .gap(zpx(8.))
                    .child(div().flex_1().child(color_label(&key)))
                    .child(
                        div()
                            .size(zpx(14.))
                            .border_1()
                            .border_color(rgb(ink::border()))
                            .bg(swatch),
                    )
                    .child(value)
                    .child(
                        small_button(
                            id("color-reset"),
                            tr("Restablecer", "Reset").into(),
                            changed,
                        )
                        .when(changed, |el| {
                            el.on_click(cx.listener(move |v, _, w, cx| {
                                v.change_appearance(|a| a.reset_color(&reset), cx);
                                v.close_color_input(w, cx);
                            }))
                        }),
                    ),
            )
            .when(editing && self.nav.look.invalid, |el| {
                el.child(div().text_color(rgb(ink::amber())).child(localize!(
                    "No es un color: escriba {digits} dígitos hexadecimales.",
                    "Not a color: type {digits} hexadecimal digits."
                )))
            })
    }

    fn color_input(&self, digits: usize, cx: &mut Context<Self>) -> Div {
        let input = self.nav.field(Field::Color);
        let empty = input.read(cx).text().is_empty();
        let focus = input.focus_handle(cx);
        div()
            .relative()
            .w(zpx(96.))
            .h(zpx(22.))
            .px(zpx(4.))
            .line_height(zpx(20.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(ink::border()))
            .rounded(zpx(4.))
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
            .when(empty, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(zpx(6.))
                        .text_color(rgb(ink::muted()))
                        .child(if digits == 8 { "rrggbbaa" } else { "rrggbb" }),
                )
            })
            .child(input.clone())
    }

    fn shade_rows(&self, face: Face, cx: &mut Context<Self>) -> [Div; 2] {
        let backdrop = theme::current().backdrop(face).clone();
        let at = face as usize;
        let brightness = backdrop.brightness;
        let opacity = backdrop.color_opacity;
        let light = |id: &'static str, label: &'static str, enabled: bool, to: i16| {
            small_button((id, at), label.into(), enabled).when(enabled, |el| {
                el.on_click(cx.listener(move |v, _, _, cx| {
                    v.change_appearance(|a| a.backdrop_mut(face).brightness = to, cx)
                }))
            })
        };
        let brightness_row = setting(tr("Brillo del color", "Color brightness"))
            .child(light(
                "brightness-less",
                "−",
                brightness > -MAX_BRIGHTNESS,
                (brightness - 5).max(-MAX_BRIGHTNESS),
            ))
            .child(format!("{brightness:+} %"))
            .child(light(
                "brightness-more",
                "+",
                brightness < MAX_BRIGHTNESS,
                (brightness + 5).min(MAX_BRIGHTNESS),
            ))
            .child(light(
                "brightness-reset",
                tr("Restablecer", "Reset"),
                brightness != 0,
                0,
            ));
        let cover = |id: &'static str, label: &'static str, enabled: bool, to: u16| {
            small_button((id, at), label.into(), enabled).when(enabled, |el| {
                el.on_click(cx.listener(move |v, _, _, cx| {
                    v.change_appearance(|a| a.backdrop_mut(face).color_opacity = to, cx)
                }))
            })
        };
        let opacity_row = setting(tr("Opacidad del color", "Color opacity"))
            .child(cover(
                "color-opacity-less",
                "−",
                opacity > 0,
                opacity.saturating_sub(10),
            ))
            .child(format!("{opacity} %"))
            .child(cover(
                "color-opacity-more",
                "+",
                opacity < 100,
                (opacity + 10).min(100),
            ))
            .child(cover(
                "color-opacity-reset",
                tr("Restablecer", "Reset"),
                opacity != 100,
                100,
            ));
        [brightness_row, opacity_row]
    }

    fn image_rows(&self, face: Face, cx: &mut Context<Self>) -> [Div; 2] {
        let backdrop = theme::current().backdrop(face).clone();
        let at = face as usize;
        let chosen = backdrop.image.is_some();
        let opacity = backdrop.opacity;
        let step = |id: &'static str, label: &'static str, enabled: bool, to: u16| {
            small_button((id, at), label.into(), enabled).when(enabled, |el| {
                el.on_click(cx.listener(move |v, _, _, cx| {
                    v.change_appearance(|a| a.backdrop_mut(face).opacity = to, cx)
                }))
            })
        };
        let strength = setting(tr("Opacidad de la imagen", "Image opacity"))
            .child(step(
                "opacity-less",
                "−",
                opacity > MIN_OPACITY,
                opacity.saturating_sub(5).max(MIN_OPACITY),
            ))
            .child(format!("{opacity} %"))
            .child(step(
                "opacity-more",
                "+",
                opacity < MAX_OPACITY,
                (opacity + 5).min(MAX_OPACITY),
            ))
            .child(step(
                "opacity-reset",
                tr("Restablecer", "Reset"),
                opacity != theme::Backdrop::NONE.opacity,
                theme::Backdrop::NONE.opacity,
            ));
        let name = match &backdrop.image {
            Some(path) => std::path::Path::new(path)
                .file_name()
                .map_or(path.as_str(), |n| n.to_str().unwrap_or(path))
                .to_string(),
            None => tr("Ninguna", "None").into(),
        };
        let image = div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .child(
                setting(tr("Imagen", "Image"))
                    .child(div().max_w(zpx(160.)).truncate().child(name))
                    .child(
                        small_button(("image-choose", at), tr("Elegir…", "Choose…").into(), true)
                            .on_click(cx.listener(move |v, _, _, cx| v.pick_image(face, cx))),
                    )
                    .child(
                        small_button(("image-remove", at), tr("Quitar", "Remove").into(), chosen)
                            .when(chosen, |el| {
                                el.on_click(cx.listener(move |v, _, _, cx| {
                                    v.change_appearance(|a| a.backdrop_mut(face).image = None, cx)
                                }))
                            }),
                    ),
            )
            .when_some(self.nav.look.backdrops[at].error.clone(), |el, error| {
                el.child(div().text_color(rgb(ink::amber())).child(error))
            });
        [image, strength]
    }

    /// The font that is not installed or else the image that could not be used, until read.
    pub(super) fn warning_text(&self) -> Option<String> {
        let font = [Face::Text, Face::Terminal]
            .into_iter()
            .find_map(theme::missing)
            .filter(|_| !DISMISSED.get())
            .map(|family| missing_text(&family));
        let image = || {
            let backdrops = self.nav.look.backdrops.iter();
            backdrops
                .filter(|b| !b.dismissed)
                .find_map(|b| b.error.clone())
        };
        font.or_else(image)
    }

    /// Says once, until pressed, that a chosen font or image cannot be used.
    pub(super) fn font_warning(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let message = self.warning_text()?;
        Some(
            div()
                .id("font-warning")
                .absolute()
                .left(zpx(56.))
                .bottom(zpx(54.))
                .max_w(zpx(420.))
                .px(zpx(14.))
                .py(zpx(10.))
                .bg(rgb(ink::panel()))
                .border_1()
                .border_l_4()
                .border_color(rgb(ink::amber()))
                .rounded(zpx(6.))
                .text_color(rgb(ink::white()))
                .cursor_pointer()
                .occlude()
                .child(message)
                .on_click(cx.listener(|v, _, _, cx| {
                    if [Face::Text, Face::Terminal]
                        .into_iter()
                        .any(|f| theme::missing(f).is_some())
                        && !DISMISSED.get()
                    {
                        DISMISSED.set(true);
                    } else if let Some(shown) = v
                        .nav
                        .look
                        .backdrops
                        .iter_mut()
                        .find(|b| b.error.is_some() && !b.dismissed)
                    {
                        shown.dismissed = true;
                    }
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
