//! The session and tab menus use the same launch mode as the default agent.
use gpui::{App, MouseButton, Pixels, Point, Window, prelude::*};
use pr00fview_core::domain::agent::{Agent, AiFeature};

use super::ai::{self, Starter};
use super::style::*;
use super::{Context, ReviewView};
use crate::language::localize;

#[derive(Debug, PartialEq, Eq)]
struct Choice {
    starter: Starter,
    missing: Option<&'static str>,
}

/// A configured mode applies to every agent. With no preference, keep all installed
/// launchers available. A terminal executable cannot stand in for an ACP adapter.
fn choices(default: Option<Starter>, installed: fn(&str) -> bool) -> Vec<Choice> {
    Starter::all()
        .filter_map(|starter| {
            let missing = match starter {
                Starter::Terminal(agent) => {
                    if matches!(default, Some(Starter::Integrated(_)))
                        || !installed(agent.command())
                    {
                        return None;
                    }
                    None
                }
                Starter::Integrated(agent) => {
                    if matches!(default, Some(Starter::Terminal(_))) {
                        return None;
                    }
                    // Pi needs its own CLI. Claude and Codex adapters can bundle theirs.
                    if !installed(agent.acp_program()) {
                        if default != Some(starter)
                            && (default.is_none() || !installed(agent.command()))
                        {
                            return None;
                        }
                        Some(agent.acp_program())
                    } else if agent == Agent::Pi && !installed(agent.command()) {
                        if default != Some(starter) {
                            return None;
                        }
                        Some(agent.command())
                    } else {
                        None
                    }
                }
            };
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
                v.new_terminal.menu = Some(Menu { at, plus, entries });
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
        let plain = menu_entry("plain", "Terminal", true)
            .flex_none()
            .on_click(cx.listener(|v, _, w, cx| v.choose_new(None, w, cx)));
        let entries = menu.entries.iter().map(|choice| {
            let starter = choice.starter;
            if let Some(program) = choice.missing {
                let name = starter.name();
                return menu_entry(
                    starter.id(),
                    localize!("{name} · falta {program}", "{name} · needs {program}"),
                    false,
                )
                .flex_none();
            }
            menu_entry(starter.id(), starter.name(), true)
                .flex_none()
                .on_click(cx.listener(move |v, _, w, cx| v.choose_new(Some(starter), w, cx)))
        });
        let panel = menu_panel("new-terminal-menu")
            .max_h(self.nav.look.window.height * 0.8)
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, window: &mut Window, _: &mut App| {
                window.prevent_default()
            })
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.new_terminal.menu = None;
                cx.notify();
            }))
            .child(plain)
            .children(entries);
        Some(context_menu(menu.at, panel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plus_uses_codex_and_claude_directly() {
        let codex = Starter::Integrated(Agent::Codex);
        let claude = Starter::Integrated(Agent::ClaudeCode);
        assert_eq!(
            choices(Some(codex), |p| matches!(p, "codex" | "claude")),
            [
                Choice {
                    starter: codex,
                    missing: None
                },
                Choice {
                    starter: claude,
                    missing: None
                },
            ]
        );
        assert_eq!(
            choices(Some(codex), |p| p == "codex"),
            [Choice {
                starter: codex,
                missing: None
            },]
        );
        assert_eq!(
            choices(Some(Starter::Integrated(Agent::Pi)), |p| p == "pi-acp"),
            [Choice {
                starter: Starter::Integrated(Agent::Pi),
                missing: Some("pi")
            },]
        );
    }

    #[test]
    fn the_plus_without_a_default_keeps_installed_launchers() {
        assert_eq!(
            choices(None, |p| matches!(p, "codex" | "claude" | "pi-acp")),
            [
                Choice {
                    starter: Starter::Terminal(Agent::Codex),
                    missing: None
                },
                Choice {
                    starter: Starter::Terminal(Agent::ClaudeCode),
                    missing: None
                },
                Choice {
                    starter: Starter::Integrated(Agent::Codex),
                    missing: None
                },
                Choice {
                    starter: Starter::Integrated(Agent::ClaudeCode),
                    missing: None
                },
            ]
        );
    }
}
