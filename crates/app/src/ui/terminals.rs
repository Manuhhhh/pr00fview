//! The terminal block under the sidebar and the terminal view. Sessions are
//! simulated for now: they keep what is typed and run nothing. The controller
//! outlives project changes, unlike the `Navigator`.
use super::*;
use gpui::{MouseButton, ScrollHandle};
use proofview_core::domain::terminal::{Session, Sessions};

const MIN_HEIGHT: f32 = 90.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum KeyTarget {
    Terminal,
    Filter,
    Rename,
    Elsewhere,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TerminalKey {
    /// Input for the visible session: nothing else may see it.
    Send,
    Open,
    Commit,
    Cancel,
    Move(isize),
    /// Text for the focused input: the review shortcuts must not see it.
    Type,
    /// Not the terminals' key.
    Pass,
}

pub(super) fn route_terminal_key(target: KeyTarget, key: &str, modified: bool) -> TerminalKey {
    match (target, key) {
        (KeyTarget::Elsewhere, _) => TerminalKey::Pass,
        (KeyTarget::Terminal, _) => TerminalKey::Send,
        (_, "escape") if !modified => TerminalKey::Cancel,
        (KeyTarget::Filter, "enter") if !modified => TerminalKey::Open,
        (KeyTarget::Rename, "enter") if !modified => TerminalKey::Commit,
        (KeyTarget::Filter, "up") if !modified => TerminalKey::Move(-1),
        (KeyTarget::Filter, "down") if !modified => TerminalKey::Move(1),
        _ => TerminalKey::Type,
    }
}

pub(super) struct Terminals {
    pub(super) sessions: Sessions,
    pub(super) diff: terminal_diff::DiffPanel,
    pub(super) selected: Option<u64>,
    /// The terminal replaces the editor and the review panel.
    pub(super) shown: bool,
    /// What had the keyboard before the terminal view opened.
    return_focus: Option<FocusHandle>,
    pub(super) focus: FocusHandle,
    pub(super) filter: Entity<Editor>,
    rename: Entity<Editor>,
    renaming: Option<u64>,
    /// What each simulated tab has received, by tab id.
    pub(super) received: HashMap<u64, String>,
    collapsed: bool,
    scroll: ScrollHandle,
    pub(super) height: f32,
    /// Pointer height and block height when the separator was grabbed.
    pub(super) grabbed: Option<(f32, f32)>,
}

impl Terminals {
    pub(super) fn new(cx: &mut Context<ReviewView>) -> Self {
        let filter = cx.new(Editor::search_input);
        cx.subscribe(&filter, |_, _, _: &editor::TextChanged, cx| cx.notify())
            .detach();
        let rename = cx.new(Editor::search_input);
        cx.subscribe(&rename, |_, _, _: &editor::TextChanged, cx| cx.notify())
            .detach();
        Self {
            sessions: Sessions::default(),
            diff: Default::default(),
            selected: None,
            shown: false,
            return_focus: None,
            focus: cx.focus_handle(),
            filter,
            rename,
            renaming: None,
            received: HashMap::new(),
            collapsed: false,
            scroll: ScrollHandle::new(),
            height: 220.,
            grabbed: None,
        }
    }

    fn query<'a>(&self, cx: &'a App) -> &'a str {
        self.filter.read(cx).text()
    }

    fn target(&self, window: &Window, cx: &App) -> KeyTarget {
        if self.shown && self.focus.is_focused(window) {
            KeyTarget::Terminal
        } else if self.filter.focus_handle(cx).is_focused(window) {
            KeyTarget::Filter
        } else if self.rename.focus_handle(cx).is_focused(window) {
            KeyTarget::Rename
        } else {
            KeyTarget::Elsewhere
        }
    }

    pub(super) fn captures(&self, window: &Window, cx: &App) -> bool {
        self.target(window, cx) != KeyTarget::Elsewhere
    }

    pub(super) fn drag_to(&mut self, y: f32, window_height: f32) {
        if let Some((from, height)) = self.grabbed {
            self.height =
                (height + from - y).clamp(MIN_HEIGHT, (window_height - 200.).max(MIN_HEIGHT));
        }
    }
}

impl ReviewView {
    /// A new session starts in the open project, or in the home folder without one.
    fn new_session_folder(&self) -> PathBuf {
        self.root
            .clone()
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    pub(super) fn add_terminal(&mut self, cx: &mut Context<Self>) -> u64 {
        let id = self.terminals.sessions.create(&self.new_session_folder());
        // A filter that hides the new row is dropped.
        if !self
            .terminals
            .sessions
            .matching(self.terminals.query(cx))
            .any(|s| s.id == id)
        {
            self.terminals
                .filter
                .update(cx, |input, cx| input.clear_query(cx));
        }
        self.terminals.collapsed = false;
        self.show_terminal(id, cx);
        self.reveal_terminal(cx);
        id
    }

    /// Shows one session. The editor, its draft and the layout stay as they are.
    pub(super) fn show_terminal(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.terminals.sessions.get(id).is_none() {
            return;
        }
        self.terminals.selected = Some(id);
        self.terminals.shown = true;
        self.load_terminal_diff(cx);
        cx.notify();
    }

    fn open_terminal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.terminals.shown {
            self.terminals.return_focus = window.focused(cx);
        }
        self.show_terminal(id, cx);
        window.focus(&self.terminals.focus);
        // In a narrow window the sidebar covers the terminal.
        if window.viewport_size().width < px(620.) {
            self.nav.close_panel();
        }
    }

    /// Back to the code, for a file opened from the sidebar or the picker.
    pub(super) fn leave_terminal(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.terminals.shown) {
            self.refocus = true;
            cx.notify();
        }
    }

    fn back_to_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.terminals.shown = false;
        match self.terminals.return_focus.take() {
            Some(focus) => window.focus(&focus),
            None => window.focus(&self.focus),
        }
        cx.notify();
    }

    fn reveal_terminal(&self, cx: &App) {
        let query = self.terminals.query(cx);
        if let Some(row) = self
            .terminals
            .sessions
            .matching(query)
            .position(|s| Some(s.id) == self.terminals.selected)
        {
            self.terminals.scroll.scroll_to_item(row);
        }
    }

    fn rename_terminal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.terminals.sessions.get(id).map(|s| s.name.clone()) else {
            return;
        };
        self.terminals.renaming = Some(id);
        self.terminals.rename.update(cx, |input, cx| {
            input.clear_query(cx);
            input.type_text(&name, cx);
        });
        window.focus(&self.terminals.rename.focus_handle(cx));
        cx.notify();
    }

    /// The visible terminal takes the keyboard back; otherwise the review does.
    fn focus_after_list_input(&self, window: &mut Window) {
        window.focus(if self.terminals.shown {
            &self.terminals.focus
        } else {
            &self.focus
        });
    }

    fn open_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.terminals.selected {
            self.terminals.sessions.open_tab(id);
            window.focus(&self.terminals.focus);
            cx.notify();
        }
    }

    fn select_tab(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.terminals.selected {
            self.terminals.sessions.select_tab(id, tab);
            window.focus(&self.terminals.focus);
            cx.notify();
        }
    }

    pub(super) fn close_tab(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some(id) = self.terminals.selected
            && self.terminals.sessions.close_tab(id, tab)
        {
            self.terminals.received.remove(&tab);
            cx.notify();
        }
    }

    /// The tabs of the visible session, as a browser shows them.
    fn terminal_tabs(&self, session: &Session, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let active = session.active_tab().id;
        let closable = session.tabs.len() > 1;
        let mut strip = row()
            .id("terminal-tabs")
            .flex_none()
            .h(px(32.))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(LINE))
            .overflow_x_scroll();
        for tab in &session.tabs {
            let id = tab.id;
            strip = strip.child(
                row()
                    .id(("terminal-tab", id as usize))
                    .flex_none()
                    .h_full()
                    .px(px(12.))
                    .gap(px(8.))
                    .border_r_1()
                    .border_color(rgb(LINE))
                    .cursor_pointer()
                    .when(id == active, |el| el.bg(rgb(PAGE)).text_color(rgb(WHITE)))
                    .when(id != active, |el| {
                        el.text_color(rgb(MUTED)).hover(|s| s.bg(rgb(SELECTED)))
                    })
                    .on_click(cx.listener(move |v, _, w, cx| v.select_tab(id, w, cx)))
                    .child(localize!("Terminal {}", "Terminal {}", tab.number))
                    .when(closable, |el| {
                        el.child(
                            row()
                                .id(("close-tab", id as usize))
                                .size(px(18.))
                                .justify_center()
                                .rounded(px(4.))
                                .hover(|s| s.bg(rgb(0x404040)))
                                .on_click(cx.listener(move |v, _, w, cx| {
                                    cx.stop_propagation();
                                    v.close_tab(id, cx);
                                    w.focus(&v.terminals.focus);
                                }))
                                .child(icon(Icon::Close, MUTED)),
                        )
                    }),
            );
        }
        strip.child(
            row()
                .id("new-tab")
                .flex_none()
                .h_full()
                .px(px(12.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(SELECTED)))
                .on_click(cx.listener(|v, _, w, cx| v.open_tab(w, cx)))
                .child("+"),
        )
    }

    /// Returns true when the key was the terminals' and nothing else may act on it.
    pub(super) fn terminal_key(
        &mut self,
        event: &gpui::KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let key = &event.keystroke;
        let target = self.terminals.target(window, cx);
        match route_terminal_key(target, &key.key, key.modifiers.modified()) {
            TerminalKey::Pass => return None,
            TerminalKey::Type => return Some(false),
            TerminalKey::Send => {
                if let Some(tab) = self
                    .terminals
                    .selected
                    .and_then(|id| self.terminals.sessions.get(id))
                    .map(|s| s.active_tab().id)
                {
                    let typed = self.terminals.received.entry(tab).or_default();
                    match &key.key_char {
                        Some(text) if !key.modifiers.control => typed.push_str(text),
                        _ => typed.push_str(&format!("‹{key}›")),
                    }
                }
            }
            TerminalKey::Move(step) => {
                let query = self.terminals.query(cx);
                self.terminals.selected =
                    self.terminals
                        .sessions
                        .neighbor(query, self.terminals.selected, step);
                if self.terminals.shown
                    && let Some(id) = self.terminals.selected
                {
                    self.show_terminal(id, cx);
                }
                self.reveal_terminal(cx);
            }
            TerminalKey::Open => {
                // The selection counts only while the filter shows it.
                let query = self.terminals.query(cx);
                if let Some(id) =
                    self.terminals
                        .sessions
                        .neighbor(query, self.terminals.selected, 0)
                {
                    self.open_terminal(id, window, cx);
                }
            }
            TerminalKey::Commit => {
                let name = self.terminals.rename.read(cx).text().to_string();
                if let Some(id) = self.terminals.renaming.take() {
                    self.terminals.sessions.rename(id, &name);
                }
                self.focus_after_list_input(window);
            }
            TerminalKey::Cancel => {
                if target == KeyTarget::Filter {
                    self.terminals
                        .filter
                        .update(cx, |input, cx| input.clear_query(cx));
                }
                self.terminals.renaming = None;
                self.focus_after_list_input(window);
            }
        }
        cx.notify();
        Some(true)
    }

    pub(super) fn terminal_block(&self, cx: &mut Context<Self>) -> Div {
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
                small_button("new-terminal", "+".into(), true).on_click(cx.listener(
                    |v, _, window, cx| {
                        if !v.terminals.shown {
                            v.terminals.return_focus = window.focused(cx);
                        }
                        let id = v.add_terminal(cx);
                        v.open_terminal(id, window, cx);
                    },
                )),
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
            .child(header);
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
            })
            .child(
                div()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(folder),
            )
    }

    pub(super) fn terminal_view(&self, available: f32, cx: &mut Context<Self>) -> Div {
        let session = self
            .terminals
            .selected
            .and_then(|id| self.terminals.sessions.get(id));
        let (name, cwd) = session.map_or_else(Default::default, |s| {
            (s.name.clone(), s.cwd.display().to_string())
        });
        let received = session
            .and_then(|s| self.terminals.received.get(&s.active_tab().id))
            .cloned()
            .unwrap_or_default();
        let focus = self.terminals.focus.clone();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                row()
                    .flex_none()
                    .h(px(44.))
                    .px(px(12.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(MUTED))
                            .child(cwd),
                    )
                    .child(
                        small_button(
                            "toggle-diff",
                            if self.terminals.diff.open {
                                tr("Ocultar diff", "Hide diff")
                            } else {
                                tr("Ver diff", "Show diff")
                            }
                            .into(),
                            true,
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.terminals.diff.open = !v.terminals.diff.open;
                            v.load_terminal_diff(cx);
                            cx.notify();
                        })),
                    )
                    .when(self.terminals.diff.open, |el| {
                        el.child(
                            small_button("refresh-diff", tr("Actualizar", "Refresh").into(), true)
                                .on_click(cx.listener(|v, _, _, cx| v.load_terminal_diff(cx))),
                        )
                    })
                    .child(
                        small_button(
                            "back-to-code",
                            tr("Volver al código", "Back to code").into(),
                            true,
                        )
                        .on_click(cx.listener(|v, _, w, cx| v.back_to_code(w, cx))),
                    ),
            )
            .child({
                let stacked = available < 640.;
                let width = self.layout.diff_width(available);
                let open = self.terminals.diff.open;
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
                            .children(session.map(|s| self.terminal_tabs(s, cx)))
                            .child(
                                div()
                                    .id("terminal-screen")
                                    .track_focus(&self.terminals.focus)
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .p(px(12.))
                                    .font_family(self.mono)
                                    .on_mouse_down(MouseButton::Left, move |_, w, _| {
                                        w.focus(&focus)
                                    })
                                    .child(div().text_color(rgb(MUTED)).child(tr(
                                        "Sesión simulada: todavía no ejecuta nada.",
                                        "Simulated session: nothing runs yet.",
                                    )))
                                    .child(received),
                            ),
                    )
                    .when(open && !stacked, |el| {
                        el.child(self.divider(Divider::Diff, cx))
                            .child(self.terminal_diff_panel(cx).flex_none().w(px(width)))
                    })
                    .when(open && stacked, |el| {
                        el.child(
                            self.terminal_diff_panel(cx)
                                .flex_1()
                                .border_t_1()
                                .border_color(rgb(LINE)),
                        )
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_focused_terminal_takes_every_key_and_the_review_takes_none() {
        for (key, modified) in [
            ("c", true),
            ("escape", false),
            ("tab", false),
            ("up", false),
            ("s", true),
            ("1", false),
        ] {
            assert_eq!(
                route_terminal_key(KeyTarget::Terminal, key, modified),
                TerminalKey::Send
            );
        }
    }

    #[test]
    fn the_list_inputs_keep_their_keys_to_themselves() {
        use KeyTarget::{Elsewhere, Filter, Rename};
        assert_eq!(route_terminal_key(Filter, "c", false), TerminalKey::Type);
        assert_eq!(
            route_terminal_key(Filter, "space", false),
            TerminalKey::Type
        );
        assert_eq!(
            route_terminal_key(Filter, "down", false),
            TerminalKey::Move(1)
        );
        assert_eq!(
            route_terminal_key(Filter, "enter", false),
            TerminalKey::Open
        );
        assert_eq!(
            route_terminal_key(Rename, "enter", false),
            TerminalKey::Commit
        );
        assert_eq!(route_terminal_key(Rename, "up", false), TerminalKey::Type);
        assert_eq!(
            route_terminal_key(Rename, "escape", false),
            TerminalKey::Cancel
        );
        assert_eq!(route_terminal_key(Elsewhere, "c", false), TerminalKey::Pass);
    }
}
