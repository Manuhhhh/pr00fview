//! The list of terminals: names, folders, filtering and selection. Pure rules.

use std::path::{Path, PathBuf};

/// One row of the list. It keeps the folder it was created in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: u64,
    pub name: String,
    pub cwd: PathBuf,
}

/// The user's terminals in creation order; no change of state reorders them.
#[derive(Debug, Default)]
pub struct Sessions {
    list: Vec<Session>,
    last_id: u64,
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
        self.list.push(Session {
            id: self.last_id,
            name,
            cwd: cwd.to_path_buf(),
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
