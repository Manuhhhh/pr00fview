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
    chosen: (usize, String),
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

/// A list opened with a button or a command: it belongs to its tab and to what the box
/// held then, so writing or changing tab closes it.
struct Opened {
    tab: u64,
    draft: String,
    menu: Menu,
}

/// A list opened over the box. The commands of what is typed need none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Menu {
    Resume,
    Model,
    Effort,
    Mode,
}

/// What a row of a list does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
    New,
    Undo,
    Open(Menu),
    Resume(String),
    Tune(Option<String>, Option<String>),
    /// How permissions are asked from now on.
    Mode(&'static str),
    /// A command of the agent's own, written in the box to be sent to it.
    Write(String),
}

struct Choosable {
    name: String,
    about: String,
    act: Act,
}

fn choosable(name: impl Into<String>, about: impl Into<String>, act: Act) -> Choosable {
    Choosable {
        name: name.into(),
        about: about.into(),
        act,
    }
}

/// The permission modes offered and what they are called; none skips every permission.
pub(in crate::ui) fn modes() -> [(&'static str, &'static str, &'static str); 4] {
    [
        (
            "default",
            tr("Preguntar", "Ask"),
            tr("Pide permiso antes de actuar", "Asks before it acts"),
        ),
        (
            "acceptEdits",
            tr("Aceptar ediciones", "Accept edits"),
            tr("Edita archivos sin preguntar", "Edits files without asking"),
        ),
        (
            "plan",
            tr("Plan", "Plan"),
            tr(
                "Planifica sin cambiar nada",
                "Plans without changing anything",
            ),
        ),
        (
            YOLO,
            "YOLO",
            tr(
                "Acepta todo sin preguntar, también borrar y ejecutar",
                "Accepts everything without asking, deleting and running included",
            ),
        ),
    ]
}

/// The commands Pr00fview answers itself, and then the agent's own, that hold `typed`.
fn commands(c: &Conversation, typed: &str, claude: bool) -> Vec<Choosable> {
    let mut own = vec![
        (
            "new",
            tr(
                "Empieza una conversación nueva",
                "Starts a new conversation",
            ),
            Act::New,
        ),
        ("clear", tr("Igual que /new", "Same as /new"), Act::New),
        (
            "undo",
            tr(
                "Vuelve atrás en la conversación",
                "Goes back in the conversation",
            ),
            Act::Undo,
        ),
        (
            "resume",
            tr(
                "Continúa una conversación anterior",
                "Continues a past conversation",
            ),
            Act::Open(Menu::Resume),
        ),
        (
            "model",
            tr("Elige el modelo", "Chooses the model"),
            Act::Open(Menu::Model),
        ),
        (
            "effort",
            tr("Elige cuánto razona", "Chooses the effort"),
            Act::Open(Menu::Effort),
        ),
        (
            "permissions",
            tr("Elige cómo pide permiso", "Chooses how it asks permission"),
            Act::Open(Menu::Mode),
        ),
    ];
    if !claude {
        own.retain(|(_, _, act)| !matches!(act, Act::Open(Menu::Resume | Menu::Mode)));
    }
    let theirs = c
        .commands
        .iter()
        .filter(|command| !own.iter().any(|(name, ..)| *name == command.name))
        .map(|command| {
            let act = Act::Write(command.name.clone());
            choosable(format!("/{}", command.name), command.about.clone(), act)
        });
    let typed = typed.to_lowercase();
    let holds = |row: &Choosable| row.name[1..].to_lowercase().contains(&typed);
    let mut rows: Vec<_> = own
        .iter()
        .map(|(name, about, act)| choosable(format!("/{name}"), *about, act.clone()))
        .chain(theirs)
        .filter(holds)
        .collect();
    // Those that start with what was typed go first.
    rows.sort_by_key(|row| {
        let name = row.name[1..].to_lowercase();
        (name != typed, !name.starts_with(&typed))
    });
    rows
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

/// What is shown of the use so far; nothing that the agent did not say.
fn used(usage: Usage) -> Vec<AnyElement> {
    let mut said = Vec::new();
    if usage.cost > 0 {
        let cost = format!("${:.2}", usage.cost as f64 / 1e6);
        said.push(note(cost, ink::muted()).into_any_element());
    }
    if usage.context > 0 {
        if let Some(percent) = (usage.context * 100).checked_div(usage.window) {
            let about = localize!("Contexto usado: {percent}%", "Context used: {percent}%");
            let label = tr("Contexto", "Context");
            said.push(meter("usage-context", label, percent, about).into_any_element());
        } else {
            let tokens = format!("{}k tokens", usage.context / 1000);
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
            cx.subscribe(&input, |_, _, _: &editor::TextChanged, cx| cx.notify())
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
        self.terminals.talks.shown = Some((tab, conversation));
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

    /// Drops a queued prompt.
    pub(in crate::ui) fn chat_unqueue(&mut self, tab: u64, at: usize, cx: &mut Context<Self>) {
        let Some((shown, c, _)) = self.chat_talk() else {
            return;
        };
        let Some(text) = c.queued.get(at).cloned() else {
            return;
        };
        if shown != tab || self.terminals.link != Link::Connected {
            return;
        }
        let drop = AgentCommand::Unqueue { tab, at, text };
        self.terminals.command(Command::Agent(drop));
        cx.notify();
    }

    /// Takes the whole queue back into the box. False when nothing is queued.
    pub(in crate::ui) fn chat_edit_queue(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab, c, _)) = self.chat_talk() else {
            return false;
        };
        if c.queued.is_empty() {
            return false;
        }
        let commands = c.queued.iter().all(|text| text.starts_with('/'));
        let drafted = self
            .chat_talk()
            .is_some_and(|(.., input)| !input.read(cx).text().trim().is_empty());
        if commands && drafted {
            let why = tr(
                "Vacía la caja para editar un comando en cola",
                "Empty the box to edit a queued command",
            );
            self.notice = Some(why.into());
            cx.notify();
            return true;
        }
        // An image still being written keeps the number it was given.
        let talks = &mut self.terminals.talks;
        let busy = talks.editing.contains_key(&tab) || talks.saving.contains_key(&tab);
        if !busy && self.terminals.link == Link::Connected {
            talks.editing.insert(tab, c.reclaims);
            let back = AgentCommand::Reclaim { tab };
            self.terminals.command(Command::Agent(back));
            cx.notify();
        }
        true
    }

    /// Stops the turn so that what waits, and what is written, goes at once.
    pub(in crate::ui) fn send_now(&mut self, cx: &mut Context<Self>) {
        self.send_written(false, true, cx);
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
            let text = "/compact".into();
            let compact = AgentCommand::Prompt { tab, text };
            self.terminals.command(Command::Agent(compact));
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

    /// Whether the keys go into the prompt of the agent on screen.
    pub(in crate::ui) fn prompting(&self, window: &Window, cx: &App) -> bool {
        self.terminals.visible()
            && self.integrated_tab().is_some_and(|tab| {
                let input = self.terminals.talks.prompts.get(&tab);
                input.is_some_and(|input| input.focus_handle(cx).is_focused(window))
            })
    }

    /// Whether the keys turn the open wheel: from the box, and also after it lost them to
    /// no other field.
    pub(in crate::ui) fn turning(&self, window: &Window, cx: &App) -> bool {
        self.prompting(window, cx)
            || self.terminals.visible()
                && self.wheel().is_some()
                && (self.focus.is_focused(window) || window.focused(cx).is_none())
    }

    pub(in crate::ui) fn prompt_newline(&mut self, cx: &mut Context<Self>) {
        if let Some((.., input)) = self.chat_talk() {
            input.update(cx, |input, cx| input.type_text("\n", cx));
        }
    }

    /// Sends what was written, if the agent can take it now.
    pub(in crate::ui) fn send_prompt(&mut self, cx: &mut Context<Self>) {
        self.send_written(false, false, cx);
    }

    /// Sends it to a worker's chat, as the user confirmed.
    pub(super) fn send_confirmed_prompt(&mut self, now: bool, cx: &mut Context<Self>) {
        self.send_written(true, now, cx);
    }

    /// `now` stops the turn under way, only once there is something that can be sent.
    fn send_written(&mut self, confirmed: bool, now: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.integrated_tab() else {
            return;
        };
        let ready = self
            .terminals
            .talks
            .shown
            .as_ref()
            .is_some_and(|(shown, c)| {
                // During a turn it waits in the queue.
                *shown == tab && matches!(c.phase, Phase::Ready | Phase::Working)
            });
        let Some(input) = self.terminals.talks.prompts.get(&tab).cloned() else {
            return;
        };
        let text = input.read(cx).text().trim().to_owned();
        if text.starts_with('/') && self.chat_choose(None, cx) {
            return;
        }
        // A prompt does not leave without the image that was just pasted into it.
        if self.terminals.talks.saving.contains_key(&tab) {
            self.notice = Some(
                tr(
                    "La imagen todavía se está adjuntando",
                    "The image is still being attached",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let files = self.terminals.talks.attached.get(&tab);
        let none = !files.is_some_and(|files| files.iter().any(|a| prompt::goes(a, &text)));
        if !ready || self.terminals.link != Link::Connected {
            return;
        }
        let shown = self.terminals.talks.shown.as_ref();
        let working = now && shown.is_some_and(|(_, c)| c.phase == Phase::Working);
        let cancel = Command::Agent(AgentCommand::Cancel { tab });
        if text.is_empty() && none {
            // Nothing written: what already waits goes now.
            if working && shown.is_some_and(|(_, c)| !c.queued.is_empty()) {
                self.terminals.command(cancel);
            }
            return;
        }
        // What would not fit in the queue stays in the box.
        if shown.is_some_and(|(_, c)| {
            matches!(c.phase, Phase::Working | Phase::Starting) && !c.fits(&text)
        }) {
            self.notice = Some(tr("La cola está llena", "The queue is full").into());
            cx.notify();
            return;
        }
        if !confirmed && self.orchestrator_tab(tab).is_some() {
            let files = self.terminals.talks.attached.get(&tab);
            let message = match text.starts_with('/') {
                true => text,
                false => prompt::compose(&text, files.map_or(&[][..], Vec::as_slice)),
            };
            self.ask_to_worker(tab, Some(message), true, cx);
            if let Some(asked) = &mut self.terminals.to_worker {
                asked.now = now;
            }
            return;
        }
        // A command of the agent stands alone: the files wait for a prompt.
        let text = match text.starts_with('/') {
            true => text,
            false => {
                let files = self.terminals.talks.attached.remove(&tab);
                self.terminals.talks.marks.remove(&tab);
                prompt::compose(&text, &files.unwrap_or_default())
            }
        };
        if working {
            self.terminals.command(cancel);
        }
        self.terminals
            .command(Command::Agent(AgentCommand::Prompt { tab, text }));
        input.update(cx, |input, cx| input.reset("", cx));
        self.terminals.talks.scroll.scroll_to_bottom();
        cx.notify();
    }

    pub(in crate::ui) fn attach(&mut self, tab: u64, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        for file in files {
            self.hold(tab, Attached { number: None, file }, cx);
        }
    }

    fn hold(&mut self, tab: u64, one: Attached, cx: &mut Context<Self>) {
        let held = self.terminals.talks.attached.entry(tab).or_default();
        if !held.contains(&one) {
            held.push(one);
        }
        cx.notify();
    }

    /// Writes the mark of one more pasted image in the box.
    fn mark_image(&mut self, tab: u64, cx: &mut Context<Self>) -> u32 {
        let talks = &mut self.terminals.talks;
        let held = talks.attached.get(&tab).into_iter().flatten();
        let highest = held.filter_map(|a| a.number).max().unwrap_or(0);
        let last = talks.marks.entry(tab).or_default();
        *last = highest.max(*last) + 1;
        let number = *last;
        if let Some(input) = talks.prompts.get(&tab) {
            let mark = format!("{} ", prompt::mark(number));
            input.update(cx, |input, cx| input.type_text(&mark, cx));
        }
        number
    }

    /// Asks for files to go with the next prompt.
    fn pick_attachments(&mut self, tab: u64, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("Adjuntar", "Attach").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(files))) = picked.await {
                let _ = this.update(cx, |v, cx| v.attach(tab, files, cx));
            }
        })
        .detach();
    }

    /// Attaches the images and files on the clipboard. False when it holds neither, so
    /// that its text is pasted as usual.
    pub(in crate::ui) fn chat_paste(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.integrated_tab() else {
            return false;
        };
        let mut images = Vec::new();
        let mut files = Vec::new();
        let mut text = false;
        for entry in cx
            .read_from_clipboard()
            .into_iter()
            .flat_map(|c| c.into_entries())
        {
            match entry {
                ClipboardEntry::Image(image) => images.push(image),
                ClipboardEntry::ExternalPaths(paths) => files.extend(paths.paths().to_vec()),
                ClipboardEntry::String(string) => text |= !string.text().is_empty(),
            }
        }
        if images.is_empty() && files.is_empty() {
            return false;
        }
        // The text of copied files is their paths; text beside an image is pasted too.
        let alone = !files.is_empty() || !text;
        // A number given now could be one of what is on its way back from the queue.
        let marked = !images.is_empty() || files.iter().any(|f| prompt::is_image(f));
        if marked && self.terminals.talks.editing.contains_key(&tab) {
            let why = tr(
                "Pega la imagen de nuevo: la cola está volviendo",
                "Paste the image again: the queue is coming back",
            );
            self.notice = Some(why.into());
            cx.notify();
            return true;
        }
        for file in files {
            let number = prompt::is_image(&file).then(|| self.mark_image(tab, cx));
            self.hold(tab, Attached { number, file }, cx);
        }
        if images.is_empty() {
            return true;
        }
        let numbers: Vec<u32> = images.iter().map(|_| self.mark_image(tab, cx)).collect();
        *self.terminals.talks.saving.entry(tab).or_default() += 1;
        let save = self.services.save_attachment;
        let saved = cx.background_spawn(async move {
            images
                .into_iter()
                .map(|image| save(&image.bytes, extension(image.format)))
                .collect::<std::io::Result<Vec<_>>>()
        });
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |v, cx| {
                let saving = &mut v.terminals.talks.saving;
                if let Some(left) = saving.get_mut(&tab) {
                    *left -= 1;
                    if *left == 0 {
                        saving.remove(&tab);
                    }
                }
                match saved {
                    Ok(files) => {
                        for (number, file) in numbers.into_iter().zip(files) {
                            let number = Some(number);
                            v.hold(tab, Attached { number, file }, cx);
                        }
                    }
                    Err(e) => {
                        for number in numbers {
                            v.unmark(tab, number, cx);
                        }
                        let why = tr(
                            "No se pudo adjuntar la imagen",
                            "The image was not attached",
                        );
                        v.notice = Some(format!("{why}: {e}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        alone
    }

    fn unmark(&mut self, tab: u64, number: u32, cx: &mut Context<Self>) {
        if let Some(input) = self.terminals.talks.prompts.get(&tab) {
            let mark = prompt::mark(number);
            let text = input.read(cx).text();
            let text = text.replace(&format!("{mark} "), "").replace(&mark, "");
            input.update(cx, |input, cx| input.rewrite(&text, cx));
        }
    }

    /// The files to go with the next prompt, each with a way to leave it out.
    fn attached(&self, tab: u64, text: &str, cx: &mut Context<Self>) -> Option<Div> {
        let files = self.terminals.talks.attached.get(&tab)?;
        let cards: Vec<_> = files
            .iter()
            .enumerate()
            .filter(|(_, one)| prompt::goes(one, text))
            .map(|(at, one)| {
                let number = one.number;
                file_card(("agent-attached", at), one, "×")
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(files) = v.terminals.talks.attached.get_mut(&tab)
                            && at < files.len()
                        {
                            files.remove(at);
                            if let Some(number) = number {
                                v.unmark(tab, number, cx);
                            }
                            cx.notify();
                        }
                    }))
            })
            .collect();
        (!cards.is_empty()).then(|| row().gap(zpx(6.)).flex_wrap().children(cards))
    }

    /// The conversation of the tab on screen and the box of its next prompt.
    pub(super) fn chat_talk(&self) -> Option<(u64, Arc<Conversation>, Entity<Editor>)> {
        let tab = self.integrated_tab()?;
        let talks = &self.terminals.talks;
        let (shown, conversation) = talks.shown.as_ref()?;
        let input = talks.prompts.get(&tab)?;
        (*shown == tab).then(|| (tab, conversation.clone(), input.clone()))
    }

    /// The rows of the list to show: the one that was opened, else the commands for what is
    /// being typed.
    fn chat_rows(&self, cx: &App) -> Vec<Choosable> {
        let Some((tab, c, input)) = self.chat_talk() else {
            return Vec::new();
        };
        let claude = self.terminals.sessions.integrated_agent(tab) == Some(Agent::ClaudeCode);
        let talks = &self.terminals.talks;
        let marked = |on: bool, name: &str| match on {
            true => format!("✓ {name}"),
            false => name.to_owned(),
        };
        let draft = input.read(cx).text();
        match self.chat_opened(tab, draft) {
            Some(Menu::Resume) => talks
                .past
                .iter()
                .map(|past| choosable(past.title.clone(), "", Act::Resume(past.id.clone())))
                .collect(),
            Some(Menu::Model) => {
                let typed = talks.search.to_lowercase();
                let selected = c.model_in_use();
                c.models
                    .iter()
                    .filter(|model| {
                        model.name.to_lowercase().contains(&typed)
                            || model.id.to_lowercase().contains(&typed)
                    })
                    .map(|model| {
                        let on = selected.is_some_and(|m| m.id == model.id);
                        choosable(
                            marked(on, &model.name),
                            &model.id,
                            Act::Tune(Some(model.id.clone()), None),
                        )
                    })
                    .collect()
            }
            Some(Menu::Effort) => c
                .efforts()
                .iter()
                .map(|level| choosable(level.clone(), "", Act::Tune(None, Some(level.clone()))))
                .collect(),
            Some(Menu::Mode) => modes()
                .into_iter()
                .map(|(id, name, about)| {
                    let on = c.options.mode.as_deref().unwrap_or("default") == id;
                    let act = Act::Mode(id);
                    choosable(marked(on, name), about, act)
                })
                .collect(),
            None => {
                let text = input.read(cx).text();
                let typed = text
                    .strip_prefix('/')
                    .filter(|t| !t.contains(char::is_whitespace));
                match typed {
                    Some(typed) if talks.hidden.as_deref() != Some(text) => {
                        commands(&c, typed, claude)
                    }
                    _ => Vec::new(),
                }
            }
        }
    }

    /// The list opened in `tab` while its box still holds what it held then.
    fn chat_opened(&self, tab: u64, draft: &str) -> Option<Menu> {
        let opened = self.terminals.talks.menu.as_ref()?;
        (opened.tab == tab && opened.draft == draft).then_some(opened.menu)
    }

    /// The row the keys are on; the first one once something else is typed.
    fn chosen(&self, draft: &str) -> usize {
        let chosen = &self.terminals.talks.chosen;
        match chosen.1 == draft {
            true => chosen.0,
            false => 0,
        }
    }

    pub(in crate::ui) fn chat_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        let Some((tab, c, input)) = self.chat_talk() else {
            return;
        };
        if matches!(menu, Menu::Resume | Menu::Mode)
            && self.terminals.sessions.integrated_agent(tab) != Some(Agent::ClaudeCode)
        {
            return;
        }
        let draft = input.read(cx).text().to_owned();
        let menu = (self.chat_opened(tab, &draft) != Some(menu)).then_some(menu);
        let talks = &mut self.terminals.talks;
        talks.menu = menu.map(|menu| Opened {
            tab,
            draft: draft.clone(),
            menu,
        });
        talks.chosen = Default::default();
        talks.search.clear();
        // The slider opens with its knob on the level in use.
        if menu == Some(Menu::Effort) {
            let level = c
                .efforts()
                .iter()
                .position(|level| Some(level.as_str()) == c.effort_in_use());
            self.terminals.talks.chosen = (level.unwrap_or(0), draft);
        }
        cx.notify();
        let folder = self.terminals.current_tab().and_then(|tab| {
            let mut all = self.terminals.sessions.all().iter();
            let session = all.find(|s| s.tabs.iter().any(|t| t.id == tab.id))?;
            Some(session.cwd.clone())
        });
        let (Some(folder), Some(Menu::Resume)) = (folder, menu) else {
            return;
        };
        self.terminals.talks.past.clear();
        let past = self.services.past_sessions;
        let read = cx.background_executor().spawn(async move { past(&folder) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |v, cx| {
                v.terminals.talks.past = read;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Does what the row at `at`, or the one the keys are on, says. False when no list is
    /// shown, so what was typed is sent as written.
    pub(in crate::ui) fn chat_choose(&mut self, at: Option<usize>, cx: &mut Context<Self>) -> bool {
        let mut rows = self.chat_rows(cx);
        let Some((tab, c, input)) = self.chat_talk() else {
            return false;
        };
        if rows.is_empty() {
            return false;
        }
        let at = at.unwrap_or_else(|| self.chosen(input.read(cx).text()));
        let at = at.min(rows.len() - 1);
        let act = rows.swap_remove(at).act;
        let typed = input.read(cx).text().starts_with('/');
        let restart = match act {
            Act::Write(name) => {
                input.update(cx, |input, cx| {
                    input.reset("", cx);
                    input.type_text(&format!("/{name} "), cx);
                });
                return true;
            }
            Act::Open(menu) => {
                input.update(cx, |input, cx| input.reset("", cx));
                self.chat_menu(menu, cx);
                return true;
            }
            Act::Undo => {
                if typed {
                    input.update(cx, |input, cx| input.reset("", cx));
                }
                self.open_undo(tab, &c, cx);
                return true;
            }
            Act::New => (c.options.clone(), None),
            Act::Resume(id) => (c.options.clone(), Some(id)),
            // Changed where it runs, so a turn under way goes on.
            Act::Mode(mode) => {
                if self.terminals.link == Link::Connected {
                    self.choose_mode(tab, mode, cx);
                    if typed {
                        input.update(cx, |input, cx| input.reset("", cx));
                    }
                    self.terminals.talks.menu = None;
                    self.terminals.talks.chosen = Default::default();
                    cx.notify();
                }
                return true;
            }
            // Tuning is always live. An ended chat keeps its history until an explicit restart.
            Act::Tune(model, effort) => {
                if self.terminals.link == Link::Connected && c.phase != Phase::Over {
                    self.terminals.command(Command::Agent(AgentCommand::Tune {
                        tab,
                        model,
                        effort,
                    }));
                }
                self.terminals.talks.menu = None;
                self.terminals.talks.chosen = Default::default();
                cx.notify();
                return true;
            }
        };
        if c.phase == Phase::Working || self.terminals.link != Link::Connected {
            self.notice = Some(
                tr(
                    "Esperá a que termine el agente",
                    "Wait until the agent is done",
                )
                .into(),
            );
            cx.notify();
            return true;
        }
        let (options, resume) = restart;
        self.terminals
            .command(Command::Agent(AgentCommand::Restart {
                tab,
                options,
                resume,
            }));
        if typed {
            input.update(cx, |input, cx| input.reset("", cx));
        }
        self.terminals.talks.menu = None;
        self.terminals.talks.chosen = Default::default();
        self.terminals.talks.scroll.scroll_to_bottom();
        cx.notify();
        true
    }

    /// Leaves the command that runs going on by itself; false when the key is not for that.
    pub(in crate::ui) fn chat_background(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab, c, _)) = self.chat_talk() else {
            return false;
        };
        if c.phase != Phase::Working || self.terminals.link != Link::Connected {
            return false;
        }
        if self.terminals.sessions.integrated_agent(tab) != Some(Agent::ClaudeCode) {
            let why = tr(
                "Este agente no puede pasar un comando a segundo plano",
                "This agent cannot move a command to the background",
            );
            self.notice = Some(why.into());
        } else if c.runs_command() {
            let leave = AgentCommand::Background { tab };
            self.terminals.command(Command::Agent(leave));
        }
        cx.notify();
        true
    }

    /// Typing while the models are listed narrows them instead of reaching the box.
    pub(in crate::ui) fn chat_search(
        &mut self,
        stroke: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let held = stroke.modifiers;
        // Nothing is typed behind the open wheel.
        if self.wheel().is_some() {
            return !held.control
                && !held.platform
                && stroke.key_char.is_some()
                && !matches!(stroke.key.as_str(), "enter" | "escape");
        }
        let Some((tab, _, input)) = self.chat_talk() else {
            return false;
        };
        let listed = self.chat_opened(tab, input.read(cx).text()) == Some(Menu::Model);
        if !listed || held.control || held.platform {
            return false;
        }
        let talks = &mut self.terminals.talks;
        if stroke.key == "backspace" {
            talks.search.pop();
        } else {
            let typed = stroke.key_char.as_deref();
            let Some(typed) = typed.filter(|t| !t.chars().any(char::is_control)) else {
                return false;
            };
            talks.search.push_str(typed);
        }
        talks.chosen = Default::default();
        cx.notify();
        true
    }

    /// The keys a shown list takes before the box does.
    pub(in crate::ui) fn menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if let Some(wheel) = self.wheel() {
            self.wheel_key(wheel, key, cx);
            return true;
        }
        let rows = self.chat_rows(cx).len();
        let Some((tab, _, input)) = self.chat_talk() else {
            return false;
        };
        let draft = input.read(cx).text().to_owned();
        let open = self.chat_opened(tab, &draft).is_some();
        if rows == 0 && !open && self.ask_key(key, cx) {
            return true;
        }
        if rows == 0 && !open {
            return key == "escape" && self.escape_turn(cx);
        }
        let chosen = self.chosen(&draft).min(rows.saturating_sub(1));
        let effort = self.chat_opened(tab, &draft) == Some(Menu::Effort);
        let talks = &mut self.terminals.talks;
        match key {
            "up" if rows > 0 => talks.chosen = ((chosen + rows - 1) % rows, draft),
            "down" if rows > 0 => talks.chosen = ((chosen + 1) % rows, draft),
            // The effort slider stops at its ends.
            "left" | "right" if rows > 0 && open && effort => {
                let next = match key {
                    "left" => chosen.saturating_sub(1),
                    _ => (chosen + 1).min(rows - 1),
                };
                talks.chosen = (next, draft);
            }
            "enter" | "tab" if rows > 0 => return self.chat_choose(None, cx),
            "escape" => {
                if open {
                    talks.menu = None;
                } else {
                    talks.hidden = Some(draft);
                }
                talks.chosen = Default::default();
            }
            _ => return false,
        }
        let talks = &self.terminals.talks;
        talks.menu_scroll.scroll_to_item(talks.chosen.0);
        cx.notify();
        true
    }

    /// The list over the box.
    fn chat_list(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let rows = self.chat_rows(cx);
        let (tab, c, input) = self.chat_talk()?;
        let draft = input.read(cx).text();
        if rows.is_empty() && self.chat_opened(tab, draft).is_none() {
            return None;
        }
        let chosen = self.chosen(draft).min(rows.len().saturating_sub(1));
        if self.chat_opened(tab, draft) == Some(Menu::Effort) && !rows.is_empty() {
            return Some(self.effort_slider(rows, chosen, c.effort_in_use(), cx));
        }
        let talks = &self.terminals.talks;
        let none = rows.is_empty().then(|| {
            div().px(zpx(10.)).py(zpx(6.)).child(note(
                tr("No hay nada para elegir", "Nothing to choose"),
                ink::muted(),
            ))
        });
        let rows = rows.into_iter().enumerate().map(|(at, choice)| {
            row()
                .id(("agent-choice-row", at))
                .flex_none()
                .gap(zpx(10.))
                .px(zpx(10.))
                .py(zpx(4.))
                .rounded(zpx(6.))
                .cursor_pointer()
                .when(at == chosen, |el| el.bg(rgb(ink::selected())))
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(
                    div()
                        .flex_none()
                        .max_w(zpx(240.))
                        .truncate()
                        .child(choice.name),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(choice.about),
                )
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.chat_choose(Some(at), cx);
                    // The wheel is turned from the box.
                    if v.wheel().is_some()
                        && let Some((.., input)) = v.chat_talk()
                    {
                        window.focus(&input.focus_handle(cx), cx);
                    }
                }))
        });
        let search = (self.chat_opened(tab, draft) == Some(Menu::Model)).then(|| {
            let (text, color) = match talks.search.is_empty() {
                true => (tr("Buscar modelo", "Search models").into(), ink::muted()),
                false => (talks.search.clone(), ink::text()),
            };
            row()
                .gap(zpx(8.))
                .px(zpx(10.))
                .py(zpx(6.))
                .border_b_1()
                .border_color(rgb(ink::line()))
                .child(icon(Icon::Search, ink::muted()))
                .child(div().text_color(rgb(color)).child(text))
        });
        Some(
            div()
                .on_mouse_down_out(cx.listener(|v, _, window, cx| v.dismiss_chat_list(window, cx)))
                .id("agent-menu")
                .flex()
                .flex_col()
                .min_w(zpx(220.))
                .max_w(zpx(440.))
                .border_1()
                .border_color(rgb(ink::border()))
                .rounded(zpx(10.))
                .bg(rgb(ink::panel()))
                .children(search)
                .child(
                    div()
                        .id("agent-menu-rows")
                        .flex()
                        .flex_col()
                        .max_h(zpx(240.))
                        .overflow_y_scroll()
                        .track_scroll(&talks.menu_scroll)
                        .p(zpx(4.))
                        .children(none)
                        .children(rows),
                ),
        )
    }

    /// The list shown over the box itself: the commands of what is typed, and those opened
    /// by a command.
    fn chat_list_here(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (tab, c, input) = self.chat_talk()?;
        match self.chat_opened(tab, input.read(cx).text()) {
            Some(Menu::Model) if !c.models.is_empty() => None,
            Some(Menu::Effort) if !c.efforts().is_empty() => None,
            _ => self.chat_list(cx),
        }
    }

    /// The levels of effort along a track: a press, or a drag let go, takes one.
    fn effort_slider(
        &self,
        rows: Vec<Choosable>,
        chosen: usize,
        in_use: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let last = rows.len().saturating_sub(1);
        let levels = rows.into_iter().enumerate().map(|(at, choice)| {
            let active = in_use == Some(choice.name.as_str());
            let dot = div()
                .size(zpx(if at == chosen { 12. } else { 8. }))
                .rounded_full()
                .bg(rgb(if at <= chosen {
                    ink::amber()
                } else {
                    ink::border()
                }));
            div()
                .id(("agent-effort", at))
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .gap(zpx(4.))
                .cursor_pointer()
                .child(
                    row()
                        .w_full()
                        .h(zpx(14.))
                        .child(div().flex_1().h(px(2.)).bg(rgb(if at == 0 {
                            ink::panel()
                        } else if at <= chosen {
                            ink::amber()
                        } else {
                            ink::border()
                        })))
                        .child(dot)
                        .child(div().flex_1().h(px(2.)).bg(rgb(if at == last {
                            ink::panel()
                        } else if at < chosen {
                            ink::amber()
                        } else {
                            ink::border()
                        }))),
                )
                .child(note(
                    choice.name,
                    if active { ink::green() } else { ink::muted() },
                ))
                // The knob follows a drag and snaps to the level under it.
                .on_mouse_move(cx.listener(move |v, e: &gpui::MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        v.chat_point(at, cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |v, _, _, cx| {
                        v.chat_choose(Some(at), cx);
                    }),
                )
        });
        div()
            .on_mouse_down_out(cx.listener(|v, _, window, cx| v.dismiss_chat_list(window, cx)))
            .id("agent-menu")
            .flex()
            .w(zpx(300.))
            .p(zpx(8.))
            .border_1()
            .border_color(rgb(ink::border()))
            .rounded(zpx(10.))
            .bg(rgb(ink::panel()))
            .children(levels)
    }

    fn chat_point(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some((.., input)) = self.chat_talk() else {
            return;
        };
        self.terminals.talks.chosen = (at, input.read(cx).text().to_owned());
        cx.notify();
    }

    /// A press outside a list only closes it: it reaches nothing underneath.
    fn dismiss_chat_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        cx.stop_propagation();
        self.menu_key("escape", cx);
    }

    /// The integrated Claude Code on screen and how it asks permission.
    pub(in crate::ui) fn footer_mode(&self) -> Option<(u64, &'static str)> {
        let tab = self.terminals.current_tab()?.id;
        let claude = self.terminals.sessions.integrated_agent(tab) == Some(Agent::ClaudeCode);
        if !claude || !self.terminals.visible() {
            return None;
        }
        let chosen = self.chat_talk()?.1.options.mode.clone();
        let chosen = chosen.as_deref().unwrap_or("default");
        let mode = modes().into_iter().find(|m| m.0 == chosen)?;
        Some((tab, mode.0))
    }

    /// Yolo is the footer's level that allows everything; the other modes are of the tab.
    pub(in crate::ui) fn choose_mode(&mut self, tab: u64, mode: &str, cx: &mut Context<Self>) {
        if self.terminals.link != Link::Connected {
            return;
        }
        if mode == YOLO {
            self.choose_level(crate::ui::commands::Level::AllowAll, cx);
        } else {
            let mode = mode.into();
            let change = AgentCommand::Mode { tab, mode };
            self.terminals.command(Command::Agent(change));
            cx.notify();
        }
    }

    /// The buttons under the box that open what can be chosen.
    fn chat_chooser(
        &self,
        id: &'static str,
        label: String,
        menu: Menu,
        cx: &mut Context<Self>,
    ) -> Div {
        let opened = self
            .chat_talk()
            .and_then(|(tab, _, input)| self.chat_opened(tab, input.read(cx).text()));
        let list = (opened == Some(menu)).then(|| self.chat_list(cx)).flatten();
        let button = div()
            .id(id)
            .flex_none()
            .max_w(zpx(240.))
            .truncate()
            .px(zpx(6.))
            .rounded(zpx(4.))
            .text_size(zpx(12.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .child(label)
            .on_click(cx.listener(move |v, _, _, cx| v.chat_menu(menu, cx)));
        // The list floats over the button that opened it, kept inside the window.
        let list = list.map(|list| {
            div().absolute().top_0().right_0().child(gpui::deferred(
                gpui::anchored()
                    .anchor(gpui::Anchor::BottomRight)
                    .snap_to_window()
                    .child(div().pb(zpx(6.)).child(list.occlude())),
            ))
        });
        div().relative().flex_none().child(button).children(list)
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
                            Vec::new(),
                            Vec::new(),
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

    /// The prompts not sent yet, shown apart from what was.
    fn queue(&self, tab: u64, cx: &mut Context<Self>) -> Option<Div> {
        let c = self.chat_talk().map(|talk| talk.1)?;
        let count = c.queued.len();
        if count == 0 {
            return None;
        }
        let action = |id: gpui::ElementId, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .px(zpx(6.))
                .rounded(zpx(6.))
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())).text_color(rgb(ink::white())))
                .child(label)
        };
        let waiting = localize!(
            "{count} en cola · sin enviar",
            "{count} in queue · not sent yet"
        );
        let header = row()
            .gap(zpx(8.))
            .flex_wrap()
            .px(zpx(4.))
            .child(note(waiting, ink::amber()))
            .child(div().flex_1())
            .child(note(
                tr("Ctrl+Enter para enviar ya", "Ctrl+Enter to send now"),
                ink::muted(),
            ))
            .child(
                action(
                    "agent-queue-edit".into(),
                    tr("Editar (Ctrl+↑)", "Edit (Ctrl+↑)"),
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.chat_edit_queue(cx);
                })),
            );
        let rows = c.queued.iter().enumerate().map(|(at, text)| {
            let (written, system) = notices(text);
            let (body, files) = prompt::split(&written);
            let files = files.len();
            row()
                .justify_end()
                .gap(zpx(4.))
                .child(
                    div()
                        .min_w_0()
                        .max_w(zpx(COLUMN * 0.8))
                        .px(zpx(14.))
                        .py(zpx(6.))
                        .rounded(zpx(12.))
                        .border_1()
                        .border_dashed()
                        .border_color(rgb(ink::border()))
                        .text_color(rgb(ink::muted()))
                        .child(div().line_clamp(3).child(body.to_owned()))
                        .when(!system.is_empty(), |el| {
                            el.child(note(system_label(), ink::muted()))
                        })
                        .when(files > 0, |el| {
                            el.child(note(
                                localize!("Adjuntos: {files}", "Attachments: {files}"),
                                ink::muted(),
                            ))
                        }),
                )
                .child(
                    action(("agent-queue-remove", at).into(), "×")
                        .on_click(cx.listener(move |v, _, _, cx| v.chat_unqueue(tab, at, cx))),
                )
        });
        Some(
            div().flex().flex_col().gap(zpx(4.)).child(header).child(
                div()
                    .id("agent-queue")
                    .max_h(zpx(160.))
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(zpx(4.)).children(rows)),
            ),
        )
    }

    /// The box for the next prompt, with what it goes to under it.
    fn prompt_box(
        &self,
        tab: u64,
        input: &Entity<Editor>,
        phase: Option<Phase>,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let focus = input.focus_handle(cx);
        let (press, drag) = (input.clone(), input.clone());
        // A button's press is its own: it does not place the caret.
        let button = || {
            let input = input.clone();
            move |_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App| {
                input.update(cx, |input, _| input.claim_press())
            }
        };
        let text = input.read(cx).text().to_owned();
        // Rows on screen, so a long line that wraps makes the box taller too.
        // A low window keeps room for the conversation above it.
        let most = ((height / zf(20.) / 6.) as usize).clamp(3, 10);
        let lines = input.read(cx).screen_rows().clamp(1, most) as f32;
        // One line is as tall as the buttons, so both sit centered; with more, the buttons
        // stay as far from the bottom as from the side.
        let (side, line) = (26., 20.);
        let inset = (side - line) / 2.;
        let round = |id: &'static str, mark: Icon, color: u32| {
            row()
                .id(id)
                .flex_none()
                .justify_center()
                .size(zpx(side))
                .rounded(zpx(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(icon(mark, color))
                .on_mouse_down(MouseButton::Left, button())
        };
        let attached = self.terminals.talks.attached.get(&tab);
        let written = !text.trim().is_empty()
            || attached.is_some_and(|a| a.iter().any(|a| prompt::goes(a, &text)));
        let send = || {
            let color = if written {
                ink::white()
            } else {
                ink::disabled()
            };
            round("agent-send", Icon::Up, color)
                .on_click(cx.listener(|v, _, _, cx| v.send_prompt(cx)))
        };
        let mut buttons_in_box = Vec::new();
        if phase == Some(Phase::Working) {
            // During a turn what is written is queued.
            buttons_in_box.extend(written.then(send));
            buttons_in_box.push(
                row()
                    .id("agent-stop")
                    .on_mouse_down(MouseButton::Left, button())
                    .flex_none()
                    .justify_center()
                    .size(zpx(side))
                    .rounded(zpx(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .child(div().size(zpx(10.)).rounded(zpx(2.)).bg(rgb(ink::amber())))
                    .on_click(cx.listener(move |v, _, _, _| {
                        v.terminals
                            .command(Command::Agent(AgentCommand::Cancel { tab }));
                    })),
            );
        } else if phase == Some(Phase::Ready) {
            buttons_in_box.push(send());
        }
        let status = match phase {
            None | Some(Phase::Starting) => Some(tr("Iniciando…", "Starting…")),
            // The sign at the end of the conversation says it.
            Some(Phase::Working) => None,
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
        let conversation = self.chat_talk().map(|talk| talk.1);
        let claude = self.terminals.sessions.integrated_agent(tab) == Some(Agent::ClaudeCode);
        let usage = conversation.as_ref().and_then(|c| c.usage).map(used);
        let buttons = conversation.as_ref().and_then(|c| {
            let model = c.model_in_use()?;
            let effort = (!model.efforts.is_empty()).then(|| {
                let level = c.effort_in_use().unwrap_or("default");
                self.chat_chooser("agent-effort", format!("{level} ▾"), Menu::Effort, cx)
            });
            let model =
                self.chat_chooser("agent-model", format!("{} ▾", model.name), Menu::Model, cx);
            Some([Some(model), effort].into_iter().flatten())
        });
        div()
            .flex()
            .flex_col()
            .gap(zpx(6.))
            .relative()
            // The pictures float over the conversation, so pasting one moves nothing.
            .children(self.attached(tab, &text, cx).map(|cards| {
                row()
                    .absolute()
                    .bottom(gpui::relative(1.))
                    .left_0()
                    .pb(zpx(6.))
                    .child(gpui::deferred(cards.occlude()))
            }))
            // The lists float over the conversation, so opening one moves nothing.
            // Those of the model and the effort hang from their buttons.
            .children(self.chat_list_here(cx).map(|list| {
                row()
                    .absolute()
                    .bottom(gpui::relative(1.))
                    .left_0()
                    .right_0()
                    .pb(zpx(6.))
                    .child(gpui::deferred(list.occlude()))
            }))
            // Over the box and as wide as it.
            .children(self.chat_wheel().map(|wheel| {
                row()
                    .absolute()
                    .bottom(gpui::relative(1.))
                    .left_0()
                    .right_0()
                    .pb(zpx(6.))
                    .child(gpui::deferred(wheel.occlude()))
            }))
            .children(self.queue(tab, cx))
            .child(
                div()
                    .id("agent-prompt")
                    .flex()
                    .items_end()
                    .gap(zpx(8.))
                    .p(zpx(8.))
                    .border_1()
                    .border_color(rgb(ink::border()))
                    .rounded(zpx(12.))
                    .bg(rgb(ink::panel()))
                    .cursor_text()
                    // The text cursor shows all over it, so a press anywhere places
                    // the caret and a drag selects, also beside the text itself.
                    .on_mouse_down(MouseButton::Left, move |event, w, cx| {
                        w.focus(&focus, cx);
                        // Or what holds this view takes the keys right after.
                        w.prevent_default();
                        press.update(cx, |input, cx| input.press_beside(event, w, cx));
                    })
                    .on_mouse_move(move |event, _, cx| {
                        drag.update(cx, |input, cx| input.drag_beside(event.position, cx));
                    })
                    .child(
                        round("agent-attach", Icon::Plus, ink::muted())
                            .on_click(cx.listener(move |v, _, _, cx| v.pick_attachments(tab, cx))),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h(zpx(lines * line + 2. * inset))
                            .py(zpx(inset))
                            .line_height(zpx(line))
                            .overflow_hidden()
                            // The editor wraps by cells, which only fit a fixed width font.
                            .font_family(theme::family(Face::Text, self.mono))
                            .when(text.is_empty(), |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top(zpx(inset))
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
                    .children(buttons_in_box),
            )
            .child(
                row()
                    .gap(zpx(10.))
                    .flex_wrap()
                    .px(zpx(4.))
                    .children(folder.map(|f| note(f, ink::muted())))
                    .children(status.map(|s| note(s, ink::amber())))
                    .children((claude && phase == Some(Phase::Ready)).then(|| {
                        let asks = self.asks_to_compact(tab);
                        div()
                            .id("agent-compact")
                            .flex_none()
                            .px(zpx(6.))
                            .rounded(zpx(4.))
                            .text_size(zpx(12.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::selected())))
                            .when(asks, |el| el.text_color(rgb(ink::amber())))
                            .child(match asks {
                                true => tr("¿Seguro?", "Are you sure?"),
                                false => tr("Compactar", "Compact"),
                            })
                            .on_mouse_down_out(cx.listener(|v, _, _, cx| v.forget_compact(cx)))
                            .on_click(cx.listener(move |v, _, _, cx| v.compact_click(tab, cx)))
                    }))
                    .child(div().flex_1())
                    .children(self.chat_planning(cx))
                    .children(buttons.into_iter().flatten())
                    .children(
                        self.terminals
                            .sessions
                            .integrated_agent(tab)
                            .map(|a| note(a.name(), ink::white())),
                    ),
            )
            .children(usage.map(|meters| {
                row()
                    .justify_end()
                    .flex_wrap()
                    .gap(zpx(14.))
                    .px(zpx(4.))
                    .children(meters)
            }))
    }

    /// The switch of parallel planning, which an integrated agent has under its box.
    fn chat_planning(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (tab, on) = self.planning_target().ok()?;
        let toggle = crate::ui::style::switch("chat-planning".into(), on).on_click(cx.listener(
            move |v, _, _, _| {
                if v.planning_target() == Ok((tab, on)) {
                    v.terminals.command(Command::Planning { tab, on: !on });
                }
            },
        ));
        let label = tr("Planificación en paralelo", "Parallel planning");
        Some(
            row()
                .gap(zpx(6.))
                .items_center()
                .child(note(label, ink::muted()))
                .child(crate::ui::style::planning_info("chat-planning-info"))
                .child(toggle),
        )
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

fn extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Ico => "ico",
        _ => "pnm",
    }
}

#[cfg(test)]
mod tests {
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
