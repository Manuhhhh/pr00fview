//! What passes between the list on screen and the terminal service.
use super::*;
use pr00fview_core::domain::agent::AiFeature;
use pr00fview_core::domain::agent::{Role, chime};
use pr00fview_core::ports::terminal::{Fault, Update};
use std::path::Path;

impl ReviewView {
    /// Takes the stored list and its service, and keeps reading it.
    pub(in crate::ui) fn connect_terminals(
        &mut self,
        list: SavedList,
        host: Box<dyn TerminalHost>,
        cx: &mut Context<Self>,
    ) {
        // Read when the service says so: a timer would hold every echo until its next tick.
        let (wake, woken) = smol::channel::bounded(1);
        host.on_update(Box::new(move || {
            // One pending wake is enough: `poll` takes everything.
            let _ = wake.try_send(());
        }));
        self.adopt_terminals(list, host, cx);
        cx.spawn(async move |this, cx| {
            while woken.recv().await.is_ok() {
                if this.update(cx, |view, cx| view.poll_terminals(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// The whole list shows at once; the service is asked only when there is something in it.
    pub(in crate::ui) fn adopt_terminals(
        &mut self,
        list: SavedList,
        host: Box<dyn TerminalHost>,
        cx: &mut Context<Self>,
    ) {
        self.terminals.sessions = list.sessions.clone();
        self.terminals.restore = list.visible;
        self.terminals.close_without_asking = list.close_without_asking;
        self.terminals.selected = list.visible.filter(|id| list.sessions.get(*id).is_some());
        if !list.sessions.is_empty() {
            host.send(Command::Connect);
        }
        self.terminals.saved = list;
        self.terminals.host = Some(host);
        cx.notify();
    }

    /// Whether the window was told to redraw.
    pub(in crate::ui) fn poll_terminals(&mut self, cx: &mut Context<Self>) -> bool {
        let updates = self
            .terminals
            .host
            .as_ref()
            .map_or_else(Vec::new, |h| h.poll());
        let mut changed = false;
        for update in updates {
            changed |= match update {
                // Asked every few seconds, mostly to hear what is already on screen.
                Update::Processes(found) => self.hear_processes(found),
                update => {
                    self.apply_terminal_update(update, cx);
                    true
                }
            };
        }
        if changed {
            self.sync_terminals();
            cx.notify();
        }
        changed
    }

    fn apply_terminal_update(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Link(link) => {
                if link == Link::Connected {
                    self.terminals.problem = None;
                } else {
                    // What an unreachable service said last is no longer current.
                    self.terminals.agents.clear();
                    self.terminals.overview.planning = None;
                    self.terminals.free.clear();
                    self.terminals.commands.clear();
                    self.terminals.commands_heard = false;
                    self.terminals.ended.clear();
                    self.terminals.processes.clear();
                }
                self.terminals.link = link;
            }
            Update::Snapshot(records) => {
                self.terminals.sessions.reconcile(&records);
                let restored = self.restore_chats(&records);
                self.close_lost_terminals(cx);
                // The agents and the free shells follow the snapshot.
                self.terminals.agents.clear();
                self.terminals.free.clear();
                // Return to the terminal that was on screen, if it still runs.
                let visible = self.terminals.restore.take();
                if !self.terminals.shown
                    && let Some(id) = self.terminals.sessions.restorable(visible).or_else(|| {
                        // A chat that is starting again is as good as a running one.
                        let sessions = &self.terminals.sessions;
                        visible.filter(|id| {
                            (sessions.get(*id))
                                .is_some_and(|s| restored.contains(&s.active_tab().id))
                        })
                    })
                {
                    self.show_terminal(id, cx);
                    self.refocus = true;
                }
            }
            Update::State(tab, state) => {
                self.terminals.sessions.set_state(tab, state);
                if state != TabState::Live {
                    self.terminals.agents.remove(&tab);
                    self.terminals.free.remove(&tab);
                }
            }
            Update::Spawn {
                folder,
                name,
                spawner,
                agent,
            } => self.adopt_spawned(&folder, &name, spawner, agent, cx),
            Update::Confirm { tab, text } => self.ask_to_worker(tab, text, false, cx),
            Update::Relayed(tab) => self.relayed(tab, cx),
            Update::Dismiss(tab) => self.dismiss_worker(tab, cx),
            Update::Closed(tab) => self.worktrees.tab_closed(tab),
            // A row changes where it is: nothing takes the focus or answers for the user.
            Update::Agent(tab, presence) => {
                let before = match presence {
                    Some(presence) => self.terminals.agents.insert(tab, presence),
                    None => self.terminals.agents.remove(&tab),
                };
                let heard = crate::ui::ai::enabled(AiFeature::Agents);
                if let Some(chime) = chime(before, presence).filter(|_| heard) {
                    let role = match self.terminals.sessions.is_worker(tab) {
                        true => Role::Subagent,
                        false => Role::Orchestrator,
                    };
                    self.chime(role, chime, self.terminals.on_screen(tab), cx);
                }
                // An agent that moved on may have changed its folder.
                if self.tasks_listed() {
                    self.place_terminals(cx);
                }
            }
            Update::Free(tab, folder) => {
                match folder {
                    Some(folder) => self.terminals.free.insert(tab, folder),
                    None => self.terminals.free.remove(&tab),
                };
            }
            Update::Screen(tab, screen) => {
                if self.terminals.streaming == Some(tab) {
                    self.terminals.screen = Some((tab, screen));
                    self.find_links(cx);
                }
            }
            Update::Conversation(tab, conversation) => {
                self.terminals.talks.asking.heard(tab, &conversation.asks);
                self.take_conversation(tab, conversation, cx);
            }
            Update::Resumable(tab, session) => {
                self.terminals.sessions.set_conversation(tab, session);
            }
            Update::Copied(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            }
            Update::Notes(id, told) => self.notes_answered(id, told, cx),
            Update::Commands(entries, _) => self.hear_commands(entries, cx),
            Update::SessionProfile(tab, profile) => {
                if self.terminals.session_profiles.get(&tab) != Some(&profile) {
                    self.terminals.session_profiles.insert(tab, profile);
                    self.refresh_compact_settings(cx);
                }
            }
            Update::Planning(tabs) => {
                self.terminals.overview.planning = Some(tabs.into_iter().collect())
            }
            Update::Yolo(on) => self.terminals.yolo = on,
            Update::AcceptEdits(on) => self.terminals.edits = on,
            Update::Processes(found) => {
                self.hear_processes(found);
            }
            Update::Failed(Fault::AgentNotStarted { tab, why }) => self.shell_instead(tab, why, cx),
            Update::Failed(why) => self.terminals.problem = Some(why),
            Update::ShutDown => self.restart_now(cx),
        }
    }

    /// Starts again, on the conversation each had, the chats the service holds nothing of.
    /// Returns their tabs.
    fn restore_chats(&mut self, records: &[(u64, TabState)]) -> Vec<u64> {
        // With AI agents off they are kept as they are.
        if !crate::ui::ai::enabled(AiFeature::Agents) {
            return Vec::new();
        }
        let sessions = &self.terminals.sessions;
        let lost: Vec<(u64, u64)> = (sessions.all().iter())
            .flat_map(|s| s.tabs.iter().map(|t| (s.id, t.id)))
            .filter(|(_, tab)| sessions.resumable(*tab).is_some())
            .filter(|(_, tab)| records.iter().all(|record| record.0 != *tab))
            .collect();
        for &(id, tab) in &lost {
            self.launch(id, tab);
        }
        lost.into_iter().map(|(_, tab)| tab).collect()
    }

    /// The tab's agent cannot run: it gets a shell, and the reason is shown. A chat with a
    /// saved conversation stays one, to be resumed once the agent can run.
    fn shell_instead(&mut self, tab: u64, why: String, cx: &mut Context<Self>) {
        if self.terminals.sessions.resumable(tab).is_some() {
            self.terminals
                .sessions
                .set_state(tab, TabState::Interrupted);
        } else if let Some(id) = self.terminals.session_of(tab) {
            self.terminals.sessions.set_shell(tab);
            self.launch(id, tab);
            self.sync_terminals();
            cx.notify();
        }
        self.terminals.problem = Some(Fault::Service(why));
    }

    /// A terminal an agent asked for: listed and started, while what is on screen stays.
    fn adopt_spawned(
        &mut self,
        folder: &Path,
        name: &str,
        spawner: Option<u64>,
        agent: Option<Agent>,
        cx: &mut Context<Self>,
    ) {
        let id = self.list_terminal(folder, cx);
        self.terminals.sessions.rename(id, name);
        if let Some(tab) = spawner {
            self.terminals.sessions.set_spawner(id, tab);
        }
        if let Some(tab) = self.terminals.sessions.get(id).map(|s| s.active_tab().id) {
            if let Some(agent) = agent {
                self.terminals.sessions.set_integrated_agent(tab, agent);
            }
            self.launch(id, tab);
        }
        self.sync_terminals();
        cx.notify();
    }

    /// The orchestrator closed its worker: its tab goes, and its row unless the user added
    /// tabs to it.
    fn dismiss_worker(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some(id) = self.terminals.session_of(tab) else {
            return;
        };
        if self.terminals.sessions.close_tab(id, tab) {
            self.terminals.command(Command::Close { tab });
        } else {
            self.close_terminal(id, cx);
        }
        self.forget_closed_question();
    }

    /// Drops the question about closing tabs or a terminal that are gone.
    fn forget_closed_question(&mut self) {
        let sessions = &self.terminals.sessions;
        let alive = |id: &u64| sessions.get(*id).is_some();
        self.terminals.closing = self.terminals.closing.filter(alive);
        // A question about tabs that are all gone is not one about their whole session.
        let tabs = &mut self.terminals.closing_tabs;
        if !tabs.is_empty() {
            tabs.retain(|tab| sessions.tab(*tab).is_some());
            if tabs.is_empty() {
                self.terminals.closing = None;
            }
        }
    }

    /// A terminal whose processes are gone closes instead of staying as interrupted.
    fn close_lost_terminals(&mut self, cx: &mut Context<Self>) {
        self.terminals.sessions.close_lost();
        self.forget_closed_question();
        let sessions = &self.terminals.sessions;
        let alive = |id: &u64| sessions.get(*id).is_some();
        if self.terminals.selected.is_none_or(|id| alive(&id)) {
            return;
        }
        self.terminals.selected = sessions.all().first().map(|s| s.id);
        if self.terminals.shown {
            match self.terminals.selected {
                Some(next) => self.show_terminal(next, cx),
                None => self.leave_terminal(cx),
            }
        }
    }

    /// Tells the service which tab is on screen and stores the list when it changed.
    pub(in crate::ui) fn sync_terminals(&mut self) {
        let terminals = &mut self.terminals;
        // A tab that is gone is no longer chosen, and its panel closes: nothing takes its
        // place by itself.
        if terminals
            .dock_tab
            .is_some_and(|tab| terminals.sessions.tab(tab).is_none())
        {
            terminals.dock_tab = None;
        }
        terminals.docked &= terminals.dock_tab.is_some();
        let visible_tab = terminals
            .visible()
            .then(|| terminals.current_tab())
            .flatten()
            .map(|t| t.id);
        if visible_tab != terminals.streaming {
            terminals.streaming = visible_tab;
            if terminals.screen.as_ref().map(|s| s.0) != visible_tab {
                terminals.screen = None;
            }
            if terminals.talks.shown.as_ref().map(|s| s.0) != visible_tab {
                terminals.talks.shown = None;
            }
            terminals.command(Command::Show(visible_tab));
        }
        let list = SavedList {
            sessions: terminals.sessions.clone(),
            visible: terminals
                .restore
                .or_else(|| terminals.selected.filter(|_| terminals.shown)),
            close_without_asking: terminals.close_without_asking,
        };
        if list != terminals.saved {
            terminals.command(Command::Save(list.clone()));
            terminals.saved = list;
        }
        self.follow_window();
    }
}
