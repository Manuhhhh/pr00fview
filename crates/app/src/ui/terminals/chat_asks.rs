//! What the agent waits for the user to decide: permissions and questions, answered with
//! the pointer or with the keys while the box of the prompt is empty.

use super::*;
use crate::ui::steps::step_around;
use pr00fview_core::domain::session::{Ask, Question};
use std::collections::BTreeSet;

/// Where the keys are on the oldest thing asked.
#[derive(Default)]
pub(in crate::ui) struct Asking {
    ask: Option<(u64, u64)>,
    /// The question being answered, and the option the keys are on.
    at: usize,
    on: usize,
    marked: BTreeSet<usize>,
    /// An arrow chose: without it Enter allows nothing, or a second Enter would.
    moved: bool,
    answers: Vec<String>,
}

impl Asking {
    /// Starts over when what is asked is another thing.
    fn about(&mut self, tab: u64, ask: u64) {
        if self.ask != Some((tab, ask)) {
            *self = Self {
                ask: Some((tab, ask)),
                ..Self::default()
            };
        }
    }

    /// Forgets what is no longer asked: a restarted agent numbers its requests again, and
    /// the arrow pressed for an earlier one must not allow it.
    pub(super) fn heard(&mut self, tab: u64, asks: &[Ask]) {
        if self
            .ask
            .is_some_and(|(of, id)| of == tab && !asks.iter().any(|a| a.id == id))
        {
            *self = Self::default();
        }
    }

    /// Answers the question on screen with what is marked or `picked`, and `written`.
    /// Returns every answer once the last one is given.
    fn give(
        &mut self,
        questions: &[Question],
        picked: Option<usize>,
        written: &str,
    ) -> Option<Vec<String>> {
        let question = questions.get(self.at)?;
        let none = BTreeSet::new();
        let mut given: Vec<&str> = match question.many {
            true => &self.marked,
            false => &none,
        }
        .iter()
        .chain(
            picked
                .iter()
                .filter(|_| !question.many || self.marked.is_empty()),
        )
        .filter_map(|&at| Some(question.options.get(at)?.0.as_str()))
        .collect();
        if !written.is_empty() {
            // Written instead of the option the keys are on, which nobody chose.
            if !question.many || self.marked.is_empty() {
                given.clear();
            }
            given.push(written);
        }
        if given.is_empty() {
            return None;
        }
        self.answers.push(given.join(", "));
        (self.at, self.on) = (self.at + 1, 0);
        self.marked.clear();
        (self.at == questions.len()).then(|| std::mem::take(&mut self.answers))
    }
}

/// Whether the row at `place` is under the keys, at `on`, and whether it is filled.
fn look(place: usize, on: Option<usize>, marked: &BTreeSet<usize>) -> (bool, bool) {
    let cursor = on == Some(place);
    (cursor, cursor || marked.contains(&place))
}

impl ReviewView {
    /// The keys of what is asked; false when the key is for the box.
    pub(super) fn ask_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some((tab, c, input)) = self.chat_talk() else {
            return false;
        };
        let Some(ask) = c.asks.first() else {
            return false;
        };
        let written = input.read(cx).text().trim().to_owned();
        let asking = &mut self.terminals.talks.asking;
        asking.about(tab, ask.id);
        let question = ask.questions.get(asking.at);
        let count = question.map_or(ask.choices.len(), |q| q.options.len());
        // What is being written keeps its keys, but Enter answers a question with it.
        if !written.is_empty() && !(key == "enter" && question.is_some()) {
            return false;
        }
        match key {
            "up" | "left" if count > 0 => {
                // The first arrow lands on a choice without stepping over it.
                if asking.moved || question.is_some() {
                    asking.on = step_around(asking.on, -1, count);
                }
                asking.moved = true;
            }
            "down" | "right" if count > 0 => {
                if asking.moved || question.is_some() {
                    asking.on = step_around(asking.on, 1, count);
                }
                asking.moved = true;
            }
            "space" if question.is_some_and(|q| q.many) => {
                if !asking.marked.remove(&asking.on) {
                    asking.marked.insert(asking.on);
                }
            }
            "enter" if question.is_some() => {
                let picked = (written.is_empty() && count > 0).then_some(asking.on);
                if let Some(answers) = asking.give(&ask.questions, picked, &written) {
                    self.reply(tab, ask.id, answers);
                }
                input.update(cx, |input, cx| input.reset("", cx));
            }
            "enter" if asking.moved => {
                if let Some(choice) = ask.choices.get(asking.on) {
                    self.answer(tab, ask.id, choice.id.clone());
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// An option of a question was pressed: it answers its own card, never with the draft.
    fn press_option(&mut self, tab: u64, ask: &Ask, place: usize, cx: &mut Context<Self>) {
        let asking = &mut self.terminals.talks.asking;
        asking.about(tab, ask.id);
        asking.on = place;
        if ask.questions.get(asking.at).is_some_and(|q| q.many) {
            if !asking.marked.remove(&place) {
                asking.marked.insert(place);
            }
        } else if let Some(answers) = asking.give(&ask.questions, Some(place), "") {
            self.reply(tab, ask.id, answers);
        }
        cx.notify();
    }

    fn answer(&mut self, tab: u64, ask: u64, choice: String) {
        self.terminals.talks.asking = Asking::default();
        let answer = AgentCommand::Answer { tab, ask, choice };
        self.terminals.command(Command::Agent(answer));
    }

    fn reply(&mut self, tab: u64, ask: u64, answers: Vec<String>) {
        self.terminals.talks.asking = Asking::default();
        let reply = AgentCommand::Reply { tab, ask, answers };
        self.terminals.command(Command::Agent(reply));
    }

    /// The card of a permission or of a question; `first` takes the keys.
    pub(super) fn ask_card(&self, tab: u64, ask: &Ask, first: bool, cx: &mut Context<Self>) -> Div {
        let id = ask.id;
        let asking = &self.terminals.talks.asking;
        // Any card pressed holds its own answers, the oldest one or not.
        let held = asking.ask == Some((tab, id));
        let (at, on) = if held { (asking.at, asking.on) } else { (0, 0) };
        // A permission shows no choice until an arrow makes one.
        let chosen = !ask.questions.is_empty() || (held && asking.moved);
        let card = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(zpx(6.))
            .p(zpx(10.))
            .border_1()
            .border_color(rgb(ink::amber()))
            .rounded(zpx(8.));
        let on = (first && chosen).then_some(on);
        let none = BTreeSet::new();
        let marked = if held { &asking.marked } else { &none };
        // A full-width row per choice, so that what explains it wraps under its name.
        let option = |place: usize, name: String, about: &str, color: u32| {
            let (cursor, filled) = look(place, on, marked);
            let line = if cursor { ink::amber() } else { ink::line() };
            div()
                .id(("agent-choice", id as usize * 64 + place))
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(zpx(2.))
                .px(zpx(10.))
                .py(zpx(6.))
                .border_1()
                .border_color(rgb(line))
                .rounded(zpx(6.))
                .cursor_pointer()
                .when(filled, |el| el.bg(rgb(ink::selected())))
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(
                    div()
                        .min_w_0()
                        .text_size(zpx(12.))
                        .text_color(rgb(color))
                        .child(name),
                )
                .when(!about.is_empty(), |el| {
                    el.child(
                        div()
                            .min_w_0()
                            .text_size(zpx(12.))
                            .text_color(rgb(ink::muted()))
                            .child(about.to_owned()),
                    )
                })
        };
        let hint = |text: &'static str| {
            div()
                .text_size(zpx(11.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let Some(question) = ask.questions.get(at) else {
            let choices = ask.choices.iter().enumerate().map(|(place, choice)| {
                let choice_id = choice.id.clone();
                let color = if choice.allows {
                    Reply::Accept.color()
                } else {
                    Reply::Cancel.color()
                };
                option(place, choice.name.clone(), "", color)
                    .on_click(cx.listener(move |v, _, _, _| v.answer(tab, id, choice_id.clone())))
            });
            return card
                .child(
                    div()
                        .text_color(rgb(ink::amber()))
                        .child(tr("El agente pide permiso:", "The agent asks permission:")),
                )
                .child(
                    div()
                        .id(("agent-ask", id as usize))
                        .min_w_0()
                        .max_h(zpx(240.))
                        .overflow_y_scroll()
                        .child(ask.title.clone()),
                )
                .children(choices)
                .children(first.then(|| {
                    hint(tr(
                        "Elegí con las flechas y confirmá con Enter, con la caja vacía",
                        "Choose with the arrows and confirm with Enter, with the box empty",
                    ))
                }));
        };
        let many = question.many;
        let options = question
            .options
            .iter()
            .enumerate()
            .map(|(place, (name, about))| {
                let mark = match many {
                    true if marked.contains(&place) => "☑ ",
                    true => "☐ ",
                    false => "",
                };
                let pressed = ask.clone();
                option(place, format!("{mark}{name}"), about, ink::amber()).on_click(
                    cx.listener(move |v, _, _, cx| v.press_option(tab, &pressed, place, cx)),
                )
            });
        let count = ask.questions.len();
        let step = (count > 1).then(|| format!("{}/{count} · ", at + 1));
        card.child(div().text_color(rgb(ink::amber())).child(format!(
            "{}{}",
            step.unwrap_or_default(),
            question.text
        )))
        .children(options)
        .children(first.then(|| {
            hint(match many {
                true => tr(
                    "Espacio marca, Enter confirma; o escribí otra respuesta y apretá Enter",
                    "Space marks, Enter confirms; or write another answer and press Enter",
                ),
                false => tr(
                    "Flechas y Enter; o escribí otra respuesta y apretá Enter",
                    "Arrows and Enter; or write another answer and press Enter",
                ),
            })
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_under_the_keys_stands_out_and_marked_rows_stay_filled() {
        let marked = BTreeSet::from([1]);
        assert_eq!(look(0, Some(0), &marked), (true, true));
        assert_eq!(look(1, Some(0), &marked), (false, true));
        assert_eq!(look(2, Some(0), &marked), (false, false));
        // A permission before any arrow, or a later card, has no row under the keys.
        assert_eq!(look(0, None, &BTreeSet::new()), (false, false));
    }

    #[test]
    fn answers_are_given_one_question_at_a_time() {
        let question = |many| Question {
            text: "q".into(),
            options: vec![("a".into(), String::new()), ("b".into(), String::new())],
            many,
        };
        let asked = [question(false), question(true)];
        let mut asking = Asking::default();
        asking.about(1, 2);
        assert_eq!(asking.give(&asked, Some(1), ""), None);
        asking.marked.extend([0, 1]);
        assert_eq!(
            asking.give(&asked, Some(0), "other"),
            Some(vec!["b".into(), "a, b, other".into()])
        );
        asking.about(1, 3);
        // A request that is gone takes its arrow with it, so its number can come again.
        asking.moved = true;
        asking.heard(2, &[]);
        assert!(asking.moved);
        asking.heard(1, &[]);
        assert!(!asking.moved && asking.ask.is_none());
        asking.about(1, 3);
        assert_eq!(
            asking.give(&asked[..1], None, "own"),
            Some(vec!["own".into()])
        );
    }
}
