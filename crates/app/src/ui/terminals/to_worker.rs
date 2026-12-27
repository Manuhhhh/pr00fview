//! A message the user writes to a worker goes past its orchestrator, so Enter asks first.

use super::*;

/// The message held back until the user says where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct ToWorker {
    pub tab: u64,
    /// `None` when a terminal's prompt cannot be told exactly.
    pub text: Option<String>,
    /// It waits in the box of an integrated chat.
    pub chat: bool,
    pub choice: Answer,
    /// Sent from the chat to stop its turn and go at once.
    pub(super) now: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Answer {
    Cancel,
    Orchestrator,
    Send,
}

const ANSWERS: [Answer; 3] = [Answer::Cancel, Answer::Orchestrator, Answer::Send];

impl ReviewView {
    /// The tab of the orchestrator of the worker in `tab`, while its agent can be told.
    pub(in crate::ui) fn orchestrator_tab(&self, tab: u64) -> Option<u64> {
        let sessions = &self.terminals.sessions;
        if !sessions.is_worker(tab) {
            return None;
        }
        let spawner = sessions
            .get(self.terminals.session_of(tab)?)?
            .spawned_by()?;
        self.terminals
            .agents
            .contains_key(&spawner)
            .then_some(spawner)
    }

    pub(super) fn ask_to_worker(
        &mut self,
        tab: u64,
        text: Option<String>,
        chat: bool,
        cx: &mut Context<Self>,
    ) {
        self.terminals.to_worker = Some(ToWorker {
            tab,
            text,
            chat,
            now: false,
            choice: Answer::Cancel,
        });
        cx.notify();
    }

    /// Arrows and Tab move between the buttons, Enter presses one and Escape cancels.
    pub(in crate::ui) fn worker_question_key(&mut self, step: ModalKey, cx: &mut Context<Self>) {
        let Some(asked) = &mut self.terminals.to_worker else {
            return;
        };
        match step {
            ModalKey::Step(step) => {
                let from = ANSWERS.iter().position(|a| *a == asked.choice);
                let next = from.unwrap_or_default() as isize + step;
                asked.choice = ANSWERS[next.rem_euclid(ANSWERS.len() as isize) as usize];
                cx.notify();
            }
            ModalKey::Press => {
                let choice = asked.choice;
                self.answer_to_worker(choice, cx);
            }
            ModalKey::Cancel => self.answer_to_worker(Answer::Cancel, cx),
            ModalKey::Swallow => {}
        }
    }

    pub(in crate::ui) fn answer_to_worker(&mut self, answer: Answer, cx: &mut Context<Self>) {
        let Some(asked) = self.terminals.to_worker.take() else {
            return;
        };
        let tab = asked.tab;
        match answer {
            Answer::Cancel => {}
            // The chat may no longer be on screen: what waits in its box stays there.
            Answer::Send if asked.chat => {
                if self.integrated_tab() == Some(tab) {
                    self.send_confirmed_prompt(asked.now, cx);
                }
            }
            Answer::Send => self.terminals.command(Command::Enter { tab }),
            Answer::Orchestrator => match asked.text {
                Some(text) => self.terminals.command(Command::Relay { tab, text }),
                // What was written cannot be read back: the user writes it over there.
                None => {
                    if let Some(orchestrator) = self.orchestrator_tab(tab) {
                        self.select_tab_of(orchestrator, cx);
                    }
                }
            },
        }
        cx.notify();
    }

    /// The orchestrator has it: the box it was written in is empty again.
    pub(super) fn relayed(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some(input) = self.terminals.talks.prompts.get(&tab).cloned() {
            input.update(cx, |input, cx| input.reset("", cx));
            self.terminals.talks.attached.remove(&tab);
            self.terminals.talks.marks.remove(&tab);
        }
    }

    pub(in crate::ui) fn worker_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let asked = self.terminals.to_worker.as_ref()?;
        let mut body = tr(
            "¿Seguro que querés escribirle a este worker individualmente? Podés enviárselo \
             al orquestador, que mantiene la coordinación.",
            "Are you sure you want to write to this worker individually? You can send it to \
             the orchestrator instead, which keeps the work coordinated.",
        )
        .to_owned();
        if asked.text.is_none() {
            body.push(' ');
            body.push_str(tr(
                "No se puede leer lo escrito: para enviárselo al orquestador, escribilo allí.",
                "What you wrote cannot be read back: to send it to the orchestrator, write it there.",
            ));
        }
        let buttons = ANSWERS.map(|answer| {
            let (id, label, color) = match answer {
                Answer::Cancel => (
                    "to-worker-cancel",
                    tr("Cancelar", "Cancel"),
                    Reply::Cancel.color(),
                ),
                Answer::Orchestrator => (
                    "to-worker-orchestrator",
                    tr("Enviar al orquestador", "Send to orchestrator"),
                    Reply::Accept.color(),
                ),
                Answer::Send => (
                    "to-worker-send",
                    tr("Enviar al worker", "Send to the worker"),
                    Reply::Accept.color(),
                ),
            };
            colored_button(id, label, color, asked.choice == answer)
                .on_click(cx.listener(move |v, _, _, cx| v.answer_to_worker(answer, cx)))
        });
        Some(modal_box(
            "to-worker-modal",
            tr("Mensaje a un worker", "Message to a worker"),
            body,
            buttons,
        ))
    }
}
