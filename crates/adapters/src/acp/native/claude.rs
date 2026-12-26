//! Claude Code's bidirectional stream-json protocol. A single CLI process owns the
//! conversation. Only a user answer may allow an outstanding tool request.
use super::{Action, Input, Protocol};
use pr00fview_core::domain::session::{Ask, Choice, Happened, MAX_ASKS, ToolState};
use serde_json::{Value, json};
use std::collections::HashMap;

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

#[derive(Default)]
pub(super) struct Claude {
    active: bool,
    cancelling: bool,
    message: String,
    streamed: usize,
    said: bool,
    next: u64,
    pending: HashMap<u64, (String, Value)>,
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
        if !self.active || self.cancelling || !input.is_object() || self.pending.len() >= MAX_ASKS {
            return Ok(permission(id, None));
        }
        // Show exactly the input sent back on approval. No suggested persistent rules.
        let title = format!("{name}\n{input}");
        self.next += 1;
        self.pending.insert(self.next, (id.into(), input.clone()));
        Ok(Action::Tell(Happened::Asked(Ask {
            id: self.next,
            title,
            choices: vec![
                Choice {
                    id: "allow".into(),
                    name: "Allow once".into(),
                    allows: true,
                },
                Choice {
                    id: "deny".into(),
                    name: "Deny".into(),
                    allows: false,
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
            _ => {}
        }
    }

    fn message(&mut self, frame: &Value, out: &mut Vec<Action>) {
        let message = &frame["message"];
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
                    block["name"].as_str().map(String::from),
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
                if response["subtype"] != "success" {
                    return Err(response["error"]
                        .as_str()
                        .unwrap_or("Claude control request failed")
                        .into());
                }
                if response["request_id"] == "init" && !self.active {
                    out.push(Action::Tell(Happened::Ready));
                }
            }
            Some("control_request") => out.push(self.request(&frame)?),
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
            Some("stream_event") if self.active => self.stream(&frame["event"], out),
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
                self.pending.clear();
                out.push(Action::Tell(Happened::Stopped { why }));
            }
            None => return Err("Invalid Claude stream-json message".into()),
            _ => {}
        }
        Ok(())
    }
}

impl Protocol for Claude {
    fn handle(&mut self, input: Input) -> Result<Vec<Action>, String> {
        let mut out = vec![];
        match input {
            Input::Start(_) => out.push(control("init", "initialize")),
            Input::Prompt(text) => {
                self.active = true;
                self.cancelling = false;
                self.said = false;
                self.message.clear();
                self.streamed = 0;
                out.push(Action::Send(json!({
                    "type":"user","session_id":"","parent_tool_use_id":null,
                    "message":{"role":"user","content":text}
                })));
            }
            Input::Cancel if self.active && !self.cancelling => {
                self.cancelling = true;
                for (_, (id, _)) in self.pending.drain() {
                    out.push(permission(&id, None));
                }
                out.push(control("stop", "interrupt"));
            }
            Input::Cancel => {}
            Input::Answer(ask, choice) => {
                if let Some((id, input)) = self.pending.remove(&ask) {
                    out.push(permission(&id, (choice == "allow").then_some(input)));
                }
            }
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
        assert!(matches!(ready.as_slice(), [Action::Tell(Happened::Ready)]));
        let user = session.handle(Input::Prompt("hello".into())).unwrap();
        assert_eq!(sent(&user[0])["message"]["content"], "hello");
        session
    }

    fn ask() -> Input {
        Input::Frame(json!({"type":"control_request","request_id":"r",
            "request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"pwd"}}}))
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
            matches!(actions.as_slice(),[Action::Tell(Happened::Said {text,..}), Action::Tell(Happened::Stopped {why:None})] if text=="second")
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
            matches!(result.as_slice(), [Action::Tell(Happened::Stopped {why:Some(why)})] if why=="no access")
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
}
