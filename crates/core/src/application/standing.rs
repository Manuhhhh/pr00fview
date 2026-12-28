//! Use case: put the verdicts of a run next to a loaded review, and word the outcome.
use std::collections::{HashMap, HashSet};

use crate::domain::{
    standing::{
        ContractState, Coverage, FunctionState, Standing, Tally, contract_state, first_line,
    },
    symbols::Theorem,
    verdict::Verdict,
};

use super::review::Review;

/// Short reminder shown beside every run outcome: a proof is not a review.
pub const SUFFICIENCY_NOTE: &str = "Probada no significa que el contrato sea suficiente";

/// States for one review: `contracts[function][contract]` and one state per function.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewStates {
    pub contracts: Vec<Vec<ContractState>>,
    pub functions: Vec<FunctionState>,
}

impl ReviewStates {
    pub fn coverage(&self) -> Coverage {
        Coverage::of(&self.functions)
    }
}

/// Matches verdicts to theorems by exact name. Two verdicts for one name contradict each
/// other, so that theorem fails instead of picking one.
///
/// A verdict names no file, so a name two linked theorems declare differently is never
/// `Proved`, and a `private` one, which the check cannot reach by name, takes no verdict.
pub fn review_states(review: &Review, verdicts: &[Verdict]) -> ReviewStates {
    let index = VerdictIndex::new(verdicts);
    let shared = shared_names(review);
    let contracts: Vec<Vec<ContractState>> = review
        .linked
        .iter()
        .map(|linked| {
            linked
                .contracts
                .iter()
                .map(|theorem| {
                    if theorem.name.starts_with("private ") {
                        return unmatched(theorem, "private theorem; not checked");
                    }
                    let state = match index.lookup(&theorem.name) {
                        Lookup::Several => ContractState {
                            standing: Standing::Failed,
                            detail: "several verdicts for this theorem".into(),
                        },
                        Lookup::One(found) => contract_state(theorem, Some(*found)),
                        Lookup::None => contract_state(theorem, None),
                    };
                    if state.standing == Standing::Proved && shared.contains(theorem.name.as_str())
                    {
                        unmatched(theorem, "several theorems share this name")
                    } else {
                        state
                    }
                })
                .collect()
        })
        .collect();
    let functions = contracts
        .iter()
        .map(|c| FunctionState::worst_of(c))
        .collect();
    ReviewStates {
        contracts,
        functions,
    }
}

/// The state of a theorem no verdict can be attributed to.
fn unmatched(theorem: &Theorem, why: &str) -> ContractState {
    ContractState {
        detail: why.into(),
        ..contract_state(theorem, None)
    }
}

/// Names that linked theorems declare differently. One theorem linked to several functions
/// is a single declaration.
fn shared_names(review: &Review) -> HashSet<&str> {
    let mut first: HashMap<&str, &Theorem> = HashMap::new();
    review
        .linked
        .iter()
        .flat_map(|linked| &linked.contracts)
        .filter(|theorem| *first.entry(&theorem.name).or_insert(theorem) != *theorem)
        .map(|theorem| theorem.name.as_str())
        .collect()
}

enum Lookup<'a> {
    None,
    One(&'a Verdict),
    Several,
}

/// Verdicts by exact theorem name, built once per call: O(V + C) instead of O(V × C).
struct VerdictIndex<'a>(HashMap<&'a str, Lookup<'a>>);

impl<'a> VerdictIndex<'a> {
    fn new(verdicts: &'a [Verdict]) -> Self {
        let mut map: HashMap<&str, Lookup> = HashMap::with_capacity(verdicts.len());
        for verdict in verdicts {
            map.entry(verdict.theorem())
                .and_modify(|slot| *slot = Lookup::Several)
                .or_insert(Lookup::One(verdict));
        }
        Self(map)
    }

    fn lookup(&self, name: &str) -> &Lookup<'a> {
        self.0.get(name).unwrap_or(&Lookup::None)
    }
}

/// The first of `required` that `exists` rejects: what keeps a verification from starting.
pub fn missing_input(required: &[&str], exists: impl Fn(&str) -> bool) -> Option<String> {
    required
        .iter()
        .find(|path| !exists(path))
        .map(|path| (*path).to_string())
}

/// How a run used the result cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheNote {
    Hit,
    Miss,
    Disabled(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSummary {
    /// Seconds since the Unix epoch.
    pub finished_at: u64,
    pub cache: CacheNote,
    /// Run-level failure: snapshot, staging, timeout or process start.
    pub error: Option<String>,
}

/// One line about the last run. `tally` counts the verdicts as they stand now.
pub fn run_line(summary: Option<&RunSummary>, tally: &Tally) -> String {
    let Some(run) = summary else {
        return "Sin verificar: ninguna ejecución todavía".into();
    };
    let secs = run.finished_at % 86_400;
    let cache = match &run.cache {
        CacheNote::Hit => "Hit".to_string(),
        CacheNote::Miss => "Miss".to_string(),
        CacheNote::Disabled(why) => format!("desactivada ({why})"),
    };
    let mut line = format!(
        "Verificado {:02}:{:02} UTC · caché: {cache} · {} probadas, {} con sorry, {} fallidas, {} desactualizadas",
        secs / 3600,
        secs % 3600 / 60,
        tally.proved,
        tally.sorry,
        tally.failed,
        tally.stale,
    );
    if let Some(error) = &run.error {
        line.push_str(&format!(" · error: {}", first_line(error)));
    }
    line
}
