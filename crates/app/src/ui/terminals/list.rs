//! The block of terminals under the sidebar.
use super::Renaming;
use super::*;
use crate::ui::theme::ink;
use gpui::MouseButton;
use pr00fview_core::domain::terminal::Session;

/// What a row says about its processes, when there is something to say.
fn row_state(session: &Session) -> Option<&'static str> {
    if session
        .tabs
        .iter()
        .all(|t| matches!(t.state, TabState::Ended(_)))
    {
        return Some(tr("Finalizada", "Ended"));
    }
    (session.active_tab().state == TabState::Interrupted).then(|| tr("Interrumpida", "Interrupted"))
}

/// What an agent said, or that it said nothing.
pub(super) fn activity_text(activity: Option<Activity>) -> &'static str {
    match activity {
        Some(Activity::Working) => tr("Trabajando", "Working"),
        Some(Activity::AwaitingReply) => tr("Espera respuesta", "Awaiting reply"),
        Some(Activity::Done) => tr("Listo", "Done"),
        Some(Activity::Error) => tr("Error", "Error"),
        None => tr("Sin estado", "No status"),
    }
}

pub(super) fn activity_color(activity: Option<Activity>) -> u32 {
    match activity {
        Some(Activity::AwaitingReply) => ink::amber(),
        Some(Activity::Error) => ink::red(),
        Some(Activity::Done) => ink::green(),
        Some(Activity::Working) => ink::white(),
        None => ink::muted(),
    }
}

impl ReviewView {
    pub(in crate::ui) fn terminal_block(&self, cx: &mut Context<Self>) -> Div {
        let terminals = &self.terminals;
        let collapsed = terminals.collapsed;
        let header = row()
            .flex_none()
            .h(zpx(32.))
            .px(zpx(12.))
            .gap(zpx(6.))
            .child(
                row()
                    .id("toggle-terminals")
                    .flex_1()
                    .min_w_0()
                    .gap(zpx(6.))
                    .cursor_pointer()
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.terminals.collapsed = !v.terminals.collapsed;
                        cx.notify();
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if collapsed { "›" } else { "⌄" })
                    .child(localize!(
                        "Terminales  {}",
                        "Terminals  {}",
                        terminals.sessions.len()
                    )),
            )
            .child(
                plus_button("new-terminal", tr("Nueva terminal", "New terminal")).on_click(
                    cx.listener(|v, _, window, cx| {
                        v.new_terminal(window, cx);
                    }),
                ),
            );
        let block = div()
            .flex_none()
            .flex()
            .flex_col()
            .when(!collapsed, |el| el.h(px(terminals.height)))
            .child(
                div()
                    .id("resize-terminals")
                    .h(zpx(5.))
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(ink::line()))
                    .cursor(gpui::CursorStyle::ResizeUpDown)
                    .hover(|s| s.bg(rgb(ink::muted())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, e: &gpui::MouseDownEvent, _, cx| {
                            v.terminals.grabbed = Some((e.position.y.into(), v.terminals.height));
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(header)
            .children(self.terminal_service_notice());
        if collapsed {
            return block;
        }
        let query = terminals.query(cx).to_string();
        let mut rows = Vec::new();
        for session in terminals.sessions.matching(&query) {
            rows.push(self.terminal_row(session, cx));
        }
        let focus = terminals.filter.focus_handle(cx);
        block
            .child(
                row()
                    .id("terminal-filter")
                    .flex_none()
                    .mx(zpx(10.))
                    .mb(zpx(6.))
                    .px(zpx(8.))
                    .h(zpx(26.))
                    .bg(rgb(ink::page()))
                    .rounded(zpx(4.))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(terminals.filter.clone())
                            .when(query.is_empty(), |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .text_color(rgb(ink::muted()))
                                        .child(tr("Buscar por nombre…", "Search by name…")),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .id("terminal-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&terminals.scroll)
                    .children(rows),
            )
    }

    fn terminal_row(&self, session: &Session, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let id = session.id;
        let selected = self.terminals.selected == Some(id);
        let folder = session
            .cwd
            .file_name()
            .unwrap_or(session.cwd.as_os_str())
            .to_string_lossy()
            .into_owned();
        let agent = self.terminals.session_agent(session);
        let (state, color) = match agent {
            Some(agent) => (
                Some(activity_text(agent.activity)),
                activity_color(agent.activity),
            ),
            None => (row_state(session), ink::muted()),
        };
        // A request from a terminal that is not on screen stands out where it is.
        let attention = !(selected && self.terminals.shown)
            && agent.is_some_and(|a| a.activity.is_some_and(Activity::needs_attention));
        let edge = if attention {
            color
        } else if selected {
            ink::white()
        } else {
            ink::panel()
        };
        div()
            .id(("terminal", id as usize))
            .px(zpx(12.))
            .py(zpx(3.))
            .border_l_2()
            .border_color(rgb(edge))
            .when(selected, |el| el.bg(rgb(ink::selected())))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::hover())))
            .on_click(cx.listener(move |v, e: &gpui::ClickEvent, window, cx| {
                v.open_terminal(id, window, cx);
                if e.click_count() == 2 {
                    v.rename_terminal(id, window, cx);
                }
            }))
            .child(if self.terminals.renaming == Some(Renaming::Session(id)) {
                // A click places the cursor; it must not reach the row and move the focus.
                div()
                    .id("rename-input")
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(self.terminals.rename.clone())
            } else {
                row()
                    .id("terminal-name")
                    .gap(zpx(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(session.name.clone()),
                    )
                    .children(agent.map(|a| {
                        div()
                            .flex_none()
                            .text_size(zpx(11.))
                            .text_color(rgb(ink::muted()))
                            .child(a.agent.name())
                    }))
                    .when(selected, |el| {
                        el.child(
                            small_button("rename-terminal", tr("Renombrar", "Rename").into(), true)
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    cx.stop_propagation();
                                    v.rename_terminal(id, window, cx);
                                })),
                        )
                    })
                    .child(
                        row()
                            .id(("close-row", id as usize))
                            .flex_none()
                            .h(zpx(22.))
                            .min_w(zpx(22.))
                            .justify_center()
                            .rounded(zpx(4.))
                            .hover(|s| s.bg(rgb(ink::hover_strong())))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.request_close_terminal(id, cx);
                            }))
                            .child(icon(Icon::Close, ink::muted())),
                    )
            })
            .child(
                row()
                    .gap(zpx(4.))
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::muted()))
                    .child(div().min_w_0().truncate().child(folder))
                    .children(state.map(|state| {
                        div()
                            .flex_none()
                            .text_color(rgb(color))
                            .child(format!("· {state}"))
                    })),
            )
    }
}
