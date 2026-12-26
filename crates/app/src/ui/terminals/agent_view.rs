//! The integrated agent of a tab: its conversation, the permissions it asks and the box for
//! the next prompt. What it says is shown, never taken as evidence.
use super::*;
use crate::ui::theme::ink;
use gpui::{Div, Focusable, MouseButton, Stateful};
use pr00fview_core::{
    domain::session::{Ask, Conversation, Entry, Phase, ToolState},
    ports::terminal::AgentCommand,
};
use std::sync::Arc;

/// Closer to the end than this, new text keeps the end in sight.
const AT_END: f32 = 40.;

/// The integrated sessions as this window shows them.
#[derive(Default)]
pub(in crate::ui) struct Talks {
    /// The conversation of the tab on screen.
    pub(super) shown: Option<(u64, Arc<Conversation>)>,
    /// What is being written for each tab.
    pub(in crate::ui) prompts: HashMap<u64, Entity<Editor>>,
    scroll: ScrollHandle,
}

fn note(text: impl Into<gpui::SharedString>, color: u32) -> Div {
    div()
        .min_w_0()
        .text_size(zpx(12.))
        .text_color(rgb(color))
        .child(text.into())
}

fn entry(entry: &Entry) -> Div {
    match entry {
        Entry::Prompt(text) => div()
            .min_w_0()
            .px(zpx(8.))
            .py(zpx(4.))
            .rounded(zpx(4.))
            .bg(rgb(ink::selected()))
            .child(text.clone()),
        Entry::Message { text, .. } => div().min_w_0().child(text.clone()),
        Entry::Tool { title, state, .. } => {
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
                .child(div().min_w_0().truncate().child(title.clone()))
        }
        Entry::Notice(text) => note(text.clone(), ink::amber()),
    }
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

    /// A new session tab with the integrated agent, in the selected session.
    pub(in crate::ui) fn open_agent_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.terminals.selected else {
            return;
        };
        self.open_terminal(id, window, cx);
        if let Some(tab) = self.terminals.sessions.open_tab(id) {
            self.terminals.sessions.set_integrated(tab);
            self.launch(id, tab);
            self.sync_terminals();
            cx.notify();
        }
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
        let entries = conversation.iter().flat_map(|c| &c.entries).map(entry);
        let asks: Vec<Div> = conversation
            .iter()
            .flat_map(|c| &c.asks)
            .map(|ask| self.permission(tab, ask, cx))
            .collect();
        let phase = conversation.map(|c| c.phase);
        let status = match phase {
            None | Some(Phase::Starting) => tr("Abriendo OpenCode…", "Starting OpenCode…"),
            Some(Phase::Ready) => tr("Enter envía.", "Enter sends."),
            Some(Phase::Working) => tr("Trabajando…", "Working…"),
            Some(Phase::Over) => tr("La sesión terminó.", "The session is over."),
        };
        let button = match phase {
            Some(Phase::Working) => Some(
                small_button("agent-stop", tr("Detener", "Stop").into(), true).on_click(
                    cx.listener(move |v, _, _, _| {
                        v.terminals
                            .command(Command::Agent(AgentCommand::Cancel { tab }));
                    }),
                ),
            ),
            Some(Phase::Ready) => Some(
                small_button("agent-send", tr("Enviar", "Send").into(), true)
                    .on_click(cx.listener(|v, _, _, cx| v.send_prompt(cx))),
            ),
            _ => None,
        };
        let prompt = input.map(|input| {
            let focus = input.focus_handle(cx);
            div()
                .id("agent-prompt")
                .flex_none()
                .h(zpx(72.))
                .px(zpx(8.))
                .py(zpx(4.))
                .line_height(zpx(20.))
                .overflow_hidden()
                .border_1()
                .border_color(rgb(ink::border()))
                .rounded(zpx(4.))
                .bg(rgb(ink::page()))
                .cursor_text()
                .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                .child(input.clone())
        });
        div()
            .id("agent-session")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(zpx(8.))
            .p(zpx(8.))
            .child(
                div()
                    .id("agent-entries")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(zpx(8.))
                    .overflow_y_scroll()
                    .track_scroll(&talks.scroll)
                    .children(entries),
            )
            .children(asks)
            .children(prompt)
            .child(
                row()
                    .flex_none()
                    .gap(zpx(8.))
                    .child(note(status, ink::muted()))
                    .child(div().flex_1())
                    .children(button),
            )
            .child(note(
                tr(
                    "OpenCode pregunta solo lo que su configuración manda; puede actuar sin preguntar.",
                    "OpenCode asks only what its configuration says to; it may act without asking.",
                ),
                ink::muted(),
            ))
    }
}
