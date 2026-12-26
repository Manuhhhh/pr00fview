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

/// Also how a declaration is stored.
pub(crate) fn declaration_value(d: &Declaration) -> Value {
    json!({
        "id": d.id, "folder": text(&d.folder), "label": d.label, "command": d.command,
        "overrides": d.overrides, "kind": d.kind.name(), "approved": d.approved,
        "longest": d.longest.map(as_millis), "last": d.last.map(outcome_value),
    })
}

pub(crate) fn read_declaration(value: &Value) -> Option<Declaration> {
    Some(Declaration {
        id: value["id"].as_u64()?,
        folder: value["folder"].as_str()?.into(),
        label: value["label"].as_str()?.into(),
        command: value["command"].as_str()?.into(),
        overrides: value["overrides"].as_bool()?,
        kind: read_kind(&value["kind"], value["label"].as_str()?),
        approved: value["approved"].as_bool()?,
        longest: millis(&value["longest"]),
        last: read_outcome(&value["last"]),
    })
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
        "log": entry.log.as_deref().map(text),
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
        CommandAction::Approve {
            folder,
            label,
            command,
            overrides,
            kind,
        } => json!({
            "do": "queue", "what": "approve", "folder": folder.to_str()?, "label": label,
            "command": command, "overrides": overrides, "kind": kind.name(),
        }),
        CommandAction::Add {
            folder,
            label,
            command,
            kind,
        } => json!({
            "do": "queue", "what": "add", "folder": folder.to_str()?, "label": label,
            "command": command, "kind": kind.name(),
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
        "approve" => CommandAction::Approve {
            folder: folder()?,
            label: label()?,
            command: value["command"].as_str()?.into(),
            overrides: value["overrides"].as_bool()?,
            kind: read_kind(&value["kind"], value["label"].as_str()?),
        },
        "add" => CommandAction::Add {
            folder: folder()?,
            label: label()?,
            command: value["command"].as_str()?.into(),
            kind: read_kind(&value["kind"], value["label"].as_str()?),
        },
        "run" => CommandAction::Run {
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
