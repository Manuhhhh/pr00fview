//! The block of terminals under the sidebar, and their initials when it is closed.
use super::Renaming;
use super::*;
use crate::ui::new_terminal::Plus;
use crate::ui::theme::ink;
use gpui::{Animation, AnimationExt as _, MouseButton};
use pr00fview_core::domain::{
    agent::Presence,
    terminal::Session,
    terminal_overview::{Tally, tallies, worker_state},
};
use std::{collections::BTreeMap, time::Duration};

/// What the row of each orchestrator says of its workers: every count there is, and whether
/// it is the one that waits on the user.
pub(in crate::ui) type WorkerSummaries = BTreeMap<u64, Vec<(String, bool)>>;

fn summary(tally: Tally) -> Vec<(String, bool)> {
    let Tally {
        working,
        needs_you,
        done,
        no_status,
    } = tally;
    let parts = [
        (
            needs_you,
            match needs_you {
                1 => localize!("{} te necesita", "{} needs you", needs_you),
                _ => localize!("{} te necesitan", "{} need you", needs_you),
            },
            true,
        ),
        (
            working,
            localize!("{} trabajando", "{} working", working),
            false,
        ),
        (
            done,
            match done {
                1 => localize!("{} listo", "{} done", done),
                _ => localize!("{} listos", "{} done", done),
            },
            false,
        ),
        (
            no_status,
            localize!("{} sin estado", "{} no status", no_status),
            false,
        ),
    ];
    parts
        .into_iter()
        .filter(|(count, ..)| *count > 0)
        .map(|(_, text, waits)| (text, waits))
        .collect()
}

/// The tooltip of an initial.
pub(super) struct Name(pub(super) gpui::SharedString);

impl gpui::Render for Name {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(zpx(8.))
            .py(zpx(4.))
            .rounded(zpx(4.))
            .bg(rgb(ink::selected()))
            .text_color(rgb(ink::white()))
            .text_size(zpx(12.))
            .child(self.0.clone())
    }
}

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
pub(in crate::ui) fn activity_text(activity: Option<Activity>) -> &'static str {
    match activity {
        Some(Activity::Working) => tr("Trabajando", "Working"),
        Some(Activity::AwaitingReply) => tr("Esperando respuesta", "Waiting for response"),
        Some(Activity::Done) => tr("Listo", "Done"),
        Some(Activity::Error) => tr("Error", "Error"),
        None => tr("Sin estado", "No status"),
    }
}

/// A mark that turns for as long as it is on screen.
pub(in crate::ui) fn spinner(id: impl Into<gpui::ElementId>) -> gpui::AnyElement {
    const FRAMES: [&str; 8] = ["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];
    let mark = div().w(zpx(10.));
    if crate::ui::settings::reduced_motion() {
        return mark.child(FRAMES[0]).into_any_element();
    }
    mark.with_animation(
        id,
        Animation::new(Duration::from_millis(800)).repeat(),
        |el, turn| el.child(FRAMES[((turn * 8.) as usize).min(7)]),
    )
    .into_any_element()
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

/// A terminal workspace as the closed side bar shows it.
pub(in crate::ui) struct Mark {
    pub id: u64,
    pub initial: String,
    /// What its tooltip says: its name and, for an orchestrator, how its workers are.
    pub(in crate::ui) name: String,
    pub selected: bool,
    /// The color of what waits on the user in a terminal that is not on screen.
    pub attention: Option<u32>,
    busy: bool,
}

/// The first letter or digit of a name, or `?` when it has neither.
fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".into(), |c| c.to_uppercase().collect())
}

/// How much further in each level of workers goes.
/// Designed height the side bar panel above the Workspaces block never goes below.
pub(in crate::ui) const ABOVE_WORKSPACES: f32 = 220.;
/// Designed height of the block's header, filter and a row, kept in the shortest window.
const LEAST_SHOWN: f32 = 110.;

const INDENT: f32 = 14.;

/// The lines that join a worker to its orchestrator, drawn in the indent of its row: the
/// branch that reaches it at the height of its name, and the lines that go on below.
fn tree_lines(guides: &[bool]) -> Vec<Div> {
    const NAME_MIDDLE: f32 = 14.;
    let line = |level: usize| {
        div()
            .absolute()
            .top_0()
            .left(zpx(16. + INDENT * level as f32))
            .bg(rgb(ink::muted()))
    };
    let Some((&more, above)) = guides.split_last() else {
        return Vec::new();
    };
    let passing = above
        .iter()
        .enumerate()
        .filter(|(_, on)| **on)
        .map(|(level, _)| line(level).bottom_0().w(px(1.)));
    let own = line(above.len()).w(px(1.));
    let own = match more {
        true => own.bottom_0(),
        false => own.h(zpx(NAME_MIDDLE)),
    };
    let branch = line(above.len()).top(zpx(NAME_MIDDLE)).w(zpx(7.)).h(px(1.));
    passing.chain([own, branch]).collect()
}

impl ReviewView {
    /// A request from a terminal that is not on screen stands out where it is.
    fn needs_user(&self, id: u64, agent: Option<Presence>) -> bool {
        !(self.terminals.selected == Some(id) && self.terminals.shown)
            && agent.is_some_and(|a| a.activity.is_some_and(Activity::needs_attention))
    }

    pub(in crate::ui) fn toggle_workers(&mut self, id: u64, cx: &mut Context<Self>) {
        self.terminals.sessions.toggle_workers(id);
        cx.notify();
    }

    /// Whether a click on the row of `id` collapses or expands: only that of an orchestrator
    /// already on screen, so going to one never hides its workers.
    pub(in crate::ui) fn row_click_folds(&self, id: u64) -> bool {
        self.terminals.selected == Some(id)
            && self.terminals.shown
            && !self.terminals.sessions.workers(id).is_empty()
    }

    pub(in crate::ui) fn click_row_fold(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.row_click_folds(id) {
            self.toggle_workers(id, cx);
        }
    }

    /// The color of what waits on the user in a row: its own, else that of a collapsed
    /// worker, a failed one first.
    fn row_attention(&self, session: &Session) -> Option<u32> {
        let folded = self.terminals.sessions.folded_workers(session.id);
        self.attention(session, folded)
    }

    /// The color of what waits on the user in `session`, else in one of `workers`.
    fn attention(&self, session: &Session, workers: Vec<u64>) -> Option<u32> {
        let terminals = &self.terminals;
        let waits = |session: &Session| {
            let agent = terminals.session_agent(session);
            agent
                .filter(|_| self.needs_user(session.id, agent))
                .and_then(|a| a.activity)
        };
        let activity = waits(session).or_else(|| {
            workers
                .into_iter()
                .filter_map(|id| waits(terminals.sessions.get(id)?))
                .max_by_key(|&activity| activity == Activity::Error)
        });
        activity.map(|a| activity_color(Some(a)))
    }

    /// Counted over every terminal, so one filtered out or in another project counts too.
    pub(in crate::ui) fn worker_summaries(&self) -> WorkerSummaries {
        let terminals = &self.terminals;
        let sessions = &terminals.sessions;
        let found = tallies(sessions.all().iter().map(|session| {
            let tabs = session.tabs.iter();
            let state = worker_state(tabs.map(|t| terminals.agent(t.id)?.activity));
            (session.id, sessions.orchestrator(session.id), state)
        }));
        found
            .into_iter()
            .map(|(id, tally)| (id, summary(tally)))
            .collect()
    }

    /// One for each session: a terminal nobody spawned, with its workers in it.
    pub(in crate::ui) fn terminal_marks(&self) -> Vec<Mark> {
        let terminals = &self.terminals;
        let sessions = &terminals.sessions;
        let summaries = self.worker_summaries();
        let rows = sessions.rows("").into_iter();
        rows.filter(|(_, guides)| guides.is_empty())
            .map(|(session, _)| {
                let workers = sessions.workers(session.id);
                let selected = terminals.selected;
                let held = |id| id == session.id || workers.contains(&id);
                let busy = std::iter::once(session.id)
                    .chain(workers.iter().copied())
                    .filter_map(|id| sessions.get(id))
                    .any(|s| terminals.session_working(s) > 0);
                Mark {
                    id: session.id,
                    initial: initial(&session.name),
                    name: match summaries.get(&session.id) {
                        Some(parts) => {
                            let parts: Vec<&str> = parts.iter().map(|p| p.0.as_str()).collect();
                            format!("{} — {}", session.name, parts.join(" · "))
                        }
                        None => session.name.clone(),
                    },
                    selected: selected.is_some_and(held),
                    attention: self.attention(session, workers),
                    busy,
                }
            })
            .collect()
    }

    /// One initial per session, stacked at the bottom of the closed side bar.
    pub(in crate::ui) fn terminal_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("terminal-rail")
            .flex()
            .flex_col()
            .items_center()
            .gap(zpx(6.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(zpx(6.))
            // Takes the free room, so the list sits at the bottom and still scrolls.
            .child(div().flex_1())
            .children(self.terminal_marks().into_iter().map(|mark| {
                let id = mark.id;
                let selected = mark.selected;
                let edge =
                    mark.attention
                        .unwrap_or(if selected { ink::white() } else { ink::line() });
                let name: gpui::SharedString = mark.name.into();
                row()
                    .id(("terminal-initial", id as usize))
                    .relative()
                    .size(zpx(28.))
                    .flex_none()
                    .justify_center()
                    .rounded(zpx(6.))
                    .border_1()
                    .border_color(rgb(edge))
                    .when(selected, |el| el.bg(rgb(ink::selected())))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if selected { ink::white() } else { ink::muted() }))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::hover())).text_color(rgb(ink::white())))
                    .tooltip(move |_, cx| cx.new(|_| Name(name.clone())).into())
                    .on_click(cx.listener(move |v, _, window, cx| v.open_terminal(id, window, cx)))
                    .child(mark.initial)
                    .when(mark.busy, |el| el.child(super::energy::charge(id)))
            }))
    }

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
                        "Sesiones  {}",
                        "Sessions  {}",
                        terminals.sessions.len()
                    )),
            )
            .child(
                row()
                    .id("worktrees-open")
                    .flex_none()
                    .size(zpx(28.))
                    .justify_center()
                    .rounded(zpx(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::hover_strong())))
                    .tooltip(|_, cx| {
                        let hint = tr(
                            "Worktrees: una rama por agente",
                            "Worktrees: a branch per agent",
                        );
                        cx.new(|_| Hint(hint)).into()
                    })
                    .on_click(cx.listener(|v, _, w, cx| v.open_worktrees(w, cx)))
                    .child(icon(Icon::Git, ink::white())),
            )
            .child(
                plus_button("new-terminal", tr("Nueva sesión", "New session")).on_click(
                    cx.listener(|v, e: &gpui::ClickEvent, window, cx| {
                        v.press_plus(Plus::Session, e.position(), window, cx)
                    }),
                ),
            );
        let block = div()
            .flex()
            .flex_col()
            // Gives way to the panel above, so its sections are never squeezed.
            .map(|el| match collapsed {
                true => el.flex_none(),
                false => el
                    .h(px(terminals.height))
                    .flex_shrink_1()
                    .min_h(zpx(LEAST_SHOWN)),
            })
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
                            // From what is on screen, which may be less than asked for.
                            let shown = match v.terminals.collapsed {
                                true => v.terminals.height,
                                false => v.terminals.block_height.get(),
                            };
                            v.terminals.grabbed = Some((e.position.y.into(), shown));
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(header)
            .children(self.terminal_service_notice());
        if collapsed {
            return block;
        }
        let seen = terminals.block_height.clone();
        let measure = gpui::canvas(
            move |bounds, _, _| seen.set(bounds.size.height.into()),
            |_, _, _, _| {},
        );
        let query = terminals.query(cx).to_string();
        let mut rows = Vec::new();
        let workers = self.worker_summaries();
        for (session, guides) in terminals.sessions.shown_rows(&query, terminals.selected) {
            rows.push(self.terminal_row(session, false, &guides, &workers, cx));
        }
        let focus = terminals.filter.focus_handle(cx);
        block
            .relative()
            .child(measure.absolute().top_0().left_0().size_full())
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

    /// The sessions of the Only AI side bar: a search and their rows.
    pub(in crate::ui) fn chat_sessions(&self, cx: &mut Context<Self>) -> Div {
        let terminals = &self.terminals;
        let query = terminals.query(cx).to_string();
        let workers = self.worker_summaries();
        let rows: Vec<_> = terminals
            .sessions
            .shown_rows(&query, terminals.selected)
            .into_iter()
            .map(|(session, guides)| self.terminal_row(session, false, &guides, &workers, cx))
            .collect();
        let focus = terminals.filter.focus_handle(cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                row()
                    .flex_none()
                    .px(zpx(16.))
                    .h(zpx(28.))
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::muted()))
                    .child(div().flex_1().child(tr("Sesiones", "Sessions")))
                    .child(
                        row()
                            .id("chat-worktrees")
                            .size(zpx(22.))
                            .justify_center()
                            .rounded(zpx(4.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::hover_strong())))
                            .tooltip(|_, cx| {
                                let hint = tr(
                                    "Worktrees: una rama por agente",
                                    "Worktrees: a branch per agent",
                                );
                                cx.new(|_| Hint(hint)).into()
                            })
                            .on_click(cx.listener(|v, _, w, cx| v.open_worktrees(w, cx)))
                            .child(icon(Icon::Git, ink::muted())),
                    ),
            )
            .children(self.terminal_service_notice())
            .child(
                row()
                    .id("chat-search")
                    .flex_none()
                    .mx(zpx(8.))
                    .mb(zpx(6.))
                    .px(zpx(8.))
                    .h(zpx(28.))
                    .gap(zpx(8.))
                    .bg(rgb(ink::page()))
                    .rounded(zpx(6.))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                    .child(icon(Icon::Search, ink::muted()))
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
                                        .child(tr("Buscar", "Search")),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .id("chat-session-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&terminals.scroll)
                    .children(rows),
            )
    }

    /// What a row says when nothing else does.
    fn shell_state(&self, session: &Session, working: bool) -> &'static str {
        let free = &self.terminals.free;
        match working {
            true => activity_text(Some(Activity::Working)),
            false if session.tabs.iter().all(|t| free.contains_key(&t.id)) => tr("Libre", "Idle"),
            false => tr("Ejecutando", "Running"),
        }
    }

    /// Collapses or expands the workers of the orchestrator `id`.
    fn fold_toggle(&self, id: u64, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let folded = self.terminals.sessions.is_folded(id);
        row()
            .id(("fold-workers", id as usize))
            .flex_none()
            .h(zpx(22.))
            .min_w(zpx(16.))
            .justify_center()
            .rounded(zpx(4.))
            .text_color(rgb(ink::muted()))
            .hover(|s| s.bg(rgb(ink::hover_strong())))
            .tooltip(move |_, cx| {
                let hint = match folded {
                    true => tr("Mostrar workers", "Show workers"),
                    false => tr("Ocultar workers", "Hide workers"),
                };
                cx.new(|_| Name(hint.into())).into()
            })
            .on_click(cx.listener(move |v, _, _, cx| {
                cx.stop_propagation();
                v.toggle_workers(id, cx);
            }))
            .child(if folded { "›" } else { "⌄" })
    }

    /// `grouped` under its folder, which is then not said again. `guides` are those of
    /// [`Sessions::rows`]: a worker is indented and joined to its orchestrator.
    pub(super) fn terminal_row(
        &self,
        session: &Session,
        grouped: bool,
        guides: &[bool],
        workers: &WorkerSummaries,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let id = session.id;
        let selected = self.terminals.selected == Some(id);
        let folder = session
            .cwd
            .file_name()
            .unwrap_or(session.cwd.as_os_str())
            .to_string_lossy()
            .into_owned();
        let agent = self.terminals.session_agent(session);
        let busy = self.terminals.session_working(session);
        // Working is told by the counter; the text is for what waits on the user.
        let (state, color) = match agent {
            Some(Presence {
                activity: Some(Activity::Working),
                ..
            }) => (None, ink::muted()),
            Some(agent) => (
                Some(activity_text(agent.activity)),
                activity_color(agent.activity),
            ),
            None => (row_state(session), ink::muted()),
        };
        let edge = if let Some(color) = self.row_attention(session) {
            color
        } else if selected {
            ink::white()
        } else {
            ink::panel()
        };
        div()
            .id(("terminal", id as usize))
            .relative()
            .pr(zpx(12.))
            .pl(zpx(12. + INDENT * guides.len() as f32))
            .children(tree_lines(guides))
            .py(zpx(3.))
            .border_l_2()
            .border_color(rgb(edge))
            .when(selected, |el| el.bg(rgb(ink::selected())))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::hover())))
            .on_click(cx.listener(move |v, e: &gpui::ClickEvent, window, cx| {
                // Read before opening it, which puts it on screen.
                if e.click_count() == 1 {
                    v.click_row_fold(id, cx);
                }
                v.open_terminal(id, window, cx);
                if e.click_count() == 2 {
                    v.rename_terminal(id, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                    v.open_window_menu(WindowRef::Workspace(id), e.position, cx)
                }),
            )
            .child(if self.terminals.renaming == Some(Renaming::Session(id)) {
                // A click places the cursor; it must not reach the row and move the focus.
                div()
                    .id("rename-input")
                    .on_mouse_down_out(cx.listener(|v, _, window, cx| {
                        v.finish_rename(cx);
                        v.focus_after_list_input(window, cx);
                    }))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(self.terminals.rename.clone())
            } else {
                row()
                    .id("terminal-name")
                    .gap(zpx(6.))
                    // Only an orchestrator has workers to collapse.
                    .children(workers.contains_key(&id).then(|| self.fold_toggle(id, cx)))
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
                    .children((!grouped).then(|| div().min_w_0().truncate().child(folder)))
                    // Alone on its line a state is always said, also that of a plain shell.
                    .children(
                        state
                            .or_else(|| grouped.then(|| self.shell_state(session, busy > 0)))
                            .map(|state| {
                                div()
                                    .flex_none()
                                    .text_color(rgb(color))
                                    .child(match grouped {
                                        true => state.to_owned(),
                                        false => format!("· {state}"),
                                    })
                            }),
                    )
                    // In the line that is already there, so the row does not grow.
                    // The orchestrator's row says of its workers below.
                    .children((busy > 0 && !workers.contains_key(&id)).then(|| {
                        row()
                            .ml_auto()
                            .flex_none()
                            .gap(zpx(3.))
                            .text_color(rgb(ink::white()))
                            .child(busy.to_string())
                            .child(spinner(("working", id as usize)))
                    })),
            )
            // Wraps instead of cutting a count off in a narrow list.
            .children(workers.get(&id).map(|parts| {
                row()
                    .flex_wrap()
                    .gap_x(zpx(4.))
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::muted()))
                    .children(parts.iter().enumerate().map(|(at, (text, waits))| {
                        row()
                            .flex_none()
                            .gap(zpx(4.))
                            .when(at > 0, |el| el.child("·"))
                            .child(
                                div()
                                    .when(*waits, |el| el.text_color(rgb(ink::amber())))
                                    .child(text.clone()),
                            )
                    }))
            }))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod layout_tests {
    use super::*;
    use crate::ui::{
        editor_regressions::plain_view,
        settings::{SessionsView, set_sessions_view, set_zoom},
    };
    use gpui::{AppContext, Render, Window};
    use std::{cell::Cell, path::Path, rc::Rc};

    const WINDOW: f32 = 700.;

    struct SideBar(gpui::Entity<ReviewView>);

    impl Render for SideBar {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let bar = self.0.update(cx, |v, cx| v.sidebar(300., cx));
            div().flex().h(px(WINDOW)).child(bar)
        }
    }

    /// The height the Workspaces block is given when `wanted` is asked for.
    fn block_height(zoom: u16, wanted: f32) -> f32 {
        let height = Rc::new(Cell::new(None));
        let kept = height.clone();
        gpui_platform::headless().run(move |cx| {
            set_zoom(zoom);
            // The block is only there when the list is chosen.
            set_sessions_view(Some(SessionsView::List.code()));
            let view = cx.new(|cx| plain_view(Path::new("demo"), "x", cx));
            let seen = view.update(cx, |v, _| {
                v.terminals.height = wanted;
                v.terminals.block_height.clone()
            });
            kept.set(Some(seen));
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| SideBar(view)));
            cx.spawn(async move |cx| {
                open.await.expect("window");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        set_zoom(100);
        height.take().expect("view").get()
    }

    #[test]
    fn the_workspaces_block_leaves_room_for_the_panel_above() {
        for zoom in [100, 150] {
            let scale = f32::from(zoom) / 100.;
            let shown = block_height(zoom, 2000.);
            let most = WINDOW - (44. + ABOVE_WORKSPACES) * scale;
            assert!(shown > 0. && shown <= most, "{zoom}%: {shown} > {most}");
        }
    }

    #[test]
    fn a_workspaces_block_that_fits_keeps_its_height() {
        assert_eq!(block_height(100, 220.), 220.);
    }
}
