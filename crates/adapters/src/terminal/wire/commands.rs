//! The declared commands on the wire.
use pr00fview_core::{
    domain::commands::{Declaration, Kind, Limit, Outcome},
    ports::terminal::{CommandAction, CommandEntry, Progress},
};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

fn text(path: &Path) -> std::borrow::Cow<'_, str> {
    path.to_string_lossy()
}

fn millis(value: &Value) -> Option<Duration> {
    value.as_u64().map(Duration::from_millis)
}

fn as_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn outcome_value(outcome: Outcome) -> Value {
    match outcome {
        Outcome::Passed(took) => json!(["passed", as_millis(took)]),
        Outcome::Failed(code, took) => json!(["failed", as_millis(took), code]),
        Outcome::Stopped(took) => json!(["stopped", as_millis(took)]),
    }
}

fn read_outcome(value: &Value) -> Option<Outcome> {
    let took = millis(&value[1])?;
    Some(match value[0].as_str()? {
        "passed" => Outcome::Passed(took),
        "failed" => Outcome::Failed(value[2].as_i64().and_then(|c| c.try_into().ok()), took),
        "stopped" => Outcome::Stopped(took),
        _ => return None,
    })
}

/// The category written in `value`; one from before there were any has that of its label.
pub(crate) fn read_kind(value: &Value, label: &str) -> Kind {
    value.as_str().map_or_else(|| Kind::of(label), Kind::of)
}

// Older readers require a string in "command". They must never mistake a
// reusable base for an approved shell line, including when loading grants.
pub(crate) fn line_value(command: &str, allow_args: bool) -> Value {
    if allow_args {
        json!({"base": command})
    } else {
        json!(command)
    }
}

pub(crate) fn read_line(value: &Value) -> Option<(String, bool)> {
    if let Some(line) = value.as_str() {
        return Some((line.into(), false));
    }
    let base = value["base"].as_str()?;
    pr00fview_core::domain::commands::accepts_args(base).then(|| (base.into(), true))
}

/// Also how a declaration is stored.
pub(crate) fn declaration_value(d: &Declaration) -> Value {
    json!({
        "id": d.id, "folder": text(&d.folder), "label": d.label, "command": line_value(&d.command, d.allow_args), "args": d.args,
        "overrides": d.overrides, "kind": d.kind.name(), "approved": d.approved,
        "longest": d.longest.map(as_millis), "last": d.last.map(outcome_value),
    })
}

pub(crate) fn read_declaration(value: &Value) -> Option<Declaration> {
    let (command, allow_args) = read_line(&value["command"])?;
    let args = match value.get("args") {
        None if !allow_args => Vec::new(),
        _ => read_args(value)?,
    };
    if (!allow_args && !args.is_empty()) || !pr00fview_core::domain::commands::valid_args(&args) {
        return None;
    }
    Some(Declaration {
        id: value["id"].as_u64()?,
        folder: value["folder"].as_str()?.into(),
        label: value["label"].as_str()?.into(),
        command,
        allow_args,
        args,
        overrides: value["overrides"].as_bool()?,
        kind: read_kind(&value["kind"], value["label"].as_str()?),
        approved: value["approved"].as_bool()?,
        longest: millis(&value["longest"]),
        last: read_outcome(&value["last"]),
    })
}

pub(crate) fn read_args(value: &Value) -> Option<Vec<String>> {
    value["args"]
        .as_array()?
        .iter()
        .map(|arg| Some(arg.as_str()?.to_owned()))
        .collect()
}

fn entry_value(entry: &CommandEntry) -> Value {
    let run = entry.run.map(|run| {
        json!({
            "running": run.running, "elapsed": as_millis(run.elapsed),
            "cpu": run.cpu.map(as_millis), "overdue": run.overdue,
        })
    });
    json!({
        "declaration": declaration_value(&entry.declaration), "run": run,
        "log": entry.log.as_deref().map(text), "tabs": entry.tabs,
    })
}

fn read_entry(value: &Value) -> Option<CommandEntry> {
    let run = &value["run"];
    let progress = || {
        Some(Progress {
            running: run["running"].as_bool()?,
            elapsed: millis(&run["elapsed"])?,
            cpu: millis(&run["cpu"]),
            overdue: run["overdue"].as_bool()?,
        })
    };
    Some(CommandEntry {
        declaration: read_declaration(&value["declaration"])?,
        run: progress(),
        log: value["log"].as_str().map(Into::into),
        tabs: value["tabs"]
            .as_array()
            .map(|tabs| tabs.iter().filter_map(Value::as_u64).collect()),
    })
}

pub(crate) fn encode_entries(is: &str, entries: &[CommandEntry], limit: Limit) -> Value {
    let entries: Vec<Value> = entries.iter().map(entry_value).collect();
    json!({
        "is": is, "entries": entries,
        "margin": limit.margin, "floor": limit.floor.as_secs(),
    })
}

pub(crate) fn decode_entries(value: &Value) -> Vec<CommandEntry> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(read_entry)
        .collect()
}

pub(super) fn decode_limit(value: &Value) -> Limit {
    let usual = Limit::default();
    Limit {
        margin: value["margin"]
            .as_u64()
            .and_then(|m| m.try_into().ok())
            .unwrap_or(usual.margin),
        floor: value["floor"]
            .as_u64()
            .map_or(usual.floor, Duration::from_secs),
    }
}

pub(super) fn encode_action(action: &CommandAction) -> Option<Value> {
    Some(match action {
        CommandAction::ApproveOnce {
            id,
            folder,
            command,
        } => json!({
            "do": "queue", "what": "approve_once", "id": id, "folder": folder.to_str()?, "command": command,
        }),
        CommandAction::ApproveWithArgs {
            folder,
            label,
            command,
            kind,
            overrides,
        }
        | CommandAction::Approve {
            folder,
            label,
            command,
            overrides,
            kind,
        } => json!({
            "do": "queue", "what": if matches!(action, CommandAction::ApproveWithArgs {..}) { "approve_args" } else { "approve" }, "folder": folder.to_str()?, "label": label,
            "command": command, "overrides": overrides, "kind": kind.name(),
        }),
        CommandAction::AddWithArgs {
            folder,
            label,
            command,
            kind,
        }
        | CommandAction::Add {
            folder,
            label,
            command,
            kind,
        } => json!({
            "do": "queue", "what": if matches!(action, CommandAction::AddWithArgs {..}) { "add_args" } else { "add" }, "folder": folder.to_str()?, "label": label,
            "command": command, "kind": kind.name(),
        }),
        CommandAction::RunWithArgs {
            folder,
            label,
            command,
            args,
        } => json!({
            "do":"queue", "what":"run_args", "folder":folder.to_str()?, "label":label,
            "command":command, "args":args,
        }),
        CommandAction::Run { folder, label } => {
            json!({"do": "queue", "what": "run", "folder": folder.to_str()?, "label": label})
        }
        CommandAction::Stop(id) => json!({"do": "queue", "what": "stop", "id": id}),
        CommandAction::Remove(id) => json!({"do": "queue", "what": "remove", "id": id}),
        CommandAction::Yolo(on) => json!({"do": "queue", "what": "yolo", "on": on}),
        CommandAction::AcceptEdits(on) => json!({"do": "queue", "what": "edits", "on": on}),
        CommandAction::Limit(limit) => json!({
            "do": "queue", "what": "limit",
            "margin": limit.margin, "floor": limit.floor.as_secs(),
        }),
    })
}

pub(super) fn decode_action(value: &Value) -> Option<CommandAction> {
    let folder = || Some(value["folder"].as_str()?.into());
    let label = || Some(value["label"].as_str()?.into());
    Some(match value["what"].as_str()? {
        "approve_once" => CommandAction::ApproveOnce {
            id: value["id"].as_u64()?,
            folder: folder()?,
            command: value["command"].as_str()?.into(),
        },
        "approve_args" => CommandAction::ApproveWithArgs {
            folder: folder()?,
            label: label()?,
            command: value["command"].as_str()?.into(),
            overrides: value["overrides"].as_bool()?,
            kind: read_kind(&value["kind"], value["label"].as_str()?),
        },
        "approve" => CommandAction::Approve {
            folder: folder()?,
            label: label()?,
            command: value["command"].as_str()?.into(),
            overrides: value["overrides"].as_bool()?,
            kind: read_kind(&value["kind"], value["label"].as_str()?),
        },
        "add_args" => CommandAction::AddWithArgs {
            folder: folder()?,
            label: label()?,
            command: value["command"].as_str()?.into(),
            kind: read_kind(&value["kind"], value["label"].as_str()?),
        },
        "add" => CommandAction::Add {
            folder: folder()?,
            label: label()?,
            command: value["command"].as_str()?.into(),
            kind: read_kind(&value["kind"], value["label"].as_str()?),
        },
        "run_args" => CommandAction::RunWithArgs {
            folder: folder()?,
            label: label()?,
            command: value["command"].as_str()?.into(),
            args: read_args(value)?,
        },
        "run" if value.get("args").is_none() => CommandAction::Run {
            folder: folder()?,
            label: label()?,
        },
        "stop" => CommandAction::Stop(value["id"].as_u64()?),
        "remove" => CommandAction::Remove(value["id"].as_u64()?),
        "limit" => CommandAction::Limit(decode_limit(value)),
        "yolo" => CommandAction::Yolo(value["on"].as_bool()?),
        "edits" => CommandAction::AcceptEdits(value["on"].as_bool()?),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_actions_are_distinct_and_missing_or_malformed_arguments_never_run() {
        let action = CommandAction::RunWithArgs {
            folder: "/w".into(),
            label: "test".into(),
            command: "make test".into(),
            args: vec!["".into(), "a b".into()],
        };
        let mut value = encode_action(&action).unwrap();
        assert_ne!(value["what"], "run");
        assert_eq!(decode_action(&value), Some(action));
        value["args"] = json!(["one", 2]);
        assert!(decode_action(&value).is_none());
        value["what"] = json!("run");
        assert!(decode_action(&value).is_none());
    }
}
