//! Codex app-server v2 over stdio. Server request IDs belong to Codex and can
//! be strings. Only a fresh local permission ID ever crosses the UI boundary.
use super::{Action, Input, Protocol};
use pr00fview_core::domain::session::{Ask, Choice, Happened, MAX_ASKS, ToolState};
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
    // Client requests are serial: initialize, thread/start, then one turn at a time.
    request: u64,
    next_ask: u64,
    turn: Option<Turn>,
}

#[derive(Default)]
struct Turn {
    id: String,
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

impl Approval {
    fn reply(self, allow: bool) -> Action {
        let result = match self.permissions {
            Some(p) => json!({"permissions":if allow { p } else { json!({}) },"scope":"turn"}),
            None => json!({"decision":if allow { "accept" } else { "decline" }}),
        };
        Action::Send(json!({"id":self.id,"result":result}))
    }
}

impl Protocol for Codex {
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
                if self.thread.is_empty() || self.turn.is_some() {
                    return Err("Codex is not ready for a new turn".into());
                }
                self.turn = Some(Turn::default());
                Ok(vec![self.call(
                    "turn/start",
                    json!({
                        "threadId": self.thread,
                        "input":[{"type":"text","text":text,"text_elements":[]}]
                    }),
                )])
            }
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
            Input::Steer(_)
            | Input::Mode(_)
            | Input::Reply(..)
            | Input::Tune(..)
            | Input::Background => Ok(Vec::new()),
            Input::Frame(v) => self.frame(v),
        }
    }
}

impl Codex {
    fn call(&mut self, method: &str, params: Value) -> Action {
        self.request += 1;
        Action::Send(json!({"id":self.request,"method":method,"params":params}))
    }

    fn interrupt(&mut self) -> Action {
        let id = &self.turn.as_ref().expect("active turn").id;
        self.call(
            "turn/interrupt",
            json!({"threadId":self.thread,"turnId":id}),
        )
    }

    fn response(&mut self, v: Value) -> Result<Vec<Action>, String> {
        if v["id"] != self.request {
            return Ok(vec![]);
        }
        if !v["error"].is_null() {
            let why = v["error"]["message"]
                .as_str()
                .unwrap_or("Codex request failed")
                .to_owned();
            if self.turn.as_ref().is_some_and(|t| t.id.is_empty()) {
                self.turn = None;
                return Ok(vec![Action::Tell(Happened::Stopped { why: Some(why) })]);
            }
            return Err(why);
        }
        let result = v.get("result").ok_or("Missing Codex response")?;
        match self.request {
            1 => {
                let options = json!({
                    "cwd": self.cwd,
                    "approvalPolicy": "on-request",
                    "approvalsReviewer": "user",
                    "sandbox": "workspace-write",
                    "ephemeral": true
                });
                Ok(vec![
                    Action::Send(json!({"method":"initialized","params":{}})),
                    self.call("thread/start", options),
                ])
            }
            2 => {
                self.thread = identifier(&result["thread"])?.to_owned();
                Ok(vec![Action::Tell(Happened::Ready)])
            }
            _ => {
                if let Some(turn) = self.turn.as_mut()
                    && turn.id.is_empty()
                {
                    turn.id = identifier(&result["turn"])?.to_owned();
                    if turn.cancelling {
                        return Ok(vec![self.interrupt()]);
                    }
                }
                Ok(vec![])
            }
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
        if method == "turn/started" && turn.id.is_empty() {
            turn.id = identifier(&p["turn"])?.to_owned();
            if turn.cancelling {
                return Ok(vec![self.interrupt()]);
            }
        }
        if method == "turn/completed" && !turn.id.is_empty() && p["turn"]["id"] == turn.id {
            self.turn = None;
            let why = match p["turn"]["status"].as_str() {
                Some("completed") => None,
                Some("interrupted") => Some("Cancelled".into()),
                _ => Some(
                    p["turn"]["error"]["message"]
                        .as_str()
                        .unwrap_or("Codex turn failed")
                        .into(),
                ),
            };
            return Ok(vec![Action::Tell(Happened::Stopped { why })]);
        }
        if turn.id.is_empty() || p["turnId"] != turn.id {
            return Ok(vec![]);
        }
        Ok(turn.item(method, p).map(Action::Tell).into_iter().collect())
    }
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
        let item = &p["item"];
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

    fn starting() -> Codex {
        let mut c = Codex::default();
        let init = c.handle(Input::Start("/work".into())).unwrap();
        assert!(matches!(&init[..], [Action::Send(v)] if v["method"] == "initialize"));
        let opened = receive(&mut c, json!({"id":1,"result":{}}));
        assert!(matches!(&opened[..], [Action::Send(a), Action::Send(b)]
            if a["method"] == "initialized" && b["method"] == "thread/start"
            && b["params"]["sandbox"] == "workspace-write" && b["params"]["approvalPolicy"] == "on-request"));
        let ready = receive(&mut c, json!({"id":2,"result":{"thread":{"id":"th"}}}));
        assert!(matches!(&ready[..], [Action::Tell(Happened::Ready)]));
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
