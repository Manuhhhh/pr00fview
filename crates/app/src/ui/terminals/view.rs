//! The visible terminal: its header, tabs, state and screen, with the diff beside it.
use super::Renaming;
use super::{
    list::{activity_color, activity_text},
    *,
};
use crate::ui::theme::ink;
use crate::ui::windows::{self, WindowRef};
use gpui::relative;
use pr00fview_core::{
    domain::terminal::Session,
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
        Fault::Service(why) => why.clone(),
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
    fn terminal_banners(&self, session: &Session, cx: &mut Context<Self>) -> Vec<Div> {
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
        let tab = session.active_tab();
        let (text, color) = match tab.state {
            TabState::Live => return banners,
            TabState::Starting => {
                banners.push(banner(
                    tr("Abriendo la shell…", "Starting the shell…").into(),
                    ink::muted(),
                ));
                return banners;
            }
            TabState::Ended(Some(code)) => (
                localize!(
                    "La shell terminó (código {}).",
                    "The shell ended (code {}).",
                    code
                ),
                ink::muted(),
            ),
            TabState::Ended(None) => (
                tr("La shell terminó.", "The shell ended.").into(),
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
                    tr("Abrir shell nueva", "Open a new shell").into(),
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
        self.terminals.closing?;
        let answers = self.close_answers();
        // Without «Don't show again» the question is about an agent in progress.
        let about_agent = !answers.contains(&CloseAnswer::DontAskAgain);
        let tabs = self.terminals.closing_tabs.len();
        let title = match tabs {
            0 => tr("¿Cerrar este workspace?", "Close this workspace?"),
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
        let buttons: Vec<_> = answers
            .iter()
            .enumerate()
            .map(|(place, &answer)| {
                let (id, label) = match answer {
                    CloseAnswer::Cancel => ("close-terminal-cancel", tr("Cancelar", "Cancel")),
                    CloseAnswer::DontAskAgain => (
                        "close-terminal-always",
                        tr("No mostrar de nuevo", "Don't show again"),
                    ),
                    CloseAnswer::Accept => ("close-terminal-accept", tr("Aceptar", "Accept")),
                };
                modal_button(id, label, self.modal_choice == place)
                    .on_click(cx.listener(move |v, _, _, cx| v.answer_close(answer, cx)))
            })
            .collect();
        Some(modal_box(
            "close-terminal-modal",
            title,
            body.into(),
            buttons,
        ))
    }

    /// The tabs of the selected terminal, shown over the code and over the terminal.
    pub(in crate::ui) fn terminal_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let session = self
            .terminals
            .selected
            .and_then(|id| self.terminals.sessions.get(id))?;
        let active = session.active_tab().id;
        let mut strip = windows::strip("terminal-tabs", &self.windows.tabs_scroll);
        for (place, tab) in session.tabs.iter().enumerate() {
            let id = tab.id;
            let pinned = self.pinned(&WindowRef::Tab(id));
            strip = strip.child(
                windows::window_tab(
                    ("terminal-tab", id as usize),
                    place,
                    self.terminals.shown && id == active,
                )
                .flex_initial()
                .w(zpx(windows::TAB_WINDOW))
                .min_w(zpx(windows::MIN_WINDOW))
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
                        .w(zpx(120.))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(self.terminals.rename.clone())
                        .into_any_element()
                } else {
                    let name = session.tab_name(id).map(str::to_string);
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(name.unwrap_or_else(|| "Terminal".into()))
                        .into_any_element()
                })
                .children(self.terminals.agents.get(&id).map(|a| {
                    row()
                        .gap(zpx(4.))
                        .text_size(zpx(11.))
                        .child(div().text_color(rgb(ink::muted())).child(a.agent.name()))
                        .child(
                            div()
                                .text_color(rgb(activity_color(a.activity)))
                                .child(activity_text(a.activity)),
                        )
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
                        cx.listener(|v, _, w, cx| {
                            if let Some(session) = v.terminals.selected {
                                v.open_terminal(session, w, cx);
                                v.open_tab(w, cx);
                            }
                        }),
                    ),
                )),
        )
    }

    /// The arrow that shows and hides the diff: it sticks out of the diff's near edge, or
    /// of the window's where the diff would be.
    fn diff_handle(&self, open: bool, stacked: bool, cx: &mut Context<Self>) -> Div {
        let mark = match (stacked, open) {
            (false, true) => Icon::Next,
            (false, false) => Icon::Previous,
            (true, true) => Icon::Down,
            (true, false) => Icon::Up,
        };
        let handle = row()
            .id("toggle-diff")
            .absolute()
            .justify_center()
            .bg(rgb(ink::panel()))
            .border_1()
            .border_color(rgb(ink::line()))
            .cursor_pointer()
            .occlude()
            .hover(|s| s.bg(rgb(ink::selected())))
            .on_click(cx.listener(|v, _, _, cx| v.toggle_diff(cx)))
            .child(icon(mark, ink::text()));
        // A line of no size where the diff begins; only the handle takes room, over it.
        let edge = div().relative().flex_none();
        if stacked {
            edge.w_full().h_0().child(
                handle
                    .bottom_0()
                    .left(relative(0.5))
                    .w(zpx(48.))
                    .h(zpx(16.))
                    .rounded_t(zpx(6.)),
            )
        } else {
            edge.h_full().w_0().child(
                handle
                    .right_0()
                    .top(relative(0.5))
                    .w(zpx(16.))
                    .h(zpx(48.))
                    .rounded_l(zpx(6.)),
            )
        }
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
                                .map(|s| self.terminal_banners(s, cx))
                                .unwrap_or_default(),
                        )
                        .child(self.terminal_screen(window, cx)),
                )
                .child(self.diff_handle(open, stacked, cx))
                .when(open && !stacked, |el| {
                    el.child(self.divider(Divider::Diff, cx)).child(
                        self.terminal_diff_panel(width, height, cx)
                            .flex_none()
                            .w(px(width)),
                    )
                })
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
