//! A conversation with a coding agent spoken to as data: what was sent, what it said, the
//! tools it used and what it asks. None of it is proof evidence. Pure rules.

use crate::domain::{
    agent::{Activity, Agent, clean},
    commands::unseen,
    prompt,
    usage::{Breakdown, Tokens},
};

/// Entries kept; older ones are dropped.
const MAX_ENTRIES: usize = 300;
/// Text kept in all entries together, so one conversation always fits in one message.
const MAX_TEXT: usize = 1024 * 1024;
/// Permissions that wait at once, and choices kept in each.
/// Prompts kept for later turns.
pub const MAX_QUEUED: usize = 20;
pub const MAX_ASKS: usize = 16;
const MAX_CHOICES: usize = 8;
/// Text kept in one id, title or option name.
const MAX_LABEL: usize = 200;
/// What a tool was given, shown in full when unfolded.
const MAX_DETAIL: usize = 4 * 1024;
/// Commands of the agent kept, and the text of what each is about: they travel with every
/// picture of the conversation.
const MAX_COMMANDS: usize = 200;
/// Provider catalogs can contain hundreds of models. Bound their share of each snapshot.
const MAX_MODELS: usize = 1024;
const MAX_ABOUT: usize = 80;
/// Text kept of what a permission asks to do. A longer one can still be allowed, and says
/// that the rest is not shown.
const MAX_ASK: usize = 128 * 1024;
const CUT: &str = "\n[cut: too long to be shown whole; allowing it runs the rest too]";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolState {
    Pending,
    Running,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// What the user sent.
    Prompt(String),
    /// What the agent answered. Chunks of one message are joined.
    Message { id: String, text: String },
    Tool {
        id: String,
        title: String,
        state: ToolState,
        /// When it began to run, in seconds since the Unix epoch; 0 when not known.
        since: u64,
        /// The seconds it took, once over.
        took: Option<u64>,
    },
    /// The turn or the session did not end normally; holds why, in the agent's words.
    Notice(String),
    /// The agent summarized what came before, to make room: the tokens it held, and holds.
    Compacted { before: u64, after: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// It lets the agent do what it asked, as the agent declared it.
    pub allows: bool,
    /// What it allows outlives the request, as "always allow" does.
    pub lasting: bool,
}

/// A question of the agent, with the answers it offers. Any other text answers it too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    /// Each with what the agent says about it.
    pub options: Vec<(String, String)>,
    /// Several answers may be given.
    pub many: bool,
}

/// A permission the agent waits for. Only the user answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: u64,
    pub title: String,
    pub choices: Vec<Choice>,
    /// What it asks, when it is a question and not a permission.
    pub questions: Vec<Question>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// The process started and no session is open yet.
    #[default]
    Starting,
    /// A prompt can be sent.
    Ready,
    Working,
    /// The session is over; no prompt can be sent.
    Over,
}

/// The mode in which no permission is asked of the user.
pub const YOLO: &str = "yolo";

/// What the user chose for an agent; what is not chosen is the agent's own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// How it asks permissions; [`YOLO`] grants them all, in Pr00fview and not in the agent.
    pub mode: Option<String>,
}

/// A model the agent offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// The levels advertised for this model. ACP reports them only for the active model.
    pub efforts: Vec<String>,
}

/// A command of the agent's own, written after `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slash {
    pub name: String,
    pub about: String,
}

/// What the agent says the conversation has used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Tokens the last turn had in its context, and how many fit; 0 when not said.
    pub context: u64,
    pub window: u64,
    /// Of the session so far, in millionths of a dollar.
    pub cost: u64,
    /// Percent used of the account's five hour and weekly limits, when the agent says.
    pub five_hour: Option<u8>,
    pub weekly: Option<u8>,
    /// When each limit starts over, in seconds since the Unix epoch; 0 when not said.
    pub five_hour_resets: u64,
    pub weekly_resets: u64,
    /// Of the last response, and of the session so far.
    pub last: Tokens,
    pub session: Tokens,
    /// Where the agent says it compacts by itself; 0 when not said.
    pub limit: u64,
}

/// A conversation that ended or was left, which can be continued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Past {
    pub id: String,
    pub title: String,
}

/// A subagent at work, which may go on after the turn that started it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subagent {
    pub id: String,
    pub title: String,
    /// What it does now, as last said; empty when not said.
    pub doing: String,
    pub since: u64,
    pub command: bool,
}

/// What the agent's side reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Happened {
    Breakdown(Breakdown),
    /// Before Ready, the agent announces it can acknowledge in-turn prompts.
    Steering,
    /// The agent accepted or rejected one steer, possibly after the turn ended.
    Steered(bool),
    /// What the agent calls the point right before the prompt of the turn under way: the
    /// conversation can be taken back to it. Never sent by an agent that cannot do that.
    Checkpoint(String),
    /// The agent did or did not go back to a checkpoint it was asked to. Never applied:
    /// the owner of the conversation takes it back with [`Conversation::rewind`].
    Rewound(Result<(), String>),
    Ready,
    Said {
        message: String,
        text: String,
    },
    Tool {
        id: String,
        title: Option<String>,
        state: Option<ToolState>,
    },
    Asked(Ask),
    /// A subagent started, or says what it does now.
    Subagent {
        id: String,
        title: Option<String>,
        doing: Option<String>,
        /// A command left running, not a subagent.
        command: bool,
    },
    SubagentEnded(String),
    /// The agent is summarizing the conversation, or stopped doing it.
    Compacting(bool),
    Compacted {
        before: u64,
        after: u64,
    },
    /// The agent began a turn by itself, as when a subagent ends.
    Resumed,
    /// The complete list of commands and models. The current or default model comes
    /// first when known. Model ids and effort values are sent back unchanged.
    Catalog {
        commands: Vec<Slash>,
        models: Vec<Model>,
    },
    /// The effort the agent says it applies, chosen or its own.
    Effort(Option<String>),
    /// The agent left the permission mode it was started in, as when a plan is accepted.
    ModeEnded,
    /// What the user had sent, in a conversation that is continued.
    Recalled(String),
    /// The id it keeps the conversation under, to continue it later.
    Session(String),
    Usage(Usage),
    /// The agent no longer waits for this permission.
    Withdrawn(u64),
    /// The turn is over; `why` when it did not end normally.
    Stopped {
        why: Option<String>,
    },
    /// The session cannot go on.
    Failed(String),
    /// A change the agent did not take. What it says it did not take is no longer chosen.
    Refused {
        model: bool,
        effort: bool,
        why: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conversation {
    /// Entries trimmed from the front. A retained entry keeps its position relative
    /// to the start of the conversation even as the history window moves.
    pub dropped: usize,
    pub entries: Vec<Entry>,
    pub phase: Phase,
    /// Waiting for the user, oldest first.
    pub asks: Vec<Ask>,
    /// A turn has ended.
    pub ran: bool,
    pub failed: bool,
    pub session: Option<String>,
    pub commands: Vec<Slash>,
    pub models: Vec<Model>,
    pub usage: Option<Usage>,
    /// The last split of the context the agent gave, if it gives one.
    pub breakdown: Option<Breakdown>,
    /// The effort in use as the agent says it; none until it does.
    pub effort: Option<String>,
    pub options: Options,
    /// Prompts written while it could not take them, oldest first.
    pub queued: Vec<String>,
    /// What was last taken back from the queue to be written again, and how often.
    pub reclaimed: Vec<String>,
    pub reclaims: u64,
    /// How often the conversation was taken back.
    pub rewinds: u64,
    /// The turn was asked to stop, so nothing more is added to it.
    pub stopping: bool,
    /// When the turn began, in seconds since the Unix epoch; 0 when not known.
    pub since: u64,
    pub subagents: Vec<Subagent>,
    pub compacting: bool,
    /// The prompts the conversation can be taken back to: the place of each in `entries`
    /// and what the agent calls the point before it, oldest first.
    pub checkpoints: Vec<(usize, String)>,
    /// The place of the last prompt that began a turn: what [`Happened::Checkpoint`] is
    /// about, whatever was added to the turn since.
    pub prompted: Option<usize>,
}

/// At most `limit` bytes, cut between characters.
fn cut(text: &mut String, limit: usize) {
    if text.len() > limit {
        let mut end = limit;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

fn label(text: &str) -> String {
    let mut label = clean(text).replace(['\n', '\t'], " ");
    cut(&mut label, MAX_LABEL);
    label
}

/// The title of a tool keeps its lines.
fn detail(text: &str) -> String {
    let mut detail = readable(text);
    cut(&mut detail, MAX_DETAIL);
    detail
}

/// What is asked, as written, with what hides or reorders it spelled out.
fn readable(text: &str) -> String {
    let spelled = |c: char| match matches!(c, '\n' | '\t') || !unseen(c) {
        true => c.to_string(),
        false => c.escape_unicode().to_string(),
    };
    text.replace("\r\n", "\n").chars().map(spelled).collect()
}

impl Entry {
    fn len(&self) -> usize {
        match self {
            Self::Prompt(text) | Self::Notice(text) | Self::Message { text, .. } => text.len(),
            Self::Compacted { .. } => 0,
            Self::Tool { title, .. } => title.len(),
        }
    }
}

impl Conversation {
    /// The chosen model, or the one the agent put first.
    pub fn model_in_use(&self) -> Option<&Model> {
        self.options
            .model
            .as_ref()
            .and_then(|id| self.models.iter().find(|m| m.id == *id))
            .or_else(|| self.models.first())
    }

    pub fn efforts(&self) -> &[String] {
        self.model_in_use().map_or(&[], |model| &model.efforts)
    }

    /// Keep only settings that still apply after a model or catalog change.
    fn check_effort(&mut self) {
        if self
            .options
            .effort
            .as_ref()
            .is_some_and(|e| !self.efforts().contains(e))
        {
            self.options.effort = None;
        }
        if self
            .effort
            .as_ref()
            .is_some_and(|e| !self.efforts().contains(e))
        {
            self.effort = None;
        }
    }

    /// Apply a partial choice without disturbing the turn. Return just what to send.
    /// Older Claude sessions can take explicit choices without reporting a catalog.
    pub fn tune(
        &mut self,
        agent: Agent,
        model: Option<String>,
        effort: Option<String>,
    ) -> (Option<String>, Option<String>) {
        if self.phase == Phase::Over || (self.models.is_empty() && agent != Agent::ClaudeCode) {
            return (None, None);
        }
        // Only ACP lacks the target's levels until it switches models. Forward an
        // explicit pair for the adapter to check, never infer a level from the old model.
        let switching = matches!(agent, Agent::OpenCode | Agent::Antigravity)
            && model
                .as_ref()
                .zip(self.models.first())
                .is_some_and(|(id, active)| *id != active.id);
        if let Some(id) = &model {
            if !self.models.is_empty() && !self.models.iter().any(|m| m.id == *id) {
                return (None, None);
            }
            self.options.model = Some(id.clone());
            if !self.models.is_empty() {
                self.check_effort();
            }
        }
        let effort = effort
            .filter(|level| switching || self.models.is_empty() || self.efforts().contains(level));
        if let Some(level) = &effort {
            self.options.effort = Some(level.clone());
            self.effort = None;
        }
        (model, effort)
    }

    /// The effort in use: what the agent says it applies, or else what was chosen for it.
    pub fn effort_in_use(&self) -> Option<&str> {
        self.effort.as_deref().or(self.options.effort.as_deref())
    }

    /// Takes the user's prompt; false when none can be sent now.
    pub fn prompt(&mut self, text: &str) -> bool {
        if self.phase != Phase::Ready || text.trim().is_empty() {
            return false;
        }
        self.phase = Phase::Working;
        self.stopping = false;
        self.since = 0;
        self.push(Entry::Prompt(text.into()));
        self.prompted = self.entries.len().checked_sub(1);
        true
    }

    /// What the agent calls the point before the prompt at `at`, when the conversation can
    /// be taken back to it now: not while a turn runs or waits for an answer.
    pub fn checkpoint(&self, at: usize) -> Option<&str> {
        if self.phase != Phase::Ready || !self.asks.is_empty() {
            return None;
        }
        let found = self.checkpoints.iter().find(|c| c.0 == at)?;
        Some(&found.1)
    }

    /// Forgets the prompt at `at` and all that followed, and gives what the agent calls the
    /// point before it. `None` while a turn runs or for a place without a checkpoint.
    pub fn rewind(&mut self, at: usize) -> Option<String> {
        let id = self.checkpoint(at)?.to_owned();
        self.checkpoints.retain(|c| c.0 < at);
        self.entries.truncate(at);
        self.prompted = None;
        self.rewinds += 1;
        Some(id)
    }

    /// Whether the queue has room for `text`, by count and by size. Asked before writing
    /// to the queue: what is already written is never dropped.
    pub fn fits(&self, text: &str) -> bool {
        let held: usize = self.queued.iter().map(String::len).sum();
        self.queued.len() < MAX_QUEUED && held + text.len() <= MAX_TEXT
    }

    /// Keeps a prompt for when the turn is over; false when it is not one to keep.
    pub fn queue(&mut self, text: &str) -> bool {
        let busy = matches!(self.phase, Phase::Working | Phase::Starting);
        let kept = busy && !text.trim().is_empty();
        if kept {
            self.queued.push(text.into());
        }
        kept
    }

    /// Takes back the queued prompt at `at`, only when it is still the one read there.
    pub fn unqueue(&mut self, at: usize, text: &str) -> bool {
        let found = self.queued.get(at).is_some_and(|queued| queued == text);
        if found {
            self.queued.remove(at);
        }
        found
    }

    /// What is queued is taken back, to be written again. What was already sent is not
    /// among it, so nothing is ever sent twice. A command cannot be joined to other text:
    /// it stays queued, unless commands are all there is, and then the first comes back.
    pub fn reclaim(&mut self) {
        if self.queued.is_empty() {
            return;
        }
        let (mut kept, mut taken): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queued)
            .into_iter()
            .partition(|text| text.starts_with('/'));
        if taken.is_empty() {
            taken.push(kept.remove(0));
        }
        self.queued = kept;
        self.reclaimed = taken;
        self.reclaims += 1;
    }

    /// The prompt whose turn has come.
    pub fn next_queued(&mut self) -> Option<String> {
        if self.phase != Phase::Ready || self.queued.is_empty() {
            return None;
        }
        // A command of the agent stands alone.
        self.together().or_else(|| Some(self.queued.remove(0)))
    }

    /// Neither a prompt nor a service notice can answer a question or permission.
    pub fn can_steer(&self) -> bool {
        self.phase == Phase::Working && !self.stopping && !self.compacting && self.asks.is_empty()
    }

    /// Reserve the next batch until the agent acknowledges it. It can no longer be edited.
    pub fn take_steer(&mut self) -> Option<String> {
        if self.can_steer() {
            self.together()
        } else {
            None
        }
    }

    /// Acceptance can arrive after the turn ends. It never starts another turn.
    pub fn record_steer(&mut self, text: String) {
        self.push(Entry::Prompt(text));
    }

    /// Hands what is queued to an agent that accepts it immediately.
    pub fn steer(&mut self) -> Option<String> {
        let text = self.take_steer()?;
        self.record_steer(text.clone());
        Some(text)
    }

    /// Takes the queued prompts before the first command, merged into one.
    fn together(&mut self) -> Option<String> {
        let commands = |text: &String| text.starts_with('/');
        let count = self.queued.iter().position(commands);
        let count = count.unwrap_or(self.queued.len());
        let taken: Vec<String> = self.queued.drain(..count).collect();
        (!taken.is_empty()).then(|| {
            let (text, files) = prompt::merge(&taken, "", &[]);
            prompt::compose(&text, &files)
        })
    }

    /// Whether a command of the agent runs in the turn. Claude Code names that tool `Bash`.
    pub fn runs_command(&self) -> bool {
        self.entries.iter().any(|entry| {
            matches!(entry, Entry::Tool { title, state: ToolState::Running, .. }
                if title == "Bash" || title.starts_with("Bash · ") || title.starts_with("Bash\n"))
        })
    }

    /// Dates what began or ended since the last call, `now` in seconds since the Unix epoch.
    pub fn stamp(&mut self, now: u64) {
        if self.phase == Phase::Working && self.since == 0 {
            self.since = now;
        }
        for entry in &mut self.entries {
            if let Entry::Tool {
                state, since, took, ..
            } = entry
            {
                match state {
                    ToolState::Running if *since == 0 => *since = now,
                    ToolState::Done | ToolState::Failed if *since > 0 && took.is_none() => {
                        *took = Some(now.saturating_sub(*since));
                    }
                    _ => {}
                }
            }
        }
        for subagent in &mut self.subagents {
            if subagent.since == 0 {
                subagent.since = now;
            }
        }
    }

    /// Takes the user's answer to the permission `ask`; false unless it is still waiting and
    /// `choice` is one of its own.
    pub fn answer(&mut self, ask: u64, choice: &str) -> bool {
        let found = self
            .asks
            .iter()
            .position(|a| a.id == ask && a.choices.iter().any(|c| c.id == choice));
        found.map(|at| self.asks.remove(at)).is_some()
    }

    /// Takes the user's answers to the question `ask`; false unless it is still waiting and
    /// there is one for each thing it asked.
    pub fn reply(&mut self, ask: u64, answers: &[String]) -> bool {
        let found = self.asks.iter().position(|a| {
            a.id == ask && !a.questions.is_empty() && a.questions.len() == answers.len()
        });
        found.map(|at| self.asks.remove(at)).is_some()
    }

    /// Takes every permission that may be given without the user, with the choice that
    /// allows it. A question and the approval of a plan are the user's to decide.
    pub fn grant(&mut self) -> Vec<(u64, String)> {
        let mut granted = Vec::new();
        self.asks.retain(|ask| {
            let first = ask.title.lines().next();
            let decides = matches!(first, Some("AskUserQuestion" | "ExitPlanMode"));
            let once = ask.choices.iter().find(|c| c.allows && !c.lasting);
            match once.filter(|_| !decides) {
                Some(choice) => {
                    granted.push((ask.id, choice.id.clone()));
                    false
                }
                None => true,
            }
        });
        granted
    }

    /// The user stops the turn: what it asked is no longer to be answered.
    pub fn cancel(&mut self) -> bool {
        if self.phase != Phase::Working {
            return false;
        }
        self.asks.clear();
        self.stopping = true;
        true
    }

    pub fn apply(&mut self, happened: Happened) {
        if self.phase == Phase::Over {
            return;
        }
        match happened {
            Happened::Steering | Happened::Steered(_) | Happened::Rewound(_) => {}
            Happened::Checkpoint(id) => {
                let last = self.prompted;
                if let Some(at) = last.filter(|at| self.checkpoints.iter().all(|c| c.0 != *at)) {
                    self.checkpoints.push((at, id));
                }
            }
            // A process can report its launch settings after the initial catalog
            // has already triggered a choice for the first prompt.
            Happened::Effort(_)
                if self.phase == Phase::Starting && self.options.effort.is_some() => {}
            Happened::Effort(effort) => {
                self.effort = effort
                    .filter(|e| self.models.is_empty() || self.efforts().contains(e))
                    .map(|e| label(&e));
            }
            Happened::Catalog {
                mut commands,
                mut models,
            } => {
                commands.truncate(MAX_COMMANDS);
                for command in &mut commands {
                    command.name = label(&command.name);
                    command.about = label(&command.about);
                    cut(&mut command.about, MAX_ABOUT);
                }
                // Never shorten a value that will be sent back to the agent.
                let valid = |id: &String| {
                    !id.trim().is_empty()
                        && id.len() <= MAX_LABEL
                        && !id.chars().any(char::is_control)
                };
                models.retain(|m| valid(&m.id));
                models.truncate(MAX_MODELS);
                for model in &mut models {
                    model.name = label(&model.name);
                    if model.name.is_empty() {
                        model.name.clone_from(&model.id);
                    }
                    model.efforts.retain(valid);
                    model.efforts.truncate(MAX_CHOICES);
                }
                self.commands = commands;
                self.models = models;
                if self
                    .options
                    .model
                    .as_ref()
                    .is_some_and(|id| !self.models.iter().any(|m| m.id == *id))
                {
                    self.options.model = None;
                }
                self.check_effort();
            }
            // Some providers identify sessions by an absolute transcript path.
            Happened::Session(id)
                if !id.trim().is_empty()
                    && (id.len() <= MAX_LABEL
                        || (id.len() <= MAX_DETAIL && std::path::Path::new(&id).is_absolute())) =>
            {
                self.session = Some(id);
            }
            Happened::Session(_) => {}
            Happened::Recalled(text) => {
                self.push(Entry::Prompt(clean(&text)));
                self.prompted = self.entries.len().checked_sub(1);
            }
            // What a report does not say stays: a continued conversation starts a new process.
            Happened::Usage(usage) => {
                let old = self.usage.unwrap_or_default();
                let kept = |new: u64, old: u64| if new > 0 { new } else { old };
                self.usage = Some(Usage {
                    context: kept(usage.context, old.context),
                    window: kept(usage.window, old.window),
                    cost: kept(usage.cost, old.cost),
                    five_hour: usage.five_hour.or(old.five_hour),
                    weekly: usage.weekly.or(old.weekly),
                    five_hour_resets: kept(usage.five_hour_resets, old.five_hour_resets),
                    weekly_resets: kept(usage.weekly_resets, old.weekly_resets),
                    last: if usage.last.said() {
                        usage.last
                    } else {
                        old.last
                    },
                    session: if usage.session.said() {
                        usage.session
                    } else {
                        old.session
                    },
                    limit: kept(usage.limit, old.limit),
                });
            }
            Happened::Breakdown(breakdown) => self.breakdown = Some(breakdown),
            Happened::ModeEnded => self.options.mode = None,
            Happened::Refused { model, effort, why } => {
                if model {
                    self.options.model = None;
                    self.check_effort();
                }
                if effort {
                    self.options.effort = None;
                }
                self.push(Entry::Notice(why));
            }
            Happened::Asked(_) if self.asks.len() >= MAX_ASKS => {}
            Happened::Withdrawn(id) => self.asks.retain(|ask| ask.id != id),
            Happened::Ready => self.phase = Phase::Ready,
            Happened::Said { mut message, text } => {
                cut(&mut message, MAX_LABEL);
                match self.entries.last_mut() {
                    Some(Entry::Message { id, text: said }) if *id == message => {
                        said.push_str(&clean(&text));
                        self.trim();
                    }
                    _ => self.push(Entry::Message {
                        id: message,
                        text: clean(&text),
                    }),
                }
            }
            Happened::Tool {
                mut id,
                title,
                state,
            } => {
                cut(&mut id, MAX_LABEL);
                let known = self.entries.iter_mut().rev().find_map(|entry| match entry {
                    Entry::Tool {
                        id: own,
                        title,
                        state,
                        ..
                    } if *own == id => Some((title, state)),
                    _ => None,
                });
                match known {
                    Some((old, was)) => {
                        if let Some(title) = title {
                            *old = detail(&title);
                        }
                        if let Some(state) = state {
                            *was = state;
                        }
                    }
                    None => self.push(Entry::Tool {
                        title: detail(title.as_deref().unwrap_or(&id)),
                        state: state.unwrap_or(ToolState::Pending),
                        id,
                        since: 0,
                        took: None,
                    }),
                }
            }
            Happened::Asked(mut ask) => {
                ask.title = readable(&ask.title);
                if ask.title.len() > MAX_ASK {
                    cut(&mut ask.title, MAX_ASK);
                    ask.title.push_str(CUT);
                }
                ask.choices.retain_mut(|choice| {
                    choice.name = readable(&choice.name).replace(['\n', '\t'], " ");
                    let whole = choice.name.len() <= MAX_LABEL;
                    cut(&mut choice.name, MAX_LABEL);
                    // An id is sent back as it came; a name not read whole allows nothing.
                    choice.id.len() <= MAX_LABEL && (whole || !choice.allows)
                });
                ask.choices.truncate(MAX_CHOICES);
                ask.questions.truncate(MAX_CHOICES);
                for question in &mut ask.questions {
                    question.text = readable(&question.text);
                    cut(&mut question.text, MAX_ASK);
                    question.options.truncate(MAX_CHOICES);
                    for (name, about) in &mut question.options {
                        *name = label(name);
                        *about = label(about);
                        cut(about, MAX_ABOUT);
                    }
                }
                self.asks.push(ask);
            }
            Happened::Subagent {
                mut id,
                title,
                doing,
                command,
            } => {
                cut(&mut id, MAX_LABEL);
                if let Some(known) = self.subagents.iter_mut().find(|s| s.id == id) {
                    if let Some(doing) = doing {
                        known.doing = label(&doing);
                    }
                } else if let Some(title) = title
                    && self.subagents.len() < MAX_CHOICES
                {
                    self.subagents.push(Subagent {
                        id,
                        title: label(&title),
                        doing: String::new(),
                        since: 0,
                        command,
                    });
                }
            }
            Happened::SubagentEnded(id) => self.subagents.retain(|s| s.id != id),
            Happened::Compacting(on) => self.compacting = on,
            Happened::Compacted { before, after } => {
                if let Some(usage) = &mut self.usage {
                    usage.context = after;
                }
                self.push(Entry::Compacted { before, after });
            }
            Happened::Resumed => {
                if self.phase == Phase::Ready {
                    self.phase = Phase::Working;
                    self.since = 0;
                }
            }
            Happened::Stopped { why } => {
                self.stopping = false;
                self.phase = Phase::Ready;
                // A subagent that goes on may still wait for its permission.
                if self.subagents.is_empty() {
                    self.asks.clear();
                }
                self.ran = true;
                self.failed = false;
                self.compacting = false;
                if let Some(why) = why {
                    self.push(Entry::Notice(clean(&why)));
                }
            }
            Happened::Failed(why) => {
                self.phase = Phase::Over;
                self.asks.clear();
                self.subagents.clear();
                self.failed = true;
                self.push(Entry::Notice(clean(&why)));
            }
        }
    }

    /// What the activity marks show.
    pub fn activity(&self) -> Option<Activity> {
        if !self.asks.is_empty() {
            Some(Activity::AwaitingReply)
        } else if self.failed {
            Some(Activity::Error)
        } else if self.phase == Phase::Working {
            Some(Activity::Working)
        } else {
            self.ran.then_some(Activity::Done)
        }
    }

    fn push(&mut self, entry: Entry) {
        self.entries.push(entry);
        self.trim();
    }

    fn trim(&mut self) {
        let before = self.entries.len();
        let extra = self.entries.len().saturating_sub(MAX_ENTRIES);
        self.entries.drain(..extra);
        let mut total: usize = self.entries.iter().map(Entry::len).sum();
        while total > MAX_TEXT && self.entries.len() > 1 {
            total -= self.entries.remove(0).len();
        }
        // Places in `entries` move with what was dropped from their start.
        let dropped = before - self.entries.len();
        if dropped > 0 {
            self.dropped = self.dropped.saturating_add(dropped);
            self.checkpoints.retain_mut(|c| {
                let kept = c.0.checked_sub(dropped);
                c.0 = kept.unwrap_or_default();
                kept.is_some()
            });
            self.prompted = self.prompted.and_then(|at| at.checked_sub(dropped));
        }
        if total > MAX_TEXT
            && let Some(Entry::Prompt(text) | Entry::Notice(text) | Entry::Message { text, .. }) =
                self.entries.first_mut()
        {
            cut(text, MAX_TEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_and_subagents_are_timed_and_a_subagent_outlives_its_turn() {
        let mut conversation = ready();
        conversation.prompt("go");
        let tool = |state| Happened::Tool {
            id: "t".into(),
            title: None,
            state: Some(state),
        };
        conversation.apply(tool(ToolState::Running));
        conversation.stamp(10);
        conversation.apply(tool(ToolState::Done));
        conversation.stamp(14);
        conversation.stamp(99);
        assert!(matches!(
            conversation.entries.last(),
            Some(Entry::Tool {
                since: 10,
                took: Some(4),
                ..
            })
        ));
        conversation.apply(Happened::Subagent {
            id: "a".into(),
            title: Some("look".into()),
            doing: None,
            command: false,
        });
        conversation.apply(Happened::Stopped { why: None });
        conversation.apply(Happened::Subagent {
            id: "a".into(),
            title: None,
            doing: Some("reading".into()),
            command: false,
        });
        assert_eq!(conversation.subagents[0].title, "look");
        assert_eq!(conversation.subagents[0].doing, "reading");
        conversation.apply(Happened::SubagentEnded("a".into()));
        assert!(conversation.subagents.is_empty());
        conversation.apply(Happened::Resumed);
        assert_eq!(conversation.phase, Phase::Working);
    }

    fn catalog() -> Happened {
        let model = |id: &str, efforts: &[&str]| Model {
            id: id.into(),
            name: id.into(),
            efforts: efforts.iter().map(|s| s.to_string()).collect(),
        };
        Happened::Catalog {
            commands: vec![],
            models: vec![
                model("first", &["low", "high"]),
                model("default", &["low"]),
                model("plain", &[]),
            ],
        }
    }

    #[test]
    fn chat_controls_keep_the_turn_and_only_compatible_effort() {
        let mut c = ready();
        c.apply(catalog());
        assert_eq!(c.model_in_use().unwrap().id, "first");
        assert!(c.prompt("work"));
        assert!(c.queue("later"));
        let entries = c.entries.clone();
        c.tune(Agent::Codex, None, Some("low".into()));
        c.apply(Happened::Effort(Some("high".into())));
        assert_eq!(c.effort_in_use(), Some("high"));
        let sent = c.tune(Agent::Codex, Some("default".into()), None);
        assert_eq!(sent, (Some("default".into()), None));
        assert_eq!(c.effort_in_use(), Some("low"));
        assert_eq!(c.options.effort.as_deref(), Some("low"));
        c.tune(Agent::Codex, Some("plain".into()), None);
        assert!(c.efforts().is_empty());
        assert_eq!(c.effort_in_use(), None);
        assert_eq!(c.options.effort, None);
        c.apply(Happened::Effort(Some("low".into())));
        assert_eq!(c.effort_in_use(), None);
        assert_eq!(c.phase, Phase::Working);
        assert_eq!(c.entries, entries);
        assert_eq!(c.queued, ["later"]);
    }

    #[test]
    fn chat_controls_acp_checks_only_the_active_models_levels() {
        for agent in [Agent::OpenCode, Agent::Antigravity] {
            let mut c = ready();
            c.apply(catalog());
            let high = Some("high".to_string());
            let target = Some("plain".to_string());
            assert_eq!(
                c.tune(agent, Some("unknown".into()), high.clone()),
                (None, None)
            );
            assert_eq!(
                c.tune(agent, Some("first".into()), Some("invalid".into())),
                (Some("first".into()), None)
            );
            assert_eq!(
                c.tune(agent, target.clone(), high.clone()),
                (target.clone(), high.clone())
            );
            assert_eq!(c.options.effort, high);
            assert!(c.efforts().is_empty());
            c.apply(Happened::Refused {
                model: false,
                effort: true,
                why: "unsupported".into(),
            });
            assert_eq!(c.options.model, target);
            assert_eq!(c.options.effort, None);
            assert_eq!(c.tune(agent, None, high), (None, None));
        }
    }

    #[test]
    fn chat_controls_initial_effort_does_not_override_the_first_prompt() {
        let mut c = Conversation::default();
        c.apply(catalog());
        c.tune(Agent::Codex, None, Some("high".into()));
        c.apply(Happened::Effort(Some("low".into())));
        c.apply(Happened::Ready);
        assert!(c.prompt("first"));
        assert_eq!(c.effort_in_use(), Some("high"));
        c.apply(Happened::Effort(Some("low".into())));
        assert_eq!(c.effort_in_use(), Some("low"));
    }

    #[test]
    fn chat_controls_recheck_remembered_choices_and_refusals() {
        let mut c = Conversation::default();
        c.apply(catalog());
        assert_eq!(
            c.tune(Agent::Codex, Some("gone".into()), Some("high".into())),
            (None, None)
        );
        assert_eq!(
            c.tune(Agent::Codex, Some("default".into()), Some("high".into())),
            (Some("default".into()), None)
        );
        assert_eq!(
            c.tune(Agent::Codex, None, Some("high".into())),
            (None, None)
        );
        assert_eq!(
            c.tune(Agent::Codex, None, Some("low".into())),
            (None, Some("low".into()))
        );
        assert_eq!(c.options.model.as_deref(), Some("default"));
        c.apply(Happened::Refused {
            model: false,
            effort: true,
            why: "unavailable".into(),
        });
        assert_eq!(c.options.effort, None);
        assert_eq!(c.options.model.as_deref(), Some("default"));
        c.apply(Happened::Catalog {
            commands: vec![],
            models: vec![],
        });
        assert_eq!(c.options.model, None);
        assert_eq!(c.model_in_use(), None);
        c.apply(Happened::Failed("over".into()));
        assert_eq!(
            c.tune(Agent::Codex, Some("first".into()), None),
            (None, None)
        );
    }

    #[test]
    fn chat_controls_keep_models_beyond_the_first_sixteen() {
        let mut c = ready();
        let models = (0..100)
            .map(|i| Model {
                id: format!("provider/model-{i}"),
                name: format!("Model {i}"),
                efforts: vec!["medium".into()],
            })
            .collect();
        c.apply(Happened::Catalog {
            commands: vec![],
            models,
        });
        assert_eq!(c.models.last().unwrap().id, "provider/model-99");
    }

    #[test]
    fn restore_chats_keeps_an_absolute_session_path_longer_than_a_label() {
        let mut chat = Conversation::default();
        let path = std::path::Path::new(if cfg!(windows) {
            "C:/sessions"
        } else {
            "/sessions"
        })
        .join("project".repeat(32))
        .join("chat.jsonl");
        let id = path.to_string_lossy().into_owned();
        chat.apply(Happened::Session(id.clone()));
        assert_eq!(chat.session, Some(id));
    }

    #[test]
    fn what_the_agent_offers_is_kept_short_and_the_newest_wins() {
        let mut conversation = ready();
        conversation.apply(Happened::Catalog {
            commands: vec![Slash {
                name: "review".into(),
                about: "a".repeat(500),
            }],
            models: vec![Model {
                id: "sonnet".into(),
                name: "Sonnet".into(),
                efforts: vec!["low".into()],
            }],
        });
        conversation.apply(Happened::Session("one".into()));
        conversation.apply(Happened::Session("x".repeat(500)));
        conversation.apply(Happened::Usage(Usage {
            context: 10,
            window: 20,
            cost: 30,
            ..Usage::default()
        }));
        assert_eq!(conversation.commands[0].about.len(), MAX_ABOUT);
        assert_eq!(conversation.models[0].id, "sonnet");
        assert_eq!(conversation.session.as_deref(), Some("one"));
        assert_eq!(conversation.usage.map(|u| u.window), Some(20));
        conversation.apply(Happened::Usage(Usage {
            context: 11,
            ..Usage::default()
        }));
        let usage = conversation.usage.unwrap_or_default();
        assert_eq!((usage.context, usage.window, usage.cost), (11, 20, 30));
        conversation.options.mode = Some("plan".into());
        conversation.apply(Happened::ModeEnded);
        conversation.options.model = Some("opus".into());
        conversation.apply(Happened::Refused {
            model: true,
            effort: false,
            why: "no".into(),
        });
        assert_eq!(conversation.options.model, None);
        assert!(matches!(conversation.entries.last(), Some(Entry::Notice(n)) if n == "no"));
        assert_eq!(conversation.options.mode, None);
    }

    fn ready() -> Conversation {
        let mut conversation = Conversation::default();
        conversation.apply(Happened::Ready);
        conversation
    }

    fn said(message: &str, text: &str) -> Happened {
        Happened::Said {
            message: message.into(),
            text: text.into(),
        }
    }

    fn ask() -> Ask {
        Ask {
            id: 7,
            questions: Vec::new(),
            title: "write\n\u{202e}notes".into(),
            choices: vec![Choice {
                id: "once".into(),
                name: "Allow once".into(),
                allows: true,
                lasting: false,
            }],
        }
    }

    #[test]
    fn a_turn_takes_one_prompt_and_joins_the_chunks_of_a_message() {
        let mut conversation = Conversation::default();
        assert!(!conversation.prompt("too early"));
        conversation.apply(Happened::Ready);
        assert_eq!(conversation.activity(), None);
        assert!(!conversation.prompt("  "));
        assert!(conversation.prompt("hello"));
        assert!(!conversation.prompt("again"));
        assert_eq!(conversation.activity(), Some(Activity::Working));
        conversation.apply(said("m", "Do"));
        conversation.apply(said("m", "ne\x1b"));
        conversation.apply(said("n", "Next"));
        conversation.apply(Happened::Stopped { why: None });
        assert_eq!(conversation.activity(), Some(Activity::Done));
        assert_eq!(
            conversation.entries,
            [
                Entry::Prompt("hello".into()),
                Entry::Message {
                    id: "m".into(),
                    text: "Done".into()
                },
                Entry::Message {
                    id: "n".into(),
                    text: "Next".into()
                },
            ]
        );
    }

    #[test]
    fn a_tool_call_keeps_what_an_update_does_not_say() {
        let mut conversation = ready();
        for (title, state) in [
            (Some("write"), None),
            (None, Some(ToolState::Running)),
            (None, Some(ToolState::Done)),
        ] {
            conversation.apply(Happened::Tool {
                id: "t".into(),
                title: title.map(Into::into),
                state,
            });
        }
        assert_eq!(
            conversation.entries,
            [Entry::Tool {
                id: "t".into(),
                title: "write".into(),
                state: ToolState::Done,
                since: 0,
                took: None,
            }]
        );
    }

    #[test]
    fn only_an_offered_choice_answers_a_waiting_permission() {
        let mut conversation = ready();
        conversation.prompt("go");
        conversation.apply(Happened::Asked(ask()));
        assert_eq!(conversation.activity(), Some(Activity::AwaitingReply));
        assert_eq!(conversation.asks[0].title, "write\n\\u{202e}notes");
        let mut hidden = ask();
        let (name, all) = ("a".repeat(MAX_LABEL + 1), hidden.choices[0].clone());
        hidden.choices.push(Choice { name, ..all });
        hidden.choices[0].name = "Allow\u{200b}".into();
        conversation.apply(Happened::Asked(hidden));
        let choices = &conversation.asks[1].choices;
        assert!(matches!(&choices[..], [only] if only.name == "Allow\\u{200b}"));
        conversation.asks.pop();
        assert!(!conversation.answer(7, "always"));
        assert!(!conversation.answer(8, "once"));
        assert!(conversation.answer(7, "once"));
        assert!(!conversation.answer(7, "once"));
        conversation.apply(Happened::Asked(ask()));
        assert!(conversation.cancel());
        assert!(conversation.asks.is_empty());
    }

    #[test]
    fn a_withdrawn_permission_cannot_be_answered_and_leaves_others_pending() {
        let mut conversation = ready();
        conversation.prompt("go");
        conversation.apply(Happened::Asked(ask()));
        conversation.apply(Happened::Asked(Ask { id: 8, ..ask() }));
        conversation.apply(Happened::Withdrawn(7));
        assert!(!conversation.answer(7, "once"));
        assert_eq!(conversation.activity(), Some(Activity::AwaitingReply));
        assert!(conversation.answer(8, "once"));
        assert_eq!(conversation.activity(), Some(Activity::Working));
    }

    #[test]
    fn what_is_too_long_to_show_says_so_and_can_still_be_allowed() {
        let mut conversation = ready();
        for length in [1000, MAX_ASK + 1] {
            let mut asked = ask();
            asked.title = "a".repeat(length);
            asked.choices.push(Choice {
                id: "no".into(),
                name: "Reject".into(),
                allows: false,
                lasting: false,
            });
            conversation.apply(Happened::Asked(asked));
        }
        assert_eq!(conversation.asks[0].title, "a".repeat(1000));
        assert!(conversation.asks[1].title.ends_with(CUT));
        let allows: Vec<bool> = conversation.asks[1]
            .choices
            .iter()
            .map(|c| c.allows)
            .collect();
        assert_eq!(allows, [true, false]);
        // So everything allowed leaves nothing waiting.
        conversation.grant();
        assert!(conversation.asks.is_empty());
    }

    #[test]
    fn nothing_the_agent_names_makes_the_conversation_too_big() {
        let huge = "x".repeat(17 * MAX_TEXT);
        let mut conversation = ready();
        conversation.apply(said(&huge, "a"));
        conversation.apply(said(&huge, "b"));
        for state in [None, Some(ToolState::Done)] {
            conversation.apply(Happened::Tool {
                id: huge.clone(),
                title: None,
                state,
            });
        }
        // Chunks and updates still find what they belong to.
        assert_eq!(conversation.entries.len(), 2);
        for entry in &conversation.entries {
            match entry {
                Entry::Message { id, text } => assert!(id.len() <= MAX_LABEL && text == "ab"),
                Entry::Tool { id, title, .. } => {
                    assert!(id.len() <= MAX_LABEL && title.len() <= MAX_LABEL);
                }
                other => panic!("{other:?}"),
            }
        }
        for _ in 0..MAX_ASKS + 5 {
            let mut asked = ask();
            // An id that cannot be sent back whole is no choice.
            asked.choices[0].id = huge.clone();
            asked.choices.extend((0..99).map(|n| Choice {
                id: n.to_string(),
                name: huge[..1000].into(),
                allows: false,
                lasting: false,
            }));
            conversation.apply(Happened::Asked(asked));
        }
        assert_eq!(conversation.asks.len(), MAX_ASKS);
        let choices = &conversation.asks[0].choices;
        assert_eq!(choices.len(), MAX_CHOICES);
        assert!(
            choices
                .iter()
                .all(|c| c.id.len() <= MAX_LABEL && c.name.len() <= MAX_LABEL)
        );
    }

    #[test]
    fn a_failed_session_takes_nothing_more() {
        let mut conversation = ready();
        conversation.apply(Happened::Failed("gone".into()));
        assert_eq!(conversation.activity(), Some(Activity::Error));
        conversation.apply(Happened::Ready);
        assert!(!conversation.prompt("hello"));
        assert!(!conversation.cancel());
        assert_eq!(conversation.entries, [Entry::Notice("gone".into())]);
    }

    #[test]
    fn a_long_conversation_drops_its_oldest_entries() {
        let mut conversation = ready();
        for n in 0..MAX_ENTRIES + 5 {
            conversation.apply(said(&n.to_string(), "x"));
        }
        assert_eq!(conversation.entries.len(), MAX_ENTRIES);
        assert_eq!(conversation.dropped, 5);
        conversation.apply(said("big", &"é".repeat(MAX_TEXT)));
        let held: usize = conversation.entries.iter().map(Entry::len).sum();
        assert_eq!(conversation.entries.len(), 1);
        assert_eq!(conversation.dropped, MAX_ENTRIES + 5);
        assert!(held <= MAX_TEXT);
    }

    #[test]
    fn granting_takes_permissions_and_leaves_what_only_the_user_decides() {
        let mut conversation = Conversation::default();
        conversation.apply(Happened::Ready);
        conversation.prompt("go");
        for (id, title) in [
            (1, "mcp__docs__read\n{}"),
            (2, "AskUserQuestion\n{}"),
            (3, "ExitPlanMode\n{}"),
        ] {
            let title = title.into();
            conversation.apply(Happened::Asked(Ask { id, title, ..ask() }));
        }
        let allows = ask().choices.iter().find(|c| c.allows).unwrap().id.clone();
        assert_eq!(conversation.grant(), [(1, allows)]);
        let waiting: Vec<_> = conversation.asks.iter().map(|a| a.id).collect();
        assert_eq!(waiting, [2, 3]);
    }

    #[test]
    fn granting_never_leaves_a_standing_permission() {
        let allow = |id: &str, lasting| Choice {
            id: id.into(),
            name: id.into(),
            allows: true,
            lasting,
        };
        let mut conversation = Conversation::default();
        conversation.apply(Happened::Ready);
        conversation.prompt("go");
        for (id, choices) in [
            (1, vec![allow("always", true), allow("once", false)]),
            (2, vec![allow("always", true)]),
        ] {
            conversation.apply(Happened::Asked(Ask {
                id,
                questions: Vec::new(),
                choices,
                ..ask()
            }));
        }
        assert_eq!(conversation.grant(), [(1, "once".to_owned())]);
        assert_eq!(conversation.asks[0].id, 2);
    }

    #[test]
    fn a_conversation_goes_back_to_before_a_prompt_the_agent_can_return_to() {
        let mut c = ready();
        for (text, id) in [("one", "a"), ("two", "b")] {
            assert!(c.prompt(text));
            c.apply(Happened::Checkpoint(id.into()));
            assert_eq!(c.rewind(0), None);
            c.apply(Happened::Stopped { why: None });
        }
        assert_eq!(c.checkpoints, [(0, "a".into()), (1, "b".into())]);
        assert_eq!(c.rewind(5), None);
        assert_eq!(c.rewinds, 0);
        assert_eq!(c.rewind(1).as_deref(), Some("b"));
        assert_eq!(c.rewinds, 1);
        assert_eq!(c.entries, [Entry::Prompt("one".into())]);
        assert_eq!(c.checkpoints, [(0, "a".into())]);
    }

    #[test]
    fn a_checkpoint_is_of_the_prompt_that_began_the_turn_and_follows_dropped_entries() {
        let mut c = ready();
        assert!(c.prompt("one"));
        c.record_steer("more".into());
        c.apply(Happened::Checkpoint("a".into()));
        assert_eq!(c.checkpoints, [(0, "a".into())]);
        c.apply(Happened::Stopped { why: None });
        assert!(c.prompt("two"));
        c.apply(Happened::Checkpoint("b".into()));
        for n in 0..MAX_ENTRIES - 1 {
            c.apply(Happened::Said {
                message: n.to_string(),
                text: "x".into(),
            });
        }
        // Both entries of the first turn are gone, the second prompt is now first.
        assert_eq!(c.checkpoints, [(0, "b".into())]);
        assert_eq!(c.entries[0], Entry::Prompt("two".into()));
    }

    #[test]
    fn steering_waits_for_an_answer_and_keeps_the_queue_intact() {
        let mut c = Conversation::default();
        c.apply(Happened::Ready);
        assert!(c.prompt("go"));
        c.apply(Happened::Asked(ask()));
        assert!(c.queue("later"));
        assert_eq!(c.steer(), None);
        assert_eq!(c.queued, ["later"]);
        c.apply(Happened::Withdrawn(ask().id));
        assert_eq!(c.steer().as_deref(), Some("later"));
    }

    #[test]
    fn a_late_acknowledgement_records_only_the_reserved_batch() {
        let mut c = ready();
        assert!(c.prompt("go"));
        for text in ["one", "two", "/compact", "three"] {
            assert!(c.queue(text));
        }
        c.apply(Happened::Compacting(true));
        assert_eq!(c.take_steer(), None);
        c.apply(Happened::Compacting(false));
        let batch = c.take_steer().unwrap();
        c.reclaim();
        assert_eq!(c.reclaimed, ["three"]);
        assert_eq!(c.entries, [Entry::Prompt("go".into())]);
        c.apply(Happened::Stopped { why: None });
        c.record_steer(batch);
        assert_eq!(c.phase, Phase::Ready);
        assert_eq!(c.entries.last(), Some(&Entry::Prompt("one\ntwo".into())));
        assert_eq!(c.next_queued().as_deref(), Some("/compact"));
    }

    #[test]
    fn the_queue_reaches_a_turn_as_one_prompt_and_stops_at_a_command() {
        let mut conversation = Conversation::default();
        conversation.apply(Happened::Ready);
        assert_eq!(conversation.steer(), None);
        conversation.prompt("go");
        for text in ["one", "two", "/compact", "three"] {
            assert!(conversation.queue(text));
        }
        assert_eq!(conversation.steer().as_deref(), Some("one\ntwo"));
        assert_eq!(
            conversation.entries.last(),
            Some(&Entry::Prompt("one\ntwo".into()))
        );
        assert_eq!(conversation.steer(), None, "a command waits for the turn");
        conversation.apply(Happened::Stopped { why: None });
        assert_eq!(conversation.next_queued().as_deref(), Some("/compact"));
        conversation.reclaim();
        assert_eq!(conversation.reclaimed, ["three"]);
        assert!(conversation.queued.is_empty());
        // Nothing left: what was taken stays for whoever has not read it yet.
        conversation.reclaim();
        assert_eq!(conversation.reclaimed, ["three"]);
        assert_eq!(conversation.reclaims, 1);
        conversation.prompt("again");
        for text in ["/a", "text", "/b"] {
            assert!(conversation.queue(text));
        }
        conversation.reclaim();
        assert_eq!(conversation.reclaimed, ["text"]);
        assert_eq!(conversation.queued, ["/a", "/b"]);
        conversation.reclaim();
        assert_eq!(conversation.reclaimed, ["/a"]);
        assert!(conversation.cancel());
        assert!(conversation.queue("late"));
        conversation.queued.remove(0);
        assert_eq!(conversation.steer(), None, "the turn is stopping");
    }

    #[test]
    fn what_is_sent_during_a_turn_waits_in_order_and_can_be_taken_back() {
        let mut conversation = Conversation::default();
        conversation.apply(Happened::Ready);
        assert!(!conversation.queue("early"), "the agent can take it now");
        conversation.prompt("go");
        assert!(conversation.queue("one") && conversation.queue("two"));
        assert!(!conversation.queue("  "));
        // The row the user pressed may have been sent meanwhile.
        assert!(!conversation.unqueue(0, "two"));
        assert!(conversation.unqueue(0, "one"));
        assert_eq!(conversation.next_queued(), None, "the turn goes on");
        conversation.apply(Happened::Stopped { why: None });
        assert_eq!(conversation.next_queued().as_deref(), Some("two"));
        assert!(conversation.queued.is_empty());
    }

    #[test]
    fn the_queue_says_when_it_is_full_and_outlives_a_failed_agent() {
        let mut conversation = Conversation::default();
        conversation.apply(Happened::Ready);
        conversation.prompt("go");
        assert!(!conversation.fits(&"x".repeat(MAX_TEXT + 1)));
        for n in 0..MAX_QUEUED {
            assert!(conversation.fits("more"));
            assert!(conversation.queue(&n.to_string()));
        }
        assert!(!conversation.fits("more"));
        conversation.apply(Happened::Failed("gone".into()));
        assert_eq!(conversation.queued.len(), MAX_QUEUED);
    }
}
