//! `/undo`: the prompts the conversation can go back to, turning like a wheel over it.
use super::*;
use crate::ui::theme::ink;
use gpui::{Animation, AnimationExt as _, Div, ease_in_out};
use pr00fview_core::domain::{
    agent::Agent,
    prompt,
    session::{Conversation, Entry, Phase},
};
use pr00fview_core::ports::terminal::AgentCommand;
use std::time::Duration;

/// How long the wheel takes to turn one prompt.
const TURN: Duration = Duration::from_millis(220);
/// How tall the wheel is, and the card in its middle and beside it.
const HEIGHT: f32 = 300.;
const CENTER: f32 = 150.;
const BESIDE: f32 = 56.;
/// Between the middles of two cards.
const APART: f32 = 116.;

/// The open wheel of one tab.
#[derive(Clone, Copy)]
pub(super) struct Wheel {
    tab: u64,
    /// The checkpoint in the middle.
    at: usize,
    /// Turns so far, so that each one animates anew.
    turns: usize,
    /// Where the cards come from: 1 after going to the past, -1 after coming back.
    from: f32,
}

/// What was written in the prompt at `entry`, without what Pr00fview added and its files.
fn written(c: &Conversation, entry: usize) -> (String, Vec<prompt::Attached>) {
    let Some(Entry::Prompt(text)) = c.entries.get(entry) else {
        return Default::default();
    };
    let written = super::agent_view::notices(text).0;
    prompt::merge(&[written], "", &[])
}

/// The card `place` turns away from the middle: its height, text size and opacity.
fn shape(place: f32) -> (f32, f32, f32) {
    let far = place.abs();
    let near = far.min(1.);
    let mix = |middle: f32, beside: f32| middle + (beside - middle) * near;
    let opacity = mix(1., 0.45) * (1. - (far - 1.).clamp(0., 1.));
    (mix(CENTER, BESIDE), mix(22., 13.), opacity)
}

fn put(card: Div, place: f32) -> Div {
    let (height, size, opacity) = shape(place);
    let top = HEIGHT / 2. + place * APART - height / 2.;
    card.top(zpx(top))
        .h(zpx(height))
        .text_size(zpx(size))
        .line_height(zpx(size * 1.4))
        .opacity(opacity)
}

impl ReviewView {
    /// Opens the wheel on the last prompt, or says why there is nowhere to go back to.
    pub(super) fn open_undo(&mut self, tab: u64, c: &Conversation, cx: &mut Context<Self>) {
        let agent = self.terminals.sessions.integrated_agent(tab);
        let why = if c.phase != Phase::Ready
            || !c.asks.is_empty()
            || self.terminals.link != Link::Connected
        {
            Some(tr(
                "Espera a que termine el agente",
                "Wait until the agent is done",
            ))
        } else if !c.checkpoints.is_empty() {
            None
        } else if matches!(agent, Some(Agent::ClaudeCode | Agent::Codex | Agent::Pi)) {
            Some(tr(
                "No hay ningún mensaje al que volver",
                "There is no prompt to go back to",
            ))
        } else {
            Some(tr(
                "Este agente no puede volver atrás en la conversación",
                "This agent cannot go back in the conversation",
            ))
        };
        match why {
            Some(why) => self.notice = Some(why.into()),
            None => {
                self.terminals.talks.wheel = Some(Wheel {
                    tab,
                    at: c.checkpoints.len() - 1,
                    turns: 0,
                    from: 0.,
                })
            }
        }
        cx.notify();
    }

    /// The wheel of the tab on screen, while its conversation can still be taken back.
    pub(super) fn wheel(&self) -> Option<Wheel> {
        let wheel = self.terminals.talks.wheel?;
        let (tab, c, _) = self.chat_talk()?;
        let holds = c.phase == Phase::Ready && c.asks.is_empty();
        (wheel.tab == tab && holds && wheel.at < c.checkpoints.len()).then_some(wheel)
    }

    /// The keys of the open wheel. It takes them all, so none reaches the box under it.
    pub(super) fn wheel_key(&mut self, mut wheel: Wheel, key: &str, cx: &mut Context<Self>) {
        let Some((tab, c, input)) = self.chat_talk() else {
            return;
        };
        let next = match key {
            "up" => wheel.at.saturating_sub(1),
            "down" => (wheel.at + 1).min(c.checkpoints.len() - 1),
            "escape" => {
                self.terminals.talks.wheel = None;
                cx.notify();
                return;
            }
            "enter" => {
                if self.terminals.link != Link::Connected {
                    return;
                }
                let at = c.checkpoints[wheel.at].0;
                let (text, files) = written(&c, at);
                let back = AgentCommand::Rewind { tab, at };
                self.terminals.command(Command::Agent(back));
                let talks = &mut self.terminals.talks;
                talks.wheel = None;
                let last = files.iter().filter_map(|a| a.number).max();
                talks.marks.insert(tab, last.unwrap_or(0));
                talks.attached.insert(tab, files);
                input.update(cx, |input, cx| {
                    input.reset("", cx);
                    input.type_text(&text, cx);
                });
                cx.notify();
                return;
            }
            _ => return,
        };
        if next != wheel.at {
            wheel.from = if next < wheel.at { -1. } else { 1. };
            wheel.at = next;
            wheel.turns += 1;
            self.terminals.talks.wheel = Some(wheel);
            cx.notify();
        }
    }

    /// The wheel over the conversation.
    pub(super) fn chat_wheel(&self) -> Option<Div> {
        let wheel = self.wheel()?;
        let (_, c, _) = self.chat_talk()?;
        let still = super::super::settings::reduced_motion() || wheel.turns == 0;
        let count = c.checkpoints.len();
        // One card past each neighbor, for the one that leaves.
        let first = wheel.at.saturating_sub(2);
        let cards = (first..count.min(wheel.at + 3)).map(|at| {
            let place = at as f32 - wheel.at as f32;
            let (text, files) = written(&c, c.checkpoints[at].0);
            let text = match text.is_empty() {
                true => {
                    let files = files.len();
                    localize!("Adjuntos: {files}", "Attachments: {files}")
                }
                false => text,
            };
            let card = div()
                .absolute()
                .left_0()
                .right_0()
                .flex()
                .items_center()
                .justify_center()
                .px(zpx(20.))
                .overflow_hidden()
                .rounded(zpx(12.))
                .border_1()
                .border_color(rgb(ink::border()))
                .bg(rgb(match at == wheel.at {
                    true => ink::selected(),
                    false => ink::panel(),
                }))
                .child(
                    div()
                        .min_w_0()
                        .line_clamp(if at == wheel.at { 4 } else { 2 })
                        .child(text),
                );
            if still {
                return put(card, place).into_any_element();
            }
            let from = wheel.from;
            card.with_animation(
                gpui::ElementId::Name(format!("undo-{at}-{}", wheel.turns).into()),
                Animation::new(TURN).with_easing(ease_in_out),
                move |card, done| put(card, place + from * (1. - done)),
            )
            .into_any_element()
        });
        let note = |text: String| {
            div()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let place = wheel.at + 1;
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(zpx(8.))
                .px(zpx(16.))
                .bg(rgb(ink::panel()))
                .child(div().child(tr(
                    "Volver atrás en la conversación",
                    "Go back in the conversation",
                )))
                .child(note(format!("{place} / {count}")))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .w_full()
                        .h(zpx(HEIGHT))
                        .overflow_hidden()
                        .children(cards),
                )
                .child(note(
                    tr(
                        "Solo vuelve la conversación: los archivos quedan como están",
                        "Only the conversation goes back: files are left as they are",
                    )
                    .into(),
                ))
                .child(note(
                    tr(
                        "↑ anterior · ↓ siguiente · Enter volver · Esc cerrar",
                        "↑ older · ↓ newer · Enter go back · Esc close",
                    )
                    .into(),
                )),
        )
    }
}
