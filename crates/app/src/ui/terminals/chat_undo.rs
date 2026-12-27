//! `/undo`: the prompts the conversation can go back to, turning like a wheel over it.
use super::*;
use crate::ui::theme::ink;
use gpui::{Animation, AnimationExt as _, Div, MouseButton, ease_in_out};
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
const HEIGHT: f32 = 136.;
const CENTER: f32 = 64.;
const BESIDE: f32 = 28.;
/// Between the middles of two cards.
const APART: f32 = 52.;

/// The open wheel of one tab.
#[derive(Clone, Copy)]
pub(super) struct Wheel {
    tab: u64,
    /// The prompt in the middle, counted among those of [`offered`].
    at: usize,
    /// Turns so far, so that each one animates anew.
    turns: usize,
    /// Where the cards come from: 1 after going to the past, -1 after coming back.
    from: f32,
}

/// A rewind asked for. The box is left alone until the agent says it went back.
pub(super) struct Back {
    /// The rewinds of the conversation when it was asked.
    rewinds: u64,
    /// The prompt that returns to the box.
    prompt: String,
}

/// What was written in the prompt at `entry`, without what Pr00fview added and its files.
fn written(c: &Conversation, entry: usize) -> (String, Vec<prompt::Attached>) {
    let Some(Entry::Prompt(text)) = c.entries.get(entry) else {
        return Default::default();
    };
    let written = super::agent_view::notices(text).0;
    prompt::merge(&[written], "", &[])
}

/// The prompts to go back to: the checkpoints of what the user wrote or attached. A notice
/// of Pr00fview alone is nothing they would know to return to.
fn offered(c: &Conversation) -> Vec<usize> {
    let written_by_the_user = |at: &usize| {
        let (text, files) = written(c, *at);
        !text.is_empty() || !files.is_empty()
    };
    c.checkpoints
        .iter()
        .map(|checkpoint| checkpoint.0)
        .filter(written_by_the_user)
        .collect()
}

/// The card `place` turns away from the middle: its height, text size and opacity.
fn shape(place: f32) -> (f32, f32, f32) {
    let far = place.abs();
    let near = far.min(1.);
    let mix = |middle: f32, beside: f32| middle + (beside - middle) * near;
    let opacity = mix(1., 0.45) * (1. - (far - 1.).clamp(0., 1.));
    (mix(CENTER, BESIDE), mix(16., 12.), opacity)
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
        } else if !offered(c).is_empty() {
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
                    at: offered(c).len() - 1,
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
        (wheel.tab == tab && holds && wheel.at < offered(&c).len()).then_some(wheel)
    }

    /// The keys of the open wheel. It takes them all, so none reaches the box under it.
    pub(super) fn wheel_key(&mut self, mut wheel: Wheel, key: &str, cx: &mut Context<Self>) {
        let Some((tab, c, _)) = self.chat_talk() else {
            return;
        };
        let points = offered(&c);
        let next = match key {
            "up" => wheel.at.saturating_sub(1),
            "down" => (wheel.at + 1).min(points.len() - 1),
            "escape" => {
                self.terminals.talks.wheel = None;
                self.terminals.talks.summoned.set(true);
                cx.notify();
                return;
            }
            "enter" => {
                if self.terminals.link != Link::Connected {
                    return;
                }
                let at = points[wheel.at];
                let Some(Entry::Prompt(text)) = c.entries.get(at) else {
                    return;
                };
                let asked = Back {
                    rewinds: c.rewinds,
                    prompt: super::agent_view::notices(text).0.into(),
                };
                let back = AgentCommand::Rewind { tab, at };
                self.terminals.command(Command::Agent(back));
                let talks = &mut self.terminals.talks;
                talks.wheel = None;
                // The box takes the keys back, to edit what returns to it.
                talks.summoned.set(true);
                talks.going_back.insert(tab, asked);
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

    /// Returns the prompt to the box once the conversation of `tab` went back.
    pub(super) fn went_back(&mut self, tab: u64, now: &Conversation, cx: &mut Context<Self>) {
        let talks = &mut self.terminals.talks;
        let asked = talks.going_back.get(&tab);
        if asked.is_none_or(|back| now.rewinds <= back.rewinds) {
            return;
        }
        let back = talks.going_back.remove(&tab);
        let input = talks.prompts.get(&tab).cloned();
        if let (Some(back), Some(input)) = (back, input) {
            self.write_back(tab, &[back.prompt], &input, cx);
        }
    }

    /// The wheel, which floats over the box.
    pub(super) fn chat_wheel(&self) -> Option<Div> {
        let wheel = self.wheel()?;
        let (_, c, _) = self.chat_talk()?;
        let still = super::super::settings::reduced_motion() || wheel.turns == 0;
        let points = offered(&c);
        let count = points.len();
        // One card past each neighbor, for the one that leaves.
        let first = wheel.at.saturating_sub(2);
        let cards = (first..count.min(wheel.at + 3)).map(|at| {
            let place = at as f32 - wheel.at as f32;
            let (text, files) = written(&c, points[at]);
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
                .px(zpx(12.))
                .overflow_hidden()
                .rounded(zpx(8.))
                .border_1()
                .border_color(rgb(ink::border()))
                .bg(rgb(match at == wheel.at {
                    true => ink::selected(),
                    false => ink::panel(),
                }))
                .child(
                    div()
                        .min_w_0()
                        .line_clamp(if at == wheel.at { 2 } else { 1 })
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
                .text_size(zpx(11.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let place = wheel.at + 1;
        let title = tr(
            "Volver atrás en la conversación (los archivos no cambian)",
            "Go back in the conversation (files stay as they are)",
        );
        Some(
            div()
                .w_full()
                // A press on it leaves the keys where they are.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .flex()
                .flex_col()
                .gap(zpx(6.))
                .p(zpx(8.))
                .rounded(zpx(12.))
                .border_1()
                .border_color(rgb(ink::border()))
                .bg(rgb(ink::panel()))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap(zpx(8.))
                        .child(note(title.into()))
                        .child(note(format!("{place} / {count}"))),
                )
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
                        "↑ anterior · ↓ siguiente · Enter volver · Esc cerrar",
                        "↑ older · ↓ newer · Enter go back · Esc close",
                    )
                    .into(),
                )),
        )
    }
}
