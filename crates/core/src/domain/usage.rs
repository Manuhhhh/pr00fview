//! Token and context figures. Only what the agent reports: nothing is estimated.

/// Tokens of one response or of a whole session, as reported. `None`: not said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    /// Input that came from no cache.
    pub input: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    pub output: Option<u64>,
    /// The part of the output spent reasoning.
    pub reasoning: Option<u64>,
}

impl Tokens {
    pub fn said(self) -> bool {
        self != Self::default()
    }

    /// Everything sent to the model, cache included.
    pub fn sent(self) -> Option<u64> {
        let input = self.input?;
        let cache = self
            .cache_read
            .unwrap_or(0)
            .saturating_add(self.cache_write.unwrap_or(0));
        Some(input.saturating_add(cache))
    }
}

/// What fills the context, by what put it there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    SystemPrompt,
    Tools,
    Mcp,
    Agents,
    Memory,
    Skills,
    /// A part of the harness this version has no name for.
    Other,
    Conversation,
    /// Room the agent keeps for compacting.
    Reserved,
    Free,
}

impl Part {
    pub const ALL: [Part; 10] = [
        Part::SystemPrompt,
        Part::Tools,
        Part::Mcp,
        Part::Agents,
        Part::Memory,
        Part::Skills,
        Part::Other,
        Part::Conversation,
        Part::Reserved,
        Part::Free,
    ];

    /// Sent by the agent's program itself, whatever is talked about.
    pub fn harness(self) -> bool {
        !matches!(self, Part::Conversation | Part::Reserved | Part::Free)
    }
}

/// The context as the agent splits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Breakdown {
    pub window: u64,
    /// In the order of [`Part::ALL`], each part once, none of zero tokens.
    parts: Vec<(Part, u64)>,
}

impl Breakdown {
    pub fn new(window: u64, said: impl IntoIterator<Item = (Part, u64)>) -> Self {
        let said: Vec<_> = said.into_iter().collect();
        let parts = Part::ALL.into_iter().filter_map(|part| {
            let tokens = said
                .iter()
                .filter(|(of, _)| *of == part)
                .fold(0u64, |sum, (_, n)| sum.saturating_add(*n));
            (tokens > 0).then_some((part, tokens))
        });
        Self {
            window,
            parts: parts.collect(),
        }
    }

    pub fn parts(&self) -> &[(Part, u64)] {
        &self.parts
    }

    pub fn harness(&self) -> u64 {
        self.parts
            .iter()
            .filter(|(part, _)| part.harness())
            .fold(0, |sum, (_, n)| sum.saturating_add(*n))
    }
}

/// When the conversation gets compacted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compaction {
    pub limit: u64,
    /// `None` while the context in use is not known.
    pub remaining: Option<u64>,
    /// The limit is a reference figure for the agent, not one it reported.
    pub approximate: bool,
}

/// `policy`: the tokens Pr00fview compacts at, when it does. It never does past the
/// window. Without one, the agent's own threshold, or else the reference figure known for it.
pub fn compaction(
    context: u64,
    window: u64,
    policy: Option<u64>,
    agent: u64,
    native: Option<u64>,
) -> Option<Compaction> {
    let policy = policy.filter(|limit| *limit > 0 && *limit <= window);
    let reported = policy.or((agent > 0).then_some(agent));
    let limit = reported.or(native).filter(|limit| *limit > 0)?;
    Some(Compaction {
        limit,
        remaining: (context > 0).then(|| limit.saturating_sub(context)),
        approximate: reported.is_none(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sent_includes_the_cache_and_needs_a_reported_input() {
        let tokens = Tokens {
            input: Some(5),
            cache_read: Some(100),
            cache_write: Some(20),
            ..Tokens::default()
        };
        assert_eq!(tokens.sent(), Some(125));
        assert_eq!(
            Tokens {
                input: None,
                ..tokens
            }
            .sent(),
            None
        );
        assert!(!Tokens::default().said());
    }

    #[test]
    fn a_breakdown_merges_parts_and_sums_only_the_harness() {
        let breakdown = Breakdown::new(
            1000,
            [
                (Part::Free, 500),
                (Part::Conversation, 100),
                (Part::Mcp, 10),
                (Part::SystemPrompt, 30),
                (Part::Mcp, 5),
                (Part::Skills, 0),
                (Part::Reserved, 300),
            ],
        );
        assert_eq!(
            breakdown.parts(),
            [
                (Part::SystemPrompt, 30),
                (Part::Mcp, 15),
                (Part::Conversation, 100),
                (Part::Reserved, 300),
                (Part::Free, 500),
            ]
        );
        assert_eq!(breakdown.harness(), 45);
    }

    #[test]
    fn compaction_prefers_the_policy_then_the_agent_then_the_reference() {
        let at = |limit, remaining, approximate| {
            Some(Compaction {
                limit,
                remaining,
                approximate,
            })
        };
        assert_eq!(
            compaction(50, 200, Some(160), 190, Some(180)),
            at(160, Some(110), false)
        );
        assert_eq!(
            compaction(50, 200, None, 190, Some(180)),
            at(190, Some(140), false)
        );
        assert_eq!(
            compaction(50, 200, None, 0, Some(180)),
            at(180, Some(130), true)
        );
        assert_eq!(compaction(50, 0, Some(160), 0, None), None);
        // A limit past the window is never reached: the agent's own stands.
        assert_eq!(
            compaction(50, 200, Some(400), 190, None),
            at(190, Some(140), false)
        );
        assert_eq!(compaction(50, 200, None, 0, None), None);
    }

    #[test]
    fn remaining_is_never_negative_nor_guessed_without_a_context() {
        let remaining = |context| compaction(context, 200, Some(160), 0, None).map(|c| c.remaining);
        assert_eq!(remaining(199), Some(Some(0)));
        assert_eq!(remaining(0), Some(None));
    }
}
