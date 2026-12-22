//! The list of terminals: names, folders, filtering and selection. Pure rules.

use std::path::{Path, PathBuf};

/// One window of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab {
    /// Unique among all sessions.
    pub id: u64,
    /// Position in the session's history of tabs, never reused.
    pub number: u32,
}

/// One row of the list. It keeps the folder it was created in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: u64,
    pub name: String,
    pub cwd: PathBuf,
    /// Never empty.
    pub tabs: Vec<Tab>,
    active: u64,
    last_number: u32,
}

impl Session {
    /// The tab on show.
    pub fn active_tab(&self) -> Tab {
        *self
            .tabs
            .iter()
            .find(|t| t.id == self.active)
            .unwrap_or(&self.tabs[0])
    }
}

/// The user's terminals in creation order; no change of state reorders them.
#[derive(Debug, Default)]
pub struct Sessions {
    list: Vec<Session>,
    last_id: u64,
    last_tab: u64,
}

impl Sessions {
    /// Adds a session named after its folder, as `api`, then `api · 2`.
    pub fn create(&mut self, cwd: &Path) -> u64 {
        let folder = cwd
            .file_name()
            .unwrap_or(cwd.as_os_str())
            .to_string_lossy()
            .into_owned();
        let mut name = folder.clone();
        let mut n = 1;
        while self.list.iter().any(|s| s.name == name) {
            n += 1;
            name = format!("{folder} · {n}");
        }
        self.last_id += 1;
        self.last_tab += 1;
        self.list.push(Session {
            id: self.last_id,
            name,
            cwd: cwd.to_path_buf(),
            tabs: vec![Tab {
                id: self.last_tab,
                number: 1,
            }],
            active: self.last_tab,
            last_number: 1,
        });
        self.last_id
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn get(&self, id: u64) -> Option<&Session> {
        self.list.iter().find(|s| s.id == id)
    }

    /// False, and nothing changes, for an unknown session or a blank name.
    pub fn rename(&mut self, id: u64, name: &str) -> bool {
        let name = name.trim();
        match self.list.iter_mut().find(|s| s.id == id) {
            Some(session) if !name.is_empty() => {
                session.name = name.to_string();
                true
            }
            _ => false,
        }
    }

    fn session_mut(&mut self, id: u64) -> Option<&mut Session> {
        self.list.iter_mut().find(|s| s.id == id)
    }

    /// Adds a tab to `session` and shows it.
    pub fn open_tab(&mut self, session: u64) -> Option<u64> {
        let tab = self.last_tab + 1;
        let found = self.session_mut(session)?;
        found.last_number += 1;
        let number = found.last_number;
        found.tabs.push(Tab { id: tab, number });
        found.active = tab;
        self.last_tab = tab;
        Some(tab)
    }

    /// False for a tab the session does not have.
    pub fn select_tab(&mut self, session: u64, tab: u64) -> bool {
        match self.session_mut(session) {
            Some(found) if found.tabs.iter().any(|t| t.id == tab) => {
                found.active = tab;
                true
            }
            _ => false,
        }
    }

    /// Closing the shown tab shows the one that takes its place, else the previous one.
    /// The only tab of a session cannot be closed.
    pub fn close_tab(&mut self, session: u64, tab: u64) -> bool {
        let Some(found) = self.session_mut(session) else {
            return false;
        };
        let Some(at) = found.tabs.iter().position(|t| t.id == tab) else {
            return false;
        };
        if found.tabs.len() == 1 {
            return false;
        }
        found.tabs.remove(at);
        if found.active == tab {
            found.active = found.tabs[at.min(found.tabs.len() - 1)].id;
        }
        true
    }

    /// Sessions whose name contains `query`, ignoring case.
    pub fn matching<'a>(&'a self, query: &str) -> impl Iterator<Item = &'a Session> + 'a {
        let query = query.trim().to_lowercase();
        self.list
            .iter()
            .filter(move |s| s.name.to_lowercase().contains(&query))
    }

    /// The row `step` away from `selected` among the filtered ones, stopping at both ends.
    /// The first row when the selection is filtered out or absent.
    pub fn neighbor(&self, query: &str, selected: Option<u64>, step: isize) -> Option<u64> {
        let ids: Vec<u64> = self.matching(query).map(|s| s.id).collect();
        let last = ids.len().checked_sub(1)?;
        let next = match ids.iter().position(|id| Some(*id) == selected) {
            Some(at) => at.saturating_add_signed(step).min(last),
            None => 0,
        };
        Some(ids[next])
    }
}
