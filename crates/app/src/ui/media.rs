//! The built-in media viewer: images and videos in the code pane, the drawing of an SVG
//! beside its text, and each of them over the whole screen.
use super::backdrop::render_image;
use super::settings::zpx;
use super::style::*;
use super::theme::ink;
use super::{Context, ReviewView, View, localize, tr};
use gpui::{
    AnyElement, Bounds, Div, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels,
    RenderImage, StyledImage, Window, canvas, div, img, prelude::*, px, relative, rgb,
};
use pr00fview_core::{
    domain::media::{Media, clock, media},
    ports::media::{Playback, Silent, Video},
};
use std::{
    cell::Cell,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// The id of the built-in extension.
pub(super) const EXTENSION: &str = "media";
/// How often a playing video is asked for its next frame.
const TICK: Duration = Duration::from_millis(15);

#[derive(Default)]
pub(super) struct Screen {
    open: Option<Shown>,
    /// Guards the arrival of what was read for the file on screen.
    epoch: u64,
    full: Option<Full>,
    svg: Drawing,
    quits: bool,
}

struct Full {
    /// The window was made full screen for this, and goes back.
    window: bool,
}

struct Shown {
    /// Relative to the workspace.
    path: PathBuf,
    file: PathBuf,
    content: Content,
}

enum Content {
    Loading,
    Picture { image: Arc<RenderImage>, cut: bool },
    Video(Box<Player>),
    Failed(String),
}

struct Player {
    video: Video,
    frame: Option<Arc<RenderImage>>,
    still_error: Option<String>,
    ended: bool,
    millis: u64,
    /// Its processes, while it plays.
    playback: Option<Box<dyn Playback>>,
    playing: bool,
    /// Guards the arrival of a playback and of a still frame.
    turn: u64,
    silent: Option<Silent>,
    /// Where the held pointer is on the seek bar, before it is let go.
    scrub: Option<u64>,
    bar: Rc<Cell<Bounds<Pixels>>>,
}

impl Player {
    fn new(video: Video, still: StillFrame) -> Self {
        let (frame, still_error) = match still {
            Ok(frame) => (Some(frame), None),
            Err(why) => (None, Some(why)),
        };
        Self {
            video,
            frame,
            still_error,
            ended: false,
            millis: 0,
            playback: None,
            playing: false,
            turn: 0,
            silent: None,
            scrub: None,
            bar: Rc::default(),
        }
    }
}

type StillFrame = Result<Arc<RenderImage>, String>;

fn still_frame(result: io::Result<pr00fview_core::ports::picture::Picture>) -> StillFrame {
    let picture = result.map_err(|error| failure(&error))?;
    render_image(picture).ok_or_else(|| tr("Fotograma inválido", "Invalid video frame").into())
}

/// What the background read of a file gives.
enum Read {
    Picture { image: Arc<RenderImage>, cut: bool },
    Video(Video, StillFrame),
}

/// The drawing of the SVG in the editor.
#[derive(Default)]
struct Drawing {
    /// The file and text last drawn.
    of: Option<(PathBuf, String)>,
    image: Option<Arc<RenderImage>>,
    error: Option<String>,
    drawing: bool,
}

fn failure(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => {
            localize!(
                "No se encontró {error}: instalá FFmpeg para ver videos",
                "{error} was not found: install FFmpeg to watch videos"
            )
        }
        _ => error.to_string(),
    }
}

impl ReviewView {
    pub(super) fn media_shown(&self) -> bool {
        self.media.open.is_some()
    }

    /// Shows `path`, relative to the workspace, when it is an image or a video.
    pub(super) fn open_media(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let kind = media(path).filter(|kind| *kind != Media::Svg);
        let Some(kind) = kind.filter(|_| self.active(EXTENSION)) else {
            return false;
        };
        let Some(root) = &self.root else {
            return false;
        };
        if !pr00fview_core::domain::explorer::is_inside(path) {
            return false;
        }
        let file = root.join(path);
        if !self.media.quits {
            self.media.quits = true;
            // Its processes must not outlive the application.
            cx.on_app_quit(|v, cx| {
                v.close_media(cx);
                async {}
            })
            .detach();
        }
        self.surface_behind(cx);
        // A file still being opened must not cover this one.
        self.session.begin_open();
        self.nav.settings = false;
        self.find.open = false;
        self.nav.reveal(path, cx);
        self.media.open = Some(Shown {
            path: path.to_owned(),
            file: file.clone(),
            content: Content::Loading,
        });
        let epoch = self.media.epoch;
        let files = self.services.media.clone();
        let job = cx.background_executor().spawn(async move {
            match kind {
                Media::Video => {
                    let video = files.probe(&file)?;
                    let still = still_frame(files.still(&file, &video, 0));
                    Ok(Read::Video(video, still))
                }
                _ => {
                    let image = files.image(&file)?;
                    let frames = image.frames.into_iter().filter_map(|still| {
                        let picture = still.picture;
                        let buffer = image::RgbaImage::from_raw(
                            picture.width,
                            picture.height,
                            picture.bgra,
                        )?;
                        let delay = image::Delay::from_saturating_duration(still.delay);
                        Some(image::Frame::from_parts(buffer, 0, 0, delay))
                    });
                    let frames: Vec<_> = frames.collect();
                    if frames.is_empty() {
                        return Err(io::Error::other("the image is empty"));
                    }
                    Ok(Read::Picture {
                        image: Arc::new(RenderImage::new(frames)),
                        cut: image.cut,
                    })
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            this.update(cx, |v, cx| {
                if v.media.epoch != epoch {
                    return;
                }
                if let Some(shown) = &mut v.media.open {
                    shown.content = match read {
                        Ok(Read::Picture { image, cut }) => Content::Picture { image, cut },
                        Ok(Read::Video(video, frame)) => {
                            Content::Video(Box::new(Player::new(video, frame)))
                        }
                        Err(e) => Content::Failed(failure(&e)),
                    };
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        self.refocus = true;
        cx.notify();
        true
    }

    /// Takes the image or video off the screen and ends its processes.
    pub(super) fn close_media(&mut self, cx: &mut Context<Self>) {
        self.media.epoch += 1;
        let Some(shown) = self.media.open.take() else {
            return;
        };
        match shown.content {
            Content::Picture { image, .. } => cx.drop_image(image, None),
            Content::Video(mut player) => {
                if let Some(frame) = player.frame.take() {
                    cx.drop_image(frame, None);
                }
            }
            Content::Loading | Content::Failed(_) => {}
        }
        self.refocus = true;
        cx.notify();
    }

    /// The extension was switched off: nothing of it stays.
    pub(super) fn media_apply_activation(&mut self, cx: &mut Context<Self>) {
        if !self.active(EXTENSION) {
            self.close_media(cx);
            self.drop_drawing(cx);
        }
    }

    fn player(&mut self) -> Option<&mut Player> {
        match &mut self.media.open.as_mut()?.content {
            Content::Video(player) => Some(player),
            _ => None,
        }
    }

    pub(super) fn toggle_play(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player() else {
            return;
        };
        if player.playing {
            return self.pause_media(cx);
        }
        // A slow clip can finish a whole frame interval before its stated end.
        let from = if player.ended { 0 } else { player.millis };
        self.play_from(from, cx);
    }

    fn pause_media(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player() {
            player.turn += 1;
            player.playing = false;
            player.playback = None;
            cx.notify();
        }
    }

    fn play_from(&mut self, millis: u64, cx: &mut Context<Self>) {
        let epoch = self.media.epoch;
        let files = self.services.media.clone();
        let Some(file) = self.media.open.as_ref().map(|s| s.file.clone()) else {
            return;
        };
        let Some(player) = self.player() else {
            return;
        };
        player.turn += 1;
        player.playing = true;
        player.playback = None;
        player.silent = None;
        player.millis = millis;
        player.ended = false;
        player.still_error = None;
        let (turn, video) = (player.turn, player.video);
        let job = cx
            .background_executor()
            .spawn(async move { files.play(&file, &video, millis) });
        cx.spawn(async move |this, cx| {
            let started = job.await;
            // A playback that arrives late is dropped here, which ends its processes.
            let running = this.update(cx, |v, cx| {
                let same = v.media.epoch == epoch;
                let Some(player) = v.player().filter(|p| same && p.turn == turn) else {
                    return false;
                };
                cx.notify();
                match started {
                    Ok(playback) => {
                        player.playback = Some(playback);
                        true
                    }
                    Err(e) => {
                        v.fail_media(failure(&e), cx);
                        false
                    }
                }
            });
            if !running.unwrap_or(false) {
                return;
            }
            loop {
                cx.background_executor().timer(TICK).await;
                let running = this.update(cx, |v, cx| v.poll_media(epoch, turn, cx));
                if !running.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Puts the frame now due on screen; `false` once there is no more to ask.
    fn poll_media(&mut self, epoch: u64, turn: u64, cx: &mut Context<Self>) -> bool {
        if self.media.epoch != epoch {
            return false;
        }
        let Some(player) = self.player().filter(|p| p.turn == turn) else {
            return false;
        };
        let Some(playback) = &mut player.playback else {
            return false;
        };
        let progress = playback.poll();
        let mut changed = player.millis != progress.millis || player.silent != progress.silent;
        player.millis = progress.millis;
        player.silent = progress.silent;
        if let Some(frame) = progress.picture.and_then(render_image) {
            if let Some(old) = player.frame.replace(frame) {
                cx.drop_image(old, None);
            }
            changed = true;
        }
        if let Some(why) = progress.failed {
            self.fail_media(why, cx);
            return false;
        }
        if progress.ended {
            player.ended = true;
            self.pause_media(cx);
            return false;
        }
        if changed {
            cx.notify();
        }
        true
    }

    fn fail_media(&mut self, why: String, cx: &mut Context<Self>) {
        if let Some(shown) = &mut self.media.open {
            if let Content::Video(player) = &mut shown.content
                && let Some(frame) = player.frame.take()
            {
                cx.drop_image(frame, None);
            }
            shown.content = Content::Failed(why);
            cx.notify();
        }
    }

    /// Goes to `millis`: playing on from there, or showing its frame while paused.
    pub(super) fn seek(&mut self, millis: u64, cx: &mut Context<Self>) {
        let epoch = self.media.epoch;
        let files = self.services.media.clone();
        let Some(file) = self.media.open.as_ref().map(|s| s.file.clone()) else {
            return;
        };
        let Some(player) = self.player() else {
            return;
        };
        // The very end has no frame.
        let millis = millis.min(player.video.millis.saturating_sub(100));
        if player.playing {
            return self.play_from(millis, cx);
        }
        player.turn += 1;
        player.ended = false;
        player.still_error = None;
        player.millis = millis;
        let (turn, video) = (player.turn, player.video);
        let job = cx
            .background_executor()
            .spawn(async move { still_frame(files.still(&file, &video, millis)) });
        cx.spawn(async move |this, cx| {
            let still = job.await;
            this.update(cx, |v, cx| {
                let same = v.media.epoch == epoch;
                let Some(player) = v.player().filter(|p| same && p.turn == turn) else {
                    return;
                };
                if let Some(old) = player.frame.take() {
                    cx.drop_image(old, None);
                }
                match still {
                    Ok(frame) => player.frame = Some(frame),
                    Err(why) => player.still_error = Some(why),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn scrub(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(player) = self.player() else {
            return;
        };
        let bar = player.bar.get();
        if bar.size.width <= px(0.) {
            return;
        }
        let part = (f32::from(x - bar.origin.x) / f32::from(bar.size.width)).clamp(0., 1.);
        player.scrub = Some((player.video.millis as f64 * f64::from(part)) as u64);
        cx.notify();
    }

    /// The pointer let the seek bar go.
    pub(super) fn release_seek(&mut self, cx: &mut Context<Self>) {
        if let Some(millis) = self.player().and_then(|p| p.scrub.take()) {
            self.seek(millis, cx);
        }
    }

    /// The path of the SVG whose drawing goes beside its text.
    fn svg_file(&self) -> Option<&Path> {
        if !self.active(EXTENSION)
            || self.terminals.shown
            || self.settings_shown()
            || self.code_covered()
        {
            return None;
        }
        let path = &self.editor.as_ref()?.path;
        (media(path) == Some(Media::Svg)).then_some(path)
    }

    pub(super) fn svg_shown(&self) -> bool {
        self.svg_file().is_some()
    }

    fn drop_drawing(&mut self, cx: &mut Context<Self>) {
        if let Some(image) = std::mem::take(&mut self.media.svg).image {
            cx.drop_image(image, None);
        }
    }

    /// Run by every render: draws the SVG anew when its text changed, and stops what left
    /// the screen.
    pub(super) fn prepare_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if (self.terminals.shown
            || self.settings_shown()
            || self.only_ai()
            || (self.git_view_shown() && !self.full_screen_shown()))
            && self.player().is_some_and(|p| p.playing)
        {
            self.pause_media(cx);
        }
        self.draw_svg(cx);
        // What filled the screen is gone.
        if self.media.full.is_some() && !self.media_shown() && !self.svg_shown() {
            self.leave_full_screen(window, cx);
        }
    }

    fn draw_svg(&mut self, cx: &mut Context<Self>) {
        if self.media.svg.drawing || self.svg_file().is_none() {
            return;
        }
        let Some(draft) = &self.editor else {
            return;
        };
        let text = draft.editor.read(cx).text();
        let drawn = self.media.svg.of.as_ref();
        if drawn.is_some_and(|(path, read)| path == &draft.path && read == text) {
            return;
        }
        let (path, text) = (draft.path.clone(), text.to_owned());
        self.media.svg.drawing = true;
        let renderer = cx.svg_renderer();
        let job = cx.background_executor().spawn(async move {
            let image = renderer
                .render_single_frame(text.as_bytes(), 1.)
                .map_err(|e| e.to_string());
            (path, text, image)
        });
        cx.spawn(async move |this, cx| {
            let (path, text, image) = job.await;
            this.update(cx, |v, cx| {
                v.media.svg.drawing = false;
                let (image, error) = match image {
                    Ok(image) => (Some(image), None),
                    Err(why) => (None, Some(why)),
                };
                if let Some(old) = std::mem::replace(&mut v.media.svg.image, image) {
                    cx.drop_image(old, None);
                }
                v.media.svg.error = error;
                v.media.svg.of = Some((path, text));
                // The next frame draws what was typed meanwhile.
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn full_screen_shown(&self) -> bool {
        self.media.full.is_some()
            && !self.terminals.shown
            && !self.settings_shown()
            && (self.media_shown() || self.svg_shown())
    }

    pub(super) fn enter_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was = window.is_fullscreen();
        if !was {
            window.toggle_fullscreen();
        }
        self.media.full = Some(Full { window: !was });
        // The editor leaves the screen: what is typed must not reach it.
        self.refocus = true;
        cx.notify();
    }

    fn leave_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(full) = self.media.full.take() {
            if full.window && window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            self.refocus = true;
            cx.notify();
        }
    }

    pub(super) fn media_space(&mut self, cx: &mut Context<Self>) {
        if !self.terminals.shown && !self.settings_shown() {
            self.toggle_play(cx);
        }
    }

    /// `Escape` and the space bar, for what the viewer has on screen.
    pub(super) fn media_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.terminals.shown || self.settings_shown() {
            return false;
        }
        match key {
            "escape" if self.full_screen_shown() => self.leave_full_screen(window, cx),
            "escape" if self.media_shown() => self.close_media(cx),
            // Only when Space is not held for the keys that follow it.
            "space" if self.player().is_some() => self.media_space(cx),
            _ => return false,
        }
        true
    }

    fn full_screen_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let full = self.full_screen_shown();
        let label = match full {
            true => tr("Salir · Esc", "Leave · Esc"),
            false => tr("Pantalla completa", "Full screen"),
        };
        tool_button("media-full", Icon::Expand, label, ink::white(), true).on_click(cx.listener(
            move |v, _, window, cx| match full {
                true => v.leave_full_screen(window, cx),
                false => v.enter_full_screen(window, cx),
            },
        ))
    }

    fn media_bar(&self, title: String) -> Div {
        row()
            .flex_none()
            .h(zpx(36.))
            .px(zpx(12.))
            .gap(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(div().flex_1().min_w_0().truncate().child(title))
    }

    /// The image or video, in the place of the code.
    pub(super) fn media_view(&self, cx: &mut Context<Self>) -> Div {
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(rgb(ink::page()));
        let Some(shown) = &self.media.open else {
            return body;
        };
        let bar = self
            .media_bar(shown.path.display().to_string())
            .child(self.full_screen_button(cx))
            .child(
                tool_button(
                    "media-close",
                    Icon::Close,
                    tr("Cerrar · Esc", "Close · Esc"),
                    ink::white(),
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.close_media(cx))),
            );
        let note = |text: String, color: u32| {
            div()
                .flex_none()
                .px(zpx(12.))
                .py(zpx(4.))
                .text_size(zpx(12.))
                .text_color(rgb(color))
                .child(text)
        };
        let body = body.child(bar);
        match &shown.content {
            Content::Loading => body.child(area().child(tr("Abriendo…", "Opening…"))),
            Content::Failed(why) => body.child(
                area()
                    .p(zpx(16.))
                    .text_color(rgb(ink::red()))
                    .child(why.clone()),
            ),
            Content::Picture { image, cut } => {
                body.child(area().child(picture(image))).when(*cut, |el| {
                    el.child(note(
                        tr(
                            "La animación es demasiado grande: se muestra solo el comienzo.",
                            "The animation is too large: only its beginning is shown.",
                        )
                        .into(),
                        ink::amber(),
                    ))
                })
            }
            Content::Video(player) => {
                let silent = player.silent.as_ref().map(|silent| match silent {
                    Silent::Missing(program) => localize!(
                        "Sin sonido: no se encontró {program}; instalá FFmpeg",
                        "No sound: {program} was not found; install FFmpeg"
                    ),
                    Silent::Failed(why) => localize!("Sin sonido: {why}", "No sound: {why}"),
                });
                body.child(
                    area()
                        .id("media-picture")
                        .children(player.frame.as_ref().map(picture))
                        .on_click(cx.listener(|v, _, _, cx| v.toggle_play(cx))),
                )
                .children(
                    player
                        .still_error
                        .clone()
                        .map(|text| note(text, ink::red())),
                )
                .children(silent.map(|text| note(text, ink::amber())))
                .child(self.controls(player, cx))
            }
        }
    }

    fn controls(&self, player: &Player, cx: &mut Context<Self>) -> Div {
        let (mark, label) = match player.playing {
            true => (Icon::Pause, tr("Pausa", "Pause")),
            false => (Icon::Play, tr("Reproducir", "Play")),
        };
        let millis = player.scrub.unwrap_or(player.millis);
        let part = match player.video.millis {
            0 => 0.,
            whole => (millis as f32 / whole as f32).clamp(0., 1.),
        };
        let measured = player.bar.clone();
        let track = div()
            .w_full()
            .h(zpx(4.))
            .rounded(zpx(2.))
            .bg(rgb(ink::line()))
            .child(
                div()
                    .h_full()
                    .w(relative(part))
                    .rounded(zpx(2.))
                    .bg(rgb(ink::amber())),
            );
        let seek = div()
            .id("media-seek")
            .relative()
            .flex()
            .flex_1()
            .items_center()
            .h(zpx(20.))
            .cursor_pointer()
            .child(
                canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(track)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &MouseDownEvent, _, cx| v.scrub(e.position.x, cx)),
            )
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && v.player().is_some_and(|p| p.scrub.is_some())
                {
                    v.scrub(e.position.x, cx);
                }
            }));
        row()
            .flex_none()
            .h(zpx(40.))
            .px(zpx(12.))
            .gap(zpx(10.))
            .border_t_1()
            .border_color(rgb(ink::line()))
            .child(
                tool_button("media-play", mark, label, ink::white(), true)
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_play(cx))),
            )
            .child(seek)
            .child(
                div()
                    .flex_none()
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(format!(
                        "{} / {}",
                        clock(millis),
                        clock(player.video.millis)
                    )),
            )
    }

    /// The drawing of the SVG, where the checks go.
    pub(super) fn svg_panel(&self, stacked: bool, width: f32, cx: &mut Context<Self>) -> Div {
        let svg = &self.media.svg;
        // The drawing of the file before must not pass for this one's.
        let ours = svg.of.as_ref().map(|(path, _)| path.as_path()) == self.svg_file();
        let drawing = || tr("Dibujando…", "Drawing…").into_any_element();
        let content: AnyElement = match (&svg.error, &svg.image) {
            _ if !ours => drawing(),
            (Some(why), _) => div()
                .p(zpx(16.))
                .text_color(rgb(ink::red()))
                .child(localize!("SVG no válido: {why}", "Invalid SVG: {why}"))
                .into_any_element(),
            (None, Some(image)) => picture(image).into_any_element(),
            (None, None) => drawing(),
        };
        let full = self.full_screen_shown();
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .bg(rgb(ink::card()))
            .border_color(rgb(ink::line()))
            .map(|el| match () {
                _ if full || self.view == View::Lean => el.flex_1(),
                _ if stacked => el.h(relative(0.50)).border_t_1(),
                _ => el.w(px(width)).flex_none(),
            })
            .child(
                self.media_bar(tr("Vista del SVG", "SVG preview").into())
                    .child(self.full_screen_button(cx)),
            )
            .child(area().child(content))
    }

    /// What fills the screen, over everything else.
    pub(super) fn full_screen_view(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(match self.media_shown() {
                true => self.media_view(cx),
                false => self.svg_panel(false, 0., cx),
            })
    }

    /// What a test reads of the screen: the content, whether it plays, whether it fills the
    /// screen and whether the SVG drew.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn media_probe(&self) -> (Option<String>, Option<bool>, bool, Option<bool>) {
        let content = self.media.open.as_ref().map(|shown| match &shown.content {
            Content::Loading => "loading".into(),
            Content::Picture { .. } => "picture".into(),
            Content::Video(_) => "video".into(),
            Content::Failed(why) => why.clone(),
        });
        let playing = self.media.open.as_ref().and_then(|s| match &s.content {
            Content::Video(player) => Some(player.playing),
            _ => None,
        });
        let drawn = self.media.svg.of.as_ref();
        let drawn = drawn.map(|_| self.media.svg.error.is_none());
        (content, playing, self.media.full.is_some(), drawn)
    }
}

fn area() -> Div {
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .items_center()
        .justify_center()
        .overflow_hidden()
}

/// The image within its room, never enlarged past its own size.
fn picture(image: &Arc<RenderImage>) -> impl IntoElement {
    // The id is what lets an animation advance.
    img(image.clone())
        .id("media-image")
        .size_full()
        .object_fit(ObjectFit::ScaleDown)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::super::editor_regressions::{
        FakeMedia, FileStep, services_with, test_view, with_open_file,
    };
    use super::super::{Activations, Scope};
    use super::*;
    use std::{cell::RefCell, sync::atomic::Ordering};

    use pr00fview_core::ports::{
        media::{Image, MediaFiles, Progress},
        picture::Picture,
    };
    use std::sync::Mutex;

    #[derive(Default)]
    struct Seeking {
        starts: Mutex<Vec<u64>>,
    }

    struct LastFrame;

    impl Playback for LastFrame {
        fn poll(&mut self) -> Progress {
            Progress {
                picture: None,
                millis: 4_000,
                ended: true,
                silent: None,
                failed: None,
            }
        }
    }

    impl MediaFiles for Seeking {
        fn image(&self, _: &Path) -> io::Result<Image> {
            unreachable!()
        }

        fn probe(&self, path: &Path) -> io::Result<Video> {
            let mut video = FakeMedia::default().probe(path)?;
            video.fps = 1.;
            Ok(video)
        }

        fn still(&self, path: &Path, video: &Video, millis: u64) -> io::Result<Picture> {
            if millis == 0 || millis == 2_000 {
                return Err(io::Error::other(format!("missing frame at {millis}")));
            }
            FakeMedia::default().still(path, video, millis)
        }

        fn play(&self, path: &Path, video: &Video, millis: u64) -> io::Result<Box<dyn Playback>> {
            self.starts.lock().unwrap().push(millis);
            if millis == 1_000 {
                return FakeMedia::default().play(path, video, millis);
            }
            Ok(Box::new(LastFrame))
        }
    }

    #[test]
    fn still_errors_are_visible_and_seeking_recovers_before_replay() {
        let files = Arc::new(Seeking::default());
        let media = files.clone();
        with_open_file(
            PathBuf::from("demo"),
            "a\n",
            false,
            vec![
                step(move |v, cx| {
                    Arc::make_mut(&mut v.services).media = media.clone();
                    assert!(v.open_media(Path::new("slow.mp4"), cx));
                    true
                }),
                step(|v, cx| {
                    let Some(player) = v.player() else {
                        return false;
                    };
                    assert_eq!(player.still_error.as_deref(), Some("missing frame at 0"));
                    player.scrub = Some(2_000);
                    v.release_seek(cx);
                    true
                }),
                step(|v, cx| {
                    if v.player().unwrap().still_error.as_deref() != Some("missing frame at 2000") {
                        return false;
                    }
                    v.seek(1_000, cx);
                    true
                }),
                step(|v, cx| {
                    let player = v.player().unwrap();
                    if player.frame.is_none() {
                        return false;
                    }
                    assert!(player.still_error.is_none());
                    assert!(!player.playing);
                    v.toggle_play(cx);
                    true
                }),
                step(|v, cx| {
                    if v.player().unwrap().playback.is_none() {
                        return false;
                    }
                    v.seek(3_000, cx);
                    assert!(v.player().unwrap().playing);
                    true
                }),
                step(|v, cx| {
                    if v.player().unwrap().playing {
                        return false;
                    }
                    v.toggle_play(cx);
                    true
                }),
                step(|v, _| !v.player().unwrap().playing),
            ],
        );
        assert_eq!(*files.starts.lock().unwrap(), [1_000, 3_000, 0]);
    }

    #[test]
    fn a_seek_released_outside_the_window_still_seeks() {
        let ran = Rc::new(RefCell::new(false));
        let checked = ran.clone();
        with_window(move |v, w, cx| {
            let path = Path::new("clip.mp4");
            let video = FakeMedia::default().probe(path).unwrap();
            let mut player = Player::new(video, Err("no still".into()));
            player.scrub = Some(2_000);
            v.media.open = Some(Shown {
                path: path.into(),
                file: path.into(),
                content: Content::Video(Box::new(player)),
            });
            let view = cx.entity();
            w.defer(cx, move |w, cx| {
                w.draw(cx).clear(cx);
                let up = gpui::MouseUpEvent {
                    position: gpui::point(px(-10.), px(-10.)),
                    ..Default::default()
                };
                w.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
                view.update(cx, |v, _| {
                    let player = v.player().unwrap();
                    assert_eq!((player.scrub, player.millis), (None, 2_000));
                });
                *checked.borrow_mut() = true;
            });
        });
        assert!(*ran.borrow(), "the release was not checked");
    }

    fn step(
        mut run: impl FnMut(&mut ReviewView, &mut Context<ReviewView>) -> bool + 'static,
    ) -> FileStep {
        Box::new(move |v, _, cx| run(v, cx))
    }

    /// Runs `script` on a window over the workspace `demo`.
    fn with_window(
        script: impl FnOnce(&mut ReviewView, &mut Window, &mut Context<ReviewView>) + 'static,
    ) {
        let ran = Rc::new(RefCell::new(false));
        let report = ran.clone();
        gpui_platform::headless().run(move |cx| {
            let services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let open = cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx))
            });
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                window
                    .update(cx, |v, w, cx| {
                        script(v, w, cx);
                        *report.borrow_mut() = true;
                    })
                    .expect("view");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(*ran.borrow(), "the script did not end");
    }

    #[test]
    fn a_video_plays_and_its_processes_end_on_pause_and_on_another_file() {
        let fake = FakeMedia::default();
        let running = fake.running.clone();
        let (counted, again) = (running.clone(), running.clone());
        with_open_file(
            PathBuf::from("demo"),
            "a\n",
            false,
            vec![
                step(move |v, cx| {
                    Arc::make_mut(&mut v.services).media = Arc::new(FakeMedia {
                        running: fake.running.clone(),
                    });
                    assert!(v.open_media(Path::new("a.mp4"), cx));
                    true
                }),
                step(|v, cx| {
                    let ready = v.media_probe().1 == Some(false);
                    if ready {
                        // A tap of Space, which waits to see whether another key follows.
                        v.nav.space = Some(false);
                        v.release_space(cx);
                    }
                    ready
                }),
                step(move |v, cx| {
                    let playing = counted.load(Ordering::SeqCst) == 1;
                    if playing {
                        v.toggle_play(cx);
                        assert_eq!(counted.load(Ordering::SeqCst), 0, "paused");
                        v.toggle_play(cx);
                    }
                    playing
                }),
                step(move |v, cx| {
                    let playing = again.load(Ordering::SeqCst) == 1;
                    if playing {
                        v.browse(PathBuf::from("b.png"), None, cx);
                        assert_eq!(again.load(Ordering::SeqCst), 0, "another file");
                    }
                    playing
                }),
                step(|v, _| v.media_probe().0.as_deref() == Some("picture")),
            ],
        );
        assert_eq!(running.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_svg_stays_text_with_its_drawing_beside_it_and_says_when_it_is_invalid() {
        with_open_file(
            PathBuf::from("demo"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"/>",
            false,
            vec![
                step(|v, cx| {
                    assert!(!v.open_media(Path::new("a.svg"), cx), "it opens as text");
                    v.open_document(None, PathBuf::from("demo/a.svg"), None, cx);
                    true
                }),
                step(|v, cx| {
                    let drawn = v.svg_shown() && {
                        v.draw_svg(cx);
                        v.media_probe().3 == Some(true)
                    };
                    if drawn {
                        assert!(matches!(v.shown_view(), View::Both));
                        let editor = v.editor.as_ref().unwrap().editor.clone();
                        editor.update(cx, |e, cx| e.restore("<svg", cx));
                    }
                    drawn
                }),
                step(|v, cx| {
                    v.draw_svg(cx);
                    v.media_probe().3 == Some(false)
                }),
            ],
        );
    }

    #[test]
    fn escape_leaves_full_screen_first_and_then_closes() {
        with_window(|v, w, cx| {
            assert!(v.open_media(Path::new("a.png"), cx));
            assert!(v.code_covered(), "the code is not on screen");
            v.enter_full_screen(w, cx);
            assert!(v.full_screen_shown());
            // Over a terminal there is nothing of it to leave or to cover.
            v.terminals.shown = true;
            assert!(!v.full_screen_shown());
            v.terminals.shown = false;
            assert!(v.media_key("escape", w, cx));
            assert!(!v.full_screen_shown() && v.media_shown());
            assert!(v.media_key("escape", w, cx));
            assert!(!v.media_shown());
            assert!(!v.media_key("escape", w, cx), "left for the others");
        });
    }

    #[test]
    fn switched_off_it_takes_nothing_and_what_it_showed_leaves() {
        with_window(|v, _, cx| {
            assert!(v.open_media(Path::new("a.png"), cx));
            Arc::make_mut(&mut v.services).activation = Some(Activations {
                load: Arc::new(|_| Default::default()),
                set: Arc::new(|_, _, _| Ok(())),
            });
            v.ext.activation.set(EXTENSION, Scope::Off);
            v.apply_activation(cx);
            assert!(!v.media_shown());
            for name in ["a.png", "a.mp4"] {
                assert!(!v.open_media(Path::new(name), cx), "{name}");
            }
        });
    }
}
