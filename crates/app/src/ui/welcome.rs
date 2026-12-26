//! "Let's personalize your experience": the screen of a first run, and the choices it shares
//! with Settings. Each one applies and is stored as it is pressed, so what is never pressed
//! is never written over.
use super::navigation::Panel;
use super::preferences_view::{segment, segments};
use super::settings::zpx;
use super::style::row;
use super::theme::{self, Face, ink};
use super::{Context, ReviewView, ai, localize, tr};
use gpui::{Div, FontWeight, Stateful, Window, div, prelude::*, rgb};
use pr00fview_core::domain::agent::{AiFeature, Experience, WELCOME_PREFERENCE};
use pr00fview_core::ports::picture::{BUILT_IN, BUILT_IN_PREFIX};
use std::cell::Cell;

/// Names under which the choices are stored.
pub(super) const LAYOUT: &str = "layout";
pub(super) const FRONT: &str = "front";
const FRONT_AGENTS: &str = "agents";
const FRONT_CODE: &str = "code";
const DONE: &str = "done";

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
        if !self.nav.welcome {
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
        if experience() == Experience::OnlyAi {
            let all = self.terminals.sessions.all();
            // The orchestrator's, not one of its workers'.
            let own = |id| {
                let session = self.terminals.sessions.get(id)?;
                let worker = self.terminals.sessions.is_worker(session.active_tab().id);
                (!worker).then_some(id)
            };
            let chosen = self.terminals.selected.and_then(own);
            match chosen.or_else(|| all.iter().find_map(|s| own(s.id))) {
                Some(id) => self.open_terminal(id, window, cx),
                None => self.new_terminal(window, cx),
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
        self.persist(WELCOME_PREFERENCE, DONE.into(), cx);
        window.focus(&self.focus, cx);
        self.arrange(false, window, cx);
    }

    fn apply_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        self.choose_contrast(preset == Preset::Contrast, cx);
        self.choose_scenery((preset == Preset::Scenery).then_some(0), cx);
    }

    /// Puts the built-in images of that place behind the text and the terminal, or none.
    fn choose_scenery(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        for face in [Face::Text, Face::Terminal] {
            match at {
                Some(at) => {
                    let path = format!("{BUILT_IN_PREFIX}{}", BUILT_IN[face as usize][at]);
                    self.choose_image(face, path.as_ref(), cx);
                }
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

    fn palette_choice(&self, cx: &mut Context<Self>) -> Div {
        let (names, chosen) = theme::palettes();
        let chosen = chosen.unwrap_or_default();
        let names = std::iter::once(String::new()).chain(names);
        let chips = names.enumerate().map(|(at, name)| {
            let selected = name == chosen;
            let label = match name.is_empty() {
                true => "Pr00fview".to_string(),
                false => name.clone(),
            };
            chip(("welcome-palette", at), label, selected).on_click(cx.listener(
                move |v, _, _, cx| {
                    let name = (!name.is_empty()).then(|| name.clone());
                    v.choose_palette(name, cx);
                },
            ))
        });
        row().flex_wrap().gap(zpx(6.)).children(chips)
    }

    fn scenery_choice(&self, cx: &mut Context<Self>) -> Div {
        let shown = theme::current();
        let text = shown.backdrop(Face::Text);
        let image = text.image.as_deref().filter(|_| !text.hidden);
        let none = chip(
            ("welcome-image", 0),
            tr("Ninguno", "None").into(),
            image.is_none(),
        )
        .on_click(cx.listener(|v, _, _, cx| v.choose_scenery(None, cx)));
        let pictures = (0..BUILT_IN[0].len()).map(|at| {
            let selected = image == Some(&format!("{BUILT_IN_PREFIX}{}", BUILT_IN[0][at]));
            let label = format!("{} / {}", BUILT_IN[0][at], BUILT_IN[1][at]);
            chip(("welcome-image", at + 1), label, selected)
                .on_click(cx.listener(move |v, _, _, cx| v.choose_scenery(Some(at), cx)))
        });
        row()
            .flex_wrap()
            .gap(zpx(6.))
            .child(none)
            .children(pictures)
    }

    fn preset_choice(&self, cx: &mut Context<Self>) -> Div {
        segments(
            [
                (Preset::Plain, "preset-plain", tr("Sobrio", "Plain")),
                (
                    Preset::Scenery,
                    "preset-scenery",
                    tr("Con fondos", "Scenery"),
                ),
                (
                    Preset::Contrast,
                    "preset-contrast",
                    tr("Alto contraste", "High contrast"),
                ),
            ]
            .map(|(preset, id, name)| {
                segment(id, name, false)
                    .on_click(cx.listener(move |v, _, _, cx| v.apply_preset(preset, cx)))
            })
            .into(),
        )
    }

    /// The first-run screen, over the whole window.
    pub(super) fn welcome_view(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.nav.welcome {
            return None;
        }
        let section = |title: &'static str, body: Div| {
            div()
                .flex()
                .flex_col()
                .gap(zpx(8.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(body)
        };
        let page = div()
            .w_full()
            .max_w(zpx(720.))
            .flex()
            .flex_col()
            .p(zpx(24.))
            .gap(zpx(20.))
            .child(
                div()
                    .text_size(zpx(20.))
                    .line_height(zpx(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(
                        "Personalicemos tu experiencia",
                        "Let's personalize your experience",
                    )),
            )
            .child(section(tr("Tema", "Theme"), self.palette_choice(cx)))
            .child(section(tr("Fondo", "Background"), self.scenery_choice(cx)))
            .child(section(
                tr("Preajustes", "Presets"),
                row().child(self.preset_choice(cx)),
            ))
            .child(section(
                tr("¿De qué IDE venís?", "Which IDE do you come from?"),
                self.arrangement_choice(cx),
            ))
            .child(section(
                tr("¿Cuánta IA?", "How much AI?"),
                self.experience_choice(cx),
            ))
            .child(
                row()
                    .gap(zpx(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(ink::muted()))
                            .child(tr(
                                "Todo se puede cambiar después en Ajustes.",
                                "Everything can be changed later in Settings.",
                            )),
                    )
                    .child(
                        chip(("welcome-done", 0), tr("Empezar", "Start").into(), true)
                            .cursor_pointer()
                            .on_click(cx.listener(|v, _, w, cx| v.finish_welcome(w, cx))),
                    ),
            );
        Some(
            div()
                .id("welcome")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .overflow_y_scroll()
                .bg(rgb(ink::page()))
                .child(div().flex().justify_center().child(page)),
        )
    }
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

fn chip(id: (&'static str, usize), name: String, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px(zpx(12.))
        .line_height(zpx(28.))
        .border_1()
        .border_color(rgb(ink::border()))
        .rounded(zpx(4.))
        .cursor_pointer()
        .when(selected, |el| {
            el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
        })
        .child(name)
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
                // None, each agent and the integrated OpenCode.
                assert_eq!(offered_agents().len(), Agent::ALL.len() + 2);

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
                        assert!(v.welcome_view(cx).is_some());
                        // Skipped as it came: nothing is rearranged and no terminal shown.
                        v.finish_welcome(window, cx);
                        assert!(!v.nav.welcome && v.welcome_view(cx).is_none());
                        assert!(v.nav.shows(Panel::Files) && !v.terminals.shown);

                        set_stored(Some("neovim"), Some("agents"));
                        v.arrange(true, window, cx);
                        assert!(v.nav.open_panel().is_none());
                        assert!(v.terminals.shown && !v.terminals.docked);
                        assert_eq!(v.terminals.sessions.all().len(), 1);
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
}
