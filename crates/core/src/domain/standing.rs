//! What a reviewer sees for a contract: the verdict of a run folded together with what the
//! scanner saw, and the worst-of rule that summarizes a function. Pure: no I/O.
use super::{
    symbols::Theorem,
    verdict::{Status, Verdict},
};

/// State of one theorem. `Unverified` means no run has judged it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Unverified,
    Proved,
    HasSorry,
    Failed,
    Stale,
}

impl Standing {
    /// Higher is worse: Failed > HasSorry > Stale > Unverified > Proved.
    fn severity(self) -> u8 {
        match self {
            Self::Proved => 0,
            Self::Unverified => 1,
            Self::Stale => 2,
            Self::HasSorry => 3,
            Self::Failed => 4,
        }
    }

    fn worse(self, other: Self) -> Self {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }
}

impl From<Status> for Standing {
    fn from(status: Status) -> Self {
        match status {
            Status::Proved => Self::Proved,
            Status::HasSorry => Self::HasSorry,
            Status::Failed => Self::Failed,
            Status::Stale => Self::Stale,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractState {
    pub standing: Standing,
    /// First line of the cause for `Failed` and `Stale`; empty otherwise.
    pub detail: String,
}

/// The state of `theorem` given the verdict of the current run, if any. A `sorry` the scanner
/// found keeps the theorem at `HasSorry` at least, so contradictory evidence never reads
/// as `Proved`.
pub fn contract_state(theorem: &Theorem, verdict: Option<&Verdict>) -> ContractState {
    let from_scan = if theorem.has_sorry {
        Standing::HasSorry
    } else {
        Standing::Unverified
    };
    let Some(verdict) = verdict else {
        return ContractState {
            standing: from_scan,
            detail: String::new(),
        };
    };
    let judged = Standing::from(verdict.status());
    let standing = if theorem.has_sorry {
        judged.worse(from_scan)
    } else {
        judged
    };
    let detail = match verdict.status() {
        Status::Failed | Status::Stale => first_line(verdict.detail()).to_string(),
        Status::Proved | Status::HasSorry => String::new(),
    };
    ContractState { standing, detail }
}

pub fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

/// State of one function: no linked theorem, or the worst state among them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionState {
    NoContract,
    Contracts(Standing),
}

impl FunctionState {
    pub fn worst_of(contracts: &[ContractState]) -> Self {
        contracts
            .iter()
            .map(|c| c.standing)
            .reduce(Standing::worse)
            .map_or(Self::NoContract, Self::Contracts)
    }
}

/// Functions of one file by state. `pending` counts stale and unverified ones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Coverage {
    pub proved: usize,
    pub sorry: usize,
    pub failed: usize,
    pub pending: usize,
    pub uncovered: usize,
}

impl Coverage {
    pub fn of(functions: &[FunctionState]) -> Self {
        let mut total = Self::default();
        for state in functions {
            let slot = match state {
                FunctionState::NoContract => &mut total.uncovered,
                FunctionState::Contracts(Standing::Proved) => &mut total.proved,
                FunctionState::Contracts(Standing::HasSorry) => &mut total.sorry,
                FunctionState::Contracts(Standing::Failed) => &mut total.failed,
                FunctionState::Contracts(Standing::Stale | Standing::Unverified) => {
                    &mut total.pending
                }
            };
            *slot += 1;
        }
        total
    }
}

/// Verdicts of a run by status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub proved: usize,
    pub sorry: usize,
    pub failed: usize,
    pub stale: usize,
}

impl Tally {
    pub fn of(verdicts: &[Verdict]) -> Self {
        let mut total = Self::default();
        for v in verdicts {
            match v.status() {
                Status::Proved => total.proved += 1,
                Status::HasSorry => total.sorry += 1,
                Status::Failed => total.failed += 1,
                Status::Stale => total.stale += 1,
            }
        }
        total
    }
}
