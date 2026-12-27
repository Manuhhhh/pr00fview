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

/// An edit the user asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Create(Profile),
    /// Gives the profile of this name these setups.
    Set(Profile),
    Rename {
        name: String,
        to: String,
    },
    Duplicate {
        name: String,
        to: String,
    },
    Delete {
        name: String,
    },
    /// The default for what is new, `None` for no profile.
    SetDefault(Option<String>),
}

/// Why an edit is not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    EmptyName,
    NameTaken,
    /// No profile has the name the edit is about.
    Missing,
}

/// What an edit does to the list, by position in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Keep,
    /// Adds one, a copy of the one at `like` when given.
    Append {
        profile: Profile,
        like: Option<usize>,
    },
    Replace {
        at: usize,
        profile: Profile,
    },
    Remove {
        at: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub effect: Effect,
    /// The default to store, empty for none. `None` leaves it as it is.
    pub default: Option<String>,
}

/// What `change` does to `profiles`, with `default` the stored default. A renamed default
/// follows its profile; a deleted one leaves none, never another.
pub fn plan(profiles: &[Profile], default: &str, change: &Change) -> Result<Planned, Refused> {
    let default = default.trim();
    let at = |name: &str| {
        let found = profiles.iter().position(|profile| profile.name == name);
        found.ok_or(Refused::Missing)
    };
    // A name for the profile at `own`, if it has a place already.
    let free = |name: &str, own: Option<usize>| match name.trim() {
        "" => Err(Refused::EmptyName),
        name => match at(name) {
            Ok(other) if Some(other) != own => Err(Refused::NameTaken),
            _ => Ok(name.to_owned()),
        },
    };
    let mut stored = None;
    let effect = match change {
        Change::Create(new) => Effect::Append {
            profile: tidy(new, free(&new.name, None)?),
            like: None,
        },
        Change::Set(new) => Effect::Replace {
            at: at(&new.name)?,
            profile: tidy(new, new.name.clone()),
        },
        Change::Rename { name, to } => {
            let index = at(name)?;
            let to = free(to, Some(index))?;
            if default == name && *name != to {
                stored = Some(to.clone());
            }
            Effect::Replace {
                at: index,
                profile: Profile {
                    name: to,
                    ..profiles[index].clone()
                },
            }
        }
        Change::Duplicate { name, to } => {
            let index = at(name)?;
            Effect::Append {
                profile: Profile {
                    name: free(to, None)?,
                    ..profiles[index].clone()
                },
                like: Some(index),
            }
        }
        Change::Delete { name } => {
            let index = at(name)?;
            if default == name {
                stored = Some(String::new());
            }
            Effect::Remove { at: index }
        }
        Change::SetDefault(name) => {
            if let Some(name) = name {
                at(name)?;
            }
            stored = Some(name.clone().unwrap_or_default());
            Effect::Keep
        }
    };
    Ok(Planned {
        effect,
        default: stored,
    })
}

/// `profile` named `name`, an empty model or effort taken as not asked.
fn tidy(profile: &Profile, name: String) -> Profile {
    let mut profile = Profile {
        name,
        ..profile.clone()
    };
    for setup in [&mut profile.orchestrator, &mut profile.workers] {
        let tuning = &mut setup.tuning;
        for asked in [&mut tuning.model, &mut tuning.effort] {
            asked.take_if(|text| text.is_empty());
        }
    }
    profile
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
