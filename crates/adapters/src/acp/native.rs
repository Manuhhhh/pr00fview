//! Native CLIs exchange newline-delimited JSON. Only this layer owns the pipes.
//! Each protocol translates frames and user orders into writes and conversation events.
pub(crate) mod claude;
mod codex;
mod pi;

use super::{Order, Tell};
use pr00fview_core::domain::{
    agent::Agent,
    session::{Happened, Slash},
};
use serde_json::Value;
use smol::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    stream::StreamExt,
};
use std::{path::PathBuf, time::Duration};

// Native compaction is an RPC, absent from skill and extension lists.
fn compact_command() -> Slash {
    Slash {
        name: "compact".into(),
        about: "Compact the conversation context".into(),
    }
}

pub(super) enum Input {
    Start(PathBuf),
    Prompt(String),
    /// More for the turn under way.
    Steer(String),
    Answer(u64, String),
    Cancel,
    Mode(String),
    Reply(u64, Vec<String>),
    Tune(Option<String>, Option<String>),
    Background,
    /// Forget everything from a checkpoint on.
    Rewind(String),
    /// The checkpoint of the next prompt of a continued conversation.
    Seed(String),
    Frame(Value),
}

#[derive(Debug)]
pub(super) enum Action {
    Send(Value),
    Tell(Happened),
}

pub(super) trait Protocol: Send {
    fn handle(&mut self, input: Input) -> Result<Vec<Action>, String>;
    /// Provider-owned session to remember once the user sends a prompt.
    fn session(&self) -> Option<&str> {
        None
    }
    /// Whether it takes [`Input::Steer`].
    fn steers(&self) -> bool {
        false
    }
}

/// `chosen`: what is added to the arguments of this start.
pub(super) fn provider(
    agent: Agent,
    chosen: &[String],
    resume: Option<&str>,
) -> (&'static [&'static str], Option<Box<dyn Protocol>>) {
    match agent {
        Agent::Codex => (codex::ARGS, Some(Box::new(codex::Codex::new(resume)))),
        Agent::ClaudeCode => (claude::ARGS, Some(Box::new(claude::Claude::new(chosen)))),
        Agent::Pi => (pi::ARGS, Some(Box::new(pi::Pi::new(resume)))),
        Agent::OpenCode | Agent::Antigravity => (&["acp"], None),
    }
}

/// Text blocks in Codex user inputs and Pi messages. Never submit history as input.
fn history_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.into();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect()
}

pub(super) async fn talk(
    mut protocol: Box<dyn Protocol>,
    mut writer: impl AsyncWrite + Unpin,
    reader: impl AsyncRead + Unpin,
    cwd: PathBuf,
    orders: smol::channel::Receiver<Order>,
    tell: Tell,
) -> Result<(), String> {
    // Keep the line stream across orders, even when only part of a frame has arrived.
    let mut lines = BufReader::new(reader).lines();
    let mut input = Input::Start(cwd);
    let mut deadline = Some(smol::Timer::after(Duration::from_secs(60)));
    loop {
        if matches!(input, Input::Cancel) {
            deadline = Some(smol::Timer::after(Duration::from_secs(15)));
        }
        if matches!(input, Input::Prompt(_))
            && let Some(id) = protocol.session()
        {
            tell(Happened::Session(id.into()));
        }
        for action in protocol.handle(input)? {
            match action {
                Action::Tell(event) => {
                    if matches!(event, Happened::Ready | Happened::Stopped { .. }) {
                        deadline = None;
                    }
                    tell(event);
                }
                Action::Send(value) => {
                    let mut bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
                    bytes.push(b'\n');
                    writer.write_all(&bytes).await.map_err(|e| e.to_string())?;
                    writer.flush().await.map_err(|e| e.to_string())?;
                }
            }
        }
        let order = async {
            Ok(match orders.recv().await {
                Ok(Order::Prompt(text)) => Some(Input::Prompt(text)),
                Ok(Order::Steer(text)) => Some(Input::Steer(text)),
                Ok(Order::Answer(id, choice)) => Some(Input::Answer(id, choice)),
                Ok(Order::Cancel) => Some(Input::Cancel),
                Ok(Order::Mode(mode)) => Some(Input::Mode(mode)),
                Ok(Order::Reply(id, answers)) => Some(Input::Reply(id, answers)),
                Ok(Order::Tune(model, effort)) => Some(Input::Tune(model, effort)),
                Ok(Order::Background) => Some(Input::Background),
                Ok(Order::Rewind(point)) => Some(Input::Rewind(point)),
                Ok(Order::Seed(point)) => Some(Input::Seed(point)),
                Err(_) => None,
            })
        };
        let frame = async {
            loop {
                let Some(line) = lines.next().await else {
                    // Output and the process watcher preserve stderr and the exit status.
                    return smol::future::pending().await;
                };
                let line = line.map_err(|e| e.to_string())?;
                if !line.trim().is_empty() {
                    let value: Value = serde_json::from_str(&line)
                        .map_err(|e| format!("Invalid agent JSON: {e}"))?;
                    if !value.is_object() {
                        return Err("Expected a JSON object from the agent".to_owned());
                    }
                    return Ok(Some(Input::Frame(value)));
                }
            }
        };
        let timeout = async {
            if let Some(timer) = &mut deadline {
                timer.await;
                return Err("The agent did not acknowledge startup or cancellation".to_owned());
            }
            smol::future::pending().await
        };
        let Some(next) = smol::future::or(timeout, smol::future::or(order, frame)).await? else {
            return Ok(());
        };
        input = next;
    }
}
