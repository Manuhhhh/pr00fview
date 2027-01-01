//! Claude Code's bidirectional stream-json protocol. A single CLI process owns the
//! conversation. Only a user answer may allow an outstanding tool request.
use super::{Action, Input, Protocol};
use pr00fview_core::domain::session::{
    Ask, Choice, Happened, MAX_ASKS, Model, Options, Question, Slash, ToolState, Usage, YOLO,
};
use pr00fview_core::domain::usage::{Breakdown, Part, Tokens};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) const ARGS: &[&str] = &[
    "--print",
    "--verbose",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--include-partial-messages",
    "--permission-mode",
    "default",
    "--permission-prompt-tool",
    "stdio",
];

/// The permission modes a window may ask for. None of them skips every permission.
pub const MODES: [&str; 3] = ["default", "acceptEdits", "plan"];

/// What the user chose, as arguments that go after [`ARGS`] and win over it. A value that
/// could read as another argument, or a mode not offered, is dropped.
pub(crate) fn chosen(options: &Options, resume: Option<&str>) -> Vec<String> {
    let plain = |value: &str| !value.is_empty() && !value.starts_with('-');
    let mode = options.mode.as_deref().filter(|m| MODES.contains(m));
    [
        ("--model", options.model.as_deref()),
        ("--effort", options.effort.as_deref()),
        ("--permission-mode", mode),
        ("--resume", resume),
    ]
    .into_iter()
    .filter_map(|(flag, value)| Some((flag, value.filter(|v| plain(v))?)))
    .flat_map(|(flag, value)| [flag.to_owned(), value.to_owned()])
    .collect()
}

#[derive(Default)]
pub(super) struct Claude {
    active: bool,
    /// Whether the user has prompted it: before that no turn is its own.
    prompted: bool,
    cancelling: bool,
    message: String,
    streamed: usize,
    said: bool,
    next: u64,
    pending: HashMap<u64, (String, Value)>,
    /// The permission that waits to leave plan mode.
    plan: Option<u64>,
    usage: Usage,
    /// Subagents that may still ask for a permission after the turn ended.
    subagents: HashSet<String>,
    /// What each command that runs was said to do, in case it is left running.
    commands: HashMap<String, String>,
    /// The checkpoint of the next prompt: the last thing it answered, empty in a new
    /// conversation, and `None` when nothing says where it would go back to.
    point: Option<String>,
}

/// The commands and models the initialization answers.
fn catalog(answer: &Value) -> Happened {
    let all = |key: &str| answer[key].as_array().cloned().unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Happened::Catalog {
        commands: all("commands")
            .iter()
            .map(|command| Slash {
                name: text(&command["name"]),
                about: text(&command["description"]),
            })
            .filter(|command| !command.name.is_empty())
            .collect(),
        models: all("models")
            .iter()
            .map(|model| Model {
                id: text(&model["value"]),
                name: model_name(model),
                efforts: model["supportedEffortLevels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(text)
                    .collect(),
            })
            .filter(|model| !model.id.is_empty())
            .collect(),
    }
}

/// What the list calls a model: the default one says which it stands for, as its
/// description starts with.
fn model_name(model: &Value) -> String {
    let about = model["description"].as_str().unwrap_or_default();
    match about.split_once('·') {
        Some((name, _)) if model["value"] == "default" => format!("Default ({})", name.trim()),
        _ => model["displayName"].as_str().unwrap_or_default().to_owned(),
    }
}

/// A tool by its name and what it was called on, then on its own lines all else it was
/// given, so that what was written can be read.
pub(crate) fn called(name: &str, input: &Value) -> String {
    let main = [
        "command",
        "file_path",
        "path",
        "pattern",
        "description",
        "url",
        "query",
    ]
    .into_iter()
    .find(|key| input[*key].is_string());
    let said = |value: &Value| match value.as_str() {
        Some(text) => text.to_owned(),
        None => value.to_string(),
    };
    let mut text = match main {
        Some(key) => format!("{name} · {}", said(&input[key])),
        None => name.into(),
    };
    for (key, value) in input.as_object().into_iter().flatten() {
        if Some(key.as_str()) != main {
            text.push_str(&format!("\n{key}: {}", said(value)));
        }
    }
    text
}

/// What `AskUserQuestion` asks, as it came.
fn questions(input: &Value) -> Vec<Question> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let asked = input["questions"].as_array().into_iter().flatten();
    asked
        .map(|question| Question {
            text: text(&question["question"]),
            options: question["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|o| (text(&o["label"]), text(&o["description"])))
                .collect(),
            many: question["multiSelect"] == true,
        })
        .collect()
}

/// The totals of the session, over every model it used.
fn session_tokens(models: &Value) -> Tokens {
    let total = |key: &str| {
        let models = models.as_object().into_iter().flatten();
        models
            .filter_map(|(_, model)| model[key].as_u64())
            .reduce(u64::saturating_add)
    };
    Tokens {
        input: total("inputTokens"),
        cache_read: total("cacheReadInputTokens"),
        cache_write: total("cacheCreationInputTokens"),
        output: total("outputTokens"),
        reasoning: None,
    }
}

fn control(id: &str, subtype: &str) -> Action {
    Action::Send(json!({"type":"control_request", "request_id":id, "request":{"subtype":subtype}}))
}

fn permission(id: &str, allowed: Option<Value>) -> Action {
    let response = match allowed {
        Some(input) => json!({"behavior":"allow","updatedInput":input}),
        None => json!({"behavior":"deny","message":"Permission denied."}),
    };
    Action::Send(json!({"type":"control_response","response":{
        "subtype":"success", "request_id":id, "response":response
    }}))
}

impl Claude {
    /// The answer to `get_context_usage`. Deferred tools are not in the context.
    fn context_usage(&mut self, answer: &Value, out: &mut Vec<Action>) {
        let parts = answer["categories"].as_array().into_iter().flatten();
        let parts = parts.filter_map(|category| {
            let part = match category["kind"].as_str()? {
                "free" => Part::Free,
                "buffer" => Part::Reserved,
                "used" => match category["id"].as_str()? {
                    "system_prompt" => Part::SystemPrompt,
                    "system_tools" => Part::Tools,
                    "mcp_tools" | "mcp_instructions" => Part::Mcp,
                    "custom_agents" => Part::Agents,
                    "memory_files" => Part::Memory,
                    "skills" => Part::Skills,
                    "messages" => Part::Conversation,
                    _ => Part::Other,
                },
                _ => return None,
            };
            Some((part, category["tokens"].as_u64()?))
        });
        let window = answer["maxTokens"].as_u64().unwrap_or(0);
        let breakdown = Breakdown::new(window, parts);
        if window > 0 && !breakdown.parts().is_empty() {
            out.push(Action::Tell(Happened::Breakdown(breakdown)));
        }
        let threshold = answer["autoCompactThreshold"].as_u64();
        let limit = threshold.filter(|_| answer["isAutoCompactEnabled"] == true);
        if let Some(limit) = limit.filter(|limit| *limit > 0) {
            self.usage.limit = limit;
            out.push(Action::Tell(Happened::Usage(self.usage)));
        }
    }

    /// `chosen`: the arguments of [`chosen`] and any added after them.
    pub(super) fn new(chosen: &[String]) -> Self {
        let after = |flag: &str| chosen.iter().skip_while(|a| *a != flag).nth(1);
        let point = match after("--resume-session-at") {
            Some(point) => Some(point.clone()),
            None => after("--resume").is_none().then(String::new),
        };
        Self {
            point,
            ..Self::default()
        }
    }

    fn request(&mut self, frame: &Value) -> Result<Action, String> {
        let id = frame["request_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Claude sent a request without an id")?;
        if self.pending.values().any(|(old, _)| old == id) {
            return Err("Claude repeated a pending permission id".into());
        }
        let req = &frame["request"];
        if req["subtype"] != "can_use_tool" {
            return Ok(Action::Send(json!({"type":"control_response","response":{
                "request_id":id, "subtype":"error", "error":"Unsupported Claude control request"
            }})));
        }
        let Some(name) = req["tool_name"].as_str().filter(|s| !s.trim().is_empty()) else {
            return Ok(permission(id, None));
        };
        let input = &req["input"];
        if (!self.active && self.subagents.is_empty())
            || self.cancelling
            || !input.is_object()
            || self.pending.len() >= MAX_ASKS
        {
            return Ok(permission(id, None));
        }
        // Show exactly the input sent back on approval. No suggested persistent rules.
        let title = format!("{name}\n{input}");
        self.next += 1;
        self.pending.insert(self.next, (id.into(), input.clone()));
        if name == "ExitPlanMode" {
            self.plan = Some(self.next);
        }
        Ok(Action::Tell(Happened::Asked(Ask {
            id: self.next,
            title,
            questions: match name {
                "AskUserQuestion" => questions(input),
                _ => Vec::new(),
            },
            choices: vec![
                Choice {
                    id: "allow".into(),
                    name: "Allow once".into(),
                    allows: true,
                    lasting: false,
                },
                Choice {
                    id: "deny".into(),
                    name: "Deny".into(),
                    allows: false,
                    lasting: false,
                },
            ],
        })))
    }

    fn say(&mut self, text: &str, out: &mut Vec<Action>) {
        if !text.is_empty() {
            self.said = true;
            out.push(Action::Tell(Happened::Said {
                message: self.message.clone(),
                text: text.into(),
            }));
        }
    }

    fn stream(&mut self, event: &Value, out: &mut Vec<Action>) {
        match event["type"].as_str() {
            Some("message_start") => {
                self.message = event["message"]["id"].as_str().unwrap_or_default().into();
                self.streamed = 0;
            }
            Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                if let Some(text) = event["delta"]["text"].as_str() {
                    self.streamed += text.len();
                    self.say(text, out);
                }
            }
            // The answer's own frame counts only its start; this one has the total.
            Some("message_delta") if self.usage.last.said() => {
                if let Some(output) = event["usage"]["output_tokens"].as_u64() {
                    self.usage.last.output = Some(output);
                    out.push(Action::Tell(Happened::Usage(self.usage)));
                }
            }
            _ => {}
        }
    }

    /// What the system says of the turns and of the tasks it runs aside.
    fn system(&mut self, frame: &Value, out: &mut Vec<Action>) {
        let text = |key: &str| frame[key].as_str().map(String::from);
        let id = text("task_id").unwrap_or_default();
        match frame["subtype"].as_str() {
            Some("init") => {
                let session = text("session_id");
                out.extend(session.map(|id| Action::Tell(Happened::Session(id))));
                // Each turn opens with it: one nobody prompted is the agent's own.
                if self.prompted && !self.active {
                    self.active = true;
                    self.cancelling = false;
                    self.said = false;
                    self.streamed = 0;
                    out.push(Action::Tell(Happened::Resumed));
                }
            }
            Some("status") if frame["status"] == "compacting" => {
                out.push(Action::Tell(Happened::Compacting(true)));
            }
            Some("status") if !frame["compact_result"].is_null() => {
                out.push(Action::Tell(Happened::Compacting(false)));
            }
            Some("compact_boundary") => {
                let held = |key: &str| frame["compact_metadata"][key].as_u64().unwrap_or(0);
                out.push(Action::Tell(Happened::Compacted {
                    before: held("pre_tokens"),
                    after: held("post_tokens"),
                }));
            }
            Some("task_started") if frame["task_type"] == "local_agent" => {
                self.subagents.insert(id.clone());
                out.push(Action::Tell(Happened::Subagent {
                    id,
                    title: text("description"),
                    doing: None,
                    command: false,
                }));
            }
            Some("task_started") => {
                self.commands
                    .insert(id, text("description").unwrap_or_default());
            }
            // Left running: followed like a subagent until it ends.
            Some("task_updated") if frame["patch"]["is_backgrounded"] == true => {
                if let Some(title) = self.commands.remove(&id) {
                    self.subagents.insert(id.clone());
                    out.push(Action::Tell(Happened::Subagent {
                        id,
                        title: Some(title),
                        doing: None,
                        command: true,
                    }));
                }
            }
            Some("task_progress") if self.subagents.contains(&id) => {
                out.push(Action::Tell(Happened::Subagent {
                    id,
                    title: None,
                    doing: text("description"),
                    command: false,
                }));
            }
            Some("task_notification") if self.subagents.remove(&id) => {
                out.push(Action::Tell(Happened::SubagentEnded(id)));
            }
            _ => {}
        }
    }

    fn message(&mut self, frame: &Value, out: &mut Vec<Action>) {
        // What a subagent does is told as its progress, not as part of this conversation.
        if !frame["parent_tool_use_id"].is_null() {
            return;
        }
        let message = &frame["message"];
        if frame["type"] == "assistant" {
            // `--resume-session-at` takes this, and drops all that was said after it.
            if let Some(uuid) = frame["uuid"].as_str() {
                self.point = Some(uuid.into());
            }
            let used = &message["usage"];
            let context = [
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
                "output_tokens",
            ]
            .iter()
            .filter_map(|key| used[key].as_u64())
            .sum();
            let count = |key: &str| used[key].as_u64();
            let last = Tokens {
                input: count("input_tokens"),
                cache_read: count("cache_read_input_tokens"),
                cache_write: count("cache_creation_input_tokens"),
                output: count("output_tokens"),
                reasoning: None,
            };
            if context > 0 {
                self.usage.last = last;
                self.usage.context = context;
                out.push(Action::Tell(Happened::Usage(self.usage)));
            }
        }
        for block in message["content"].as_array().into_iter().flatten() {
            let (id, title, state) = match block["type"].as_str() {
                Some("text") if frame["type"] == "assistant" => {
                    let id = message["id"].as_str().unwrap_or_default();
                    if !self.message.is_empty() && self.message != id {
                        self.streamed = 0;
                    }
                    self.message = id.into();
                    // A complete block follows its deltas. Only deliver the unsent suffix.
                    let text = block["text"].as_str().unwrap_or_default();
                    let offset = self.streamed.min(text.len());
                    self.streamed -= offset;
                    if let Some(extra) = text.get(offset..) {
                        self.say(extra, out);
                    }
                    continue;
                }
                Some("tool_use") if frame["type"] == "assistant" => (
                    &block["id"],
                    block["name"]
                        .as_str()
                        .map(|name| called(name, &block["input"])),
                    ToolState::Running,
                ),
                Some("tool_result") => (
                    &block["tool_use_id"],
                    None,
                    if block["is_error"] == true {
                        ToolState::Failed
                    } else {
                        ToolState::Done
                    },
                ),
                _ => continue,
            };
            if let Some(id) = id.as_str() {
                out.push(Action::Tell(Happened::Tool {
                    id: id.into(),
                    title,
                    state: Some(state),
                }));
            }
        }
    }

    fn frame(&mut self, frame: Value, out: &mut Vec<Action>) -> Result<(), String> {
        match frame["type"].as_str() {
            Some("control_response") => {
                let response = &frame["response"];
                // A mode it refuses does not end the conversation.
                if response["request_id"] == "mode" && response["subtype"] != "success" {
                    out.push(Action::Tell(Happened::ModeEnded));
                    return Ok(());
                }
                // A CLI that cannot split its context leaves it unsaid.
                if response["request_id"] == "context" {
                    if response["subtype"] == "success" {
                        self.context_usage(&response["response"], out);
                    }
                    return Ok(());
                }
                // What it applies; a CLI that cannot say leaves it untold.
                if response["request_id"] == "settings" {
                    if response["subtype"] == "success" {
                        let applied = &response["response"]["applied"]["effort"];
                        let effort = applied.as_str().map(String::from);
                        out.push(Action::Tell(Happened::Effort(effort)));
                    }
                    return Ok(());
                }
                let aside = ["model", "effort", "background"];
                if response["subtype"] != "success"
                    && aside.iter().any(|id| response["request_id"] == *id)
                {
                    let id = response["request_id"].as_str().unwrap_or_default();
                    let error = response["error"].as_str().unwrap_or("no reason given");
                    let why = match id {
                        "background" => "leave the command in the background",
                        "model" => "change the model",
                        _ => "change the effort",
                    };
                    out.push(Action::Tell(Happened::Refused {
                        model: id == "model",
                        effort: id == "effort",
                        why: format!("Claude Code did not {why}: {error}"),
                    }));
                    return Ok(());
                }
                if response["subtype"] != "success" {
                    return Err(response["error"]
                        .as_str()
                        .unwrap_or("Claude control request failed")
                        .into());
                }
                let tuned = ["model", "effort"];
                if tuned.iter().any(|id| response["request_id"] == *id) {
                    out.push(control("settings", "get_settings"));
                }
                if response["request_id"] == "init" && !self.active {
                    let answer = &response["response"];
                    if answer["commands"].is_array() || answer["models"].is_array() {
                        out.push(Action::Tell(catalog(answer)));
                    }
                    out.push(Action::Tell(Happened::Ready));
                    out.push(control("context", "get_context_usage"));
                }
            }
            Some("control_request") => out.push(self.request(&frame)?),
            Some("rate_limit_event") => {
                let info = &frame["rate_limit_info"];
                let windows = &info["unifiedWindows"];
                let mut told = false;
                for (name, used, resets) in [
                    (
                        "five_hour",
                        &mut self.usage.five_hour,
                        &mut self.usage.five_hour_resets,
                    ),
                    (
                        "seven_day",
                        &mut self.usage.weekly,
                        &mut self.usage.weekly_resets,
                    ),
                ] {
                    // Older versions name one window at a time, at the top.
                    let window = match windows[name].is_object() {
                        true => &windows[name],
                        false if info["rateLimitType"] == name => info,
                        false => continue,
                    };
                    // Without a figure nothing is shown: it is never estimated.
                    let Some(share) = window["utilization"].as_f64() else {
                        continue;
                    };
                    *used = Some((share * 100.).round().clamp(0., 100.) as u8);
                    *resets = window["resetsAt"].as_u64().unwrap_or(0);
                    told = true;
                }
                if told {
                    out.push(Action::Tell(Happened::Usage(self.usage)));
                }
            }
            Some("system") => self.system(&frame, out),
            Some("control_cancel_request") => {
                let withdrawn = self
                    .pending
                    .iter()
                    .find(|(_, (id, _))| frame["request_id"] == *id);
                if let Some((&ask, _)) = withdrawn {
                    self.pending.remove(&ask);
                    out.push(Action::Tell(Happened::Withdrawn(ask)));
                }
            }
            Some("stream_event") if self.active && frame["parent_tool_use_id"].is_null() => {
                self.stream(&frame["event"], out);
            }
            Some("assistant" | "user") if self.active => self.message(&frame, out),
            Some("result") if self.active => {
                let result = frame["result"].as_str().unwrap_or_default();
                let why = if self.cancelling {
                    Some("Interrupted".into())
                } else if frame["is_error"] == true || frame["subtype"] != "success" {
                    let errors = frame["errors"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n");
                    Some(
                        [errors.as_str(), result]
                            .into_iter()
                            .find(|s| !s.is_empty())
                            .unwrap_or("Claude turn failed")
                            .to_owned(),
                    )
                } else {
                    if !self.said {
                        self.say(result, out);
                    }
                    None
                };
                self.active = false;
                if self.subagents.is_empty() {
                    self.pending.clear();
                }
                let windows = frame["modelUsage"].as_object().into_iter().flatten();
                let window = windows
                    .filter_map(|(_, model)| model["contextWindow"].as_u64())
                    .max();
                let cost = frame["total_cost_usd"].as_f64();
                let session = session_tokens(&frame["modelUsage"]);
                if session.said() {
                    self.usage.session = session;
                }
                if window.is_some() || cost.is_some() || session.said() {
                    self.usage.window = window.unwrap_or(self.usage.window);
                    let cost = cost.map(|dollars| (dollars * 1e6) as u64);
                    self.usage.cost = cost.unwrap_or(self.usage.cost);
                    out.push(Action::Tell(Happened::Usage(self.usage)));
                }
                out.push(Action::Tell(Happened::Stopped { why }));
                out.push(control("context", "get_context_usage"));
            }
            None => return Err("Invalid Claude stream-json message".into()),
            _ => {}
        }
        Ok(())
    }
}

fn user(text: &str) -> Action {
    Action::Send(json!({
        "type":"user","session_id":"","parent_tool_use_id":null,
        "message":{"role":"user","content":text}
    }))
}

impl Protocol for Claude {
    fn steers(&self) -> bool {
        true
    }

    fn handle(&mut self, input: Input) -> Result<Vec<Action>, String> {
        let mut out = vec![];
        match input {
            Input::Start(_) => {
                out.push(control("init", "initialize"));
                out.push(control("settings", "get_settings"));
            }
            Input::Prompt(text) => {
                self.active = true;
                self.prompted = true;
                self.cancelling = false;
                self.said = false;
                self.message.clear();
                self.streamed = 0;
                if let Some(point) = &self.point {
                    out.push(Action::Tell(Happened::Checkpoint(point.clone())));
                }
                // Unanswered, going back to before the last answer would also forget this
                // prompt, which stays shown. A command of its own may answer nothing.
                if !text.starts_with('/') {
                    self.point = None;
                }
                out.push(user(&text));
            }
            // Only starting the process again takes it back.
            Input::Rewind(_) => {
                let why = "Claude Code cannot go back while running".into();
                out.push(Action::Tell(Happened::Rewound(Err(why))));
            }
            Input::Seed(point) => {
                self.point.get_or_insert(point);
            }
            // One it reads too late opens a turn of its own, told as resumed.
            Input::Steer(text) => out.push(user(&text)),
            Input::Cancel if self.active && !self.cancelling => {
                self.cancelling = true;
                for (_, (id, _)) in self.pending.drain() {
                    out.push(permission(&id, None));
                }
                out.push(control("stop", "interrupt"));
            }
            Input::Cancel => {}
            Input::Mode(mode) => {
                // Claude keeps asking in yolo: Pr00fview answers, and its deny rules stand.
                let mode = if mode == YOLO { "default" } else { &mode };
                if MODES.contains(&mode) {
                    out.push(Action::Send(json!({
                        "type":"control_request", "request_id":"mode",
                        "request":{"subtype":"set_permission_mode","mode":mode}
                    })));
                }
            }
            Input::Answer(ask, choice) => {
                if let Some((id, input)) = self.pending.remove(&ask) {
                    out.push(permission(&id, (choice == "allow").then_some(input)));
                    if self.plan == Some(ask) && choice == "allow" {
                        out.push(Action::Tell(Happened::ModeEnded));
                    }
                }
            }
            Input::Reply(ask, answers) => {
                if let Some((id, mut input)) = self.pending.remove(&ask) {
                    // Keyed by each question as the agent wrote it.
                    let asked = questions(&input);
                    let answered = asked.into_iter().zip(answers);
                    let answered: serde_json::Map<_, _> = answered
                        .map(|(question, answer)| (question.text, Value::String(answer)))
                        .collect();
                    input["answers"] = Value::Object(answered);
                    out.push(permission(&id, Some(input)));
                }
            }
            Input::Tune(model, effort) => {
                if let Some(model) = model {
                    out.push(Action::Send(json!({
                        "type":"control_request", "request_id":"model",
                        "request":{"subtype":"set_model","model":model}
                    })));
                }
                if let Some(effort) = effort {
                    out.push(Action::Send(json!({
                        "type":"control_request", "request_id":"effort",
                        "request":{"subtype":"apply_flag_settings",
                            "settings":{"effortLevel":effort}}
                    })));
                }
            }
            Input::Background => out.push(control("background", "background_tasks")),
            Input::Frame(frame) => self.frame(frame, &mut out)?,
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(action: &Action) -> &Value {
        let Action::Send(value) = action else {
            panic!("expected a frame")
        };
        value
    }

    fn turn() -> Claude {
        let mut session = Claude::default();
        let init = session.handle(Input::Start("/tmp".into())).unwrap();
        assert_eq!(sent(&init[0])["request"]["subtype"], "initialize");
        let ready = session.handle(Input::Frame(json!({
            "type":"control_response","response":{"subtype":"success","request_id":"init","response":{}}
        }))).unwrap();
        assert!(matches!(
            ready.as_slice(),
            [Action::Tell(Happened::Ready), Action::Send(ask)]
                if ask["request"]["subtype"] == "get_context_usage"
        ));
        let user = session.handle(Input::Prompt("hello".into())).unwrap();
        assert_eq!(sent(&user[0])["message"]["content"], "hello");
        session
    }

    fn ask() -> Input {
        Input::Frame(json!({"type":"control_request","request_id":"r",
            "request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"pwd"}}}))
    }

    #[test]
    fn the_tokens_of_the_response_and_of_the_session_are_told_as_said() {
        let mut session = turn();
        let mut told = |frame| {
            let out = session.handle(Input::Frame(frame)).unwrap();
            out.into_iter()
                .filter_map(|action| match action {
                    Action::Tell(Happened::Usage(usage)) => Some(usage),
                    _ => None,
                })
                .next_back()
        };
        let usage = told(
            json!({"type":"assistant","message":{"id":"m","content":[],"usage":{
            "input_tokens":2,"cache_read_input_tokens":100,"cache_creation_input_tokens":40,
            "output_tokens":1}}}),
        )
        .unwrap();
        assert_eq!((usage.context, usage.last.sent()), (143, Some(142)));
        let usage = told(json!({"type":"stream_event","event":{
            "type":"message_delta","usage":{"output_tokens":55}}}))
        .unwrap();
        assert_eq!((usage.context, usage.last.output), (143, Some(55)));
        let usage = told(json!({"type":"result","subtype":"success","modelUsage":{
            "a":{"inputTokens":3,"outputTokens":60,"cacheReadInputTokens":100,
                "cacheCreationInputTokens":40,"contextWindow":1000},
            "b":{"inputTokens":7,"outputTokens":1}}}))
        .unwrap();
        assert_eq!(usage.session.input, Some(10));
        assert_eq!(usage.session.output, Some(61));
        assert_eq!(usage.session.cache_read, Some(100));
    }

    #[test]
    fn the_context_is_split_as_claude_says_and_its_absence_is_let_be() {
        let mut session = turn();
        let mut answered = |subtype: &str, body: Value| {
            let frame = json!({"type":"control_response",
                "response":{"request_id":"context","subtype":subtype,"response":body}});
            session.handle(Input::Frame(frame)).unwrap()
        };
        let told = answered(
            "success",
            json!({"maxTokens":1000,"autoCompactThreshold":967,"isAutoCompactEnabled":true,
                "categories":[
                    {"id":"system_prompt","tokens":30,"kind":"used"},
                    {"id":"mcp_tools","tokens":5,"kind":"used"},
                    {"id":"mcp_instructions","tokens":6,"kind":"used"},
                    {"id":"mcp_tools_deferred","tokens":900,"kind":"deferred"},
                    {"id":"messages","tokens":20,"kind":"used"},
                    {"id":"autocompact_buffer","tokens":33,"kind":"buffer"},
                    {"id":"free_space","tokens":906,"kind":"free"}]}),
        );
        let [
            Action::Tell(Happened::Breakdown(split)),
            Action::Tell(Happened::Usage(usage)),
        ] = told.as_slice()
        else {
            panic!("the split and the threshold")
        };
        assert_eq!(
            (split.window, split.harness(), usage.limit),
            (1000, 41, 967)
        );
        assert_eq!(usage.context, 0);
        assert!(answered("error", json!({})).is_empty());
    }

    #[test]
    fn the_effort_claude_applies_is_asked_for_and_told() {
        let mut session = Claude::default();
        let start = session.handle(Input::Start("/tmp".into())).unwrap();
        assert_eq!(sent(&start[1])["request"]["subtype"], "get_settings");
        let mut answered = |id: &str, subtype: &str, body: Value| {
            let frame = json!({"type":"control_response",
                "response":{"request_id":id, "subtype":subtype, "response":body}});
            session.handle(Input::Frame(frame)).unwrap()
        };
        let told = answered(
            "settings",
            "success",
            json!({"applied":{"effort":"medium"}}),
        );
        assert!(matches!(told.as_slice(),
            [Action::Tell(Happened::Effort(Some(level)))] if level == "medium"));
        // A change is asked about once it is made; an older CLI that cannot say is let be.
        for id in ["model", "effort"] {
            let again = answered(id, "success", json!({}));
            assert_eq!(sent(&again[0])["request"]["subtype"], "get_settings");
        }
        assert!(answered("settings", "error", json!({})).is_empty());
    }

    #[test]
    fn the_catalog_the_session_and_the_use_are_reported_as_said() {
        let mut session = Claude::default();
        session.handle(Input::Start("/tmp".into())).unwrap();
        let mut told = |frame| {
            let out = session.handle(Input::Frame(frame)).unwrap();
            out.into_iter()
                .filter_map(|action| match action {
                    Action::Tell(happened) => Some(happened),
                    Action::Send(_) => None,
                })
                .collect::<Vec<_>>()
        };
        let ready = told(json!({"type":"control_response","response":{
        "subtype":"success","request_id":"init","response":{
            "commands":[{"name":"review","description":"Reviews"}],
            "models":[{"value":"sonnet","displayName":"Sonnet","supportedEffortLevels":["low"]}]
        }}}));
        assert!(matches!(&ready[0], Happened::Catalog { commands, models }
            if commands[0].name == "review" && models[0].efforts == ["low"]));
        let id = told(json!({"type":"system","subtype":"init","session_id":"one"}));
        assert_eq!(id, [Happened::Session("one".into())]);
        let limit = told(json!({"type":"rate_limit_event",
            "rate_limit_info":{"rateLimitType":"five_hour","utilization":0.42}}));
        assert!(matches!(&limit[..], [Happened::Usage(u)] if u.five_hour == Some(42)));
        let unknown = told(json!({"type":"rate_limit_event",
            "rate_limit_info":{"rateLimitType":"five_hour"}}));
        assert_eq!(unknown, []);
    }

    #[test]
    fn a_tool_tells_everything_it_was_given() {
        let bash = json!({"command": "ls -a\npwd", "description": "Look"});
        assert_eq!(
            called("Bash", &bash),
            "Bash · ls -a\npwd\ndescription: Look"
        );
        assert_eq!(called("Other", &json!({"n": 2})), "Other\nn: 2");
        assert_eq!(called("Bare", &json!({})), "Bare");
    }

    #[test]
    fn the_default_model_says_which_one_it_is() {
        let default = json!({"value": "default", "displayName": "Default (recommended)",
            "description": "Opus 5.6 · For complex work"});
        assert_eq!(model_name(&default), "Default (Opus 5.6)");
        let other = json!({"value": "opus", "displayName": "Opus 5.6",
            "description": "Opus 5.6 · For complex work"});
        assert_eq!(model_name(&other), "Opus 5.6");
        let bare = json!({"value": "default", "displayName": "Default"});
        assert_eq!(model_name(&bare), "Default");
    }

    #[test]
    fn what_was_chosen_cannot_become_another_argument_or_skip_permissions() {
        let options = Options {
            model: Some("sonnet".into()),
            effort: Some("--dangerously-skip-permissions".into()),
            mode: Some("bypassPermissions".into()),
        };
        assert_eq!(
            chosen(&options, Some("abc")),
            ["--model", "sonnet", "--resume", "abc"]
        );
    }

    #[test]
    fn partial_text_is_not_repeated_by_the_assistant_or_the_result() {
        let mut session = turn();
        let mut text = String::new();
        for frame in [
            json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"m"}}}),
            json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hé"}}}),
            json!({"type":"assistant","message":{"id":"m","content":[{"type":"text","text":"héllo"}]}}),
            json!({"type":"result","subtype":"success","result":"héllo"}),
        ] {
            for action in session.handle(Input::Frame(frame)).unwrap() {
                if let Action::Tell(Happened::Said { text: chunk, .. }) = action {
                    text.push_str(&chunk);
                }
            }
        }
        assert_eq!(text, "héllo");
        session.handle(Input::Prompt("again".into())).unwrap();
        let actions = session
            .handle(Input::Frame(
                json!({"type":"result","subtype":"success","result":"second"}),
            ))
            .unwrap();
        assert!(
            matches!(actions.as_slice(),[Action::Tell(Happened::Said {text,..}), Action::Tell(Happened::Stopped {why:None}), Action::Send(_)] if text=="second")
        );
    }

    #[test]
    fn permission_is_single_use_and_cannot_survive_a_withdrawal() {
        let mut session = turn();
        let actions = session.handle(ask()).unwrap();
        assert!(
            matches!(&actions[0], Action::Tell(Happened::Asked(ask)) if ask.title.contains("pwd") && ask.id==1)
        );
        let withdrawn = session
            .handle(Input::Frame(
                json!({"type":"control_cancel_request","request_id":"r"}),
            ))
            .unwrap();
        assert!(matches!(
            withdrawn.as_slice(),
            [Action::Tell(Happened::Withdrawn(1))]
        ));
        assert!(
            session
                .handle(Input::Answer(1, "allow".into()))
                .unwrap()
                .is_empty()
        );
        session.handle(ask()).unwrap();
        let allowed = session.handle(Input::Answer(2, "allow".into())).unwrap();
        assert_eq!(
            sent(&allowed[0])["response"]["response"],
            json!({"behavior":"allow","updatedInput":{"command":"pwd"}})
        );
        assert!(
            session
                .handle(Input::Answer(2, "allow".into()))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn failed_tools_and_turn_errors_keep_their_diagnostics() {
        let mut session = turn();
        let started = session.handle(Input::Frame(json!({
            "type":"assistant","message":{"content":[{"type":"tool_use","id":"abc","name":"Bash"}]}
        }))).unwrap();
        assert!(matches!(started.as_slice(), [Action::Tell(Happened::Tool {
            id, title:Some(name),state:Some(ToolState::Running)
        })] if id=="abc" && name=="Bash"));
        let ended = session
            .handle(Input::Frame(json!({
                "type":"user","message":{"content":[{"type":"text","text":"echo"},
                    {"type":"tool_result","tool_use_id":"abc","is_error":true}]}
            })))
            .unwrap();
        assert!(matches!(ended.as_slice(), [Action::Tell(Happened::Tool {
            id, state:Some(ToolState::Failed), ..
        })] if id=="abc"));
        let result = session.handle(Input::Frame(json!({
            "type":"result","subtype":"error_during_execution","is_error":true,"errors":["no access"]
        }))).unwrap();
        assert!(
            matches!(result.as_slice(), [Action::Tell(Happened::Stopped {why:Some(why)}), Action::Send(_)] if why=="no access")
        );
    }

    #[test]
    fn stopping_denies_pending_and_late_requests() {
        let mut session = turn();
        session.handle(ask()).unwrap();
        let actions = session.handle(Input::Cancel).unwrap();
        assert_eq!(
            sent(&actions[0])["response"]["response"]["behavior"],
            "deny"
        );
        assert_eq!(sent(&actions[1])["request"]["subtype"], "interrupt");
        let late = session.handle(ask()).unwrap();
        assert_eq!(sent(&late[0])["response"]["response"]["behavior"], "deny");
    }

    #[test]
    fn the_mode_changes_within_a_turn_and_yolo_is_never_told_to_claude() {
        let mut session = turn();
        for (chosen, told) in [("acceptEdits", "acceptEdits"), ("yolo", "default")] {
            let out = session.handle(Input::Mode(chosen.into())).unwrap();
            let request = &sent(&out[0])["request"];
            assert_eq!(request["subtype"], "set_permission_mode");
            assert_eq!(request["mode"], told);
        }
        let skip = Input::Mode("bypassPermissions".into());
        assert!(session.handle(skip).unwrap().is_empty());
    }

    #[test]
    fn what_a_subagent_does_is_followed_past_the_turn_that_started_it() {
        let mut session = turn();
        let mut told = |frame| session.handle(Input::Frame(frame)).unwrap();
        let used = told(json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","id":"u","name":"Bash","input":{"command":"ls"}}]}}));
        assert!(
            matches!(used.as_slice(), [Action::Tell(Happened::Tool { title, .. })]
            if title.as_deref() == Some("Bash · ls"))
        );
        let started = told(
            json!({"type":"system","subtype":"task_started","task_id":"a",
            "task_type":"local_agent","description":"look"}),
        );
        assert!(matches!(
            started.as_slice(),
            [Action::Tell(Happened::Subagent { .. })]
        ));
        let inner = told(json!({"type":"assistant","parent_tool_use_id":"u",
            "message":{"content":[{"type":"text","text":"inner"}]}}));
        assert!(inner.is_empty());
        told(json!({"type":"result","subtype":"success","result":"ok"}));
        // Its permission is asked, though the turn is over.
        let asked = told(json!({"type":"control_request","request_id":"r",
            "request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"pwd"}}}));
        assert!(matches!(
            asked.as_slice(),
            [Action::Tell(Happened::Asked(_))]
        ));
        let ended = told(json!({"type":"system","subtype":"task_notification","task_id":"a"}));
        assert!(matches!(
            ended.as_slice(),
            [Action::Tell(Happened::SubagentEnded(_))]
        ));
        let resumed = told(json!({"type":"system","subtype":"init"}));
        assert!(matches!(
            resumed.as_slice(),
            [Action::Tell(Happened::Resumed)]
        ));
        let windows = json!({"five_hour":{"utilization":0.5,"resetsAt":9}});
        let limits =
            told(json!({"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":windows}}));
        assert!(
            matches!(limits.as_slice(), [Action::Tell(Happened::Usage(u))]
            if u.five_hour == Some(50) && u.five_hour_resets == 9 && u.weekly.is_none())
        );
    }

    #[test]
    fn a_question_is_answered_and_a_turn_is_changed_where_it_runs() {
        let mut session = turn();
        let asked = session
            .handle(Input::Frame(
                json!({"type":"control_request","request_id":"r",
                "request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{
                    "questions":[{"question":"Color?","multiSelect":false,
                        "options":[{"label":"Red","description":"r"}]}]}}}),
            ))
            .unwrap();
        let [Action::Tell(Happened::Asked(ask))] = asked.as_slice() else {
            panic!("{asked:?}")
        };
        assert_eq!(ask.questions[0].options, [("Red".into(), "r".into())]);
        let replied = session
            .handle(Input::Reply(ask.id, vec!["Blue".into()]))
            .unwrap();
        let input = &sent(&replied[0])["response"]["response"]["updatedInput"];
        assert_eq!(input["answers"]["Color?"], "Blue");
        let tuned = session
            .handle(Input::Tune(Some("sonnet".into()), Some("low".into())))
            .unwrap();
        assert_eq!(sent(&tuned[0])["request"]["model"], "sonnet");
        assert_eq!(sent(&tuned[1])["request"]["settings"]["effortLevel"], "low");
        let left = session.handle(Input::Background).unwrap();
        assert_eq!(sent(&left[0])["request"]["subtype"], "background_tasks");
        let mut told = |frame| session.handle(Input::Frame(frame)).unwrap();
        told(
            json!({"type":"system","subtype":"task_started","task_id":"b",
            "task_type":"local_bash","description":"sleep"}),
        );
        let aside = told(
            json!({"type":"system","subtype":"task_updated","task_id":"b",
            "patch":{"is_backgrounded":true}}),
        );
        assert!(matches!(
            aside.as_slice(),
            [Action::Tell(Happened::Subagent { command: true, .. })]
        ));
    }

    #[test]
    fn a_compaction_is_told_while_it_runs_and_where_it_happened() {
        let mut session = turn();
        let mut told = |frame| session.handle(Input::Frame(frame)).unwrap();
        let began = told(json!({"type":"system","subtype":"status","status":"compacting"}));
        assert!(matches!(
            began.as_slice(),
            [Action::Tell(Happened::Compacting(true))]
        ));
        let mark = told(json!({"type":"system","subtype":"compact_boundary",
            "compact_metadata":{"pre_tokens":17000,"post_tokens":3000}}));
        assert!(matches!(
            mark.as_slice(),
            [Action::Tell(Happened::Compacted {
                before: 17000,
                after: 3000
            })]
        ));
    }

    #[test]
    fn a_change_that_is_refused_is_said_and_no_longer_chosen() {
        let mut session = turn();
        let told = session
            .handle(Input::Frame(json!({"type":"control_response","response":{
                "request_id":"model","subtype":"error","error":"not on this plan"}})))
            .unwrap();
        assert!(matches!(
            told.as_slice(),
            [Action::Tell(Happened::Refused { model: true, effort: false, why })]
                if why.ends_with("not on this plan")
        ));
    }

    #[test]
    fn a_steered_prompt_is_written_without_starting_the_turn_over() {
        let mut claude = Claude::default();
        assert!(claude.steers());
        claude.handle(Input::Prompt("go".into())).unwrap();
        claude.said = true;
        let sent = claude.handle(Input::Steer("more".into())).unwrap();
        assert!(matches!(&sent[..], [Action::Send(v)] if v["message"]["content"] == "more"));
        assert!(claude.said, "what the turn already said still counts");
    }
}
