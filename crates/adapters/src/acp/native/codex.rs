//! Codex app-server v2 over stdio. Server request IDs belong to Codex and can
//! be strings. Only a fresh local permission ID ever crosses the UI boundary.
use super::{Action, Input, Protocol};
use pr00fview_core::domain::{
    session::{Ask, Choice, Happened, MAX_ASKS, Model, Slash, ToolState, Usage},
    usage::Tokens,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

pub(super) const ARGS: &[&str] = &["app-server"];

#[derive(Default)]
pub(super) struct Codex {
    cwd: PathBuf,
    thread: String,
    resume: Option<String>,
    request: u64,
    pending: Option<(u64, &'static str)>,
    // A steer reply can follow turn/completed. Keep the expected turn until
    // Codex answers, so an accepted message is never queued a second time.
    steering: Option<(u64, String)>,
    models: Models,
    skills: HashMap<String, String>,
    initial: Tuning,
    chosen: Tuning,
    next_ask: u64,
    turn: Option<Turn>,
    /// Only a thread with paginated history can be reverted. Codex 0.180.0 starts them
    /// paginated without being asked; asking takes its experimental API.
    reverts: bool,
}

#[derive(Default)]
struct Models {
    list: Vec<Model>,
    default: Option<String>,
    default_efforts: HashMap<String, String>,
    cursors: HashSet<String>,
}

#[derive(Clone, Default)]
struct Tuning {
    model: Option<String>,
    effort: Option<String>,
}

#[derive(Default)]
struct Turn {
    compacting: bool,
    id: String,
    waiting: Option<String>,
    requested: Tuning,
    cancelling: bool,
    streamed: HashSet<String>,
    approvals: HashMap<u64, Approval>,
    // File approval requests reference the patch in an earlier item/started.
    patches: HashMap<String, String>,
}

struct Approval {
    id: Value,
    permissions: Option<Value>,
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

impl Models {
    fn page(&mut self, data: &[Value]) {
        for entry in data {
            // turn/start takes the model slug, which may differ from the picker id.
            let Some(id) = nonempty(&entry["model"]).or_else(|| nonempty(&entry["id"])) else {
                continue;
            };
            if entry["hidden"] == true {
                continue;
            }
            if entry["isDefault"] == true {
                self.default = Some(id.into());
            }
            if self.list.iter().any(|m| m.id == id) {
                continue;
            }
            let mut efforts = Vec::new();
            for option in entry["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if let Some(level) = nonempty(&option["reasoningEffort"])
                    && !efforts.iter().any(|e| e == level)
                {
                    efforts.push(level.to_owned());
                }
            }
            if let Some(level) = nonempty(&entry["defaultReasoningEffort"])
                && efforts.iter().any(|e| e == level)
            {
                self.default_efforts.insert(id.into(), level.into());
            }
            self.list.push(Model {
                id: id.into(),
                name: nonempty(&entry["displayName"]).unwrap_or(id).into(),
                efforts,
            });
        }
    }

    fn prioritize(&mut self, current: Option<&str>) {
        self.cursors.clear();
        let position = |id: &str| self.list.iter().position(|model| model.id == id);
        if let Some(index) = current
            .and_then(position)
            .or_else(|| self.default.as_deref().and_then(position))
        {
            self.list[..=index].rotate_right(1);
        }
    }
}

impl Approval {
    fn reply(self, allow: bool) -> Action {
        let result = match self.permissions {
            Some(p) => json!({"permissions":if allow { p } else { json!({}) },"scope":"turn"}),
            None => json!({"decision":if allow { "accept" } else { "decline" }}),
        };
        Action::Send(json!({"id":self.id,"result":result}))
    }
}

impl Codex {
    pub(super) fn new(resume: Option<&str>) -> Self {
        Self {
            resume: resume.map(str::to_owned),
            ..Self::default()
        }
    }
}

impl Protocol for Codex {
    fn session(&self) -> Option<&str> {
        (!self.thread.is_empty()).then_some(&self.thread)
    }

    fn handle(&mut self, input: Input) -> Result<Vec<Action>, String> {
        match input {
            Input::Start(cwd) => {
                self.cwd = cwd;
                Ok(vec![self.call(
                    "initialize",
                    json!({"clientInfo":{
                        "name":"pr00fview", "title":"Pr00fview", "version":env!("CARGO_PKG_VERSION")
                    }}),
                )])
            }
            Input::Prompt(text) => {
                if self.thread.is_empty()
                    || self.turn.is_some()
                    || matches!(self.pending, Some((_, "model/list" | "skills/list")))
                {
                    return Err("Codex is not ready for a new turn".into());
                }
                if text == "/compact" {
                    self.turn = Some(Turn {
                        compacting: true,
                        ..Turn::default()
                    });
                    return Ok(vec![
                        self.call("thread/compact/start", json!({"threadId":self.thread})),
                    ]);
                }
                let mut params = json!({"threadId":self.thread,"input":self.input(text)});
                if let Some(model) = &self.chosen.model {
                    params["model"] = json!(model);
                }
                if let Some(effort) = &self.chosen.effort {
                    params["effort"] = json!(effort);
                }
                self.turn = Some(Turn {
                    requested: self.chosen.clone(),
                    ..Turn::default()
                });
                Ok(vec![self.call("turn/start", params)])
            }
            Input::Steer(text) => Ok(self.steer(text)),
            Input::Tune(model, effort) => Ok(self.tune(model, effort)),
            Input::Cancel => {
                let Some(turn) = self.turn.as_mut() else {
                    return Ok(vec![]);
                };
                turn.cancelling = true;
                let mut actions: Vec<_> = turn
                    .approvals
                    .drain()
                    .map(|(_, a)| a.reply(false))
                    .collect();
                if turn.waiting.take().is_some() {
                    actions.push(Action::Tell(Happened::Steered(false)));
                }
                if !turn.id.is_empty() {
                    actions.push(self.interrupt());
                }
                Ok(actions)
            }
            Input::Answer(id, choice) => Ok(self
                .turn
                .as_mut()
                .and_then(|t| t.approvals.remove(&id))
                .map(|a| a.reply(choice == "accept"))
                .into_iter()
                .collect()),
            // No modes here: what is granted is granted by Pr00fview.
            Input::Mode(_) | Input::Reply(..) | Input::Background | Input::Seed(_) => {
                Ok(Vec::new())
            }
            Input::Rewind(turn) => {
                if !self.reverts || self.turn.is_some() || self.pending.is_some() {
                    let why = "Codex cannot go back now".into();
                    return Ok(vec![Action::Tell(Happened::Rewound(Err(why)))]);
                }
                let params = json!({"threadId":self.thread,"beforeTurnId":turn});
                Ok(vec![self.call("thread/revert", params)])
            }
            Input::Frame(v) => self.frame(v),
        }
    }
}

impl Codex {
    fn request(&mut self, method: &'static str, params: Value) -> Action {
        self.request += 1;
        Action::Send(json!({"id":self.request,"method":method,"params":params}))
    }

    fn call(&mut self, method: &'static str, params: Value) -> Action {
        let action = self.request(method, params);
        self.pending = Some((self.request, method));
        action
    }

    fn steer(&mut self, text: String) -> Vec<Action> {
        let Some(turn) = self.turn.as_mut().filter(|t| {
            !t.compacting && !t.cancelling && t.waiting.is_none() && self.steering.is_none()
        }) else {
            return vec![Action::Tell(Happened::Steered(false))];
        };
        if turn.id.is_empty() {
            turn.waiting = Some(text);
            return vec![];
        }
        let id = turn.id.clone();
        let params = json!({
            "threadId": self.thread, "expectedTurnId": id, "input": self.input(text)
        });
        let action = self.request("turn/steer", params);
        self.steering = Some((self.request, id));
        vec![action]
    }

    // Either turn/started or the turn/start response can arrive first.
    fn started(&mut self, value: &Value) -> Result<Vec<Action>, String> {
        let Some(turn) = self.turn.as_mut().filter(|t| t.id.is_empty()) else {
            return Ok(vec![]);
        };
        turn.id = identifier(value)?.to_owned();
        let mut out = Vec::new();
        if self.reverts && !turn.compacting {
            out.push(Action::Tell(Happened::Checkpoint(turn.id.clone())));
        }
        if turn.cancelling {
            out.push(self.interrupt());
        } else if let Some(text) = turn.waiting.take() {
            out.extend(self.steer(text));
        }
        Ok(out)
    }

    fn ready() -> [Action; 2] {
        [
            Action::Tell(Happened::Steering),
            Action::Tell(Happened::Ready),
        ]
    }

    fn discovery(&mut self, method: &str, v: &Value) -> Vec<Action> {
        let result = &v["result"];
        let data = result["data"].as_array().filter(|_| v["error"].is_null());
        let mut out = Vec::new();
        if data.is_none() {
            let why = nonempty(&v["error"]["message"]).unwrap_or("invalid response");
            out.push(Action::Tell(Happened::Refused {
                model: false,
                effort: false,
                why: format!("Codex {method}: {why}"),
            }));
        }
        if method == "model/list" {
            if let Some(data) = data {
                self.models.page(data);
                if let Some(cursor) = nonempty(&result["nextCursor"]) {
                    if self.models.cursors.insert(cursor.into()) {
                        return vec![self.call("model/list", json!({"cursor":cursor}))];
                    }
                    out.push(Action::Tell(Happened::Refused {
                        model: false,
                        effort: false,
                        why: "Codex model/list repeated a cursor".into(),
                    }));
                }
            }
            self.models.prioritize(self.initial.model.as_deref());
            out.push(self.call("skills/list", json!({"cwds":[self.cwd]})));
        } else {
            let mut commands = self.skills(data.map_or(&[], Vec::as_slice));
            if data.is_some() {
                commands.push(super::compact_command());
            }
            out.push(Action::Tell(Happened::Catalog {
                commands,
                models: self.models.list.clone(),
            }));
            if let Some(first) = self.models.list.first() {
                self.initial.effort = self
                    .initial
                    .effort
                    .take()
                    .filter(|e| first.efforts.contains(e))
                    .or_else(|| self.models.default_efforts.get(&first.id).cloned());
            }
            out.push(Action::Tell(Happened::Effort(self.initial.effort.clone())));
            out.extend(Self::ready());
        }
        out
    }

    fn skills(&mut self, entries: &[Value]) -> Vec<Slash> {
        let mut commands = Vec::new();
        for entry in entries {
            if entry["cwd"].as_str().map(std::path::Path::new) != Some(&self.cwd) {
                continue;
            }
            for skill in entry["skills"].as_array().into_iter().flatten() {
                let (Some(name), Some(path)) = (nonempty(&skill["name"]), nonempty(&skill["path"]))
                else {
                    continue;
                };
                if skill["enabled"] != true
                    || name.contains(char::is_whitespace)
                    || name.contains('/')
                    || name == "compact"
                    || self.skills.contains_key(name)
                {
                    continue;
                }
                self.skills.insert(name.into(), path.into());
                commands.push(Slash {
                    name: name.into(),
                    about: nonempty(&skill["interface"]["shortDescription"])
                        .or_else(|| nonempty(&skill["description"]))
                        .unwrap_or_default()
                        .into(),
                });
            }
        }
        commands
    }

    fn input(&self, mut text: String) -> Value {
        let skill = text
            .strip_prefix('/')
            .and_then(|s| s.split(char::is_whitespace).next())
            .and_then(|name| {
                self.skills
                    .get(name)
                    .map(|path| json!({"type":"skill","name":name,"path":path}))
            });
        if skill.is_some() {
            text.replace_range(..1, "$");
        }
        let mut input = vec![json!({"type":"text","text":text,"text_elements":[]})];
        input.extend(skill);
        Value::Array(input)
    }

    fn tune(&mut self, model: Option<String>, effort: Option<String>) -> Vec<Action> {
        if model.is_none() && effort.is_none() {
            return vec![];
        }
        let id = model.as_ref().or(self.chosen.model.as_ref());
        let target = match id {
            Some(id) => self.models.list.iter().find(|m| m.id == *id),
            None => self.models.list.first(),
        };
        let Some(target) = target else {
            return vec![Action::Tell(Happened::Refused {
                model: model.is_some(),
                effort: effort.is_some(),
                why: format!(
                    "Codex model unavailable: {}",
                    id.map_or("default", String::as_str)
                ),
            })];
        };
        let mut out = Vec::new();
        let switching = model.is_some() && model != self.chosen.model;
        if switching {
            // Codex keeps overrides across turns. Replace an incompatible one
            // with the new model's advertised default if it has one.
            let previous = if self.chosen.model.is_none() && self.chosen.effort.is_none() {
                self.initial.effort.as_ref()
            } else {
                self.chosen.effort.as_ref()
            };
            self.chosen.effort = previous
                .filter(|e| target.efforts.contains(e))
                .cloned()
                .or_else(|| self.models.default_efforts.get(&target.id).cloned());
            self.chosen.model = model;
        }
        if let Some(level) = effort {
            if target.efforts.contains(&level) {
                self.chosen.effort = Some(level);
            } else {
                out.push(Action::Tell(Happened::Refused {
                    model: false,
                    effort: true,
                    why: format!("Codex model {} does not support effort {level}", target.id),
                }));
                if !switching {
                    return out;
                }
            }
        }
        out.push(Action::Tell(Happened::Effort(self.chosen.effort.clone())));
        out
    }

    fn failed_turn(&mut self, error: &Value) -> Vec<Action> {
        let why = nonempty(&error["message"]).unwrap_or("Codex turn failed");
        let message = why.to_ascii_lowercase();
        let invalid = error["code"] == -32602
            || error["codexErrorInfo"] == "badRequest"
            || [
                "invalid",
                "unsupported",
                "not supported",
                "not found",
                "does not exist",
            ]
            .iter()
            .any(|word| message.contains(word));
        let mut out = Vec::new();
        // An error is about the turn that was sent, not a subsequent Tune.
        if let Some(turn) = &self.turn
            && !turn.compacting
            && turn.requested.model == self.chosen.model
        {
            let model = self.chosen.model.is_some()
                && (error["codexErrorInfo"] == "modelNotFound"
                    || (invalid && message.contains("model") && !message.contains("effort")));
            let effort = self.chosen.effort.is_some()
                && self.chosen.effort == turn.requested.effort
                && (model || (invalid && message.contains("effort")));
            if model || effort {
                if model {
                    self.chosen.model = None;
                }
                if effort {
                    self.chosen.effort = None;
                }
                out.push(Action::Tell(Happened::Refused {
                    model,
                    effort,
                    why: why.into(),
                }));
                out.push(Action::Tell(Happened::Effort(self.chosen.effort.clone())));
            }
        }
        // Refused already adds the diagnostic to the conversation.
        let why = out.is_empty().then(|| why.to_owned());
        self.stop(why, &mut out);
        out
    }

    fn stop(&mut self, why: Option<String>, out: &mut Vec<Action>) {
        self.pending = None;
        if self.turn.take().is_some_and(|turn| turn.waiting.is_some()) {
            out.push(Action::Tell(Happened::Steered(false)));
        }
        out.push(Action::Tell(Happened::Stopped { why }));
    }

    fn interrupt(&mut self) -> Action {
        let id = &self.turn.as_ref().expect("active turn").id;
        self.call(
            "turn/interrupt",
            json!({"threadId":self.thread,"turnId":id}),
        )
    }

    fn response(&mut self, v: Value) -> Result<Vec<Action>, String> {
        if let Some((id, expected)) = &self.steering
            && v["id"] == *id
        {
            let accepted = v["error"].is_null() && v["result"]["turnId"] == *expected;
            self.steering = None;
            return Ok(vec![Action::Tell(Happened::Steered(accepted))]);
        }
        let Some((_, method)) = self.pending.filter(|(id, _)| v["id"] == *id) else {
            return Ok(vec![]);
        };
        self.pending = None;
        if matches!(method, "model/list" | "skills/list") {
            return Ok(self.discovery(method, &v));
        }
        if method == "thread/revert" {
            // A refusal leaves the thread as it was.
            let done = match v["error"].is_null() {
                true => Ok(()),
                false => Err(nonempty(&v["error"]["message"])
                    .unwrap_or("Codex refused")
                    .to_owned()),
            };
            return Ok(vec![Action::Tell(Happened::Rewound(done))]);
        }
        if !v["error"].is_null() {
            if matches!(method, "turn/start" | "thread/compact/start") {
                return Ok(self.failed_turn(&v["error"]));
            }
            return Err(nonempty(&v["error"]["message"])
                .unwrap_or("Codex request failed")
                .into());
        }
        let result = v.get("result").ok_or("Missing Codex response")?;
        match method {
            "initialize" => {
                let mut options = json!({
                    "cwd": self.cwd,
                    "approvalPolicy": "on-request",
                    "approvalsReviewer": "user",
                    "sandbox": "workspace-write"
                });
                let method = if let Some(id) = &self.resume {
                    options["threadId"] = json!(id);
                    "thread/resume"
                } else {
                    "thread/start"
                };
                Ok(vec![
                    Action::Send(json!({"method":"initialized","params":{}})),
                    self.call(method, options),
                ])
            }
            "thread/start" | "thread/resume" => {
                self.thread = identifier(&result["thread"])?.to_owned();
                self.reverts = result["thread"]["historyMode"] == "paginated";
                let mut out = Vec::new();
                if let Some(id) = self.resume.take() {
                    if id != self.thread {
                        return Err("Codex returned a different thread".into());
                    }
                    out.extend(history(&result["thread"], self.reverts));
                }
                // Older peers may return only a thread id, without model metadata.
                if result.get("model").is_none() && result.get("modelProvider").is_none() {
                    out.extend(Self::ready());
                    return Ok(out);
                }
                self.initial.model = nonempty(&result["model"]).map(str::to_owned);
                self.initial.effort = nonempty(&result["reasoningEffort"]).map(str::to_owned);
                out.push(self.call("model/list", json!({})));
                Ok(out)
            }
            "turn/start" => self.started(&result["turn"]),
            _ => Ok(vec![]),
        }
    }

    fn frame(&mut self, v: Value) -> Result<Vec<Action>, String> {
        let Some(method) = v["method"].as_str() else {
            return self.response(v);
        };
        let p = &v["params"];
        let turn = self.turn.as_mut().filter(|_| p["threadId"] == self.thread);
        if let Some(id) = v.get("id") {
            let permissions = match method {
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => None,
                "item/permissions/requestApproval" => Some(p["permissions"].clone()),
                _ => {
                    return Ok(vec![Action::Send(json!({"id":id,"error":{
                        "code":-32601,"message":"Unsupported Codex request"
                    }}))]);
                }
            };
            let approval = Approval {
                id: id.clone(),
                permissions,
            };
            let Some(turn) = turn else {
                return Ok(vec![approval.reply(false)]);
            };
            self.next_ask += 1;
            return Ok(vec![turn.ask(self.next_ask, approval, method, p)]);
        }
        let Some(turn) = turn else { return Ok(vec![]) };
        if method == "serverRequest/resolved" {
            let withdrawn = turn
                .approvals
                .iter()
                .find(|(_, a)| a.id == p["requestId"])
                .map(|(id, _)| *id);
            if let Some(id) = withdrawn {
                turn.approvals.remove(&id);
                return Ok(vec![Action::Tell(Happened::Withdrawn(id))]);
            }
        }
        if method == "turn/started" {
            return self.started(&p["turn"]);
        }
        if method == "turn/completed" && !turn.id.is_empty() && p["turn"]["id"] == turn.id {
            let why = match p["turn"]["status"].as_str() {
                Some("completed") => None,
                Some("interrupted") => Some("Cancelled".into()),
                _ => return Ok(self.failed_turn(&p["turn"]["error"])),
            };
            let mut out = vec![];
            self.stop(why, &mut out);
            return Ok(out);
        }
        if turn.id.is_empty() || p["turnId"] != turn.id {
            return Ok(vec![]);
        }
        if method == "thread/tokenUsage/updated" {
            let usage = &p["tokenUsage"];
            let used = Usage {
                context: usage["last"]["totalTokens"].as_u64().unwrap_or(0),
                window: usage["modelContextWindow"].as_u64().unwrap_or(0),
                last: tokens(&usage["last"]),
                session: tokens(&usage["total"]),
                ..Usage::default()
            };
            let said = used.context > 0 || used.last.said() || used.session.said();
            return Ok(said
                .then_some(Action::Tell(Happened::Usage(used)))
                .into_iter()
                .collect());
        }
        Ok(turn.item(method, p).map(Action::Tell).into_iter().collect())
    }
}

/// Codex counts the cached tokens within the input ones.
fn tokens(said: &Value) -> Tokens {
    let count = |key: &str| said[key].as_u64();
    let cache_read = count("cachedInputTokens");
    let cache_write = count("cacheWriteInputTokens");
    let cached = cache_read.unwrap_or(0) + cache_write.unwrap_or(0);
    Tokens {
        input: count("inputTokens").map(|input| input.saturating_sub(cached)),
        cache_read,
        cache_write,
        output: count("outputTokens"),
        reasoning: count("reasoningOutputTokens"),
    }
}

/// Reuse the live decoder for completed messages and tools. A turn may
/// contain several user inputs, but only its first one is a rewind point.
fn history(thread: &Value, reverts: bool) -> Vec<Action> {
    let mut out = Vec::new();
    for turn in thread["turns"].as_array().into_iter().flatten() {
        let mut checkpoint = nonempty(&turn["id"]).filter(|_| reverts);
        let mut decoder = Turn::default();
        for item in turn["items"].as_array().into_iter().flatten() {
            if item["type"] == "userMessage" {
                let text = super::history_text(&item["content"]);
                out.push(Action::Tell(Happened::Recalled(text)));
                if let Some(id) = checkpoint.take() {
                    out.push(Action::Tell(Happened::Checkpoint(id.into())));
                }
            } else if let Some(event) = decoder.decode_item(item, true) {
                out.push(Action::Tell(event));
            }
        }
    }
    out
}

fn identifier(value: &Value) -> Result<&str, String> {
    value["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "Missing Codex thread or turn ID".into())
}

impl Turn {
    fn ask(&mut self, id: u64, request: Approval, method: &str, p: &Value) -> Action {
        let item = p["itemId"].as_str().unwrap_or_default();
        let patch = self.patches.get(item);
        let complete = match method {
            "item/fileChange/requestApproval" => patch.is_some(),
            "item/permissions/requestApproval" => p["permissions"].is_object(),
            _ => {
                p["command"].as_str().is_some_and(|s| !s.is_empty())
                    || p["networkApprovalContext"].is_object()
            }
        };
        if !complete
            || item.is_empty()
            || self.id.is_empty()
            || self.cancelling
            || p["turnId"] != self.id
            || self.approvals.len() >= MAX_ASKS
            || self.approvals.values().any(|a| a.id == request.id)
        {
            return request.reply(false);
        }
        let mut title = format!("Codex {method}\n{p:#}");
        if let Some(patch) = patch {
            title.push('\n');
            title.push_str(patch);
        }
        let name = if request.permissions.is_some() {
            "Allow for this turn"
        } else {
            "Allow once"
        };
        self.approvals.insert(id, request);
        Action::Tell(Happened::Asked(Ask {
            id,
            questions: Vec::new(),
            title,
            choices: vec![
                Choice {
                    id: "decline".into(),
                    name: "Decline".into(),
                    allows: false,
                    lasting: false,
                },
                Choice {
                    id: "accept".into(),
                    name: name.into(),
                    allows: true,
                    lasting: false,
                },
            ],
        }))
    }

    fn item(&mut self, method: &str, p: &Value) -> Option<Happened> {
        if method == "item/agentMessage/delta" {
            let message = p["itemId"].as_str()?.to_owned();
            let text = p["delta"].as_str()?.to_owned();
            self.streamed.insert(message.clone());
            return Some(Happened::Said { message, text });
        }
        let done = match method {
            "item/started" => false,
            "item/completed" => true,
            _ => return None,
        };
        self.decode_item(&p["item"], done)
    }

    fn decode_item(&mut self, item: &Value, done: bool) -> Option<Happened> {
        let id = item["id"].as_str()?.to_owned();
        let title = match item["type"].as_str()? {
            "agentMessage" => {
                if !done || self.streamed.remove(&id) {
                    return None;
                }
                return Some(Happened::Said {
                    message: id,
                    text: item["text"].as_str()?.to_owned(),
                });
            }
            "commandExecution" => item["command"].as_str()?.to_owned(),
            "fileChange" => {
                self.patches.remove(&id);
                if !done
                    && self.patches.len() < MAX_ASKS
                    && let Some(changes) = item["changes"].as_array().filter(|a| !a.is_empty())
                {
                    let patch = serde_json::to_string_pretty(changes).ok()?;
                    if patch.len() <= 32 * 1024 {
                        self.patches.insert(id.clone(), patch);
                    }
                }
                format!(
                    "Edit {}",
                    item["changes"][0]["path"].as_str().unwrap_or("files")
                )
            }
            "mcpToolCall" | "dynamicToolCall" | "collabAgentToolCall" => {
                item["tool"].as_str()?.to_owned()
            }
            "webSearch" => format!("Search {}", item["query"].as_str()?),
            "imageView" => item["path"].as_str()?.to_owned(),
            _ => return None,
        };
        let state = if !done {
            ToolState::Running
        } else if matches!(
            item["status"].as_str(),
            Some("failed" | "declined" | "cancelled")
        ) || item["success"] == false
            || item["exitCode"].as_i64().is_some_and(|n| n != 0)
        {
            ToolState::Failed
        } else {
            ToolState::Done
        };
        Some(Happened::Tool {
            id,
            title: Some(title),
            state: Some(state),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receive(c: &mut Codex, frame: Value) -> Vec<Action> {
        c.handle(Input::Frame(frame)).unwrap()
    }

    fn initialized() -> Codex {
        let mut c = Codex::default();
        let init = c.handle(Input::Start("/work".into())).unwrap();
        assert!(matches!(&init[..], [Action::Send(v)] if v["method"] == "initialize"));
        let opened = receive(&mut c, json!({"id":1,"result":{}}));
        assert!(matches!(&opened[..], [Action::Send(a), Action::Send(b)]
            if a["method"] == "initialized" && b["method"] == "thread/start"
            && b["params"]["sandbox"] == "workspace-write" && b["params"]["approvalPolicy"] == "on-request"));
        c
    }

    #[test]
    fn usage_is_for_this_turn_and_uses_last_not_cumulative_tokens() {
        let mut c = running();
        let mut event = json!({"method":"thread/tokenUsage/updated","params":{"threadId":"th",
            "turnId":"other","tokenUsage":{"last":{"totalTokens":42},"total":{"totalTokens":999},"modelContextWindow":500}}});
        assert!(receive(&mut c, event.clone()).is_empty());
        event["params"]["turnId"] = json!("t");
        assert!(
            matches!(&receive(&mut c,event)[..], [Action::Tell(Happened::Usage(u))] if (u.context,u.window)==(42,500))
        );
    }

    #[test]
    fn cached_input_is_taken_out_of_the_input_for_the_turn_and_the_session() {
        let mut c = running();
        let event = json!({"method":"thread/tokenUsage/updated","params":{"threadId":"th",
            "turnId":"t","tokenUsage":{"modelContextWindow":500,
            "last":{"totalTokens":112,"inputTokens":100,"cachedInputTokens":70,
                "outputTokens":12,"reasoningOutputTokens":4},
            "total":{"totalTokens":230,"inputTokens":200,"cachedInputTokens":150,
                "cacheWriteInputTokens":10,"outputTokens":30,"reasoningOutputTokens":9}}}});
        let out = receive(&mut c, event);
        let [Action::Tell(Happened::Usage(u))] = &out[..] else {
            panic!("the use")
        };
        assert_eq!((u.context, u.last.sent()), (112, Some(100)));
        assert_eq!((u.last.input, u.last.cache_write), (Some(30), None));
        assert_eq!(
            (u.session.input, u.session.cache_read),
            (Some(40), Some(150))
        );
        assert_eq!((u.session.output, u.session.reasoning), (Some(30), Some(9)));
    }

    #[test]
    fn compact_ack_waits_for_completion_and_rejection_is_recoverable() {
        let mut c = initialized();
        receive(
            &mut c,
            json!({"id":2,"result":{"thread":{"id":"th"},"model":"m"}}),
        );
        receive(&mut c, json!({"id":3,"result":{"data":[]}}));
        receive(&mut c, json!({"id":4,"result":{"data":[]}}));
        let ask = c.handle(Input::Prompt("/compact".into())).unwrap();
        assert!(
            matches!(&ask[..], [Action::Send(v)] if v["method"]=="thread/compact/start" && v["params"]==json!({"threadId":"th"}))
        );
        assert!(receive(&mut c, json!({"id":5,"result":{}})).is_empty());
        receive(
            &mut c,
            json!({"method":"turn/started","params":{"threadId":"th","turn":{"id":"t"}}}),
        );
        let done = receive(
            &mut c,
            json!({"method":"turn/completed","params":{"threadId":"th","turn":{"id":"t","status":"completed"}}}),
        );
        assert!(matches!(
            &done[..],
            [Action::Tell(Happened::Stopped { why: None })]
        ));
        c.handle(Input::Prompt("/compact".into())).unwrap();
        let fail = receive(&mut c, json!({"id":6,"error":{"message":"too short"}}));
        assert!(
            matches!(&fail[..],[Action::Tell(Happened::Stopped{why:Some(s)})] if s=="too short")
        );
        assert!(
            matches!(&c.handle(Input::Prompt("/compact more".into())).unwrap()[..],[Action::Send(v)] if v["method"]=="turn/start")
        );
    }

    #[test]
    fn collects_all_pages_and_enabled_skills_before_ready() {
        let mut c = initialized();
        let list = receive(
            &mut c,
            json!({"id":2,"result":{
                "thread":{"id":"th"},"model":"active","reasoningEffort":"high"
            }}),
        );
        assert!(matches!(&list[..], [Action::Send(v)] if v["method"]=="model/list"));
        let next = receive(
            &mut c,
            json!({"id":3,"result":{"data":[
            {"model":"other","isDefault":true,"supportedReasoningEfforts":[]}
        ],"nextCursor":"next"}}),
        );
        assert!(
            matches!(&next[..], [Action::Send(v)] if v["method"]=="model/list"
            && v["params"]["cursor"]=="next")
        );
        let skills = receive(
            &mut c,
            json!({"id":4,"result":{"data":[
            {"id":"display-id","model":"active","displayName":"Active",
             "supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"max"}]},
            {"model":"hidden","hidden":true}
        ],"nextCursor":null}}),
        );
        assert!(
            matches!(&skills[..], [Action::Send(v)] if v["method"]=="skills/list"
            && v["params"]["cwds"]==json!(["/work"]))
        );
        let ready = receive(
            &mut c,
            json!({"id":5,"result":{"data":[{"cwd":"/work","skills":[
                {"name":"check","path":"/work/check/SKILL.md","enabled":true,"description":"Check"},
                {"name":"compact","path":"/work/compact/SKILL.md","enabled":true},
                {"name":"disabled","path":"/work/no/SKILL.md","enabled":false}
            ]}]}}),
        );
        assert!(matches!(&ready[..], [
            Action::Tell(Happened::Catalog{commands,models}),
            Action::Tell(Happened::Effort(Some(level))),
            Action::Tell(Happened::Steering), Action::Tell(Happened::Ready)
        ] if commands.len()==2 && commands[1].name=="compact" && commands[0].name=="check" && models.len()==2
            && models[0].id=="active" && models[0].name=="Active"
            && models[0].efforts==["high","max"] && models[1].id=="other" && level=="high"));
        for text in ["/disabled", "/checker", "see /check"] {
            assert_eq!(
                c.input(text.into()),
                json!([{"type":"text","text":text,"text_elements":[]}])
            );
        }
        let ask = c.handle(Input::Prompt("/check this".into())).unwrap();
        assert!(
            matches!(&ask[..], [Action::Send(v)] if v["params"]["input"]==json!([
                {"type":"text","text":"$check this","text_elements":[]},
                {"type":"skill","name":"check","path":"/work/check/SKILL.md"}
            ]))
        );
    }

    fn with_models() -> Codex {
        let mut c = initialized();
        receive(
            &mut c,
            json!({"id":2,"result":{"thread":{"id":"th"},"model":"a"}}),
        );
        receive(
            &mut c,
            json!({"id":3,"result":{"data":[
                {"model":"a","defaultReasoningEffort":"low",
                    "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}]},
                {"model":"b","defaultReasoningEffort":"medium",
                    "supportedReasoningEfforts":[{"reasoningEffort":"medium"},{"reasoningEffort":"high"}]},
                {"model":"c","supportedReasoningEfforts":[]}
            ]}}),
        );
        let events = receive(&mut c, json!({"id":4,"result":{"data":[]}}));
        assert!(matches!(&events[..], [Action::Tell(Happened::Catalog{..}),
            Action::Tell(Happened::Effort(Some(e))),
            Action::Tell(Happened::Steering), Action::Tell(Happened::Ready)] if e=="low"));
        c
    }

    fn prompt(c: &mut Codex) -> Value {
        let actions = c.handle(Input::Prompt("hello".into())).unwrap();
        let [Action::Send(request)] = &actions[..] else {
            panic!("{actions:?}")
        };
        assert_eq!(request["method"], "turn/start");
        request["params"].clone()
    }

    #[test]
    fn live_changes_only_affect_the_next_turn_and_keep_compatible_choices() {
        let mut c = with_models();
        let first = prompt(&mut c);
        assert!(first.get("model").is_none() && first.get("effort").is_none());
        receive(&mut c, json!({"id":5,"result":{"turn":{"id":"t"}}}));
        c.handle(Input::Tune(None, Some("high".into()))).unwrap();
        c.handle(Input::Tune(Some("b".into()), None)).unwrap();
        receive(
            &mut c,
            json!({"method":"turn/completed","params":{"threadId":"th",
            "turn":{"id":"t","status":"completed"}}}),
        );
        let next = prompt(&mut c);
        assert_eq!(next["model"], "b");
        assert_eq!(next["effort"], "high");
    }

    #[test]
    fn incompatible_effort_resets_and_invalid_preferences_are_refused() {
        let mut c = with_models();
        c.handle(Input::Tune(None, Some("low".into()))).unwrap();
        let switched = c.handle(Input::Tune(Some("b".into()), None)).unwrap();
        assert!(matches!(&switched[..], [Action::Tell(Happened::Effort(Some(e)))] if e=="medium"));
        let invalid = c.handle(Input::Tune(None, Some("low".into()))).unwrap();
        assert!(matches!(
            &invalid[..],
            [Action::Tell(Happened::Refused {
                model: false,
                effort: true,
                ..
            })]
        ));
        let next = prompt(&mut c);
        assert_eq!(next["model"], "b");
        assert_eq!(next["effort"], "medium");
        receive(&mut c, json!({"id":5,"error":{"message":"quota"}}));
        let reset = c.handle(Input::Tune(Some("c".into()), None)).unwrap();
        assert!(matches!(&reset[..], [Action::Tell(Happened::Effort(None))]));
        assert!(prompt(&mut c).get("effort").is_none());
    }

    #[test]
    fn discovery_errors_do_not_prevent_chat_or_repeat_a_cursor() {
        let mut c = initialized();
        receive(
            &mut c,
            json!({"id":2,"result":{"thread":{"id":"th"},"model":"none"}}),
        );
        let page = json!({"data":[{"model":"other"},{"model":"preferred","isDefault":true}],
            "nextCursor":"loop"});
        receive(&mut c, json!({"id":3,"result":page}));
        let skills = receive(&mut c, json!({"id":4,"result":page}));
        assert!(matches!(skills.last(),Some(Action::Send(v)) if v["method"]=="skills/list"));
        let events = receive(
            &mut c,
            json!({"id":5,"error":{"message":"skills unavailable"}}),
        );
        assert!(events.iter().any(
            |a| matches!(a,Action::Tell(Happened::Catalog{models,commands})
            if models.len()==2 && models[0].id=="preferred" && commands.is_empty())
        ));
        assert!(matches!(
            &events[..],
            [
                ..,
                Action::Tell(Happened::Steering),
                Action::Tell(Happened::Ready)
            ]
        ));
        assert_eq!(prompt(&mut c)["threadId"], "th");
    }

    #[test]
    fn a_start_error_does_not_erase_a_newer_choice_or_forget_it_on_quota() {
        let mut c = with_models();
        c.handle(Input::Tune(Some("b".into()), Some("high".into())))
            .unwrap();
        prompt(&mut c);
        c.handle(Input::Tune(Some("a".into()), None)).unwrap();
        let late = receive(
            &mut c,
            json!({"id":5,"error":{"message":"invalid reasoning effort for model b"}}),
        );
        assert!(matches!(
            &late[..],
            [Action::Tell(Happened::Stopped { why: Some(_) })]
        ));
        let params = prompt(&mut c);
        assert_eq!(params["model"], "a");
        assert_eq!(params["effort"], "high");
        let quota = receive(
            &mut c,
            json!({"id":6,"error":{"message":"model quota exceeded"}}),
        );
        assert!(matches!(
            &quota[..],
            [Action::Tell(Happened::Stopped { why: Some(_) })]
        ));
        assert_eq!(prompt(&mut c)["model"], "a");
    }

    #[test]
    fn refused_turn_settings_are_not_sent_again() {
        let mut c = with_models();
        c.handle(Input::Tune(Some("b".into()), Some("high".into())))
            .unwrap();
        prompt(&mut c);
        let rejected = receive(
            &mut c,
            json!({"id":5,"error":{"code":-32602,
            "message":"unsupported reasoning effort for model b"}}),
        );
        assert!(
            matches!(rejected.first(),Some(Action::Tell(Happened::Refused{
            model:false,effort:true,why})) if why.contains("unsupported"))
        );
        let params = prompt(&mut c);
        assert_eq!(params["model"], "b");
        assert!(params.get("effort").is_none());
        receive(&mut c, json!({"id":6,"result":{"turn":{"id":"t"}}}));
        let failed = receive(
            &mut c,
            json!({"method":"turn/completed","params":{
            "threadId":"th","turn":{"id":"t","status":"failed","error":{
                "codexErrorInfo":"modelNotFound","message":"No such deployment"}}}}),
        );
        assert!(matches!(
            failed.first(),
            Some(Action::Tell(Happened::Refused {
                model: true,
                effort: false,
                ..
            }))
        ));
        assert!(prompt(&mut c).get("model").is_none());
    }

    #[test]
    fn unsupported_discovery_is_nonfatal_and_unknown_models_are_not_sent() {
        let mut c = initialized();
        receive(
            &mut c,
            json!({"id":2,"result":{"thread":{"id":"th"},"model":"a"}}),
        );
        let failed = receive(&mut c, json!({"id":3,"error":{"message":"not available"}}));
        assert!(matches!(&failed[..],[Action::Tell(Happened::Refused{
            model:false,effort:false,why}), Action::Send(v)]
            if why.contains("not available") && v["method"]=="skills/list"));
        let ready = receive(&mut c, json!({"id":4,"result":{"data":[]}}));
        assert!(matches!(
            &ready[..],
            [
                ..,
                Action::Tell(Happened::Steering),
                Action::Tell(Happened::Ready)
            ]
        ));
        let refused = c.handle(Input::Tune(Some("missing".into()), None)).unwrap();
        assert!(matches!(
            &refused[..],
            [Action::Tell(Happened::Refused {
                model: true,
                effort: false,
                ..
            })]
        ));
        assert!(prompt(&mut c).get("model").is_none());
    }

    fn starting() -> Codex {
        let mut c = initialized();
        let ready = receive(&mut c, json!({"id":2,"result":{"thread":{"id":"th"}}}));
        assert!(matches!(
            &ready[..],
            [
                Action::Tell(Happened::Steering),
                Action::Tell(Happened::Ready)
            ]
        ));
        let ask = c.handle(Input::Prompt("hello".into())).unwrap();
        assert!(
            matches!(&ask[..], [Action::Send(v)] if v["params"]["input"][0]["text"] == "hello")
        );
        c
    }

    fn running() -> Codex {
        let mut c = starting();
        receive(&mut c, json!({"id":3,"result":{"turn":{"id":"t"}}}));
        c
    }

    fn steer(c: &mut Codex) -> Vec<Action> {
        c.handle(Input::Steer("more".into())).unwrap()
    }

    #[test]
    fn steering_waits_for_either_turn_id_and_sends_once() {
        for notification_first in [true, false] {
            let mut c = starting();
            assert!(steer(&mut c).is_empty());
            let started =
                json!({"method":"turn/started","params":{"threadId":"th","turn":{"id":"t"}}});
            let result = json!({"id":3,"result":{"turn":{"id":"t"}}});
            let (first, second) = if notification_first {
                (started, result)
            } else {
                (result, started)
            };
            assert!(
                matches!(&receive(&mut c, first)[..], [Action::Send(v)] if *v == json!({
                    "method":"turn/steer","id":4,"params":{
                        "threadId":"th","expectedTurnId":"t",
                        "input":[{"type":"text","text":"more","text_elements":[]}]
                    }
                }))
            );
            assert!(receive(&mut c, second).is_empty());
            let ack = json!({"id":4,"result":{"turnId":"t"}});
            assert!(matches!(
                &receive(&mut c, ack.clone())[..],
                [Action::Tell(Happened::Steered(true))]
            ));
            assert!(receive(&mut c, ack).is_empty());
        }
    }

    #[test]
    fn steering_without_a_turn_is_rejected() {
        assert!(matches!(
            &steer(&mut Codex::default())[..],
            [Action::Tell(Happened::Steered(false))]
        ));
    }

    #[test]
    fn file_approval_needs_the_whole_patch_and_is_cancelled_on_stop() {
        let mut c = running();
        let request = json!({"id":"f", "method":"item/fileChange/requestApproval",
            "params":{"threadId":"th","turnId":"t","itemId":"patch"}});
        assert!(matches!(&receive(&mut c,request.clone())[..],
            [Action::Send(v)] if v["result"]["decision"]=="decline"));
        let item = json!({"method":"item/started","params":{"threadId":"th","turnId":"t",
            "item":{"type":"fileChange","id":"patch","changes":[{"path":"a.rs","diff":"+hello"}]}}});
        assert!(matches!(
            &receive(&mut c, item)[..],
            [Action::Tell(Happened::Tool {
                state: Some(ToolState::Running),
                ..
            })]
        ));
        assert!(matches!(&receive(&mut c,request)[..],
            [Action::Tell(Happened::Asked(a))] if a.title.contains("+hello")));
        let cancel = c.handle(Input::Cancel).unwrap();
        assert!(
            matches!(&cancel[..], [Action::Send(reply),Action::Send(stop)]
            if reply["result"]["decision"]=="decline" && stop["method"]=="turn/interrupt")
        );
    }

    #[test]
    fn streams_the_current_turn_once_and_keeps_the_thread() {
        let mut c = running();
        let mut delta = json!({"method":"item/agentMessage/delta","params":{"threadId":"th","turnId":"old","itemId":"a","delta":"hi"}});
        assert!(receive(&mut c, delta.clone()).is_empty());
        delta["params"]["turnId"] = json!("t");
        assert!(
            matches!(&receive(&mut c, delta)[..], [Action::Tell(Happened::Said{text,..})] if text == "hi")
        );
        let done = json!({"method":"item/completed","params":{"threadId":"th","turnId":"t","item":{"id":"a","type":"agentMessage","text":"hi"}}});
        assert!(receive(&mut c, done).is_empty());
        let stop = json!({"method":"turn/completed","params":{"threadId":"th","turn":{"id":"t","status":"failed","error":{"message":"quota"}}}});
        assert!(
            matches!(&receive(&mut c, stop)[..], [Action::Tell(Happened::Stopped{why:Some(s)})] if s=="quota")
        );
        assert!(
            matches!(&c.handle(Input::Prompt("more".into())).unwrap()[..], [Action::Send(v)] if v["params"]["threadId"] == "th")
        );
    }

    #[test]
    fn only_an_outstanding_visible_command_can_be_accepted_once() {
        let mut c = running();
        let request = json!({"method":"item/commandExecution/requestApproval","id":"s","params":{"threadId":"th","turnId":"t","itemId":"x","command":"ls","cwd":"/work"}});
        let ask = receive(&mut c, request.clone());
        let [Action::Tell(Happened::Asked(a))] = &ask[..] else {
            panic!()
        };
        assert!(a.title.contains("ls") && a.title.contains("/work"));
        let answer = || Input::Answer(a.id, "accept".into());
        assert!(
            matches!(&c.handle(answer()).unwrap()[..], [Action::Send(v)] if v["id"]=="s" && v["result"]["decision"]=="accept")
        );
        assert!(c.handle(answer()).unwrap().is_empty());
        let next = receive(&mut c, request);
        let [Action::Tell(Happened::Asked(b))] = &next[..] else {
            panic!()
        };
        assert_ne!(a.id, b.id);
        let withdrawn = receive(
            &mut c,
            json!({"method":"serverRequest/resolved","params":{"threadId":"th","requestId":"s"}}),
        );
        assert!(matches!(&withdrawn[..],[Action::Tell(Happened::Withdrawn(id))] if *id == b.id));
        assert!(
            c.handle(Input::Answer(b.id, "accept".into()))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn interrupt_waits_for_the_turn_id_and_refuses_late_approvals() {
        let mut c = starting();
        assert!(c.handle(Input::Cancel).unwrap().is_empty());
        let cancel = receive(&mut c, json!({"id":3,"result":{"turn":{"id":"t"}}}));
        assert!(
            matches!(&cancel[..], [Action::Send(v)] if v["method"]=="turn/interrupt" && v["params"]["turnId"]=="t")
        );
        let late = receive(
            &mut c,
            json!({"method":"item/permissions/requestApproval","id":7,"params":{"threadId":"th","turnId":"t","itemId":"i","permissions":{"network":{"enabled":true}}}}),
        );
        assert!(matches!(&late[..], [Action::Send(v)] if v["result"]["permissions"]==json!({})));
    }
}
