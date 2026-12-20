//! Freshness: a verdict describes the snapshot it was taken from. It turns `Stale`
//! when any snapshotted input is missing or differs now.
use super::verdict::{Status, Verdict};

/// Bytes of each input at snapshot time, keyed by project-relative path, in input order.
pub type Snapshot = Vec<(String, Vec<u8>)>;

/// What a run captured to judge its verdicts later. Opaque: callers judge verdicts through
/// [`Freshness::verdicts_against`] and never see the snapshot bytes.
#[derive(Debug)]
pub struct Freshness {
    snapshot: Snapshot,
}

impl Freshness {
    pub fn new(snapshot: Snapshot) -> Self {
        Self { snapshot }
    }

    /// `verdicts` as observed now. Each becomes `Stale` when a snapshotted input is
    /// missing or differs; otherwise they are returned unchanged.
    pub fn verdicts_against(
        &self,
        verdicts: &[Verdict],
        observe: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Vec<Verdict> {
        match first_change(&self.snapshot, observe) {
            None => verdicts.to_vec(),
            Some(changed) => mark_stale(verdicts, changed),
        }
    }
}

/// First snapshotted input whose observed bytes differ. A missing input counts as differing.
pub fn first_change<'a>(
    snapshot: &'a Snapshot,
    observe: impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<&'a str> {
    snapshot
        .iter()
        .find(|(rel, bytes)| observe(rel).as_ref() != Some(bytes))
        .map(|(rel, _)| rel.as_str())
}

/// Every verdict, marked stale and naming the input that changed.
pub fn mark_stale(verdicts: &[Verdict], changed: &str) -> Vec<Verdict> {
    verdicts
        .iter()
        .map(|v| Verdict {
            status: Status::Stale,
            detail: format!("input changed since snapshot: {changed}"),
            ..v.clone()
        })
        .collect()
}
