//! Settings: the categories in the side bar, with a search, and the page of the chosen one.
use super::ai::{self, For};
use super::slider::Slider;
use gpui::{Context, Div, Focusable, FontWeight, SharedString, Stateful, div, prelude::*, rgb};
use pr00fview_core::domain::agent::AiFeature;

use super::{
    ReviewView,
    navigation::{Field, Panel},
    settings::{self, zpx},
    style::*,
    theme::{self, ink},
    windows::WindowRef,
};
use crate::language::{Language, localize, tr};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Category {
    #[default]
    General,
    Appearance,
    Editor,
    Accessibility,
    Ai,
    Keys,
    Extensions,
}

impl Category {
    const ALL: [Self; 7] = [
        Self::General,
        Self::Appearance,
        Self::Editor,
        Self::Accessibility,
        Self::Ai,
        Self::Keys,
        Self::Extensions,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => tr("General", "General"),
            Self::Appearance => tr("Apariencia", "Appearance"),
            Self::Editor => tr("Editor", "Editor"),
            Self::Accessibility => tr("Accesibilidad", "Accessibility"),
            Self::Ai => tr("IA", "AI"),
            Self::Keys => tr("Atajos", "Keybinds"),
            Self::Extensions => tr("Extensiones", "Extensions"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Settings,
            Self::Appearance => Icon::Split,
            Self::Editor => Icon::File,
            Self::Accessibility => Icon::Search,
            Self::Ai => Icon::Terminal,
            Self::Keys => Icon::Key,
            Self::Extensions => Icon::Extensions,
        }
    }
}

/// One thing that can be set: what the page shows and what the search finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Setting {
    Language,
    SessionsView,
    HiddenFiles,
    CopyOnSelect,
    Fonts,
    Palette,
    Background,
    LongLines,
    Zoom,
    HighContrast,
    ReducedMotion,
    Experience,
    DefaultAgent,
    Autocompact,
    AiSpawn,
    AiClose,
    AiNotify,
    AiInstructions,
    AiOrchestratorInstructions,
    AiCommands,
    Hearing,
    Sounds,
    Keys,
    Extensions,
}

impl Setting {
    const ALL: [Self; 24] = [
        Self::Language,
        Self::SessionsView,
        Self::HiddenFiles,
        Self::CopyOnSelect,
        Self::Fonts,
        Self::Palette,
        Self::Background,
        Self::LongLines,
        Self::Zoom,
        Self::HighContrast,
        Self::ReducedMotion,
        Self::Experience,
        Self::DefaultAgent,
        Self::Autocompact,
        Self::AiCommands,
        Self::AiSpawn,
        Self::AiClose,
        Self::AiInstructions,
        Self::AiOrchestratorInstructions,
        Self::AiNotify,
        Self::Hearing,
        Self::Sounds,
        Self::Keys,
        Self::Extensions,
    ];

    fn category(self) -> Category {
        match self {
            Self::Language | Self::SessionsView | Self::HiddenFiles | Self::CopyOnSelect => {
                Category::General
            }
            Self::Fonts | Self::Palette | Self::Background => Category::Appearance,
            Self::LongLines => Category::Editor,
            Self::Zoom | Self::HighContrast | Self::ReducedMotion => Category::Accessibility,
            Self::Experience
            | Self::DefaultAgent
            | Self::Autocompact
            | Self::AiSpawn
            | Self::AiClose
            | Self::AiNotify
            | Self::AiInstructions
            | Self::AiOrchestratorInstructions
            | Self::AiCommands
            | Self::Hearing
            | Self::Sounds => Category::Ai,
            Self::Keys => Category::Keys,
            Self::Extensions => Category::Extensions,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Language => tr("Idioma", "Language"),
            Self::SessionsView => tr("Sesiones en la barra lateral", "Sessions in the side bar"),
            Self::Experience => tr("Nivel de IA", "AI level"),
            Self::CopyOnSelect => tr("Copiar al seleccionar", "Copy on select"),
            Self::HiddenFiles => tr("Archivos ocultos", "Hidden files"),
            Self::Fonts => tr("Fuentes", "Fonts"),
            Self::Palette => tr("Paleta", "Palette"),
            Self::Background => tr("Fondo", "Background"),
            Self::LongLines => tr("Líneas largas", "Long lines"),
            Self::Zoom => tr("Tamaño de todo (zoom)", "Size of everything (zoom)"),
            Self::HighContrast => tr("Alto contraste", "High contrast"),
            Self::ReducedMotion => tr("Reducir movimiento", "Reduce motion"),
            Self::Autocompact => tr("Compactación automática", "Automatic compaction"),
            Self::DefaultAgent => tr("Agente por defecto", "Default agent"),
            Self::AiSpawn => tr("Abrir subagentes", "Open workers"),
            Self::AiClose => tr("Cerrar subagentes", "Close workers"),
            Self::AiNotify => tr("Avisar los informes", "Tell of reports"),
            Self::AiInstructions => tr("Instrucciones para subagentes", "Instructions for workers"),
            Self::AiOrchestratorInstructions => tr(
                "Instrucciones para orquestadores",
                "Instructions for orchestrators",
            ),
            Self::AiCommands => tr("Permisos de comandos", "Command permissions"),
            Self::Hearing => tr("Cuándo suenan", "When they play"),
            Self::Sounds => tr("Sonidos de los agentes", "Agent sounds"),
            Self::Keys => tr("Atajos de teclado", "Keyboard shortcuts"),
            Self::Extensions => tr("Extensiones", "Extensions"),
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Language => tr(
                "El idioma de los menús y mensajes.",
                "The language of menus and messages.",
            ),
            Self::SessionsView => tr(
                "En su panel, en la lista debajo de los otros paneles, o en ambos.",
                "In their panel, in the list under the other panels, or both.",
            ),
            Self::Experience => tr(
                "Cuánta IA querés alrededor del código. Ningún nivel aprueba comandos solo.",
                "How much AI you want around the code. No level approves commands by itself.",
            ),
            Self::CopyOnSelect => tr(
                "Lo que seleccionás en la terminal se copia al soltar el mouse.",
                "What you select in the terminal is copied when you let go.",
            ),
            Self::HiddenFiles => tr(
                "Muestra en el explorador los archivos ocultos e ignorados.",
                "Show hidden and ignored files in the explorer.",
            ),
            Self::Fonts => tr(
                "La letra y el tamaño del texto y de la terminal.",
                "Typeface and size of the text and the terminal.",
            ),
            Self::Palette => tr(
                "Los colores de toda la ventana. Elegí una o creá la tuya.",
                "The colors of the whole window. Choose one or make your own.",
            ),
            Self::Background => tr(
                "Una imagen detrás del texto o la terminal, y la intensidad del color.",
                "An image behind the text or the terminal, and how strong its color is.",
            ),
            Self::LongLines => tr(
                "Qué pasa con una línea más ancha que la pantalla.",
                "What happens to a line wider than the screen.",
            ),
            Self::Zoom => tr(
                "Agranda o achica texto, botones y paneles.",
                "Make text, buttons and panels larger or smaller.",
            ),
            Self::HighContrast => tr(
                "Texto y bordes más marcados sobre la paleta elegida.",
                "Stronger text and borders on top of the chosen palette.",
            ),
            Self::ReducedMotion => tr(
                "Los paneles aparecen de una, sin deslizarse ni girar.",
                "Panels appear at once, without sliding or spinning.",
            ),
            Self::Autocompact => tr(
                "Compactar al llegar al límite de tokens al final del turno. Max usa toda la ventana. Podés cambiarlo por modelo en Perfiles.",
                "Compact after a turn at this token count. Max uses the full window. Override per model in Profiles.",
            ),
            Self::DefaultAgent => tr(
                "El modo también se aplica a los agentes del botón +. Elegí Solo terminal para iniciar sin agente.",
                "The mode also applies to agents on the + button. Choose Terminal only to start without an agent.",
            ),
            Self::AiSpawn => tr(
                "Un agente puede abrir otros en su propio worktree (--agents spawn).",
                "An agent may open others, each in its own worktree (--agents spawn).",
            ),
            Self::AiClose => tr(
                "Los agentes pueden cerrar sus subagentes y borrar worktrees sin uso (--agents close, worktree remove).",
                "Agents may close their workers and remove unused worktrees (--agents close, worktree remove).",
            ),
            Self::AiCommands => tr(
                "Un agente puede declarar comandos; cada uno corre solo si lo aprobás.",
                "An agent may declare commands; each runs only once you approve it.",
            ),
            Self::AiNotify => tr(
                "Cuando un subagente informa, se envía una línea de aviso al orquestador.",
                "When a worker reports, a line telling so is submitted to the orchestrator.",
            ),
            Self::AiInstructions => tr(
                "Se envían a cada subagente con su tarea. Máximo 16 KiB.",
                "Sent to every worker with its task. At most 16 KiB.",
            ),
            Self::AiOrchestratorInstructions => tr(
                "Se envían al agente que orquesta: con la planificación en paralelo o al abrir subagentes. Máximo 16 KiB.",
                "Sent to the agent that orchestrates: with parallel planning or when it opens workers. At most 16 KiB.",
            ),
            Self::Hearing => tr(
                "Sin foco es toda terminal que no estás mirando, o cualquiera con la ventana atrás.",
                "Unfocused is any terminal you are not looking at, or all with the window behind.",
            ),
            Self::Keys => tr(
                "Las teclas de cada comando. Los clics con Ctrl, Alt o Shift no cambian.",
                "The keys of each command. Clicks with Ctrl, Alt or Shift do not change.",
            ),
            Self::Sounds => tr(
                "Qué suena cuando un agente termina o te pregunta algo. Los subagentes tienen los suyos.",
                "What plays when an agent finishes or asks you something. Workers have their own.",
            ),
            Self::Extensions => tr(
                "Soporte para lenguajes, tests y herramientas.",
                "Support for languages, tests and tools.",
            ),
        }
    }

    /// Other words someone may look for it by, in both languages.
    fn keywords(self) -> &'static str {
        match self {
            Self::Language => "idioma language español english",
            Self::SessionsView => {
                "sesiones sessions terminal terminales panel lista list barra side bar"
            }
            Self::Experience => "ia ai nivel level sin no only solo agentes agents",
            Self::CopyOnSelect => "terminal copiar copy portapapeles clipboard seleccion selección",
            Self::HiddenFiles => "gitignore dotfiles explorador explorer",
            Self::Fonts => "letra tipografia tipografía font typeface size tamaño terminal",
            Self::Palette => {
                "theme tema oscuro dark palette paleta color sintaxis syntax custom crear"
            }
            Self::Background => "fondo background imagen image opacidad opacity brillo brightness",
            Self::LongLines => "wrap ajustar scroll desplazar ancho width",
            Self::Zoom => "zoom escala scale grande big letra vista",
            Self::HighContrast => "contraste contrast vision visión leer",
            Self::ReducedMotion => "movimiento motion animacion animación animation mareo",
            Self::Autocompact => "autocompact compactar contexto context tokens max",
            Self::DefaultAgent => {
                "ia ai agente agent sesion sesión session default terminal menú menu plus integrado integrated acp codex claude opencode antigravity pi"
            }
            Self::AiSpawn => "ia ai agente agent worker subagente orquestador spawn",
            Self::AiClose => {
                "ia ai agente agent worker subagente orquestador close worktree remove borrar"
            }
            Self::AiNotify => "ia ai agente agent informe report aviso notify orquestador",
            Self::AiInstructions => "ia ai agente agent worker subagente prompt instructions",
            Self::AiOrchestratorInstructions => {
                "ia ai agente agent orchestrator orquestador prompt instructions"
            }
            Self::AiCommands => {
                "ia ai agente agent permisos de comandos command permissions cola queue build test permisos permissions"
            }
            Self::Hearing => "sonido sound silencio mute agente agent foco focus desactivar",
            Self::Keys => "atajo teclado tecla keybind keybinding shortcut hotkey keyboard",
            Self::Sounds => "sonido sound audio alerta notification subagente orquestador",
            Self::Extensions => "plugin lenguaje language lint lsp test",
        }
    }

    fn matches(self, query: &str) -> bool {
        let text = [
            self.title(),
            self.hint(),
            self.keywords(),
            self.category().label(),
        ]
        .join(" ")
        .to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| text.contains(word))
    }
}

/// The settings `query` finds, in the order of their pages.
pub(super) fn found_settings(query: &str) -> Vec<Setting> {
    Setting::ALL
        .into_iter()
        .filter(|setting| setting.matches(query))
        .collect()
}

pub(super) struct Preferences {
    tracks: std::cell::RefCell<std::collections::HashMap<Slider, gpui::FocusHandle>>,
    visible_tracks: std::cell::RefCell<Vec<Slider>>,
    focus: [gpui::FocusHandle; Setting::ALL.len()],
    pages: [gpui::ScrollHandle; Category::ALL.len()],
    results: gpui::ScrollHandle,
    cursor: usize,
    requested: Option<Setting>,
    errors: Vec<(Option<&'static str>, Setting, String)>,
    pub(super) appearance: Setting,
}

impl Preferences {
    pub(super) fn new(cx: &mut Context<ReviewView>) -> Self {
        Self {
            tracks: Default::default(),
            visible_tracks: Default::default(),
            focus: std::array::from_fn(|_| cx.focus_handle()),
            pages: Default::default(),
            results: Default::default(),
            cursor: 0,
            requested: None,
            errors: Default::default(),
            appearance: Setting::Fonts,
        }
    }

    pub(super) fn track(&self, slider: Slider, cx: &mut Context<ReviewView>) -> gpui::FocusHandle {
        if slider == Slider::Zoom {
            return self.focus[Setting::Zoom as usize].clone();
        }
        let mut visible = self.visible_tracks.borrow_mut();
        if !visible.contains(&slider) {
            visible.push(slider);
        }
        self.tracks
            .borrow_mut()
            .entry(slider)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    // Insert the actual tracks after their section, in the order they were drawn.
    fn stops(&self, page: &[Setting]) -> Vec<(Setting, gpui::FocusHandle)> {
        let mut stops = Vec::new();
        let tracks = self.tracks.borrow();
        for &setting in page {
            stops.push((setting, self.focus[setting as usize].clone()));
            if matches!(setting, Setting::Fonts | Setting::Background) {
                for slider in self.visible_tracks.borrow().iter() {
                    let font = matches!(slider, Slider::Size(_) | Slider::Leading(_));
                    if font == (setting == Setting::Fonts) {
                        stops.push((setting, tracks[slider].clone()));
                    }
                }
            }
        }
        stops
    }

    pub(super) fn control(&self, name: &str) -> Option<Setting> {
        Some(match name {
            theme::APPEARANCE => self.appearance,
            theme::PALETTE | theme::CUSTOM_PALETTES => Setting::Palette,
            super::appearance::IMAGES => Setting::Background,
            theme::HIGH_CONTRAST => Setting::HighContrast,
            settings::SESSIONS_VIEW => Setting::SessionsView,
            settings::HIDDEN_FILES => Setting::HiddenFiles,
            settings::COPY_ON_SELECT_NAME => Setting::CopyOnSelect,
            settings::WRAP => Setting::LongLines,
            settings::ZOOM => Setting::Zoom,
            settings::REDUCED_MOTION => Setting::ReducedMotion,
            ai::INSTRUCTIONS_FILE => Setting::AiInstructions,
            ai::ORCHESTRATOR_FILE => Setting::AiOrchestratorInstructions,
            ai::DEFAULT_AGENT => Setting::DefaultAgent,
            ai::AUTOCOMPACT => Setting::Autocompact,
            super::welcome::FRONT => Setting::Experience,
            super::sounds::SOUNDS => Setting::Sounds,
            super::keys::KEYS => Setting::Keys,
            _ => return None,
        })
    }

    pub(super) fn saved(&mut self, name: &'static str, control: Setting, error: Option<String>) {
        self.errors.retain(|(key, _, _)| *key != Some(name));
        if let Some(error) = error {
            self.errors.push((Some(name), control, error));
        }
    }

    pub(super) fn record(&mut self, control: Setting, error: Option<String>) {
        self.errors
            .retain(|(key, setting, _)| key.is_some() || *setting != control);
        if let Some(error) = error {
            self.errors.push((None, control, error));
        }
    }

    pub(super) fn reset_search(&mut self) {
        self.cursor = 0;
        self.results.scroll_to_top_of_item(0);
        self.requested = None;
    }
}

impl Setting {
    pub(super) fn for_feature(feature: AiFeature) -> Self {
        match feature {
            AiFeature::Agents => Self::Experience,
            AiFeature::Spawn => Self::AiSpawn,
            AiFeature::Close => Self::AiClose,
            AiFeature::Notify => Self::AiNotify,
            AiFeature::Commands => Self::AiCommands,
            AiFeature::Instructions => Self::AiInstructions,
            AiFeature::OrchestratorInstructions => Self::AiOrchestratorInstructions,
        }
    }

    fn available(self, agents: bool) -> bool {
        agents || self.category() != Category::Ai || self == Self::Experience
    }

    fn page(category: Category, agents: bool) -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(move |s| s.category() == category && s.available(agents))
    }

    fn section(self) -> Option<&'static str> {
        match self {
            Self::Experience => Some(tr("Agente y modo", "Agent and mode")),
            Self::AiCommands => Some(tr("Permisos", "Permissions")),
            Self::AiInstructions => Some(tr("Instrucciones", "Instructions")),
            Self::AiNotify => Some(tr("Avisos", "Notifications")),
            _ => None,
        }
    }
}

impl ReviewView {
    fn focus_setting(&self, setting: Setting, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let category = setting.category();
        let agents = ai::enabled(AiFeature::Agents);
        let target = if setting.available(agents) {
            setting
        } else {
            Setting::Experience
        };
        let prefs = &self.nav.preferences;
        if let Some(index) = Setting::page(category, agents).position(|s| s == target) {
            // The fixed-width column scrolls its direct children, starting with the header.
            prefs.pages[category as usize].scroll_to_top_of_item(index + 1);
        }
        window.focus(&prefs.focus[target as usize], cx);
        cx.notify();
    }

    fn open_setting(
        &mut self,
        setting: Setting,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.choose_category(setting.category(), cx);
        // Leaving a terminal normally restores editor focus on the next frame.
        self.refocus = false;
        self.nav.preferences.requested = Some(setting);
        if window.viewport_size().width < zpx(620.) {
            self.nav.panel = None;
        }
        self.focus_setting(setting, window, cx);
    }

    pub(super) fn settings_key(
        &mut self,
        typed: &gpui::Keystroke,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.nav.shows(Panel::Settings) && !self.settings_shown() {
            return false;
        }
        let mods = typed.modifiers;
        let key = typed.key.as_str();
        if mods.control
            || mods.alt
            || mods.platform
            || mods.function
            || (mods.shift && key != "tab")
        {
            return false;
        }
        let search = self.nav.field(Field::Settings).focus_handle(cx);
        if search.is_focused(window) && self.nav.shows(Panel::Settings) {
            let query = self.nav.field(Field::Settings).read(cx).text();
            if !query.trim().is_empty() && matches!(key, "up" | "down" | "enter" | "home" | "end") {
                let hits = found_settings(query);
                let prefs = &mut self.nav.preferences;
                let last = hits.len().saturating_sub(1);
                match key {
                    "enter" => {
                        if let Some(&hit) = hits.get(prefs.cursor) {
                            self.open_setting(hit, window, cx);
                        }
                        return true;
                    }
                    "home" => prefs.cursor = 0,
                    "end" => prefs.cursor = last,
                    "up" => prefs.cursor = prefs.cursor.saturating_sub(1),
                    _ => prefs.cursor = (prefs.cursor + 1).min(last),
                }
                prefs.results.scroll_to_item(prefs.cursor);
                cx.notify();
                return true;
            }
        }
        if !self.settings_shown() || self.terminals.shown {
            return false;
        }
        let page: Vec<_> =
            Setting::page(self.nav.category, ai::enabled(AiFeature::Agents)).collect();
        let active = page
            .iter()
            .position(|s| self.nav.preferences.focus[*s as usize].is_focused(window));
        if key == "tab" {
            if self.nav.look.typing.is_some()
                && self
                    .nav
                    .field(Field::SliderValue)
                    .focus_handle(cx)
                    .is_focused(window)
            {
                self.finish_slider_key(true, window, cx);
            }
            let stops = self.nav.preferences.stops(&page);
            let current = stops.iter().position(|(_, focus)| focus.is_focused(window));
            if current.is_none() && !self.focus.is_focused(window) && !search.is_focused(window) {
                return false;
            }
            let next = match (current, mods.shift) {
                (Some(i), true) => i.checked_sub(1),
                (Some(i), false) => Some(i + 1),
                (None, true) => stops.len().checked_sub(1),
                (None, false) => Some(0),
            };
            if let Some((setting, focus)) = next.and_then(|i| stops.get(i)) {
                if *focus == self.nav.preferences.focus[*setting as usize] {
                    self.focus_setting(*setting, window, cx);
                } else {
                    window.focus(focus, cx);
                }
            } else if self.nav.shows(Panel::Settings) && !self.only_ai() {
                window.focus(&search, cx);
            } else {
                window.focus(&self.focus, cx);
            }
            return true;
        }
        let Some(index) = active else { return false };
        if key == "escape" && self.nav.preferences.requested.is_some() && !self.only_ai() {
            self.show_settings_bar(cx);
            window.focus(&search, cx);
            return true;
        }
        let right = matches!(key, "right" | "down");
        let arrow = right || matches!(key, "left" | "up");
        match page[index] {
            Setting::Language if arrow => {
                let lang = if right {
                    Language::English
                } else {
                    Language::Spanish
                };
                if !self.saving_language && lang != Language::current() {
                    self.choose_language(lang, cx);
                }
            }
            Setting::SessionsView if arrow => {
                let options = settings::SessionsView::ALL;
                let i = options
                    .iter()
                    .position(|&v| v == settings::sessions_view())
                    .unwrap();
                self.choose_sessions_view(
                    options[if right {
                        (i + 1).min(options.len() - 1)
                    } else {
                        i.saturating_sub(1)
                    }],
                    cx,
                );
            }
            Setting::HiddenFiles if arrow => self.choose_hidden_files(right, cx),
            Setting::LongLines if arrow => self.choose_wrap(right, cx),
            Setting::HighContrast if key == "space" => {
                self.choose_contrast(!theme::high_contrast(), cx)
            }
            Setting::AiInstructions if key == "space" => {
                self.toggle_feature(AiFeature::Instructions, cx)
            }
            Setting::AiOrchestratorInstructions if key == "space" => {
                self.toggle_feature(AiFeature::OrchestratorInstructions, cx)
            }
            Setting::DefaultAgent if arrow => self.step_agent(right, cx),
            Setting::DefaultAgent if key == "space" => self.toggle_agent_mode(cx),
            Setting::AiSpawn if key == "space" => self.toggle_feature(AiFeature::Spawn, cx),
            Setting::AiClose if key == "space" => self.toggle_feature(AiFeature::Close, cx),
            Setting::AiNotify if key == "space" => self.toggle_feature(AiFeature::Notify, cx),
            Setting::CopyOnSelect if key == "space" => self.toggle_copy(cx),
            Setting::ReducedMotion if key == "space" => self.toggle_motion(cx),
            _ => return false,
        }
        true
    }
}

/// Buttons of which one is the current choice.
pub(super) fn segments(children: Vec<Stateful<Div>>) -> Div {
    row()
        .flex_none()
        .p(zpx(3.))
        .bg(rgb(ink::page()))
        .rounded(zpx(5.))
        .children(children)
}

pub(super) fn segment(
    id: impl Into<gpui::ElementId>,
    name: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(zpx(12.))
        .line_height(zpx(28.))
        .rounded(zpx(4.))
        .when(selected, |el| {
            el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
        })
        .when(!selected, |el| {
            el.cursor_pointer().hover(|s| s.bg(rgb(ink::selected())))
        })
        .child(name.into())
}

impl ReviewView {
    /// Shows the categories in the side bar; no page opens until one is chosen.
    pub(super) fn show_settings_bar(&mut self, cx: &mut Context<Self>) {
        if !self.nav.shows(Panel::Settings) {
            // A hidden bar leaves what was remembered before it.
            self.nav.before_settings = self.nav.open_panel().or(self.nav.before_settings);
            self.nav.panel = Some(Panel::Settings);
        }
        cx.notify();
    }

    /// Opens the settings window with its categories beside it.
    pub(super) fn show_settings(&mut self, cx: &mut Context<Self>) {
        self.show_settings_bar(cx);
        self.show_settings_window(cx);
        self.nav.font_list = None;
        self.nav.look.close();
        self.nav.keys.close();
        self.confirm_clear = false;
        self.load_sounds(cx);
        self.load_instructions(cx);
    }

    /// The settings button and the arrow of the bar: shows or hides the categories.
    pub(super) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        if self.nav.shows(Panel::Settings) {
            self.nav.panel = None;
            cx.notify();
        } else {
            self.show_settings_bar(cx);
        }
    }

    pub(super) fn choose_category(&mut self, category: Category, cx: &mut Context<Self>) {
        self.nav.preferences.requested = None;
        self.nav.category = category;
        self.ext.marked = None;
        if category == Category::Extensions {
            self.check_tools(cx);
        }
        if category == Category::Ai {
            self.load_ai_choices();
            self.load_instructions(cx);
        }
        self.show_settings(cx);
    }

    /// The side bar: the categories, or what the search finds.
    pub(super) fn settings_categories(&self, cx: &mut Context<Self>) -> Div {
        let query = self.nav.field(Field::Settings).read(cx).text().to_owned();
        let entries: Vec<Stateful<Div>> = if query.trim().is_empty() {
            Category::ALL
                .into_iter()
                .map(|category| {
                    let active = self.settings_shown() && self.nav.category == category;
                    let glyph = if active { ink::white() } else { ink::muted() };
                    self.category_entry(("settings-category", category as usize), category, cx)
                        .h(zpx(32.))
                        .gap(zpx(8.))
                        .when(active, |el| {
                            el.bg(rgb(ink::selected())).text_color(rgb(ink::white()))
                        })
                        .child(icon(category.icon(), glyph))
                        .child(category.label())
                })
                .collect()
        } else {
            found_settings(&query)
                .into_iter()
                .enumerate()
                .map(|(index, setting)| {
                    let category = setting.category();
                    let active = index == self.nav.preferences.cursor;
                    let secondary = if active { ink::white() } else { ink::muted() };
                    let label = if setting.available(ai::enabled(AiFeature::Agents)) {
                        category.label()
                    } else {
                        tr("IA · Requiere agentes", "AI · Requires agents")
                    };
                    row()
                        .id(("settings-found", setting as usize))
                        .flex_none()
                        .px(zpx(12.))
                        .cursor_pointer()
                        .when(active, |el| {
                            el.bg(rgb(ink::selected())).text_color(rgb(ink::white()))
                        })
                        .when(!active, |el| el.hover(|s| s.bg(rgb(ink::hover()))))
                        .on_click(cx.listener(move |v, _, window, cx| {
                            v.nav.preferences.cursor = index;
                            v.open_setting(setting, window, cx);
                        }))
                        .py(zpx(5.))
                        .gap(zpx(8.))
                        .child(icon(category.icon(), secondary))
                        .child(
                            div()
                                .min_w_0()
                                .child(div().truncate().child(setting.title()))
                                .child(
                                    div()
                                        .text_size(zpx(11.))
                                        .text_color(rgb(secondary))
                                        .child(label),
                                ),
                        )
                })
                .collect()
        };
        let nothing = entries.is_empty();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(!nothing, |el| {
                el.child(
                    div()
                        .id("settings-results")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.nav.preferences.results)
                        .children(entries),
                )
            })
            .when(nothing, |el| {
                el.child(
                    div()
                        .px(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(tr("Sin resultados.", "No results.")),
                )
            })
    }

    fn category_entry(
        &self,
        id: (&'static str, usize),
        category: Category,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        row()
            .id(id)
            .flex_none()
            .px(zpx(12.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::hover())))
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus, cx);
                v.choose_category(category, cx);
                // A narrow window has the bar over the page: it makes way.
                if window.viewport_size().width < zpx(620.) {
                    v.nav.panel = None;
                }
            }))
    }

    /// The category of settings on screen, where a file would be.
    pub(super) fn settings_view(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.nav.preferences.visible_tracks.borrow_mut().clear();
        let category = self.nav.category;
        // Extensions have their own scrolling list.
        if category == Category::Extensions {
            return div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(zpx(720.))
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .p(zpx(18.))
                        .gap(zpx(14.))
                        .child(self.settings_header(cx))
                        .track_focus(&self.nav.preferences.focus[Setting::Extensions as usize])
                        .focus(|s| s.border_2().border_color(rgb(ink::blue())))
                        .child(self.extension_cards(cx)),
                )
                .into_any_element();
        }
        let agents = ai::enabled(AiFeature::Agents);
        let cards = Setting::page(category, agents)
            .map(|setting| {
                div()
                    .flex_none()
                    .when_some(setting.section(), |el, section| {
                        el.child(
                            div()
                                .mt(zpx(8.))
                                .mb(zpx(6.))
                                .text_size(zpx(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(section),
                        )
                    })
                    .child(self.setting_card(setting, cx))
            })
            .collect::<Vec<_>>();
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id(("settings-scroll", category as usize))
                    .w_full()
                    .max_w(zpx(720.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.nav.preferences.pages[category as usize])
                    .p(zpx(18.))
                    .child(self.settings_header(cx).flex_none())
                    .children(cards),
            )
            .into_any_element()
    }

    fn settings_header(&self, cx: &mut Context<Self>) -> Div {
        row()
            .gap(zpx(10.))
            .child(icon(self.nav.category.icon(), ink::text()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(self.nav.category.label())),
                    )
                    .child(
                        div()
                            .text_size(zpx(12.))
                            .text_color(rgb(ink::muted()))
                            .child(tr(
                                "Los cambios se guardan automáticamente. Para crear una paleta o un fondo, elegí Guardar.",
                                "Changes save automatically. To create a palette or background, choose Save.",
                            )),
                    ),
            )
            .child(
                row()
                    .id("close-settings")
                    .size(zpx(24.))
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .on_click(cx.listener(|v, _, w, cx| {
                        v.close_file(WindowRef::Settings, cx);
                        v.close_color_input(w, cx);
                    }))
                    .child(icon(Icon::Close, ink::muted())),
            )
    }

    /// Name and explanation, with a short control beside them or a long one below.
    fn setting_card(&self, setting: Setting, cx: &mut Context<Self>) -> Div {
        let about = div()
            .flex_1()
            .min_w(zpx(200.))
            .max_w_full()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(setting.title()),
            )
            .child(
                div()
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(setting.hint()),
            );
        let short = match setting {
            Setting::Language => Some(self.language_choice(cx)),
            Setting::HiddenFiles => Some(self.hidden_choice(cx)),
            Setting::SessionsView => Some(self.sessions_view_choice(cx)),
            Setting::LongLines => Some(self.wrap_choice(cx)),
            Setting::CopyOnSelect => Some(self.copy_switch(cx)),
            Setting::Zoom => Some(self.zoom_choice(cx)),
            Setting::HighContrast => Some(self.contrast_switch(cx)),
            Setting::ReducedMotion => Some(self.motion_switch(cx)),
            Setting::AiSpawn => Some(self.feature_switch(AiFeature::Spawn, cx)),
            Setting::AiClose => Some(self.feature_switch(AiFeature::Close, cx)),
            Setting::AiNotify => Some(self.feature_switch(AiFeature::Notify, cx)),
            Setting::Autocompact => Some(self.autocompact_choice(cx)),
            Setting::Hearing => Some(self.hearing_choice(cx)),
            _ => None,
        };
        let complex = setting.category() != Category::Ai
            || matches!(
                setting,
                Setting::AiInstructions
                    | Setting::AiOrchestratorInstructions
                    | Setting::Sounds
                    | Setting::AiCommands
            );
        let focus = &self.nav.preferences.focus[setting as usize];
        let blocked = self.nav.preferences.requested.filter(|target| {
            setting == Setting::Experience && !target.available(ai::enabled(AiFeature::Agents))
        });
        let card = div()
            .mt(zpx(8.))
            .flex()
            .flex_col()
            .gap(zpx(12.))
            .when(complex, |el| {
                el.p(zpx(14.))
                    .border_1()
                    .border_color(rgb(ink::border()))
                    .rounded(zpx(6.))
            })
            .when(!complex, |el| el.py(zpx(6.)))
            .when_some(blocked, |el, target| {
                let name = target.title();
                el.child(div().text_color(rgb(ink::amber())).child(localize!(
                    "Para acceder a «{name}», elegí un nivel de IA con agentes.",
                    "To access “{name}”, choose an AI level with agents."
                )))
            })
            .children(
                self.nav
                    .preferences
                    .errors
                    .iter()
                    .filter(|(_, control, _)| *control == setting)
                    .map(|(_, _, error)| {
                        div().text_color(rgb(ink::amber())).child(localize!(
                            "No se pudo guardar: {error}",
                            "Could not save: {error}"
                        ))
                    }),
            );
        let ring = div()
            .track_focus(focus)
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(zpx(6.))
            .p(zpx(2.))
            .focus(|s| s.border_color(rgb(ink::blue())));
        if let Some(control) = short {
            // Zoom already draws its own focus ring on the track.
            let control = if setting == Setting::Zoom {
                control
            } else {
                ring.max_w_full().child(control)
            };
            return card.child(row().flex_wrap().gap(zpx(12.)).child(about).child(control));
        }
        let card = card.child(about);
        ring.child(match setting {
            Setting::Fonts => card.child(self.font_settings(cx)),
            Setting::DefaultAgent => card.child(self.default_agent_choice(cx)),
            Setting::Experience => card.child(self.experience_choice(cx)),
            Setting::AiCommands => card.child(self.level_choice(cx)),
            Setting::Palette => card.child(self.palette_settings(cx)),
            Setting::Background => card.child(self.background_settings(cx)),
            Setting::AiInstructions => card.child(self.instructions_settings(For::Workers, cx)),
            Setting::AiOrchestratorInstructions => {
                card.child(self.instructions_settings(For::Orchestrators, cx))
            }
            Setting::Sounds => card.child(self.sound_settings(cx)),
            Setting::Keys => card.child(self.key_settings(cx)),
            _ => card,
        })
    }

    fn autocompact_choice(&self, cx: &mut Context<Self>) -> Div {
        use pr00fview_core::domain::profile::Autocompact;
        let current = ai::autocompact();
        let mut choices = vec![(Autocompact::Native, "0".to_owned())];
        choices.extend(ai::TOKEN_PRESETS.map(|n| {
            (
                Autocompact::Tokens(n.try_into().unwrap()),
                format!("tokens:{n}"),
            )
        }));
        if !choices.iter().any(|(v, _)| *v == current) && current != Autocompact::Max {
            choices.push((current, String::new()));
        }
        choices.push((Autocompact::Max, "max".to_owned()));
        segments(
            choices
                .into_iter()
                .enumerate()
                .map(|(i, (value, stored))| {
                    let label = match value {
                        Autocompact::Tokens(n) => ai::token_count(n.get()),
                        _ => ai::limit_label(value, self.compact_window(None)),
                    };
                    let selected = current == value;
                    segment(("autocompact", i), label, selected).when(!selected, |el| {
                        el.on_click(cx.listener(move |v, _, _, cx| {
                            ai::set_autocompact(&stored);
                            v.persist(ai::AUTOCOMPACT, stored.clone(), cx);
                            cx.notify();
                        }))
                    })
                })
                .collect(),
        )
        .max_w_full()
        .flex_wrap()
    }

    fn language_choice(&self, cx: &mut Context<Self>) -> Div {
        segments(
            [
                (Language::Spanish, "Español"),
                (Language::English, "English"),
            ]
            .map(|(lang, name)| {
                let selected = Language::current() == lang;
                segment(lang.code(), name, selected)
                    .when(!selected && !self.saving_language, |el| {
                        el.on_click(cx.listener(move |v, _, _, cx| v.choose_language(lang, cx)))
                    })
            })
            .into(),
        )
    }

    fn sessions_view_choice(&self, cx: &mut Context<Self>) -> Div {
        use settings::SessionsView as At;
        segments(
            At::ALL
                .map(|at| {
                    let (id, name) = match at {
                        At::Panel => ("sessions-panel", tr("Panel", "Panel")),
                        At::List => ("sessions-list", tr("Lista", "List")),
                        At::Both => ("sessions-both", tr("Ambos", "Both")),
                    };
                    segment(id, name, settings::sessions_view() == at)
                        .on_click(cx.listener(move |v, _, _, cx| v.choose_sessions_view(at, cx)))
                })
                .into(),
        )
    }

    fn hidden_choice(&self, cx: &mut Context<Self>) -> Div {
        segments(
            [
                (false, "hidden-hide", tr("Ocultar", "Hide")),
                (true, "hidden-show", tr("Mostrar", "Show")),
            ]
            .map(|(show, id, name)| {
                segment(id, name, settings::hidden_files() == show)
                    .on_click(cx.listener(move |v, _, _, cx| v.choose_hidden_files(show, cx)))
            })
            .into(),
        )
    }

    fn wrap_choice(&self, cx: &mut Context<Self>) -> Div {
        segments(
            [
                (false, "lines-scroll", tr("Desplazar", "Scroll")),
                (true, "lines-wrap", tr("Ajustar", "Wrap")),
            ]
            .map(|(wrap, id, name)| {
                segment(id, name, settings::wrapped() == wrap)
                    .on_click(cx.listener(move |v, _, _, cx| v.choose_wrap(wrap, cx)))
            })
            .into(),
        )
    }

    fn contrast_switch(&self, cx: &mut Context<Self>) -> Div {
        let on = theme::high_contrast();
        row().flex_none().child(
            switch("high-contrast".into(), on)
                .on_click(cx.listener(move |v, _, _, cx| v.choose_contrast(!on, cx))),
        )
    }

    pub(super) fn choose_contrast(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == theme::high_contrast() {
            return;
        }
        theme::set_high_contrast(on);
        self.persist(theme::HIGH_CONTRAST, settings::wrap_code(on).into(), cx);
        // The colors are worked out again from the chosen palette.
        self.choose_palette(theme::palettes().1, cx);
    }

    fn toggle_copy(&mut self, cx: &mut Context<Self>) {
        let on = settings::copy_on_select();
        settings::set_copy_on_select(!on);
        self.persist(
            settings::COPY_ON_SELECT_NAME,
            settings::wrap_code(!on).into(),
            cx,
        );
        cx.notify();
    }

    fn copy_switch(&self, cx: &mut Context<Self>) -> Div {
        let on = settings::copy_on_select();
        row()
            .flex_none()
            .child(
                switch("copy-on-select".into(), on).on_click(cx.listener(move |v, _, _, cx| {
                    v.toggle_copy(cx);
                })),
            )
    }

    fn toggle_motion(&mut self, cx: &mut Context<Self>) {
        let on = settings::reduced_motion();
        settings::set_reduced_motion(!on);
        self.persist(
            settings::REDUCED_MOTION,
            settings::wrap_code(!on).into(),
            cx,
        );
        cx.notify();
    }

    fn motion_switch(&self, cx: &mut Context<Self>) -> Div {
        let on = settings::reduced_motion();
        row()
            .flex_none()
            .child(
                switch("reduced-motion".into(), on).on_click(cx.listener(move |v, _, _, cx| {
                    v.toggle_motion(cx);
                })),
            )
    }

    fn zoom_choice(&self, cx: &mut Context<Self>) -> Div {
        row().flex_none().child(self.slider(Slider::Zoom, cx))
    }

    fn choose_language(&mut self, lang: Language, cx: &mut Context<Self>) {
        lang.select();
        self.remeasure_theorems();
        self.saving_language = true;
        let save = self.services.save_language;
        let job = cx
            .background_executor()
            .spawn(async move { save(lang.code()) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |v, cx| {
                v.saving_language = false;
                v.nav.preferences.record(
                    Setting::Language,
                    result.as_ref().err().map(ToString::to_string),
                );
                if let Err(e) = result {
                    v.notice = Some(localize!(
                        "No se pudo guardar el idioma: {e}",
                        "Could not save language: {e}"
                    ));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_permissions_are_searchable_in_both_languages() {
        for query in ["Permisos de comandos", "Command permissions"] {
            assert_eq!(found_settings(query), [Setting::AiCommands]);
        }
    }

    #[test]
    fn the_search_finds_a_setting_by_name_or_by_another_word_for_it() {
        assert_eq!(found_settings("zoom"), [Setting::Zoom]);
        assert_eq!(found_settings("plus"), [Setting::DefaultAgent]);
        assert_eq!(found_settings("FONT"), [Setting::Fonts]);
        assert!(found_settings("dark").contains(&Setting::Palette));
        assert!(found_settings("qwerty").is_empty());
        assert!(found_settings("subagent").contains(&Setting::AiSpawn));
        assert!(found_settings("sound").contains(&Setting::Sounds));
    }

    #[test]
    fn ai_sections_cover_the_visible_controls_in_order() {
        assert_eq!(
            Setting::page(Category::Ai, false).collect::<Vec<_>>(),
            [Setting::Experience]
        );
        let sections: Vec<_> = Setting::page(Category::Ai, true)
            .filter(|s| s.section().is_some())
            .collect();
        assert_eq!(
            sections,
            [
                Setting::Experience,
                Setting::AiCommands,
                Setting::AiInstructions,
                Setting::AiNotify
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn search_returns_to_the_same_result_and_focus_obeys_agent_availability() {
        use crate::ui::editor_regressions::plain_view;
        use gpui::AppContext;
        use std::path::Path;
        gpui_platform::headless().run(|cx| {
            let open = cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| plain_view(Path::new("settings"), "", cx))
            });
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                window
                    .update(cx, |v, window, cx| {
                        let press = |v: &mut ReviewView,
                                     key: &'static str,
                                     window: &mut gpui::Window,
                                     cx: &mut Context<_>| {
                            v.intercept(
                                &gpui::KeystrokeEvent {
                                    keystroke: gpui::Keystroke::parse(key).unwrap(),
                                    input_preference: gpui::InputPreference::KeyBindings,
                                    action: None,
                                    context_stack: Vec::new(),
                                },
                                window,
                                cx,
                            );
                        };
                        settings::set_zoom(150);
                        settings::set_reduced_motion(true);
                        v.show_settings_bar(cx);
                        let input = v.nav.field(Field::Settings).clone();
                        window.focus(&input.focus_handle(cx), cx);
                        input.update(cx, |e, cx| e.type_text("IA", cx));
                        press(v, "end", window, cx);
                        let last = found_settings("IA").len() - 1;
                        assert_eq!(v.nav.preferences.cursor, last);
                        press(v, "enter", window, cx);
                        press(v, "escape", window, cx);
                        assert_eq!(v.nav.preferences.cursor, last);
                        assert!(input.focus_handle(cx).is_focused(window));
                        assert_eq!(input.read(cx).text(), "IA");
                        for (lang, query, agents, target) in [
                            (
                                Language::Spanish,
                                "Permisos de comandos",
                                true,
                                Setting::AiCommands,
                            ),
                            (
                                Language::English,
                                "Command permissions",
                                false,
                                Setting::Experience,
                            ),
                        ] {
                            lang.select();
                            std::sync::Arc::make_mut(&mut v.services).ai_choices = if agents {
                                |_| Ok(String::new())
                            } else {
                                |_| Ok("agents=off".into())
                            };
                            input.update(cx, |e, cx| {
                                e.clear_query(cx);
                                e.type_text(query, cx);
                            });
                            v.nav.preferences.reset_search();
                            press(v, "enter", window, cx);
                            assert_eq!(v.nav.preferences.requested, Some(Setting::AiCommands));
                            assert!(v.nav.preferences.focus[target as usize].is_focused(window));
                            press(v, "escape", window, cx);
                        }
                        v.choose_category(Category::General, cx);
                        press(v, "tab", window, cx);
                        press(v, "left", window, cx);
                        assert_eq!(Language::current(), Language::Spanish);
                        v.choose_category(Category::Accessibility, cx);
                        window.focus(&v.focus, cx);
                        press(v, "tab", window, cx);
                        press(v, "tab", window, cx);
                        let before = theme::high_contrast();
                        press(v, "space", window, cx);
                        assert_ne!(theme::high_contrast(), before);
                        let prefs = &mut v.nav.preferences;
                        prefs.saved(
                            theme::CUSTOM_PALETTES,
                            Setting::Palette,
                            Some("disk full".into()),
                        );
                        prefs.saved(theme::PALETTE, Setting::Palette, None);
                        assert_eq!(prefs.errors.len(), 1);
                        prefs.saved(theme::CUSTOM_PALETTES, Setting::Palette, None);
                        assert!(prefs.errors.is_empty());
                    })
                    .expect("view");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn zoomed_results_and_permissions_scroll_independently() {
        use crate::ui::editor_regressions::plain_view;
        use gpui::{AppContext, Entity, Render, Window, px};
        use std::path::Path;

        struct Preview(Entity<ReviewView>);
        impl Render for Preview {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |v, cx| {
                    div()
                        .flex()
                        .w(px(640.))
                        .h(px(240.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .w(px(210.))
                                .child(v.settings_categories(cx)),
                        )
                        .child(v.settings_view(cx))
                })
            }
        }
        gpui_platform::headless().run(|cx| {
            settings::set_zoom(150);
            settings::set_reduced_motion(true);
            theme::set_high_contrast(true);
            ai::set_stored("");
            let view = cx.new(|cx| plain_view(Path::new("settings"), "", cx));
            view.update(cx, |v, cx| {
                v.nav.category = Category::Ai;
                v.nav
                    .field(Field::Settings)
                    .update(cx, |e, cx| e.type_text("IA", cx));
            });
            let shown = view.clone();
            let open = cx.open_window(Default::default(), move |window, cx| {
                shown.update(cx, |v, cx| {
                    let last = found_settings("IA").len() - 1;
                    v.nav.preferences.results.scroll_to_item(last);
                    v.focus_setting(Setting::AiCommands, window, cx);
                });
                cx.new(|_| Preview(shown))
            });
            cx.spawn(async move |cx| {
                let _window = open.await.expect("window");
                cx.update(|cx| {
                    let prefs = &view.read(cx).nav.preferences;
                    assert!(prefs.results.offset().y < px(0.));
                    assert_eq!(prefs.results.bottom_item(), found_settings("IA").len() - 1);
                    let page = &prefs.pages[Category::Ai as usize];
                    assert!(page.offset().y < px(0.));
                    let index = Setting::page(Category::Ai, true)
                        .position(|s| s == Setting::AiCommands)
                        .unwrap()
                        + 1;
                    let y = page.bounds_for_item(index).unwrap().top() + page.offset().y;
                    assert!(y >= page.bounds().top() && y < page.bounds().bottom());
                    cx.quit();
                });
            })
            .detach();
        });
    }
}
