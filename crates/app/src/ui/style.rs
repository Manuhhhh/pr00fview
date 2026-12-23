//! Shared drawing primitives for the review window.
use super::settings::zpx;
use super::tr;
use crate::ui::theme::ink;
use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use gpui::{
    Context, Div, ElementId, FontStyle, FontWeight, HighlightStyle, Image, ImageFormat,
    PathBuilder, Pixels, Point, SharedString, Stateful, Window, anchored, canvas, deferred, div,
    img, point, prelude::*, relative, rgb, rgba,
};
use pr00fview_core::domain::{
    highlight::LineSpans,
    icons::{IconImage, IconKind, Icons},
    standing::{FunctionState, Standing},
    statement::StatementState,
};

/// Color of a theorem state. Exhaustive: a new state must pick a color.
pub fn standing_color(standing: Standing) -> u32 {
    match standing {
        Standing::Proved => ink::green(),
        Standing::HasSorry => ink::amber(),
        Standing::Failed => ink::red(),
        Standing::Stale => ink::blue(),
        Standing::Unverified => ink::slate(),
    }
}

pub fn function_state_color(state: FunctionState) -> u32 {
    match state {
        FunctionState::NoContract => ink::muted(),
        FunctionState::Contracts(standing) => standing_color(standing),
    }
}

/// Accepted statements are green; every other state is grey (told apart by glyph and label).
pub fn statement_color(state: StatementState) -> u32 {
    match state {
        StatementState::Unchanged => ink::green(),
        StatementState::NoBaseline
        | StatementState::Changed
        | StatementState::New
        | StatementState::Ambiguous => ink::muted(),
    }
}

pub fn row() -> Div {
    div().flex().items_center()
}

pub fn separator() -> Div {
    div()
        .w(zpx(1.))
        .h(zpx(16.))
        .bg(rgb(ink::line()))
        .flex_none()
}

/// Text glyph of a theorem state. Shape, not color, tells the states apart.
pub fn glyph_text(standing: Standing) -> &'static str {
    match standing {
        Standing::Proved => "✓",
        Standing::HasSorry => "!",
        Standing::Failed => "✕",
        Standing::Stale => "~",
        Standing::Unverified => "?",
    }
}

pub fn standing_label(standing: Standing) -> &'static str {
    match standing {
        Standing::Proved => tr("Probada", "Proved"),
        Standing::HasSorry => tr("Con sorry", "With sorry"),
        Standing::Failed => tr("Fallida", "Failed"),
        Standing::Stale => tr("Desactualizada", "Stale"),
        Standing::Unverified => tr("Sin verificar", "Unverified"),
    }
}

/// Glyph of a statement state; none equals a `glyph_text` one. Shape, not color.
pub fn statement_glyph(state: StatementState) -> &'static str {
    match state {
        StatementState::NoBaseline => "∅",
        StatementState::Unchanged => "=",
        StatementState::Changed => "≠",
        StatementState::New => "+",
        StatementState::Ambiguous => "≈",
    }
}

pub fn statement_label(state: StatementState) -> &'static str {
    match state {
        StatementState::NoBaseline => tr("Sin base", "No baseline"),
        StatementState::Unchanged => tr("Sin cambios", "Unchanged"),
        StatementState::Changed => tr("Cambió", "Changed"),
        StatementState::New => tr("Nuevo", "New"),
        StatementState::Ambiguous => tr("Ambiguo", "Ambiguous"),
    }
}

/// Badge next to a theorem name: what the accepted statements say, apart from its verdict.
pub fn statement_badge(state: StatementState) -> Div {
    row()
        .flex_none()
        .gap(zpx(6.))
        .text_size(zpx(12.))
        .child(
            row()
                .flex_none()
                .justify_center()
                .w(zpx(12.))
                .text_color(rgb(statement_color(state)))
                .font_weight(FontWeight::BOLD)
                .child(statement_glyph(state)),
        )
        .child(
            div()
                .text_color(rgb(statement_color(state)))
                .child(statement_label(state)),
        )
}

/// A small bordered button; the caller adds the click handler when `enabled`.
/// The text of a tooltip.
pub struct Hint(pub &'static str);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(zpx(8.))
            .py(zpx(4.))
            .bg(rgb(ink::selected()))
            .text_color(rgb(ink::white()))
            .text_size(zpx(12.))
            .rounded(zpx(4.))
            .child(self.0)
    }
}

/// The «+» that opens something: a square large enough to read and to hit.
pub fn plus_button(id: &'static str, hint: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(zpx(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(zpx(4.))
        .text_size(zpx(20.))
        .text_color(rgb(ink::white()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::hover_strong())))
        .tooltip(move |_, cx| cx.new(|_| Hint(hint)).into())
        .child("+")
}

pub fn modal_button(id: &'static str, label: &'static str, strong: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(zpx(13.))
        .line_height(zpx(30.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(if strong { ink::white() } else { ink::line() }))
        .when(strong, |el| el.bg(rgb(ink::selected())))
        .text_size(zpx(12.))
        .text_color(rgb(ink::white()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::active())))
        .child(label)
}

/// The box of a right-click menu. Its owner closes it on a press outside.
pub fn menu_panel(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .py(zpx(4.))
        .min_w(zpx(180.))
        .bg(rgb(ink::panel()))
        .border_1()
        .border_color(rgb(ink::line()))
        .rounded(zpx(6.))
        .text_size(zpx(12.))
        .occlude()
}

/// One entry of a right-click menu; a disabled one is only dimmed text.
pub fn menu_entry(id: &'static str, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px(zpx(14.))
        .py(zpx(5.))
        .text_color(rgb(if on { ink::white() } else { ink::muted() }))
        .when(on, |el| {
            el.cursor_pointer().hover(|s| s.bg(rgb(ink::selected())))
        })
        .child(label.into())
}

/// Puts a menu where the pointer was, moved as needed to stay inside the window.
pub fn context_menu(at: Point<Pixels>, panel: impl IntoElement) -> impl IntoElement {
    deferred(anchored().position(at).snap_to_window().child(panel))
}

/// A menu that drops below the title it is a sibling of, kept inside the window.
pub fn dropdown(panel: impl IntoElement) -> impl IntoElement {
    div()
        .absolute()
        .top(relative(1.))
        .left_0()
        .child(deferred(anchored().snap_to_window().child(panel)))
}

/// A question over the whole window, which nothing behind it can be clicked through.
pub fn modal_box(
    id: &'static str,
    title: &'static str,
    body: String,
    buttons: impl IntoIterator<Item = Stateful<Div>>,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(ink::scrim()))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(zpx(14.))
                .w(zpx(440.))
                .max_w_full()
                .p(zpx(22.))
                .rounded(zpx(8.))
                .border_1()
                .border_color(rgb(ink::line()))
                .bg(rgb(ink::panel()))
                .child(
                    div()
                        .text_size(zpx(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ink::white()))
                        .child(title),
                )
                .child(div().text_color(rgb(ink::text())).child(body))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(zpx(10.))
                        .children(buttons),
                ),
        )
}

/// A small button told apart by its drawing; an empty label leaves the drawing alone.
pub fn tool_button(
    id: impl Into<ElementId>,
    drawing: Icon,
    label: &str,
    color: u32,
    enabled: bool,
) -> Stateful<Div> {
    let color = if enabled { color } else { ink::disabled() };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(zpx(5.))
        .h(zpx(22.))
        .px(zpx(6.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(ink::line()))
        .text_size(zpx(11.))
        .text_color(rgb(color))
        .when(enabled, |el| {
            el.cursor_pointer().hover(|s| s.bg(rgb(ink::selected())))
        })
        .child(icon(drawing, color))
        .when(!label.is_empty(), |el| el.child(label.to_string()))
}

pub fn small_button(id: impl Into<ElementId>, label: String, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(zpx(8.))
        .line_height(zpx(20.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(ink::line()))
        .text_size(zpx(11.))
        .text_color(rgb(if enabled {
            ink::white()
        } else {
            ink::disabled()
        }))
        .when(enabled, |el| {
            el.cursor_pointer().hover(|s| s.bg(rgb(ink::selected())))
        })
        .child(label)
}

pub fn function_label(state: FunctionState) -> &'static str {
    match state {
        FunctionState::NoContract => tr("Sin contrato", "No contract"),
        FunctionState::Contracts(standing) => standing_label(standing),
    }
}

pub fn standing_marker(standing: Standing) -> Div {
    row()
        .flex_none()
        .justify_center()
        .w(zpx(12.))
        .text_color(rgb(standing_color(standing)))
        .font_weight(FontWeight::BOLD)
        .child(glyph_text(standing))
}

/// Margin and list marker: a hollow ring when nothing is linked, a glyph otherwise.
pub fn marker(state: FunctionState) -> Div {
    match state {
        FunctionState::NoContract => row().flex_none().justify_center().w(zpx(12.)).child(
            div()
                .flex_none()
                .size(zpx(8.))
                .rounded_full()
                .border_1()
                .border_color(rgb(ink::muted())),
        ),
        FunctionState::Contracts(standing) => standing_marker(standing),
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Settings,
    Logo,
    Source,
    Rust,
    Toml,
    Json,
    Markdown,
    Theorem,
    Files,
    File,
    Folder,
    Closed,
    Search,
    Git,
    Close,
    Pin,
    Previous,
    Next,
    Up,
    Down,
    Left,
    Right,
    Refresh,
    Split,
    Unified,
    History,
    Plus,
    Minus,
    Extensions,
}

pub fn icon(icon: Icon, color: u32) -> impl IntoElement {
    sized_icon(icon, color, 1.)
}

/// `scale` times the usual 16 px.
pub fn sized_icon(icon: Icon, color: u32, scale: f32) -> impl IntoElement {
    // Each stroke uses a 16 px grid. The logo pairs two facing pages.
    let lines: &[&[(i8, i8)]] = match icon {
        Icon::Settings => &[
            &[
                (6, 1),
                (10, 1),
                (10, 3),
                (12, 4),
                (14, 3),
                (16, 6),
                (14, 8),
                (16, 10),
                (14, 13),
                (12, 12),
                (10, 13),
                (10, 15),
                (6, 15),
                (6, 13),
                (4, 12),
                (2, 13),
                (0, 10),
                (2, 8),
                (0, 6),
                (2, 3),
                (4, 4),
                (6, 3),
                (6, 1),
            ],
            &[
                (6, 7),
                (7, 6),
                (9, 6),
                (10, 7),
                (10, 9),
                (9, 10),
                (7, 10),
                (6, 9),
                (6, 7),
            ],
        ],
        Icon::Extensions => &[
            &[(1, 4), (7, 4), (7, 15), (1, 15), (1, 4)],
            &[(1, 9), (13, 9), (13, 15), (7, 15)],
            &[(12, 0), (16, 4), (12, 8), (8, 4), (12, 0)],
        ],
        Icon::Pin => &[
            &[(5, 2), (11, 2)],
            &[(6, 2), (6, 7), (4, 10), (12, 10), (10, 7), (10, 2)],
            &[(8, 10), (8, 15)],
        ],
        Icon::Up => &[&[(3, 10), (8, 5), (13, 10)]],
        Icon::Down => &[&[(3, 6), (8, 11), (13, 6)]],
        Icon::Left => &[&[(10, 4), (6, 8), (10, 12)]],
        Icon::Right => &[&[(6, 4), (10, 8), (6, 12)]],
        Icon::Logo => &[
            &[(1, 2), (6, 2), (6, 14), (1, 14), (1, 2)],
            &[(10, 2), (15, 2), (15, 10), (10, 10), (10, 2)],
        ],
        Icon::Rust => &[
            &[(4, 5), (10, 5), (11, 6), (11, 7), (10, 8), (6, 8)],
            &[(6, 5), (6, 11)],
            &[(4, 11), (8, 11)],
            &[(9, 8), (11, 11), (12, 11)],
        ],
        Icon::Toml => &[
            &[(4, 2), (1, 2), (1, 14), (4, 14)],
            &[(12, 2), (15, 2), (15, 14), (12, 14)],
            &[(4, 5), (12, 5)],
            &[(8, 5), (8, 12)],
        ],
        Icon::Json => &[
            &[(6, 1), (4, 2), (4, 6), (2, 8), (4, 10), (4, 14), (6, 15)],
            &[
                (10, 1),
                (12, 2),
                (12, 6),
                (14, 8),
                (12, 10),
                (12, 14),
                (10, 15),
            ],
        ],
        Icon::Markdown => &[
            &[(1, 12), (1, 4), (5, 9), (8, 4), (8, 12)],
            &[(13, 4), (13, 12)],
            &[(10, 9), (13, 12), (16, 9)],
        ],
        Icon::Source => &[
            &[(5, 4), (1, 8), (5, 12)],
            &[(11, 4), (15, 8), (11, 12)],
            &[(10, 1), (6, 15)],
        ],
        Icon::Theorem => &[&[(3, 1), (3, 15)], &[(3, 8), (14, 8)]],
        Icon::Files => &[
            &[(6, 5), (14, 5), (14, 15), (6, 15), (6, 5)],
            &[(3, 11), (2, 11), (2, 1), (10, 1), (10, 3)],
        ],
        Icon::File => &[
            &[(3, 1), (9, 1), (13, 5), (13, 15), (3, 15), (3, 1)],
            &[(9, 1), (9, 5), (13, 5)],
        ],
        Icon::Folder => &[&[(1, 3), (6, 3), (8, 5), (15, 5), (15, 14), (1, 14), (1, 3)]],
        Icon::Closed => &[&[(6, 4), (10, 8), (6, 12)]],
        Icon::Search => &[
            &[
                (6, 1),
                (9, 2),
                (11, 5),
                (11, 8),
                (9, 10),
                (6, 11),
                (3, 10),
                (1, 7),
                (1, 5),
                (3, 2),
                (6, 1),
            ],
            &[(10, 10), (15, 15)],
        ],
        Icon::Git => &[
            &[(2, 1), (5, 1), (5, 4), (2, 4), (2, 1)],
            &[(2, 12), (5, 12), (5, 15), (2, 15), (2, 12)],
            &[(11, 2), (14, 2), (14, 5), (11, 5), (11, 2)],
            &[(4, 4), (4, 12)],
            &[(4, 11), (6, 9), (10, 9), (12, 7), (12, 5)],
        ],
        Icon::Close => &[&[(3, 3), (13, 13)], &[(13, 3), (3, 13)]],
        Icon::Previous => &[&[(4, 10), (8, 6), (12, 10)]],
        Icon::Next => &[&[(4, 6), (8, 10), (12, 6)]],
        Icon::Split => &[
            &[(1, 2), (15, 2), (15, 14), (1, 14), (1, 2)],
            &[(8, 2), (8, 14)],
        ],
        Icon::Unified => &[
            &[(1, 2), (15, 2), (15, 14), (1, 14), (1, 2)],
            &[(4, 6), (12, 6)],
            &[(4, 10), (12, 10)],
        ],
        Icon::History => &[
            &[
                (6, 2),
                (10, 2),
                (13, 4),
                (15, 8),
                (13, 12),
                (10, 14),
                (6, 14),
                (3, 12),
                (1, 8),
                (3, 4),
                (6, 2),
            ],
            &[(8, 5), (8, 8), (11, 10)],
        ],
        Icon::Plus => &[&[(8, 3), (8, 13)], &[(3, 8), (13, 8)]],
        Icon::Minus => &[&[(3, 8), (13, 8)]],
        Icon::Refresh => &[
            &[
                (13, 6),
                (11, 3),
                (8, 2),
                (5, 3),
                (3, 5),
                (2, 8),
                (3, 11),
                (5, 13),
                (8, 14),
                (11, 13),
                (13, 11),
            ],
            &[(13, 2), (13, 6), (9, 6)],
        ],
    };
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = if matches!(icon, Icon::Logo) {
                PathBuilder::fill()
            } else {
                PathBuilder::stroke(zpx(1.5))
            };
            let at = |(x, y): (i8, i8)| {
                bounds.origin + point(zpx(f32::from(x) * scale), zpx(f32::from(y) * scale))
            };
            if matches!(icon, Icon::Rust) {
                // The cog and the R share a 16 px grid and need no installed icon font.
                for i in 0..=32 {
                    let angle = std::f32::consts::TAU * i as f32 / 32.;
                    let radius = if i % 2 == 0 { 7.5 } else { 6. };
                    let p = bounds.origin
                        + point(
                            zpx(8. + radius * angle.cos()),
                            zpx(8. + radius * angle.sin()),
                        );
                    if i == 0 {
                        path.move_to(p);
                    } else {
                        path.line_to(p);
                    }
                }
            }
            for line in lines {
                path.move_to(at(line[0]));
                for &p in &line[1..] {
                    path.line_to(at(p));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size(zpx(16. * scale))
    .flex_none()
}

/// The drop of the Blood logo, at the size of a file icon.
fn blood_logo() -> gpui::Img {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    let logo = LOGO.get_or_init(|| {
        let bytes = include_bytes!("blood.png").to_vec();
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes))
    });
    img(logo.clone()).h(zpx(16.)).w(zpx(11.5))
}

/// The mark of a folder: Blood's build store is outlined in Blood's red.
pub fn folder_icon(path: &std::path::Path) -> Div {
    let blood = path.file_name().is_some_and(|name| name == ".blood");
    let color = if blood { 0xd91f3c } else { ink::muted() };
    row()
        .size(zpx(16.))
        .flex_none()
        .justify_center()
        .child(icon(Icon::Folder, color))
}

/// The mark of a built-in extension, at the size of the list's icons: the tool's logo, or
/// its initials where none is shipped. See `logos/README.md`.
pub fn brand_mark(id: &str) -> Option<Div> {
    macro_rules! logo {
        ($file:literal, $format:ident) => {{
            static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
            let logo = LOGO.get_or_init(|| {
                let bytes = include_bytes!($file).to_vec();
                Arc::new(Image::from_bytes(ImageFormat::$format, bytes))
            });
            img(logo.clone())
        }};
    }
    let frame = row().size(zpx(32.)).justify_center();
    let shown = |logo: gpui::Img| Some(row().size(zpx(32.)).justify_center().child(logo));
    let initials = |text: &'static str, color: u32| {
        Some(
            row().size(zpx(32.)).justify_center().child(
                row()
                    .size(zpx(28.))
                    .justify_center()
                    .rounded(zpx(6.))
                    .bg(rgb(color))
                    .text_color(rgb(0xffffff))
                    .text_size(zpx(12.))
                    .font_weight(FontWeight::BOLD)
                    .child(text),
            ),
        )
    };
    let square = |logo: gpui::Img| logo.size(zpx(28.));
    match id {
        "stack-rust" | "rust" | "rust-lsp" | "rust-tests" => {
            shown(square(logo!("logos/rust.svg", Svg)))
        }
        "stack-typescript" | "typescript" | "typescript-lsp" => {
            shown(square(logo!("logos/typescript.svg", Svg)))
        }
        "vitest" => shown(square(logo!("logos/vitest.svg", Svg))),
        "bun" => shown(square(logo!("logos/bun.svg", Svg))),
        "stack-blood" | "blood" | "blood-lsp" | "blood-tests" => {
            Some(frame.child(logo!("blood.png", Png).h(zpx(32.)).w(zpx(23.))))
        }
        "stack-lean" | "lean" | "lean-lsp" | "lean-coloring" => initials("L∀", 0x1f6feb),
        "aeneas-lean" => initials("Æ", 0x8250df),
        "tla-ts" => initials("TLA", 0x0e7490),
        "cargo" => initials("Cg", 0x8b5a2b),
        "flint" => initials("Fl", 0x57606a),
        "monochrome" => initials("M", 0x3d444d),
        _ => None,
    }
}

/// Icons from the installed extensions, set once before the window opens.
static FILE_ICONS: OnceLock<Icons<Arc<Image>>> = OnceLock::new();

pub fn set_file_icons(icons: Icons<Arc<IconImage>>) {
    let _ = FILE_ICONS.set(icons.map(|icon| {
        let format = match icon.kind {
            IconKind::Svg => ImageFormat::Svg,
            IconKind::Png => ImageFormat::Png,
        };
        Arc::new(Image::from_bytes(format, icon.bytes.clone()))
    }));
}

/// The same mark in the tree, quick open, results and file headings. An extension's icon
/// replaces the built-in mark, which stays if the image cannot be drawn.
pub fn file_icon(path: &std::path::Path) -> Div {
    let Some(custom) = FILE_ICONS.get().and_then(|icons| icons.find(path)) else {
        return built_in_icon(path);
    };
    let path = path.to_path_buf();
    row().size(zpx(16.)).flex_none().justify_center().child(
        img(custom.clone())
            .size(zpx(16.))
            .with_fallback(move || built_in_icon(&path).into_any_element()),
    )
}

fn built_in_icon(path: &std::path::Path) -> Div {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mark = row().size(zpx(16.)).flex_none().justify_center();
    let label = |text: &'static str, bg: u32, fg: u32| {
        row()
            .size(zpx(16.))
            .flex_none()
            .justify_center()
            .rounded(zpx(2.))
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .font_weight(FontWeight::BOLD)
            .text_size(zpx(if text.len() == 1 { 13. } else { 10. }))
            .line_height(zpx(16.))
            .child(text)
    };
    match ext.as_str() {
        "rs" => mark.child(icon(Icon::Rust, 0xf3a17e)),
        "toml" => mark.child(icon(Icon::Toml, 0xf28f79)),
        "blood" => mark.child(blood_logo()),
        "js" | "jsx" | "mjs" | "cjs" => label("JS", 0xf7df1e, ink::page()),
        "ts" | "tsx" | "mts" | "cts" => label("TS", 0x3178c6, ink::white()),
        "c" | "h" => label("C", 0x5886b2, ink::white()),
        "cpp" | "hpp" | "cc" | "cxx" => label("C+", 0x346aac, ink::white()),
        "lean" => mark.child(icon(Icon::Theorem, 0x91bef9)),
        "json" | "jsonc" => mark.child(icon(Icon::Json, 0xe4c470)),
        "md" | "mdx" => mark.child(icon(Icon::Markdown, 0x80bfff)),
        "py" => label("Py", 0x356a98, 0xffdf68),
        "go" => label("Go", 0x71d7ee, ink::page()),
        "css" => label("#", 0x7651b0, ink::white()),
        "html" | "htm" => mark.child(icon(Icon::Source, 0xff8259)),
        "yml" | "yaml" => label("Y", 0xbd405b, ink::white()),
        "sh" | "bash" | "zsh" => label("$", 0x408153, ink::white()),
        "lock" => label("L", 0x565656, ink::white()),
        _ => mark.child(icon(Icon::File, ink::muted())),
    }
}

/// GPUI highlights for one line. Only color, bold and italic are used.
pub type Highlights = Vec<(Range<usize>, HighlightStyle)>;

pub fn variable_highlights(
    spans: &[(Range<usize>, usize)],
    fragment: &Range<usize>,
) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
    let start = spans.partition_point(|(r, _)| r.start < fragment.start);
    let end = spans.partition_point(|(r, _)| r.end <= fragment.end);
    let offset = fragment.start;
    spans[start..end].iter().map(move |(range, id)| {
        (
            range.start - offset..range.end - offset,
            HighlightStyle {
                color: Some(rgb(ink::variables()[id % ink::variables().len()]).into()),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            },
        )
    })
}

pub fn line_highlights(spans: &LineSpans) -> Highlights {
    spans
        .iter()
        .map(|s| {
            let style = HighlightStyle {
                color: s.color.map(|c| rgb(c).into()),
                font_weight: s.bold.then_some(FontWeight::BOLD),
                font_style: s.italic.then_some(FontStyle::Italic),
                ..Default::default()
            };
            (s.start..s.end, style)
        })
        .collect()
}

/// GPUI highlights for a multi-line `text`, with offsets into the whole text.
pub fn text_highlights(text: &str, lines: &[LineSpans]) -> Highlights {
    let mut at = 0;
    let mut out = Vec::new();
    for (piece, spans) in text.split_inclusive('\n').zip(lines) {
        out.extend(
            line_highlights(spans)
                .into_iter()
                .map(|(r, style)| (r.start + at..r.end + at, style)),
        );
        at += piece.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::domain::highlight::Span;

    fn span(start: usize, end: usize, color: Option<u32>, bold: bool, italic: bool) -> Span {
        Span {
            start,
            end,
            color,
            bold,
            italic,
        }
    }

    #[test]
    fn spans_become_color_bold_and_italic_only() {
        let got = line_highlights(&vec![
            span(0, 2, Some(0xff0000), true, false),
            span(3, 5, None, false, true),
        ]);
        assert_eq!(got[0].0, 0..2);
        assert_eq!(got[0].1.color, Some(rgb(0xff0000).into()));
        assert_eq!(got[0].1.font_weight, Some(FontWeight::BOLD));
        assert_eq!(got[0].1.font_style, None);
        assert_eq!(got[0].1.background_color, None);
        assert_eq!(got[1].0, 3..5);
        assert_eq!(got[1].1.color, None);
        assert_eq!(got[1].1.font_weight, None);
        assert_eq!(got[1].1.font_style, Some(FontStyle::Italic));
    }

    #[test]
    fn multi_line_offsets_count_the_terminators() {
        let text = "ab\r\ncd\n\nef";
        let lines = vec![
            vec![span(0, 2, Some(1), false, false)],
            vec![span(1, 2, Some(2), false, false)],
            vec![],
            vec![span(0, 1, Some(3), false, false)],
        ];
        let ranges: Vec<_> = text_highlights(text, &lines)
            .into_iter()
            .map(|h| h.0)
            .collect();
        assert_eq!(ranges, vec![0..2, 5..6, 8..9]);
        assert_eq!(&text[5..6], "d");
        assert_eq!(&text[8..9], "e");
    }

    #[test]
    fn no_spans_means_no_highlights() {
        assert!(line_highlights(&Vec::new()).is_empty());
        assert!(text_highlights("a\nb", &[]).is_empty());
    }

    const STATES: [StatementState; 5] = [
        StatementState::NoBaseline,
        StatementState::Unchanged,
        StatementState::Changed,
        StatementState::New,
        StatementState::Ambiguous,
    ];

    #[test]
    fn statement_badges_have_the_agreed_labels() {
        let labels: Vec<_> = STATES.iter().map(|s| statement_label(*s)).collect();
        assert_eq!(
            labels,
            ["Sin base", "Sin cambios", "Cambió", "Nuevo", "Ambiguo"]
        );
    }

    #[test]
    fn statement_glyphs_are_distinct_from_each_other_and_from_standing_glyphs() {
        let mut glyphs: Vec<_> = STATES.iter().map(|s| statement_glyph(*s)).collect();
        glyphs.extend(
            [
                Standing::Proved,
                Standing::HasSorry,
                Standing::Failed,
                Standing::Stale,
                Standing::Unverified,
            ]
            .map(glyph_text),
        );
        let mut unique = glyphs.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), glyphs.len(), "{glyphs:?}");
        assert!(glyphs.iter().all(|g| !g.is_empty()));
    }

    const STANDINGS: [Standing; 5] = [
        Standing::Proved,
        Standing::HasSorry,
        Standing::Failed,
        Standing::Stale,
        Standing::Unverified,
    ];

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let c = ((color >> shift) & 0xff) as f64 / 255.;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn variable_colors_are_distinct_and_readable_on_the_theorem_background() {
        for (i, color) in ink::variables().iter().enumerate() {
            assert!(!ink::variables()[..i].contains(color));
            assert!(contrast(*color, 0x0d0d0d) >= 4.5);
        }
    }

    #[test]
    fn every_state_color_is_readable_on_page_and_panel() {
        let mut colors: Vec<u32> = STANDINGS.map(standing_color).to_vec();
        colors.push(function_state_color(FunctionState::NoContract));
        colors.extend(STATES.map(statement_color));
        for color in colors {
            for background in [ink::page(), ink::panel()] {
                let ratio = contrast(color, background);
                assert!(ratio >= 4.5, "{color:06x} on {background:06x}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn standing_colors_follow_the_agreed_palette() {
        assert_eq!(standing_color(Standing::Proved), ink::green());
        assert_eq!(standing_color(Standing::HasSorry), ink::amber());
        assert_eq!(standing_color(Standing::Failed), ink::red());
        assert_eq!(standing_color(Standing::Stale), ink::blue());
        assert_eq!(standing_color(Standing::Unverified), ink::slate());
        assert_eq!(
            function_state_color(FunctionState::NoContract),
            ink::muted()
        );
        for s in STANDINGS {
            assert_eq!(
                function_state_color(FunctionState::Contracts(s)),
                standing_color(s)
            );
        }
        let mut distinct: Vec<_> = STANDINGS.map(standing_color).to_vec();
        distinct.push(ink::muted());
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 6);
    }

    #[test]
    fn only_accepted_statements_are_green_and_the_rest_are_grey() {
        assert_eq!(statement_color(StatementState::Unchanged), ink::green());
        assert_eq!(
            statement_color(StatementState::Unchanged),
            standing_color(Standing::Proved)
        );
        for s in [
            StatementState::NoBaseline,
            StatementState::Changed,
            StatementState::New,
            StatementState::Ambiguous,
        ] {
            assert_eq!(statement_color(s), ink::muted(), "{s:?}");
        }
    }

    #[test]
    fn every_state_keeps_its_glyph_and_label() {
        let glyphs: Vec<_> = STANDINGS.map(glyph_text).to_vec();
        assert_eq!(glyphs, ["✓", "!", "✕", "~", "?"]);
        let labels: Vec<_> = STANDINGS.map(standing_label).to_vec();
        assert_eq!(
            labels,
            [
                "Probada",
                "Con sorry",
                "Fallida",
                "Desactualizada",
                "Sin verificar"
            ]
        );
        let glyphs: Vec<_> = STATES.map(statement_glyph).to_vec();
        assert_eq!(glyphs, ["∅", "=", "≠", "+", "≈"]);
    }
}
