//! Pi's JSONL RPC. A prompt response acknowledges the command. Only agent_settled
//! covers a whole run, including automatic retries, compaction and follow-ups.
use super::{Action, Input, Protocol};
use pr00fview_core::domain::{
    session::{Ask, Choice, Happened, MAX_ASKS, Model, Slash, ToolState, Usage},
    usage::Tokens,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

pub(super) const ARGS: &[&str] = &["--mode", "rpc"];

#[derive(Default)]
struct Discovery {
    commands: Option<Vec<Slash>>,
    models: Option<Vec<PiModel>>,
    current: Option<PiModel>,
    ready: bool,
}

struct PiModel {
    window: Option<u64>,
    provider: String,
    id: String,
    choice: Model,
}

impl PiModel {
    fn parse(value: &Value) -> Option<Self> {
        let provider = value["provider"].as_str()?;
        let id = value["id"].as_str()?;
        if provider.trim().is_empty() || id.trim().is_empty() {
            return None;
        }
        let name = value["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(id);
        // Model IDs often contain slashes. Escape the provider only, and send
        // the original pair back to Pi without parsing the display key.
        let key = provider.replace('%', "%25").replace('/', "%2F");
        let mut efforts = Vec::new();
        if value["reasoning"] == true {
            let map = &value["thinkingLevelMap"];
            for level in ["off", "minimal", "low", "medium", "high", "xhigh", "max"] {
                // A null mapping hides a level. The top two are opt-in.
                if map
                    .get(level)
                    .map_or(!matches!(level, "xhigh" | "max"), Value::is_string)
                {
                    efforts.push(level.to_owned());
                }
            }
        }
        Some(Self {
            window: value["contextWindow"].as_u64(),
            provider: provider.into(),
            id: id.into(),
            choice: Model {
                id: format!("{key}/{id}"),
                name: format!("{name} ({provider})"),
                efforts,
            },
        })
    }
}

fn commands(data: &Value) -> Vec<Slash> {
    let Some(commands) = data["commands"].as_array() else {
        return Vec::new();
    };
    commands
        .iter()
        .filter_map(|item| {
            let name = item["name"].as_str()?.trim().trim_start_matches('/');
            if name == "compact" || name.is_empty() || name.contains(char::is_whitespace) {
                return None;
            }
            Some(Slash {
                name: name.into(),
                about: item["description"].as_str().unwrap_or_default().into(),
            })
        })
        .chain(std::iter::once(super::compact_command()))
        .collect()
}

#[derive(Default)]
struct Tune {
    model: Option<String>,
    effort: Option<String>,
}

enum Change {
    Model(String),
    Effort(String),
}

fn refused(model: bool, effort: bool, why: String) -> Action {
    Action::Tell(Happened::Refused { model, effort, why })
}

fn ready(out: &mut Vec<Action>) {
    out.push(Action::Tell(Happened::Steering));
    out.push(Action::Tell(Happened::Ready));
}

#[derive(Default)]
pub(super) struct Pi {
    initializing: bool,
    session: Option<String>,
    discovery: Option<Discovery>,
    models: Vec<PiModel>,
    current: Option<String>,
    effort: Option<String>,
    tune: Tune,
    changing: Option<Change>,
    next_change: u64,
    waiting: Option<String>,
    turn: u64,
    prompt_id: String,
    compacting: bool,
    next_steer: u64,
    // Pi may acknowledge a steer after settlement. Only its response can
    // tell the service whether to recover the message for the next turn.
    pending_steer: Option<String>,
    running: bool,
    aborting: bool,
    message: u64,
    streamed: usize,
    failure: Option<String>,
    next_ask: u64,
    pending: BTreeMap<u64, String>,
    /// Whether this run's prompt was already looked up as a checkpoint.
    marked: bool,
    /// A fork asked for and not answered.
    forking: bool,
}

fn recalled(index: usize, item: &Value) -> Option<Happened> {
    let content = &item["content"];
    match item["role"].as_str()? {
        "user" => Some(Happened::Recalled(super::history_text(content))),
        "assistant" => {
            let text = super::history_text(content);
            (!text.is_empty()).then(|| Happened::Said {
                message: format!("history-{index}"),
                text,
            })
        }
        "toolResult" => Some(Happened::Tool {
            id: item["toolCallId"].as_str()?.into(),
            title: item["toolName"].as_str().map(str::to_owned),
            state: item["isError"].as_bool().map(|failed| {
                if failed {
                    ToolState::Failed
                } else {
                    ToolState::Done
                }
            }),
        }),
        _ => None,
    }
}

fn cancelled(id: &str) -> Action {
    Action::Send(json!({"type":"extension_ui_response","id":id,"cancelled":true}))
}

impl Pi {
    pub(super) fn new(resume: Option<&str>) -> Self {
        Self {
            session: resume.map(str::to_owned),
            ..Self::default()
        }
    }

    fn initialize(&mut self, out: &mut Vec<Action>) {
        self.initializing = true;
        out.push(Action::Send(json!({"id":"init","type":"get_state"})));
    }

    fn start(&mut self, data: &Value, out: &mut Vec<Action>) {
        // Older bridges acknowledge get_state with no session data and only
        // accept prompts from here on.
        if data.as_object().is_none_or(|state| state.is_empty()) {
            // Nothing says they answer a steer.
            out.push(Action::Tell(Happened::Ready));
            return;
        }
        self.effort = data["thinkingLevel"].as_str().map(str::to_owned);
        self.discovery = Some(Discovery {
            current: PiModel::parse(&data["model"]),
            ..Discovery::default()
        });
        out.push(Action::Send(json!({"id":"commands","type":"get_commands"})));
        out.push(Action::Send(
            json!({"id":"models","type":"get_available_models"}),
        ));
        // A known request gives us a way to signal Ready even if this Pi
        // silently ignores an optional command. Late replies can still arrive.
        out.push(Action::Send(json!({"id":"ready","type":"get_state"})));
    }

    fn discover(&mut self, id: &str, data: &Value, out: &mut Vec<Action>) {
        let Some(mut discovery) = self.discovery.take() else {
            return;
        };
        match id {
            "commands" => discovery.commands = Some(commands(data)),
            "models" => {
                discovery.models = Some(
                    data["models"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(PiModel::parse)
                        .collect(),
                )
            }
            "ready" if !discovery.ready => {
                discovery.ready = true;
                ready(out);
            }
            _ => {}
        }
        let Discovery {
            commands: Some(commands),
            models: Some(models),
            current,
            ready: already_ready,
        } = discovery
        else {
            self.discovery = Some(discovery);
            return;
        };
        // Prefer catalog metadata when get_state only gave an ID, but keep
        // the current model even if it's absent from get_available_models.
        self.models = models;
        if let Some(current) = current {
            self.current = Some(current.choice.id.clone());
            if let Some(i) = self
                .models
                .iter()
                .position(|m| m.choice.id == current.choice.id)
            {
                self.models[i].window = current.window.or(self.models[i].window);
                self.models[..=i].rotate_right(1);
            } else {
                self.models.insert(0, current);
            }
        }
        let mut seen = HashSet::new();
        self.models.retain(|m| seen.insert(m.choice.id.clone()));
        out.push(Action::Tell(Happened::Catalog {
            commands,
            models: self.models.iter().map(|m| m.choice.clone()).collect(),
        }));
        self.report_effort(out);
        if !already_ready {
            ready(out);
        }
    }

    fn report_effort(&mut self, out: &mut Vec<Action>) {
        self.effort = self.effort.take().filter(|level| self.supports(level));
        out.push(Action::Tell(Happened::Effort(self.effort.clone())));
    }

    // Pi handles commands asynchronously. Apply changes between turns, one
    // at a time, so a prompt cannot race set_model or use the previous effort.
    fn advance(&mut self, out: &mut Vec<Action>) {
        if self.running || self.changing.is_some() || self.forking {
            return;
        }
        if let Some(id) = self.tune.model.take()
            && self.current.as_ref() != Some(&id)
        {
            if let Some(model) = self.models.iter().find(|m| m.choice.id == id) {
                self.next_change += 1;
                self.changing = Some(Change::Model(id));
                out.push(Action::Send(
                    json!({"type":"set_model","id":format!("tune-{}",self.next_change),
                    "provider":model.provider,"modelId":model.id}),
                ));
                return;
            }
            out.push(refused(
                true,
                self.tune.effort.take().is_some(),
                format!("Unknown Pi model: {id}"),
            ));
        }
        if let Some(level) = self.tune.effort.take() {
            if self.supports(&level) {
                self.next_change += 1;
                out.push(Action::Send(
                    json!({"type":"set_thinking_level","id":format!("tune-{}",self.next_change),
                    "level":level}),
                ));
                self.changing = Some(Change::Effort(level));
                return;
            }
            out.push(refused(
                false,
                true,
                format!("Unsupported Pi thinking level: {level}"),
            ));
        }
        if let Some(text) = self.waiting.take() {
            self.turn += 1;
            self.prompt_id = self.turn.to_string();
            self.running = true;
            self.compacting = text == "/compact";
            if self.compacting {
                out.push(Action::Send(json!({"id":self.prompt_id,"type":"compact"})));
                return;
            }
            self.message += 1;
            self.streamed = 0;
            self.failure = None;
            self.marked = false;
            out.push(Action::Send(
                json!({"id":self.prompt_id,"type":"prompt","message":text}),
            ));
        }
    }

    fn supports(&self, level: &str) -> bool {
        self.models.iter().any(|m| {
            Some(&m.choice.id) == self.current.as_ref()
                && m.choice.efforts.iter().any(|e| e == level)
        })
    }

    fn changed(&mut self, frame: &Value, error: impl Fn() -> String, out: &mut Vec<Action>) {
        let success = frame["success"] == true;
        match (&self.changing, frame["command"].as_str()) {
            (Some(Change::Model(id)), Some("set_model")) => {
                let applied = PiModel::parse(&frame["data"]);
                if success && applied.as_ref().is_none_or(|m| m.choice.id == *id) {
                    if let Some(window) = applied.and_then(|m| m.window)
                        && let Some(model) = self.models.iter_mut().find(|m| m.choice.id == *id)
                    {
                        model.window = Some(window);
                    }
                    self.current = Some(id.clone());
                    if self
                        .effort
                        .as_ref()
                        .is_some_and(|level| !self.supports(level))
                    {
                        self.effort = None;
                        out.push(Action::Tell(Happened::Effort(None)));
                    }
                    // Pi can adjust the level on a model switch. Read it back
                    // unless the next request is about to set it explicitly.
                    if self
                        .tune
                        .effort
                        .as_ref()
                        .is_none_or(|level| !self.supports(level))
                    {
                        out.push(Action::Send(
                            json!({"type":"get_state","id":format!("state-{}",self.next_change)}),
                        ));
                    }
                } else if self.tune.model.is_none() {
                    out.push(refused(
                        true,
                        self.tune.effort.take().is_some(),
                        if success {
                            "Pi selected a different model".into()
                        } else {
                            error()
                        },
                    ));
                }
            }
            (Some(Change::Effort(level)), Some("set_thinking_level")) => {
                if success {
                    self.effort = Some(level.clone());
                    out.push(Action::Tell(Happened::Effort(self.effort.clone())));
                } else if self.tune.effort.is_none() {
                    out.push(refused(false, true, error()));
                }
            }
            _ => return,
        }
        self.changing = None;
    }

    fn finish(&mut self, why: Option<String>, out: &mut Vec<Action>) {
        self.running = false;
        self.compacting = false;
        self.aborting = false;
        self.pending.clear();
        out.push(Action::Tell(Happened::Stopped { why }));
        out.push(Action::Send(
            json!({"id":"stats","type":"get_session_stats"}),
        ));
    }

    fn response(&mut self, frame: &Value, out: &mut Vec<Action>) -> Result<(), String> {
        let success = frame["success"] == true;
        let data = if success {
            &frame["data"]
        } else {
            &Value::Null
        };
        let error = || {
            frame["error"]
                .as_str()
                .unwrap_or("Pi RPC command failed")
                .to_owned()
        };
        match frame["command"].as_str() {
            Some("switch_session") if frame["id"] == "restore" => {
                if !success {
                    return Err(error());
                }
                if data["cancelled"] == true {
                    return Err("Pi cancelled session restore".into());
                }
                out.push(Action::Send(json!({"id":"history","type":"get_messages"})));
            }
            // An older Pi without the command leaves the session totals unsaid.
            Some("get_session_stats") => {
                let session = tokens(&data["tokens"]);
                if session.said() {
                    let used = Usage {
                        session,
                        ..Usage::default()
                    };
                    out.push(Action::Tell(Happened::Usage(used)));
                }
            }
            Some("get_messages") if frame["id"] == "history" => {
                if !success {
                    return Err(error());
                }
                let messages = data["messages"]
                    .as_array()
                    .ok_or("Missing Pi session history")?;
                for (index, item) in messages.iter().enumerate() {
                    if let Some(event) = recalled(index, item) {
                        out.push(Action::Tell(event));
                    }
                }
                self.initialize(out);
            }
            Some("get_state") if frame["id"] == "branch" => {
                if !success {
                    return Err(error());
                }
                let path = data["sessionFile"]
                    .as_str()
                    .ok_or("Pi did not return the forked session")?;
                self.session = Some(path.into());
                out.push(Action::Tell(Happened::Session(path.into())));
            }
            Some("get_state") if self.initializing && frame["id"] == "init" => {
                self.initializing = false;
                if !success {
                    return Err(error());
                }
                let path = data["sessionFile"].as_str();
                if self.session.is_some() && self.session.as_deref() != path {
                    return Err("Pi returned a different session".into());
                }
                self.session = path.map(str::to_owned);
                self.start(data, out);
            }
            Some("get_state") if frame["id"] == "ready" => {
                self.discover("ready", &Value::Null, out)
            }
            Some("get_commands") if frame["id"] == "commands" => {
                self.discover("commands", data, out);
            }
            Some("get_available_models") if frame["id"] == "models" => {
                self.discover("models", data, out);
            }
            Some("set_model" | "set_thinking_level")
                if frame["id"] == format!("tune-{}", self.next_change) =>
            {
                self.changed(frame, error, out);
            }
            Some("get_state")
                if success && frame["id"] == format!("state-{}", self.next_change) =>
            {
                if let Some(level) = data["thinkingLevel"].as_str() {
                    self.effort = Some(level.to_owned());
                    self.report_effort(out);
                }
            }
            Some("compact")
                if self.compacting && !self.aborting && frame["id"] == self.prompt_id =>
            {
                self.finish((!success).then(error), out);
            }
            Some("prompt")
                if self.running
                    && !self.compacting
                    && !self.aborting
                    && frame["id"] == self.prompt_id =>
            {
                if !success {
                    self.finish(Some(error()), out);
                } else if frame["data"]["disposition"] == "handled" {
                    // An extension consumed the prompt and no run was started.
                    self.finish(None, out);
                }
            }
            Some("steer")
                if self
                    .pending_steer
                    .as_ref()
                    .is_some_and(|id| frame["id"] == *id) =>
            {
                self.pending_steer = None;
                out.push(Action::Tell(Happened::Steered(success)));
            }
            Some("abort") if self.aborting && frame["id"] == format!("abort-{}", self.turn) => {
                // Unlike a prompt response, an abort response waits for idle.
                if !success {
                    return Err(error());
                }
                self.finish(Some("Cancelled".into()), out);
            }
            Some("get_fork_messages") if frame["id"] == format!("mark-{}", self.turn) => {
                // Steers are read after the prompt is, so it is still the last one.
                let messages = data["messages"].as_array();
                if let Some(id) = messages
                    .and_then(|m| m.last())
                    .and_then(|m| m["entryId"].as_str())
                {
                    out.push(Action::Tell(Happened::Checkpoint(id.into())));
                }
            }
            Some("fork") if self.forking => {
                self.forking = false;
                let done = if !success {
                    Err(error())
                } else if data["cancelled"] == true {
                    Err("an extension of Pi cancelled it".into())
                } else {
                    Ok(())
                };
                if done.is_ok() {
                    if self.session.is_some() {
                        out.push(Action::Send(json!({"id":"branch","type":"get_state"})));
                    }
                    // The new branch takes the model and level it had then: set ours again.
                    self.tune.model = self.tune.model.take().or_else(|| self.current.take());
                    self.tune.effort = self.tune.effort.take().or_else(|| self.effort.clone());
                }
                out.push(Action::Tell(Happened::Rewound(done)));
            }
            Some("parse") => return Err(error()),
            _ => {}
        }
        Ok(())
    }

    fn dialog(&mut self, frame: &Value, out: &mut Vec<Action>) -> Result<(), String> {
        let method = frame["method"].as_str().unwrap_or_default();
        if !matches!(method, "confirm" | "input" | "select" | "editor") {
            // Notifications, status updates and widgets expect no reply.
            return Ok(());
        }
        let id = frame["id"].as_str().ok_or("Pi dialog missing id")?;
        if self.pending.values().any(|other| other == id) {
            return Err("Pi reused a pending dialog id".into());
        }
        // A general selection or text input cannot be represented by a yes/no prompt.
        if method != "confirm"
            || !self.running
            || self.aborting
            || self.pending.len() >= MAX_ASKS
            || id.is_empty()
            || id.len() > 200
        {
            out.push(cancelled(id));
            return Ok(());
        }
        let (Some(title), Some(message)) = (frame["title"].as_str(), frame["message"].as_str())
        else {
            out.push(cancelled(id));
            return Ok(());
        };
        if title.trim().is_empty() && message.trim().is_empty() {
            out.push(cancelled(id));
            return Ok(());
        }
        self.next_ask += 1;
        self.pending.insert(self.next_ask, id.into());
        out.push(Action::Tell(Happened::Asked(Ask {
            id: self.next_ask,
            questions: Vec::new(),
            title: format!("{title}\n{message}"),
            choices: vec![
                Choice {
                    id: "deny".into(),
                    name: "No".into(),
                    allows: false,
                    lasting: false,
                },
                Choice {
                    id: "allow".into(),
                    name: "Yes".into(),
                    allows: true,
                    lasting: false,
                },
            ],
        })));
        Ok(())
    }

    fn say(&mut self, text: &str, out: &mut Vec<Action>) {
        if !text.is_empty() {
            self.streamed += text.len();
            out.push(Action::Tell(Happened::Said {
                message: self.message.to_string(),
                text: text.into(),
            }));
        }
    }

    fn event(&mut self, frame: &Value, out: &mut Vec<Action>) -> Result<(), String> {
        let message = &frame["message"];
        let update = &frame["assistantMessageEvent"];
        match frame["type"].as_str() {
            Some("response") => self.response(frame, out)?,
            Some("extension_ui_request") => self.dialog(frame, out)?,
            _ if !self.running || self.compacting || self.aborting => {}
            Some("message_update") if update["type"] == "text_delta" => {
                self.say(
                    update["delta"]
                        .as_str()
                        .ok_or("Pi text delta missing text")?,
                    out,
                );
            }
            // Pi has saved the prompt by now, and nothing tells its entry but asking.
            Some("message_end") if message["role"] == "user" && !self.marked => {
                self.marked = true;
                out.push(Action::Send(
                    json!({"id":format!("mark-{}",self.turn),"type":"get_fork_messages"}),
                ));
            }
            Some("message_end") if message["role"] == "assistant" => {
                // Usage belongs to this assistant response, not the session total.
                let window = self
                    .models
                    .iter()
                    .find(|m| {
                        let current = self.current.as_ref() == Some(&m.choice.id);
                        (message["provider"] == m.provider
                            || (current && message["provider"].is_null()))
                            && (message["model"] == m.id || (current && message["model"].is_null()))
                    })
                    .and_then(|m| m.window);
                let used = Usage {
                    context: window
                        .and(message["usage"]["totalTokens"].as_u64())
                        .unwrap_or(0),
                    window: window.unwrap_or(0),
                    last: tokens(&message["usage"]),
                    ..Usage::default()
                };
                if used.context > 0 || used.last.said() {
                    out.push(Action::Tell(Happened::Usage(used)));
                }
                // Pi repeats the final text in the message. Some responses have no deltas.
                let text = super::history_text(&message["content"]);
                if let Some(rest) = text.get(self.streamed..) {
                    self.say(rest, out);
                }
                self.message += 1;
                self.streamed = 0;
                self.failure = match message["stopReason"].as_str() {
                    Some("error" | "aborted") => Some(
                        message["errorMessage"]
                            .as_str()
                            .unwrap_or("Pi stopped")
                            .into(),
                    ),
                    _ => None,
                };
            }
            Some("tool_execution_start" | "tool_execution_end") => {
                let state = if frame["type"] == "tool_execution_start" {
                    ToolState::Running
                } else if frame["isError"] == false {
                    ToolState::Done
                } else {
                    ToolState::Failed
                };
                out.push(Action::Tell(Happened::Tool {
                    id: frame["toolCallId"]
                        .as_str()
                        .ok_or("Pi tool missing id")?
                        .into(),
                    title: (frame["toolName"].as_str())
                        .map(|name| super::claude::called(name, &frame["args"])),
                    state: Some(state),
                }));
            }
            Some("auto_retry_end") if frame["success"] == false => {
                self.failure = Some(
                    frame["finalError"]
                        .as_str()
                        .unwrap_or("Pi retries failed")
                        .into(),
                );
            }
            Some("agent_settled") => {
                let why = self
                    .failure
                    .take()
                    .or_else(|| (frame["aborted"] == true).then(|| "Cancelled".into()));
                self.finish(why, out);
            }
            _ => {}
        }
        Ok(())
    }
}

impl Protocol for Pi {
    fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    fn handle(&mut self, input: Input) -> Result<Vec<Action>, String> {
        let mut out = Vec::new();
        match input {
            Input::Start(_) => {
                if let Some(path) = &self.session {
                    out.push(Action::Send(
                        json!({"id":"restore","type":"switch_session","sessionPath":path}),
                    ));
                } else {
                    self.initialize(&mut out);
                }
            }
            Input::Prompt(text) => self.waiting = Some(text),
            Input::Steer(text)
                if self.running
                    && !self.compacting
                    && !self.aborting
                    && self.pending_steer.is_none() =>
            {
                self.next_steer += 1;
                let id = format!("steer-{}", self.next_steer);
                out.push(Action::Send(json!({"id":id,"type":"steer","message":text})));
                self.pending_steer = Some(id);
            }
            Input::Steer(_) => out.push(Action::Tell(Happened::Steered(false))),
            Input::Tune(model, effort) => {
                if model.is_some() {
                    self.tune.model = model;
                }
                if effort.is_some() {
                    self.tune.effort = effort;
                }
            }
            Input::Answer(ask, choice) => {
                if let Some(id) = self.pending.remove(&ask) {
                    out.push(Action::Send(
                        json!({"type":"extension_ui_response","id":id,"confirmed":choice=="allow"}),
                    ));
                }
            }
            Input::Cancel if self.running && !self.aborting => {
                self.aborting = true;
                for id in std::mem::take(&mut self.pending).into_values() {
                    out.push(cancelled(&id));
                }
                out.push(Action::Send(
                    json!({"id":format!("abort-{}",self.turn),"type":"abort"}),
                ));
            }
            Input::Cancel if self.waiting.take().is_some() => {
                self.finish(Some("Cancelled".into()), &mut out)
            }
            Input::Cancel => {}
            Input::Mode(_) | Input::Reply(..) | Input::Background | Input::Seed(_) => {}
            Input::Rewind(_) if self.running || self.changing.is_some() || self.forking => {
                let why = "Pi cannot go back now".into();
                out.push(Action::Tell(Happened::Rewound(Err(why))));
            }
            Input::Rewind(entry) => {
                self.forking = true;
                out.push(Action::Send(
                    json!({"id":"fork","type":"fork","entryId":entry}),
                ));
            }
            Input::Frame(frame) => self.event(&frame, &mut out)?,
        }
        self.advance(&mut out);
        Ok(out)
    }
}

/// Pi's input is what no cache held.
fn tokens(said: &Value) -> Tokens {
    let count = |key: &str| said[key].as_u64();
    Tokens {
        input: count("input"),
        cache_read: count("cacheRead"),
        cache_write: count("cacheWrite"),
        output: count("output"),
        reasoning: count("reasoning"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(pi: &mut Pi, frame: Value) -> Vec<Action> {
        pi.handle(Input::Frame(frame)).unwrap()
    }

    fn response(pi: &mut Pi, id: &str, command: &str, data: Value) -> Vec<Action> {
        frame(
            pi,
            json!({"type":"response","id":id,"command":command,"success":true,"data":data}),
        )
    }

    #[test]
    fn session_totals_are_taken_from_the_stats_and_their_failure_is_let_be() {
        let mut pi = Pi::default();
        let out = response(
            &mut pi,
            "stats",
            "get_session_stats",
            json!({"tokens":{"input":5,"output":7,"cacheRead":90,"cacheWrite":3,"total":105}}),
        );
        let [Action::Tell(Happened::Usage(u))] = &out[..] else {
            panic!("the totals")
        };
        assert_eq!((u.session.sent(), u.session.output), (Some(98), Some(7)));
        assert_eq!((u.context, u.window), (0, 0));
        let failed = json!({"type":"response","id":"stats","command":"get_session_stats",
            "success":false,"error":"unknown command"});
        assert!(pi.handle(Input::Frame(failed)).unwrap().is_empty());
    }

    #[test]
    fn compact_only_finishes_on_its_reply_and_reports_errors() {
        let mut pi = Pi::default();
        discover(&mut pi);
        let ask = pi.handle(Input::Prompt("/compact".into())).unwrap();
        assert!(matches!(&ask[..],[Action::Send(v)] if v==&json!({"type":"compact","id":"1"})));
        assert!(frame(&mut pi, json!({"type":"agent_settled"})).is_empty());
        assert!(response(&mut pi, "old", "compact", Value::Null).is_empty());
        assert!(matches!(
            &response(&mut pi, "1", "compact", json!({}))[..],
            [
                Action::Tell(Happened::Stopped { why: None }),
                Action::Send(_)
            ]
        ));
        pi.handle(Input::Prompt("/compact".into())).unwrap();
        let fail = frame(
            &mut pi,
            json!({"type":"response","command":"compact","id":"2","success":false,"error":"too short"}),
        );
        assert!(
            matches!(&fail[..],[Action::Tell(Happened::Stopped{why:Some(s)}), Action::Send(_)] if s=="too short")
        );
    }

    #[test]
    fn last_assistant_usage_matches_its_model_window() {
        let mut pi = Pi::default();
        discover(&mut pi);
        pi.handle(Input::Prompt("hello".into())).unwrap();
        let unknown = json!({"type":"message_end","message":{"role":"assistant","provider":"other","model":"org/one","usage":{"totalTokens":42}}});
        assert!(frame(&mut pi, unknown).is_empty());
        let actions = frame(
            &mut pi,
            json!({"type":"message_end","message":{"role":"assistant","provider":"b","model":"org/one","usage":{"totalTokens":42}}}),
        );
        assert!(
            matches!(&actions[..],[Action::Tell(Happened::Usage(u))] if (u.context,u.window)==(42,500))
        );
    }

    #[test]
    fn restore_chats_never_continues_a_cancelled_pi_switch() {
        let mut pi = Pi::new(Some("/saved.jsonl"));
        let sent = pi.handle(Input::Start(Default::default())).unwrap();
        assert!(matches!(&sent[..], [Action::Send(v)] if v["sessionPath"] == "/saved.jsonl"));
        let cancelled = json!({"type":"response","id":"restore","command":"switch_session",
            "success":true,"data":{"cancelled":true}});
        assert!(
            pi.handle(Input::Frame(cancelled))
                .unwrap_err()
                .contains("cancelled")
        );
    }

    fn discover(pi: &mut Pi) {
        pi.handle(Input::Start(Default::default())).unwrap();
        let current = json!({"provider":"b","id":"org/one","name":"One","contextWindow":500,"reasoning":true,
            "thinkingLevelMap":{"minimal":null,"xhigh":"extra"}});
        let start = response(
            pi,
            "init",
            "get_state",
            json!({"model":{"provider":"b","id":"org/one"},"thinkingLevel":"xhigh"}),
        );
        assert!(
            matches!(start.as_slice(), [Action::Send(c), Action::Send(m), ..]
            if c["type"] == "get_commands" && m["type"] == "get_available_models")
        );
        let models = json!({"models":[{"provider":"a","id":"org/one","reasoning":false},
            current, current, {"id":"missing-provider"}, {"provider":"c","id":"two","reasoning":true}]});
        assert!(response(pi, "models", "get_available_models", models).is_empty());
        let ready = response(
            pi,
            "commands",
            "get_commands",
            json!({"commands":[
            {"name":"skill:review","description":"Review"}, {"name":"compact"}, {"name":""}, {}]}),
        );
        assert!(matches!(ready.as_slice(), [
            Action::Tell(Happened::Catalog{commands,models}),
            Action::Tell(Happened::Effort(Some(level))),
            Action::Tell(Happened::Steering),
            Action::Tell(Happened::Ready)
        ] if commands.len() == 2 && commands[1].name == "compact" && commands[0].name == "skill:review" && commands[0].about == "Review"
            && models.len() == 3 && models[0].id == "b/org/one" && models[1].id == "a/org/one"
            && models[0].efforts == ["off","low","medium","high","xhigh"]
            && models[1].efforts.is_empty() && level == "xhigh"));
    }

    #[test]
    fn discovers_commands_and_provider_qualified_models_before_ready() {
        discover(&mut Pi::default());
    }

    fn steer(pi: &mut Pi, message: &str) -> String {
        let sent = pi.handle(Input::Steer(message.into())).unwrap();
        let [Action::Send(request)] = sent.as_slice() else {
            panic!("expected one steer, got {sent:?}");
        };
        let id = request["id"].as_str().unwrap();
        assert!(!id.is_empty());
        assert_eq!(request, &json!({"type":"steer","id":id,"message":message}));
        id.into()
    }

    fn expect_steered(actions: &[Action], accepted: bool) {
        assert!(matches!(actions, [Action::Tell(Happened::Steered(ok))] if *ok == accepted));
    }

    #[test]
    fn only_the_matching_steer_response_acknowledges_each_message_once() {
        let mut pi = Pi::default();
        pi.handle(Input::Prompt("first".into())).unwrap();
        let first = steer(&mut pi, "more\ncontext");
        assert!(response(&mut pi, "other", "steer", Value::Null).is_empty());
        assert!(response(&mut pi, &first, "set_model", Value::Null).is_empty());
        let queued = json!({"disposition":"queued"});
        expect_steered(&response(&mut pi, &first, "steer", queued), true);

        let second = steer(&mut pi, "again");
        assert_ne!(second, first);
        assert!(response(&mut pi, &first, "steer", Value::Null).is_empty());
        let rejected = frame(
            &mut pi,
            json!({"type":"response","id":second,"command":"steer","success":false,"error":"busy"}),
        );
        expect_steered(&rejected, false);
        assert!(response(&mut pi, &second, "steer", Value::Null).is_empty());
        let third = steer(&mut pi, "last");
        let handled = json!({"disposition":"handled"});
        expect_steered(&response(&mut pi, &third, "steer", handled), true);
        assert!(matches!(
            frame(&mut pi, json!({"type":"agent_settled"})).as_slice(),
            [
                Action::Tell(Happened::Stopped { why: None }),
                Action::Send(_)
            ]
        ));
    }

    #[test]
    fn a_late_steer_response_does_not_complete_a_model_change_or_replay_the_message() {
        let mut pi = Pi::default();
        discover(&mut pi);
        pi.handle(Input::Prompt("first".into())).unwrap();
        let id = steer(&mut pi, "more");
        pi.handle(Input::Tune(Some("c/two".into()), None)).unwrap();
        let end = frame(&mut pi, json!({"type":"agent_settled"}));
        assert!(
            matches!(end.as_slice(), [Action::Tell(Happened::Stopped { why: None }),
            Action::Send(_), Action::Send(f)] if f["type"] == "set_model" && f["id"] == "tune-1")
        );
        expect_steered(&response(&mut pi, &id, "steer", Value::Null), true);
        assert!(pi.handle(Input::Prompt("next".into())).unwrap().is_empty());
        expect_steered(&pi.handle(Input::Steer("early".into())).unwrap(), false);
        let next = response(&mut pi, "tune-1", "set_model", Value::Null);
        assert!(
            matches!(next.as_slice(), [Action::Tell(Happened::Effort(None)),
            Action::Send(state), Action::Send(f)] if state["type"] == "get_state"
            && f["type"] == "prompt" && f["message"] == "next")
        );
        let next_id = steer(&mut pi, "new");
        assert_ne!(id, next_id);
        assert!(response(&mut pi, &id, "steer", Value::Null).is_empty());
        expect_steered(&response(&mut pi, &next_id, "steer", Value::Null), true);
    }

    #[test]
    fn steering_does_not_start_a_turn_or_interrupt_an_abort() {
        let mut pi = Pi::default();
        expect_steered(&pi.handle(Input::Steer("idle".into())).unwrap(), false);
        pi.handle(Input::Prompt("first".into())).unwrap();
        let id = steer(&mut pi, "more");
        let cancel = pi.handle(Input::Cancel).unwrap();
        assert!(matches!(cancel.as_slice(), [Action::Send(f)] if f["type"] == "abort"));
        expect_steered(&pi.handle(Input::Steer("late".into())).unwrap(), false);
        let malformed = frame(
            &mut pi,
            json!({"type":"response","id":id,"command":"steer","success":"true"}),
        );
        expect_steered(&malformed, false);
        assert!(response(&mut pi, &id, "steer", Value::Null).is_empty());
        let idle = response(&mut pi, "abort-1", "abort", Value::Null);
        assert!(
            matches!(idle.as_slice(), [Action::Tell(Happened::Stopped {why:Some(why)}), Action::Send(_)]
            if why == "Cancelled")
        );
        expect_steered(&pi.handle(Input::Steer("after".into())).unwrap(), false);
    }

    #[test]
    fn changes_for_the_next_turn_wait_for_settlement_and_both_acknowledgements() {
        let mut pi = Pi::default();
        discover(&mut pi);
        pi.handle(Input::Prompt("first".into())).unwrap();
        assert!(
            pi.handle(Input::Tune(Some("c/two".into()), None))
                .unwrap()
                .is_empty()
        );
        assert!(
            pi.handle(Input::Tune(None, Some("medium".into())))
                .unwrap()
                .is_empty()
        );
        let end = frame(&mut pi, json!({"type":"agent_settled"}));
        assert!(
            matches!(end.as_slice(), [Action::Tell(Happened::Stopped{why:None}), Action::Send(_), Action::Send(f)]
            if f == &json!({"type":"set_model","id":"tune-1","provider":"c","modelId":"two"}))
        );
        assert!(pi.handle(Input::Prompt("next".into())).unwrap().is_empty());
        assert!(response(&mut pi, "tune-2", "set_model", json!({})).is_empty());
        let effort = response(
            &mut pi,
            "tune-1",
            "set_model",
            json!({"provider":"c","id":"two"}),
        );
        assert!(
            matches!(effort.as_slice(),[Action::Tell(Happened::Effort(None)), Action::Send(f)] if f ==
            &json!({"type":"set_thinking_level","id":"tune-2","level":"medium"}))
        );
        let sent = response(&mut pi, "tune-2", "set_thinking_level", Value::Null);
        assert!(
            matches!(sent.as_slice(),[Action::Tell(Happened::Effort(Some(level))),Action::Send(f)]
            if level == "medium" && f["type"] == "prompt" && f["message"] == "next")
        );
    }

    #[test]
    fn switching_provider_preserves_the_raw_id_and_clears_incompatible_effort() {
        let mut pi = Pi::default();
        discover(&mut pi);
        let sent = pi
            .handle(Input::Tune(Some("a/org/one".into()), None))
            .unwrap();
        assert!(matches!(sent.as_slice(), [Action::Send(f)]
            if f["provider"] == "a" && f["modelId"] == "org/one"));
        let changed = response(
            &mut pi,
            "tune-1",
            "set_model",
            json!({"provider":"a","id":"org/one"}),
        );
        assert!(
            matches!(changed.as_slice(),[Action::Tell(Happened::Effort(None)), Action::Send(f)]
            if f["type"] == "get_state")
        );
        let refused = pi.handle(Input::Tune(None, Some("high".into()))).unwrap();
        assert!(matches!(
            refused.as_slice(),
            [Action::Tell(Happened::Refused {
                model: false,
                effort: true,
                ..
            })]
        ));
    }

    #[test]
    fn a_late_state_cannot_overwrite_a_newer_effort() {
        let mut pi = Pi::default();
        discover(&mut pi);
        pi.handle(Input::Tune(Some("c/two".into()), None)).unwrap();
        let changed = response(
            &mut pi,
            "tune-1",
            "set_model",
            json!({"provider":"c","id":"two"}),
        );
        assert!(matches!(changed.last(), Some(Action::Send(f)) if f["id"] == "state-1"));
        pi.handle(Input::Tune(None, Some("high".into()))).unwrap();
        let applied = response(&mut pi, "tune-2", "set_thinking_level", Value::Null);
        assert!(
            matches!(applied.as_slice(), [Action::Tell(Happened::Effort(Some(level)))] if level == "high")
        );
        assert!(
            response(
                &mut pi,
                "state-1",
                "get_state",
                json!({"thinkingLevel":"low"})
            )
            .is_empty()
        );
    }

    #[test]
    fn invalid_choices_and_rpc_failures_are_nonfatal_and_do_not_apply_dependent_effort() {
        let mut pi = Pi::default();
        discover(&mut pi);
        let unknown = pi
            .handle(Input::Tune(Some("org/one".into()), None))
            .unwrap();
        assert!(matches!(
            unknown.as_slice(),
            [Action::Tell(Happened::Refused {
                model: true,
                effort: false,
                ..
            })]
        ));
        for level in ["minimal", "max", "invalid"] {
            let invalid = pi.handle(Input::Tune(None, Some(level.into()))).unwrap();
            assert!(matches!(
                invalid.as_slice(),
                [Action::Tell(Happened::Refused {
                    model: false,
                    effort: true,
                    ..
                })]
            ));
        }
        pi.handle(Input::Tune(Some("c/two".into()), Some("low".into())))
            .unwrap();
        let failed = frame(
            &mut pi,
            json!({"type":"response","command":"set_model","id":"tune-1",
            "success":false,"error":"unavailable"}),
        );
        assert!(
            matches!(failed.as_slice(),[Action::Tell(Happened::Refused {model:true,effort:true,why})]
            if why.contains("unavailable"))
        );
        pi.handle(Input::Tune(None, Some("low".into()))).unwrap();
        assert!(pi.handle(Input::Prompt("later".into())).unwrap().is_empty());
        let failed = frame(
            &mut pi,
            json!({"type":"response","command":"set_thinking_level","id":"tune-2",
            "success":false,"error":"denied"}),
        );
        assert!(
            matches!(failed.as_slice(),[Action::Tell(Happened::Refused {model:false,effort:true,why}),
            Action::Send(f)] if why.contains("denied") && f["message"] == "later")
        );
    }

    #[test]
    fn unsupported_discovery_and_late_replies_do_not_hold_or_repeat_ready() {
        let mut pi = Pi::default();
        pi.handle(Input::Start(Default::default())).unwrap();
        response(
            &mut pi,
            "init",
            "get_state",
            json!({"model":{"provider":"p","id":"m"}}),
        );
        let ready = response(&mut pi, "ready", "get_state", json!({}));
        assert!(matches!(
            ready.as_slice(),
            [
                Action::Tell(Happened::Steering),
                Action::Tell(Happened::Ready)
            ]
        ));
        assert!(
            frame(
                &mut pi,
                json!({"type":"response","id":"commands","command":"get_commands",
            "success":false,"error":"unsupported"})
            )
            .is_empty()
        );
        let late = frame(
            &mut pi,
            json!({"type":"response","id":"models","command":"get_available_models",
            "success":false,"error":"unsupported"}),
        );
        assert!(
            matches!(late.as_slice(),[Action::Tell(Happened::Catalog{commands,models}),
            Action::Tell(Happened::Effort(None))] if commands.is_empty() && models[0].id == "p/m")
        );
        assert!(response(&mut pi, "ready", "get_state", json!({})).is_empty());
    }

    #[test]
    fn cancelling_a_waiting_prompt_never_starts_it_after_a_late_ack() {
        let mut pi = Pi::default();
        discover(&mut pi);
        pi.handle(Input::Tune(None, Some("low".into()))).unwrap();
        assert!(
            pi.handle(Input::Prompt("cancel me".into()))
                .unwrap()
                .is_empty()
        );
        let cancel = pi.handle(Input::Cancel).unwrap();
        assert!(
            matches!(cancel.as_slice(), [Action::Tell(Happened::Stopped {why:Some(why)}), Action::Send(_)]
            if why == "Cancelled")
        );
        let late = response(&mut pi, "tune-1", "set_thinking_level", Value::Null);
        assert!(
            matches!(late.as_slice(), [Action::Tell(Happened::Effort(Some(level)))] if level == "low")
        );
    }

    #[test]
    fn accepts_multiple_prompts_and_waits_for_settlement_after_tool_calls() {
        let mut pi = Pi::default();
        assert!(
            matches!(pi.handle(Input::Start(Default::default())).unwrap().as_slice(),
            [Action::Send(f)] if f["type"] == "get_state")
        );
        let ready = frame(
            &mut pi,
            json!({"type":"response","id":"init","command":"get_state","success":true}),
        );
        assert!(matches!(ready.as_slice(), [Action::Tell(Happened::Ready)]));
        for turn in ["1", "2"] {
            let sent = pi.handle(Input::Prompt("hello".into())).unwrap();
            assert!(
                matches!(sent.as_slice(), [Action::Send(f)] if f["id"]==turn && f["message"]=="hello")
            );
            let end = frame(
                &mut pi,
                json!({"type":"tool_execution_end","toolName":"bash","toolCallId":"cmd","isError":true}),
            );
            assert!(matches!(
                end.as_slice(),
                [Action::Tell(Happened::Tool {
                    state: Some(ToolState::Failed),
                    ..
                })]
            ));
            let delta = frame(
                &mut pi,
                json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"hola"}}),
            );
            assert!(
                matches!(delta.as_slice(), [Action::Tell(Happened::Said {text,..})] if text=="hola")
            );
            let full = json!({"role":"assistant","content":[{"type":"text","text":"hola"}]});
            assert!(frame(&mut pi, json!({"type":"message_end","message":full})).is_empty());
            assert!(frame(&mut pi, json!({"type":"agent_end"})).is_empty());
            assert!(matches!(
                frame(&mut pi, json!({"type":"agent_settled"})).as_slice(),
                [
                    Action::Tell(Happened::Stopped { why: None }),
                    Action::Send(_)
                ]
            ));
        }
    }

    #[test]
    fn the_last_assistant_failure_survives_settlement_and_non_streamed_text_is_shown() {
        let mut pi = Pi::default();
        pi.handle(Input::Prompt("hello".into())).unwrap();
        let message = json!({
            "role":"assistant", "stopReason":"error", "errorMessage":"offline",
            "content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"partial"}]
        });
        let text = frame(&mut pi, json!({"type":"message_end","message":message}));
        assert!(
            matches!(text.as_slice(), [Action::Tell(Happened::Said {text,..})] if text=="partial")
        );
        let end = frame(&mut pi, json!({"type":"agent_settled"}));
        assert!(
            matches!(end.as_slice(), [Action::Tell(Happened::Stopped {why: Some(s)}), Action::Send(_)] if s=="offline")
        );
    }

    #[test]
    fn only_a_current_explicit_approval_confirms_a_dialog() {
        let mut pi = Pi::default();
        pi.handle(Input::Prompt("hello".into())).unwrap();
        let invalid =
            json!({"type":"extension_ui_request","method":"confirm","id":"bad","title":"Write?"});
        let rejected = frame(&mut pi, invalid);
        assert!(matches!(rejected.as_slice(), [Action::Send(f)] if f["cancelled"]==true));
        let confirm = json!({"type":"extension_ui_request","method":"confirm","id":"req","title":"Write?","message":"file"});
        let ask = frame(&mut pi, confirm.clone());
        assert!(
            matches!(ask.as_slice(), [Action::Tell(Happened::Asked(ask))] if ask.title=="Write?\nfile")
        );
        assert!(
            pi.handle(Input::Answer(2, "allow".into()))
                .unwrap()
                .is_empty()
        );
        let answer = pi.handle(Input::Answer(1, "allow".into())).unwrap();
        assert!(
            matches!(answer.as_slice(),[Action::Send(f)] if f["id"]=="req" && f["confirmed"]==true)
        );
        frame(&mut pi, confirm);
        let stop = pi.handle(Input::Cancel).unwrap();
        assert!(
            matches!(stop.as_slice(),[Action::Send(f), Action::Send(a)] if f["cancelled"]==true && a["type"]=="abort")
        );
        assert!(
            pi.handle(Input::Answer(2, "allow".into()))
                .unwrap()
                .is_empty()
        );
        assert!(frame(&mut pi, json!({"type":"agent_settled","aborted":true})).is_empty());
        let idle = frame(
            &mut pi,
            json!({"type":"response","command":"abort","id":"abort-1","success":true}),
        );
        assert!(matches!(
            idle.as_slice(),
            [
                Action::Tell(Happened::Stopped { why: Some(_) }),
                Action::Send(_)
            ]
        ));
    }

    #[test]
    fn rejected_and_extension_handled_prompts_do_not_wait_for_agent_events() {
        let mut pi = Pi::default();
        pi.handle(Input::Prompt("hello".into())).unwrap();
        let err = frame(
            &mut pi,
            json!({"type":"response","command":"prompt","id":"1","success":false,"error":"No model"}),
        );
        assert!(
            matches!(err.as_slice(),[Action::Tell(Happened::Stopped{why:Some(why)}), Action::Send(_)] if why=="No model")
        );
        pi.handle(Input::Prompt("/custom".into())).unwrap();
        let handled = frame(
            &mut pi,
            json!({"type":"response","command":"prompt","id":"2","success":true,"data":{"disposition":"handled"}}),
        );
        assert!(matches!(
            handled.as_slice(),
            [
                Action::Tell(Happened::Stopped { why: None }),
                Action::Send(_)
            ]
        ));
    }
}
