//! Settings: the categories in the side bar, with a search, and the page of the chosen one.
use super::ai::{self, For};
use super::slider::Slider;
use gpui::{Context, Div, FontWeight, SharedString, Stateful, div, prelude::*, rgb};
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
        Self::AiSpawn,
        Self::AiClose,
        Self::AiNotify,
        Self::AiInstructions,
        Self::AiOrchestratorInstructions,
        Self::AiCommands,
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
                "En chats integrados compatibles, compactar al terminar un turno si se alcanzó este porcentaje de la ventana de contexto.",
                "In supported integrated chats, compact after a turn when this much of the context window is in use.",
            ),
            Self::DefaultAgent => tr(
                "El modo también se aplica a los agentes del botón +. Volvé a elegir el agente para abrir solo la terminal.",
                "The mode also applies to agents on the + button. Select the agent again to open just the shell.",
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
            Self::Autocompact => "autocompact compactar contexto context tokens porcentaje percent",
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
                "ia ai agente agent comando command cola queue build test permisos permissions"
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
                .map(|setting| {
                    let category = setting.category();
                    self.category_entry(("settings-found", setting as usize), category, cx)
                        .py(zpx(5.))
                        .gap(zpx(8.))
                        .child(icon(category.icon(), ink::muted()))
                        .child(
                            div()
                                .min_w_0()
                                .child(div().truncate().child(setting.title()))
                                .child(
                                    div()
                                        .text_size(zpx(11.))
                                        .text_color(rgb(ink::muted()))
                                        .child(category.label()),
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
            .children(entries)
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
        let category = self.nav.category;
        // Its cards scroll below a search that stays.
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
                        .child(self.extension_cards(cx)),
                )
                .into_any_element();
        }
        let cards: Vec<Div> = Setting::ALL
            .into_iter()
            .filter(|setting| setting.category() == category)
            // With AI off, the level is all there is to say about it.
            .filter(|setting| {
                let ai = *setting != Setting::Experience && category == Category::Ai;
                !ai || super::ai::enabled(AiFeature::Agents)
            })
            .map(|setting| self.setting_card(setting, cx))
            .collect();
        div()
            // One scroll position per category.
            .id(("settings-scroll", category as usize))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div().flex().justify_center().child(
                    div()
                        .w_full()
                        .max_w(zpx(720.))
                        .flex()
                        .flex_col()
                        .p(zpx(18.))
                        .gap(zpx(14.))
                        .child(self.settings_header(cx))
                        .children(cards),
                ),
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
                                "Los cambios se aplican y guardan al instante.",
                                "Changes apply and are saved instantly.",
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
        let card = div()
            .flex()
            .flex_col()
            .gap(zpx(12.))
            .p(zpx(14.))
            .border_1()
            .border_color(rgb(ink::border()))
            .rounded(zpx(6.));
        if let Some(control) = short {
            return card.child(row().flex_wrap().gap(zpx(12.)).child(about).child(control));
        }
        let card = card.child(about);
        match setting {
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
        }
    }

    fn autocompact_choice(&self, cx: &mut Context<Self>) -> Div {
        let choices = std::iter::once(None).chain(ai::PERCENTAGES.map(Some));
        segments(
            choices
                .map(|value| {
                    let stored = value.unwrap_or_default().to_string();
                    let label = match value {
                        None => tr("Desactivada", "Off").to_owned(),
                        Some(percent) => format!("{percent}%"),
                    };
                    let selected = ai::autocompact() == value;
                    segment(
                        ("autocompact", value.unwrap_or_default() as usize),
                        label,
                        selected,
                    )
                    .when(!selected, |el| {
                        el.on_click(cx.listener(move |v, _, _, cx| {
                            ai::set_autocompact(&stored);
                            v.persist(ai::AUTOCOMPACT, stored.clone(), cx);
                            cx.notify();
                        }))
                    })
                })
                .collect(),
        )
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

    fn copy_switch(&self, cx: &mut Context<Self>) -> Div {
        let on = settings::copy_on_select();
        row()
            .flex_none()
            .child(
                switch("copy-on-select".into(), on).on_click(cx.listener(move |v, _, _, cx| {
                    settings::set_copy_on_select(!on);
                    v.persist(
                        settings::COPY_ON_SELECT_NAME,
                        settings::wrap_code(!on).into(),
                        cx,
                    );
                    cx.notify();
                })),
            )
    }

    fn motion_switch(&self, cx: &mut Context<Self>) -> Div {
        let on = settings::reduced_motion();
        row()
            .flex_none()
            .child(
                switch("reduced-motion".into(), on).on_click(cx.listener(move |v, _, _, cx| {
                    settings::set_reduced_motion(!on);
                    v.persist(
                        settings::REDUCED_MOTION,
                        settings::wrap_code(!on).into(),
                        cx,
                    );
                    cx.notify();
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
    fn the_search_finds_a_setting_by_name_or_by_another_word_for_it() {
        assert_eq!(found_settings("zoom"), [Setting::Zoom]);
        assert_eq!(found_settings("plus"), [Setting::DefaultAgent]);
        assert_eq!(found_settings("FONT"), [Setting::Fonts]);
        assert!(found_settings("dark").contains(&Setting::Palette));
        assert!(found_settings("qwerty").is_empty());
        assert!(found_settings("subagent").contains(&Setting::AiSpawn));
        assert!(found_settings("sound").contains(&Setting::Sounds));
    }
}
