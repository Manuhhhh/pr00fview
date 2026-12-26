//! What the «+» that opens a terminal offers: a plain one, or one with an agent that is
//! installed and left on the menu.
use std::cell::{Cell, RefCell};

use gpui::{App, Div, MouseButton, Pixels, Point, Window, div, prelude::*, rgb};
use pr00fview_core::domain::agent::{Agent, AiFeature};

use super::ai::{self, Starter};
use super::settings::zpx;
use super::style::*;
use super::theme::ink;
use super::{Context, ReviewView, tr};

/// Name under which the agents left off the menu are stored, one id on each line. What was
/// never chosen is offered.
pub(super) const MENU_OFF: &str = "menu-agents-off";

thread_local! {
    /// The stored choice. Read and written on the GPUI thread only.
    static OFF: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(super) fn set_off(stored: &str) {
    OFF.set(stored.into());
}

fn offered(starter: Starter) -> bool {
    OFF.with_borrow(|off| !off.lines().any(|id| id == starter.id()))
}

/// The Pi adapter invokes a separate Pi installation. Claude and Codex adapters
/// can supply their own CLI.
fn available(installed: fn(&str) -> bool) -> Vec<Starter> {
    Starter::all()
        .filter(|s| match s {
            Starter::Terminal(agent) => installed(agent.command()),
            Starter::Integrated(agent) => {
                installed(agent.acp_program())
                    && (*agent != Agent::Pi || installed(agent.command()))
            }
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
    entries: Vec<Starter>,
}

#[derive(Default)]
pub(super) struct NewTerminal {
    menu: Option<Menu>,
    /// The agents of this machine, once they were looked for.
    installed: Option<Vec<Starter>>,
    looking: Cell<bool>,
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
        let job = cx
            .background_executor()
            .spawn(async move { available(installed) });
        cx.spawn_in(window, async move |this, cx| {
            let found = job.await;
            this.update_in(cx, |v, window, cx| {
                v.new_terminal.installed = Some(found.clone());
                let entries: Vec<_> = found.into_iter().filter(|s| offered(*s)).collect();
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
        self.new_terminal.menu.as_ref().map(|m| m.entries.clone())
    }

    pub(super) fn new_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.new_terminal.menu.as_ref()?;
        let choices = std::iter::once(None).chain(menu.entries.iter().copied().map(Some));
        let entries = choices.map(|starter| {
            let id = starter.map_or("plain", Starter::id);
            let name = starter.map_or("Terminal", Starter::name);
            menu_entry(id, name, true)
                .flex_none()
                .on_click(cx.listener(move |v, _, w, cx| v.choose_new(starter, w, cx)))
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
            .children(entries);
        Some(context_menu(menu.at, panel))
    }

    /// Which of the agents on this machine the «+» offers, for Settings and the first run.
    pub(super) fn menu_agents_choice(&self, cx: &mut Context<Self>) -> Div {
        let Some(installed) = &self.new_terminal.installed else {
            self.look_for_agents(cx);
            return div();
        };
        let note = |text| div().text_color(rgb(ink::muted())).child(text);
        if !ai::enabled(AiFeature::Agents) {
            return note(tr("Con la IA apagada no.", "Not with AI off."));
        }
        if installed.is_empty() {
            return note(tr(
                "No se encontró ningún agente instalado.",
                "No installed agent was found.",
            ));
        }
        row().flex_wrap().justify_center().gap(zpx(6.)).children(
            installed.iter().copied().enumerate().map(|(at, starter)| {
                let on = offered(starter);
                let mark = if on { "✓ " } else { "" };
                let label = format!("{mark}{}", starter.name());
                small_button(("menu-agent", at), label, true)
                    .when(on, |el| el.border_color(rgb(ink::blue())))
                    .on_click(cx.listener(move |v, _, _, cx| v.toggle_menu_agent(starter, cx)))
            }),
        )
    }

    fn look_for_agents(&self, cx: &mut Context<Self>) {
        if self.new_terminal.looking.replace(true) {
            return;
        }
        let installed = self.services.installed;
        let job = cx
            .background_executor()
            .spawn(async move { available(installed) });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                v.new_terminal.installed = Some(found);
                v.new_terminal.looking.set(false);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn toggle_menu_agent(&mut self, starter: Starter, cx: &mut Context<Self>) {
        let on = offered(starter);
        let off: Vec<_> = Starter::all()
            .filter(|&s| match s == starter {
                true => on,
                false => !offered(s),
            })
            .map(Starter::id)
            .collect();
        let stored = off.join("\n");
        set_off(&stored);
        self.persist(MENU_OFF, stored, cx);
    }
}
