//! The visible terminal: its header, tabs, state and screen, with the diff beside it.
use super::Renaming;
use super::{
    list::{Name, activity_color, activity_text},
    *,
};
use crate::ui::new_terminal::Plus;
use crate::ui::theme::ink;
use crate::ui::windows::{self, WindowRef};
use gpui::{
    Animation, AnimationExt, PathBuilder, Pixels, Point, canvas, ease_in_out, point, px, relative,
};
use pr00fview_core::domain::agent::AiFeature;
use pr00fview_core::{
    domain::terminal::Tab,
    ports::terminal::{Fault, Unavailable},
};

/// Why there is no service, in the window's language. The editor keeps working.
pub(super) fn unavailable(why: &Unavailable) -> String {
    match why {
        Unavailable::Incompatible(version) => localize!(
            "El servicio de terminales en marcha es de otra versión de Pr00fview (protocolo {}). Sus terminales siguen vivas; ciérralas desde esa versión y vuelve a abrir esta.",
            "The running terminal service belongs to another Pr00fview version (protocol {}). Its terminals keep running; close them from that version and reopen this one.",
            version
        ),
        Unavailable::Locked => tr(
            "Otra ventana de Pr00fview gestiona las terminales. Ciérrala y vuelve a abrir esta.",
            "Another Pr00fview window manages the terminals. Close it and reopen this one.",
        )
        .into(),
        Unavailable::Failed(why) => localize!(
            "Las terminales no están disponibles: {}",
            "Terminals are unavailable: {}",
            why
        ),
    }
}

/// What the service or the window refused, in the window's language.
fn fault(why: &Fault) -> String {
    match why {
        Fault::MissingFolder(path) => localize!(
            "No existe la carpeta: {}",
            "Missing folder: {}",
            path.display()
        ),
        Fault::PasteTooLarge => tr(
            "El texto pegado supera 1 MiB.",
            "The pasted text is larger than 1 MiB.",
        )
        .into(),
        Fault::NoIntegratedAgents => tr(
            "El servicio de terminales en marcha no admite este agente integrado. Cierra todas las ventanas y terminales, y vuelve a abrir Pr00fview.",
            "The running terminal service does not support this integrated agent. Close every window and terminal, then open Pr00fview again.",
        )
        .into(),
        Fault::AgentNotStarted { why, .. } | Fault::Service(why) => why.clone(),
    }
}

fn banner(text: String, color: u32) -> Div {
    row()
        .flex_none()
        .flex_wrap()
        .gap(zpx(8.))
        .px(zpx(12.))
        .py(zpx(4.))
        .border_b_1()
        .border_color(rgb(ink::line()))
        .child(div().min_w_0().text_color(rgb(color)).child(text))
}

/// What a tab of a bar with workers is to the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Role {
    Orchestrator,
    Worker,
}

impl Role {
    pub(in crate::ui) fn name(self) -> &'static str {
        match self {
            Self::Orchestrator => tr("Orquestador", "Orchestrator"),
            Self::Worker => "Worker",
        }
    }

    fn mark(self) -> &'static str {
        match self {
            Self::Orchestrator => "★",
            Self::Worker => "↳",
        }
    }

    pub(in crate::ui) fn color(self) -> u32 {
        match self {
            Self::Orchestrator => ink::amber(),
            Self::Worker => ink::blue(),
        }
    }
}

/// The icon that stands for a tab: whose it is, and in its color what that agent is doing.
pub(in crate::ui) struct TabMark {
    pub icon: Icon,
    pub color: u32,
    /// The agent and its state in words, for the tooltip.
    pub hint: String,
    /// Its agent waits for an answer: working is yellow too, so this one is filled.
    pub asks: bool,
}

impl TabMark {
    /// `agent` is `None` for a plain shell.
    fn of(agent: Option<Presence>) -> Self {
        let Some(Presence { agent, activity }) = agent else {
            return Self {
                icon: Icon::Terminal,
                color: ink::muted(),
                hint: "Terminal".into(),
                asks: false,
            };
        };
        Self {
            icon: agent_icon(agent),
            color: match activity {
                Some(Activity::Working) => ink::amber(),
                // With nothing to say about it, the mark keeps its own color.
                None => brand_color(agent),
                other => activity_color(other),
            },
            hint: format!("{}: {}", agent.name(), activity_text(activity)),
            asks: activity == Some(Activity::AwaitingReply),
        }
    }
}

/// The color a vendor draws its mark in; the ones drawn in black or white take the text's.
fn brand_color(agent: Agent) -> u32 {
    match agent {
        Agent::ClaudeCode => 0xd97757,
        Agent::Antigravity => 0x3186ff,
        Agent::Codex | Agent::OpenCode | Agent::Pi => ink::white(),
    }
}

fn mark_icon(id: u64, mark: TabMark) -> gpui::Stateful<Div> {
    let hint = gpui::SharedString::from(mark.hint);
    let color = if mark.asks { ink::page() } else { mark.color };
    row()
        .id(("tab-agent", id as usize))
        .flex_none()
        .justify_center()
        .size(zpx(20.))
        .rounded(zpx(4.))
        .when(mark.asks, |el| el.bg(rgb(mark.color)))
        .tooltip(move |_, cx| cx.new(|_| Name(hint.clone())).into())
        .child(icon(mark.icon, color))
}

/// A role colors the edge without taking space from the title.
fn terminal_tab(
    id: u64,
    place: usize,
    active: bool,
    role: Option<Role>,
    mark: TabMark,
) -> gpui::Stateful<Div> {
    windows::window_tab(("terminal-tab", id as usize), place, active)
        .flex_initial()
        .when_some(role, |el, role| {
            el.border_t_2().border_color(rgb(role.color()))
        })
        .w(zpx(windows::TAB_WINDOW))
        .min_w(zpx(windows::MIN_WINDOW))
        .child(mark_icon(id, mark))
}

impl ReviewView {
    /// The reason the service is missing or away, shown under the list.
    pub(super) fn terminal_service_notice(&self) -> Option<Div> {
        let (text, color) = match &self.terminals.link {
            Link::Unavailable(why) => (unavailable(why), ink::red()),
            Link::Reconnecting => (tr("Reconectando…", "Reconnecting…").into(), ink::amber()),
            Link::Idle | Link::Connected => return None,
        };
        Some(
            div()
                .flex_none()
                .px(zpx(12.))
                .pb(zpx(4.))
                .text_size(zpx(11.))
                .text_color(rgb(color))
                .child(text),
        )
    }

    /// The state of the service and of the tab on screen, with what can be done about it.
    fn terminal_banners(&self, tab: Tab, cx: &mut Context<Self>) -> Vec<Div> {
        let mut banners = Vec::new();
        match &self.terminals.link {
            Link::Unavailable(why) => banners.push(banner(unavailable(why), ink::red())),
            Link::Reconnecting => banners.push(banner(
                tr(
                    "Reconectando… lo que escribas se descarta.",
                    "Reconnecting… what you type is discarded.",
                )
                .into(),
                ink::amber(),
            )),
            Link::Idle | Link::Connected => {}
        }
        if let Some(problem) = &self.terminals.problem {
            banners.push(banner(fault(problem), ink::red()));
        }
        let integrated = self.terminals.sessions.is_integrated(tab.id);
        let (text, color) = match tab.state {
            TabState::Live => return banners,
            TabState::Starting => {
                let text = match integrated {
                    true => tr("Abriendo el agente…", "Starting the agent…"),
                    false => tr("Abriendo la shell…", "Starting the shell…"),
                };
                banners.push(banner(text.into(), ink::muted()));
                return banners;
            }
            TabState::Ended(Some(code)) => (
                match integrated {
                    true => localize!(
                        "El agente terminó (código {}).",
                        "The agent ended (code {}).",
                        code
                    ),
                    false => localize!(
                        "La shell terminó (código {}).",
                        "The shell ended (code {}).",
                        code
                    ),
                },
                ink::muted(),
            ),
            TabState::Ended(None) => (
                match integrated {
                    true => tr("El agente terminó.", "The agent ended."),
                    false => tr("La shell terminó.", "The shell ended."),
                }
                .into(),
                ink::muted(),
            ),
            TabState::Interrupted => (
                tr(
                    "Interrumpida: el proceso ya no existe. No se repite ningún comando.",
                    "Interrupted: the process is gone. No command is run again.",
                )
                .into(),
                ink::amber(),
            ),
        };
        let id = tab.id;
        banners.push(
            banner(text, color).child(
                small_button(
                    "new-shell",
                    match integrated {
                        true => tr("Abrir otra sesión", "Start a new session"),
                        false => tr("Abrir shell nueva", "Open a new shell"),
                    }
                    .into(),
                    true,
                )
                .on_click(cx.listener(move |v, _, w, cx| v.restart_tab(id, w, cx))),
            ),
        );
        banners
    }

    pub(in crate::ui) fn close_terminal_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let id = self.terminals.closing?;
        let answers = self.close_answers();
        let about_agent = self.session_busy(id);
        let tabs = self.terminals.closing_tabs.len();
        let title = match tabs {
            0 => tr("¿Cerrar esta sesión?", "Close this session?"),
            1 => tr("¿Cerrar esta terminal?", "Close this terminal?"),
            _ => tr("¿Cerrar estas terminales?", "Close these terminals?"),
        };
        let body = match tabs {
            0 if about_agent => tr(
                "Hay un agente en progreso. Se terminarán los procesos de sus terminales y \
                 saldrá de la lista.",
                "An agent is still in progress. Its terminals' processes will be ended and it \
                 leaves the list.",
            ),
            0 => tr(
                "Se terminarán los procesos de sus terminales y saldrá de la lista.",
                "Its terminals' processes will be ended and it leaves the list.",
            ),
            1 => tr(
                "Hay un agente en progreso. Al cerrarla se pierde su trabajo.",
                "Its agent is still in progress. Closing it ends that work.",
            ),
            _ => tr(
                "Hay agentes en progreso. Al cerrarlas se pierde su trabajo.",
                "Their agents are still in progress. Closing them ends that work.",
            ),
        };
        let workers = self.workers_warning(id).filter(|_| tabs == 0);
        let body = match workers {
            None => body.to_owned(),
            Some((total, working)) => {
                let warning = format!(
                    "{}: {total} {}, {working} {}. {}",
                    tr(
                        "También se cerrarán sus workers",
                        "Its workers will be closed too"
                    ),
                    tr("en total", "in total"),
                    tr("trabajando", "working"),
                    tr(
                        "Se terminarán los procesos de sus terminales. Los worktrees y las \
                         ramas se conservan.",
                        "Their terminals' processes will be ended. Worktrees and branches are \
                         kept.",
                    ),
                );
                match about_agent {
                    true => format!(
                        "{} {warning}",
                        tr(
                            "Hay un agente en progreso en esta sesión.",
                            "An agent is still in progress in this session."
                        )
                    ),
                    false => warning,
                }
            }
        };
        let buttons: Vec<_> = answers
            .iter()
            .enumerate()
            .map(|(place, &answer)| {
                let (id, label, color) = match answer {
                    CloseAnswer::Cancel => (
                        "close-terminal-cancel",
                        tr("Cancelar", "Cancel"),
                        Reply::Cancel.color(),
                    ),
                    CloseAnswer::DontAskAgain => (
                        "close-terminal-always",
                        tr("No mostrar de nuevo", "Don't show again"),
                        ink::amber(),
                    ),
                    CloseAnswer::Accept => (
                        "close-terminal-accept",
                        tr("Aceptar", "Accept"),
                        Reply::Accept.color(),
                    ),
                };
                colored_button(id, label, color, self.close_place() == place)
                    .on_click(cx.listener(move |v, _, _, cx| v.answer_close(answer, cx)))
            })
            .collect();
        Some(modal_box("close-terminal-modal", title, body, buttons))
    }

    /// What the bar calls a tab. With workers in it, each entry starts with its branch or
    /// worker: the orchestrator's branch, a worker's name, which is its branch.
    pub(in crate::ui) fn bar_label(&self, session: u64, tab: u64) -> String {
        let sessions = &self.terminals.sessions;
        let Some(found) = sessions.get(session) else {
            return "Terminal".into();
        };
        let named = found.tab_name(tab);
        if sessions.family(session).len() < 2 {
            return named.unwrap_or("Terminal").to_string();
        }
        let branch = sessions
            .orchestrator(session)
            .is_none()
            .then(|| self.branch_of(&found.cwd));
        let place = branch.flatten().unwrap_or_else(|| found.name.clone());
        let own = found.tabs.iter().find(|t| t.id == tab);
        match (named, own) {
            (Some(name), _) => format!("{place} · {name}"),
            (None, Some(own)) if found.tabs.len() > 1 => format!("{place} · {}", own.number),
            _ => place,
        }
    }

    /// What `session` is among those of its bar; `None` when it is alone there.
    pub(in crate::ui) fn bar_role(&self, session: u64) -> Option<Role> {
        let sessions = &self.terminals.sessions;
        if sessions.family(session).len() < 2 {
            return None;
        }
        Some(match sessions.orchestrator(session) {
            Some(_) => Role::Worker,
            None => Role::Orchestrator,
        })
    }

    /// The role and name of the selected terminal, when its bar has both roles.
    fn role_line(&self) -> Option<(Role, String)> {
        let session = self.terminals.selected?;
        let role = self.bar_role(session)?;
        let found = self.terminals.sessions.get(session)?;
        let branch = match role {
            Role::Orchestrator => self.branch_of(&found.cwd),
            Role::Worker => None,
        };
        let place = branch.unwrap_or_else(|| found.name.clone());
        Some((role, format!("{}: {place}", role.name())))
    }

    /// The title of the window of the system.
    pub(in crate::ui) fn window_title(&self) -> String {
        match self.role_line() {
            Some((_, line)) => format!("Pr00fview — {line}"),
            None => "Pr00fview".into(),
        }
    }

    /// The same in the menu bar, for desktops that draw no title over the window.
    pub(in crate::ui) fn role_heading(&self) -> Option<Div> {
        let (role, line) = self.role_line()?;
        Some(
            div()
                .flex_none()
                .px(zpx(8.))
                .rounded(zpx(4.))
                .border_1()
                .border_color(rgb(role.color()))
                .text_size(zpx(12.))
                .text_color(rgb(role.color()))
                .child(format!("{} {line}", role.mark())),
        )
    }

    pub(in crate::ui) fn tab_mark(&self, tab: u64) -> TabMark {
        let mut agent = self.terminals.agent(tab);
        // The selected agent is known even before it reports its presence.
        if agent.is_none()
            && let Some(profile) = self.terminals.sessions.integrated_agent(tab)
            && crate::ui::ai::enabled(AiFeature::Agents)
        {
            agent = Some(Presence {
                agent: profile,
                activity: None,
            });
        }
        TabMark::of(agent)
    }

    /// The tabs of the selected terminal and of its workers, shown over the code and over
    /// the terminal.
    pub(in crate::ui) fn terminal_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let session = self
            .terminals
            .selected
            .and_then(|id| self.terminals.sessions.get(id))?;
        let active = session.active_tab().id;
        let mut strip = windows::strip("terminal-tabs", &self.windows.tabs_scroll);
        for (place, (owner, id)) in self.bar_tabs().into_iter().enumerate() {
            let pinned = self.pinned(&WindowRef::Tab(id));
            let dragged = windows::DraggedTab {
                window: WindowRef::Tab(id),
                name: self.bar_label(owner, id),
                grabbed: Default::default(),
            };
            strip = strip.child(
                terminal_tab(
                    id,
                    place,
                    self.terminals.shown && id == active,
                    self.bar_role(owner),
                    self.tab_mark(id),
                )
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                        v.open_window_menu(WindowRef::Tab(id), e.position, cx)
                    }),
                )
                // The wheel button closes it, as its × does.
                .on_mouse_down(
                    gpui::MouseButton::Middle,
                    cx.listener(move |v, _, w, cx| {
                        v.close_tab(id, cx);
                        if v.terminals.shown {
                            w.focus(&v.terminals.focus, cx);
                        }
                    }),
                )
                .on_drag(dragged, |dragged, at, _, cx| {
                    cx.new(|_| dragged.preview(at))
                })
                .drag_over::<windows::DraggedTab>(|s, _, _, _| s.bg(rgb(ink::hover_strong())))
                .on_drop(cx.listener(move |v, dragged: &windows::DraggedTab, _, cx| {
                    if let WindowRef::Tab(tab) = dragged.window {
                        v.drop_tab_window(tab, id, cx);
                    }
                }))
                .on_click(cx.listener(move |v, e: &gpui::ClickEvent, w, cx| {
                    if let Some(session) = v.terminals.selected
                        && !v.terminals.shown
                    {
                        v.open_terminal(session, w, cx);
                    }
                    v.select_tab(id, w, cx);
                    if e.click_count() == 2 {
                        v.rename_tab(id, w, cx);
                    }
                }))
                .child(if self.terminals.renaming == Some(Renaming::Tab(id)) {
                    // A click places the cursor; it must not reach the tab.
                    div()
                        .flex_1()
                        .id("rename-tab-input")
                        .on_mouse_down_out(cx.listener(|v, _, window, cx| {
                            v.finish_rename(cx);
                            v.focus_after_list_input(window, cx);
                        }))
                        .w(zpx(120.))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(self.terminals.rename.clone())
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(self.bar_label(owner, id))
                        .into_any_element()
                })
                // Which tab the panel under the code shows. Pressing another puts it there;
                // pressing that one leaves none chosen, so the panel opens with a new one.
                .children((!self.terminals.shown).then(|| {
                    let there = self.terminals.dock_tab == Some(id);
                    row()
                        .id(("dock-tab", id as usize))
                        .h(zpx(22.))
                        .min_w(zpx(22.))
                        .justify_center()
                        .rounded(zpx(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::hover_strong())))
                        .on_click(cx.listener(move |v, _, w, cx| {
                            cx.stop_propagation();
                            v.toggle_dock_tab(id, w, cx);
                        }))
                        .child(icon(
                            Icon::Dock,
                            if there { ink::blue() } else { ink::disabled() },
                        ))
                }))
                .child(self.pin_button(WindowRef::Tab(id), cx))
                .children((!pinned).then(|| {
                    row()
                        .id(("close-tab", id as usize))
                        .h(zpx(22.))
                        .min_w(zpx(22.))
                        .justify_center()
                        .rounded(zpx(4.))
                        .hover(|s| s.bg(rgb(ink::hover_strong())))
                        .on_click(cx.listener(move |v, _, w, cx| {
                            cx.stop_propagation();
                            v.close_tab(id, cx);
                            if v.terminals.shown {
                                w.focus(&v.terminals.focus, cx);
                            }
                        }))
                        .child(icon(Icon::Close, ink::muted()))
                })),
            );
        }
        Some(
            row()
                .flex_none()
                .h(zpx(32.))
                .bg(rgb(ink::panel()))
                .border_b_1()
                .border_color(rgb(ink::line()))
                // Only as wide as its tabs, so the button follows the last one.
                .child(strip.flex_initial())
                .child(row().flex_none().h_full().px(zpx(4.)).child(
                    plus_button("new-tab", tr("Nueva terminal", "New terminal")).on_click(
                        cx.listener(|v, e: &gpui::ClickEvent, w, cx| {
                            v.press_plus(Plus::Tab, e.position(), w, cx)
                        }),
                    ),
                )),
        )
    }

    /// The arrow that shows and hides a panel, the diff or the checks: a tab raised out of
    /// its near edge, or of the window's where the panel would be.
    pub(in crate::ui) fn side_handle(
        &self,
        id: &'static str,
        open: bool,
        beside: bool,
        stacked: bool,
        toggle: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Div {
        let mark = match (stacked, open) {
            (false, true) => Icon::Right,
            (false, false) => Icon::Left,
            (true, true) => Icon::Down,
            (true, false) => Icon::Up,
        };
        let handle = row()
            .id(id)
            .absolute()
            .justify_center()
            .cursor_pointer()
            .occlude()
            // The scrollbar beside it ends where the arrow begins.
            .child(
                gpui::canvas(
                    |bounds, _, _| crate::ui::scrollbar::cover(bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_click(cx.listener(move |v, _, _, cx| toggle(v, cx)));
        // A line of no size where the panel begins; only the handle takes room, over it.
        let edge = div().relative().flex_none();
        if stacked {
            edge.w_full().h_0().child(
                handle
                    .bottom_0()
                    .left(relative(0.5))
                    .w(zpx(48.))
                    .h(zpx(16.))
                    .rounded_t(zpx(6.))
                    .bg(rgb(ink::panel()))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .child(icon(mark, ink::text())),
            )
        } else {
            edge.h_full().w_0().child(
                handle
                    .right_0()
                    .bottom(zpx(16.))
                    // Beside a panel it also covers the whole divider: anything left of it
                    // would show as a dark line between the tab and the panel.
                    .w(zpx(if beside { 21. } else { 19. }))
                    .h(zpx(72.))
                    .pr(zpx(if beside { 5. } else { 3. }))
                    // The painted shape follows the pointer only if the view is redrawn.
                    .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                    .child(side_tab())
                    .child(icon(mark, ink::text())),
            )
        }
    }

    /// The diff at the side of the terminal, growing into place or shrinking away.
    fn sliding_diff(&self, width: f32, height: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let diff = &self.terminals.diff;
        // The panel keeps its width throughout, so its text does not wrap anew each frame.
        let room = div().flex().flex_none().overflow_hidden().child(
            self.terminal_diff_panel(width, height, cx)
                .flex_none()
                .w(px(width)),
        );
        if !diff.sliding {
            return room.into_any_element();
        }
        let open = diff.open;
        room.with_animation(
            ("diff-slide", diff.slides),
            Animation::new(crate::ui::terminal_diff::SLIDE).with_easing(ease_in_out),
            move |room, done| room.w(px(width * if open { done } else { 1. - done })),
        )
        .into_any_element()
    }

    /// The panel under the code: one tab and its screen.
    pub(in crate::ui) fn terminal_dock(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.terminals.docked || self.terminals.shown {
            return None;
        }
        let tab = self.terminals.current_tab()?;
        let id = self.terminals.session_of(tab.id)?;
        let session = self.terminals.sessions.get(id)?;
        let named = session.tab_name(tab.id).unwrap_or("Terminal");
        let title = format!("{} · {named}", session.name);
        let tool = |id: &'static str, mark| {
            row()
                .id(id)
                .justify_center()
                .size(zpx(24.))
                .rounded(zpx(4.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::hover_strong())))
                .child(icon(mark, ink::muted()))
        };
        let header = row()
            .flex_none()
            .bg(rgb(ink::panel()))
            .h(zpx(28.))
            .child(
                row()
                    .flex_none()
                    .pl(zpx(8.))
                    .child(mark_icon(tab.id, self.tab_mark(tab.id))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .px(zpx(8.))
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(title),
            )
            .child(
                row()
                    .flex_none()
                    .px(zpx(8.))
                    .gap(zpx(4.))
                    .child(
                        tool("dock-full", Icon::Up).on_click(cx.listener(move |v, _, w, cx| {
                            v.terminals.docked = false;
                            v.open_terminal(id, w, cx);
                            v.select_tab(tab.id, w, cx);
                        })),
                    )
                    .child(
                        tool("dock-close", Icon::Close)
                            .on_click(cx.listener(|v, _, w, cx| v.close_dock(w, cx))),
                    ),
            );
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_none()
                .h(px(self.terminals.dock_height))
                .min_h_0()
                .border_t_1()
                .border_color(rgb(ink::line()))
                .child(header)
                .children(self.terminal_banners(tab, cx))
                .child(self.terminal_screen(window, cx))
                .child(self.dock_grip("dock-grip", cx)),
        )
    }

    pub(in crate::ui) fn terminal_view(
        &self,
        available: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let session = self
            .terminals
            .selected
            .and_then(|id| self.terminals.sessions.get(id));
        div().flex().flex_col().flex_1().min_w_0().min_h_0().child({
            let stacked = available < zf(640.);
            let width = self.layout.diff_width(available);
            let open = self.terminals.diff.open;
            // Still there while it slides out.
            let beside = !stacked && (open || self.terminals.diff.sliding);
            let height = f32::from(window.viewport_size().height);
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .when(stacked, |el| el.flex_col())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .children(
                            session
                                .map(|s| self.terminal_banners(s.active_tab(), cx))
                                .unwrap_or_default(),
                        )
                        .child(self.terminal_screen(window, cx)),
                )
                // Before the handle, which covers the divider's line where they meet.
                .when(beside, |el| el.child(self.divider(Divider::Diff, cx)))
                .child(self.side_handle(
                    "toggle-diff",
                    open,
                    beside,
                    stacked,
                    Self::toggle_diff,
                    cx,
                ))
                .when(beside, |el| el.child(self.sliding_diff(width, height, cx)))
                .when(open && stacked, |el| {
                    el.child(
                        // Stacked, the panel has about half the height.
                        self.terminal_diff_panel(available, height / 2., cx)
                            .flex_1()
                            .border_t_1()
                            .border_color(rgb(ink::line())),
                    )
                })
        })
    }
}

/// The outline of the handle beside a panel: it leaves the edge on its right in one curve,
/// runs straight and returns in another.
fn side_tab() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let hovered = bounds.contains(&window.mouse_position());
            let (width, height) = (bounds.size.width, bounds.size.height);
            let at = |x: Pixels, y: Pixels| bounds.origin + point(x, y);
            // `far` is where the divider's line runs; the fill goes on to the right edge.
            let (near, far, bend) = (zpx(0.5), zpx(18.5), zpx(18.));
            let outline = |path: &mut PathBuilder| {
                path.move_to(at(far, px(0.)));
                path.cubic_bezier_to(at(near, bend), at(far, bend / 2.), at(near, bend / 2.));
                path.line_to(at(near, height - bend));
                path.cubic_bezier_to(
                    at(far, height),
                    at(near, height - bend / 2.),
                    at(far, height - bend / 2.),
                );
            };
            let mut body = PathBuilder::fill();
            outline(&mut body);
            body.line_to(at(width, height));
            body.line_to(at(width, px(0.)));
            body.close();
            if let Ok(body) = body.build() {
                window.paint_path(body, rgb(ink::panel()));
            }
            if hovered {
                glow(at(zpx(9.5), height / 2.), window);
            }
            let mut line = PathBuilder::stroke(zpx(1.));
            outline(&mut line);
            if let Ok(line) = line.build() {
                window.paint_path(line, rgb(ink::line()));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The handle's highlight: brightest at `centre` and gone before the outline. GPUI paints
/// no radial gradient, so faint ellipses of shrinking size are laid one over another.
fn glow(centre: Point<Pixels>, window: &mut Window) {
    const LAYERS: u8 = 14;
    let mut color = rgb(ink::selected());
    color.a = 0.13;
    for layer in 0..LAYERS {
        let size = f32::from(LAYERS - layer) / f32::from(LAYERS);
        let (rx, ry) = (zpx(9. * size), zpx(32. * size));
        // How far a Bézier's controls reach to trace a quarter of an ellipse.
        let (kx, ky) = (rx * 0.552, ry * 0.552);
        let at = |x: Pixels, y: Pixels| centre + point(x, y);
        let mut ellipse = PathBuilder::fill();
        ellipse.move_to(at(rx, px(0.)));
        ellipse.cubic_bezier_to(at(px(0.), ry), at(rx, ky), at(kx, ry));
        ellipse.cubic_bezier_to(at(-rx, px(0.)), at(-kx, ry), at(-rx, ky));
        ellipse.cubic_bezier_to(at(px(0.), -ry), at(-rx, -ky), at(-kx, -ry));
        ellipse.cubic_bezier_to(at(rx, px(0.)), at(kx, -ry), at(rx, -ky));
        ellipse.close();
        if let Ok(ellipse) = ellipse.build() {
            window.paint_path(ellipse, color);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use gpui::{Bounds, Pixels};
    use pr00fview_core::domain::agent::{Activity, Agent};

    struct Narrow(std::rc::Rc<std::cell::RefCell<Vec<Bounds<Pixels>>>>);

    impl gpui::Render for Narrow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let seen = self.0.clone();
            let agent = Presence {
                agent: Agent::ClaudeCode,
                activity: Some(Activity::AwaitingReply),
            };
            let button = || div().flex_none().size(px(22.));
            let contents = row()
                .flex_1()
                .min_w_0()
                .gap(zpx(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child("feat/a-long-title"),
                )
                .child(button())
                .child(button())
                .on_children_prepainted(move |bounds, _, _| *seen.borrow_mut() = bounds);
            row().w(zpx(windows::MIN_WINDOW)).child(
                terminal_tab(
                    1,
                    0,
                    true,
                    Some(Role::Orchestrator),
                    TabMark::of(Some(agent)),
                )
                .child(contents),
            )
        }
    }

    #[test]
    fn the_buttons_of_a_narrow_tab_stay_inside_it() {
        let seen = std::rc::Rc::<std::cell::RefCell<Vec<_>>>::default();
        let drawn = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| Narrow(drawn)));
            cx.spawn(async move |cx| {
                open.await.expect("window");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let seen = seen.borrow();
        let end = seen.last().expect("buttons").right();
        assert!(end <= px(windows::MIN_WINDOW), "{seen:?}");
        assert!(seen[0].size.width > px(0.), "{seen:?}");
    }
}
