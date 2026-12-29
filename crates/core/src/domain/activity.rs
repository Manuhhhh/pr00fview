//! What may run at a given moment.

/// Save, Lean verification and provider execution never overlap, including read-back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Saving,
    Verifying,
    Executing,
}

impl Activity {
    pub fn start(&mut self, next: Self) -> bool {
        if *self != Self::Idle {
            return false;
        }
        *self = next;
        true
    }
}

/// A run starts only with all its inputs, when neither a save nor a run is in progress.
pub fn may_start(has_root: bool, missing: Option<&str>, activity: Activity) -> bool {
    has_root && missing.is_none() && activity == Activity::Idle
}
