//! What ties background answers to the review on screen: the epochs that tell a late
//! answer from a current one, and the evidence each change invalidates. No GPUI here.
use super::*;

#[derive(Default)]
pub(super) struct Evidence {
    pub(super) verdicts: Vec<Verdict>,
    pub(super) run: Option<RunSummary>,
    pub(super) needs_run: bool,
    /// The inputs on disk are being compared again: nothing is current until it ends.
    pub(super) checking: bool,
}

impl Evidence {
    pub(super) fn refresh(&mut self, verdicts: Vec<Verdict>) {
        if !self.needs_run {
            self.verdicts = verdicts;
        }
    }

    pub(super) fn invalidate_after_save(&mut self) {
        self.needs_run = true;
    }

    pub(super) fn record_run(&mut self, done: Verification) {
        self.verdicts = done.verdicts;
        self.run = Some(done.summary);
        self.needs_run = false;
        self.checking = false;
    }

    /// Mask the standing without changing the stored verdict, axioms or diagnostics.
    pub(super) fn visible(
        &self,
        activity: Activity,
        dirty: bool,
        review_outdated: bool,
    ) -> Cow<'_, [Verdict]> {
        let reason = if dirty {
            tr("Hay cambios sin guardar", "Unsaved changes")
        } else if review_outdated {
            tr("La revisión no está actualizada", "Review is out of date")
        } else if activity == Activity::Saving || self.needs_run {
            tr(
                "El guardado requiere volver a verificar",
                "Verify again after saving",
            )
        } else if self.checking {
            tr(
                "Comprobando si cambiaron las entradas",
                "Checking whether inputs changed",
            )
        } else {
            return Cow::Borrowed(&self.verdicts);
        };
        let mut visible = self.verdicts.clone();
        for verdict in &mut visible {
            let detail = match verdict.detail() {
                "" => reason,
                kept => kept,
            };
            *verdict = verdict.stale(detail);
        }
        Cow::Owned(visible)
    }
}

/// Where the session was when a background job began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Ticket {
    workspace: u64,
    epoch: u64,
}

#[derive(Default)]
pub(super) struct ReviewSession {
    /// Bumped by every request to open, so a slow answer cannot replace a newer one.
    open: u64,
    /// Bumped when a workspace opens: a run or analysis of another one is dropped.
    workspace: u64,
    /// Guards the arrival of what the providers found for the open file.
    gather: u64,
    /// Bumped by every statement check or accept so a slow answer cannot replace a newer one.
    statements: u64,
    /// Bumped when the verdicts change: an older refresh cannot replace them.
    verdicts: u64,
    evidence: Evidence,
    /// Saved, invalidated evidence for other roots, retained until they are rechecked.
    parked: HashMap<PathBuf, Evidence>,
    /// A `refresh` is under way, and another was asked meanwhile. At most one runs: each
    /// walks the toolchain, and one overtaken by a later request is dropped.
    rejudging: bool,
    rejudge_again: bool,
    /// A reload or compare-before-write could not confirm the displayed review.
    outdated: bool,
}

impl ReviewSession {
    pub(super) fn evidence(&self) -> &Evidence {
        &self.evidence
    }

    pub(super) fn workspace(&self) -> u64 {
        self.workspace
    }

    /// The latest request to open, without asking for one.
    pub(super) fn open_epoch(&self) -> u64 {
        self.open
    }

    /// Supersedes every request to open still on its way.
    pub(super) fn begin_open(&mut self) -> u64 {
        self.open += 1;
        self.open
    }

    pub(super) fn begin_gather(&mut self) -> Ticket {
        self.gather += 1;
        self.ticket(self.gather)
    }

    pub(super) fn is_current_gather(&self, ticket: Ticket) -> bool {
        ticket == self.ticket(self.gather)
    }

    /// Supersedes any statement check in flight.
    pub(super) fn begin_statements(&mut self) -> Ticket {
        self.statements += 1;
        self.ticket(self.statements)
    }

    pub(super) fn is_current_statements(&self, ticket: Ticket) -> bool {
        ticket == self.ticket(self.statements)
    }

    pub(super) fn verdict_ticket(&self) -> Ticket {
        self.ticket(self.verdicts)
    }

    /// A save, a run or another workspace since the ticket has the last word.
    pub(super) fn is_current_verdicts(&self, ticket: Ticket) -> bool {
        ticket == self.verdict_ticket()
    }

    pub(super) fn record_run(&mut self, done: Verification) {
        self.evidence.record_run(done);
        self.verdicts += 1;
    }

    /// Something was written: the last run no longer covers what is on disk.
    pub(super) fn invalidate_after_save(&mut self) {
        self.evidence.invalidate_after_save();
        self.verdicts += 1;
    }

    /// Late answers for `previous` must not reach `next`. Evidence waiting for a new run is\nkept for when its root comes back.
    pub(super) fn enter_workspace(&mut self, previous: Option<&Path>, next: Option<&Path>) {
        // Restore after parking the old evidence so even reopening this
        // same root cannot clear its pending manual recheck.
        let evidence = std::mem::take(&mut self.evidence);
        if evidence.needs_run
            && let Some(previous) = previous
        {
            self.parked.insert(previous.to_owned(), evidence);
        }
        self.evidence = next
            .and_then(|root| self.parked.remove(root))
            .unwrap_or_default();
        self.workspace += 1;
        self.gather += 1;
        self.verdicts += 1;
        self.outdated = false;
    }

    pub(super) fn set_review_outdated(&mut self, outdated: bool) {
        self.outdated = outdated;
    }

    /// The verdicts as they may be shown now.
    pub(super) fn visible(&self, activity: Activity, dirty: bool) -> Cow<'_, [Verdict]> {
        self.evidence.visible(activity, dirty, self.outdated)
    }

    /// Masks the verdicts until the inputs are compared again. `None` when nothing has to be\nstarted: a comparison already runs, or there is no workspace.
    pub(super) fn begin_rejudge(&mut self, has_root: bool) -> Option<Ticket> {
        self.evidence.checking = true;
        if self.rejudging {
            self.rejudge_again = true;
            return None;
        }
        if !has_root {
            self.evidence.checking = false;
            return None;
        }
        self.rejudging = true;
        Some(self.verdict_ticket())
    }

    /// Takes the answer of a comparison. `true` when another was asked meanwhile: this one\nis dropped and the caller starts again.
    pub(super) fn finish_rejudge(
        &mut self,
        ticket: Ticket,
        verdicts: Option<Vec<Verdict>>,
    ) -> bool {
        self.rejudging = false;
        if std::mem::take(&mut self.rejudge_again) {
            return true;
        }
        if self.is_current_verdicts(ticket)
            && let Some(verdicts) = verdicts
        {
            self.evidence.refresh(verdicts);
        }
        self.evidence.checking = false;
        false
    }

    fn ticket(&self, epoch: u64) -> Ticket {
        Ticket {
            workspace: self.workspace,
            epoch,
        }
    }
}

#[cfg(test)]
impl ReviewSession {
    pub(super) fn review_outdated(&self) -> bool {
        self.outdated
    }
}

/// Helpers of the window regressions, which run only on Linux.
#[cfg(all(test, target_os = "linux"))]
impl ReviewSession {
    pub(super) fn with_evidence(evidence: Evidence) -> Self {
        Self {
            evidence,
            ..Self::default()
        }
    }

    pub(super) fn verdict_epoch(&self) -> u64 {
        self.verdicts
    }

    pub(super) fn rejudging(&self) -> bool {
        self.rejudging
    }

    pub(super) fn bump_workspace(&mut self) {
        self.workspace += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::{
        application::standing::CacheNote,
        domain::verdict::{Status, grade},
    };

    fn verdict() -> Verdict {
        grade("demo.ok", Vec::new())
    }

    fn run(verdicts: Vec<Verdict>) -> Verification {
        Verification {
            verdicts,
            summary: RunSummary {
                finished_at: 60,
                cache: CacheNote::Miss,
                error: None,
            },
        }
    }

    fn statuses(session: &ReviewSession) -> Vec<Status> {
        let visible = session.visible(Activity::Idle, false);
        visible.iter().map(Verdict::status).collect()
    }

    #[test]
    fn only_the_latest_open_request_is_current() {
        let mut session = ReviewSession::default();
        let first = session.begin_open();
        assert_eq!(session.open_epoch(), first);
        let second = session.begin_open();
        assert_ne!(session.open_epoch(), first);
        assert_eq!(session.open_epoch(), second);
    }

    #[test]
    fn a_newer_request_or_another_workspace_drops_gathered_answers() {
        let mut session = ReviewSession::default();
        let first = session.begin_gather();
        let second = session.begin_gather();
        assert!(!session.is_current_gather(first));
        assert!(session.is_current_gather(second));
        session.enter_workspace(None, None);
        assert!(!session.is_current_gather(second));
    }

    #[test]
    fn a_newer_statement_request_or_another_workspace_drops_the_check() {
        let mut session = ReviewSession::default();
        let first = session.begin_statements();
        let second = session.begin_statements();
        assert!(!session.is_current_statements(first));
        assert!(session.is_current_statements(second));
        session.enter_workspace(None, None);
        assert!(!session.is_current_statements(second));
    }

    #[test]
    fn a_save_a_run_and_another_workspace_supersede_verdict_answers() {
        let mut session = ReviewSession::default();
        let before_save = session.verdict_ticket();
        session.invalidate_after_save();
        assert!(!session.is_current_verdicts(before_save));
        let before_run = session.verdict_ticket();
        session.record_run(run(vec![verdict()]));
        assert!(!session.is_current_verdicts(before_run));
        let before_move = session.verdict_ticket();
        session.enter_workspace(None, None);
        assert!(!session.is_current_verdicts(before_move));
    }

    #[test]
    fn a_save_stales_the_evidence_until_the_next_run_even_if_refreshed() {
        let mut session = ReviewSession::default();
        session.record_run(run(vec![verdict()]));
        session.invalidate_after_save();
        let ticket = session.begin_rejudge(true).unwrap();
        assert!(!session.finish_rejudge(ticket, Some(vec![verdict()])));
        assert_eq!(statuses(&session), [Status::Stale]);
        session.record_run(run(vec![verdict()]));
        assert_eq!(statuses(&session), [Status::Proved]);
    }

    #[test]
    fn evidence_waiting_for_a_run_returns_with_its_workspace_only() {
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        let mut session = ReviewSession::default();
        session.enter_workspace(None, Some(a));
        session.record_run(run(vec![verdict()]));
        session.invalidate_after_save();
        session.enter_workspace(Some(a), Some(b));
        assert!(statuses(&session).is_empty());
        session.enter_workspace(Some(b), Some(a));
        assert_eq!(statuses(&session), [Status::Stale]);
        session.enter_workspace(Some(a), Some(a));
        assert_eq!(statuses(&session), [Status::Stale]);
    }

    #[test]
    fn evidence_that_needs_no_run_is_forgotten_with_its_workspace() {
        let a = Path::new("/a");
        let mut session = ReviewSession::default();
        session.record_run(run(vec![verdict()]));
        session.enter_workspace(Some(a), None);
        session.enter_workspace(None, Some(a));
        assert!(statuses(&session).is_empty());
    }

    #[test]
    fn an_unconfirmed_review_is_stale_until_the_workspace_changes() {
        let mut session = ReviewSession::default();
        session.record_run(run(vec![verdict()]));
        session.set_review_outdated(true);
        assert_eq!(statuses(&session), [Status::Stale]);
        session.enter_workspace(None, None);
        assert!(!session.review_outdated());
    }

    #[test]
    fn verdicts_are_masked_while_comparing_and_only_the_last_request_answers() {
        let mut session = ReviewSession::default();
        session.record_run(run(vec![verdict()]));
        let first = session.begin_rejudge(true).unwrap();
        assert_eq!(statuses(&session), [Status::Stale]);
        assert!(session.begin_rejudge(true).is_none());
        assert!(session.finish_rejudge(first, Some(Vec::new())));
        assert_eq!(statuses(&session), [Status::Stale]);
        let again = session.begin_rejudge(true).unwrap();
        assert!(!session.finish_rejudge(again, None));
        assert_eq!(statuses(&session), [Status::Proved]);
    }

    #[test]
    fn a_comparison_overtaken_by_a_run_keeps_the_run() {
        let mut session = ReviewSession::default();
        let ticket = session.begin_rejudge(true).unwrap();
        session.record_run(run(vec![verdict()]));
        assert!(!session.finish_rejudge(ticket, Some(Vec::new())));
        assert_eq!(statuses(&session), [Status::Proved]);
    }

    #[test]
    fn without_a_workspace_nothing_is_compared_or_left_masked() {
        let mut session = ReviewSession::default();
        session.record_run(run(vec![verdict()]));
        assert!(session.begin_rejudge(false).is_none());
        assert_eq!(statuses(&session), [Status::Proved]);
    }
}
