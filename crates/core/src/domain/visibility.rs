//! Which theorems, and which functions through them, a list shows.

use super::{link::Linked, statement::StatementState, symbols::Theorem};
use std::collections::HashMap;

/// Which theorems are listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatementFilter {
    #[default]
    All,
    /// Only theorems whose statement is not the accepted one.
    Pending,
}

/// The pending filter needs a ready check; without one everything is shown.
pub fn filter_applies(filter: StatementFilter, ready: bool) -> bool {
    filter == StatementFilter::Pending && ready
}

/// With the filter on, a theorem is hidden only when it is known to be unchanged. A theorem
/// the check has no state for is never hidden.
pub fn theorem_shown(filtered: bool, state: Option<StatementState>) -> bool {
    !(filtered && state == Some(StatementState::Unchanged))
}

/// `query` must already be lowercase. An empty one matches every theorem.
pub fn matches_query(theorem: &Theorem, query: &str) -> bool {
    query.is_empty()
        || theorem.name.to_lowercase().contains(query)
        || theorem.statement.to_lowercase().contains(query)
}

/// A theorem is listed when both the filter and the search let it.
pub fn theorem_listed(
    filtered: bool,
    state: Option<StatementState>,
    theorem: &Theorem,
    query: &str,
) -> bool {
    theorem_shown(filtered, state) && matches_query(theorem, query)
}

/// Indices of the functions the Lean list shows, in order. `states` is the name → state map of
/// a ready check, or `None` when there is none (pending, failed, no workspace): then every
/// function is visible whatever the filter says. Under `Pending` a function is visible iff one
/// of its linked theorems is not `Unchanged`; functions with no contract are hidden.
pub fn visible_functions(
    filter: StatementFilter,
    linked: &[Linked],
    states: Option<&HashMap<String, StatementState>>,
) -> Vec<usize> {
    match (filter, states) {
        (StatementFilter::Pending, Some(states)) => linked
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                l.contracts
                    .iter()
                    .any(|c| theorem_shown(true, states.get(&c.name).copied()))
            })
            .map(|(i, _)| i)
            .collect(),
        _ => (0..linked.len()).collect(),
    }
}

/// `visible_functions` narrowed by the search: with a query, a function stays only if one of
/// its theorems is listed.
pub fn listed_functions(
    filter: StatementFilter,
    linked: &[Linked],
    states: Option<&HashMap<String, StatementState>>,
    query: &str,
) -> Vec<usize> {
    let mut visible = visible_functions(filter, linked, states);
    if !query.is_empty() {
        let filtered = filter_applies(filter, states.is_some());
        visible.retain(|&index| {
            linked[index].contracts.iter().any(|t| {
                let state = states.and_then(|s| s.get(&t.name).copied());
                theorem_listed(filtered, state, t, query)
            })
        });
    }
    visible
}

/// The visible function closest to `selected`; the earlier one on a tie. `None` if none is visible.
pub fn nearest_visible(visible: &[usize], selected: usize) -> Option<usize> {
    visible
        .iter()
        .copied()
        .min_by_key(|&f| (f.abs_diff(selected), f))
}

/// Where the selection goes when a narrowed list (filter or search) hides it. `None` if it
/// stays: the list is not narrowed, it still shows the selection, or it shows nothing.
pub fn rehomed_selection(narrowed: bool, visible: &[usize], selected: usize) -> Option<usize> {
    if !narrowed || visible.contains(&selected) {
        return None;
    }
    nearest_visible(visible, selected)
}
