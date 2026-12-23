//! The images behind file text and the terminal: read and decoded off the GPUI thread
//! through the injected port, then painted under whatever the view draws.
use super::settings::zpx;
use super::theme::{self, Face};
use super::{Context, ReviewView, localize};
use gpui::{Div, Img, ObjectFit, RenderImage, StyledImage, img, prelude::*, rgb};
use pr00fview_core::ports::picture::Picture;
use std::{path::PathBuf, sync::Arc};

/// The image of one face: the path asked for and what came of reading it.
#[derive(Default)]
pub(super) struct Loaded {
    path: Option<String>,
    image: Option<Arc<RenderImage>>,
    pub(super) error: Option<String>,
    /// The warning about `error` was read.
    pub(super) dismissed: bool,
    epoch: u64,
}

fn render_image(picture: Picture) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(picture.width, picture.height, picture.bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

pub(super) const FACES: [Face; 2] = [Face::Text, Face::Terminal];

impl ReviewView {
    /// Reads the chosen images that are not the ones loaded, and lets go of replaced ones.
    pub(super) fn refresh_backdrops(&mut self, cx: &mut Context<Self>) {
        for face in FACES {
            let wanted = theme::current().backdrop(face).image.clone();
            let loaded = &mut self.nav.look.backdrops[face as usize];
            if loaded.path == wanted {
                continue;
            }
            loaded.path = wanted.clone();
            loaded.error = None;
            loaded.dismissed = false;
            loaded.epoch += 1;
            let epoch = loaded.epoch;
            if let Some(old) = loaded.image.take() {
                cx.drop_image(old, None);
            }
            let Some(path) = wanted else {
                continue;
            };
            let pictures = self.services.pictures.clone();
            let file = PathBuf::from(&path);
            let job = cx.background_executor().spawn(async move {
                pictures.load(&file).and_then(|picture| {
                    render_image(picture).ok_or_else(|| std::io::Error::other("bad image size"))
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
    fn backdrop_layer(&self, face: Face) -> Option<Img> {
        let image = self.nav.look.backdrops[face as usize].image.clone()?;
        let opacity = theme::current().backdrop(face).opacity;
        let layer = img(image)
            .absolute()
            .top(zpx(0.))
            .left(zpx(0.))
            .object_fit(ObjectFit::Cover)
            .opacity(f32::from(opacity) / 100.);
        Some(match face {
            Face::Text => {
                let window = self.nav.look.window;
                layer.w(window.width).h(window.height)
            }
            Face::Terminal => layer.size_full(),
        })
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
    pub(super) fn terminal_backdrop(&self) -> Option<Img> {
        self.backdrop_layer(Face::Terminal)
    }
}
