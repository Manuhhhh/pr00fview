//! The images behind file text and the terminal: read and decoded off the GPUI thread
//! through the injected port, then painted under whatever the view draws.
use super::settings::zpx;
use super::theme::ink;
use super::theme::{self, Face};
use super::{Context, ReviewView, localize};
use gpui::{
    AvailableSpace, ContentMask, Div, HighlightStyle, ObjectFit, RenderImage, StyledImage,
    StyledText, canvas, div, img, prelude::*, px, rgb,
};
use pr00fview_core::domain::crop::Crop;
use pr00fview_core::ports::picture::Picture;
use std::{cell::Cell, path::PathBuf, sync::Arc};

/// The image of one face: the path asked for and what came of reading it.
#[derive(Default)]
pub(super) struct Loaded {
    path: Option<String>,
    /// How many times it was asked to be turned 90 degrees clockwise.
    turns: u8,
    pub(super) image: Option<Arc<RenderImage>>,
    pub(super) error: Option<String>,
    /// The warning about `error` was read.
    pub(super) dismissed: bool,
    epoch: u64,
}

pub(super) fn render_image(picture: Picture) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(picture.width, picture.height, picture.bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

thread_local! {
    /// The shape of the terminal last painted. Read and written on the GPUI thread only.
    static TERMINAL_SHAPE: Cell<Option<f32>> = const { Cell::new(None) };
}

/// The part of `image` that `crop` frames, filling whatever room it is given. The frame has
/// the shape of that room, so it is only known once laid out. `measured` keeps that shape.
fn cropped(
    image: Arc<RenderImage>,
    crop: Crop,
    opacity: u16,
    measured: Option<Face>,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if width < 1. || height < 1. {
                return None;
            }
            if measured.is_some() {
                TERMINAL_SHAPE.set(Some(width / height));
            }
            let size = image.size(0);
            let shape = i32::from(size.width) as f32 / i32::from(size.height).max(1) as f32;
            let frame = crop.frame(shape, width / height);
            let drawn = gpui::size(px(width / frame.w), px(height / frame.h));
            let origin = bounds.origin
                - gpui::point(
                    px(f32::from(drawn.width) * frame.x),
                    px(f32::from(drawn.height) * frame.y),
                );
            let mut element = img(image)
                .w(drawn.width)
                .h(drawn.height)
                .object_fit(ObjectFit::Fill)
                .opacity(f32::from(opacity) / 100.)
                .into_any_element();
            let mask = Some(ContentMask { bounds });
            window.with_content_mask(mask, |window| {
                element.layout_as_root(drawn.map(AvailableSpace::Definite), window, cx);
                element.prepaint_at(origin, window, cx);
            });
            Some(element)
        },
        |bounds, element, window, cx| {
            if let Some(mut element) = element {
                let mask = Some(ContentMask { bounds });
                window.with_content_mask(mask, |window| element.paint(window, cx));
            }
        },
    )
    .size_full()
}

/// How tall a preview may get, in designed pixels.
const PREVIEW_HEIGHT: f32 = 220.;

/// A box with the shape of the view it stands for, so an image is framed in it as it is there:
/// as wide as the card, and narrower when it would be too tall.
fn preview_box(shape: f32) -> Div {
    div()
        .relative()
        .flex_none()
        .overflow_hidden()
        .w_full()
        .max_w(zpx(PREVIEW_HEIGHT * shape))
        .mx_auto()
        .aspect_ratio(shape)
}

pub(super) const FACES: [Face; 2] = [Face::Text, Face::Terminal];

impl ReviewView {
    /// Reads the chosen images that are not the ones loaded, and lets go of replaced ones.
    pub(super) fn refresh_backdrops(&mut self, cx: &mut Context<Self>) {
        for face in FACES {
            let chosen = theme::current().backdrop(face).clone();
            let wanted = chosen.image.filter(|_| !chosen.hidden);
            let loaded = &mut self.nav.look.backdrops[face as usize];
            let same = loaded.path == wanted;
            if same && loaded.turns == chosen.turns {
                continue;
            }
            let turns = chosen.turns;
            loaded.turns = turns;
            loaded.path = wanted.clone();
            loaded.error = None;
            loaded.dismissed = false;
            loaded.epoch += 1;
            let epoch = loaded.epoch;
            // One that is only turned stays on screen until the turned one arrives.
            if !same && let Some(old) = loaded.image.take() {
                cx.drop_image(old, None);
            }
            let Some(path) = wanted else {
                continue;
            };
            let pictures = self.services.pictures.clone();
            let file = PathBuf::from(&path);
            let job = cx.background_executor().spawn(async move {
                pictures.load(&file).and_then(|picture| {
                    render_image(picture.turned(turns))
                        .ok_or_else(|| std::io::Error::other("bad image size"))
                })
            });
            cx.spawn(async move |this, cx| {
                let result = job.await;
                this.update(cx, |v, cx| {
                    let loaded = &mut v.nav.look.backdrops[face as usize];
                    // Another image was chosen while this one was read.
                    if loaded.epoch != epoch {
                        return;
                    }
                    if let Some(old) = loaded.image.take() {
                        cx.drop_image(old, None);
                    }
                    match result {
                        Ok(image) => loaded.image = Some(image),
                        Err(e) => {
                            let message = localize!(
                                "No se pudo usar la imagen de fondo {path}: {e}",
                                "Cannot use the background image {path}: {e}"
                            );
                            loaded.error = Some(message);
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Makes the next refresh read `face`'s image again, as when the same file is chosen
    /// after fixing it.
    pub(super) fn forget_backdrop(&mut self, face: Face) {
        self.nav.look.backdrops[face as usize].path = None;
    }

    /// The image of `face`, once it has been read. The terminal's covers its pane. The
    /// file text's is as big as the window and stays at the corner of its view, which
    /// clips it: resizing a pane does not rescale it.
    fn backdrop_layer(&self, face: Face) -> Option<Div> {
        let image = self.nav.look.backdrops[face as usize].image.clone()?;
        let backdrop = theme::current().backdrop(face).clone();
        let terminal = (face == Face::Terminal).then_some(face);
        let layer = div().absolute().top(zpx(0.)).left(zpx(0.)).child(cropped(
            image,
            backdrop.crop,
            backdrop.opacity,
            terminal,
        ));
        Some(match face {
            Face::Text => {
                let window = self.nav.look.window;
                layer.w(window.width).h(window.height)
            }
            Face::Terminal => layer.size_full(),
        })
    }

    /// Width over height of the view `face`'s image is behind.
    pub(super) fn view_shape(&self, face: Face) -> f32 {
        let window = self.nav.look.window;
        let shape = f32::from(window.width) / f32::from(window.height).max(1.);
        match face {
            Face::Text => shape,
            // Until a terminal has been painted, the window's stands in.
            Face::Terminal => TERMINAL_SHAPE.get().unwrap_or(shape),
        }
    }

    /// A small view of `face` as it is drawn now: its color, its image and a few lines.
    pub(super) fn backdrop_preview(&self, face: Face) -> Div {
        let (background, text, lines) = match face {
            Face::Text => {
                let editor = theme::editor();
                // In the order of `theme::SYNTAX`.
                let [
                    comment,
                    keyword,
                    string,
                    constant,
                    kind,
                    function,
                    variable,
                    operator,
                    _,
                ] = editor.syntax;
                let plain = editor.text;
                let lines = vec![
                    vec![("// Adds one, or stops at the top.", comment)],
                    vec![
                        ("pub fn ", keyword),
                        ("next", function),
                        ("(", plain),
                        ("n", variable),
                        (": ", operator),
                        ("u32", kind),
                        (") -> ", operator),
                        ("u32", kind),
                        (" {", plain),
                    ],
                    vec![
                        ("    println!", function),
                        ("(", plain),
                        ("\"at {n}\"", string),
                        (");", plain),
                    ],
                    vec![
                        ("    ", plain),
                        ("n", variable),
                        (".", plain),
                        ("saturating_add", function),
                        ("(", plain),
                        ("1", constant),
                        (")", plain),
                    ],
                    vec![("}", plain)],
                ];
                (theme::surface(ink::page()), plain, lines)
            }
            Face::Terminal => {
                let terminal = theme::terminal();
                let [_, red, green, yellow, blue, magenta, cyan, ..] = terminal.ansi;
                let plain = terminal.text;
                let lines = vec![
                    vec![
                        ("~/app ", blue),
                        ("main", magenta),
                        (" $ cargo test", plain),
                    ],
                    vec![("   Compiling", green), (" app v0.1.0", plain)],
                    vec![("warning", yellow), (": unused variable", plain)],
                    vec![("test add ... ", plain), ("ok", green)],
                    vec![("test sub ... ", plain), ("FAILED", red)],
                    vec![("$ ", cyan), ("_", plain)],
                ];
                (terminal.background, plain, lines)
            }
        };
        let image = self.nav.look.backdrops[face as usize].image.clone();
        let backdrop = theme::current().backdrop(face).clone();
        let family = theme::family(face, self.mono);
        preview_box(self.view_shape(face))
            .rounded(zpx(6.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(background))
            .children(image.map(|image| {
                div()
                    .absolute()
                    .top(zpx(0.))
                    .left(zpx(0.))
                    .size_full()
                    .child(cropped(image, backdrop.crop, backdrop.opacity, None))
            }))
            .child(
                div()
                    .relative()
                    .p(zpx(8.))
                    .text_size(zpx(11.))
                    .font_family(family)
                    .text_color(rgb(text))
                    .children(lines.into_iter().map(|line| {
                        let (mut shown, mut styles) = (String::new(), Vec::new());
                        for (part, color) in line {
                            let start = shown.len();
                            shown.push_str(part);
                            let style = HighlightStyle::color(rgb(color).into());
                            styles.push((start..shown.len(), style));
                        }
                        let text = StyledText::new(shown).with_highlights(styles);
                        div().whitespace_nowrap().child(text)
                    })),
            )
    }

    /// Makes `view`, still without children, a file text view designed on `designed`: the
    /// chosen background, text color and image apply to it.
    pub(super) fn text_surface(&self, designed: u32, view: Div) -> Div {
        view.relative()
            .overflow_hidden()
            .bg(rgb(theme::surface(designed)))
            .text_color(rgb(theme::editor().text))
            .children(self.backdrop_layer(Face::Text))
    }

    /// The terminal's image, to be its pane's first child.
    pub(super) fn terminal_backdrop(&self) -> Option<Div> {
        self.backdrop_layer(Face::Terminal)
    }
}

// Only Linux opens windows without a screen.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use gpui::{Bounds, Pixels, Window};
    use std::rc::Rc;

    const SHAPES: [f32; 4] = [1.9, 1.3, 0.6, 5.];
    type Seen = Rc<Cell<[Bounds<Pixels>; 4]>>;

    /// A card of 300 px with a preview of each shape, all with more text than fits.
    struct Card(Seen);

    impl gpui::Render for Card {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let previews = SHAPES.into_iter().enumerate().map(|(at, shape)| {
                let seen = self.0.clone();
                let measure = canvas(
                    move |bounds, _, _| {
                        let mut all = seen.get();
                        all[at] = bounds;
                        seen.set(all);
                    },
                    |_, _, _, _| {},
                );
                preview_box(shape)
                    .child(measure.absolute().top_0().left_0().size_full())
                    .child(div().h(px(900.)))
            });
            div().w(px(300.)).flex().flex_col().children(previews)
        }
    }

    #[test]
    fn a_preview_has_the_shape_of_its_view_whatever_it_holds() {
        let seen = Seen::default();
        let drawn = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| Card(seen)));
            cx.spawn(async move |cx| {
                open.await.expect("window");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        for (bounds, shape) in drawn.get().into_iter().zip(SHAPES) {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            assert!((width / height - shape).abs() < 0.05, "{shape}: {bounds:?}");
            assert!(width <= 300. && height <= PREVIEW_HEIGHT + 1., "{bounds:?}");
        }
    }
}
