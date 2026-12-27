//! Agent profiles: which agent, model and effort orchestrators and their workers use.
//! Pure rules.

use super::agent::Agent;

/// The stored preference holding the name of the selected profile.
pub const SELECTED_PREFERENCE: &str = "agent-profile";

/// The model and the effort asked for. `None` leaves what was chosen last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tuning {
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl Tuning {
    pub fn is_default(&self) -> bool {
        self.model.is_none() && self.effort.is_none()
    }

    /// What it asks for, completed with `last` where it asks nothing.
    pub fn or(&self, last: (Option<String>, Option<String>)) -> (Option<String>, Option<String>) {
        (
            self.model.clone().or(last.0),
            self.effort.clone().or(last.1),
        )
    }
}

/// An agent and how it is set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub agent: Agent,
    pub tuning: Tuning,
}

impl Setup {
    pub fn plain(agent: Agent) -> Self {
        Self {
            agent,
            tuning: Tuning::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub orchestrator: Setup,
    pub workers: Setup,
}

/// The profile in use, by the stored name. A name that no profile has selects none.
pub fn selected<'a>(profiles: &'a [Profile], stored: &str) -> Option<&'a Profile> {
    let stored = stored.trim();
    profiles.iter().find(|profile| profile.name == stored)
}

/// The chosen profile, none when none is chosen. A name no profile has is an error: it is
/// never taken for no choice.
pub fn chosen<'a>(profiles: &'a [Profile], stored: &str) -> Result<Option<&'a Profile>, Missing> {
    match stored.trim() {
        "" => Ok(None),
        name => selected(profiles, name).map(Some).ok_or(Missing),
    }
}

/// The chosen profile is not among those that were read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missing;

/// What a worker of `spawner` runs. The profile speaks only for its own orchestrator:
/// anything else gets workers of the same agent.
pub fn worker_of(profile: Option<&Profile>, spawner: Agent) -> Setup {
    match profile {
        Some(profile) if profile.orchestrator.agent == spawner => profile.workers.clone(),
        _ => Setup::plain(spawner),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixed() -> Profile {
        Profile {
            name: "Mixed".into(),
            orchestrator: Setup::plain(Agent::ClaudeCode),
            workers: Setup {
                agent: Agent::Codex,
                tuning: Tuning {
                    model: Some("small".into()),
                    effort: None,
                },
            },
        }
    }

    #[test]
    fn the_selected_profile_is_the_one_stored_by_name() {
        let profiles = [mixed()];
        assert_eq!(selected(&profiles, "Mixed\n"), Some(&profiles[0]));
        assert_eq!(selected(&profiles, "gone"), None);
        assert_eq!(selected(&profiles, ""), None);
        assert_eq!(chosen(&profiles, ""), Ok(None));
        assert_eq!(chosen(&profiles, "gone"), Err(Missing));
    }

    #[test]
    fn what_a_profile_leaves_out_is_what_was_chosen_last() {
        let last = (Some("big".into()), Some("high".into()));
        let tuning = mixed().workers.tuning;
        let both = (Some("small".into()), Some("high".into()));
        assert_eq!(tuning.or(last.clone()), both);
        assert_eq!(Tuning::default().or(last.clone()), last);
    }

    #[test]
    fn a_profile_chooses_the_workers_of_its_own_orchestrator_only() {
        let profile = mixed();
        let spawned = worker_of(Some(&profile), Agent::ClaudeCode);
        assert_eq!(spawned, profile.workers);
        for other in [Agent::Codex, Agent::Pi] {
            assert_eq!(worker_of(Some(&profile), other), Setup::plain(other));
        }
        assert_eq!(worker_of(None, Agent::Pi), Setup::plain(Agent::Pi));
    }
}
