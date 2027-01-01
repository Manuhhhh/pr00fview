//! Compact only at the end of an observed turn. A Ready snapshot alone can be
//! a restored conversation, a tab switch or an update to an idle agent.
use super::*;
use pr00fview_core::domain::profile::{self, Autocompact};

pub(super) fn supports(agent: Agent, chat: &Conversation) -> bool {
    match agent {
        Agent::ClaudeCode => true,
        Agent::Codex | Agent::Pi | Agent::OpenCode | Agent::Antigravity => chat
            .commands
            .iter()
            .any(|command| command.name == "compact"),
    }
}

/// The absolute prompt position survives trimming the front of the transcript.
fn candidate(before: &Conversation, chat: &Conversation) -> Option<usize> {
    if before.phase != Phase::Working
        || before.stopping
        || before.compacting
        || chat.phase != Phase::Ready
        || chat.failed
        || chat.stopping
        || chat.compacting
        || !chat.asks.is_empty()
        || !chat.queued.is_empty()
        || !chat.subagents.is_empty()
        || chat.rewinds != before.rewinds
    {
        return None;
    }
    let Usage {
        context, window, ..
    } = chat.usage?;
    if context == 0 || context > window {
        return None;
    }
    // A stopped turn can report an error as a Notice and still become Ready.
    for (at, entry) in chat.entries.iter().enumerate().rev() {
        match entry {
            Entry::Notice(_) | Entry::Compacted { .. } => return None,
            Entry::Prompt(text) => {
                return (text.split_whitespace().next() != Some("/compact"))
                    .then(|| chat.dropped.saturating_add(at));
            }
            _ => {}
        }
    }
    None
}

impl Talks {
    pub(super) fn compact_candidate(&self, tab: u64, chat: &Conversation) -> Option<usize> {
        let (_, before) = self.shown.as_ref().filter(|(on, _)| *on == tab)?;
        candidate(before, chat)
    }

    fn record_compaction(&mut self, tab: u64, at: usize, chat: &Conversation) -> bool {
        if self.compact_asked.is_some_and(|(on, _)| on == tab) {
            return false;
        }
        // Remember the attempt before sending, even if the service rejects it.
        if let Some((session, rewinds, last)) = self.compact_attempts.get(&tab)
            && *session == chat.session
            && *rewinds == chat.rewinds
            && *last >= at
        {
            return false;
        }
        self.compact_attempts
            .insert(tab, (chat.session.clone(), chat.rewinds, at));
        true
    }
}

#[derive(Default)]
pub(in crate::ui) struct Settings {
    profiles: Option<Vec<profile::Profile>>,
    revision: u64,
    pub(super) loading: bool,
    pub(in crate::ui) saving: bool,
}

impl Settings {
    pub(super) fn unloaded(&self) -> bool {
        self.profiles.is_none() && !self.loading
    }

    pub(in crate::ui) fn replace(&mut self, profiles: Vec<profile::Profile>) {
        self.revision += 1;
        self.profiles = Some(profiles);
        self.loading = false;
    }
}

pub(super) struct Limit {
    agent: Agent,
    pub name: String,
    pub worker: bool,
    pub policy: Autocompact,
    pub editable: bool,
}

impl Limit {
    pub fn label(&self, window: Option<u64>) -> String {
        use crate::ui::ai;
        let policy = if self.policy == Autocompact::Global {
            ai::autocompact()
        } else {
            self.policy
        };
        match policy {
            Autocompact::Native => {
                let agent = tr("Agente", "Agent");
                window
                    .and_then(|w| profile::native_tokens(self.agent, w))
                    .map_or_else(
                        || agent.to_owned(),
                        |n| format!("{agent} ≈ {} tokens", ai::token_count(n)),
                    )
            }
            Autocompact::Percent(_) => window.and_then(|w| policy.tokens(w)).map_or_else(
                || ai::limit_label(policy, None),
                |n| format!("{} tokens", ai::token_count(n)),
            ),
            _ => ai::limit_label(policy, window),
        }
    }
}

impl ReviewView {
    fn compact_profile(&self, tab: u64) -> (String, bool) {
        let terminals = &self.terminals;
        let parent = terminals
            .session_of(tab)
            .and_then(|id| terminals.sessions.get(id))
            .and_then(|s| s.spawned_by())
            .filter(|_| terminals.sessions.is_worker(tab));
        let name = terminals
            .session_profiles
            .get(&parent.unwrap_or(tab))
            .cloned()
            .unwrap_or_else(crate::ui::profiles::stored);
        (name, parent.is_some())
    }

    pub(super) fn chat_limit(&self, tab: u64, chat: &Conversation) -> Option<Limit> {
        let agent = self.terminals.sessions.integrated_agent(tab)?;
        let (name, worker) = self.compact_profile(tab);
        let mut limit = Limit {
            agent,
            name,
            worker,
            policy: Autocompact::Global,
            editable: false,
        };
        if !limit.name.is_empty() {
            let profiles = self.terminals.talks.compact_settings.profiles.as_ref()?;
            let profile = profile::selected(profiles, &limit.name)?;
            let setup = if worker {
                &profile.workers
            } else {
                &profile.orchestrator
            };
            if setup.matches_chat(agent, chat.options.model.as_deref()) {
                limit.policy = setup.autocompact;
                limit.editable = true;
            } else if setup.agent != agent {
                // A different harness opened in this role keeps its own threshold.
                limit.policy = Autocompact::Native;
            }
        }
        Some(limit)
    }

    pub(in crate::ui) fn refresh_compact_settings(&mut self, cx: &mut Context<Self>) {
        if let Some((tab, _)) = self.terminals.talks.shown.as_ref()
            && !self.compact_profile(*tab).0.is_empty()
        {
            self.read_compact_settings(None, cx);
        }
    }

    pub(super) fn check_compaction(&mut self, tab: u64, at: usize, cx: &mut Context<Self>) {
        let Some(agent) = self.terminals.sessions.integrated_agent(tab) else {
            return;
        };
        let Some((_, chat)) = self.terminals.talks.shown.as_ref() else {
            return;
        };
        if !supports(agent, chat) {
            return;
        }
        let chat = chat.clone();
        if self.compact_profile(tab).0.is_empty() {
            self.apply_compaction(tab, at, &chat, Autocompact::Global);
        } else {
            self.read_compact_settings(Some((tab, at, chat)), cx);
        }
    }

    fn read_compact_settings(
        &mut self,
        turn: Option<(u64, usize, Arc<Conversation>)>,
        cx: &mut Context<Self>,
    ) {
        let target = turn.as_ref().map(|(tab, _, _)| self.compact_profile(*tab));
        let settings = &mut self.terminals.talks.compact_settings;
        settings.revision += 1;
        let revision = settings.revision;
        settings.loading = true;
        let load = self.services.profiles;
        let job = cx.background_executor().spawn(async move { load() });
        cx.spawn(async move |this, cx| {
            let profiles = job.await;
            this.update(cx, |v, cx| {
                let settings = &mut v.terminals.talks.compact_settings;
                if settings.revision != revision {
                    return;
                }
                settings.replace(profiles.unwrap_or_default());
                cx.notify();
                // A tab, profile or turn may have changed during the read.
                if let Some((tab, at, chat)) = turn
                    && Some(v.compact_profile(tab)) == target
                    && v.terminals
                        .talks
                        .shown
                        .as_ref()
                        .is_some_and(|(on, now)| *on == tab && Arc::ptr_eq(now, &chat))
                    && let Some(limit) = v.chat_limit(tab, &chat)
                {
                    v.apply_compaction(tab, at, &chat, limit.policy);
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply_compaction(&mut self, tab: u64, at: usize, chat: &Conversation, policy: Autocompact) {
        if let Some(usage) = chat.usage
            && policy.reached(usage.context, usage.window, crate::ui::ai::autocompact())
            && self.terminals.talks.record_compaction(tab, at, chat)
        {
            self.send_compact(tab);
        }
    }

    pub(super) fn send_compact(&mut self, tab: u64) {
        self.terminals.command(Command::Agent(AgentCommand::Prompt {
            tab,
            text: "/compact".into(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::domain::session::{Ask, Slash};

    #[test]
    fn compact_requires_the_exact_command_except_for_claude() {
        for agent in Agent::ALL {
            let mut chat = Conversation::default();
            assert_eq!(supports(agent, &chat), agent == Agent::ClaudeCode);
            for name in ["Compact", "/compact", "compact-more", "compact"] {
                chat.commands.push(Slash {
                    name: name.into(),
                    about: String::new(),
                });
                assert_eq!(
                    supports(agent, &chat),
                    agent == Agent::ClaudeCode || name == "compact"
                );
            }
        }
    }

    #[test]
    fn compact_checks_usage_and_skips_busy_or_unsuccessful_turns() {
        let before = Conversation {
            phase: Phase::Working,
            ..Conversation::default()
        };
        let mut chat = Conversation {
            phase: Phase::Ready,
            entries: vec![Entry::Prompt("go".into())],
            ..Conversation::default()
        };
        let eligible = |chat: &Conversation| {
            candidate(&before, chat).filter(|_| {
                chat.usage.is_some_and(|u| {
                    Autocompact::Tokens(800.try_into().unwrap()).reached(
                        u.context,
                        u.window,
                        Autocompact::Native,
                    )
                })
            })
        };
        assert_eq!(eligible(&chat), None);
        for (context, window, expected) in [
            (0, 0, None),
            (1, 0, None),
            (0, 10, None),
            (101, 100, None),
            (799, 1000, None),
            (800, 1000, Some(0)),
            (u64::MAX, u64::MAX, Some(0)),
        ] {
            chat.usage = Some(Usage {
                context,
                window,
                ..Usage::default()
            });
            assert_eq!(eligible(&chat), expected);
        }
        for blocked in [
            Conversation {
                queued: vec!["next".into()],
                ..chat.clone()
            },
            Conversation {
                asks: vec![Ask {
                    id: 1,
                    title: "allow?".into(),
                    choices: vec![],
                    questions: vec![],
                }],
                ..chat.clone()
            },
            Conversation {
                failed: true,
                ..chat.clone()
            },
            Conversation {
                compacting: true,
                ..chat.clone()
            },
            Conversation {
                stopping: true,
                ..chat.clone()
            },
        ] {
            assert_eq!(eligible(&blocked), None);
        }
        chat.entries.push(Entry::Notice("failed".into()));
        assert_eq!(eligible(&chat), None);
    }
}
