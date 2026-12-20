//! GPUI presentation of a review. Consumes review data without reading files or running Lean.
mod panes;
mod style;

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::cli::Mode;
use gpui::{
    App, Application, Bounds, Context, Div, FocusHandle, FontWeight, KeyDownEvent,
    PathPromptOptions, ScrollHandle, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use proofview_core::application::{
    review::{LineMark, Review},
    workspace::Target,
};
use style::*;

/// Blocking capabilities supplied by the composition root. The window runs them on the
/// background executor and never touches the filesystem itself.
pub struct Services {
    pub discover: Discover,
    pub load: Load,
}

pub type Discover = Arc<dyn Fn(&Path) -> io::Result<Vec<Target>> + Send + Sync>;
pub type Load = Arc<dyn Fn(&Target) -> io::Result<Review> + Send + Sync>;

#[derive(Clone, Copy, PartialEq)]
enum View {
    Rust,
    Both,
    Lean,
}

struct ReviewView {
    services: Arc<Services>,
    root: Option<PathBuf>,
    targets: Vec<Target>,
    current: Option<usize>,
    /// Message for the last workspace or file that could not be loaded.
    notice: Option<String>,
    /// Bumped by every request so a slow answer cannot replace a newer one.
    epoch: u64,
    review: Review,
    /// `review.source` split once per load, so a frame clones handles instead of text.
    lines: Vec<SharedString>,
    /// GPUI highlights built once per load from the review's spans: one entry per line.
    line_styles: Vec<Highlights>,
    /// `[function][contract]`: highlights over the whole statement text.
    statement_styles: Vec<Vec<Highlights>>,
    /// Key `c`: the colors of the installed theme, or the plain monochrome look.
    colors: bool,
    marks: Vec<LineMark>,
    /// Functions per mark for the footer: linked, without contract, with `sorry`.
    counts: [usize; 3],
    mono: &'static str,
    view: View,
    selected: usize,
    code: ScrollHandle,
    contracts: ScrollHandle,
    focus: FocusHandle,
}

fn neighbor(index: usize, count: usize, step: isize) -> Option<usize> {
    index.checked_add_signed(step).filter(|&i| i < count)
}

fn empty_review() -> Review {
    Review {
        source: String::new(),
        linked: Vec::new(),
        source_spans: Vec::new(),
        statement_spans: Vec::new(),
    }
}

impl ReviewView {
    fn target(&self) -> Option<&Target> {
        self.current.and_then(|i| self.targets.get(i))
    }

    fn rust_label(&self) -> String {
        self.target()
            .map_or_else(String::new, |t| t.rust.display().to_string())
    }

    fn lean_label(&self) -> String {
        match self.target().map(|t| t.lean.as_slice()) {
            Some([only]) => only.display().to_string(),
            Some([]) => "Sin archivos Lean".into(),
            Some(many) => format!("{} archivos Lean", many.len()),
            None => String::new(),
        }
    }

    fn title(&self) -> String {
        match (self.target(), &self.root) {
            (Some(t), _) => t.module.clone(),
            (None, Some(root)) => root.display().to_string(),
            (None, None) => "Sin workspace".into(),
        }
    }

    fn pick_workspace(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Abrir workspace".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(root) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| this.open_workspace(root, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn open_workspace(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.epoch += 1;
        let epoch = self.epoch;
        let discover = self.services.discover.clone();
        let searched = root.clone();
        let found = cx
            .background_executor()
            .spawn(async move { discover(&searched) });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match found {
                    Ok(targets) => {
                        this.root = Some(root);
                        this.targets = targets;
                        this.notice = None;
                        this.open_target(0, cx);
                    }
                    Err(e) => {
                        this.notice = Some(format!("No se pudo abrir {}: {e}", root.display()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_target(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(target) = self.targets.get(index).cloned() else {
            return;
        };
        self.epoch += 1;
        let epoch = self.epoch;
        let load = self.services.load.clone();
        let loading = target.clone();
        let loaded = cx
            .background_executor()
            .spawn(async move { load(&loading) });
        cx.spawn(async move |this, cx| {
            let loaded = loaded.await;
            this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match loaded {
                    Ok(review) => {
                        this.marks = review
                            .linked
                            .iter()
                            .map(|l| review.mark(l.function.line))
                            .collect();
                        this.counts = [LineMark::Linked, LineMark::NoContract, LineMark::HasSorry]
                            .map(|mark| this.marks.iter().filter(|&&m| m == mark).count());
                        this.lines = review.source.lines().map(SharedString::new).collect();
                        this.line_styles =
                            review.source_spans.iter().map(line_highlights).collect();
                        this.statement_styles = review
                            .linked
                            .iter()
                            .zip(&review.statement_spans)
                            .map(|(l, spans)| {
                                l.contracts
                                    .iter()
                                    .zip(spans)
                                    .map(|(c, lines)| text_highlights(&c.statement, lines))
                                    .collect()
                            })
                            .collect();
                        this.review = review;
                        this.current = Some(index);
                        this.selected = 0;
                        this.notice = None;
                        this.code.scroll_to_top_of_item(0);
                        this.contracts.scroll_to_top_of_item(0);
                    }
                    Err(e) => {
                        this.notice =
                            Some(format!("No se pudo leer {}: {e}", target.rust.display()));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select(&mut self, index: usize, reveal: View, cx: &mut Context<Self>) {
        self.selected = index;
        // Keep the row under the pointer still. Keyboard navigation reveals both sides.
        if reveal != View::Lean {
            let line = self.review.linked[index].function.line;
            self.code.scroll_to_top_of_item(line.saturating_sub(4));
        }
        if reveal != View::Rust {
            self.contracts.scroll_to_top_of_item(index);
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let step = match event.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            "c" => {
                self.colors = !self.colors;
                cx.notify();
                return;
            }
            "1" | "2" | "3" => {
                self.view = match event.keystroke.key.as_str() {
                    "1" => View::Rust,
                    "3" => View::Lean,
                    _ => View::Both,
                };
                cx.notify();
                return;
            }
            _ => return,
        };
        if let Some(i) = neighbor(self.selected, self.review.linked.len(), step) {
            self.select(i, View::Both, cx);
        }
    }

    fn toolbar(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let views = [
            (View::Rust, "Rust"),
            (View::Both, "Ambos"),
            (View::Lean, "Lean"),
        ];
        row()
            .flex_none()
            .h(px(56.))
            .px(px(20.))
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap(px(9.))
                    .text_color(rgb(WHITE))
                    .font_family(self.mono)
                    .font_weight(FontWeight::BOLD)
                    .child(icon(Icon::Logo, WHITE))
                    .when(wide, |el| el.child("PROOFVIEW")),
            )
            .child(separator())
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(self.mono)
                    .child(self.title()),
            )
            .child(
                div()
                    .id("open-workspace")
                    .flex_none()
                    .px(px(13.))
                    .line_height(px(30.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .text_size(px(12.))
                    .text_color(rgb(WHITE))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_workspace(cx)))
                    .child("Abrir…"),
            )
            .child(
                row()
                    .flex_none()
                    .p(px(3.))
                    .rounded(px(6.))
                    .bg(rgb(0x171717))
                    .children(views.into_iter().map(|(view, label)| {
                        div()
                            .id(label)
                            .px(px(13.))
                            .line_height(px(26.))
                            .rounded(px(4.))
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .cursor_pointer()
                            .when(view == self.view, |el| {
                                el.bg(rgb(0x363636)).text_color(rgb(WHITE))
                            })
                            .when(view != self.view, |el| {
                                el.hover(|s| s.bg(rgb(SELECTED)).text_color(rgb(WHITE)))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.view = view;
                                cx.notify();
                            }))
                            .child(label)
                    })),
            )
    }

    fn footer(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let count = self.review.linked.len();
        let nav = [(-1, Icon::Previous), (1, Icon::Next)];
        row()
            .flex_none()
            .h(px(42.))
            .px(px(20.))
            .gap(px(14.))
            .border_t_1()
            .border_color(rgb(LINE))
            .text_color(rgb(MUTED))
            .text_size(px(12.))
            .when(wide && count > 0, |el| {
                el.children(
                    [LineMark::Linked, LineMark::NoContract, LineMark::HasSorry]
                        .into_iter()
                        .zip(self.counts)
                        .map(|(mark, n)| {
                            let label = match mark {
                                LineMark::Linked if n == 1 => "vinculada",
                                LineMark::Linked => "vinculadas",
                                LineMark::NoContract => "sin contrato",
                                _ => "con sorry",
                            };
                            row()
                                .gap(px(7.))
                                .child(marker(mark))
                                .child(format!("{n} {label}"))
                        }),
                )
                .child(separator())
            })
            .child("Pruebas sin verificar")
            .child(separator())
            .child(if self.colors {
                "Color (c)"
            } else {
                "Sin color (c)"
            })
            .child(div().flex_1())
            .when(count > 0, |el| {
                el.child(format!("Función {} de {count}", self.selected + 1))
            })
            .when(count > 1, |el| {
                el.child(row().gap(px(4.)).children(nav.into_iter().enumerate().map(
                    |(id, (step, arrow))| {
                        let target = neighbor(self.selected, count, step);
                        row()
                            .id(("nav", id))
                            .justify_center()
                            .size(px(28.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(icon(arrow, if target.is_some() { WHITE } else { 0x606060 }))
                            .when_some(target, |el, i| {
                                el.cursor_pointer().hover(|s| s.bg(rgb(SELECTED))).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.select(i, View::Both, cx)
                                    }),
                                )
                            })
                    },
                )))
            })
    }
}

impl ReviewView {
    fn file_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.root.clone().unwrap_or_default();
        div()
            .id("files")
            .flex_none()
            .w(px(260.))
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .children(self.targets.iter().enumerate().map(|(index, target)| {
                let active = self.current == Some(index);
                let shown = target.rust.strip_prefix(&root).unwrap_or(&target.rust);
                div()
                    .id(("file", index))
                    .px(px(16.))
                    .py(px(9.))
                    .border_l_2()
                    .border_color(if active { rgb(WHITE) } else { rgb(PANEL) })
                    .cursor_pointer()
                    .when(active, |el| el.bg(rgb(SELECTED)).text_color(rgb(WHITE)))
                    .when(!active, |el| el.hover(|s| s.bg(rgb(0x191919))))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_target(index, cx)))
                    .child(
                        div()
                            .truncate()
                            .font_family(self.mono)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(target.module.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(shown.display().to_string()),
                    )
            }))
    }

    fn empty_state(&self) -> Div {
        let message = self
            .notice
            .clone()
            .unwrap_or_else(|| "Elegí la carpeta de un workspace con “Abrir…”.".into());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .p(px(20.))
            .text_color(rgb(MUTED))
            .child(message)
            .child("Convención: código en src/ y contratos Lean en verification/.")
    }
}

impl Render for ReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = window.viewport_size().width;
        let stacked = width < px(880.);
        div()
            .id("review")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PAGE))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .line_height(px(20.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.toolbar(width >= px(540.), cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(width >= px(720.) && self.targets.len() > 1, |el| {
                        el.child(self.file_list(cx))
                    })
                    .child(match self.current {
                        Some(_) => div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .when(stacked, |el| el.flex_col())
                            .when(self.view != View::Lean, |el| el.child(self.source(cx)))
                            .when(self.view != View::Rust, |el| {
                                el.child(self.lean(stacked, cx))
                            }),
                        None => self.empty_state(),
                    }),
            )
            .child(self.footer(width >= px(720.), cx))
    }
}

/// Opens the review window and blocks until it closes.
pub fn run(mode: Mode, services: Services) {
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
        let fonts = cx.text_system().all_font_names();
        let mono = [
            "JetBrains Mono",
            "JetBrainsMono Nerd Font",
            "Adwaita Mono",
            "Menlo",
            "Consolas",
            "Liberation Mono",
        ]
        .into_iter()
        .find(|name| fonts.iter().any(|font| font == name))
        .unwrap_or("DejaVu Sans Mono");
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(380.), px(360.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Proofview".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        focus.focus(window);
                        ReviewView {
                            services: Arc::new(services),
                            root: None,
                            targets: Vec::new(),
                            current: None,
                            notice: None,
                            epoch: 0,
                            review: empty_review(),
                            lines: Vec::new(),
                            line_styles: Vec::new(),
                            statement_styles: Vec::new(),
                            colors: true,
                            marks: Vec::new(),
                            counts: [0; 3],
                            mono,
                            selected: 0,
                            view: View::Both,
                            focus,
                            code: ScrollHandle::new(),
                            contracts: ScrollHandle::new(),
                        }
                    })
                },
            )
            .expect("failed to open window");
        window
            .update(cx, |view, _, cx| match mode {
                Mode::Workspace(Some(root)) => view.open_workspace(root, cx),
                Mode::Workspace(None) => view.pick_workspace(cx),
                // `main` runs an install and exits before a window opens.
                Mode::Install(_) => {}
                Mode::Files(target) => {
                    view.targets = vec![target];
                    view.open_target(0, cx);
                }
            })
            .ok();
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_stops_at_either_end_and_handles_empty_reviews() {
        assert_eq!(neighbor(0, 0, 1), None);
        assert_eq!(neighbor(0, 1, -1), None);
        assert_eq!(neighbor(0, 1, 1), None);
        assert_eq!(neighbor(0, 3, 1), Some(1));
        assert_eq!(neighbor(2, 3, -1), Some(1));
        assert_eq!(neighbor(2, 3, 1), None);
    }

    #[test]
    fn margin_distinguishes_links_from_checks() {
        assert_eq!(status(LineMark::NoContract), "Sin contrato");
        assert_eq!(status(LineMark::HasSorry), "Con sorry");
        assert_eq!(status(LineMark::Linked), "Vinculada");
    }
}
