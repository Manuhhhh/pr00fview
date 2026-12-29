//! The list of terminals: names, folders, tabs, states, filtering and selection. Pure rules.
pub mod prompt_state;

use super::agent::Agent;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What is known about the process of a tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabState {
    /// A shell was asked for and the service has not answered yet.
    #[default]
    Starting,
    Live,
    /// The shell exited or the user ended it.
    Ended(Option<i32>),
    /// The process is gone for any other reason, such as a restart of the machine.
    Interrupted,
}

/// True when ending or closing this tab would interrupt something running.
pub fn needs_confirmation(state: TabState) -> bool {
    matches!(state, TabState::Starting | TabState::Live)
}

/// What pressing a close control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closing {
    /// Only the tab; the terminal keeps the others.
    Tab,
    /// Ask before closing.
    Ask,
    /// Close the whole terminal at once: the user asked not to be asked.
    Terminal,
}

/// The close control of a tab in a session with `tabs` of them. `busy`: an agent in it
/// is still in progress.
pub fn closing_tab(tabs: usize, skip_question: bool, busy: bool) -> Closing {
    if busy {
        Closing::Ask
    } else if tabs > 1 {
        Closing::Tab
    } else {
        closing_terminal(skip_question, busy)
    }
}

/// The close control of a whole terminal. An agent in progress is always asked about.
pub fn closing_terminal(skip_question: bool, busy: bool) -> Closing {
    if skip_question && !busy {
        Closing::Terminal
    } else {
        Closing::Ask
    }
}

/// The answer to «close this terminal?».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAnswer {
    Accept,
    Cancel,
    /// Accept, and do not ask again.
    DontAskAgain,
}

impl CloseAnswer {
    pub fn closes(self) -> bool {
        self != Self::Cancel
    }

    pub fn remembers(self) -> bool {
        self == Self::DontAskAgain
    }
}

/// Puts each row right under its parent, when that one is among them; the others keep their
/// order. Each row comes with the guides of the tree: one per level below the top, telling
/// whether the line of that level goes on under it. The last one is that of the row itself.
pub fn nest(rows: &[(u64, Option<u64>)]) -> Vec<(u64, Vec<bool>)> {
    let listed: BTreeSet<u64> = rows.iter().map(|row| row.0).collect();
    let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut tops = Vec::new();
    for &(id, parent) in rows {
        match parent.filter(|p| *p != id && listed.contains(p)) {
            Some(parent) => children.entry(parent).or_default().push(id),
            None => tops.push(id),
        }
    }
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    // Those left after the tops spawned each other: none is ever hidden.
    for top in tops.into_iter().chain(rows.iter().map(|row| row.0)) {
        let mut next = vec![(top, Vec::new())];
        while let Some((id, guides)) = next.pop() {
            if !seen.insert(id) {
                continue;
            }
            let own = children.get(&id).map_or(&[][..], Vec::as_slice);
            // Last first, so the first one is taken next.
            for (at, &child) in own.iter().enumerate().rev() {
                let mut below = guides.clone();
                below.push(at + 1 < own.len());
                next.push((child, below));
            }
            found.push((id, guides));
        }
    }
    found
}

/// One window of a session, with its own process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab {
    /// Unique among all sessions, and never reused.
    pub id: u64,
    /// Position in the session's history of tabs, never reused.
    pub number: u32,
    pub state: TabState,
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
    /// Only the tabs the user named; the others show their number.
    tab_names: BTreeMap<u64, String>,
    /// The tab whose agent asked for this terminal.
    spawned_by: Option<u64>,
}

impl Session {
    /// A stored session; `None` without tabs.
    pub fn restore(
        id: u64,
        name: String,
        cwd: PathBuf,
        tabs: Vec<Tab>,
        active: u64,
        last_number: u32,
    ) -> Option<Self> {
        (!tabs.is_empty()).then_some(Self {
            id,
            name,
            cwd,
            tabs,
            active,
            last_number,
            tab_names: BTreeMap::new(),
            spawned_by: None,
        })
    }

    pub fn spawned_by(&self) -> Option<u64> {
        self.spawned_by
    }

    pub fn last_number(&self) -> u32 {
        self.last_number
    }

    /// The name the user gave a tab.
    pub fn tab_name(&self, tab: u64) -> Option<&str> {
        self.tab_names.get(&tab).map(String::as_str)
    }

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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sessions {
    list: Vec<Session>,
    last_id: u64,
    last_tab: u64,
    /// The orchestrators whose workers are collapsed. Not stored: panel state.
    folded: BTreeSet<u64>,
    /// The tabs that hold an integrated agent instead of a shell.
    integrated: BTreeMap<u64, Agent>,
    /// The conversation each chat tab would go on with.
    conversations: BTreeMap<u64, String>,
}

impl Sessions {
    /// A stored list. The counters never fall behind the ids it holds.
    pub fn restore(list: Vec<Session>, last_id: u64, last_tab: u64) -> Self {
        let last_id = list.iter().map(|s| s.id).fold(last_id, u64::max);
        let last_tab = list
            .iter()
            .flat_map(|s| &s.tabs)
            .map(|t| t.id)
            .fold(last_tab, u64::max);
        Self {
            list,
            last_id,
            last_tab,
            folded: BTreeSet::new(),
            integrated: BTreeMap::new(),
            conversations: BTreeMap::new(),
        }
    }

    pub fn all(&self) -> &[Session] {
        &self.list
    }

    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    pub fn last_tab(&self) -> u64 {
        self.last_tab
    }

    pub fn is_integrated(&self, tab: u64) -> bool {
        self.integrated.contains_key(&tab)
    }

    pub fn integrated_agent(&self, tab: u64) -> Option<Agent> {
        self.integrated.get(&tab).copied()
    }

    /// Original integrated tabs always used OpenCode.
    pub fn set_integrated(&mut self, tab: u64) {
        self.set_integrated_agent(tab, Agent::OpenCode);
    }

    pub fn set_integrated_agent(&mut self, tab: u64, agent: Agent) {
        if self.tab(tab).is_some() && self.integrated.insert(tab, agent) != Some(agent) {
            self.conversations.remove(&tab);
        }
    }

    /// The tab holds a shell from now on.
    pub fn set_shell(&mut self, tab: u64) {
        self.integrated.remove(&tab);
        self.conversations.remove(&tab);
    }

    pub fn conversation(&self, tab: u64) -> Option<&str> {
        self.conversations.get(&tab).map(String::as_str)
    }

    /// `None` forgets it.
    pub fn set_conversation(&mut self, tab: u64, conversation: Option<String>) {
        match conversation.filter(|_| self.tab(tab).is_some()) {
            Some(conversation) => self.conversations.insert(tab, conversation),
            None => self.conversations.remove(&tab),
        };
    }

    /// The conversation a lost chat can continue. Ids belong to a single profile.
    pub fn resumable(&self, tab: u64) -> Option<&str> {
        self.integrated_agent(tab)?;
        self.conversation(tab).filter(|id| !id.trim().is_empty())
    }

    pub fn tab(&self, tab: u64) -> Option<Tab> {
        self.list
            .iter()
            .flat_map(|s| &s.tabs)
            .find(|t| t.id == tab)
            .copied()
    }

    /// False for a tab that is not listed.
    pub fn set_state(&mut self, tab: u64, state: TabState) -> bool {
        let found = self
            .list
            .iter_mut()
            .flat_map(|s| &mut s.tabs)
            .find(|t| t.id == tab);
        match found {
            Some(found) => {
                found.state = state;
                true
            }
            None => false,
        }
    }

    /// Adopts what the service holds. A listed tab with no record that was starting or
    /// running lost its process; records of unlisted tabs are ignored.
    pub fn reconcile(&mut self, records: &[(u64, TabState)]) {
        for tab in self.list.iter_mut().flat_map(|s| &mut s.tabs) {
            let mut own = records.iter().filter(|r| r.0 == tab.id).map(|r| r.1);
            let first = own.next();
            let found = if first == Some(TabState::Live) || own.any(|s| s == TabState::Live) {
                Some(TabState::Live)
            } else {
                first
            };
            tab.state = match (found, tab.state) {
                (Some(state), _) => state,
                (None, TabState::Starting | TabState::Live) => TabState::Interrupted,
                (None, known) => known,
            };
        }
    }

    /// Closes the tabs whose process is gone, and the terminals left without any. A chat
    /// that can continue its conversation stays.
    pub fn close_lost(&mut self) {
        let kept: BTreeSet<u64> = (self.conversations.keys().copied())
            .filter(|&tab| self.resumable(tab).is_some())
            .collect();
        for session in &mut self.list {
            (session.tabs).retain(|t| t.state != TabState::Interrupted || kept.contains(&t.id));
            if let Some(first) = session.tabs.first()
                && !session.tabs.iter().any(|t| t.id == session.active)
            {
                session.active = first.id;
            }
        }
        self.list.retain(|s| !s.tabs.is_empty());
    }

    /// The row that takes the place of `id` when it goes: the next one, else the previous.
    pub fn successor(&self, id: u64) -> Option<u64> {
        let rows = self.rows("");
        let at = rows.iter().position(|(s, _)| s.id == id)?;
        rows.get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|before| rows.get(before)))
            .map(|(s, _)| s.id)
    }

    /// Removes a row and returns its tabs.
    pub fn remove(&mut self, id: u64) -> Vec<u64> {
        let Some(at) = self.list.iter().position(|s| s.id == id) else {
            return Vec::new();
        };
        self.list.remove(at).tabs.iter().map(|t| t.id).collect()
    }

    /// The session to return to on start: it must still exist and be running.
    pub fn restorable(&self, visible: Option<u64>) -> Option<u64> {
        visible.filter(|id| {
            self.get(*id)
                .is_some_and(|s| s.active_tab().state == TabState::Live)
        })
    }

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
                state: TabState::Starting,
            }],
            active: self.last_tab,
            last_number: 1,
            tab_names: BTreeMap::new(),
            spawned_by: None,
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

    /// A blank name takes the given one away. False for a tab that is not listed.
    pub fn rename_tab(&mut self, tab: u64, name: &str) -> bool {
        let Some(session) = self
            .list
            .iter_mut()
            .find(|s| s.tabs.iter().any(|t| t.id == tab))
        else {
            return false;
        };
        match name.trim() {
            "" => session.tab_names.remove(&tab),
            name => session.tab_names.insert(tab, name.to_string()),
        };
        true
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
        found.tabs.push(Tab {
            id: tab,
            number,
            state: TabState::Starting,
        });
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

    /// Takes a row to the end of the list, or to its start. False, changing nothing, for
    /// an unknown session.
    pub fn move_session(&mut self, id: u64, to_end: bool) -> bool {
        let Some(at) = self.list.iter().position(|s| s.id == id) else {
            return false;
        };
        let session = self.list.remove(at);
        let place = if to_end { self.list.len() } else { 0 };
        self.list.insert(place, session);
        true
    }

    /// Puts `tab` at `place`, and what was there where `tab` was. False, changing nothing,
    /// for a tab or a place the session does not have.
    pub fn swap_tab(&mut self, session: u64, tab: u64, place: usize) -> bool {
        let Some(found) = self.session_mut(session) else {
            return false;
        };
        let Some(at) = found.tabs.iter().position(|t| t.id == tab) else {
            return false;
        };
        if place >= found.tabs.len() {
            return false;
        }
        found.tabs.swap(at, place);
        true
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
        found.tab_names.remove(&tab);
        if found.active == tab {
            found.active = found.tabs[at.min(found.tabs.len() - 1)].id;
        }
        true
    }

    /// Notes that the agent in `tab` asked for the terminal `id`.
    pub fn set_spawner(&mut self, id: u64, tab: u64) {
        if let Some(session) = self.session_mut(id) {
            session.spawned_by = Some(tab);
        }
    }

    /// Whether `tab` is a terminal that was spawned, not one added beside it.
    pub fn is_worker(&self, tab: u64) -> bool {
        self.list
            .iter()
            .any(|s| s.spawned_by.is_some() && s.tabs.first().is_some_and(|t| t.id == tab))
    }

    /// The terminal that spawned `id`, while the tab that did is listed.
    pub fn orchestrator(&self, id: u64) -> Option<u64> {
        let tab = self.get(id)?.spawned_by?;
        self.list
            .iter()
            .find(|s| s.id != id && s.tabs.iter().any(|t| t.id == tab))
            .map(|s| s.id)
    }

    /// The matching sessions as they are listed: each worker right under its orchestrator,
    /// with the guides of [`nest`].
    pub fn rows(&self, query: &str) -> Vec<(&Session, Vec<bool>)> {
        let found: Vec<(u64, Option<u64>)> = self
            .matching(query)
            .map(|s| (s.id, self.orchestrator(s.id)))
            .collect();
        nest(&found)
            .into_iter()
            .filter_map(|(id, guides)| Some((self.get(id)?, guides)))
            .collect()
    }

    /// Collapses or expands the workers of `id`.
    pub fn toggle_workers(&mut self, id: u64) {
        if !self.folded.remove(&id) {
            self.folded.insert(id);
        }
    }

    pub fn is_folded(&self, id: u64) -> bool {
        self.folded.contains(&id)
    }

    /// Who spawned `id`, and who spawned that one, up to the top. Nobody for terminals that
    /// spawned each other, so none of them is ever hidden.
    fn above(&self, id: u64) -> Vec<u64> {
        let mut found = Vec::new();
        let mut at = id;
        while let Some(parent) = self.orchestrator(at) {
            if parent == id || found.contains(&parent) {
                return Vec::new();
            }
            found.push(parent);
            at = parent;
        }
        found
    }

    /// The workers of `id` that its collapsed row stands for, theirs included.
    pub fn folded_workers(&self, id: u64) -> Vec<u64> {
        if !self.is_folded(id) {
            return Vec::new();
        }
        self.workers(id)
    }

    /// Every worker of `id`, theirs included.
    pub fn workers(&self, id: u64) -> Vec<u64> {
        let ids = self.list.iter().map(|s| s.id);
        ids.filter(|&worker| self.above(worker).contains(&id))
            .collect()
    }

    /// The top orchestrator of `id`, or `id` itself, then all its workers as the lists
    /// show them. Empty for an unknown session.
    pub fn family(&self, id: u64) -> Vec<u64> {
        if self.get(id).is_none() {
            return Vec::new();
        }
        let root = self.above(id).last().copied().unwrap_or(id);
        let mut ids = vec![root];
        ids.extend(self.workers(root));
        let rows: Vec<_> = ids.iter().map(|&i| (i, self.orchestrator(i))).collect();
        nest(&rows).into_iter().map(|row| row.0).collect()
    }

    /// The tree of `ids`, listed as [`Self::rows`] does, without the workers of a collapsed
    /// one among them. `keep` stays in reach, with those above it.
    pub fn shown_under(&self, ids: &[u64], keep: Option<u64>) -> Vec<(u64, Vec<bool>)> {
        let mut kept: BTreeSet<u64> = keep
            .map(|id| self.above(id))
            .unwrap_or_default()
            .into_iter()
            .collect();
        kept.extend(keep);
        let listed: BTreeSet<u64> = ids.iter().copied().collect();
        let hidden = |id| {
            let above = self.above(id);
            above
                .iter()
                .any(|up| listed.contains(up) && self.is_folded(*up))
        };
        let shown: Vec<(u64, Option<u64>)> = ids
            .iter()
            .filter(|&&id| kept.contains(&id) || !hidden(id))
            .map(|&id| (id, self.orchestrator(id)))
            .collect();
        nest(&shown)
    }

    /// [`Self::rows`] without the collapsed workers. A search also finds those.
    pub fn shown_rows(&self, query: &str, keep: Option<u64>) -> Vec<(&Session, Vec<bool>)> {
        if !query.trim().is_empty() {
            return self.rows(query);
        }
        let ids: Vec<u64> = self.list.iter().map(|s| s.id).collect();
        self.shown_under(&ids, keep)
            .into_iter()
            .filter_map(|(id, guides)| Some((self.get(id)?, guides)))
            .collect()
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
        let rows = self.shown_rows(query, selected);
        let ids: Vec<u64> = rows.iter().map(|(s, _)| s.id).collect();
        let last = ids.len().checked_sub(1)?;
        let next = match ids.iter().position(|id| Some(*id) == selected) {
            Some(at) => at.saturating_add_signed(step).min(last),
            None => 0,
        };
        Some(ids[next])
    }
}

#[cfg(test)]
mod folding_tests {
    use super::*;

    /// Orchestrator, its worker, the worker of that one, a second worker and a plain row.
    fn spawned() -> (Sessions, [u64; 5]) {
        let mut sessions = Sessions::default();
        let ids = [(); 5].map(|()| sessions.create(Path::new("/w")));
        let [top, worker, nested, second, _] = ids;
        for (child, parent) in [(worker, top), (nested, worker), (second, top)] {
            let tab = sessions.get(parent).unwrap().active_tab().id;
            sessions.set_spawner(child, tab);
        }
        (sessions, ids)
    }

    fn listed(sessions: &Sessions, query: &str, keep: Option<u64>) -> Vec<u64> {
        let rows = sessions.shown_rows(query, keep);
        rows.iter().map(|row| row.0.id).collect()
    }

    #[test]
    fn workers_are_listed_until_their_orchestrator_is_collapsed() {
        let (mut sessions, [top, worker, nested, second, plain]) = spawned();
        let all = [top, worker, nested, second, plain];
        assert_eq!(listed(&sessions, "", None), all);
        assert_eq!(sessions.folded_workers(top), []);

        sessions.toggle_workers(top);

        assert!(sessions.is_folded(top));
        assert_eq!(listed(&sessions, "", None), [top, plain]);
        assert_eq!(sessions.folded_workers(top), [worker, nested, second]);

        sessions.toggle_workers(top);

        assert_eq!(listed(&sessions, "", None), all);
    }

    #[test]
    fn a_collapsed_worker_takes_only_its_own_workers() {
        let (mut sessions, [top, worker, _, second, plain]) = spawned();
        sessions.toggle_workers(worker);
        assert_eq!(listed(&sessions, "", None), [top, worker, second, plain]);
    }

    #[test]
    fn the_kept_worker_stays_with_those_above_it() {
        let (mut sessions, [top, worker, nested, _, plain]) = spawned();
        sessions.toggle_workers(top);

        let rows = sessions.shown_rows("", Some(nested));

        let found: Vec<_> = rows.into_iter().map(|(s, g)| (s.id, g)).collect();
        assert_eq!(
            found,
            [
                (top, vec![]),
                (worker, vec![false]),
                (nested, vec![false, false]),
                (plain, vec![]),
            ]
        );
    }

    #[test]
    fn a_search_finds_collapsed_workers() {
        let (mut sessions, [top, worker, ..]) = spawned();
        sessions.rename(worker, "needle");
        sessions.toggle_workers(top);
        assert_eq!(listed(&sessions, "needle", None), [worker]);
    }

    #[test]
    fn the_arrows_skip_collapsed_workers() {
        let (mut sessions, [top, .., plain]) = spawned();
        sessions.toggle_workers(top);
        assert_eq!(sessions.neighbor("", Some(top), 1), Some(plain));
        assert_eq!(sessions.neighbor("", Some(plain), -1), Some(top));
    }

    #[test]
    fn terminals_that_spawned_each_other_are_never_hidden() {
        let mut sessions = Sessions::default();
        let ids = [(); 2].map(|()| sessions.create(Path::new("/w")));
        for (child, parent) in [(ids[0], ids[1]), (ids[1], ids[0])] {
            let tab = sessions.get(parent).unwrap().active_tab().id;
            sessions.set_spawner(child, tab);
        }
        sessions.toggle_workers(ids[0]);
        assert_eq!(listed(&sessions, "", None).len(), 2);
    }
}
