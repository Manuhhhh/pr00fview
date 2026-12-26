//! Pi's JSONL RPC. A prompt response acknowledges the command. Only agent_settled
//! covers a whole run, including automatic retries, compaction and follow-ups.
use super::{Action, Input, Protocol};
use pr00fview_core::domain::session::{Ask, Choice, Happened, MAX_ASKS, ToolState};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const ARGS: &[&str] = &["--mode", "rpc", "--no-session"];

#[derive(Default)]
pub(super) struct Pi {
    turn: u64,
    prompt_id: String,
    running: bool,
    aborting: bool,
    message: u64,
    streamed: usize,
    failure: Option<String>,
    next_ask: u64,
    pending: BTreeMap<u64, String>,
}

fn cancelled(id: &str) -> Action {
    Action::Send(json!({"type":"extension_ui_response","id":id,"cancelled":true}))
}

impl Pi {
    fn finish(&mut self, why: Option<String>, out: &mut Vec<Action>) {
        self.running = false;
        self.aborting = false;
        self.pending.clear();
        out.push(Action::Tell(Happened::Stopped { why }));
    }

    fn response(&mut self, frame: &Value, out: &mut Vec<Action>) -> Result<(), String> {
        let success = frame["success"] == true;
        let error = || {
            frame["error"]
                .as_str()
                .unwrap_or("Pi RPC command failed")
                .to_owned()
        };
        match frame["command"].as_str() {
            Some("get_state") if self.turn == 0 && frame["id"] == "init" => {
                if !success {
                    return Err(error());
                }
                out.push(Action::Tell(Happened::Ready));
            }
            Some("prompt") if self.running && !self.aborting && frame["id"] == self.prompt_id => {
                if !success {
                    self.finish(Some(error()), out);
                } else if frame["data"]["disposition"] == "handled" {
                    // An extension consumed the prompt and no run was started.
                    self.finish(None, out);
                }
            }
            Some("abort") if self.aborting && frame["id"] == format!("abort-{}", self.turn) => {
                // Unlike a prompt response, an abort response waits for idle.
                if !success {
                    return Err(error());
                }
                self.finish(Some("Cancelled".into()), out);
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
            _ if !self.running || self.aborting => {}
            Some("message_update") if update["type"] == "text_delta" => {
                self.say(
                    update["delta"]
                        .as_str()
                        .ok_or("Pi text delta missing text")?,
                    out,
                );
            }
            Some("message_end") if message["role"] == "assistant" => {
                // Pi repeats the final text in the message. Some responses have no deltas.
                let text: String = message["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|block| block["type"] == "text")
                    .filter_map(|block| block["text"].as_str())
                    .collect();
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
    fn handle(&mut self, input: Input) -> Result<Vec<Action>, String> {
        let mut out = Vec::new();
        match input {
            Input::Start(_) => out.push(Action::Send(json!({"id":"init","type":"get_state"}))),
            Input::Prompt(text) => {
                self.turn += 1;
                self.prompt_id = self.turn.to_string();
                self.running = true;
                self.message += 1;
                self.streamed = 0;
                self.failure = None;
                out.push(Action::Send(
                    json!({"id":self.prompt_id,"type":"prompt","message":text}),
                ));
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
            Input::Cancel => {}
            Input::Steer(_)
            | Input::Mode(_)
            | Input::Reply(..)
            | Input::Tune(..)
            | Input::Background => {}
            Input::Frame(frame) => self.event(&frame, &mut out)?,
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(pi: &mut Pi, frame: Value) -> Vec<Action> {
        pi.handle(Input::Frame(frame)).unwrap()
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
                [Action::Tell(Happened::Stopped { why: None })]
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
            matches!(end.as_slice(), [Action::Tell(Happened::Stopped {why: Some(s)})] if s=="offline")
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
            [Action::Tell(Happened::Stopped { why: Some(_) })]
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
            matches!(err.as_slice(),[Action::Tell(Happened::Stopped{why:Some(why)})] if why=="No model")
        );
        pi.handle(Input::Prompt("/custom".into())).unwrap();
        let handled = frame(
            &mut pi,
            json!({"type":"response","command":"prompt","id":"2","success":true,"data":{"disposition":"handled"}}),
        );
        assert!(matches!(
            handled.as_slice(),
            [Action::Tell(Happened::Stopped { why: None })]
        ));
    }
}
