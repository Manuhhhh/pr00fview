//! Compact only at the end of an observed turn. A Ready snapshot alone can be
//! a restored conversation, a tab switch or an update to an idle agent.
use super::*;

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
fn candidate(before: &Conversation, chat: &Conversation, percent: u8) -> Option<usize> {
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
    if context == 0
        || context > window
        || u128::from(context) * 100 < u128::from(window) * u128::from(percent)
    {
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
    pub(super) fn should_compact(&mut self, tab: u64, agent: Agent, chat: &Conversation) -> bool {
        let Some(percent) = crate::ui::ai::autocompact() else {
            return false;
        };
        let Some((_, before)) = self.shown.as_ref().filter(|(on, _)| *on == tab) else {
            return false;
        };
        let Some(at) = candidate(before, chat, percent) else {
            return false;
        };
        if !supports(agent, chat) || self.compact_asked.is_some_and(|(on, _)| on == tab) {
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

impl ReviewView {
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
        assert_eq!(candidate(&before, &chat, 80), None);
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
            assert_eq!(candidate(&before, &chat, 80), expected);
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
            assert_eq!(candidate(&before, &blocked, 80), None);
        }
        chat.entries.push(Entry::Notice("failed".into()));
        assert_eq!(candidate(&before, &chat, 80), None);
    }
}
