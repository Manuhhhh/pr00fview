//! Markdown files and licenses as their reader sees them. The footer button goes from the text to the page
//! and back; the page follows the edits, saved or not.
use super::settings::zpx;
use super::style::*;
use super::terminals::footer_button;
use super::theme::{self, Face, ink};
use super::{Context, ReviewView, View, backdrop, localize, scrollbar, tr};
use gpui::Entity;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Div, FontStyle, FontWeight, HighlightStyle,
    InteractiveText, ListAlignment, ListOffset, ListState, ObjectFit, Pixels, RenderImage,
    SharedString, Stateful, StrikethroughStyle, StyledImage, StyledText, UnderlineStyle, Window,
    canvas, div, img, list, prelude::*, px, rgb,
};
use pr00fview_core::domain::{
    license,
    markdown::{Block, Destination, Prose, destination, fence_suffix, heading_at, is_markdown},
};
use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// How wide a line of the page gets, so it stays comfortable to read.
const PAGE_WIDTH: f32 = 860.;

pub(super) struct Reader {
    /// Markdown files open as a page. The footer button changes it for the next ones too.
    on: bool,
    /// The file shown as text all the same, until another is opened.
    as_text: Option<PathBuf>,
    page: Option<Page>,
    /// The file and text being read, and the epoch that guards their arrival.
    reading: Option<(PathBuf, String)>,
    epoch: u64,
    list: ListState,
    /// How wide the page was when nothing beside it moved.
    width: Rc<Cell<Pixels>>,
}

struct Page {
    path: PathBuf,
    text: String,
    blocks: Vec<Block>,
    /// The colors of each piece of code, by its language and text.
    colors: HashMap<(String, String), Highlights>,
    /// The images that could be read, by what the document calls them.
    images: HashMap<String, Arc<RenderImage>>,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            on: true,
            as_text: None,
            page: None,
            reading: None,
            epoch: 0,
            // Measured whole, so its scrollbar does not change while it is scrolled.
            list: ListState::new(0, ListAlignment::Top, px(600.)).measure_all(),
            width: Rc::default(),
        }
    }
}

impl Reader {
    pub(super) fn list(&self) -> &ListState {
        &self.list
    }

    /// Shows `path` as text, leaving the choice for the other files as it is.
    pub(super) fn show_text(&mut self, path: &Path) {
        self.as_text = Some(path.to_owned());
    }

    /// Called when `path` is opened. One with nothing to show is there to be written.
    pub(super) fn opened(&mut self, path: &Path, text: &str) {
        self.as_text = text.trim().is_empty().then(|| path.to_owned());
    }
}

/// Every piece of code and image source of a document, however deep.
fn gather(blocks: &[Block], codes: &mut Vec<(String, String)>, images: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Code { language, text } => codes.push((language.clone(), text.clone())),
            Block::Image { source, .. } => images.push(source.clone()),
            Block::Quote(blocks) => gather(blocks, codes, images),
            Block::List { items, .. } => {
                for item in items {
                    gather(&item.blocks, codes, images);
                }
            }
            _ => {}
        }
    }
}

impl ReviewView {
    /// The Markdown file or license in the code pane, relative to the workspace.
    fn markdown_file(&self) -> Option<&Path> {
        if self.terminals.shown || self.settings_shown() || self.code_covered() {
            return None;
        }
        let path = &self.editor.as_ref()?.path;
        let relative = self.root.as_ref().and_then(|r| path.strip_prefix(r).ok());
        Some(relative.unwrap_or(path)).filter(|path| is_markdown(path) || license::is_license(path))
    }

    pub(super) fn markdown_shown(&self) -> bool {
        let as_text = self.markdown.as_text.as_deref();
        self.markdown.on
            && self.markdown_file().is_some()
            && self.editor.as_ref().map(|d| d.path.as_path()) != as_text
    }

    pub(super) fn toggle_markdown(&mut self, cx: &mut Context<Self>) {
        self.markdown.on = !self.markdown_shown();
        self.markdown.as_text = None;
        self.find.open = false;
        if self.view == View::Lean {
            self.view = View::Both;
        }
        // The editor leaves the screen: what is typed must not reach it.
        self.refocus = true;
        cx.notify();
    }

    /// The footer button that goes between the text and the page.
    pub(super) fn markdown_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.markdown_file()?;
        let (mark, label, color) = match self.markdown_shown() {
            true => (Icon::File, tr("Editar texto", "Edit text"), ink::amber()),
            false => (Icon::Eye, tr("Vista previa", "Preview"), ink::muted()),
        };
        Some(
            footer_button("footer-markdown", mark, label, color)
                .on_click(cx.listener(|v, _, _, cx| v.toggle_markdown(cx))),
        )
    }

    /// Reads the text on screen again when the page is not of it.
    pub(super) fn prepare_markdown(&mut self, cx: &mut Context<Self>) {
        if !self.markdown_shown() {
            return;
        }
        let (Some(draft), Some(file)) = (&self.editor, self.markdown_file()) else {
            return;
        };
        let text = draft.editor.read(cx).text();
        let same = |path: &Path, read: &str| path == draft.path && read == text;
        let read = self.markdown.page.as_ref();
        if match &self.markdown.reading {
            Some((path, read)) => same(path, read),
            None => read.is_some_and(|p| same(&p.path, &p.text)),
        } {
            return;
        }
        let (path, text, file) = (draft.path.clone(), text.to_owned(), file.to_owned());
        // While the same file is edited its images stay; another file reads its own.
        let known: Vec<String> = read
            .filter(|p| p.path == path)
            .map(|p| p.images.keys().cloned().collect())
            .unwrap_or_default();
        self.markdown.epoch += 1;
        let epoch = self.markdown.epoch;
        self.markdown.reading = Some((path.clone(), text.clone()));
        let services = self.services.clone();
        let root = self.root.clone();
        let job = cx.background_executor().spawn(async move {
            let blocks = match license::is_license(&file) {
                true => license::blocks(&text),
                false => (services.markdown)(&text),
            };
            let (mut codes, mut sources) = (Vec::new(), Vec::new());
            gather(&blocks, &mut codes, &mut sources);
            let colors = codes
                .into_iter()
                .filter(|(language, _)| !language.is_empty())
                .map(|(language, code)| {
                    let spans = (services.highlight)(&fence_suffix(&language), &code);
                    let colors = text_highlights(&code, &spans);
                    ((language, code), colors)
                })
                .collect();
            let mut images = HashMap::new();
            for source in &sources {
                if known.contains(source) || images.contains_key(source) {
                    continue;
                }
                if let Some(Destination::File(path)) = destination(source, &file)
                    && let Some(root) = &root
                    && let Ok(picture) = services.pictures.load(&root.join(path))
                    && let Some(image) = backdrop::render_image(picture)
                {
                    images.insert(source.clone(), image);
                }
            }
            let page = Page {
                path,
                text,
                blocks,
                colors,
                images,
            };
            (page, sources)
        });
        cx.spawn(async move |this, cx| {
            let (page, sources) = job.await;
            this.update(cx, |v, cx| {
                if v.markdown.epoch == epoch {
                    v.markdown.reading = None;
                    v.show_page(page, &sources, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_page(&mut self, mut page: Page, sources: &[String], cx: &mut Context<Self>) {
        let list = &self.markdown.list;
        let top = list.logical_scroll_top();
        list.reset(page.blocks.len());
        if let Some(old) = self.markdown.page.take() {
            let same = old.path == page.path;
            if same {
                list.scroll_to(top);
            }
            for (source, image) in old.images {
                if same && sources.contains(&source) {
                    page.images.entry(source).or_insert(image);
                } else {
                    cx.drop_image(image, None);
                }
            }
        }
        self.markdown.page = Some(page);
        cx.notify();
    }

    /// The page, in the place of the editor.
    pub(super) fn markdown_page(&self, cx: &mut Context<Self>) -> Div {
        let bar = scrollbar::scrollbar(
            "markdown-bar",
            scrollbar::Scrolled::List(self.markdown.list.clone()),
        );
        let size = theme::text_size(14.);
        // While a panel slides the page keeps its width: measuring it whole in every frame
        // would stop the slide.
        let settled = self.markdown.width.clone();
        let sliding = self.layout.checks.sliding || self.side.sliding;
        let held = Some(settled.get()).filter(|width| sliding && *width > px(0.));
        self.text_surface(ink::page(), div().flex_1().min_h_0())
            .text_size(zpx(size))
            .line_height(zpx(size * 1.65))
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| {
                        if !sliding {
                            settled.set(bounds.size.width);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                list(
                    self.markdown.list.clone(),
                    cx.processor(|v, at: usize, _, cx| v.markdown_block(at, cx)),
                )
                .size_full()
                .when_some(held, |el, width| el.w(width)),
            )
            .child(bar)
    }

    fn markdown_block(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let open = self.editor.as_ref().map(|d| &d.path);
        // Until it is read, the page of the file before must not pass for this one's.
        let page = self.markdown.page.as_ref();
        let Some(page) = page.filter(|p| Some(&p.path) == open) else {
            return div().into_any_element();
        };
        let Some(block) = page.blocks.get(at) else {
            return div().into_any_element();
        };
        let view = cx.entity().downgrade();
        let painter = Painter {
            view: self,
            colors: &page.colors,
            images: &page.images,
            at,
            texts: Cell::new(0),
            select: None,
            selectable: Cell::new(0),
            follow: Arc::new(move |link, _, cx| {
                view.update(cx, |v, cx| v.follow_markdown(link, cx)).ok();
            }),
        };
        div()
            .w_full()
            .px(zpx(28.))
            .when(at == 0, |el| el.pt(zpx(24.)))
            .when(at + 1 == page.blocks.len(), |el| el.pb(zpx(48.)))
            .child(
                div()
                    .w_full()
                    .max_w(zpx(PAGE_WIDTH))
                    .mx_auto()
                    .pb(zpx(14.))
                    .child(painter.block(block)),
            )
            .into_any_element()
    }

    fn follow_markdown(&mut self, link: &str, cx: &mut Context<Self>) {
        let Some(file) = self.markdown_file() else {
            return;
        };
        match destination(link, file) {
            Some(Destination::Web(address)) => cx.open_url(&address),
            Some(Destination::Heading(name)) => {
                let page = self.markdown.page.as_ref();
                if let Some(at) = page.and_then(|p| heading_at(&p.blocks, &name)) {
                    self.markdown.list.scroll_to(ListOffset {
                        item_ix: at,
                        offset_in_item: px(0.),
                    });
                }
            }
            Some(Destination::File(path)) => self.browse(path, None, cx),
            None => {
                self.notice = Some(localize!(
                    "El enlace no lleva a un archivo del proyecto: {link}",
                    "The link does not lead to a file of the project: {link}"
                ))
            }
        }
        cx.notify();
    }
}

type Follow = Arc<dyn Fn(&str, &mut Window, &mut App)>;

/// The blocks of a text that is not a file, such as what an agent said. Web links open here.
/// The selectable chat text handles file links and leaves embedded images unloaded.
pub(super) fn message(
    view: &ReviewView,
    at: usize,
    blocks: &[Block],
    select: (Entity<ReviewView>, usize),
    fading: impl Fn(usize) -> Option<Duration>,
) -> Div {
    let (colors, images) = (HashMap::new(), HashMap::new());
    let painter = Painter {
        view,
        colors: &colors,
        images: &images,
        at,
        texts: Cell::new(0),
        select: Some(select),
        selectable: Cell::new(0),
        follow: Arc::new(|link, _, cx| {
            if let Some(Destination::Web(address)) = destination(link, Path::new("")) {
                cx.open_url(&address);
            }
        }),
    };
    painter
        .column()
        .children(blocks.iter().enumerate().map(|(nth, block)| {
            let shown = painter.block(block);
            let Some(wait) = fading(nth) else {
                return shown;
            };
            let whole = wait + FADE;
            let waits = wait.as_secs_f32() / whole.as_secs_f32();
            div()
                .child(shown)
                .with_animation(
                    ("agent-fade", nth),
                    Animation::new(whole),
                    move |el, done| el.opacity(((done - waits) / (1. - waits)).clamp(0., 1.)),
                )
                .into_any_element()
        }))
}

/// How long a block an agent just said takes to appear.
pub(super) const FADE: Duration = Duration::from_millis(350);

/// Draws one top-level block with all it holds.
struct Painter<'a> {
    view: &'a ReviewView,
    colors: &'a HashMap<(String, String), Highlights>,
    images: &'a HashMap<String, Arc<RenderImage>>,
    at: usize,
    /// Texts drawn so far: each needs an identity of its own.
    texts: Cell<usize>,
    follow: Follow,
    /// The view and the entry, when the texts can be selected, and how many were.
    select: Option<(Entity<ReviewView>, usize)>,
    selectable: Cell<usize>,
}

impl Painter<'_> {
    fn column(&self) -> Div {
        div().flex().flex_col().flex_1().min_w_0().gap(zpx(8.))
    }

    fn blocks(&self, blocks: &[Block]) -> Div {
        self.column()
            .children(blocks.iter().map(|block| self.block(block)))
    }

    fn block(&self, block: &Block) -> AnyElement {
        match block {
            Block::Heading { level, text } => {
                let size = theme::text_size(match level {
                    1 => 26.,
                    2 => 21.,
                    3 => 17.,
                    _ => 14.,
                });
                div()
                    .pt(zpx(if self.at == 0 { 0. } else { 10. }))
                    .text_size(zpx(size))
                    .line_height(zpx(size * 1.35))
                    .font_weight(FontWeight::BOLD)
                    .when(*level <= 2, |el| {
                        el.pb(zpx(6.)).border_b_1().border_color(rgb(ink::line()))
                    })
                    .child(self.prose(text))
                    .into_any_element()
            }
            Block::Paragraph(text) => self.prose(text),
            Block::Code { language, text } => {
                let colors = self.colors.get(&(language.clone(), text.clone()));
                let size = theme::text_size(13.);
                div()
                    .w_full()
                    .p(zpx(12.))
                    .rounded(zpx(6.))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .bg(rgb(ink::panel()))
                    .font_family(theme::family(Face::Text, self.view.mono))
                    .text_size(zpx(size))
                    .line_height(zpx(size * 1.55))
                    .child(match &self.select {
                        Some((view, place)) => self
                            .view
                            .selectable(
                                view,
                                self.key(*place),
                                text.clone().into(),
                                Vec::new(),
                                Vec::new(),
                                |text| text.into_any_element(),
                            )
                            .into_any_element(),
                        None => self
                            .view
                            .colored(text.clone().into(), colors)
                            .into_any_element(),
                    })
                    .into_any_element()
            }
            Block::Quote(blocks) => div()
                .flex()
                .pl(zpx(14.))
                .border_l_2()
                .border_color(rgb(ink::border()))
                .text_color(rgb(ink::muted()))
                .child(self.blocks(blocks))
                .into_any_element(),
            Block::List { first, items } => div()
                .flex()
                .flex_col()
                .gap(zpx(4.))
                .children(items.iter().enumerate().map(|(n, item)| {
                    let mark = match (item.checked, first) {
                        (Some(true), _) => "☑".into(),
                        (Some(false), _) => "☐".into(),
                        (None, Some(first)) => format!("{}.", first.saturating_add(n as u64)),
                        (None, None) => "•".into(),
                    };
                    div()
                        .flex()
                        .items_start()
                        .gap(zpx(8.))
                        .child(
                            div()
                                .flex_none()
                                .min_w(zpx(22.))
                                .text_right()
                                .text_color(rgb(ink::muted()))
                                .child(mark),
                        )
                        .child(self.blocks(&item.blocks))
                }))
                .into_any_element(),
            Block::Table(rows) => {
                let columns = rows.first().map_or(0, Vec::len);
                let last = rows.len().saturating_sub(1);
                div()
                    .w_full()
                    .rounded(zpx(6.))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .children(rows.iter().enumerate().map(|(n, row)| {
                        div()
                            .flex()
                            .when(n == 0, |el| {
                                el.font_weight(FontWeight::BOLD).bg(rgb(ink::panel()))
                            })
                            .when(n < last, |el| {
                                el.border_b_1().border_color(rgb(ink::line()))
                            })
                            .children(row.iter().enumerate().map(|(at, cell)| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(zpx(10.))
                                    .py(zpx(5.))
                                    .when(at + 1 < columns, |el| {
                                        el.border_r_1().border_color(rgb(ink::line()))
                                    })
                                    .child(self.prose(cell))
                            }))
                    }))
                    .into_any_element()
            }
            Block::Image { alt, source } => match self.images.get(source) {
                Some(image) => {
                    let width = i32::from(image.size(0).width) as f32;
                    div()
                        .w_full()
                        .child(
                            img(image.clone())
                                .w_full()
                                .max_w(zpx(width.min(PAGE_WIDTH)))
                                .object_fit(ObjectFit::Contain),
                        )
                        .into_any_element()
                }
                None => row()
                    .gap(zpx(6.))
                    .text_color(rgb(ink::muted()))
                    .child(icon(Icon::File, ink::muted()))
                    .child(div().min_w_0().child(alt.clone()))
                    .into_any_element(),
            },
            Block::Rule => div()
                .my(zpx(8.))
                .h(px(1.))
                .w_full()
                .bg(rgb(ink::line()))
                .into_any_element(),
        }
    }

    /// The place of the next text that can be selected.
    fn key(&self, place: usize) -> (usize, usize) {
        let nth = self.selectable.get();
        self.selectable.set(nth + 1);
        (place, nth)
    }

    fn prose(&self, prose: &Prose) -> AnyElement {
        let styles = prose.runs.iter().map(|run| {
            let e = run.emphasis;
            let style = HighlightStyle {
                color: run.link.map(|_| rgb(ink::blue()).into()),
                font_weight: e.bold.then_some(FontWeight::BOLD),
                font_style: e.italic.then_some(FontStyle::Italic),
                background_color: e.code.then(|| rgb(ink::selected()).into()),
                underline: run.link.map(|_| UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                strikethrough: e.struck.then(|| StrikethroughStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            };
            (run.range.clone(), style)
        });
        let styles: Vec<_> = styles.collect();
        let mono = theme::family(Face::Text, self.view.mono);
        let fonts: Vec<_> = prose
            .runs
            .iter()
            .filter(|run| run.emphasis.code)
            .map(|run| (run.range.clone(), mono.clone()))
            .collect();
        let (ranges, links): (Vec<_>, Vec<_>) = prose
            .runs
            .iter()
            .filter_map(|run| Some((run.range.clone(), prose.links.get(run.link?)?.clone())))
            .unzip();
        let id = self.texts.get();
        if !links.is_empty() {
            self.texts.set(id + 1);
        }
        let targets: Vec<_> = ranges.iter().cloned().zip(links.iter().cloned()).collect();
        let follow = self.follow.clone();
        let name = SharedString::from(format!("markdown-{}-{id}", self.at));
        let linked = move |text: StyledText| {
            let text = text.with_font_family_overrides(fonts);
            if links.is_empty() {
                return text.into_any_element();
            }
            InteractiveText::new(name, text)
                .on_click(ranges, move |at, window, cx| follow(&links[at], window, cx))
                .into_any_element()
        };
        let content = SharedString::from(prose.text.clone());
        match &self.select {
            Some((view, place)) => self
                .view
                .selectable(view, self.key(*place), content, styles, targets, linked)
                .into_any_element(),
            None => div()
                .w_full()
                .min_w_0()
                .child(linked(StyledText::new(content).with_highlights(styles)))
                .into_any_element(),
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::super::editor_regressions::{FileStep, with_open_file};
    use super::*;

    fn on(name: &'static str, then: fn(&mut ReviewView, &mut Context<ReviewView>)) -> FileStep {
        Box::new(move |v, _, cx| {
            let shown = v.editor.as_ref().is_some_and(|d| d.path.ends_with(name));
            if shown {
                then(v, cx);
            }
            shown
        })
    }

    /// Waits for the page of what the editor holds.
    fn read(then: fn(&mut ReviewView, &mut Context<ReviewView>)) -> FileStep {
        Box::new(move |v, _, cx| {
            v.prepare_markdown(cx);
            let text = v.editor.as_ref().unwrap().editor.read(cx).text();
            let ready = v.markdown.page.as_ref().is_some_and(|p| p.text == text);
            if ready {
                then(v, cx);
            }
            ready
        })
    }

    fn open(name: &'static str) -> FileStep {
        Box::new(move |v, _, cx| {
            v.open_document(None, PathBuf::from("demo").join(name), None, cx);
            true
        })
    }

    #[test]
    fn the_button_is_only_for_markdown_and_its_choice_lasts_for_the_next_file() {
        with_open_file(
            PathBuf::from("demo"),
            "# T\n",
            false,
            vec![
                on("Proof.lean", |v, cx| {
                    assert!(v.markdown_button(cx).is_none())
                }),
                open("README.md"),
                on("README.md", |v, cx| {
                    assert!(v.markdown_button(cx).is_some() && v.markdown_shown());
                    v.toggle_markdown(cx);
                    assert!(v.markdown_button(cx).is_some() && !v.markdown_shown());
                }),
                open("a.rs"),
                on("a.rs", |v, cx| {
                    assert!(v.markdown_button(cx).is_none() && !v.markdown_shown())
                }),
                open("docs/b.md"),
                on("b.md", |v, cx| {
                    assert!(!v.markdown_shown());
                    v.toggle_markdown(cx);
                    assert!(v.markdown_shown());
                }),
            ],
        );
    }

    #[test]
    fn the_length_of_a_page_is_known_before_scrolling_it() {
        let blocks: Vec<Block> = (0..120)
            .map(|i| match i % 3 {
                0 => Block::Rule,
                1 => Block::Code {
                    language: String::new(),
                    text: "line\n".repeat(i / 4 + 1),
                },
                _ => Block::Paragraph(Prose {
                    text: "words of a paragraph ".repeat(i),
                    ..Prose::default()
                }),
            })
            .collect();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let lengths = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let view = cx
                .new(|cx| super::super::editor_regressions::plain_view(Path::new("demo"), "x", cx));
            let list = view.update(cx, |v, cx| {
                v.new_draft("demo/a.md".into(), cx);
                let page = Page {
                    path: "demo/a.md".into(),
                    text: String::new(),
                    blocks,
                    colors: HashMap::new(),
                    images: HashMap::new(),
                };
                v.show_page(page, &[], cx);
                v.markdown.list.clone()
            });
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| Sheet(view)));
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                for at in [0, 40, 80, 119] {
                    list.scroll_to(ListOffset {
                        item_ix: at,
                        offset_in_item: px(0.),
                    });
                    gpui::AnyWindowHandle::from(window)
                        .update(cx, |_, w, cx| {
                            w.refresh();
                            w.draw(cx).clear(cx);
                        })
                        .unwrap();
                    let length = f32::from(list.max_offset_for_scrollbar().y);
                    lengths.borrow_mut().push(length.round());
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let seen = seen.borrow();
        assert!(seen.len() == 4 && seen[0] > 2000., "{seen:?}");
        assert!(seen.iter().all(|length| *length == seen[0]), "{seen:?}");
    }

    #[test]
    fn a_license_opens_as_a_page_of_its_paragraphs() {
        with_open_file(
            PathBuf::from("demo"),
            "MIT License\n\nCopyright 2026 A\n",
            false,
            vec![
                open("LICENSE-MIT"),
                on("LICENSE-MIT", |v, cx| {
                    assert!(v.markdown_button(cx).is_some() && v.markdown_shown());
                }),
                read(|v, cx| {
                    let blocks = &v.markdown.page.as_ref().unwrap().blocks;
                    assert!(matches!(
                        blocks[..],
                        [Block::Heading { .. }, Block::Paragraph(_)]
                    ));
                    v.toggle_markdown(cx);
                    assert!(!v.markdown_shown());
                }),
            ],
        );
    }

    #[test]
    fn a_file_with_nothing_to_show_opens_as_text() {
        with_open_file(
            PathBuf::from("demo"),
            "",
            false,
            vec![
                open("README.md"),
                on("README.md", |v, cx| {
                    assert!(!v.markdown_shown());
                    v.toggle_markdown(cx);
                    assert!(v.markdown_shown());
                }),
            ],
        );
    }

    #[test]
    fn the_page_follows_unsaved_edits_and_going_to_a_line_shows_the_text() {
        with_open_file(
            PathBuf::from("demo"),
            "# T\n",
            false,
            vec![
                open("README.md"),
                read(|v, cx| {
                    let editor = v.editor.as_ref().unwrap().editor.clone();
                    editor.update(cx, |e, cx| e.type_text("more ", cx));
                }),
                read(|v, cx| {
                    assert_eq!(v.markdown.page.as_ref().unwrap().text, "more # T\n");
                    assert!(v.editor.as_ref().unwrap().editor.read(cx).modified());
                    v.reveal_line(None, cx);
                    assert!(v.markdown_shown());
                    v.reveal_line(Some(1), cx);
                    assert!(!v.markdown_shown());
                }),
                // Only for that file: the next one opens as a page.
                open("docs/b.md"),
                on("b.md", |v, _| assert!(v.markdown_shown())),
            ],
        );
    }

    #[test]
    fn a_link_opens_its_file_and_one_out_of_the_project_only_says_so() {
        with_open_file(
            PathBuf::from("demo"),
            "# T\n",
            false,
            vec![
                Box::new(|v, _, _| {
                    v.root = Some(PathBuf::from("demo"));
                    true
                }),
                open("docs/a.md"),
                on("a.md", |v, cx| {
                    v.follow_markdown("../../x.md", cx);
                    assert!(v.notice.as_ref().is_some_and(|n| n.contains("../../x.md")));
                    v.follow_markdown("../b.md#part", cx);
                }),
                on("demo/b.md", |v, _| assert!(v.markdown_shown())),
            ],
        );
    }

    /// A window with nothing but the page.
    struct Sheet(gpui::Entity<ReviewView>);

    impl gpui::Render for Sheet {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let page = self.0.update(cx, |v, cx| v.markdown_page(cx));
            div().size_full().flex().flex_col().child(page)
        }
    }

    #[test]
    fn every_kind_of_block_is_laid_out_with_room_of_its_own() {
        use pr00fview_core::domain::markdown::{Emphasis, Item, Run};
        let plain = |text: &str| Prose {
            text: text.into(),
            ..Prose::default()
        };
        let run = |range, code, link| Run {
            range,
            emphasis: Emphasis {
                bold: true,
                italic: true,
                struck: true,
                code,
            },
            link,
        };
        // Two characters of several bytes, with a link that is code and one that is not.
        let marked = Prose {
            text: "ñandú x".into(),
            runs: vec![run(0..2, true, Some(0)), run(2..8, false, Some(0))],
            links: vec!["b.md".into()],
        };
        let code = Block::Code {
            language: "rust".into(),
            text: "fn a() {}\n\nfn b() {}".into(),
        };
        let item = |checked| Item {
            checked,
            blocks: vec![Block::Paragraph(marked.clone()), code.clone()],
        };
        let blocks = vec![
            Block::Heading {
                level: 1,
                text: marked.clone(),
            },
            Block::Paragraph(marked.clone()),
            code.clone(),
            Block::Quote(vec![Block::Paragraph(marked.clone())]),
            Block::List {
                first: Some(9),
                items: vec![item(None), item(Some(true))],
            },
            Block::Table(vec![
                vec![plain("a"), marked.clone()],
                vec![plain("b")],
                vec![],
            ]),
            Block::Image {
                alt: "lost".into(),
                source: "lost.png".into(),
            },
            Block::Rule,
            Block::Paragraph(plain("a\nb")),
        ];
        let count = blocks.len();
        let heights = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = heights.clone();
        gpui_platform::headless().run(move |cx| {
            let view = cx
                .new(|cx| super::super::editor_regressions::plain_view(Path::new("demo"), "x", cx));
            let list = view.update(cx, |v, cx| {
                v.new_draft("demo/a.md".into(), cx);
                let page = Page {
                    path: "demo/a.md".into(),
                    text: String::new(),
                    blocks,
                    colors: HashMap::new(),
                    images: HashMap::new(),
                };
                v.show_page(page, &[], cx);
                v.markdown.list.clone()
            });
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| Sheet(view)));
            cx.spawn(async move |cx| {
                open.await.expect("window");
                *seen.borrow_mut() = (0..count)
                    .map(|at| list.bounds_for_item(at).map(|b| f32::from(b.size.height)))
                    .collect();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let heights = heights.borrow();
        assert_eq!(heights.len(), count);
        for (at, height) in heights.iter().enumerate() {
            assert!(height.is_some_and(|h| h > 14.), "{at}: {heights:?}");
        }
        // Three lines of code take more than one of text, and each item more than its code.
        let height = |at: usize| heights[at].unwrap();
        assert!(height(2) > 2. * height(1), "{heights:?}");
        assert!(height(4) > 2. * height(2), "{heights:?}");
    }
}
