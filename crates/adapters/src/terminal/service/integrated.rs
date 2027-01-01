//! Integrated agents: the service owns their processes and keeps their conversations, so
//! they outlive the window as a terminal does. A permission is answered only by a window.

use super::{Client, Name, Service, Work, orchestration::allowed, remembered, ring};
use crate::terminal::catalog;
use crate::{
    acp, attachments, claude_sessions, platform,
    terminal::{agents, agents::TERMINAL_VARIABLE, endpoint, wire},
};
use pr00fview_core::domain::profile::{Setup, Tuning};
use pr00fview_core::{
    domain::{
        agent::{Activity, Agent, AiFeature, Presence, chime},
        session::{Conversation, Entry, Happened, Model, Options, Phase, YOLO},
        terminal::TabState,
    },
    ports::{
        session::AgentSession,
        terminal::{AgentCommand, Fault, Resume, Update},
    },
};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Resolve the program in the service's PATH, never relative to the project.
fn executable(env: &endpoint::Env, name: &str) -> std::io::Result<PathBuf> {
    let path = env
        .iter()
        .find(|(key, _)| *key == "PATH" || (cfg!(windows) && key.eq_ignore_ascii_case("PATH")));
    path.into_iter()
        .flat_map(|(_, path)| std::env::split_paths(path))
        .filter(|dir| dir.is_absolute())
        .filter_map(|dir| platform::program_in(&dir, name))
        .find(|file| platform::runs(file))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not found on PATH"))
}

/// What an agent is started with.
struct Start<'a> {
    cwd: &'a Path,
    agent: Agent,
    first: Option<String>,
    chosen: &'a [String],
    resume: Option<&'a str>,
    /// A new or restored worker starts without global edit permissions.
    worker: bool,
}

/// Shared only on the service thread. The report or warning owns retries, so reading
/// it with `wait` removes it even if a rejection is still on the way.
pub(super) type Notice = Rc<Cell<bool>>;

/// How long after its turn a steer may still be answered. Past it, it is taken to be refused.
const ACK_WAIT: Duration = Duration::from_secs(5);
/// How long an agent has to go back, which for Claude Code is to start again.
pub(super) const REWIND_WAIT: Duration = Duration::from_secs(30);

/// A rewind asked for. The conversation stays as it is until the agent says it did it.
#[derive(Clone, Copy)]
struct Rewinding {
    /// The place in its entries of the prompt to go back to before.
    at: usize,
    by: Instant,
}

struct Pending {
    text: String,
    notice: Option<Notice>,
    note: Option<&'static str>,
}

pub(super) struct Integrated {
    /// Tells its process apart from an earlier one of the same tab.
    serial: u64,
    agent: Agent,
    first: Option<String>,
    /// Only the first model catalog may restore preferences. Later ones can arrive
    /// in response to a choice in this very tab.
    restore_tuning: bool,
    /// The model and effort of the profile it was opened with.
    preset: Tuning,
    cwd: PathBuf,
    /// Dropped once over, which ends what the agent left running.
    session: Option<Box<dyn AgentSession>>,
    /// Announced by the process, independent of Claude's unacknowledged stream.
    acknowledges: bool,
    pending: Option<Pending>,
    /// When the pending steer is given up: set once its turn is over.
    unanswered: Option<Instant>,
    /// A rejected steer or a slash command waits out this turn.
    defer: bool,
    conversation: Conversation,
    /// Nothing is sent to the agent meanwhile.
    rewinding: Option<Rewinding>,
    /// Claude Code forgets for good only with the next prompt: until then every start
    /// of it has to be told again where to go back to.
    rewound: Option<String>,
    state: TabState,
    /// Parallel planning is on for it.
    pub(super) planning: bool,
    /// What a change of planning says to the agent along with its next prompt.
    pub(super) owed: Option<&'static str>,
    /// A spawned worker: edits accepted in every chat do not reach it until the user chooses
    /// a mode in its tab. Allowing everything does.
    limited: bool,
    /// Since when it has done what its presence says.
    pub(super) since: Instant,
}

fn seconds() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |since| since.as_secs())
}

/// A restored choice and a live change use the same partial request. Send the
/// pair in one order so that an ACP adapter can check it before the next prompt.
fn send_tuning(
    agent: Agent,
    conversation: &mut Conversation,
    model: Option<String>,
    effort: Option<String>,
    send: impl FnOnce(Option<&str>, Option<&str>),
) -> bool {
    let (model, effort) = conversation.tune(agent, model, effort);
    if model.is_none() && effort.is_none() {
        return false;
    }
    send(model.as_deref(), effort.as_deref());
    true
}

impl Integrated {
    /// Whether a message from another agent would be kept, now or in the queue.
    pub(super) fn takes(&self, text: &str) -> bool {
        self.live() && self.session.is_some() && (self.ready() || self.conversation.fits(text))
    }

    fn can_steer(&self) -> bool {
        !self.defer
            && self.pending.is_none()
            && self.conversation.can_steer()
            && self
                .session
                .as_ref()
                .is_some_and(|s| self.acknowledges || s.steers())
    }

    /// A question or a permission waits for the user.
    pub(super) fn asks(&self) -> bool {
        !self.conversation.asks.is_empty()
    }

    /// Notices never enter the editable queue or pass a queued command.
    pub(super) fn accepts_notice(&self) -> bool {
        self.conversation.queued.is_empty() && (self.ready() || self.can_steer())
    }

    /// `arrived`: the message just came in. One that had to wait moves no command aside:
    /// the user may only now have allowed it.
    fn steer(&mut self, text: String, notice: Option<Notice>, arrived: bool) {
        let Some(session) = &self.session else {
            return;
        };
        let note = self.owed.take();
        match note {
            Some(note) => {
                let note = super::orchestration::planning_note(note);
                session.steer(&format!("{text}\n\n{}", note.trim()));
            }
            None => session.steer(&text),
        }
        if self.acknowledges {
            self.pending = Some(Pending { text, notice, note });
        } else {
            // Claude reads even a late line as a new turn and announces Resumed.
            // Sending it again at Stopped would duplicate it.
            if arrived && self.agent == Agent::ClaudeCode && self.conversation.runs_command() {
                session.background();
            }
            self.conversation.record_steer(text);
            if let Some(told) = notice {
                told.set(true);
            }
        }
    }

    fn acknowledge(&mut self, accepted: bool) {
        self.unanswered = None;
        let Some(Pending { text, notice, note }) = self.pending.take() else {
            return;
        };
        if accepted {
            self.conversation.record_steer(text);
            if let Some(told) = notice {
                told.set(true);
            }
        } else {
            self.defer = true;
            if notice.is_none() {
                self.conversation.queued.insert(0, text);
            }
            // If planning changed back while in flight, the changes cancel out.
            if note.is_some() && self.owed.take().is_none() {
                self.owed = note;
            }
        }
    }

    fn apply(&mut self, event: Happened) {
        match event {
            Happened::Steering => self.acknowledges = true,
            Happened::Steered(accepted) => self.acknowledge(accepted),
            // A stop alone says nothing about acceptance. Keep the slot until
            // its reply, even if the next prompt has already arrived.
            Happened::Stopped { .. } => {
                self.defer = false;
                self.unanswered = self.pending.is_some().then(|| Instant::now() + ACK_WAIT);
            }
            Happened::Failed(_) => self.acknowledge(false),
            _ => {}
        }
        // ACP lists a model's levels only while it is active. A catalog that arrives
        // before a switch lands says nothing about the level asked with it.
        let chosen = &self.conversation.options;
        let asked = match &event {
            Happened::Catalog { models, .. }
                if matches!(self.agent, Agent::OpenCode | Agent::Antigravity)
                    && chosen.model.as_ref().is_some_and(|id| {
                        let other = |m: Option<&Model>| m.is_some_and(|m| m.id != *id);
                        other(models.first()) && other(self.conversation.models.first())
                    }) =>
            {
                chosen.effort.clone()
            }
            _ => None,
        };
        self.conversation.apply(event);
        // A target that left the catalog takes its level with it.
        if asked.is_some() && self.conversation.options.model.is_some() {
            self.conversation.options.effort = asked;
        }
    }

    /// `arrived`: the user just queued something. `tool`: a tool just started.
    fn dispatch(&mut self, arrived: bool, tool: bool) {
        if self.ready() {
            if let Some(text) = self
                .first
                .take()
                .or_else(|| self.conversation.next_queued())
            {
                self.say(&text);
            }
        } else if self.can_steer()
            // An agent that does not acknowledge reads it with the next tool result, so
            // until a tool starts or a command can be moved aside it stays editable.
            && (self.acknowledges || tool || arrived && self.conversation.runs_command())
            && let Some(text) = self.conversation.take_steer()
        {
            self.steer(text, None, arrived);
        }
    }

    fn send(&mut self, text: &str) -> bool {
        if self.ready() && self.conversation.queued.is_empty() {
            return self.say(text);
        }
        if !self.live() || self.session.is_none() || text.trim().is_empty() {
            return false;
        }
        if self.conversation.phase == Phase::Ready {
            // A late acknowledgement or a subagent's question still holds the slot.
            if !self.conversation.fits(text) {
                return false;
            }
            self.conversation.queued.push(text.into());
        } else if !self.conversation.queue(text) {
            return false;
        }
        self.dispatch(true, false);
        self.conversation.queued.is_empty() && self.pending.is_none()
    }

    fn tune(&mut self, model: Option<String>, effort: Option<String>) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        send_tuning(
            self.agent,
            &mut self.conversation,
            model,
            effort,
            |model, effort| {
                session.tune(model, effort);
            },
        )
    }

    fn say(&mut self, text: &str) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        if !self.conversation.prompt(text) {
            return false;
        }
        self.defer = text.starts_with('/');
        if self.rewound.take().is_some()
            && let Some(session) = &self.conversation.session
        {
            remembered::forget_rewound(session);
        }
        self.conversation.since = seconds();
        match self.owed.filter(|_| !text.starts_with('/')) {
            Some(note) => {
                let note = super::orchestration::planning_note(note);
                session.prompt(&format!("{text}\n\n{}", note.trim()));
                self.owed = None;
            }
            None => session.prompt(text),
        }
        true
    }

    pub(super) fn live(&self) -> bool {
        self.state == TabState::Live
    }

    pub(super) fn ready(&self) -> bool {
        self.live()
            && self.session.is_some()
            && self.pending.is_none()
            && self.rewinding.is_none()
            && self.conversation.asks.is_empty()
            && self.conversation.phase == Phase::Ready
    }

    /// Answers for the user, in yolo mode or with everything allowed. True when it did.
    fn grant(&mut self, all: bool) -> bool {
        let yolo = self.conversation.options.mode.as_deref() == Some(YOLO);
        let Some(session) = self.session.as_ref().filter(|_| all || yolo) else {
            return false;
        };
        let granted = self.conversation.grant();
        for (ask, choice) in &granted {
            session.answer(*ask, choice);
        }
        !granted.is_empty()
    }

    pub(super) fn agent(&self) -> Agent {
        self.agent
    }

    pub(super) fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub(super) fn activity(&self) -> Option<Activity> {
        if self.pending.is_some()
            && self.conversation.phase == Phase::Ready
            && self.conversation.asks.is_empty()
        {
            return Some(Activity::Working);
        }
        self.conversation.activity()
    }
}

impl Integrated {
    fn presence(&self) -> Option<Presence> {
        (self.state == TabState::Live).then(|| Presence {
            agent: self.agent,
            activity: self.activity(),
        })
    }
}

/// Claude Code continues the conversation only up to `point`, when given one.
fn go_back(chosen: &mut Vec<String>, point: Option<&str>) {
    // An id that could read as another argument is not passed.
    if let Some(point) = point.filter(|p| !p.is_empty() && !p.starts_with('-')) {
        chosen.extend(["--resume-session-at".into(), point.into()]);
    }
}

fn cannot_go_back(why: &str) -> Happened {
    Happened::Refused {
        model: false,
        effort: false,
        why: format!("Could not go back: {why}"),
    }
}

/// Puts the conversation in the window's mail, once the previous picture left.
pub(super) fn draw(client: &mut Client, tab: u64, held: &Integrated) {
    let mut outbox = client.mail.0.lock().unwrap_or_else(PoisonError::into_inner);
    if outbox.screen.is_none() {
        let update = Update::Conversation(tab, Arc::new(held.conversation.clone()));
        outbox.screen = wire::encode_update(&update);
        client.stale = false;
        client.published = Instant::now();
        drop(outbox);
        client.mail.1.notify_one();
    }
}

/// Claude's names for the modes that are told apart here.
const EDITS: &str = "acceptEdits";
const PLAN: &str = "plan";

impl Service {
    pub(super) fn agent_action(&mut self, id: u64, list: &str, action: AgentCommand) {
        match action {
            AgentCommand::Start { tab, cwd } => {
                let name = (list.into(), tab);
                self.keep_profile(id, &name);
                let role = Setup::plain(Agent::OpenCode);
                self.new_chat(id, name, &cwd, role, None, None)
            }
            AgentCommand::StartProfile {
                tab,
                cwd,
                agent,
                first,
                tuning,
                resume,
                profile,
            } => {
                let name = (list.into(), tab);
                if let Some(profile) = profile
                    && !self.choose_profile(id, &name, &profile)
                {
                    self.send(id, &Update::State(tab, TabState::Interrupted));
                    return;
                }
                // A worker has no workers of its own.
                let worker = resume.as_ref().is_some_and(|resume| resume.worker)
                    || self.awaits_worker(list, &cwd)
                    || remembered::was_worker(&name);
                if !worker {
                    self.keep_profile(id, &name);
                }
                let role = Setup {
                    tuning,
                    ..Setup::plain(agent)
                };
                self.new_chat(id, name, &cwd, role, first, resume)
            }
            AgentCommand::Prompt { tab, text } => {
                self.say_or_keep(&(list.into(), tab), &text);
            }
            AgentCommand::Answer { tab, ask, choice } => {
                self.act(&(list.into(), tab), |conversation, session| {
                    if conversation.answer(ask, &choice) {
                        session.answer(ask, &choice);
                    }
                });
            }
            AgentCommand::Reply { tab, ask, answers } => {
                self.act(&(list.into(), tab), |conversation, session| {
                    if conversation.reply(ask, &answers) {
                        session.reply(ask, &answers);
                    }
                });
            }
            AgentCommand::Tune { tab, model, effort } => {
                let name = (list.into(), tab);
                if let Some(held) = self.agents.get_mut(&name)
                    && held.tune(model, effort)
                {
                    // Save the resulting pair together: changing the model may have
                    // cleared a previously chosen effort.
                    let options = &held.conversation.options;
                    remembered::save_tuning(held.agent, options);
                    self.redraw(&name);
                }
            }
            AgentCommand::Background { tab } => {
                self.act(&(list.into(), tab), |_, session| session.background());
            }
            AgentCommand::Restart {
                tab,
                options,
                resume,
            } => self.restart_agent(id, (list.into(), tab), options, resume),
            AgentCommand::Mode { tab, mode } => self.change_mode(&(list.into(), tab), mode),
            AgentCommand::Rewind { tab, at } => self.rewind(&(list.into(), tab), at),
            AgentCommand::Reclaim { tab } => {
                let name = (list.into(), tab);
                if let Some(held) = self.agents.get_mut(&name) {
                    held.conversation.reclaim();
                    held.dispatch(false, false);
                    self.redraw(&name);
                }
            }
            AgentCommand::Unqueue { tab, at, text } => {
                let name = (list.into(), tab);
                if let Some(held) = self.agents.get_mut(&name)
                    && held.conversation.unqueue(at, &text)
                {
                    held.dispatch(false, false);
                    self.redraw(&name);
                }
            }
            AgentCommand::Cancel { tab } => {
                self.act(&(list.into(), tab), |conversation, session| {
                    if conversation.cancel() {
                        session.cancel();
                    }
                });
            }
        }
    }

    /// Only Claude Code has modes; the change reaches the turn under way. Yolo is the
    /// footer's "allow everything": one setting, so choosing either chooses both.
    fn change_mode(&mut self, name: &Name, mode: String) {
        let known = mode == YOLO || acp::native::claude::MODES.contains(&mode.as_str());
        let claude = |held: &Integrated| held.agent == Agent::ClaudeCode;
        if !known || !self.agents.get(name).is_some_and(claude) {
            return;
        }
        // The user's own choice in a worker's tab lifts its limit.
        let released =
            (self.agents.get_mut(name)).is_some_and(|held| std::mem::take(&mut held.limited));
        if mode == YOLO {
            if !self.allows_all() {
                self.choose_yolo(true);
            } else if released {
                self.follow_permissions();
                self.grant_agents();
            }
            return;
        }
        // Planning is of this tab; asking and accepting edits are of all. Said before yolo
        // ends, so the others go straight to it.
        if mode != PLAN {
            self.choose_edits(mode == EDITS);
        }
        if self.allows_all() {
            self.choose_yolo(false);
        }
        let all = self.allows_all();
        let Some(held) = self.agents.get_mut(name) else {
            return;
        };
        let before = held.presence();
        if let Some(session) = &held.session {
            session.mode(&mode);
        }
        held.conversation.options.mode = Some(mode);
        held.grant(all);
        held.dispatch(false, false);
        self.changed(name, before);
    }

    /// Puts every agent with modes in the mode in force for all of them. One that plans
    /// goes on planning, unless everything is allowed.
    pub(super) fn follow_permissions(&mut self) {
        let all = self.allows_all();
        let wanted = match (all, self.accept_edits) {
            (true, _) => Some(YOLO),
            (false, true) => Some(EDITS),
            (false, false) => None,
        };
        let mut changed = Vec::new();
        for (name, held) in &mut self.agents {
            let mode = held.conversation.options.mode.as_deref();
            let mode = mode.filter(|&mode| mode != "default");
            // A worker takes only yolo, and leaves it when yolo ends.
            let wanted = wanted.filter(|_| all || !held.limited);
            if (held.limited && !all && mode != Some(YOLO))
                || held.agent != Agent::ClaudeCode
                || mode == wanted
                || (!all && mode == Some(PLAN))
            {
                continue;
            }
            if let Some(session) = &held.session {
                session.mode(wanted.unwrap_or("default"));
            }
            held.conversation.options.mode = wanted.map(str::to_owned);
            changed.push(name.clone());
        }
        for name in changed {
            self.redraw(&name);
        }
    }

    /// Answers what waits in every agent that may be granted without the user.
    pub(super) fn grant_agents(&mut self) {
        let all = self.allows_all();
        let names: Vec<Name> = self.agents.keys().cloned().collect();
        for name in names {
            let Some(held) = self.agents.get_mut(&name) else {
                continue;
            };
            let before = held.presence();
            if held.grant(all) {
                held.dispatch(false, false);
                self.changed(&name, before);
            }
        }
    }

    /// Another agent for an idle tab: the same program in the same folder. Its conversation
    /// stays when it is the one continued.
    fn restart_agent(&mut self, id: u64, name: Name, options: Options, resume: Option<String>) {
        let Some(held) = self.agents.get(&name) else {
            return;
        };
        // A turn is never cut by this.
        if held.conversation.phase == Phase::Working
            || held.pending.is_some()
            || held.rewinding.is_some()
        {
            return;
        }
        let (agent, cwd) = (held.agent, held.cwd.clone());
        // A first prompt still to be given goes to the new one.
        let first = held.first.clone();
        let (planning, limited) = (held.planning, held.limited);
        let queued = held.conversation.queued.clone();
        let reclaims = held.conversation.reclaims;
        let rewinds = held.conversation.rewinds;
        let reclaimed = held.conversation.reclaimed.clone();
        let (session, owed) = (held.conversation.session.clone(), held.owed);
        // Looked for before anything ends: a conversation is not lost to an agent that
        // cannot start.
        let program = agent.command();
        let missing = if !cwd.is_dir() {
            Some(Fault::MissingFolder(cwd.clone()))
        } else {
            executable(&endpoint::shell_env(&self.env), program)
                .err()
                .map(|error| Fault::Service(format!("{program} could not start: {error}")))
        };
        if let Some(missing) = missing {
            self.send(id, &Update::Failed(missing));
            return;
        }
        let claude = agent == Agent::ClaudeCode;
        // Only Claude Code takes these; others just begin again.
        let resume = resume.filter(|_| claude);
        let mut options = options;
        if claude {
            let before = &held.conversation.options;
            let changed = |new: &Option<String>, old| new.clone().filter(|_| new != old);
            remembered::choose_tuning(
                agent,
                &changed(&options.model, &before.model),
                &changed(&options.effort, &before.effort),
            );
            // A new conversation takes what was chosen last; a resumed one keeps its own.
            if resume.is_none() {
                let (model, effort) = remembered::tuning(agent);
                options.model = options.model.or(model);
                options.effort = options.effort.or(effort);
            }
        } else {
            // No mode or startup flags. Recheck preferences against the new catalog.
            options = Options::default();
        }
        let same = resume.is_some() && resume == session;
        let kept = held.rewound.clone().filter(|_| same);
        let rewound = kept.or_else(|| resume.as_deref().and_then(remembered::rewound));
        let mut chosen = match claude {
            true => acp::native::claude::chosen(&options, resume.as_deref()),
            false => Vec::new(),
        };
        go_back(&mut chosen, rewound.as_deref());
        // Another conversation has to be told again; in the same one a change not told stands.
        let owed = match same {
            true => owed,
            false => planning.then_some(super::orchestration::PLAN),
        };
        let mut conversation = Conversation::default();
        let mut point = None;
        if let Some(resume) = &resume {
            if same {
                conversation.dropped = held.conversation.dropped;
                conversation.entries = held.conversation.entries.clone();
                conversation.usage = held.conversation.usage;
                conversation.breakdown = held.conversation.breakdown.clone();
                conversation.checkpoints = held.conversation.checkpoints.clone();
                // What it will answer next is in its transcript.
                point = self.transcript(&cwd, resume).1;
            } else {
                point = self.recall(&mut conversation, &cwd, resume);
            }
        }
        conversation.session = resume;
        conversation.options = options;
        conversation.queued = queued;
        conversation.reclaims = reclaims;
        conversation.rewinds = rewinds;
        conversation.reclaimed = reclaimed;
        self.close_agent(&name);
        let start = Start {
            cwd: &cwd,
            agent,
            first,
            chosen: &chosen,
            resume: None,
            worker: limited,
        };
        self.start_agent(id, name.clone(), start);
        if let Some(held) = self.agents.get_mut(&name) {
            held.conversation = conversation;
            (held.planning, held.owed) = (planning, owed);
            held.limited = limited;
            held.rewound = rewound;
            if let (Some(session), Some(point)) = (&held.session, &point) {
                session.seed(point);
            }
            self.follow_permissions();
            self.changed(&name, None);
            self.announce(&name.0, &self.planning_tabs(&name.0));
            self.tell_resumable(&name);
        }
    }

    /// What was said in the saved conversation `id` of `folder`, and the checkpoint of
    /// its next prompt.
    fn transcript(&self, folder: &Path, id: &str) -> (Vec<Happened>, Option<String>) {
        let env = &self.env;
        let var = |key: &str| env.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone());
        claude_sessions::config_folder(var)
            .map(|config| {
                let upto = remembered::rewound(id);
                claude_sessions::history(&config, folder, id, upto.as_deref())
            })
            .unwrap_or_default()
    }

    /// Tells that conversation again, and gives the checkpoint of its next prompt.
    fn recall(&self, conversation: &mut Conversation, folder: &Path, id: &str) -> Option<String> {
        let (history, point) = self.transcript(folder, id);
        for happened in history {
            conversation.apply(happened);
        }
        point
    }

    /// What a window keeps to bring the chat of `name` back after this service is gone.
    fn resumable(&self, name: &Name) -> Option<Update> {
        let held = self.agents.get(name)?;
        Some(Update::Resumable(name.1, held.conversation.session.clone()))
    }

    fn tell_resumable(&mut self, name: &Name) {
        if let Some(update) = self.resumable(name) {
            self.announce(&name.0, &update);
        }
    }

    /// A chat the user opens, with what they chose in earlier ones, or one a window brings
    /// back on the conversation it had.
    fn new_chat(
        &mut self,
        id: u64,
        name: Name,
        cwd: &Path,
        role: Setup,
        first: Option<String>,
        resume: Option<Resume>,
    ) {
        let Setup { agent, tuning, .. } = role;
        // A tab whose agent still runs keeps what it has.
        if self.agents.get(&name).is_some_and(Integrated::live) {
            let start = Start {
                cwd,
                agent,
                first,
                chosen: &[],
                resume: None,
                worker: false,
            };
            self.start_agent(id, name, start);
            return;
        }
        let session = resume.as_ref().map(|resume| resume.session.as_str());
        // Claude takes preferences at launch. A resumed conversation keeps its own.
        // Other agents receive Tune when they advertise the available models.
        // A restored chat is not the worker some spawn waits for.
        let task = match session {
            Some(_) => None,
            None => self.awaited_chat(&name.0, cwd, agent),
        };
        // What a profile asks for stands in place of what was chosen last.
        let (task, preset) = match task {
            Some((task, preset)) => (Some(task), preset),
            None => (None, tuning),
        };
        let mut options = Options::default();
        let mut chosen = if agent == Agent::ClaudeCode {
            if session.is_none() {
                (options.model, options.effort) = preset.or(remembered::tuning(agent));
            }
            acp::native::claude::chosen(&options, session)
        } else {
            Vec::new()
        };
        let claude = session.filter(|_| agent == Agent::ClaudeCode);
        let rewound = claude.and_then(remembered::rewound);
        go_back(&mut chosen, rewound.as_deref());
        let spawned = task.is_some();
        let worker = spawned || resume.as_ref().is_some_and(|resume| resume.worker);
        // Record the limit before announcing a live tab, even if the service is
        // killed before the window can save a conversation id.
        if worker && let Err(error) = remembered::remember_worker(&name) {
            let why = format!("Cannot save the worker's permissions: {error}");
            self.send(id, &Update::Failed(Fault::Service(why)));
            self.send(id, &Update::State(name.1, TabState::Interrupted));
            return;
        }
        let worker = worker || remembered::was_worker(&name);
        let first = task.or(first).filter(|_| session.is_none());
        let start = Start {
            cwd,
            agent,
            first,
            chosen: &chosen,
            resume: session,
            worker,
        };
        self.start_agent(id, name.clone(), start);
        if session.is_none()
            && let Some(held) = self.agents.get_mut(&name)
        {
            held.preset = preset;
        }
        if spawned && self.agents.contains_key(&name) {
            self.start_chat(&name, cwd);
        }
        // As with terminals, a worker plans nothing.
        let planning = !worker && remembered::planning() && allowed(AiFeature::Spawn);
        let mut recalled = Conversation::default();
        let mut point = None;
        if let Some(session) = claude {
            point = self.recall(&mut recalled, cwd, session);
            if recalled.entries.is_empty() {
                recalled.entries.push(Entry::Notice(
                    "The saved transcript of this conversation was not found.".into(),
                ));
            }
        }
        recalled.session = session.map(str::to_owned);
        let Some(held) = self.agents.get_mut(&name) else {
            return;
        };
        if session.is_some() {
            held.conversation = recalled;
            held.rewound = rewound;
            if let (Some(agent), Some(point)) = (&held.session, &point) {
                agent.seed(point);
            }
        }
        held.conversation.options.model = options.model;
        held.conversation.options.effort = options.effort;
        // A resumed conversation was told already.
        let owed = (planning && session.is_none()).then_some(super::orchestration::PLAN);
        (held.planning, held.owed) = (planning, owed);
        if session.is_some() {
            // The mode in force goes into the conversation that was put back.
            self.follow_permissions();
        }
        self.redraw(&name);
        self.announce(&name.0, &self.planning_tabs(&name.0));
        self.tell_resumable(&name);
    }

    fn start_agent(&mut self, id: u64, name: Name, start: Start) {
        let Start {
            cwd,
            agent,
            first,
            chosen,
            resume,
            worker,
        } = start;
        // A tab holds one process.
        if let Some(held) = self.agents.get(&name)
            && held.state == TabState::Live
        {
            self.send(id, &Update::State(name.1, TabState::Live));
            return;
        }
        self.dismissed.retain(|gone| *gone != name);
        self.close_agent(&name);
        if !cwd.is_dir() {
            self.send(id, &Update::Failed(Fault::MissingFolder(cwd.into())));
            self.send(id, &Update::State(name.1, TabState::Interrupted));
            return;
        }
        let limited =
            worker || self.is_worker(&name) || self.awaited_chat(&name.0, cwd, agent).is_some();
        match self.spawn_agent(&name, agent, cwd, chosen, resume) {
            Ok((serial, session)) => {
                self.agents.insert(
                    name.clone(),
                    Integrated {
                        serial,
                        agent,
                        first,
                        restore_tuning: agent != Agent::ClaudeCode,
                        preset: Tuning::default(),
                        cwd: cwd.into(),
                        session: Some(session),
                        acknowledges: false,
                        pending: None,
                        unanswered: None,
                        defer: false,
                        conversation: Conversation::default(),
                        rewinding: None,
                        rewound: None,
                        state: TabState::Live,
                        planning: false,
                        owed: None,
                        limited,
                        since: Instant::now(),
                    },
                );
                self.announce(&name.0, &Update::State(name.1, TabState::Live));
                self.announce(&name.0, &self.planning_tabs(&name.0));
                self.changed(&name, None);
                self.follow_permissions();
            }
            Err(error) => {
                let why = format!("{} could not start: {error}", agent.command());
                let tab = name.1;
                self.send(id, &Update::Failed(Fault::AgentNotStarted { tab, why }));
            }
        }
    }

    /// A process of `agent` for the tab `name`, and the serial that tells what it reports.
    pub(super) fn spawn_agent(
        &mut self,
        name: &Name,
        agent: Agent,
        cwd: &Path,
        chosen: &[String],
        resume: Option<&str>,
    ) -> std::io::Result<(u64, Box<dyn AgentSession>)> {
        self.serial += 1;
        let serial = self.serial;
        let (tells, ends) = (self.work.clone(), self.work.clone());
        let mut env = endpoint::shell_env(&self.env);
        // Named as a terminal is, so it can coordinate workers and run declared commands.
        let terminal = format!("{}:{}", name.1, name.0);
        env.insert(TERMINAL_VARIABLE.into(), terminal.into());
        let program = agent.command();
        // Claude Code reads the pasted images without asking for that folder each time.
        let mut chosen = chosen.to_vec();
        let var = |key: &str| env.get(std::ffi::OsStr::new(key)).cloned();
        if agent == Agent::ClaudeCode
            && let Some(folder) = attachments::folder(var)
            && std::fs::create_dir_all(&folder).is_ok()
            && let Ok(folder) = folder.into_os_string().into_string()
        {
            chosen.extend(["--add-dir".into(), folder]);
        }
        let started = executable(&env, program).and_then(|path| {
            acp::start_agent(
                (agent, resume),
                &chosen,
                path.into(),
                env,
                cwd,
                move |happened| {
                    let _ = tells.send(Work::Agent(serial, happened));
                },
                move |code| {
                    let _ = ends.send(Work::AgentExited(serial, code));
                },
            )
        });
        started.map(|session| {
            self.agent_processes.push((name.clone(), session.running()));
            (serial, Box::new(session) as Box<dyn AgentSession>)
        })
    }

    /// Asks the agent of `name` to forget the prompt at `at` of its conversation and all
    /// that followed.
    fn rewind(&mut self, name: &Name, at: usize) {
        let Some(held) = self.agents.get_mut(name) else {
            return;
        };
        if !held.ready() || !held.conversation.queued.is_empty() {
            return;
        }
        let Some(point) = held.conversation.checkpoint(at).map(str::to_owned) else {
            return;
        };
        // Starting again would end what still runs aside.
        if held.agent == Agent::ClaudeCode && !held.conversation.subagents.is_empty() {
            held.conversation
                .apply(cannot_go_back("a subagent or command is still running"));
            self.redraw(name);
            return;
        }
        held.rewinding = Some(Rewinding {
            at,
            by: Instant::now() + self.rewind_wait,
        });
        if held.agent != Agent::ClaudeCode {
            if let Some(session) = &held.session {
                session.rewind(&point);
            }
            return;
        }
        // Empty: before the first prompt there is nothing to continue.
        let resume = (!point.is_empty()).then(|| held.conversation.session.clone());
        if resume == Some(None) {
            self.not_rewound(name, "Claude Code has not said which conversation this is");
            return;
        }
        let point = (!point.is_empty()).then_some(point);
        if let Err(error) = self.start_again(name, resume.flatten(), point.as_deref()) {
            self.not_rewound(name, &error.to_string());
        }
    }

    /// Puts a new Claude Code process behind the conversation of `name`, which stays as it
    /// is, continuing `resume` as it was at `point`. The one it had ends only once the new
    /// one has started.
    fn start_again(
        &mut self,
        name: &Name,
        resume: Option<String>,
        point: Option<&str>,
    ) -> std::io::Result<()> {
        let Some(held) = self.agents.get(name) else {
            return Ok(());
        };
        let (agent, cwd) = (held.agent, held.cwd.clone());
        let mut chosen = acp::native::claude::chosen(&held.conversation.options, resume.as_deref());
        go_back(&mut chosen, point);
        let (serial, session) = self.spawn_agent(name, agent, &cwd, &chosen, None)?;
        if let Some(held) = self.agents.get_mut(name) {
            held.serial = serial;
            held.session = Some(session);
        }
        Ok(())
    }

    /// The agent went back: so does what is shown.
    fn rewound(&mut self, name: &Name) {
        let planning = |held: &Integrated| held.planning;
        let tell = self.agents.get(name).is_some_and(planning);
        let Some(held) = self.agents.get_mut(name) else {
            return;
        };
        let Some(Rewinding { at, .. }) = held.rewinding.take() else {
            return;
        };
        let before = held.presence();
        if let Some(point) = held.conversation.rewind(at)
            && held.agent == Agent::ClaudeCode
        {
            if point.is_empty() {
                held.conversation.session = None;
            }
            held.rewound = (!point.is_empty()).then_some(point);
            if let (Some(session), Some(point)) = (&held.conversation.session, &held.rewound) {
                remembered::remember_rewound(session, point);
            }
        }
        // It may have forgotten that it was told.
        if tell {
            held.owed = Some(super::orchestration::PLAN);
        }
        held.dispatch(false, false);
        self.changed(name, before);
        self.tell_resumable(name);
    }

    /// The agent did not go back: nothing shown changes, and the chat says why.
    fn not_rewound(&mut self, name: &Name, why: &str) {
        let Some(held) = self.agents.get_mut(name) else {
            return;
        };
        held.rewinding = None;
        let before = held.presence();
        held.conversation.apply(cannot_go_back(why));
        held.dispatch(false, false);
        self.changed(name, before);
    }

    /// The new Claude Code process did not come up: one with everything still remembered
    /// takes its place.
    fn resume_all(&mut self, name: &Name, why: &str) {
        let session = self
            .agents
            .get(name)
            .and_then(|held| held.conversation.session.clone());
        // An earlier rewind still to be written down stands.
        let point = self.agents.get(name).and_then(|held| held.rewound.clone());
        if let Err(error) = self.start_again(name, session, point.as_deref()) {
            let why = format!("Claude Code could not start again: {error}");
            if let Some(held) = self.agents.get_mut(name) {
                held.rewinding = None;
                held.conversation.apply(Happened::Failed(why));
                held.session = None;
            }
            self.redraw(name);
            return;
        }
        // It continues the whole conversation and does not say where that ends.
        if let Some(held) = self.agents.get(name)
            && let Some(id) = &held.conversation.session
            && let Some(point) = self.transcript(&held.cwd, id).1
            && let Some(session) = &held.session
        {
            session.seed(&point);
        }
        self.not_rewound(name, why);
    }

    /// When the first rewind that is not answered is given up.
    pub(super) fn next_unrewound(&self) -> Option<Instant> {
        let rewinding = self.agents.values().filter_map(|held| held.rewinding);
        rewinding.map(|r| r.by).min()
    }

    pub(super) fn give_up_rewinds(&mut self) {
        let now = Instant::now();
        let due: Vec<(Name, Agent)> = self
            .agents
            .iter()
            .filter(|(_, held)| held.rewinding.is_some_and(|r| r.by <= now))
            .map(|(name, held)| (name.clone(), held.agent))
            .collect();
        for (name, agent) in due {
            if agent == Agent::ClaudeCode {
                self.resume_all(&name, "it did not start in time");
                continue;
            }
            // Whether it forgot is unknown, so it cannot go on under what is shown.
            let Some(held) = self.agents.get_mut(&name) else {
                continue;
            };
            let before = held.presence();
            held.rewinding = None;
            held.session = None;
            held.state = TabState::Ended(None);
            held.conversation.apply(Happened::Failed(
                "The agent did not answer to going back, so it was ended".into(),
            ));
            self.announce(&name.0, &Update::State(name.1, TabState::Ended(None)));
            self.changed(&name, before);
        }
    }

    /// When the first unanswered steer is given up.
    pub(super) fn next_unanswered(&self) -> Option<Instant> {
        self.agents
            .values()
            .filter_map(|held| held.unanswered)
            .min()
    }

    /// An agent that never answers a steer must not hold its chat: what was written goes
    /// as a prompt.
    pub(super) fn give_up_steers(&mut self) {
        let now = Instant::now();
        let due: Vec<Name> = self
            .agents
            .iter()
            .filter(|(_, held)| held.unanswered.is_some_and(|at| at <= now))
            .map(|(name, _)| name.clone())
            .collect();
        for name in due {
            let Some(held) = self.agents.get_mut(&name) else {
                continue;
            };
            let before = held.presence();
            held.acknowledge(false);
            held.dispatch(false, false);
            self.changed(&name, before);
        }
    }

    /// Send a fixed line once. The caller retains the notice until accepted or read.
    pub(super) fn notify_chat(&mut self, name: &Name, line: String, told: Notice, arrived: bool) {
        let Some(held) = self.agents.get_mut(name).filter(|h| h.accepts_notice()) else {
            return;
        };
        let before = held.presence();
        if held.ready() {
            told.set(held.say(&line));
        } else {
            held.steer(line, Some(told), arrived);
        }
        self.changed(name, before);
    }

    /// False while the message waits, including for acknowledgement.
    pub(super) fn say_or_keep(&mut self, name: &Name, text: &str) -> bool {
        let Some(held) = self.agents.get_mut(name) else {
            return false;
        };
        let before = held.presence();
        let said = held.send(text);
        self.changed(name, before);
        said
    }

    /// The integrated agents of `list`, as other agents see them.
    pub(super) fn integrated_peers(&self, list: &str) -> impl Iterator<Item = agents::Peer> {
        self.agents
            .iter()
            .filter(move |(name, _)| name.0 == list)
            .filter_map(|(name, held)| {
                Some(agents::Peer {
                    tab: name.1,
                    presence: held.presence()?,
                    folder: Some(held.cwd.clone()),
                })
            })
    }

    /// Lets `act` change a conversation and tell its agent.
    fn act(&mut self, name: &Name, act: impl FnOnce(&mut Conversation, &dyn AgentSession)) {
        let Some(held) = self.agents.get_mut(name) else {
            return;
        };
        let before = held.presence();
        if let Some(session) = &held.session {
            act(&mut held.conversation, session.as_ref());
            held.dispatch(false, false);
        }
        self.changed(name, before);
    }

    fn agent_name(&self, serial: u64) -> Option<Name> {
        self.agents
            .iter()
            .find(|(_, held)| held.serial == serial)
            .map(|(name, _)| name.clone())
    }

    pub(super) fn happened(&mut self, serial: u64, happened: Happened) {
        let Some(name) = self.agent_name(serial) else {
            return;
        };
        let all = self.allows_all();
        let Some(held) = self.agents.get_mut(&name) else {
            return;
        };
        // ACP may echo a prompt we already showed when we sent it.
        if matches!(happened, Happened::Recalled(_)) && held.conversation.phase != Phase::Starting {
            return;
        }
        let rewinding = held.rewinding.is_some();
        match &happened {
            Happened::Rewound(Ok(())) => return self.rewound(&name),
            Happened::Rewound(Err(why)) => return self.not_rewound(&name, why),
            // The new Claude Code process is up, on what was asked, or could not be.
            Happened::Failed(why) if rewinding && held.agent == Agent::ClaudeCode => {
                return self.resume_all(&name, why);
            }
            _ => {}
        }
        let back =
            rewinding && held.agent == Agent::ClaudeCode && matches!(happened, Happened::Ready);
        let before = held.presence();
        // What the agent refused is not asked of the next one.
        if let Happened::Refused { model, effort, .. } = &happened {
            // What a profile asked for was never remembered.
            let model = *model && held.preset.model.is_none();
            let effort = *effort && held.preset.effort.is_none();
            remembered::forget_tuning(held.agent, model, effort);
        }
        // A tool that starts is sure to answer, and the agent reads with the answer
        // what was written to it meanwhile.
        let runs = matches!(&happened, Happened::Tool { title: Some(_), .. });
        let session = held.conversation.session.clone();
        let catalog = matches!(happened, Happened::Catalog { .. });
        held.apply(happened);
        if catalog {
            catalog::keep(held.agent, &held.conversation.models);
        }
        if back {
            return self.rewound(&name);
        }
        // A command-only update must not consume the pending model choice. Queue
        // Tune before Ready can send a first prompt, including a worker's task.
        if catalog && held.restore_tuning && !held.conversation.models.is_empty() {
            held.restore_tuning = false;
            let (model, effort) = held.preset.or(remembered::tuning(held.agent));
            // Only what was remembered is forgotten when the agent no longer offers it.
            let saved = (
                held.preset.model.is_none() && model.is_some(),
                held.preset.effort.is_none() && effort.is_some(),
            );
            held.tune(model, effort);
            let options = &held.conversation.options;
            let dropped = (held.preset.model.is_some() && options.model != held.preset.model)
                || (held.preset.effort.is_some() && options.effort != held.preset.effort);
            remembered::forget_tuning(
                held.agent,
                saved.0 && options.model.is_none(),
                saved.1 && options.effort.is_none(),
            );
            if dropped {
                held.conversation.apply(Happened::Refused {
                    model: false,
                    effort: false,
                    why: "The agent does not offer the model or effort of the profile; it \
                          runs without it."
                        .into(),
                });
            }
        }
        let moved = held.conversation.session != session;
        held.conversation.stamp(seconds());
        // Granted before anyone is told it waits.
        held.grant(all);
        held.dispatch(false, runs);
        if held.conversation.phase == Phase::Over {
            held.first = None;
            held.session = None;
        }
        self.changed(&name, before);
        if moved {
            self.tell_resumable(&name);
        }
    }

    pub(super) fn agent_exited(&mut self, serial: u64, code: Option<i32>) {
        let Some(name) = self.agent_name(serial) else {
            return;
        };
        if let Some(held) = self.agents.get_mut(&name) {
            let before = held.presence();
            held.acknowledge(false);
            held.rewinding = None;
            held.state = TabState::Ended(code);
            held.session = None;
            self.announce(&name.0, &Update::State(name.1, TabState::Ended(code)));
            self.announce(&name.0, &self.planning_tabs(&name.0));
            self.changed(&name, before);
        }
    }

    /// Redraws a conversation and tells what its agent does now.
    fn changed(&mut self, name: &Name, before: Option<Presence>) {
        self.redraw(name);
        let Some(presence) = self.agents.get(name).map(Integrated::presence) else {
            return;
        };
        if presence == before {
            return;
        }
        if presence.and_then(|p| p.activity) != before.and_then(|p| p.activity)
            && let Some(held) = self.agents.get_mut(name)
        {
            held.since = Instant::now();
        }
        self.note_worker(name, before, presence);
        if !self.listened(&name.0)
            && let Some(worth) = chime(before, presence)
        {
            ring(worth, self.role(name));
        }
        self.announce(&name.0, &Update::Agent(name.1, presence));
    }

    pub(super) fn close_agent(&mut self, name: &Name) {
        if self.agents.remove(name).is_some() {
            self.redraw(name);
        }
    }

    pub(super) fn agent_records(&self, list: &str) -> Vec<(u64, TabState)> {
        self.agents
            .iter()
            .filter(|(name, _)| name.0 == list)
            .map(|(name, held)| (name.1, held.state))
            .collect()
    }

    pub(super) fn send_agents(&mut self, id: u64, list: &str) {
        let found: Vec<(u64, Presence)> = self
            .agents
            .iter()
            .filter(|(name, _)| name.0 == list)
            .filter_map(|(name, held)| Some((name.1, held.presence()?)))
            .collect();
        for (tab, presence) in found {
            self.send(id, &Update::Agent(tab, Some(presence)));
        }
        // What changed with no window to hear it.
        let chats: Vec<Update> = (self.agents.keys())
            .filter(|name| name.0 == list)
            .filter_map(|name| self.resumable(name))
            .collect();
        for update in chats {
            self.send(id, &update);
        }
    }

    /// Where an agent runs: such a folder is in use.
    pub(super) fn agent_folders(&self) -> impl Iterator<Item = PathBuf> {
        self.agents
            .values()
            .filter(|held| held.state == TabState::Live)
            .map(|held| held.cwd.clone())
    }

    /// An agent keeps the service up with no window, like a program in a terminal.
    pub(super) fn agent_running(&self) -> bool {
        self.agents
            .values()
            .any(|held| held.state == TabState::Live)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::domain::session::Model;

    #[test]
    fn chat_controls_send_the_saved_acp_pair_before_the_first_prompt() {
        let model = |id: &str, levels: &[&str]| Model {
            id: id.into(),
            name: id.into(),
            efforts: levels.iter().map(|s| s.to_string()).collect(),
        };
        let catalog = |models| Happened::Catalog {
            commands: vec![],
            models,
        };
        for agent in [Agent::Antigravity, Agent::OpenCode] {
            let mut c = Conversation::default();
            c.apply(catalog(vec![model("a", &["low"]), model("b", &[])]));
            let mut sent = Vec::new();
            assert!(send_tuning(
                agent,
                &mut c,
                Some("b".into()),
                Some("high".into()),
                |id, level| {
                    sent.push((id.map(str::to_owned), level.map(str::to_owned)));
                }
            ));
            assert_eq!(sent, [(Some("b".into()), Some("high".into()))]);
            assert!(c.efforts().is_empty());
            assert_eq!(c.options.effort.as_deref(), Some("high"));
            c.apply(Happened::Effort(Some("low".into())));
            c.apply(Happened::Ready);
            assert!(c.prompt("first task"));
            c.apply(catalog(vec![model("b", &["low", "high"]), model("a", &[])]));
            assert_eq!(c.options.model.as_deref(), Some("b"));
            assert_eq!(c.effort_in_use(), Some("high"));
            assert_eq!(c.phase, Phase::Working);
        }
    }
}
