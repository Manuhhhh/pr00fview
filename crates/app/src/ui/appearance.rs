//! The fonts, colors and backgrounds of Settings: choosing them, applying them at once, and
//! saying when a font or an image is gone.
use super::backdrop::{FACES, Loaded};
use super::framing::Grab;
use super::navigation::Field;
use super::settings::{remeasure, zpx};
use super::slider::Slider;
use super::style::*;
use super::theme::{self, Appearance, Face, Typeface};
use super::{Context, ReviewView, localize, tr};
use crate::ui::theme::ink;
use gpui::{
    Div, Focusable, FontWeight, MouseButton, PathPromptOptions, ScrollHandle, Stateful, TextSystem,
    Window, div, font, prelude::*, px, rgb, rgba,
};
use pr00fview_core::domain::crop::Crop;
use pr00fview_core::ports::picture::{BUILT_IN, BUILT_IN_PREFIX};
use std::cell::{Cell, RefCell};

/// Name under which the images added to the lists are stored.
pub(super) const IMAGES: &str = "background-images";
const IMAGE_FACES: [&str; 2] = ["text", "terminal"];

/// An image added to a list: where it is and what it was named.
type Added = (String, String);

thread_local! {
    /// The images added for each face. Read and written on the GPUI thread only.
    static ADDED: RefCell<[Vec<Added>; 2]> = RefCell::default();
}

fn added(face: Face) -> Vec<Added> {
    ADDED.with_borrow(|added| added[face as usize].clone())
}

pub(super) fn set_added_images(stored: &str) {
    let mut read: [Vec<Added>; 2] = Default::default();
    for (face, rest) in stored.lines().filter_map(|line| line.split_once('=')) {
        if let Some(at) = IMAGE_FACES.iter().position(|f| *f == face) {
            // One stored before images had names goes by its file's.
            let (path, name) = match rest.rsplit_once('\t') {
                Some((path, name)) => (path, name.to_owned()),
                None => (rest, file_name(rest)),
            };
            read[at].push((path.to_owned(), name));
        }
    }
    ADDED.set(read);
}

fn added_to_stored() -> String {
    ADDED.with_borrow(|added| {
        let faces = IMAGE_FACES.iter().zip(added);
        let lines = faces.flat_map(|(face, images)| {
            images
                .iter()
                .map(move |(path, name)| format!("{face}={path}\t{name}"))
        });
        lines.collect::<Vec<_>>().join("\n")
    })
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// How an image is listed: those that come with the app say so.
fn image_name(face: Face, path: &str) -> String {
    if let Some(name) = path.strip_prefix(BUILT_IN_PREFIX) {
        return format!("{name} (built-in)");
    }
    let named = added(face).into_iter().find(|(p, _)| p == path);
    named.map_or_else(|| file_name(path), |(_, name)| name)
}

/// The name an image can be added under, or why not.
fn image_name_for(face: Face, typed: &str) -> Result<String, &'static str> {
    let name = typed.trim().replace('\t', " ");
    if name.is_empty() {
        return Err(tr("Ponele un nombre.", "Give it a name."));
    }
    let taken = |other: &str| other.eq_ignore_ascii_case(&name);
    if BUILT_IN[face as usize].iter().any(|n| taken(n)) || added(face).iter().any(|a| taken(&a.1)) {
        return Err(tr("Ese nombre ya existe.", "That name is taken."));
    }
    Ok(name)
}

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
    /// The colors before a new palette was started; its editor is open while kept.
    draft: Option<Box<Appearance>>,
    /// Why the new palette could not be saved.
    name_error: Option<theme::NameError>,
    /// The slider whose number is being typed, and the wheel travel not yet a step.
    pub(super) typing: Option<Slider>,
    pub(super) wheel: f32,
    /// The frame held on an image.
    pub(super) framing: Option<Grab>,
    /// The slider held down and the value under the pointer.
    pub(super) slider: Option<(Slider, i32)>,
    /// The image being added, until it has a name, and what was wrong with the one typed.
    naming: Option<(Face, String)>,
    image_error: Option<&'static str>,
    /// The palette list is open.
    picking: bool,
    /// The face whose list of images is open, and where those selects are.
    image_pick: Option<usize>,
    image_selects: [ScrollHandle; 2],
    /// Where the palette select is: a press there is not a press outside its list.
    select: ScrollHandle,
    /// The deletion of a palette waits for a second press.
    deleting: bool,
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

/// Draws with the palette of that name, keeping the colors chosen by hand on top of it.
pub(super) fn recolor_with(name: Option<&str>) {
    let stored = theme::current().to_stored();
    theme::choose_palette(name);
    theme::set(Appearance::from_stored(&stored));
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
        use super::preferences_view::Setting;
        self.nav.preferences.appearance = if fonts {
            Setting::Fonts
        } else if after.text_backdrop != before.text_backdrop
            || after.terminal_backdrop != before.terminal_backdrop
        {
            Setting::Background
        } else {
            Setting::Palette
        };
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
            for list in self
                .nav
                .lists()
                .chain([self.terminals.diff.list(), self.markdown.list()])
            {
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
            .child(setting(tr("Tamaño", "Size")).child(self.slider(Slider::Size(face), cx)))
            .child(
                setting(tr("Interlineado", "Line height"))
                    .child(self.slider(Slider::Leading(face), cx)),
            )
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

    fn pick_image(&mut self, face: Face, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Elegir imagen", "Choose image").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update_in(cx, |v, window, cx| v.name_image(face, &path, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Asks what to call the image at `path` before adding it to `face`'s list.
    fn name_image(
        &mut self,
        face: Face,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Stored as one line of text, the path first and a tab before the name.
        let Some(path) = path
            .to_str()
            .filter(|p| !p.contains(['\n', '\r', '\t']) && p.trim() == *p)
        else {
            self.nav.preferences.record(
                super::preferences_view::Setting::Background,
                Some(
                    tr(
                        "Esa ruta de imagen no se puede guardar.",
                        "That image path cannot be stored.",
                    )
                    .into(),
                ),
            );
            cx.notify();
            return;
        };
        self.nav
            .preferences
            .record(super::preferences_view::Setting::Background, None);
        if added(face).iter().any(|(p, _)| p == path) {
            return self.choose_image(face, path.as_ref(), cx);
        }
        self.nav.look.naming = Some((face, path.to_owned()));
        self.nav.look.image_error = None;
        let input = self.nav.field(Field::ImageName).clone();
        input.update(cx, |input, cx| input.clear_query(cx));
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn save_image(&mut self, cx: &mut Context<Self>) {
        let Some((face, path)) = self.nav.look.naming.clone() else {
            return;
        };
        let typed = self.nav.field(Field::ImageName).read(cx).text().to_owned();
        match image_name_for(face, &typed) {
            Ok(name) => {
                ADDED.with_borrow_mut(|added| added[face as usize].push((path.clone(), name)));
                self.persist(IMAGES, added_to_stored(), cx);
                self.nav.look.naming = None;
                self.choose_image(face, path.as_ref(), cx);
            }
            Err(error) => self.nav.look.image_error = Some(error),
        }
        cx.notify();
    }

    pub(super) fn cancel_image(&mut self, cx: &mut Context<Self>) {
        self.nav.look.naming = None;
        cx.notify();
    }

    /// The name of the image being added to `face`, and what was wrong with it.
    fn image_naming(&self, face: Face, cx: &mut Context<Self>) -> Option<Div> {
        self.nav.look.naming.as_ref().filter(|(f, _)| *f == face)?;
        let buttons = row()
            .flex_wrap()
            .gap(zpx(8.))
            .child(div().w(zpx(200.)).flex().child(self.search_box(
                Field::ImageName,
                tr("Nombre de la imagen", "Image name"),
                cx,
            )))
            .child(
                small_reply_button(
                    "image-save",
                    tr("Guardar fondo", "Save background").into(),
                    Reply::Accept,
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.save_image(cx))),
            )
            .child(
                small_reply_button(
                    "image-cancel",
                    tr("Cancelar", "Cancel").into(),
                    Reply::Cancel,
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.cancel_image(cx))),
            );
        let error = self.nav.look.image_error;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(zpx(4.))
                .child(buttons)
                .when_some(error, |el, error| {
                    el.child(div().text_color(rgb(ink::amber())).child(error))
                }),
        )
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
            self.nav.preferences.record(
                super::preferences_view::Setting::Background,
                Some(
                    tr(
                        "Esa ruta de imagen no se puede guardar.",
                        "That image path cannot be stored.",
                    )
                    .into(),
                ),
            );
            cx.notify();
            return;
        };
        self.nav
            .preferences
            .record(super::preferences_view::Setting::Background, None);
        let path = path.to_owned();
        self.forget_backdrop(face);
        self.change_appearance(
            |a| {
                let backdrop = a.backdrop_mut(face);
                // Another image starts whole and as it is.
                if backdrop.image.as_ref() != Some(&path) {
                    backdrop.turns = 0;
                    backdrop.crop = Crop::FULL;
                }
                backdrop.image = Some(path);
                backdrop.hidden = false;
            },
            cx,
        );
        // The same path again changes nothing above and is still read.
        self.refresh_backdrops(cx);
    }

    /// Takes the chosen image out of the list; the file stays where it is.
    fn forget_image(&mut self, face: Face, path: &str, cx: &mut Context<Self>) {
        ADDED.with_borrow_mut(|added| added[face as usize].retain(|(p, _)| p != path));
        self.persist(IMAGES, added_to_stored(), cx);
        self.change_appearance(|a| a.backdrop_mut(face).image = None, cx);
    }

    /// Turns the image of `face` on or off; the first time, one of those that come with
    /// the app.
    fn switch_image(&mut self, face: Face, on: bool, cx: &mut Context<Self>) {
        self.nav.look.naming = None;
        self.nav.look.image_pick = None;
        let chosen = theme::current().backdrop(face).image.clone();
        match chosen {
            None if on => {
                let first = format!("{BUILT_IN_PREFIX}{}", BUILT_IN[face as usize][0]);
                self.choose_image(face, first.as_ref(), cx);
            }
            _ => self.change_appearance(|a| a.backdrop_mut(face).hidden = !on, cx),
        }
    }

    fn image_select(
        &self,
        face: Face,
        chosen: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let at = face as usize;
        let built_in = BUILT_IN[at].iter().map(|n| format!("{BUILT_IN_PREFIX}{n}"));
        let own = added(face).into_iter().map(|(path, _)| path);
        let mut paths: Vec<String> = built_in.chain(own).collect();
        // One chosen before there was a list.
        if let Some(path) = chosen.clone().filter(|p| !paths.contains(p)) {
            paths.push(path);
        }
        let choices = (self.nav.look.image_pick == Some(at)).then(|| {
            paths
                .into_iter()
                .map(|path| {
                    let current = chosen.as_ref() == Some(&path);
                    let name = image_name(face, &path);
                    let pick: Press = Box::new(cx.listener(move |v, _, _, cx| {
                        v.nav.look.image_pick = None;
                        v.choose_image(face, path.as_ref(), cx);
                        cx.notify();
                    }));
                    (name, current, pick)
                })
                .collect()
        });
        let view = cx.entity().downgrade();
        select_box(
            ["image-text", "image-terminal"][at],
            chosen
                .as_deref()
                .map_or_else(String::new, |p| image_name(face, p)),
            &self.nav.look.image_selects[at],
            choices,
            Box::new(cx.listener(move |v, _, _, cx| {
                v.nav.look.image_pick = (v.nav.look.image_pick != Some(at)).then_some(at);
                cx.notify();
            })),
            Box::new(move |_, cx| {
                view.update(cx, |v, cx| {
                    v.nav.look.image_pick = None;
                    cx.notify();
                })
                .ok();
            }),
        )
    }

    /// Draws with another palette, keeping the colors chosen by hand on top of it.
    pub(super) fn choose_palette(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        recolor_with(name.as_deref());
        self.persist(theme::PALETTE, name.unwrap_or_default(), cx);
        cx.refresh_windows();
    }

    fn new_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.look.draft = Some(Box::new(theme::current()));
        self.nav.look.name_error = None;
        self.nav.look.group = None;
        self.nav.look.picking = false;
        self.nav.look.deleting = false;
        let input = self.nav.field(Field::PaletteName).clone();
        input.update(cx, |input, cx| input.clear_query(cx));
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn cancel_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.nav.look.draft.take() {
            self.change_appearance(
                |a| {
                    a.editor = before.editor;
                    a.terminal = before.terminal;
                },
                cx,
            );
        }
        self.close_color_input(window, cx);
    }

    pub(super) fn save_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self
            .nav
            .field(Field::PaletteName)
            .read(cx)
            .text()
            .to_owned();
        match theme::add_custom(&typed) {
            Ok(name) => {
                self.nav.look.draft = None;
                self.persist(theme::CUSTOM_PALETTES, theme::custom_to_stored(), cx);
                // The palette holds them now: nothing is left on top of it.
                self.change_appearance(Appearance::reset_colors, cx);
                self.choose_palette(Some(name), cx);
                self.close_color_input(window, cx);
            }
            Err(error) => {
                self.nav.look.name_error = Some(error);
                cx.notify();
            }
        }
    }

    fn delete_palette(&mut self, name: &str, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.nav.look.deleting, true) {
            cx.notify();
            return;
        }
        self.nav.look.deleting = false;
        theme::remove_custom(name);
        self.persist(theme::CUSTOM_PALETTES, theme::custom_to_stored(), cx);
        self.choose_palette(None, cx);
    }

    /// The select of palettes, and the editor of a new one while it is being made.
    pub(super) fn palette_settings(&self, cx: &mut Context<Self>) -> Div {
        let column = div().flex().flex_col().gap(zpx(8.));
        if self.nav.look.draft.is_some() {
            return column.child(self.palette_editor(cx));
        }
        let (names, chosen) = theme::palettes();
        let gone = chosen.clone().filter(|chosen| !names.contains(chosen));
        let custom = chosen.clone().filter(|name| theme::is_custom(name));
        let deleting = self.nav.look.deleting;
        column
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
                    .child(self.palette_select(names, chosen, cx))
                    .child(
                        small_button(
                            "palette-new",
                            tr("Crear nueva paleta", "Create new palette").into(),
                            true,
                        )
                        .on_click(cx.listener(|v, _, w, cx| v.new_palette(w, cx))),
                    )
                    .when_some(custom, |el, name| {
                        let label = if deleting {
                            tr("Confirmar borrado", "Confirm deletion")
                        } else {
                            tr("Borrar", "Delete")
                        };
                        el.child(
                            small_button("palette-delete", label.into(), true)
                                .when(deleting, |el| el.text_color(rgb(ink::red())))
                                .on_click(
                                    cx.listener(move |v, _, _, cx| v.delete_palette(&name, cx)),
                                ),
                        )
                    }),
            )
            .when(theme::current().has_hand_colors(), |el| {
                el.child(
                    row()
                        .flex_wrap()
                        .gap(zpx(8.))
                        .child(div().text_color(rgb(ink::muted())).child(tr(
                            "Hay colores sueltos sobre esta paleta.",
                            "Some colors are changed on top of this palette.",
                        )))
                        .child(
                            small_button("palette-discard", tr("Quitar", "Discard").into(), true)
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.change_appearance(Appearance::reset_colors, cx)
                                })),
                        ),
                )
            })
    }

    fn palette_select(
        &self,
        names: Vec<String>,
        chosen: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = self.nav.look.picking;
        let designed = tr("Monocroma (predeterminada)", "Monochrome (default)");
        let shown = |name: &Option<String>| name.clone().unwrap_or_else(|| designed.into());
        let current = chosen.clone().filter(|chosen| names.contains(chosen));
        let choices = open.then(|| {
            std::iter::once(None)
                .chain(names.into_iter().map(Some))
                .map(|name| {
                    let label = shown(&name);
                    let is_current = name == current;
                    let pick: Press = Box::new(cx.listener(move |v, _, _, cx| {
                        v.nav.look.picking = false;
                        v.choose_palette(name.clone(), cx);
                    }));
                    (label, is_current, pick)
                })
                .collect()
        });
        let view = cx.entity().downgrade();
        select_box(
            "palette-select",
            shown(&current),
            &self.nav.look.select,
            choices,
            Box::new(cx.listener(|v, _, _, cx| {
                v.nav.look.picking = !v.nav.look.picking;
                v.nav.look.deleting = false;
                cx.notify();
            })),
            Box::new(move |_, cx| {
                view.update(cx, |v, cx| {
                    v.nav.look.picking = false;
                    cx.notify();
                })
                .ok();
            }),
        )
    }

    fn palette_editor(&self, cx: &mut Context<Self>) -> Div {
        let error = self.nav.look.name_error.map(|error| match error {
            theme::NameError::Empty => tr("Poné un nombre.", "Type a name."),
            theme::NameError::Taken => tr(
                "Ya hay una paleta con ese nombre.",
                "A palette already has that name.",
            ),
        });
        div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .child(
                row()
                    .flex_wrap()
                    .gap(zpx(8.))
                    .child(div().w(zpx(260.)).flex().child(self.search_box(
                        Field::PaletteName,
                        tr("Nombre de la paleta", "Palette name"),
                        cx,
                    )))
                    .child(
                        small_reply_button(
                            "palette-save",
                            tr("Guardar paleta", "Save palette").into(),
                            Reply::Accept,
                            true,
                        )
                        .on_click(cx.listener(|v, _, w, cx| v.save_palette(w, cx))),
                    )
                    .child(
                        small_reply_button(
                            "palette-cancel",
                            tr("Cancelar", "Cancel").into(),
                            Reply::Cancel,
                            true,
                        )
                        .on_click(cx.listener(|v, _, w, cx| v.cancel_palette(w, cx))),
                    ),
            )
            .when_some(error, |el, error| {
                el.child(div().text_color(rgb(ink::amber())).child(error))
            })
            .child(self.color_settings(cx))
    }

    /// The image behind a face and how strong it and the background color are.
    /// A card for the file text and one for the terminal: how it looks, its image and
    /// its color.
    pub(super) fn background_settings(&self, cx: &mut Context<Self>) -> Div {
        let faces = [
            (FACES[0], tr("Editor", "Editor")),
            (FACES[1], tr("Terminal", "Terminal")),
        ];
        let heading = |title: &'static str| {
            div()
                .pt(zpx(4.))
                .text_size(zpx(11.))
                .text_color(rgb(ink::muted()))
                .child(title)
        };
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(zpx(12.))
            .children(faces.map(|(face, title)| {
                let backdrop = theme::current().backdrop(face).clone();
                let on = backdrop.image.is_some() && !backdrop.hidden;
                div()
                    .flex_1()
                    .min_w(zpx(300.))
                    .flex()
                    .flex_col()
                    .gap(zpx(8.))
                    .p(zpx(12.))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .rounded(zpx(8.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(self.backdrop_preview(face))
                    .child(
                        row()
                            .justify_between()
                            .child(heading(tr("IMAGEN", "IMAGE")))
                            .child(
                                switch(format!("image-on-{}", face as usize).into(), on).on_click(
                                    cx.listener(move |v, _, _, cx| v.switch_image(face, !on, cx)),
                                ),
                            ),
                    )
                    .when(on, |el| {
                        el.children(self.image_rows(face, cx))
                            .children(self.framing(face, cx))
                    })
                    .child(heading(tr("COLOR DE FONDO", "BACKGROUND COLOR")))
                    .children(self.shade_rows(face, cx))
            }))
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

    fn slider_row(&self, label: &'static str, slider: Slider, cx: &mut Context<Self>) -> Div {
        setting(label).child(self.slider(slider, cx))
    }

    fn shade_rows(&self, face: Face, cx: &mut Context<Self>) -> [Div; 2] {
        let brightness = Slider::Brightness(face);
        let opacity = Slider::ColorOpacity(face);
        [
            self.slider_row(tr("Brillo", "Brightness"), brightness, cx),
            self.slider_row(tr("Opacidad", "Opacity"), opacity, cx),
        ]
    }

    fn image_rows(&self, face: Face, cx: &mut Context<Self>) -> [Div; 2] {
        let backdrop = theme::current().backdrop(face).clone();
        let at = face as usize;
        let slider = Slider::ImageOpacity(face);
        let strength = self.slider_row(tr("Opacidad", "Opacity"), slider, cx);
        // Anything but what comes with the app can be taken off the list.
        let listed = backdrop.image.clone();
        let listed = listed.filter(|p| !p.starts_with(BUILT_IN_PREFIX));
        let image = div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .child(
                setting(tr("Imagen", "Image"))
                    .child(self.image_select(face, backdrop.image.clone(), cx))
                    .child(
                        small_button(("image-add", at), "+".into(), true)
                            .on_click(cx.listener(move |v, _, w, cx| v.pick_image(face, w, cx))),
                    )
                    .when_some(listed, |el, path| {
                        el.child(
                            small_button(("image-forget", at), tr("Quitar", "Remove").into(), true)
                                .on_click(
                                    cx.listener(move |v, _, _, cx| v.forget_image(face, &path, cx)),
                                ),
                        )
                    }),
            )
            .children(self.image_naming(face, cx))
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

#[cfg(test)]
mod image_list_tests {
    use super::*;

    #[test]
    fn added_images_keep_their_names_and_built_in_ones_say_so() {
        set_added_images("text=/a b=c.png\tSea\nterminal=/old/t.png\nother=/x\n");
        assert_eq!(image_name(Face::Text, "/a b=c.png"), "Sea");
        assert_eq!(image_name(Face::Terminal, "/old/t.png"), "t.png");
        assert_eq!(image_name(Face::Text, "builtin:Flora"), "Flora (built-in)");
        assert_eq!(
            added_to_stored(),
            "text=/a b=c.png\tSea\nterminal=/old/t.png\tt.png"
        );
        assert!(image_name_for(Face::Text, "  ").is_err());
        assert!(image_name_for(Face::Text, "sea").is_err());
        assert!(image_name_for(Face::Text, "flora").is_err());
        assert_eq!(image_name_for(Face::Text, " Rain "), Ok("Rain".to_owned()));
        set_added_images("");
    }
}
