//! What the user last chose for permissions and the integrated chat, kept across chats and
//! restarts. A choice that cannot be stored or read is simply not remembered.

use super::Name;
use crate::{
    platform::{self, Folder},
    preferences::{preference, save_preference, write_private},
    sha256::sha256_hex,
};
use pr00fview_core::domain::{agent::Agent, profile::SELECTED_PREFERENCE, session::Options};
use std::{fs, io, path::PathBuf};

const EDITS: &str = "chat-edits";
const PLANNING: &str = "chat-planning";
const YOLO: &str = "allow-all";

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

pub(super) fn yolo() -> bool {
    on(YOLO)
}

pub(super) fn choose_yolo(chosen: bool) {
    switch(YOLO, chosen);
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

/// A live choice replaces both values, including an effort the new model dropped.
pub(super) fn save_tuning(agent: Agent, options: &Options) {
    store(&model(agent), options.model.as_deref().unwrap_or_default());
    store(
        &effort(agent),
        options.effort.as_deref().unwrap_or_default(),
    );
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

/// Claude Code forgets what was rewound only once the next prompt is written, so until
/// then every start of that conversation has to be told how far it goes.
fn rewound_file(session: &str) -> io::Result<PathBuf> {
    let state = platform::folder(Folder::State)
        .ok_or_else(|| io::Error::other("No user state directory"))?;
    Ok(state
        .join("pr00fview/rewound")
        .join(sha256_hex(session.as_bytes())))
}

pub(super) fn rewound(session: &str) -> Option<String> {
    let point = fs::read_to_string(rewound_file(session).ok()?).ok()?;
    Some(point).filter(|point| !point.is_empty())
}

pub(super) fn remember_rewound(session: &str, point: &str) {
    let _ = rewound_file(session).and_then(|path| write_private(&path, point.as_bytes()));
}

pub(super) fn forget_rewound(session: &str) {
    if let Ok(path) = rewound_file(session) {
        let _ = fs::remove_file(path);
    }
}

/// A window from before resume can reopen a worker without saying it was one.
/// Only its list and tab identify it. Never use a client-supplied list as a path.
fn worker_file((list, tab): &Name) -> io::Result<PathBuf> {
    let state = platform::folder(Folder::State)
        .ok_or_else(|| io::Error::other("No user state directory"))?;
    let key = sha256_hex(list.as_bytes());
    Ok(state
        .join("pr00fview/worker-tabs")
        .join(format!("{key}-{tab}")))
}

pub(super) fn remember_worker(name: &Name) -> io::Result<()> {
    write_private(&worker_file(name)?, b"")
}

pub(super) fn was_worker(name: &Name) -> bool {
    // If the marker cannot be checked, do not grant global edits.
    worker_file(name)
        .and_then(|path| path.try_exists())
        .unwrap_or(true)
}

/// The folder with the profile of each session of a list, one file for each tab.
fn profiles_folder(list: &str) -> io::Result<PathBuf> {
    let state = platform::folder(Folder::State)
        .ok_or_else(|| io::Error::other("No user state directory"))?;
    Ok(state
        .join(crate::profiles::SESSION_PROFILES)
        .join(sha256_hex(list.as_bytes())))
}

/// The profile of the session, empty for none. `None` when it follows the default.
pub(super) fn session_profile((list, tab): &Name) -> io::Result<Option<String>> {
    match fs::read_to_string(profiles_folder(list)?.join(tab.to_string())) {
        Ok(stored) => Ok(Some(stored.trim().to_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn choose_session_profile((list, tab): &Name, profile: &str) -> io::Result<()> {
    write_private(
        &profiles_folder(list)?.join(tab.to_string()),
        profile.trim().as_bytes(),
    )
}

/// The default for what is new, empty when none is chosen.
pub(super) fn default_profile() -> io::Result<String> {
    match preference(SELECTED_PREFERENCE) {
        Ok(stored) => Ok(stored.trim().to_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// The sessions of `list` that have a profile of their own.
pub(super) fn session_profiles(list: &str) -> Vec<(u64, String)> {
    let Ok(entries) = profiles_folder(list).and_then(fs::read_dir) else {
        return Vec::new();
    };
    let tabs = entries.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok());
    tabs.filter_map(|tab| Some((tab, session_profile(&(list.to_owned(), tab)).ok()??)))
        .collect()
}

pub(super) fn forget_session_profile((list, tab): &Name) {
    if let Ok(folder) = profiles_folder(list) {
        let _ = fs::remove_file(folder.join(tab.to_string()));
    }
}

/// Only closing the tab ends the restriction. A shutdown or a restart keeps it.
pub(super) fn forget_worker(name: &Name) {
    if let Ok(path) = worker_file(name) {
        let _ = fs::remove_file(path);
    }
}
