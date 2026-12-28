//! Freshness: a verdict describes the snapshot it was taken from. It turns `Stale`
//! when any snapshotted input is missing or differs now.
use super::verdict::Verdict;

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
pub fn first_change(
    snapshot: &Snapshot,
    observe: impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<&str> {
    snapshot
        .iter()
        .find(|(rel, bytes)| observe(rel).as_ref() != Some(bytes))
        .map(|(rel, _)| rel.as_str())
}

/// `verdicts` judged against the toolchain that produced them, known by its fingerprint.
/// `None` is a toolchain that could not be observed. Each verdict becomes `Stale` when the two
/// differ, so one that can no longer be observed, or only now can, counts as changed.
pub fn toolchain_against(
    verdicts: Vec<Verdict>,
    recorded: Option<&[u8]>,
    observed: Option<&[u8]>,
) -> Vec<Verdict> {
    if recorded == observed {
        return verdicts;
    }
    verdicts
        .iter()
        .map(|v| v.stale("toolchain changed since the run"))
        .collect()
}

/// Every verdict, marked stale and naming the input that changed.
pub fn mark_stale(verdicts: &[Verdict], changed: &str) -> Vec<Verdict> {
    verdicts
        .iter()
        .map(|v| v.stale(format!("input changed since snapshot: {changed}")))
        .collect()
}
