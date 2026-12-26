//! Declaring commands, queueing the approved ones and stopping them. Nothing here approves:
//! the approval is a window's message, which the service cannot tell from that of another
//! program of the user.
use super::{Env, Error, ask, done};
use crate::terminal::wire::decode_entries;
use pr00fview_core::{domain::commands::Kind, ports::terminal::CommandEntry};
use serde_json::{Value, json};
use std::path::Path;

fn command(env: &Env, mut question: Value) -> Result<Value, Error> {
    let question = |from| {
        question["from"] = json!(from);
        question
    };
    let (_, answer) = ask(env, question, "command")?;
    done(&answer)?;
    Ok(answer)
}

fn id(answer: &Value) -> Result<u64, Error> {
    answer["id"].as_u64().ok_or(Error::Unsupported)
}

/// Declares what `label` is in `folder`; it runs only once the user approved it.
pub fn declare(
    env: &Env,
    folder: &Path,
    label: &str,
    line: &str,
    overrides: bool,
    kind: Option<Kind>,
) -> Result<u64, Error> {
    let question = json!({
        "do": "command", "what": "declare", "folder": folder.to_string_lossy(),
        "label": label, "command": line, "overrides": overrides,
        "kind": kind.map(Kind::name),
    });
    id(&command(env, question)?)
}

/// Queues the approved command of `label` in `folder`.
pub fn run_command(env: &Env, folder: &Path, label: &str) -> Result<u64, Error> {
    let question = json!({
        "do": "command", "what": "run", "folder": folder.to_string_lossy(), "label": label,
    });
    id(&command(env, question)?)
}

/// Stops a command this terminal, or one of its workers, asked for.
pub fn stop_command(env: &Env, id: u64) -> Result<(), Error> {
    command(env, json!({"do": "command", "what": "stop", "id": id})).map(drop)
}

/// Every declared command and what it is doing.
pub fn listed(env: &Env) -> Result<Vec<CommandEntry>, Error> {
    let answer = command(env, json!({"do": "command", "what": "list"}))?;
    Ok(decode_entries(&answer["entries"]))
}
