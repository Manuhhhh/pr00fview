//! What the user last chose for the integrated chat, kept across chats and restarts.
//! Allowing everything is never kept: it ends with the last window. A choice that cannot
//! be stored or read is simply not remembered.

use crate::preferences::{preference, save_preference};
use pr00fview_core::domain::agent::Agent;

const EDITS: &str = "chat-edits";
const PLANNING: &str = "chat-planning";

fn model(agent: Agent) -> String {
    format!("chat-model-{}", agent.command())
}

fn effort(agent: Agent) -> String {
    format!("chat-effort-{}", agent.command())
}

fn store(name: &str, value: &str) {
    let _ = save_preference(name, value);
}

fn on(name: &str) -> bool {
    preference(name).is_ok_and(|value| value == "on")
}

fn switch(name: &str, chosen: bool) {
    store(name, if chosen { "on" } else { "off" });
}

pub(super) fn edits() -> bool {
    on(EDITS)
}

pub(super) fn choose_edits(chosen: bool) {
    switch(EDITS, chosen);
}

pub(super) fn planning() -> bool {
    on(PLANNING)
}

pub(super) fn choose_planning(chosen: bool) {
    switch(PLANNING, chosen);
}

/// The model and the effort chosen last for `agent`.
pub(super) fn tuning(agent: Agent) -> (Option<String>, Option<String>) {
    let read = |name: String| preference(&name).ok().filter(|value| !value.is_empty());
    (read(model(agent)), read(effort(agent)))
}

/// What is not given stays as it was.
pub(super) fn choose_tuning(agent: Agent, chosen: &Option<String>, level: &Option<String>) {
    if let Some(chosen) = chosen {
        store(&model(agent), chosen);
    }
    if let Some(level) = level {
        store(&effort(agent), level);
    }
}

pub(super) fn forget_tuning(agent: Agent, chosen: bool, level: bool) {
    if chosen {
        store(&model(agent), "");
    }
    if level {
        store(&effort(agent), "");
    }
}
