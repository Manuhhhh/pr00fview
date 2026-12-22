//! The block of terminals under the sidebar.
use super::*;
use gpui::MouseButton;
use proofview_core::domain::terminal::Session;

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

impl ReviewView {
    pub(in crate::ui) fn terminal_block(&self, cx: &mut Context<Self>) -> Div {
        let terminals = &self.terminals;
        let collapsed = terminals.collapsed;
        let header = row()
            .flex_none()
            .h(px(32.))
            .px(px(12.))
            .gap(px(6.))
            .child(
                row()
                    .id("toggle-terminals")
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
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
                        if !v.terminals.shown {
                            v.terminals.return_focus = window.focused(cx);
                        }
                        let id = v.add_terminal(cx);
                        v.open_terminal(id, window, cx);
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
                    .h(px(5.))
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .cursor(gpui::CursorStyle::ResizeUpDown)
                    .hover(|s| s.bg(rgb(MUTED)))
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
                    .mx(px(10.))
                    .mb(px(6.))
                    .px(px(8.))
                    .h(px(26.))
                    .bg(rgb(PAGE))
                    .rounded(px(4.))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, w, _| w.focus(&focus))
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
                                        .text_color(rgb(MUTED))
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
        let detail = match row_state(session) {
            Some(state) => format!("{folder} · {state}"),
            None => folder,
        };
        div()
            .id(("terminal", id as usize))
            .px(px(12.))
            .py(px(3.))
            .border_l_2()
            .border_color(rgb(if selected { WHITE } else { PANEL }))
            .when(selected, |el| el.bg(rgb(SELECTED)))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(0x303030)))
            .on_click(cx.listener(move |v, _, window, cx| v.open_terminal(id, window, cx)))
            .child(if self.terminals.renaming == Some(id) {
                // A click places the cursor; it must not reach the row and move the focus.
                div()
                    .id("rename-input")
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(self.terminals.rename.clone())
            } else {
                row()
                    .id("terminal-name")
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(session.name.clone()),
                    )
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
                            .h(px(22.))
                            .min_w(px(22.))
                            .justify_center()
                            .rounded(px(4.))
                            .hover(|s| s.bg(rgb(0x404040)))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.request_close_terminal(id, cx);
                            }))
                            .child(icon(Icon::Close, MUTED)),
                    )
            })
            .child(
                div()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(detail),
            )
    }
}
