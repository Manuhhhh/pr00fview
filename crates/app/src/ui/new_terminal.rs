//! The session and tab menus use the same launch mode as the default agent.
use gpui::{App, MouseButton, Pixels, Point, Window, div, prelude::*, rgb};
use pr00fview_core::domain::agent::AiFeature;

use super::ai::{self, Starter};
use super::settings::zpx;
use super::steps::step_around;
use super::style::*;
use super::theme::ink;
use super::{Context, ReviewView};
use crate::language::{localize, tr};

#[derive(Debug, PartialEq, Eq)]
struct Choice {
    starter: Starter,
    missing: Option<&'static str>,
}

/// Both modes now use the same installed CLI. Keep both choices when no mode is set.
fn choices(default: Option<Starter>, installed: fn(&str) -> bool) -> Vec<Choice> {
    Starter::all()
        .filter_map(|starter| {
            if default.is_some_and(|d| d.integrated() != starter.integrated()) {
                return None;
            }
            let program = starter.agent().command();
            let missing = (!installed(program)).then_some(program);
            if missing.is_some() && default != Some(starter) {
                return None;
            }
            Some(Choice { starter, missing })
        })
        .collect()
}

/// Which «+» was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Plus {
    Session,
    /// One more tab of the session on screen.
    Tab,
}

struct Menu {
    at: Point<Pixels>,
    plus: Plus,
    entries: Vec<Choice>,
    /// What was typed to narrow the list, and the row the keys are on.
    typed: String,
    on: usize,
}

impl Menu {
    /// The rows that match what was typed; `None` is a plain terminal.
    fn rows(&self) -> Vec<Option<&Choice>> {
        let typed = self.typed.to_lowercase();
        let matches = |name: &str| name.to_lowercase().contains(&typed);
        let plain = matches("Terminal").then_some(None);
        let agents = self.entries.iter().filter(|c| matches(c.starter.name()));
        plain.into_iter().chain(agents.map(Some)).collect()
    }
}

#[derive(Default)]
pub(super) struct NewTerminal {
    menu: Option<Menu>,
}

impl ReviewView {
    pub(super) fn press_plus(
        &mut self,
        plus: Plus,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !ai::enabled(AiFeature::Agents) {
            self.open_plain(plus, window, cx);
            return;
        }
        // Looked for at each press, as one may have been installed or removed since.
        let installed = self.services.installed;
        let default = ai::default_agent();
        let job = cx
            .background_executor()
            .spawn(async move { choices(default, installed) });
        cx.spawn_in(window, async move |this, cx| {
            let entries = job.await;
            this.update_in(cx, |v, window, cx| {
                if entries.is_empty() {
                    v.open_plain(plus, window, cx);
                    return;
                }
                v.new_terminal.menu = Some(Menu {
                    at,
                    plus,
                    entries,
                    typed: String::new(),
                    on: 0,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// What the «+» does with nothing to choose from.
    fn open_plain(&mut self, plus: Plus, window: &mut Window, cx: &mut Context<Self>) {
        match plus {
            Plus::Session => self.new_terminal(window, cx),
            Plus::Tab => self.new_tab(None, window, cx),
        }
    }

    pub(super) fn new_menu_open(&self) -> bool {
        self.new_terminal.menu.is_some()
    }

    /// Every key is of the agent selector while it is open: letters narrow it.
    pub(super) fn new_menu_key(
        &mut self,
        stroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.new_terminal.menu else {
            return;
        };
        let count = menu.rows().len();
        match stroke.key.as_str() {
            "escape" => self.new_terminal.menu = None,
            "up" if count > 0 => menu.on = step_around(menu.on, -1, count),
            "down" if count > 0 => menu.on = step_around(menu.on, 1, count),
            "backspace" => {
                menu.typed.pop();
                menu.on = 0;
            }
            "enter" => {
                let row = menu.rows().get(menu.on).copied();
                if let Some(row) = row.filter(|r| r.is_none_or(|c| c.missing.is_none())) {
                    let starter = row.map(|c| c.starter);
                    self.choose_new(starter, window, cx);
                }
            }
            _ => {
                let plain = !stroke.modifiers.control && !stroke.modifiers.platform;
                if let Some(text) = stroke.key_char.as_ref().filter(|_| plain) {
                    menu.typed.push_str(text);
                    menu.on = 0;
                }
            }
        }
        cx.notify();
    }

    /// Opens what was chosen in the menu; `None` is a plain terminal.
    pub(super) fn choose_new(
        &mut self,
        starter: Option<Starter>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.new_terminal.menu.take() else {
            return;
        };
        match menu.plus {
            Plus::Session => self.new_session_with(starter, window, cx),
            Plus::Tab => self.new_tab(starter, window, cx),
        }
        cx.notify();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn new_menu_entries(&self) -> Option<Vec<Starter>> {
        self.new_terminal.menu.as_ref().map(|m| {
            m.entries
                .iter()
                .filter(|c| c.missing.is_none())
                .map(|c| c.starter)
                .collect()
        })
    }

    pub(super) fn new_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.new_terminal.menu.as_ref()?;
        let search = div()
            .flex_none()
            .px(zpx(14.))
            .py(zpx(4.))
            .text_size(zpx(12.))
            .text_color(rgb(ink::muted()))
            .child(match menu.typed.is_empty() {
                true => tr("Escribí para buscar", "Type to search").to_owned(),
                false => menu.typed.clone(),
            });
        let on = menu.on;
        let entries = menu.rows().into_iter().enumerate().map(|(at, choice)| {
            let shown = |entry: gpui::Stateful<gpui::Div>| {
                entry
                    .flex_none()
                    .when(at == on, |el| el.bg(rgb(ink::selected())))
            };
            let Some(choice) = choice else {
                return shown(menu_entry("plain", "Terminal", true))
                    .on_click(cx.listener(|v, _, w, cx| v.choose_new(None, w, cx)));
            };
            let starter = choice.starter;
            if let Some(program) = choice.missing {
                let name = starter.name();
                return shown(menu_entry(
                    starter.id(),
                    localize!("{name} · falta {program}", "{name} · needs {program}"),
                    false,
                ));
            }
            shown(menu_entry(starter.id(), starter.name(), true))
                .on_click(cx.listener(move |v, _, w, cx| v.choose_new(Some(starter), w, cx)))
        });
        let panel = menu_panel("new-terminal-menu")
            .max_h(self.nav.look.window.height * 0.8)
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, window: &mut Window, _: &mut App| {
                window.prevent_default()
            })
            .on_mouse_down_out(cx.listener(|v, _, window, cx| {
                // The press only closes it.
                window.prevent_default();
                cx.stop_propagation();
                v.new_terminal.menu = None;
                cx.notify();
            }))
            .child(search)
            .children(entries);
        Some(context_menu(menu.at, panel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use pr00fview_core::domain::agent::Agent;

    #[test]
    fn typing_narrows_the_agent_selector() {
        let mut menu = Menu {
            at: Point::default(),
            plus: Plus::Tab,
            entries: choices(Some(Starter::Integrated(Agent::Codex)), |_| true),
            typed: String::new(),
            on: 0,
        };
        let all = menu.rows().len();
        assert!(all > 2 && menu.rows()[0].is_none());
        menu.typed = "CLAUDE".into();
        let left: Vec<_> = menu.rows().into_iter().flatten().collect();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].starter, Starter::Integrated(Agent::ClaudeCode));
        menu.typed = "nothing".into();
        assert!(menu.rows().is_empty());
    }

    #[test]
    fn the_plus_uses_the_same_installed_program_in_both_modes() {
        for make in [Starter::Integrated, Starter::Terminal] {
            let entries = choices(Some(make(Agent::Codex)), |p| {
                matches!(p, "codex" | "claude" | "pi")
            });
            let expected = [Agent::Codex, Agent::ClaudeCode, Agent::Pi].map(|agent| Choice {
                starter: make(agent),
                missing: None,
            });
            assert_eq!(entries, expected);
        }
        let pi = Starter::Integrated(Agent::Pi);
        assert_eq!(
            choices(Some(pi), |p| p == "pi-acp"),
            [Choice {
                starter: pi,
                missing: Some("pi")
            }]
        );
    }

    #[test]
    fn the_plus_without_a_default_keeps_installed_launchers() {
        assert_eq!(
            choices(None, |p| matches!(
                p,
                "codex" | "claude-agent-acp" | "pi-acp"
            )),
            [
                Choice {
                    starter: Starter::Terminal(Agent::Codex),
                    missing: None
                },
                Choice {
                    starter: Starter::Integrated(Agent::Codex),
                    missing: None
                },
            ]
        );
    }
}
