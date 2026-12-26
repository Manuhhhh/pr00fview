//! The integrated agent of a tab: its conversation, the permissions it asks and the box for
//! the next prompt. What it says is shown, never taken as evidence.
use super::*;
use crate::ui::theme::ink;
use crate::ui::markdown;
use gpui::{AnyElement, Div, Focusable, MouseButton, Stateful};
use pr00fview_core::{
    domain::session::{Ask, Conversation, Entry, Phase, ToolState},
    ports::terminal::AgentCommand,
};
use pr00fview_core::domain::markdown::Block;
use std::{collections::HashSet, rc::Rc, sync::Arc};

/// Closer to the end than this, new text keeps the end in sight.
const AT_END: f32 = 40.;
/// How wide the conversation and the box for the next prompt get.
const COLUMN: f32 = 760.;

/// The integrated sessions as this window shows them.
#[derive(Default)]
pub(in crate::ui) struct Talks {
    /// The conversation of the tab on screen.
    pub(super) shown: Option<(u64, Arc<Conversation>)>,
    /// What is being written for each tab.
    pub(in crate::ui) prompts: HashMap<u64, Entity<Editor>>,
    /// What the agent said in the conversation on screen, read as Markdown.
    read: HashMap<String, Rc<Vec<Block>>>,
    /// The groups of tools shown whole, by the id of their first one.
    open: HashSet<String>,
    scroll: ScrollHandle,
}

/// Entries shown together: a run of tools takes one line.
fn groups(entries: &[Entry]) -> impl Iterator<Item = &[Entry]> {
    entries.chunk_by(|a, b| matches!(a, Entry::Tool { .. }) && matches!(b, Entry::Tool { .. }))
}

/// What the line of a run of tools says, and its color.
fn summary(tools: &[Entry]) -> (String, u32) {
    let states = || {
        tools.iter().filter_map(|entry| match entry {
            Entry::Tool { state, .. } => Some(*state),
            _ => None,
        })
    };
    let count = tools.len();
    let failed = states().filter(|s| *s == ToolState::Failed).count();
    let busy = states().any(|s| matches!(s, ToolState::Pending | ToolState::Running));
    let mut text = match (busy, count) {
        (true, 1) => tr("Usando 1 herramienta", "Running 1 tool").into(),
        (true, _) => localize!("Usando {count} herramientas", "Running {count} tools"),
        (false, 1) => tr("Usó 1 herramienta", "Ran 1 tool").into(),
        (false, _) => localize!("Usó {count} herramientas", "Ran {count} tools"),
    };
    if failed > 0 {
        text.push_str(&localize!(", {failed} con error", ", {failed} failed"));
    }
    let color = match (busy, failed) {
        (true, _) => ink::amber(),
        (false, 0) => ink::muted(),
        _ => ink::red(),
    };
    (text, color)
}

fn note(text: impl Into<gpui::SharedString>, color: u32) -> Div {
    div()
        .min_w_0()
        .text_size(zpx(12.))
        .text_color(rgb(color))
        .child(text.into())
}

fn tool(title: &str, state: ToolState) -> Div {
    let (state, color) = match state {
        ToolState::Pending => (tr("pendiente", "pending"), ink::muted()),
        ToolState::Running => (tr("en curso", "running"), ink::amber()),
        ToolState::Done => (tr("terminó", "done"), ink::muted()),
        ToolState::Failed => (tr("falló", "failed"), ink::red()),
    };
    row()
        .min_w_0()
        .gap(zpx(8.))
        .text_size(zpx(12.))
        .child(div().flex_none().text_color(rgb(color)).child(state))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(rgb(ink::muted()))
                .child(title.to_owned()),
        )
}

/// A child of the scrolled conversation, in its centered column.
fn column(child: impl IntoElement) -> Div {
    div()
        .flex_none()
        .w_full()
        .px(zpx(16.))
        .child(div().w_full().max_w(zpx(COLUMN)).mx_auto().child(child))
}

impl ReviewView {
    /// The tab on screen, when it holds an integrated agent.
    pub(super) fn integrated_tab(&self) -> Option<u64> {
        let tab = self.terminals.current_tab()?.id;
        self.terminals.sessions.is_integrated(tab).then_some(tab)
    }

    /// A new conversation arrived from the service.
    pub(super) fn take_conversation(
        &mut self,
        tab: u64,
        conversation: Arc<Conversation>,
        cx: &mut Context<Self>,
    ) {
        if conversation
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Prompt(_)))
        {
            self.chat_prompt_taken(tab, cx);
        }
        if self.terminals.streaming != Some(tab) {
            return;
        }
        let scroll = &self.terminals.talks.scroll;
        let at_end = scroll.offset().y <= -scroll.max_offset().y + zpx(AT_END);
        if at_end {
            scroll.scroll_to_bottom();
        }
        self.terminals.talks.prompts.entry(tab).or_insert_with(|| {
            let input = cx.new(Editor::text_box);
            cx.subscribe(&input, |_, _, _: &editor::TextChanged, cx| cx.notify())
                .detach();
            input
        });
        let markdown = self.services.markdown;
        let mut known = std::mem::take(&mut self.terminals.talks.read);
        self.terminals.talks.read = conversation
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Message { text, .. } => Some(text),
                _ => None,
            })
            .map(|text| {
                let blocks = known.remove(text);
                let blocks = blocks.unwrap_or_else(|| Rc::new(markdown(text)));
                (text.clone(), blocks)
            })
            .collect();
        self.terminals.talks.shown = Some((tab, conversation));
    }

    /// Whether the keys go into the prompt of the agent on screen.
    pub(in crate::ui) fn prompting(&self, window: &Window, cx: &App) -> bool {
        self.terminals.visible()
            && self.integrated_tab().is_some_and(|tab| {
                let input = self.terminals.talks.prompts.get(&tab);
                input.is_some_and(|input| input.focus_handle(cx).is_focused(window))
            })
    }

    /// Sends what was written, if the agent can take it now.
    pub(in crate::ui) fn send_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.integrated_tab() else {
            return;
        };
        let ready = self
            .terminals
            .talks
            .shown
            .as_ref()
            .is_some_and(|(shown, c)| *shown == tab && c.phase == Phase::Ready);
        let Some(input) = self.terminals.talks.prompts.get(&tab).cloned() else {
            return;
        };
        let text = input.read(cx).text().trim().to_owned();
        if !ready || text.is_empty() || self.terminals.link != Link::Connected {
            return;
        }
        self.terminals
            .command(Command::Agent(AgentCommand::Prompt { tab, text }));
        input.update(cx, |input, cx| input.reset("", cx));
        self.terminals.talks.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn permission(&self, tab: u64, ask: &Ask, cx: &mut Context<Self>) -> Div {
        let id = ask.id;
        let choices = ask.choices.iter().enumerate().map(|(place, choice)| {
            let choice_id = choice.id.clone();
            let color = if choice.allows {
                ink::amber()
            } else {
                ink::blue()
            };
            small_button(
                ("agent-choice", id as usize * 16 + place),
                choice.name.clone(),
                true,
            )
            .text_color(rgb(color))
            .on_click(cx.listener(move |v, _, _, _| {
                v.terminals.command(Command::Agent(AgentCommand::Answer {
                    tab,
                    ask: id,
                    choice: choice_id.clone(),
                }));
            }))
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(zpx(4.))
            .p(zpx(8.))
            .border_1()
            .border_color(rgb(ink::amber()))
            .rounded(zpx(4.))
            .child(note(
                tr("El agente pide permiso:", "The agent asks permission:"),
                ink::amber(),
            ))
            .child(
                div()
                    .id(("agent-ask", id as usize))
                    .min_w_0()
                    .max_h(zpx(240.))
                    .overflow_y_scroll()
                    .child(ask.title.clone()),
            )
            .child(row().flex_wrap().gap(zpx(8.)).children(choices))
    }

    fn said(&self, at: usize, group: &[Entry], cx: &mut Context<Self>) -> AnyElement {
        match &group[0] {
            Entry::Prompt(text) => div()
                .flex()
                .justify_end()
                .py(zpx(8.))
                .child(
                    div()
                        .min_w_0()
                        .max_w(zpx(COLUMN * 0.8))
                        .px(zpx(14.))
                        .py(zpx(8.))
                        .rounded(zpx(12.))
                        .bg(rgb(ink::selected()))
                        .child(text.clone()),
                )
                .into_any_element(),
            Entry::Message { text, .. } => div()
                .id(("agent-message", at))
                .min_w_0()
                .child(match self.terminals.talks.read.get(text) {
                    Some(blocks) => markdown::message(self, at, blocks),
                    None => div().child(text.clone()),
                })
                .into_any_element(),
            Entry::Tool { id, .. } => {
                let open = self.terminals.talks.open.contains(id);
                let (text, color) = summary(group);
                let mark = if open { Icon::Down } else { Icon::Next };
                let first = id.clone();
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(zpx(4.))
                    .child(
                        row()
                            .id(("agent-tools", at))
                            .gap(zpx(6.))
                            .text_color(rgb(color))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(ink::white())))
                            .child(text)
                            .child(icon(mark, color))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                let open = &mut v.terminals.talks.open;
                                if !open.remove(&first) {
                                    open.insert(first.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .when(open, |el| {
                        el.pl(zpx(2.))
                            .children(group.iter().filter_map(|entry| match entry {
                                Entry::Tool { title, state, .. } => Some(tool(title, *state)),
                                _ => None,
                            }))
                    })
                    .into_any_element()
            }
            Entry::Notice(text) => note(text.clone(), ink::amber()).into_any_element(),
        }
    }

    /// The box for the next prompt, with what it goes to under it.
    fn prompt_box(
        &self,
        tab: u64,
        input: &Entity<Editor>,
        phase: Option<Phase>,
        cx: &mut Context<Self>,
    ) -> Div {
        let focus = input.focus_handle(cx);
        let text = input.read(cx).text().to_owned();
        let lines = text.split('\n').count().clamp(2, 10) as f32;
        let round = |id: &'static str, mark: Icon, color: u32| {
            row()
                .id(id)
                .flex_none()
                .justify_center()
                .size(zpx(26.))
                .rounded(zpx(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(icon(mark, color))
        };
        let button = match phase {
            Some(Phase::Working) => Some(
                round("agent-stop", Icon::Close, ink::amber()).on_click(cx.listener(
                    move |v, _, _, _| {
                        v.terminals
                            .command(Command::Agent(AgentCommand::Cancel { tab }));
                    },
                )),
            ),
            Some(Phase::Ready) => {
                let color = if text.trim().is_empty() {
                    ink::disabled()
                } else {
                    ink::white()
                };
                Some(
                    round("agent-send", Icon::Up, color)
                        .on_click(cx.listener(|v, _, _, cx| v.send_prompt(cx))),
                )
            }
            _ => None,
        };
        let status = match phase {
            None | Some(Phase::Starting) => Some(tr("Iniciando…", "Starting…")),
            Some(Phase::Working) => Some(tr("Trabajando…", "Working…")),
            Some(Phase::Over) => Some(tr("La sesión terminó.", "The session is over.")),
            Some(Phase::Ready) => None,
        };
        let folder = self
            .terminals
            .sessions
            .all()
            .iter()
            .find(|s| s.tabs.iter().any(|t| t.id == tab))
            .and_then(|s| s.cwd.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        div()
            .flex()
            .flex_col()
            .gap(zpx(6.))
            .child(
                div()
                    .id("agent-prompt")
                    .flex()
                    .items_end()
                    .gap(zpx(8.))
                    .px(zpx(12.))
                    .py(zpx(8.))
                    .border_1()
                    .border_color(rgb(ink::border()))
                    .rounded(zpx(12.))
                    .bg(rgb(ink::panel()))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h(zpx(lines * 20.))
                            .line_height(zpx(20.))
                            .overflow_hidden()
                            .when(text.is_empty(), |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left(zpx(4.))
                                        .text_color(rgb(ink::muted()))
                                        .child(tr(
                                            "Escribe / para ver los comandos",
                                            "Type / for commands",
                                        )),
                                )
                            })
                            .child(input.clone()),
                    )
                    .children(button),
            )
            .child(
                row()
                    .gap(zpx(10.))
                    .px(zpx(4.))
                    .children(folder.map(|f| note(f, ink::muted())))
                    .children(status.map(|s| note(s, ink::amber())))
                    .child(div().flex_1())
                    .children(
                        self.terminals
                            .sessions
                            .integrated_agent(tab)
                            .map(|a| note(a.name(), ink::white())),
                    ),
            )
            .child(note(
                tr(
                    "El agente puede actuar sin pedir permiso. Revisa su configuración.",
                    "The agent may act without asking. Check its permission settings.",
                ),
                ink::muted(),
            ))
    }

    /// Where the screen of a shell would be.
    pub(super) fn agent_view(
        &self,
        tab: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let talks = &self.terminals.talks;
        let conversation = talks.shown.as_ref().filter(|c| c.0 == tab).map(|c| &c.1);
        let input = talks.prompts.get(&tab);
        // Choosing a tab gives the keys to the terminal; here they belong to the prompt.
        if let Some(input) = input
            && self.terminals.focus.is_focused(window)
        {
            let focus = input.focus_handle(cx);
            cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        }
        let entries = conversation.map_or(&[][..], |c| &c.entries);
        let empty = entries.is_empty();
        let said: Vec<Div> = groups(entries)
            .enumerate()
            .map(|(at, group)| column(self.said(at, group, cx)))
            .collect();
        let asks: Vec<Div> = conversation
            .iter()
            .flat_map(|c| &c.asks)
            .map(|ask| column(self.permission(tab, ask, cx)))
            .collect();
        let phase = conversation.map(|c| c.phase);
        let composer = input.map(|input| column(self.prompt_box(tab, input, phase, cx)));
        // A new conversation has its box in the middle, under a greeting.
        let greeting = column(
            div()
                .flex()
                .justify_center()
                .pb(zpx(8.))
                .text_size(zpx(24.))
                .child(tr("¿En qué trabajamos?", "What shall we work on?")),
        );
        div()
            .id("agent-session")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(zpx(8.))
            .py(zpx(12.))
            .when(empty, |el| el.justify_center().child(greeting))
            .when(!empty, |el| {
                el.child(
                    div()
                        .id("agent-entries")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .gap(zpx(12.))
                        .overflow_y_scroll()
                        .track_scroll(&talks.scroll)
                        .children(said),
                )
            })
            .children(asks)
            .children(composer)
    }
}
