//! "Let's personalize your experience": the screen of a first run, and the choices it shares
//! with Settings. Each one applies and is stored as it is pressed, so what is never pressed
//! is never written over.
use super::backdrop::render_image;
use super::navigation::Panel;
use super::settings::{reduced_motion, zf, zpx};
use super::style::row;
use super::theme::{self, Face, Swatch, ink};
use super::{Context, ReviewView, ai, localize, tr};
use gpui::{
    Animation, AnimationExt, AnyElement, Div, FontWeight, ObjectFit, RenderImage, SharedString,
    Stateful, StyledImage, TextRun, Window, div, ease_in_out, ease_out_quint, img,
    linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba,
};
use pr00fview_core::domain::agent::{AiFeature, Experience, WELCOME_PREFERENCE};
use pr00fview_core::ports::picture::{BUILT_IN, BUILT_IN_PREFIX};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Names under which the choices are stored.
pub(super) const LAYOUT: &str = "layout";
pub(super) const FRONT: &str = "front";
const FRONT_AGENTS: &str = "agents";
const FRONT_CODE: &str = "code";
const DONE: &str = "done";

// The screen itself stays dark whatever theme is picked; the drawings show the theme.
const BACKGROUND: u32 = 0x090909;
const CARD: u32 = 0x101010;
const CARD_HOVER: u32 = 0x171717;
const EDGE: u32 = 0x2a2a2a;
const EDGE_HOVER: u32 = 0x606060;
const BODY: u32 = 0xd4d4d4;
const BRIGHT: u32 = 0xf6f6f6;
const QUIET: u32 = 0x999999;

/// The theme step's two rows; the other themes are chosen in Settings.
const DARK_THEMES: [&str; 5] = [DESIGNED, "Ocean", "Blood", "Ember", "Moss"];
const LIGHT_THEMES: [&str; 5] = ["Linen", "Paper", "Dawn", "Sky", "Sage"];
/// The designed theme, which is no palette.
const DESIGNED: &str = "Pr00fview";

/// How long the intro takes: the welcome, then its title moving into place.
const INTRO_TIME: Duration = Duration::from_millis(3200);

/// The welcome played before the first step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Intro {
    #[default]
    Due,
    /// Numbered, so the timer of an intro that was ended never ends a later one.
    Playing(u64),
    Over,
}

/// One question of the first-run screen, and at the end the space that was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Theme,
    /// Before the background, so picking a preset does not undo a picked image.
    Preset,
    Background,
    Layout,
    Ai,
    Ready,
}

impl Step {
    const ALL: [Self; 6] = [
        Self::Theme,
        Self::Preset,
        Self::Background,
        Self::Layout,
        Self::Ai,
        Self::Ready,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Theme => tr("Elegí tu luz", "Choose your light"),
            Self::Preset => tr("Dale un carácter", "Give it a character"),
            Self::Background => tr("Colgá algo en la pared", "Hang something on the wall"),
            Self::Layout => tr(
                "Acomodalo a tus manos",
                "Arrange it the way your hands know",
            ),
            Self::Ai => tr("¿Quién trabaja con vos?", "Who works here with you?"),
            Self::Ready => tr("Este espacio es tuyo", "This space is yours"),
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Theme => tr(
                "Los colores que vas a mirar todo el día.",
                "The colors you will look at all day.",
            ),
            Self::Preset => tr(
                "Un punto de partida; lo seguís ajustando después.",
                "A starting point; you keep tuning it next.",
            ),
            Self::Background => tr(
                "Una imagen detrás del código y la terminal, o nada.",
                "An image behind your code and terminal, or none.",
            ),
            Self::Layout => tr("¿De qué IDE venís?", "Which IDE do you come from?"),
            Self::Ai => tr("¿Cuánta IA querés?", "How much AI do you want?"),
            Self::Ready => tr(
                "Hecho a tu medida. Todo se puede cambiar después en Ajustes.",
                "Made to your measure. Everything can be changed later in Settings.",
            ),
        }
    }

    /// What the choice made on this step is called in the closing summary.
    fn label(self) -> &'static str {
        match self {
            Self::Theme => tr("Tema", "Theme"),
            Self::Preset => tr("Preajuste", "Preset"),
            Self::Background => tr("Fondo", "Background"),
            Self::Layout => tr("Distribución", "Layout"),
            Self::Ai => tr("IA", "AI"),
            Self::Ready => "",
        }
    }
}

/// Where the agents are in a drawing of the window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Agents {
    Away,
    Beside,
    InFront,
}

/// What one drawing of the window shows.
#[derive(Clone)]
struct Scene {
    colors: Swatch,
    text_image: Option<Arc<RenderImage>>,
    terminal_image: Option<Arc<RenderImage>>,
    side: bool,
    dock: bool,
    agents: Agents,
}

/// Where things are, after the editor someone comes from. Only what the window can already
/// do: the side bar open or closed, and the terminal under the code or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Arrangement {
    VsCode,
    JetBrains,
    Neovim,
}

impl Arrangement {
    const ALL: [Self; 3] = [Self::VsCode, Self::JetBrains, Self::Neovim];

    fn code(self) -> &'static str {
        match self {
            Self::VsCode => "vscode",
            Self::JetBrains => "jetbrains",
            Self::Neovim => "neovim",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::VsCode => "VS Code",
            Self::JetBrains => "JetBrains",
            Self::Neovim => "Neovim",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::VsCode => tr(
                "Explorador al costado y terminal debajo del código.",
                "Explorer at the side and a terminal under the code.",
            ),
            Self::JetBrains => tr(
                "Explorador al costado; la terminal se abre cuando la pedís.",
                "Explorer at the side; the terminal opens when you ask.",
            ),
            Self::Neovim => tr(
                "Solo el código: sin barra lateral ni paneles.",
                "Just the code: no side bar, no panels.",
            ),
        }
    }
}

thread_local! {
    /// Read and written on the GPUI thread only, like the other preferences.
    static ARRANGEMENT: Cell<Option<Arrangement>> = const { Cell::new(None) };
    static AGENTS_FRONT: Cell<bool> = const { Cell::new(false) };
    static ASK: Cell<bool> = const { Cell::new(false) };
    /// The place in `Step::ALL` of the first-run screen.
    static STEP: Cell<usize> = const { Cell::new(0) };
    static INTRO: Cell<Intro> = const { Cell::new(Intro::Due) };
    static INTROS: Cell<u64> = const { Cell::new(0) };
    /// The included images, read while the first-run screen is open to draw its cards.
    static PICTURES: RefCell<Vec<(String, Option<Arc<RenderImage>>)>> =
        const { RefCell::new(Vec::new()) };
}

/// Takes the stored choices; what was never chosen stays as the window is designed.
pub(super) fn set_stored(layout: Option<&str>, front: Option<&str>) {
    let layout = layout.map(str::trim);
    ARRANGEMENT.set(
        Arrangement::ALL
            .into_iter()
            .find(|a| Some(a.code()) == layout),
    );
    AGENTS_FRONT.set(front.map(str::trim) == Some(FRONT_AGENTS));
}

/// Makes the next window open on the first-run screen; call it before `run`.
pub fn ask_how_to_personalize() {
    ASK.set(true);
}

fn step() -> Step {
    Step::ALL[STEP.get()]
}

fn intro_showing() -> bool {
    INTRO.get() != Intro::Over
}

/// The themes of each row: the ones offered that are there, and the current one.
fn theme_rows() -> [Vec<String>; 2] {
    let (installed, chosen) = theme::palettes();
    let there = |name: &&str| *name == DESIGNED || installed.iter().any(|n| n == name);
    let mut rows = [DARK_THEMES, LIGHT_THEMES]
        .map(|row| row.into_iter().filter(there).map(str::to_owned).collect());
    let shown = |rows: &[Vec<String>; 2], name: &String| rows.iter().flatten().any(|n| n == name);
    if let Some(name) = chosen.filter(|n| installed.contains(n) && !shown(&rows, n)) {
        let page = Swatch::of(Some(&name), false).page;
        let brightness: u32 = page.to_be_bytes().map(u32::from).iter().sum();
        rows[usize::from(brightness > 382)].push(name);
    }
    rows
}

/// The palette of the choice `at` of the theme step; none for the designed theme.
fn palette_at(at: usize) -> Option<String> {
    let name = theme_rows().into_iter().flatten().nth(at)?;
    (name != DESIGNED).then_some(name)
}

fn picture(face: Face, at: usize) -> String {
    format!("{BUILT_IN_PREFIX}{}", BUILT_IN[face as usize][at])
}

fn read_picture(path: &str) -> Option<Arc<RenderImage>> {
    PICTURES.with_borrow(|all| all.iter().find(|p| p.0 == path)?.1.clone())
}

pub(super) fn asked() -> bool {
    ASK.take()
}

/// The level the stored choices amount to.
pub(super) fn experience() -> Experience {
    ai::level(AGENTS_FRONT.get())
}

fn level_name(level: Experience) -> &'static str {
    match level {
        Experience::CodeAndAi => tr("Código + IA", "Code + AI"),
        Experience::NoAi => tr("Sin IA", "No AI"),
        Experience::OnlyAi => tr("Solo IA", "Only AI"),
    }
}

fn level_line(level: Experience) -> &'static str {
    match level {
        Experience::CodeAndAi => tr(
            "Vos escribís. Los agentes también. Los checks deciden.",
            "You write. Agents write too. Checks decide.",
        ),
        Experience::NoAi => tr(
            "Si ABORRECES la IA, podes apagarla.",
            "If you DO NOT like AI, you can turn it off.",
        ),
        Experience::OnlyAi => tr(
            "Supongo que podés decirle: 'Make it better. No mistakes.'",
            "I guess you can just tell it: 'Make it better. No mistakes.'",
        ),
    }
}

/// A look made of the existing choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Preset {
    Plain,
    Scenery,
    Contrast,
}

impl ReviewView {
    pub(super) fn welcome_open(&self) -> bool {
        self.nav.welcome
    }

    pub(super) fn choose_experience(&mut self, level: Experience, cx: &mut Context<Self>) {
        if level == experience() {
            return;
        }
        for feature in AiFeature::ALL {
            match (self.services.ai_choices)(Some((feature, level.ai()))) {
                Ok(stored) => ai::set_stored(&stored),
                Err(e) => {
                    self.notice = Some(localize!(
                        "No se pudo guardar la preferencia: {e}",
                        "Could not save preference: {e}"
                    ));
                    cx.notify();
                    return;
                }
            }
        }
        AGENTS_FRONT.set(level.agents_in_front());
        let front = match level.agents_in_front() {
            true => FRONT_AGENTS,
            false => FRONT_CODE,
        };
        self.persist(FRONT, front.into(), cx);
        cx.notify();
    }

    pub(super) fn choose_arrangement(
        &mut self,
        chosen: Arrangement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_arrangement(chosen, cx);
        // The first-run screen puts the window as chosen when it closes.
        if !self.nav.welcome && !self.only_ai() {
            let panel = (chosen != Arrangement::Neovim).then_some(Panel::Files);
            // Settings stays open: the panel is what will be there when it closes.
            match self.nav.shows(Panel::Settings) {
                true => self.nav.before_settings = panel,
                false => self.nav.panel = panel,
            }
            match chosen {
                Arrangement::VsCode => {
                    self.open_dock(window, cx);
                    window.focus(&self.focus, cx);
                }
                _ => self.terminals.docked = false,
            }
        }
        cx.notify();
    }

    fn remember_arrangement(&mut self, chosen: Arrangement, cx: &mut Context<Self>) {
        ARRANGEMENT.set(Some(chosen));
        self.persist(LAYOUT, chosen.code().into(), cx);
    }

    /// Puts the window as chosen: the side bar, the terminal under the code and, with agents
    /// in front, their terminals over it. `opening`: a window starting on its own, which
    /// opens no shell for a panel.
    pub(super) fn arrange(&mut self, opening: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A window of its own: nothing of the layout applies, and no session is made.
        if self.only_ai() {
            if !self.terminals.shown {
                self.chat_home(window, cx);
            }
            return;
        }
        if let Some(chosen) = ARRANGEMENT.get() {
            self.nav.panel = (chosen != Arrangement::Neovim).then_some(Panel::Files);
            if chosen != Arrangement::VsCode {
                self.terminals.docked = false;
            } else if !opening {
                self.open_dock(window, cx);
                window.focus(&self.focus, cx);
            } else if let Some(tab) = self.shell_to_show() {
                self.terminals.dock_tab = Some(tab);
                self.open_dock(window, cx);
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    /// The tab of the chosen terminal, or of the first one, when there is any.
    fn shell_to_show(&self) -> Option<u64> {
        let sessions = &self.terminals.sessions;
        let chosen = self.terminals.selected.and_then(|id| sessions.get(id));
        let session = chosen.or_else(|| sessions.all().first())?;
        Some(session.active_tab().id)
    }

    /// Closes the first-run screen for good, keeping what was chosen on it.
    pub(super) fn finish_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.nav.welcome = false;
        INTRO.set(Intro::Due);
        self.persist(WELCOME_PREFERENCE, DONE.into(), cx);
        window.focus(&self.focus, cx);
        self.arrange(false, window, cx);
        STEP.set(0);
        for (_, image) in PICTURES.take() {
            if let Some(image) = image {
                cx.drop_image(image, None);
            }
        }
    }

    /// Skips what is left of the intro.
    pub(super) fn end_intro(&mut self, cx: &mut Context<Self>) {
        INTRO.set(Intro::Over);
        cx.notify();
    }

    /// The keys of the first-run screen: nothing behind it gets any.
    pub(super) fn welcome_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if intro_showing() {
            self.end_intro(cx);
            return;
        }
        let at = STEP.get();
        match key {
            "escape" => self.finish_welcome(window, cx),
            "enter" if step() == Step::Ready => self.finish_welcome(window, cx),
            "enter" => self.welcome_go(at + 1, cx),
            "backspace" => self.welcome_go(at.saturating_sub(1), cx),
            "left" | "up" | "right" | "down" => {
                let count = self.welcome_options(step()).len();
                let next = match self.welcome_chosen(step()) {
                    _ if count == 0 => return,
                    None => 0,
                    Some(at) if matches!(key, "left" | "up") => at.saturating_sub(1),
                    Some(at) => (at + 1).min(count - 1),
                };
                self.welcome_choose(step(), next, window, cx);
            }
            _ => {}
        }
    }

    fn welcome_go(&mut self, at: usize, cx: &mut Context<Self>) {
        STEP.set(at.min(Step::ALL.len() - 1));
        cx.notify();
    }

    /// The choices of a step, each with its name and a line about it.
    fn welcome_options(&self, step: Step) -> Vec<(String, &'static str)> {
        match step {
            Step::Theme => theme_rows()
                .into_iter()
                .flatten()
                .map(|name| (name, ""))
                .collect(),
            Step::Preset => vec![
                (
                    tr("Sobrio", "Plain").into(),
                    tr("Sin imágenes, sin ruido.", "No images, no noise."),
                ),
                (
                    tr("Con fondos", "Scenery").into(),
                    tr(
                        "Imágenes detrás de lo que leés.",
                        "Images behind what you read.",
                    ),
                ),
                (
                    tr("Alto contraste", "High contrast").into(),
                    tr("Texto y líneas más fuertes.", "Stronger text and lines."),
                ),
            ],
            Step::Background => std::iter::once(tr("Ninguno", "None").to_string())
                .chain(
                    (0..BUILT_IN[0].len())
                        .map(|at| format!("{} / {}", BUILT_IN[0][at], BUILT_IN[1][at])),
                )
                .map(|name| (name, ""))
                .collect(),
            Step::Layout => Arrangement::ALL
                .map(|at| (at.name().into(), at.about()))
                .into(),
            Step::Ai => Experience::ALL
                .map(|level| {
                    let mut name = level_name(level).to_string();
                    if level == Experience::CodeAndAi {
                        name = format!("{name} · {}", tr("recomendado", "recommended"));
                    }
                    (name, level_line(level))
                })
                .into(),
            Step::Ready => Vec::new(),
        }
    }

    /// Which choice of a step is on; none when it was never made or matches none.
    fn welcome_chosen(&self, step: Step) -> Option<usize> {
        let shown = theme::current();
        let text = shown.backdrop(Face::Text);
        let image = text.image.as_deref().filter(|_| !text.hidden);
        let scenery = match image {
            None => Some(0),
            Some(path) => (0..BUILT_IN[0].len())
                .find(|at| picture(Face::Text, *at) == path)
                .map(|at| at + 1),
        };
        match step {
            Step::Theme => {
                let chosen = theme::palettes().1.unwrap_or_else(|| DESIGNED.into());
                theme_rows().iter().flatten().position(|n| *n == chosen)
            }
            Step::Preset if theme::high_contrast() => Some(2),
            Step::Preset => scenery.filter(|at| *at < 2),
            Step::Background => scenery,
            Step::Layout => {
                let chosen = ARRANGEMENT.get()?;
                Arrangement::ALL.iter().position(|at| *at == chosen)
            }
            Step::Ai => Experience::ALL.iter().position(|l| *l == experience()),
            Step::Ready => None,
        }
    }

    fn welcome_choose(
        &mut self,
        step: Step,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match step {
            Step::Theme => self.choose_palette(palette_at(at), cx),
            Step::Preset => {
                let preset = [Preset::Plain, Preset::Scenery, Preset::Contrast][at];
                self.apply_preset(preset, cx);
            }
            Step::Background => self.choose_scenery(at.checked_sub(1), cx),
            Step::Layout => self.choose_arrangement(Arrangement::ALL[at], window, cx),
            Step::Ai => self.choose_experience(Experience::ALL[at], cx),
            Step::Ready => {}
        }
        cx.notify();
    }

    fn apply_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        self.choose_contrast(preset == Preset::Contrast, cx);
        self.choose_scenery((preset == Preset::Scenery).then_some(0), cx);
    }

    /// Puts the built-in images of that place behind the text and the terminal, or none.
    fn choose_scenery(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        for face in [Face::Text, Face::Terminal] {
            match at {
                Some(at) => self.choose_image(face, picture(face, at).as_ref(), cx),
                None => self.change_appearance(|a| a.backdrop_mut(face).hidden = true, cx),
            }
        }
    }

    pub(super) fn experience_choice(&self, cx: &mut Context<Self>) -> Div {
        let chosen = experience();
        let cards = Experience::ALL.map(|level| {
            let id = match level {
                Experience::CodeAndAi => "level-both",
                Experience::NoAi => "level-none",
                Experience::OnlyAi => "level-only",
            };
            let mut name = level_name(level).to_string();
            if level == Experience::CodeAndAi {
                name = format!("{name} · {}", tr("recomendado", "recommended"));
            }
            option(id, name, level_line(level), level == chosen)
                .on_click(cx.listener(move |v, _, _, cx| v.choose_experience(level, cx)))
        });
        div().flex().flex_col().gap(zpx(6.)).children(cards)
    }

    pub(super) fn arrangement_choice(&self, cx: &mut Context<Self>) -> Div {
        let chosen = ARRANGEMENT.get();
        let cards = Arrangement::ALL.map(|at| {
            option(at.code(), at.name().into(), at.about(), chosen == Some(at))
                .on_click(cx.listener(move |v, _, window, cx| v.choose_arrangement(at, window, cx)))
        });
        div().flex().flex_col().gap(zpx(6.)).children(cards)
    }

    /// Reads the included images once, off the GPUI thread.
    fn welcome_pictures(&self, cx: &mut Context<Self>) {
        if PICTURES.with_borrow(|all| !all.is_empty()) {
            return;
        }
        for face in [Face::Text, Face::Terminal] {
            for at in 0..BUILT_IN[face as usize].len() {
                let path = picture(face, at);
                PICTURES.with_borrow_mut(|all| all.push((path.clone(), None)));
                let pictures = self.services.pictures.clone();
                let file = PathBuf::from(&path);
                let job = cx.background_executor().spawn(async move {
                    let read = pictures.load(&file).ok()?;
                    render_image(read)
                });
                cx.spawn(async move |this, cx| {
                    let image = job.await;
                    this.update(cx, |_, cx| {
                        // Nothing to keep when the screen was closed meanwhile.
                        PICTURES.with_borrow_mut(|all| {
                            if let Some(entry) = all.iter_mut().find(|p| p.0 == path) {
                                entry.1 = image;
                                cx.notify();
                            }
                        });
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// The window as it is chosen so far.
    fn welcome_scene(&self) -> Scene {
        let shown = theme::current();
        let image = |face: Face| {
            let backdrop = shown.backdrop(face);
            let path = backdrop.image.as_deref().filter(|_| !backdrop.hidden)?;
            let loaded = || self.nav.look.backdrops[face as usize].image.clone();
            read_picture(path).or_else(loaded)
        };
        let arrangement = ARRANGEMENT.get();
        Scene {
            colors: Swatch::current(),
            text_image: image(Face::Text),
            terminal_image: image(Face::Terminal),
            side: arrangement != Some(Arrangement::Neovim),
            dock: arrangement == Some(Arrangement::VsCode),
            agents: match experience() {
                Experience::CodeAndAi => Agents::Beside,
                Experience::NoAi => Agents::Away,
                Experience::OnlyAi => Agents::InFront,
            },
        }
    }

    /// The window as it would be with the choice `at` of a step.
    fn welcome_option_scene(&self, step: Step, at: usize, base: &Scene) -> Scene {
        let mut scene = base.clone();
        let scenery = |at: Option<usize>, scene: &mut Scene| {
            let read = |face| at.and_then(|at| read_picture(&picture(face, at)));
            scene.text_image = read(Face::Text);
            scene.terminal_image = read(Face::Terminal);
        };
        // The agents are only drawn where they are the question.
        if step != Step::Ai {
            scene.agents = Agents::Away;
        }
        match step {
            Step::Theme => {
                scene.colors = Swatch::of(palette_at(at).as_deref(), theme::high_contrast());
            }
            Step::Preset => {
                scene.colors = Swatch::of(theme::palettes().1.as_deref(), at == 2);
                scenery((at == 1).then_some(0), &mut scene);
            }
            Step::Background => scenery(at.checked_sub(1), &mut scene),
            Step::Layout => {
                scene.side = Arrangement::ALL[at] != Arrangement::Neovim;
                scene.dock = Arrangement::ALL[at] == Arrangement::VsCode;
            }
            Step::Ai => {
                scene.agents = match Experience::ALL[at] {
                    Experience::CodeAndAi => Agents::Beside,
                    Experience::NoAi => Agents::Away,
                    Experience::OnlyAi => Agents::InFront,
                };
            }
            Step::Ready => {}
        }
        scene
    }

    fn welcome_cards(&self, at_step: Step, cx: &mut Context<Self>) -> Div {
        let chosen = self.welcome_chosen(at_step);
        let base = self.welcome_scene();
        // The themes are two rows of five: smaller cards, that share the width.
        let themes = at_step == Step::Theme;
        let mut cards: Vec<_> = self
            .welcome_options(at_step)
            .into_iter()
            .enumerate()
            .map(|(at, (name, about))| {
                let selected = chosen == Some(at);
                let scene = self.welcome_option_scene(at_step, at, &base);
                div()
                    .id(("welcome-option", at))
                    .map(|el| match themes {
                        true => el
                            .flex_grow(1.)
                            .flex_basis(zpx(96.))
                            .min_w_0()
                            .max_w(zpx(164.))
                            .p(zpx(5.)),
                        false => el.flex_none().w(zpx(216.)).max_w_full().p(zpx(8.)),
                    })
                    .flex()
                    .flex_col()
                    .gap(zpx(8.))
                    .border_2()
                    .border_color(rgb(if selected { BRIGHT } else { EDGE }))
                    .rounded(zpx(10.))
                    .bg(rgb(if selected { CARD_HOVER } else { CARD }))
                    .cursor_pointer()
                    .when(!selected, |el| {
                        el.hover(|s| s.border_color(rgb(EDGE_HOVER)).bg(rgb(CARD_HOVER)))
                    })
                    .child(match themes {
                        true => drawing(&scene, 68., 0.65),
                        false => drawing(&scene, 116., 1.),
                    })
                    .child(
                        row()
                            .gap(zpx(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(BRIGHT))
                                    .child(name),
                            )
                            .when(selected, |el| {
                                el.child(
                                    div()
                                        .flex_none()
                                        .size(zpx(8.))
                                        .rounded_full()
                                        .bg(rgb(BRIGHT)),
                                )
                            }),
                    )
                    .when(!about.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(zpx(12.))
                                .line_height(zpx(18.))
                                .text_color(rgb(QUIET))
                                .child(about),
                        )
                    })
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.welcome_choose(at_step, at, window, cx)
                    }))
            })
            .collect();
        let line = || row().flex_wrap().items_stretch().justify_center().w_full();
        if !themes {
            return line().gap(zpx(12.)).children(cards);
        }
        let light = cards.split_off(theme_rows()[0].len());
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .child(line().gap(zpx(8.)).children(cards))
            .child(line().gap(zpx(8.)).children(light))
    }

    /// What was chosen, each line leading back to its step.
    fn welcome_summary(&self, cx: &mut Context<Self>) -> Div {
        let lines = Step::ALL.into_iter().enumerate().filter_map(|(at, step)| {
            if matches!(step, Step::Preset | Step::Ready) {
                return None;
            }
            let name = self
                .welcome_chosen(step)
                .and_then(|chosen| self.welcome_options(step).into_iter().nth(chosen))
                .map_or_else(
                    || match step {
                        Step::Layout => tr("Como viene", "As it comes").into(),
                        _ => tr("Tu imagen", "Your own").into(),
                    },
                    |option| option.0,
                );
            Some(
                div()
                    .id(("welcome-summary", at))
                    .flex_none()
                    .px(zpx(14.))
                    .py(zpx(8.))
                    .border_1()
                    .border_color(rgb(EDGE))
                    .rounded(zpx(8.))
                    .bg(rgb(CARD))
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgb(EDGE_HOVER)).bg(rgb(CARD_HOVER)))
                    .child(
                        div()
                            .text_size(zpx(11.))
                            .text_color(rgb(QUIET))
                            .child(step.label()),
                    )
                    .child(div().text_color(rgb(BRIGHT)).child(name))
                    .on_click(cx.listener(move |v, _, _, cx| v.welcome_go(at, cx))),
            )
        });
        row()
            .flex_wrap()
            .justify_center()
            .gap(zpx(10.))
            .children(lines)
    }

    /// The first-run screen, over the whole window.
    pub(super) fn welcome_view(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.nav.welcome {
            return None;
        }
        self.welcome_pictures(cx);
        let intro = self.welcome_intro(window, cx);
        let at = STEP.get();
        let current = step();
        let ready = current == Step::Ready;
        let questions = Step::ALL.len() - 1;

        let header = row()
            .flex_none()
            .gap(zpx(12.))
            .px(zpx(20.))
            .py(zpx(14.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(zpx(TITLE_LINE))
                    .text_color(rgb(QUIET))
                    // The intro's title is still on its way here.
                    .when(intro.is_some(), |el| el.invisible())
                    .child(title()),
            )
            .when(!ready, |el| {
                el.child(
                    button("welcome-skip", tr("Omitir", "Skip"), false)
                        .on_click(cx.listener(|v, _, w, cx| v.finish_welcome(w, cx))),
                )
            });

        let chosen = self.welcome_chosen(current).unwrap_or(usize::MAX);
        // A short window gets a smaller preview, so the choices stay in sight.
        let room = f32::from(window.viewport_size().height) / zf(1.);
        let tall = if ready {
            (room - 420.).clamp(150., 340.)
        } else if current == Step::Theme {
            (room - 560.).clamp(96., 220.)
        } else {
            (room - 470.).clamp(120., 244.)
        };
        let preview = div()
            .w_full()
            .max_w(zpx(if ready { 760. } else { 600. }))
            .child(drawing(
                &self.welcome_scene(),
                tall,
                (tall / if ready { 130. } else { 116. }).max(1.),
            ));
        let page = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(zpx(18.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(zpx(4.))
                    .text_center()
                    .child(
                        div()
                            .text_size(zpx(26.))
                            .line_height(zpx(34.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(BRIGHT))
                            .child(current.title()),
                    )
                    .child(div().text_color(rgb(QUIET)).child(current.about())),
            )
            .child(fade(
                format!("welcome-preview-{at}-{chosen}"),
                preview,
                0.55,
                0.,
            ))
            .child(match ready {
                true => self.welcome_summary(cx),
                false => self.welcome_cards(current, cx),
            })
            // With the question of who works here, which agents the «+» offers.
            .when(
                current == Step::Ai && experience() != Experience::NoAi,
                |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(zpx(6.))
                            .child(div().text_color(rgb(QUIET)).child(tr(
                                "Los agentes que ofrece el botón +",
                                "The agents the + button offers",
                            )))
                            .child(self.menu_agents_choice(cx)),
                    )
                },
            );

        let dots = row()
            .flex_none()
            .gap(zpx(6.))
            .children((0..questions).map(|dot| {
                div()
                    .id(("welcome-dot", dot))
                    .py(zpx(6.))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(zpx(if dot == at { 28. } else { 14. }))
                            .h(zpx(4.))
                            .rounded_full()
                            .bg(rgb(if dot <= at { BRIGHT } else { EDGE })),
                    )
                    .on_click(cx.listener(move |v, _, _, cx| v.welcome_go(dot, cx)))
            }));
        let back = button("welcome-back", tr("Atrás", "Back"), false)
            .when(at == 0, |el| el.invisible())
            .on_click(cx.listener(move |v, _, _, cx| v.welcome_go(at.saturating_sub(1), cx)));
        let forward = match ready {
            true => button("welcome-done", tr("Empezar", "Start"), true)
                .on_click(cx.listener(|v, _, w, cx| v.finish_welcome(w, cx))),
            false => button("welcome-next", tr("Siguiente", "Next"), true)
                .on_click(cx.listener(move |v, _, _, cx| v.welcome_go(at + 1, cx))),
        };
        let footer = row()
            .flex_none()
            .flex_wrap()
            .justify_between()
            .gap(zpx(10.))
            .px(zpx(20.))
            .py(zpx(12.))
            .border_t_1()
            .border_color(rgb(EDGE))
            .child(back)
            .child(dots)
            .child(forward);

        Some(
            div()
                .id("welcome")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .flex_col()
                .bg(rgb(BACKGROUND))
                .text_color(rgb(BODY))
                .child(header)
                .child(
                    // One scroll position for each step, so each starts at its question.
                    div()
                        .id(("welcome-step", at))
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .flex_none()
                                .my_auto()
                                .w_full()
                                .px(zpx(20.))
                                .py(zpx(16.))
                                .child(fade(format!("welcome-page-{at}"), page, 0., 10.)),
                        ),
                )
                .child(footer)
                .children(intro),
        )
    }

    /// The welcome over the first step: on black, its title over moving gradients, which
    /// then shrinks into the header while the screen under it shows. It animates once, so
    /// nothing keeps asking for frames; with reduced motion there is none.
    fn welcome_intro(&self, window: &Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if reduced_motion() {
            INTRO.set(Intro::Over);
        }
        let play = match INTRO.get() {
            Intro::Over => return None,
            Intro::Playing(play) => play,
            Intro::Due => {
                let play = INTROS.get() + 1;
                INTROS.set(play);
                INTRO.set(Intro::Playing(play));
                let timer = cx.background_executor().timer(INTRO_TIME);
                cx.spawn(async move |this, cx| {
                    timer.await;
                    this.update(cx, |v, cx| {
                        if INTRO.get() == Intro::Playing(play) {
                            v.end_intro(cx);
                        }
                    })
                    .ok();
                })
                .detach();
                play
            }
        };

        let style = window.text_style();
        let text = SharedString::from(title());
        let small = f32::from(style.font_size.to_pixels(window.rem_size()));
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(text.clone(), px(small), &[run], None);
        let per_size = f32::from(line.width) / small;
        let view = window.viewport_size();
        let (width, height) = (f32::from(view.width), f32::from(view.height));
        // As large as asked, or as the window lets it be in one line.
        let large = (40. * zf(1.)).min((width - 48. * zf(1.)) / per_size);
        // Where the header draws its title, which shares its row with the Skip button.
        let left = 20. * zf(1.);
        let top = (14. + (32. - TITLE_LINE) / 2.) * zf(1.) + 1.;
        let end_line = TITLE_LINE * zf(1.);

        let phase = |done: f32, from: f32, to: f32| ((done - from) / (to - from)).clamp(0., 1.);
        let turn = Animation::new(INTRO_TIME);
        let frames = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .with_animation(("welcome-intro-frames", play), turn, move |el, done| {
                let moved = ease_in_out(phase(done, 0.68, 1.));
                let shown = ease_out_quint()(phase(done, 0.14, 0.42));
                let glow = phase(done, 0.04, 0.34) * (1. - moved);
                let layer = || div().absolute().top_0().left_0().size_full();
                let wash = |angle: f32, color: u32, reach: f32| {
                    layer().opacity(glow).bg(linear_gradient(
                        angle + 110. * done,
                        linear_color_stop(rgba(color << 8 | 0x8c), 0.),
                        linear_color_stop(rgba(color << 8), reach),
                    ))
                };
                let size = large + (small - large) * moved;
                let tall = large * 1.4 + (end_line - large * 1.4) * moved;
                let from_left = (width - per_size * size) / 2.;
                let from_top = (height - tall) / 2. + 14. * zf(1.) * (1. - shown);
                let tone =
                    |from: u32, to: u32| (from as f32 + (to as f32 - from as f32) * moved) as u32;
                let gray = tone(BRIGHT & 0xff, QUIET & 0xff);
                el.child(layer().opacity(1. - moved).bg(rgb(0x000000)))
                    .child(wash(110., 0x5b3bd6, 0.7))
                    .child(wash(290., 0x0f9d8f, 0.6))
                    .child(wash(20., 0xc0417a, 0.4))
                    .child(
                        div()
                            .absolute()
                            .left(px(from_left + (left - from_left) * moved))
                            .top(px(from_top + (top - from_top) * moved))
                            .whitespace_nowrap()
                            .text_size(px(size))
                            .line_height(px(tall))
                            .opacity(shown)
                            .text_color(rgb(gray * 0x010101))
                            .child(text.clone()),
                    )
            });
        Some(
            div()
                .id("welcome-intro")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .child(frames)
                // Any press ends the intro; this one says so.
                .child(div().absolute().top(zpx(14.)).right(zpx(20.)).child(button(
                    "welcome-intro-skip",
                    tr("Omitir", "Skip"),
                    false,
                )))
                .on_any_mouse_down(cx.listener(|v, _, _, cx| {
                    cx.stop_propagation();
                    v.end_intro(cx);
                })),
        )
    }
}

/// The height of the header's title line, where the intro's title lands.
const TITLE_LINE: f32 = 24.;

fn title() -> &'static str {
    tr(
        "Personalicemos tu experiencia",
        "Let's personalize your experience",
    )
}

/// `content` coming in from `from` opacity and `rise` pixels below, once per `id`; as it is
/// with reduced motion.
fn fade(id: String, content: Div, from: f32, rise: f32) -> AnyElement {
    if reduced_motion() {
        return content.into_any_element();
    }
    let turn = Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint());
    content
        .relative()
        .with_animation(SharedString::from(id), turn, move |el, done| {
            el.opacity(from + (1. - from) * done)
                .top(zpx(rise * (1. - done)))
        })
        .into_any_element()
}

fn button(id: &'static str, name: &'static str, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(zpx(18.))
        .line_height(zpx(32.))
        .rounded(zpx(6.))
        .border_1()
        .border_color(rgb(if primary { BRIGHT } else { EDGE }))
        .cursor_pointer()
        .when(primary, |el| {
            el.bg(rgb(BRIGHT))
                .text_color(rgb(BACKGROUND))
                .font_weight(FontWeight::SEMIBOLD)
                .hover(|s| s.bg(rgb(BODY)))
        })
        .when(!primary, |el| {
            el.hover(|s| s.bg(rgb(CARD_HOVER)).border_color(rgb(EDGE_HOVER)))
        })
        .child(name)
}

/// Lines of code as drawn: the indent, then each word's length and syntax color.
const CODE: [(f32, &[(f32, usize)]); 9] = [
    (0., &[(16., 1), (26., 5), (10., 7)]),
    (8., &[(12., 1), (18., 6), (6., 7), (24., 2)]),
    (8., &[(34., 0)]),
    (8., &[(12., 1), (22., 4), (16., 5)]),
    (16., &[(20., 6), (6., 7), (14., 3)]),
    (16., &[(30., 5), (18., 2)]),
    (8., &[(6., 7)]),
    (0., &[(4., 7)]),
    (0., &[(14., 1), (20., 4)]),
];

fn bar(width: f32, unit: f32, color: u32) -> Div {
    div()
        .flex_none()
        .w(zpx(width * unit))
        .h(zpx(2.5 * unit))
        .rounded(zpx(unit))
        .bg(rgb(color))
}

/// A part of the window with `image` behind it.
fn pane(background: u32, image: Option<&Arc<RenderImage>>) -> Div {
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(rgb(background))
        .when_some(image, |el, image| {
            el.child(
                div().absolute().top_0().left_0().size_full().child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .opacity(0.45),
                ),
            )
        })
}

fn lines(unit: f32) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .gap(zpx(3. * unit))
        .p(zpx(5. * unit))
}

fn terminal(scene: &Scene, unit: f32, agent: bool) -> Div {
    let colors = &scene.colors;
    let line = |mark: u32, words: &[f32]| {
        row()
            .flex_none()
            .gap(zpx(3. * unit))
            .child(bar(3., unit, mark))
            .children(words.iter().map(|w| bar(*w, unit, colors.terminal_text)))
    };
    let prompt = colors.syntax[2];
    pane(colors.terminal, scene.terminal_image.as_ref()).child(
        lines(unit)
            .child(line(prompt, &[14., 20.]))
            .when(agent, |el| {
                el.child(line(colors.syntax[1], &[30.]))
                    .child(line(colors.syntax[5], &[12., 22.]))
                    .child(line(colors.syntax[5], &[26.]))
                    .child(line(colors.syntax[3], &[18., 8.]))
            })
            .child(line(prompt, &[10.])),
    )
}

/// The window drawn small: its bar, side bar, code, terminal and agents.
fn drawing(scene: &Scene, height: f32, unit: f32) -> Div {
    let colors = &scene.colors;
    let dot = || {
        div()
            .size(zpx(3. * unit))
            .rounded_full()
            .bg(rgb(colors.muted))
    };
    let top = row()
        .flex_none()
        .gap(zpx(2.5 * unit))
        .px(zpx(4. * unit))
        .h(zpx(9. * unit))
        .bg(rgb(colors.panel))
        .border_b_1()
        .border_color(rgb(colors.line))
        .child(dot())
        .child(dot())
        .child(dot());
    let side = div()
        .flex_none()
        .w(relative(0.2))
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(zpx(4. * unit))
        .p(zpx(4. * unit))
        .bg(rgb(colors.panel))
        .border_r_1()
        .border_color(rgb(colors.line))
        .children(
            [
                (0., 20.),
                (4., 16.),
                (4., 22.),
                (4., 12.),
                (0., 18.),
                (4., 14.),
            ]
            .map(|(indent, width)| {
                row()
                    .flex_none()
                    .pl(zpx(indent * unit))
                    .child(bar(width, unit, colors.muted))
            }),
        );
    let code = pane(colors.page, scene.text_image.as_ref()).child(lines(unit).children(CODE.map(
        |(indent, words)| {
            row()
                .flex_none()
                .gap(zpx(3. * unit))
                .pl(zpx(indent * unit))
                .children(words.iter().map(|(width, token)| {
                    let color = match token {
                        7 => colors.text,
                        token => colors.syntax[*token],
                    };
                    bar(*width, unit, color)
                }))
        },
    )));
    let main = div().flex_1().min_w_0().flex().flex_col();
    let main = match scene.agents {
        Agents::InFront => main.child(terminal(scene, unit, true)),
        _ => main.child(code).when(scene.dock, |el| {
            el.child(
                div()
                    .flex_none()
                    .h(relative(0.34))
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(rgb(colors.line))
                    .child(terminal(scene, unit, false)),
            )
        }),
    };
    div()
        .flex_none()
        .w_full()
        .h(zpx(height))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(zpx(3. * unit))
        .border_1()
        .border_color(rgb(colors.line))
        .bg(rgb(colors.page))
        .child(top)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .when(scene.side, |el| el.child(side))
                .child(main)
                .when(scene.agents == Agents::Beside, |el| {
                    el.child(
                        div()
                            .flex_none()
                            .w(relative(0.3))
                            .flex()
                            .flex_col()
                            .border_l_1()
                            .border_color(rgb(colors.line))
                            .child(terminal(scene, unit, true)),
                    )
                }),
        )
}

/// A choice with a line about it.
fn option(id: &'static str, name: String, about: &'static str, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .p(zpx(10.))
        .border_1()
        .border_color(rgb(if selected {
            ink::green()
        } else {
            ink::border()
        }))
        .rounded(zpx(6.))
        .cursor_pointer()
        .when(selected, |el| el.bg(rgb(ink::active())))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
        .child(
            div()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(about),
        )
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::super::editor_regressions::plain_view;
    use super::*;
    use crate::ui::worktrees_view::offered_agents;
    use pr00fview_core::domain::agent::{Activity, Agent, Presence};
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    static STORED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    static CHOICES: Mutex<String> = Mutex::new(String::new());

    #[test]
    fn the_first_run_choices_apply_and_are_stored_and_nothing_else_is() {
        gpui_platform::headless().run(|cx| {
            let view = cx.new(|cx| {
                let mut view = plain_view(Path::new("welcome-workspace"), "", cx);
                let services = Arc::get_mut(&mut view.services).unwrap();
                services.save_preference = |name, value| {
                    STORED.lock().unwrap().push((name.into(), value.into()));
                    Ok(())
                };
                services.ai_choices =
                    |change| {
                        let mut stored = CHOICES.lock().unwrap();
                        if let Some((feature, on)) = change {
                            *stored = AiFeature::stored(|f| {
                                if f == feature { on } else { f.chosen(&stored) }
                            });
                        }
                        Ok(stored.clone())
                    };
                view
            });
            view.update(cx, |v, cx| {
                // Nothing was chosen: the recommended level, and no layout of its own.
                set_stored(None, None);
                assert_eq!(experience(), Experience::CodeAndAi);
                assert!(!v.nav.welcome);
                v.choose_experience(Experience::CodeAndAi, cx);
                assert!(CHOICES.lock().unwrap().is_empty());

                v.terminals.agents.insert(
                    1,
                    Presence {
                        agent: Agent::ClaudeCode,
                        activity: None,
                    },
                );
                let id = v.terminals.sessions.create(Path::new("welcome-workspace"));
                let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
                let working = Presence {
                    agent: Agent::ClaudeCode,
                    activity: Some(Activity::Working),
                };
                v.terminals.agents.insert(tab, working);
                let said = |v: &ReviewView| {
                    let session = v.terminals.sessions.get(id).unwrap();
                    let agent = v.terminals.session_agent(session);
                    (agent.is_some(), v.terminals.session_working(session))
                };
                assert_eq!(said(v), (true, 1));
                // None, each terminal agent and each integrated agent.
                assert_eq!(offered_agents().len(), Agent::ALL.len() * 2 + 1);

                v.choose_experience(Experience::NoAi, cx);
                assert_eq!(experience(), Experience::NoAi);
                // Neither a row says of an agent nor a new worktree starts one.
                assert_eq!(said(v), (false, 0));
                assert_eq!(offered_agents(), [None]);
                let stored = CHOICES.lock().unwrap().clone();
                for feature in AiFeature::ALL {
                    assert!(!feature.chosen(&stored), "{feature:?}");
                }
                assert!(v.terminals.agent(1).is_none());

                v.choose_experience(Experience::OnlyAi, cx);
                assert_eq!(experience(), Experience::OnlyAi);
                assert_eq!(*CHOICES.lock().unwrap(), "");
                assert!(v.terminals.agent(1).is_some());

                v.remember_arrangement(Arrangement::Neovim, cx);
            });
            let timer = cx.background_executor().timer(Duration::from_millis(400));
            cx.spawn(async move |cx| {
                timer.await;
                cx.update(|cx| cx.quit());
            })
            .detach();
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        let stored = STORED.lock().unwrap();
        let last = |name: &str| {
            let found = stored.iter().rev().find(|(n, _)| n == name);
            found.map(|(_, value)| value.as_str())
        };
        assert_eq!(last(FRONT), Some("agents"));
        assert_eq!(last(LAYOUT), Some("neovim"));
        assert_eq!(
            stored
                .iter()
                .filter(|(n, _)| n != FRONT && n != LAYOUT)
                .count(),
            0
        );
    }

    #[test]
    fn the_keyboard_walks_the_steps_and_a_choice_applies_as_it_is_made() {
        let done = std::rc::Rc::new(Cell::new(false));
        let ran = done.clone();
        gpui_platform::headless().run(move |cx| {
            let view = cx.new(|cx| plain_view(Path::new("welcome-keys"), "", cx));
            let shown = view.clone();
            let open = cx.open_window(Default::default(), move |_, _| shown);
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                window
                    .update(cx, |v, window, cx| {
                        set_stored(None, None);
                        v.nav.welcome = true;
                        v.end_intro(cx);
                        assert_eq!(step(), Step::Theme);
                        v.welcome_key("backspace", window, cx);
                        assert_eq!(step(), Step::Theme);
                        v.welcome_key("enter", window, cx);
                        // A preset is a background and a contrast, and says which is on.
                        assert_eq!(v.welcome_chosen(Step::Preset), Some(0));
                        v.welcome_key("right", window, cx);
                        assert_eq!(v.welcome_chosen(Step::Preset), Some(1));
                        assert_eq!(v.welcome_chosen(Step::Background), Some(1));
                        v.welcome_key("right", window, cx);
                        assert_eq!(v.welcome_chosen(Step::Preset), Some(2));
                        assert_eq!(v.welcome_chosen(Step::Background), Some(0));
                        v.welcome_key("left", window, cx);
                        v.welcome_key("left", window, cx);
                        assert_eq!(v.welcome_chosen(Step::Preset), Some(0));
                        assert!(!theme::high_contrast());
                        for expected in [Step::Background, Step::Layout] {
                            v.welcome_key("enter", window, cx);
                            assert_eq!(step(), expected);
                        }
                        // Nothing is chosen until an arrow or a press chooses it.
                        assert_eq!(v.welcome_chosen(Step::Layout), None);
                        v.welcome_key("right", window, cx);
                        assert_eq!(ARRANGEMENT.get(), Some(Arrangement::VsCode));
                        v.welcome_key("down", window, cx);
                        v.welcome_key("right", window, cx);
                        v.welcome_key("right", window, cx);
                        assert_eq!(ARRANGEMENT.get(), Some(Arrangement::Neovim));
                        v.welcome_key("left", window, cx);
                        assert_eq!(ARRANGEMENT.get(), Some(Arrangement::JetBrains));
                        // The window itself is arranged when the screen closes.
                        assert!(!v.terminals.docked);
                        v.welcome_key("backspace", window, cx);
                        assert_eq!(step(), Step::Background);
                        v.welcome_key("enter", window, cx);
                        v.welcome_key("enter", window, cx);
                        assert_eq!(step(), Step::Ai);
                        assert!(v.welcome_view(window, cx).is_some());
                        // The last step shows the space that was made.
                        v.welcome_key("enter", window, cx);
                        assert_eq!(step(), Step::Ready);
                        assert!(v.welcome_view(window, cx).is_some() && v.welcome_open());
                        v.welcome_key("enter", window, cx);
                        assert!(!v.welcome_open());
                        // Asked for again, it starts over, and Escape skips from any step.
                        v.nav.welcome = true;
                        assert_eq!(step(), Step::Theme);
                        // The intro plays again, and takes the first key.
                        v.welcome_key("escape", window, cx);
                        assert!(v.welcome_open() && !intro_showing());
                        v.welcome_key("enter", window, cx);
                        v.welcome_key("escape", window, cx);
                        assert!(!v.welcome_open());
                        assert_eq!(step(), Step::Theme);
                        ran.set(true);
                    })
                    .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(done.get());
    }

    #[test]
    fn start_closes_the_screen_and_puts_the_window_as_chosen() {
        let done = std::rc::Rc::new(Cell::new(false));
        let ran = done.clone();
        gpui_platform::headless().run(move |cx| {
            let view = cx.new(|cx| plain_view(Path::new("welcome-window"), "", cx));
            let shown = view.clone();
            let open = cx.open_window(Default::default(), move |_, _| shown);
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                window
                    .update(cx, |v, window, cx| {
                        v.nav.welcome = true;
                        assert!(v.welcome_view(window, cx).is_some());
                        // Skipped as it came: nothing is rearranged and no terminal shown.
                        v.finish_welcome(window, cx);
                        assert!(!v.nav.welcome && v.welcome_view(window, cx).is_none());
                        assert!(v.nav.shows(Panel::Files) && !v.terminals.shown);

                        // Only AI greets: no layout applies and no session is made.
                        set_stored(Some("neovim"), Some("agents"));
                        v.arrange(true, window, cx);
                        assert!(!v.terminals.shown && !v.terminals.docked);
                        assert!(v.terminals.sessions.all().is_empty());
                        v.new_terminal(window, cx);
                        v.back_to_code(window, cx);
                        assert!(!v.terminals.shown);

                        // A window opening with the panel chosen opens no shell of its own.
                        set_stored(Some("vscode"), Some("code"));
                        v.arrange(true, window, cx);
                        assert!(v.terminals.docked);
                        assert_eq!(v.terminals.sessions.all().len(), 1);

                        // A choice made later shows at once, and Settings stays open.
                        v.choose_arrangement(Arrangement::Neovim, window, cx);
                        assert!(v.nav.open_panel().is_none() && !v.terminals.docked);
                        v.choose_arrangement(Arrangement::VsCode, window, cx);
                        assert!(v.nav.shows(Panel::Files) && v.terminals.docked);
                        v.show_settings(cx);
                        v.choose_arrangement(Arrangement::Neovim, window, cx);
                        assert!(v.nav.shows(Panel::Settings) && !v.terminals.docked);
                        assert!(v.nav.before_settings.is_none());
                        v.choose_arrangement(Arrangement::JetBrains, window, cx);
                        assert!(v.nav.before_settings == Some(Panel::Files));

                        // Opening the project rebuilds the navigation: what is still to be
                        // shown or arranged at start-up stays.
                        v.nav.welcome = true;
                        v.nav.arranging = true;
                        v.setup_navigation(cx);
                        assert!(v.nav.welcome, "the first-run screen was dropped");
                        assert!(v.nav.arranging, "the layout was not applied");
                        ran.set(true);
                    })
                    .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(done.get());
    }

    #[test]
    fn the_intro_takes_the_first_key_ends_on_its_own_and_reduced_motion_has_none() {
        let done = std::rc::Rc::new(Cell::new(false));
        let ran = done.clone();
        gpui_platform::headless().run(move |cx| {
            let view = cx.new(|cx| plain_view(Path::new("welcome-intro"), "", cx));
            let shown = view.clone();
            let open = cx.open_window(Default::default(), move |_, _| shown);
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                window
                    .update(cx, |v, window, cx| {
                        set_stored(None, None);
                        v.nav.welcome = true;
                        assert!(v.welcome_view(window, cx).is_some());
                        assert!(intro_showing());
                        // The key only ends the intro: it neither skips nor advances.
                        v.welcome_key("escape", window, cx);
                        assert!(!intro_showing() && v.welcome_open());
                        assert_eq!(step(), Step::Theme);
                        assert!(v.welcome_view(window, cx).is_some() && !intro_showing());

                        v.finish_welcome(window, cx);
                        v.nav.welcome = true;
                        super::super::settings::set_reduced_motion(true);
                        assert!(v.welcome_view(window, cx).is_some() && !intro_showing());
                        super::super::settings::set_reduced_motion(false);

                        v.finish_welcome(window, cx);
                        v.nav.welcome = true;
                        assert!(v.welcome_view(window, cx).is_some() && intro_showing());
                    })
                    .unwrap();
                let wait = INTRO_TIME + Duration::from_millis(500);
                cx.background_executor().timer(wait).await;
                assert!(!intro_showing());
                ran.set(true);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(done.get());
    }

    #[test]
    fn the_theme_step_shows_five_dark_over_five_light_and_the_current_one() {
        let dark = ["Pr00fview", "Ocean", "Blood", "Ember", "Moss"];
        let light = ["Linen", "Paper", "Dawn", "Sky", "Sage"];
        assert!(theme::set_palettes(crate::built_in_palettes().0).is_empty());
        theme::choose_palette(None);
        assert_eq!(theme_rows(), [dark.to_vec(), light.to_vec()]);
        theme::choose_palette(Some("Sage"));
        assert_eq!(theme_rows(), [dark.to_vec(), light.to_vec()]);
        // A theme kept for Settings is shown while it is the current one.
        theme::choose_palette(Some("Plum"));
        assert_eq!(theme_rows()[0], [&dark[..], &["Plum"]].concat());
        assert_eq!(theme_rows()[1], light);
        theme::choose_palette(None);
        theme::set_palettes(Vec::new());
        assert_eq!(theme_rows(), [vec!["Pr00fview"], Vec::new()]);
    }
}
