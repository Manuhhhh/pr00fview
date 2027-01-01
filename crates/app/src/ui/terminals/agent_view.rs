//! The integrated agent of a tab: its conversation, the permissions it asks and the box for
//! the next prompt. What it says is shown, never taken as evidence.
use super::*;
use crate::ui::markdown;
use crate::ui::theme::{self, Face, ink};
use gpui::{
    AnyElement, ClipboardEntry, Div, Focusable, ImageFormat, MouseButton, PathPromptOptions,
    Stateful,
};
use pr00fview_core::domain::markdown::Block;
use pr00fview_core::domain::prompt::{self, Attached};
use pr00fview_core::{
    domain::{
        agent::Agent,
        session::{Conversation, Entry, Past, Phase, ToolState, Usage, YOLO},
    },
    ports::terminal::AgentCommand,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{collections::HashSet, path::PathBuf, rc::Rc, sync::Arc};

mod compact;
mod composer;
mod menus;
use menus::Opened;
pub(in crate::ui) use menus::{Menu, modes};

/// Closer to the end than this, new text keeps the end in sight.
const AT_END: f32 = 40.;
/// How long a second Escape cancels the turn.
const AGAIN: Duration = Duration::from_secs(2);
/// How long Compact waits for its second click.
const COMPACT_ASKED: Duration = Duration::from_secs(2);
/// How often the sign of a turn under way moves.
const TICK: Duration = Duration::from_millis(150);
/// How wide the conversation and the box for the next prompt get.
const COLUMN: f32 = 760.;

/// The integrated sessions as this window shows them.
#[derive(Default)]
pub(in crate::ui) struct Talks {
    /// The conversation of the tab on screen.
    pub(in crate::ui) shown: Option<(u64, Arc<Conversation>)>,
    /// What is being written for each tab.
    pub(in crate::ui) prompts: HashMap<u64, Entity<Editor>>,
    /// Tab owning the rendered history, even while the panel is hidden.
    rendered: Option<u64>,
    /// Markdown and its source text, keyed by position before history trimming.
    read: HashMap<usize, (String, Rc<Vec<Block>>)>,
    /// The blocks of those messages that are fading in, by entry and place in it.
    arrived: Arrived,
    /// The files to go with the next prompt of each tab.
    pub(super) attached: HashMap<u64, Vec<Attached>>,
    /// By tab: the number of the last image pasted into the box.
    pub(super) marks: HashMap<u64, u32>,
    /// Pasted images of each tab still being written.
    pub(in crate::ui) saving: HashMap<u64, usize>,
    /// Messages are being read off the window's thread.
    reading: bool,
    /// The groups of tools shown whole, by the id of their first one.
    open: HashSet<String>,
    /// Expanded system lines, by prompt and line within it.
    expanded: HashSet<(usize, usize)>,
    pub(in crate::ui) scroll: ScrollHandle,
    /// The prompts `/undo` shows to go back to.
    pub(super) wheel: Option<super::chat_undo::Wheel>,
    /// By tab: the prompt being gone back to, until the agent says it did.
    pub(super) going_back: HashMap<u64, super::chat_undo::Back>,
    /// The list open over the box, and the row the keys are on.
    menu: Option<Opened>,
    /// The row the keys are on, and the text it was chosen for.
    chosen: Option<(usize, String)>,
    /// What was typed to narrow the list of models.
    search: String,
    /// The text whose commands the user closed with Escape.
    hidden: Option<String>,
    /// The conversations that can be continued, as last read.
    past: Vec<Past>,
    menu_scroll: ScrollHandle,
    /// What is selected in the conversation.
    pub(in crate::ui) marked: super::chat_select::Marked,
    pub(in crate::ui) preview: Option<super::chat_select::Preview>,
    /// The tab whose turn Escape was pressed once on, and when.
    armed: Option<(u64, Instant)>,
    /// The tab whose Compact was clicked once, and when: a second click compacts.
    compact_asked: Option<(u64, Instant)>,
    pub(in crate::ui) compact_settings: compact::Settings,
    /// Session, rewind count and prompt index last attempted in each tab.
    compact_attempts: HashMap<u64, (Option<String>, u64, usize)>,
    /// By tab: how often the queue had been taken back when it was asked back again.
    editing: HashMap<u64, u64>,
    pub(super) asking: super::chat_asks::Asking,
    /// Something new is asked: the keys go to it once it is drawn.
    pub(super) summoned: std::cell::Cell<bool>,
    /// The view is redrawn for the time a turn has been under way.
    ticking: bool,
}

/// When each fading block arrived, and how long it waits for the ones before it.
type Arrived = HashMap<(usize, usize), (Instant, Duration)>;

/// The blocks that arrive together appear one after another.
const STAGGER: Duration = Duration::from_millis(90);

fn arrive(arrived: &mut Arrived, entry: usize, blocks: std::ops::Range<usize>, now: Instant) {
    for (nth, block) in blocks.enumerate() {
        arrived.insert((entry, block), (now, STAGGER * nth.min(10) as u32));
    }
}

/// How long `block` waits before it fades in, while it has not finished doing it.
fn fading(arrived: &Arrived, block: (usize, usize)) -> Option<Duration> {
    let (since, wait) = arrived.get(&block)?;
    (since.elapsed() < *wait + markdown::FADE).then_some(*wait)
}

/// Scroll targets are group indices, but a message keeps its original position.
fn entry_keys(chat: &Conversation) -> std::ops::Range<usize> {
    chat.dropped..chat.dropped.saturating_add(chat.entries.len())
}

impl Talks {
    fn retain_history(&mut self, tab: u64, chat: &Conversation) {
        let same = self.rendered.replace(tab) == Some(tab);
        let range = entry_keys(chat);
        let kept = |key: &usize| same && range.contains(key);
        self.read.retain(|key, _| kept(key));
        self.arrived.retain(|(key, _), _| kept(key));
        self.expanded.retain(|(key, _)| kept(key));
    }
}

#[cfg(test)]
mod fade_tests {
    use super::*;

    #[test]
    fn tool_calls_keep_render_keys_when_history_rolls_over() {
        use pr00fview_core::domain::session::Happened;

        let mut chat = Conversation::default();
        let tool = |n: usize| Happened::Tool {
            id: n.to_string(),
            title: Some("read".into()),
            state: None,
        };
        // Fill the history so the next call evicts one entry.
        for n in 0..298 {
            chat.apply(tool(n));
        }
        chat.entries
            .push(Entry::Prompt("[Pr00fview] keep open".into()));
        chat.apply(Happened::Said {
            message: "reply".into(),
            text: "already shown".into(),
        });
        let mut keys = entry_keys(&chat).rev();
        let message = keys.next().unwrap();
        let notice = keys.next().unwrap();
        let mut talks = Talks::default();
        talks.retain_history(1, &chat);
        talks.expanded.insert((notice, 0));
        let blocks = Rc::new(Vec::new());
        talks
            .read
            .insert(message, ("already shown".into(), blocks.clone()));
        let start = Instant::now();
        arrive(&mut talks.arrived, message, 0..1, start);
        chat.apply(tool(300));
        assert_eq!(chat.dropped, 1);
        talks.retain_history(1, &chat);
        let mut keys = entry_keys(&chat).rev().skip(1);
        let kept = keys.next().unwrap();
        assert!(talks.expanded.contains(&(keys.next().unwrap(), 0)));
        assert!(Rc::ptr_eq(&talks.read[&kept].1, &blocks));
        assert_eq!(talks.arrived[&(kept, 0)].0, start);
        talks.retain_history(2, &chat);
        assert!(talks.expanded.is_empty() && talks.read.is_empty() && talks.arrived.is_empty());
    }

    #[test]
    fn integrated_blocks_that_arrive_together_fade_one_after_another() {
        let mut arrived = Arrived::new();
        arrive(&mut arrived, 3, 1..3, Instant::now());
        assert_eq!(fading(&arrived, (3, 0)), None, "it was already there");
        assert_eq!(fading(&arrived, (3, 1)), Some(Duration::ZERO));
        assert_eq!(fading(&arrived, (3, 2)), Some(STAGGER));
        let long_ago = Instant::now() - Duration::from_secs(5);
        arrive(&mut arrived, 4, 0..1, long_ago);
        assert_eq!(fading(&arrived, (4, 0)), None, "it has faded in");
    }
}

/// One share of a limit as a small bar; the pointer over it says more.
fn meter(id: &'static str, label: &str, percent: u64, about: String) -> Stateful<Div> {
    let color = match percent {
        80.. => ink::amber(),
        _ => ink::muted(),
    };
    let fill = div()
        .h_full()
        .rounded_full()
        .bg(rgb(color))
        .w(gpui::relative(percent.min(100) as f32 / 100.));
    row()
        .id(id)
        .gap(zpx(5.))
        .child(note(label.to_owned(), ink::muted()))
        .child(
            div()
                .w(zpx(44.))
                .h(zpx(5.))
                .rounded_full()
                .bg(rgb(ink::selected()))
                .child(fill),
        )
        .child(note(format!("{percent}%"), color))
        .tooltip(move |_, cx| {
            let about = about.clone().into();
            cx.new(|_| super::list::Name(about)).into()
        })
}

fn context_tokens(context: u64, window: u64) -> String {
    use crate::ui::ai::token_count;
    let used = token_count(context);
    if window == 0 {
        format!("{used} tokens")
    } else {
        format!("{used} / {} tokens", token_count(window))
    }
}

/// What is shown of the use so far; nothing that the agent did not say.
fn used(usage: Usage) -> Vec<AnyElement> {
    let mut said = Vec::new();
    if usage.cost > 0 {
        let cost = format!("${:.2}", usage.cost as f64 / 1e6);
        said.push(note(cost, ink::muted()).into_any_element());
    }
    if usage.context > 0 || usage.window > 0 {
        let tokens = context_tokens(usage.context, usage.window);
        if usage.window > 0 {
            let percent =
                (u128::from(usage.context) * 100 / u128::from(usage.window)).min(100) as u64;
            let about = localize!(
                "Contexto usado: {tokens} ({percent}%)",
                "Context used: {tokens} ({percent}%)"
            );
            let label = tr("Contexto", "Context");
            said.push(
                meter("usage-context", label, percent, about)
                    .child(note(tokens, ink::muted()))
                    .into_any_element(),
            );
        } else {
            said.push(note(tokens, ink::muted()).into_any_element());
        }
    }
    let now = seconds();
    let limits = [
        (
            "usage-five-hours",
            tr("5 h", "5h"),
            tr("Límite de 5 horas", "5-hour limit"),
            usage.five_hour,
            usage.five_hour_resets,
        ),
        (
            "usage-week",
            tr("Semana", "Week"),
            tr("Límite semanal", "Weekly limit"),
            usage.weekly,
            usage.weekly_resets,
        ),
    ];
    for (id, label, name, percent, resets) in limits {
        let Some(percent) = percent else {
            continue;
        };
        let about = format!("{name}: {percent}%");
        let about = match left(resets, now) {
            Some(time) => localize!("{about} (reinicia en {time})", "{about} (resets in {time})"),
            None => about,
        };
        said.push(meter(id, label, percent.into(), about).into_any_element());
    }
    said
}

/// How long something has been going on.
fn elapsed(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        _ => format!("{}m {:02}s", seconds / 60, seconds % 60),
    }
}

/// How long until a limit starts over, when the agent says when.
fn left(resets: u64, now: u64) -> Option<String> {
    let minutes = resets.checked_sub(now).filter(|_| resets > 0)? / 60;
    Some(match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, minutes) => format!("{minutes}m"),
        (0, hours, minutes) => format!("{hours}h {minutes:02}m"),
        (days, hours, _) => format!("{days}d {hours}h"),
    })
}

/// The subagents at work, which may go on after the turn.
fn subagents(c: &Conversation) -> Div {
    let now = seconds();
    div()
        .flex()
        .flex_col()
        .gap(zpx(4.))
        .children(c.subagents.iter().map(|s| {
            let time = (s.since > 0).then(|| elapsed(now.saturating_sub(s.since)));
            let said = [Some(s.title.clone()), Some(s.doing.clone()), time];
            let said: Vec<String> = said
                .into_iter()
                .flatten()
                .filter(|p| !p.is_empty())
                .collect();
            row()
                .min_w_0()
                .gap(zpx(8.))
                .text_size(zpx(12.))
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(ink::amber()))
                        .child(match s.command {
                            true => tr("En segundo plano", "Background"),
                            false => tr("Subagente", "Subagent"),
                        }),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(ink::muted()))
                        .child(said.join(" · ")),
                )
        }))
}

/// The sign of a turn under way: what it does now, and for how long.
fn working(c: &Conversation, armed: bool, leaves: bool) -> Div {
    let doing = match c.entries.last() {
        _ if c.compacting => tr("Compactando…", "Compacting…"),
        Some(Entry::Tool {
            state: ToolState::Running,
            ..
        }) => tr("Ejecutando…", "Running…"),
        Some(Entry::Message { .. }) => tr("Escribiendo…", "Writing…"),
        _ => tr("Pensando…", "Thinking…"),
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    // One dot after another lights up.
    let lit = (now.as_millis() / 300 % 3) as usize;
    let dots = (0..3).map(|dot| {
        let color = if dot == lit {
            ink::amber()
        } else {
            ink::border()
        };
        div().size(zpx(5.)).rounded_full().bg(rgb(color))
    });
    let time = (c.since > 0).then(|| elapsed(now.as_secs().saturating_sub(c.since)));
    row()
        .gap(zpx(8.))
        .child(row().gap(zpx(3.)).children(dots))
        .child(note(doing, ink::muted()))
        .children(time.map(|time| note(time, ink::muted())))
        .children((leaves && c.runs_command()).then(|| {
            let how = tr("Ctrl+B: segundo plano", "Ctrl+B: run in background");
            note(how, ink::muted())
        }))
        .children(armed.then(|| {
            let again = tr("Esc otra vez para cancelar", "Press Esc again to cancel");
            note(again, ink::amber())
        }))
}

/// A file as it is shown: an image by its picture, anything else by its name.
fn file_card(
    id: impl Into<gpui::ElementId>,
    one: &Attached,
    action: &'static str,
) -> Stateful<Div> {
    let name = match one.number {
        Some(number) => prompt::mark(number),
        None => {
            let name = one.file.file_name().unwrap_or(one.file.as_os_str());
            name.to_string_lossy().into_owned()
        }
    };
    div()
        .id(id)
        .flex()
        .flex_col()
        .items_center()
        .gap(zpx(2.))
        .p(zpx(4.))
        .rounded(zpx(8.))
        .border_1()
        .border_color(rgb(ink::border()))
        .bg(rgb(ink::panel()))
        .text_size(zpx(11.))
        .text_color(rgb(ink::muted()))
        .when(prompt::is_image(&one.file), |el| {
            el.child(
                gpui::img(one.file.clone())
                    .size(zpx(72.))
                    .rounded(zpx(4.))
                    .object_fit(gpui::ObjectFit::Cover),
            )
        })
        .child(format!("{name} {action}").trim().to_owned())
}

/// A message that was sent, as what the user wrote and the lines Pr00fview said in it.
pub(super) fn notices(message: &str) -> (String, Vec<&str>) {
    let ours = |line: &str| line.trim_start().starts_with(SYSTEM);
    let (said, rest): (Vec<&str>, Vec<&str>) = message.lines().partition(|line| ours(line));
    if said.is_empty() {
        return (message.to_owned(), said);
    }
    let mut written = rest.join("\n");
    while written.contains("\n\n\n") {
        written = written.replace("\n\n\n", "\n\n");
    }
    let said = said.into_iter().map(str::trim).collect();
    (written.trim_matches('\n').to_owned(), said)
}

/// What the lines Pr00fview writes to an agent start with.
const SYSTEM: &str = "[Pr00fview]";

fn system_label() -> &'static str {
    tr("Pr00fview · aviso del sistema", "Pr00fview · system notice")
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

fn seconds() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |since| since.as_secs())
}

fn tool(
    title: &str,
    state: ToolState,
    since: u64,
    took: Option<u64>,
    mono: gpui::SharedString,
) -> Div {
    let kind = state;
    let (state, color) = match state {
        ToolState::Pending => (tr("pendiente", "pending"), ink::muted()),
        ToolState::Running => (tr("en curso", "running"), ink::amber()),
        ToolState::Done => (tr("terminó", "done"), ink::muted()),
        ToolState::Failed => (tr("falló", "failed"), ink::red()),
    };
    let running = matches!(kind, ToolState::Running) && since > 0;
    let time = took.or(running.then(|| seconds().saturating_sub(since)));
    let state = match time {
        Some(time) => format!("{state} · {}", elapsed(time)),
        None => state.to_owned(),
    };
    row()
        .items_start()
        .min_w_0()
        .gap(zpx(8.))
        .py(zpx(2.))
        .text_size(zpx(12.))
        .child(div().flex_none().text_color(rgb(color)).child(state))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(mono)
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
        self.follow_chat();
        self.terminals.talks.prompts.entry(tab).or_insert_with(|| {
            let input = cx.new(Editor::message_box);
            cx.subscribe(&input, move |v, input, _: &editor::TextChanged, cx| {
                let root = v
                    .terminals
                    .sessions
                    .all()
                    .iter()
                    .find(|s| s.tabs.iter().any(|t| t.id == tab))
                    .map(|s| s.cwd.clone());
                v.update_mentions(&input, root, cx);
            })
            .detach();
            input
        });
        self.take_back(tab, &conversation, cx);
        self.went_back(tab, &conversation, cx);
        let talks = &mut self.terminals.talks;
        let (other, turned) = talks.shown.as_ref().map_or((false, false), |(on, c)| {
            let other = *on != tab
                || conversation.dropped < c.dropped
                || entry_keys(&conversation).end < entry_keys(c).end;
            (other, other || c.since != conversation.since)
        });
        talks.retain_history(tab, &conversation);
        if other {
            talks.marked.clear();
            talks.preview = None;
            talks.arrived.clear();
        }
        // An Escape pressed for a turn says nothing about the next one.
        if turned || conversation.phase != Phase::Working {
            talks.armed = None;
        }
        let asked = conversation.asks.first().map(|ask| ask.id);
        let before = talks.shown.as_ref().filter(|(on, _)| *on == tab);
        if asked.is_some() && asked != before.and_then(|(_, c)| c.asks.first().map(|ask| ask.id)) {
            talks.summoned.set(true);
        }
        if other || conversation.phase != Phase::Ready || !conversation.asks.is_empty() {
            talks.wheel = None;
        }
        let working = conversation.phase == Phase::Working;
        let candidate = (!other)
            .then(|| talks.compact_candidate(tab, &conversation))
            .flatten();
        talks.shown = Some((tab, conversation));
        if let Some(at) = candidate {
            self.check_compaction(tab, at, cx);
        } else if other || self.terminals.talks.compact_settings.unloaded() {
            self.refresh_compact_settings(cx);
        }
        self.read_messages(cx);
        if working || !self.chat_idle() {
            self.tick_chat(cx);
        }
    }

    /// Writes in the box what was taken back from the queue, before what it held.
    fn take_back(&mut self, tab: u64, now: &Conversation, cx: &mut Context<Self>) {
        let talks = &mut self.terminals.talks;
        let Some(&seen) = talks.editing.get(&tab) else {
            return;
        };
        // With nothing left to take, all of it was sent meanwhile.
        let taken = now.reclaims > seen;
        if !taken && !now.queued.is_empty() {
            return;
        }
        talks.editing.remove(&tab);
        if !taken {
            let late = tr(
                "El mensaje ya se había enviado",
                "The message was already sent",
            );
            self.notice = Some(late.into());
        } else if let Some(input) = talks.prompts.get(&tab).cloned() {
            self.write_back(tab, &now.reclaimed, &input, cx);
        }
    }

    /// Writes `taken` in the box of `tab`, before what it holds.
    pub(super) fn write_back(
        &mut self,
        tab: u64,
        taken: &[String],
        input: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) {
        let talks = &mut self.terminals.talks;
        let held = talks.attached.remove(&tab).unwrap_or_default();
        let draft = input.read(cx).text().to_owned();
        let (text, files) = prompt::merge(taken, &draft, &held);
        let last = files.iter().filter_map(|a| a.number).max();
        talks.marks.insert(tab, last.unwrap_or(0));
        talks.attached.insert(tab, files);
        input.update(cx, |input, cx| {
            input.reset("", cx);
            input.type_text(&text, cx);
        });
    }

    /// Whether no subagent of the conversation on screen is at work.
    fn chat_idle(&self) -> bool {
        let shown = self.terminals.talks.shown.as_ref();
        shown.is_none_or(|(_, c)| c.subagents.is_empty())
    }

    /// Redraws while the turn on screen goes on.
    fn tick_chat(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.terminals.talks.ticking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let goes_on = this.update(cx, |v, cx| {
                    // Nobody watches it once another tab or view is in front.
                    let seen = (v.terminals.shown || v.terminals.docked)
                        .then(|| v.integrated_tab())
                        .flatten();
                    let talks = &mut v.terminals.talks;
                    let working = talks.shown.as_ref().is_some_and(|(on, c)| {
                        let busy = c.phase == Phase::Working || !c.subagents.is_empty();
                        Some(*on) == seen && busy
                    });
                    talks.ticking = working;
                    cx.notify();
                    working
                });
                if !goes_on.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }
    /// Whether Compact of `tab` waits for its second click.
    pub(in crate::ui) fn asks_to_compact(&self, tab: u64) -> bool {
        matches!(self.terminals.talks.compact_asked, Some((asked, _)) if asked == tab)
    }

    pub(in crate::ui) fn forget_compact(&mut self, cx: &mut Context<Self>) {
        if self.terminals.talks.compact_asked.take().is_some() {
            cx.notify();
        }
    }

    /// The first click asks, for two seconds; the second one compacts.
    pub(in crate::ui) fn compact_click(&mut self, tab: u64, cx: &mut Context<Self>) {
        if self.asks_to_compact(tab) {
            self.forget_compact(cx);
            self.send_compact(tab);
            return;
        }
        let asked = (tab, Instant::now());
        self.terminals.talks.compact_asked = Some(asked);
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(COMPACT_ASKED).await;
            let _ = view.update(cx, |view, cx| {
                // A later question keeps its own time.
                if view.terminals.talks.compact_asked == Some(asked) {
                    view.forget_compact(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Escape on a turn under way: the first says so, a second one soon after stops it.
    fn escape_turn(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab, c, _)) = self.chat_talk() else {
            return false;
        };
        if c.phase != Phase::Working {
            return false;
        }
        let talks = &mut self.terminals.talks;
        let again = talks
            .armed
            .take()
            .is_some_and(|(armed, at)| armed == tab && at.elapsed() < AGAIN);
        if again {
            self.terminals
                .command(Command::Agent(AgentCommand::Cancel { tab }));
        } else {
            talks.armed = Some((tab, Instant::now()));
        }
        cx.notify();
        true
    }

    /// Keeps the end of the conversation in view for who was reading it.
    fn follow_chat(&self) {
        let scroll = &self.terminals.talks.scroll;
        if scroll.offset().y <= -scroll.max_offset().y + zpx(AT_END) {
            scroll.scroll_to_bottom();
        }
    }

    /// Reads as Markdown, one batch at a time, the messages on screen that changed.
    fn read_messages(&mut self, cx: &mut Context<Self>) {
        let talks = &mut self.terminals.talks;
        let Some((tab, conversation)) = &talks.shown else {
            return;
        };
        if talks.reading {
            return;
        }
        let tab = *tab;
        let stale: Vec<(usize, String)> = entry_keys(conversation)
            .zip(&conversation.entries)
            .filter_map(|(at, entry)| match entry {
                Entry::Message { text, .. } => Some((at, text)),
                _ => None,
            })
            .filter(|(at, text)| talks.read.get(at).is_none_or(|read| read.0 != **text))
            .map(|(at, text)| (at, text.clone()))
            .collect();
        if stale.is_empty() {
            return;
        }
        talks.reading = true;
        let markdown = self.services.markdown;
        let read = cx.background_executor().spawn(async move {
            let read = stale.into_iter().map(|(at, text)| {
                let blocks = markdown(&text);
                (at, text, blocks)
            });
            read.collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |v, cx| {
                v.terminals.talks.reading = false;
                // What was read makes it taller than when it arrived.
                v.follow_chat();
                let talks = &mut v.terminals.talks;
                // Only what is said while watched fades: not what was already there.
                let live = talks
                    .shown
                    .as_ref()
                    .is_some_and(|(_, c)| c.phase == Phase::Working)
                    && !super::super::settings::reduced_motion();
                let now = Instant::now();
                for (at, text, blocks) in read {
                    // Another snapshot may have arrived while Markdown was being read.
                    if !talks
                        .shown
                        .as_ref()
                        .is_some_and(|(on, chat)| *on == tab && entry_keys(chat).contains(&at))
                    {
                        continue;
                    }
                    let before = talks.read.get(&at).filter(|r| text.starts_with(&r.0));
                    let before = before.map_or(0, |r| r.1.len());
                    if live {
                        arrive(&mut talks.arrived, at, before..blocks.len(), now);
                    }
                    talks.read.insert(at, (text, Rc::new(blocks)));
                }
                v.read_messages(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The conversation of the tab on screen and the box of its next prompt.
    pub(super) fn chat_talk(&self) -> Option<(u64, Arc<Conversation>, Entity<Editor>)> {
        let tab = self.integrated_tab()?;
        let talks = &self.terminals.talks;
        let (shown, conversation) = talks.shown.as_ref()?;
        let input = talks.prompts.get(&tab)?;
        (*shown == tab).then(|| (tab, conversation.clone(), input.clone()))
    }

    fn said(&self, at: usize, place: usize, group: &[Entry], cx: &mut Context<Self>) -> AnyElement {
        match &group[0] {
            Entry::Prompt(text) => {
                let (written, system) = notices(text);
                let system: Vec<_> = system
                    .iter()
                    .enumerate()
                    .map(|(n, line)| self.system_notice(at, (place, n), line, cx))
                    .collect();
                let (body, files) = prompt::split(&written);
                let body = (!body.is_empty()).then(|| {
                    let links = chat_select::mentions(body);
                    let style = gpui::HighlightStyle {
                        color: Some(rgb(ink::blue()).into()),
                        underline: Some(gpui::UnderlineStyle {
                            thickness: px(1.),
                            ..Default::default()
                        }),
                        ..Default::default()
                    };
                    let styles = links
                        .iter()
                        .map(|(range, _)| (range.clone(), style))
                        .collect();
                    div()
                        .min_w_0()
                        .max_w(zpx(COLUMN * 0.8))
                        .px(zpx(14.))
                        .py(zpx(8.))
                        .rounded(zpx(12.))
                        .bg(rgb(ink::selected()))
                        .child(self.selectable(
                            &cx.entity(),
                            (place, 0),
                            body.to_owned().into(),
                            styles,
                            links,
                            |text| text.into_any_element(),
                        ))
                });
                let cards = files
                    .iter()
                    .enumerate()
                    .map(|(file, one)| file_card(("agent-sent-file", file), one, ""));
                let sent = (body.is_some() || !files.is_empty()).then(|| {
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(zpx(6.))
                        .children(body)
                        .child(row().gap(zpx(6.)).flex_wrap().justify_end().children(cards))
                });
                div()
                    .id(("agent-prompt-entry", place))
                    .flex()
                    .flex_col()
                    .gap(zpx(6.))
                    .py(zpx(8.))
                    .children(sent)
                    .children(system)
                    .into_any_element()
            }
            Entry::Message { text, .. } => div()
                .id(("agent-message", place))
                .min_w_0()
                .child(
                    match self.terminals.talks.read.get(&place).filter(|read| {
                        // While it grows, what was read of its start stands.
                        text.starts_with(&read.0)
                    }) {
                        Some((_, blocks)) => {
                            let arrived = &self.terminals.talks.arrived;
                            let fading = |block| fading(arrived, (place, block));
                            markdown::message(self, at, blocks, (cx.entity(), place), fading)
                        }
                        // Not shown raw first, only to fade in once read.
                        None if !super::super::settings::reduced_motion()
                            && self.terminals.talks.shown.as_ref().is_some_and(|(_, c)| {
                                c.phase == Phase::Working
                                    && Some(place) == entry_keys(c).next_back()
                            }) =>
                        {
                            div()
                        }
                        None => div().child(text.clone()),
                    },
                )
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
                                // Its header stays in view, however long it is.
                                v.terminals.talks.scroll.scroll_to_item(at);
                                cx.notify();
                            })),
                    )
                    .when(open, |el| {
                        el.pl(zpx(2.))
                            .children(group.iter().filter_map(|entry| match entry {
                                Entry::Tool {
                                    title,
                                    state,
                                    since,
                                    took,
                                    ..
                                } => {
                                    let mono = theme::family(Face::Text, self.mono);
                                    Some(tool(title, *state, *since, *took, mono))
                                }
                                _ => None,
                            }))
                    })
                    .into_any_element()
            }
            Entry::Notice(text) => note(text.clone(), ink::amber()).into_any_element(),
            Entry::Compacted { before, after } => {
                let (before, after) = (before / 1000, after / 1000);
                let mark = localize!(
                    "Conversación compactada: {before}k → {after}k tokens",
                    "Conversation compacted: {before}k → {after}k tokens"
                );
                row()
                    .gap(zpx(8.))
                    .child(div().flex_1().h(px(1.)).bg(rgb(ink::line())))
                    .child(note(mark, ink::muted()))
                    .child(div().flex_1().h(px(1.)).bg(rgb(ink::line())))
                    .into_any_element()
            }
        }
    }

    /// A line Pr00fview wrote to the agent: folded, and nothing like what the user says.
    fn system_notice(
        &self,
        at: usize,
        key: (usize, usize),
        line: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let open = self.terminals.talks.expanded.contains(&key);
        let text = line.strip_prefix(SYSTEM).unwrap_or(line).trim().to_owned();
        let mark = if open { Icon::Down } else { Icon::Next };
        let header = row()
            .min_w_0()
            .gap(zpx(6.))
            .child(icon(mark, ink::muted()))
            .child(div().flex_none().child(system_label()))
            .when(!open, |el| {
                el.child(div().flex_1().min_w_0().truncate().child(text.clone()))
            });
        div()
            .id(("agent-system-notice", key.1))
            .min_w_0()
            .px(zpx(10.))
            .py(zpx(4.))
            .border_l_2()
            .border_color(rgb(ink::blue()))
            .text_size(zpx(12.))
            .text_color(rgb(ink::muted()))
            .cursor_pointer()
            .hover(|s| s.text_color(rgb(ink::white())))
            .child(header)
            .when(open, |el| el.child(div().pt(zpx(4.)).child(text)))
            .on_click(cx.listener(move |v, _, _, cx| {
                let open = &mut v.terminals.talks.expanded;
                if !open.remove(&key) {
                    open.insert(key);
                }
                v.terminals.talks.scroll.scroll_to_item(at);
                cx.notify();
            }))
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
        // Choosing a tab gives the keys to the terminal; here they belong to the prompt. What
        // is asked also takes them from the window, never from another box being written in.
        if let Some(input) = input
            && (talks.summoned.take()
                && (self.focus.is_focused(window) || window.focused(cx).is_none())
                || self.terminals.focus.is_focused(window))
        {
            let focus = input.focus_handle(cx);
            cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        }
        let entries = conversation.map_or(&[][..], |c| &c.entries);
        talks.marked.repaint();
        let empty = entries.is_empty();
        let mut place = conversation.map_or(0, |c| c.dropped);
        let said: Vec<Div> = groups(entries)
            .enumerate()
            .map(|(at, group)| {
                let said = column(self.said(at, place, group, cx));
                place = place.saturating_add(group.len());
                said
            })
            .collect();
        let working = conversation
            .filter(|c| c.phase == Phase::Working && c.asks.is_empty())
            .map(|c| {
                let armed = self.terminals.talks.armed;
                let armed = armed.is_some_and(|(on, at)| on == tab && at.elapsed() < AGAIN);
                let claude = self.terminals.sessions.integrated_agent(tab);
                column(working(c, armed, claude == Some(Agent::ClaudeCode)))
            });
        let aside = conversation
            .filter(|c| !c.subagents.is_empty())
            .map(|c| column(subagents(c)));
        let asks: Vec<Div> = conversation
            .iter()
            .flat_map(|c| &c.asks)
            .enumerate()
            .map(|(at, ask)| column(self.ask_card(tab, ask, at == 0, cx)))
            .collect();
        let phase = conversation.map(|c| c.phase);
        let composer = input.map(|input| {
            let height = f32::from(window.viewport_size().height);
            column(self.prompt_box(tab, input, phase, height, cx))
        });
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
                let entries = div()
                    .id("agent-entries")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(zpx(12.))
                    .overflow_y_scroll()
                    .track_scroll(&talks.scroll)
                    .children(said)
                    .children(working)
                    .children(aside);
                el.child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .child(entries),
                )
            })
            .children(asks)
            .children(composer)
            .children(self.chat_preview())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn context_tokens_keep_exact_counts_even_without_a_window() {
        assert_eq!(
            super::context_tokens(76543, 200000),
            "76 543 / 200 000 tokens"
        );
        assert_eq!(super::context_tokens(999, 0), "999 tokens");
    }

    #[test]
    fn pr00fview_messages_are_told_apart_from_what_the_user_wrote() {
        let report = "[Pr00fview] The worker in /w reported.";
        let plan = "[Pr00fview] Parallel planning is off.";
        assert_eq!(super::notices(report), (String::new(), vec![report]));
        assert_eq!(
            super::notices(&format!("fix it\n\n{plan}")),
            ("fix it".into(), vec![plan])
        );
        // A report queued before what the user wrote, and their files.
        let message = format!("{report}\n\nlook\n\nAttached files:\n- /a\n\n{plan}");
        assert_eq!(
            super::notices(&message),
            ("look\n\nAttached files:\n- /a".into(), vec![report, plan])
        );
        // Only a line that starts with the name is one.
        let typed = "why [Pr00fview] says that?\n\n\n  indented";
        assert_eq!(super::notices(typed), (typed.into(), vec![]));
    }

    #[test]
    fn elapsed_time_reads_in_seconds_and_then_minutes() {
        assert_eq!(super::elapsed(12), "12s");
        assert_eq!(super::elapsed(65), "1m 05s");
    }
}
