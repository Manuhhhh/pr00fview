//! Drift: which functions changed between two snapshots of per-function hashes.
//!
//! Pure comparison only. Core never computes a hash; the adapter does and hands it over as an
//! opaque [`ContentHash`]. Drift only says *which* function's text changed. It is not evidence
//! that a verdict can be reused: a callee or an imported proof may have changed elsewhere.
use std::collections::BTreeMap;

/// A function's content hash, opaque to core. Equal strings mean equal content.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentHash(pub String);

/// How a function differs between the previous and the current list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DriftKind {
    /// Present in both with a different hash.
    Changed,
    /// Present only in the current list.
    Added,
    /// Present only in the previous list.
    Removed,
}

/// One function that is not the same as before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drift {
    /// The function name.
    pub name: String,
    /// What happened to it.
    pub kind: DriftKind,
}

/// Compares `previous` with `current`, each a list of (function name, hash) in any order.
/// Unchanged functions are not listed; the result is sorted by name.
///
/// Duplicate names: the occurrence order is part of the identity. The n-th `f` in `previous`
/// is compared with the n-th `f` in `current`; surplus occurrences are `Added` or `Removed`.
/// Reordering two same-named functions therefore reports them `Changed`. Entries for the same
/// name appear in occurrence order. Input order across different names never matters.
pub fn drift(previous: &[(String, ContentHash)], current: &[(String, ContentHash)]) -> Vec<Drift> {
    let before = index(previous);
    let after = index(current);
    let mut keys: Vec<&(&str, usize)> = before.keys().chain(after.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter_map(|key| {
            let kind = match (before.get(key), after.get(key)) {
                (Some(a), Some(b)) if a == b => return None,
                (Some(_), Some(_)) => DriftKind::Changed,
                (None, Some(_)) => DriftKind::Added,
                (Some(_), None) => DriftKind::Removed,
                (None, None) => return None,
            };
            Some(Drift {
                name: key.0.to_string(),
                kind,
            })
        })
        .collect()
}

/// Hashes keyed by (name, occurrence number starting at 0).
fn index(items: &[(String, ContentHash)]) -> BTreeMap<(&str, usize), &ContentHash> {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (name, hash) in items {
        let n = seen.entry(name.as_str()).or_insert(0);
        out.insert((name.as_str(), *n), hash);
        *n += 1;
    }
    out
}
