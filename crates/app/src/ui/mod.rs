//! GPUI presentation of a review. Consumes review data without reading files or running Lean.
mod editor;
#[cfg(all(test, target_os = "linux"))]
mod editor_regressions;
mod panes;
mod style;

use std::{
    borrow::Cow,
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::cli::Mode;
use editor::Editor;
use gpui::{
    App, Application, Bounds, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, ListAlignment, ListOffset, ListState, Modifiers, PathPromptOptions,
    ScrollStrategy, SharedString, TitlebarOptions, UniformListScrollHandle, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use proofview_core::{
    application::{
        review::Review,
        save::SaveError,
        standing::{ReviewStates, RunSummary, SUFFICIENCY_NOTE, review_states, run_line},
        statements::StatementCheck,
        workspace::Target,
    },
    domain::{
        link::Linked,
        standing::{Coverage, FunctionState, Standing, Tally},
        statement::StatementState,
        verdict::{Status, Verdict},
    },
};
use style::*;

/// Blocking capabilities supplied by the composition root. The window runs them on the
/// background executor and never touches the filesystem itself.
pub struct Services {
    pub discover: Discover,
    pub load: Load,
    /// The first required item missing from a workspace root, if any.
    pub availability: Availability,
    /// Runs the verification. Blocking; never called on the GPUI thread.
    pub verify: Verify,
    /// Verdicts of the last run in this root as observed now; `None` when there is no run.
    pub refresh: Refresh,
    /// Writes the edited text over a Rust file if the disk still holds the persisted baseline.
    /// Blocking; never called on the GPUI thread.
    pub save: Save,
    /// Compares and accepts theorem statements. Blocking; never called on the GPUI thread.
    pub statements: StatementServices,
}

/// The blocking operations on the accepted statements of one target. `root` is the
/// workspace root; the composition root derives the baseline key from it and the target.
pub struct StatementServices {
    pub check: CheckStatements,
    pub accept: AcceptStatements,
    pub accept_one: AcceptOneStatement,
    pub undo: UndoStatements,
    pub revoke_one: RevokeOneStatement,
    pub clear_all: ClearStatements,
}

pub type CheckStatements =
    Arc<dyn Fn(&Path, &Target) -> Result<StatementCheck, String> + Send + Sync>;
/// Stores exactly the snapshot the given check compared.
pub type AcceptStatements =
    Arc<dyn Fn(&Path, &Target, &StatementCheck) -> Result<(), String> + Send + Sync>;

/// Accepts only the named theorem (or disappeared name) of the given check; refuses when the
/// stored baseline is no longer the one the check compared.
pub type AcceptOneStatement =
    Arc<dyn Fn(&Path, &Target, &StatementCheck, &str) -> Result<(), String> + Send + Sync>;

/// Takes only the named theorem out of the accepted statements of the given check; refuses
/// when the stored baseline is no longer the one the check compared. Undone by `undo`.
pub type RevokeOneStatement =
    Arc<dyn Fn(&Path, &Target, &StatementCheck, &str) -> Result<(), String> + Send + Sync>;

/// Removes every acceptance of the target, leaving it with no baseline; refuses when the
/// stored baseline is no longer the one the check compared. Undone by `undo`.
pub type ClearStatements =
    Arc<dyn Fn(&Path, &Target, &StatementCheck) -> Result<(), String> + Send + Sync>;

/// Restores what the last acceptance replaced (one level, kept on disk).
pub type UndoStatements = Arc<dyn Fn(&Path, &Target) -> Result<(), String> + Send + Sync>;

/// What a finished run reports, with the verdicts already judged against the inputs now.
pub struct Verification {
    pub verdicts: Vec<Verdict>,
    pub summary: RunSummary,
}

pub type Availability = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;
pub type Verify = Arc<dyn Fn(&Path) -> Verification + Send + Sync>;
pub type Refresh = Arc<dyn Fn(&Path) -> Option<Vec<Verdict>> + Send + Sync>;

/// `(open workspace root, path, persisted baseline, edited text)`.
/// The root is absent only in explicit file mode.
pub type Save =
    Arc<dyn Fn(Option<&Path>, &Path, &str, &str) -> Result<(), SaveError> + Send + Sync>;

pub type Discover = Arc<dyn Fn(&Path) -> io::Result<Vec<Target>> + Send + Sync>;
pub type Load = Arc<dyn Fn(&Target) -> io::Result<Review> + Send + Sync>;

#[derive(Clone, Copy, PartialEq)]
enum View {
    Rust,
    Both,
    Lean,
}

/// Save and verification are mutually exclusive, including save read-back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Activity {
    Idle,
    Saving,
    Verifying,
}

impl Activity {
    fn start(&mut self, next: Self) -> bool {
        if *self != Self::Idle {
            return false;
        }
        *self = next;
        true
    }
}

#[derive(Default)]
struct Evidence {
    verdicts: Vec<Verdict>,
    run: Option<RunSummary>,
    needs_run: bool,
}

impl Evidence {
    fn refresh(&mut self, verdicts: Vec<Verdict>) {
        if !self.needs_run {
            self.verdicts = verdicts;
        }
    }

    fn invalidate_after_save(&mut self) {
        self.needs_run = true;
    }

    fn record_run(&mut self, done: Verification) {
        self.verdicts = done.verdicts;
        self.run = Some(done.summary);
        self.needs_run = false;
    }

    /// Mask the standing without changing the stored verdict, axioms or diagnostics.
    fn visible(
        &self,
        activity: Activity,
        dirty: bool,
        review_outdated: bool,
    ) -> Cow<'_, [Verdict]> {
        let reason = if dirty {
            "Hay cambios sin guardar"
        } else if review_outdated {
            "La revisión no está actualizada"
        } else if activity == Activity::Saving || self.needs_run {
            "El guardado requiere volver a verificar"
        } else {
            return Cow::Borrowed(&self.verdicts);
        };
        let mut visible = self.verdicts.clone();
        for verdict in &mut visible {
            verdict.status = Status::Stale;
            if verdict.detail.is_empty() {
                verdict.detail = reason.into();
            }
        }
        Cow::Owned(visible)
    }
}

/// What the accepted statements say about the open file. A dimension of its own: it never
/// feeds `Standing`, `Coverage` or `review_states`. Computed off the UI thread when a review
/// is shown or statements are accepted; rendering only reads it.
#[derive(Debug, Default, PartialEq, Eq)]
enum StatementsView {
    /// Not computed yet, being computed, or nothing is open: no badges.
    #[default]
    Pending,
    /// Explicit-files mode: there is no workspace to keep a baseline in.
    NoWorkspace,
    /// The check failed; never read as unchanged.
    Failed(String),
    Ready(Box<StatementsReady>),
}

#[derive(Debug, PartialEq, Eq)]
struct StatementsReady {
    /// What was compared; accepting stores exactly this.
    check: StatementCheck,
    states: HashMap<String, StatementState>,
    summary: StatementSummary,
}

/// Counters of one check, by state, plus the accepted names that disappeared.
#[derive(Debug, Default, PartialEq, Eq)]
struct StatementSummary {
    theorems: usize,
    no_baseline: usize,
    changed: usize,
    new: usize,
    ambiguous: usize,
    removed: Vec<String>,
}

/// State by theorem name. A name that appears more than once cannot be compared, so it is
/// `Ambiguous` whatever each occurrence said.
fn statement_states(check: &StatementCheck) -> HashMap<String, StatementState> {
    let mut states = HashMap::new();
    for (name, state) in check.names.iter().zip(&check.report.theorems) {
        states
            .entry(name.clone())
            .and_modify(|s| *s = StatementState::Ambiguous)
            .or_insert(*state);
    }
    states
}

impl StatementSummary {
    fn of(check: &StatementCheck) -> Self {
        let mut summary = Self {
            theorems: check.report.theorems.len(),
            removed: check.report.removed.clone(),
            ..Self::default()
        };
        for state in &check.report.theorems {
            match state {
                StatementState::NoBaseline => summary.no_baseline += 1,
                StatementState::Changed => summary.changed += 1,
                StatementState::New => summary.new += 1,
                StatementState::Ambiguous => summary.ambiguous += 1,
                StatementState::Unchanged => {}
            }
        }
        summary
    }
}

fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl StatementsView {
    fn from_result(result: Result<StatementCheck, String>) -> Self {
        match result {
            Ok(check) => Self::Ready(Box::new(StatementsReady {
                states: statement_states(&check),
                summary: StatementSummary::of(&check),
                check,
            })),
            Err(reason) => Self::Failed(reason),
        }
    }

    /// The badge of the theorem called `name`; none while pending or unavailable.
    fn state_of(&self, name: &str) -> Option<StatementState> {
        match self {
            Self::Ready(ready) => ready.states.get(name).copied(),
            _ => None,
        }
    }

    /// Counters for the Lean heading, e.g. `1 cambió · 2 nuevos`.
    fn heading_note(&self) -> Option<String> {
        let Self::Ready(ready) = self else {
            return None;
        };
        let s = &ready.summary;
        if s.theorems == 0 && s.removed.is_empty() {
            return None;
        }
        if s.no_baseline == s.theorems && s.theorems > 0 {
            return Some("sin base".into());
        }
        let parts: Vec<String> = [
            (s.changed, "cambió", "cambiaron"),
            (s.new, "nuevo", "nuevos"),
            (s.removed.len(), "desaparecido", "desaparecidos"),
            (s.ambiguous, "ambiguo", "ambiguos"),
        ]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| counted(n, one, many))
        .collect();
        Some(if parts.is_empty() {
            "sin cambios".into()
        } else {
            parts.join(" · ")
        })
    }

    /// Accepted names with no current theorem, for the block above the Lean list.
    fn removed_note(&self) -> Option<String> {
        let Self::Ready(ready) = self else {
            return None;
        };
        removed_text(&ready.summary.removed)
    }

    /// The disappeared names that offer «Aceptar»; empty unless the check is ready.
    fn removed_offered(&self) -> Vec<String> {
        match self {
            Self::Ready(ready) => removed_shown(&ready.summary.removed).to_vec(),
            _ => Vec::new(),
        }
    }

    /// Footer text when there is nothing to badge: the reason, never "sin cambios".
    fn footer_note(&self) -> Option<String> {
        match self {
            Self::NoWorkspace => Some("Enunciados no disponibles: sin workspace".into()),
            Self::Failed(reason) => Some(format!("Enunciados: {reason}")),
            Self::Pending | Self::Ready(_) => None,
        }
    }
}

/// Most disappeared names listed (and given a button); the rest are only counted.
const REMOVED_SHOWN: usize = 5;

/// The names that get a button.
fn removed_shown(removed: &[String]) -> &[String] {
    &removed[..removed.len().min(REMOVED_SHOWN)]
}

/// `Desaparecidos: a, b, c`, naming at most five.
fn removed_text(removed: &[String]) -> Option<String> {
    const SHOWN: usize = REMOVED_SHOWN;
    if removed.is_empty() {
        return None;
    }
    let names = removed
        .iter()
        .take(SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    Some(match removed.len().saturating_sub(SHOWN) {
        0 => format!("Desaparecidos: {names}"),
        more => format!("Desaparecidos: {names} y {more} más"),
    })
}

/// Accepting needs a workspace, a successful check, and no save or run in progress.
fn may_accept(has_root: bool, statements: &StatementsView, activity: Activity) -> bool {
    has_root && matches!(statements, StatementsView::Ready(_)) && activity == Activity::Idle
}

/// A theorem offers «Aceptar» when its statement is not the accepted one. An ambiguous name
/// has no single statement to accept.
fn offers_accept(state: StatementState) -> bool {
    matches!(
        state,
        StatementState::Changed | StatementState::New | StatementState::NoBaseline
    )
}

/// Accepting one needs what accepting all needs, and a name that is pending: a theorem that
/// offers «Aceptar» or one of the first disappeared names.
fn may_accept_one(
    has_root: bool,
    statements: &StatementsView,
    activity: Activity,
    name: &str,
) -> bool {
    may_accept(has_root, statements, activity)
        && (statements.state_of(name).is_some_and(offers_accept)
            || statements.removed_offered().iter().any(|n| n == name))
}

fn accepted_one_notice(name: &str) -> String {
    format!("Aceptado {name}")
}

fn accept_one_failed_notice(name: &str, reason: &str) -> String {
    format!("No se pudo aceptar {name}: {reason}")
}

/// A theorem offers «Quitar» when the baseline holds an entry for it. A new or baseline-less
/// theorem has nothing to take out, and an ambiguous name has no single entry.
fn offers_revoke(state: StatementState) -> bool {
    matches!(state, StatementState::Unchanged | StatementState::Changed)
}

/// Revoking one needs what accepting needs, and a name that has an accepted entry.
fn may_revoke(has_root: bool, statements: &StatementsView, activity: Activity, name: &str) -> bool {
    may_accept(has_root, statements, activity)
        && statements.state_of(name).is_some_and(offers_revoke)
}

/// Clearing needs what accepting needs, and a baseline to remove (an empty one counts).
fn may_clear(has_root: bool, statements: &StatementsView, activity: Activity) -> bool {
    may_accept(has_root, statements, activity)
        && matches!(statements, StatementsView::Ready(ready) if ready.check.baseline.is_some())
}

/// What a press of «Quitar todas las aceptaciones» does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClearStep {
    /// Not available now: nothing happens.
    Ignore,
    /// First press: wait for a second one.
    Arm,
    /// Second press: remove every acceptance.
    Run,
}

fn clear_step(available: bool, armed: bool) -> ClearStep {
    match (available, armed) {
        (false, _) => ClearStep::Ignore,
        (true, false) => ClearStep::Arm,
        (true, true) => ClearStep::Run,
    }
}

fn clear_label(armed: bool) -> &'static str {
    if armed {
        "¿Seguro? Quitar todas"
    } else {
        "Quitar todas las aceptaciones"
    }
}

fn revoked_notice(name: &str) -> String {
    format!("Aceptación de {name} quitada")
}

fn revoke_failed_notice(name: &str, reason: &str) -> String {
    format!("No se pudo quitar la aceptación de {name}: {reason}")
}

fn cleared_notice() -> String {
    "Aceptaciones quitadas".into()
}

fn clear_failed_notice(reason: &str) -> String {
    format!("No se pudieron quitar las aceptaciones: {reason}")
}

/// Undoing needs what accepting needs, plus an acceptance to go back from.
fn may_undo(has_root: bool, statements: &StatementsView, activity: Activity) -> bool {
    has_root
        && matches!(statements, StatementsView::Ready(ready) if ready.check.can_undo)
        && activity == Activity::Idle
}

fn is_undo_key(key: &str) -> bool {
    key == "z"
}

fn undone_notice() -> String {
    "Aceptación deshecha".into()
}

fn undo_failed_notice(reason: &str) -> String {
    format!("No se pudo deshacer: {reason}")
}

fn is_accept_key(key: &str) -> bool {
    key == "a"
}

fn accepted_notice(count: usize) -> String {
    match count {
        1 => "Aceptado 1 enunciado".into(),
        n => format!("Aceptados {n} enunciados"),
    }
}

fn accept_failed_notice(reason: &str) -> String {
    format!("No se pudieron aceptar los enunciados: {reason}")
}

struct ReviewView {
    services: Arc<Services>,
    root: Option<PathBuf>,
    targets: Vec<Target>,
    current: Option<usize>,
    /// Message for the last workspace or file that could not be loaded.
    notice: Option<String>,
    /// Bumped by every request so a slow answer cannot replace a newer one.
    epoch: u64,
    review: Review,
    /// `review.source` split once per load, so a frame clones handles instead of text.
    lines: Vec<SharedString>,
    /// GPUI highlights built once per load from the review's spans: one entry per line.
    line_styles: Vec<Highlights>,
    /// `[function][contract]`: highlights over the whole statement text.
    statement_styles: Vec<Vec<Highlights>>,
    /// Key `c`: the colors of the installed theme, or the plain monochrome look.
    colors: bool,
    evidence: Evidence,
    /// Saved, invalidated evidence for other roots, retained until they are rechecked.
    invalidated_evidence: HashMap<PathBuf, Evidence>,
    /// Review and visible evidence for the current frame.
    states: ReviewStates,
    activity: Activity,
    /// A reload or compare-before-write could not confirm the displayed review.
    review_outdated: bool,
    /// First missing verification input of the open workspace.
    missing: Option<String>,
    /// Bumped when a workspace opens: a run or analysis of another one is dropped.
    workspace: u64,
    /// Bumped when a run finishes: an older refresh cannot replace its verdicts.
    verdict_epoch: u64,
    /// Reviews already loaded, by target index, for the counters in the file list.
    analysed: HashMap<usize, Review>,
    mono: &'static str,
    view: View,
    selected: usize,
    /// Scroll of the Rust viewer (fixed-height rows).
    code: UniformListScrollHandle,
    /// Scroll and measured heights of the Lean groups; one item per linked function.
    contracts: ListState,
    /// Function index that starts on each source line (index 0 = line 1).
    function_at: Vec<Option<usize>>,
    focus: FocusHandle,
    /// Draft of the open Rust file, kept while the user leaves edit mode. Written only by `save`.
    editor: Option<Draft>,
    /// Key `e`: the editor replaces the source pane and takes every key.
    editing: bool,
    /// The review window must take the keyboard back on the next frame.
    refocus: bool,
    /// Statement states of the open file, precomputed; render only reads them.
    statements: StatementsView,
    /// Bumped by every statement check or accept so a slow answer cannot replace a newer one.
    statements_epoch: u64,
    /// «Quitar todas las aceptaciones» was pressed once and waits for the confirming press.
    /// Any other action, key, file or workspace change or new check result clears it.
    confirm_clear: bool,
    /// The user's choice in the Lean pane. Not persisted; it acts only with a ready check.
    statement_filter: StatementFilter,
    /// Function index shown at each position of the Lean list. Recomputed only when the filter,
    /// the review or the statements result changes, never per frame; `contracts` has one item
    /// per entry. Every function while the filter does not act.
    visible: Vec<usize>,
    /// `visible` was computed with the pending filter acting (a ready check was in hand).
    filtered: bool,
}

/// The editor of one Rust file, with the path it was opened from.
struct Draft {
    rust: PathBuf,
    editor: Entity<Editor>,
    _observation: gpui::Subscription,
}

/// While editing, `Escape` is the only key the review handles; the rest is typing.
fn handled_while_editing(key: &str) -> bool {
    key == "escape"
}

/// `Ctrl+S` or `Cmd+S`, with no other modifier.
fn is_save_key(key: &str, modifiers: &Modifiers) -> bool {
    key == "s" && (modifiers.control || modifiers.platform) && !modifiers.shift && !modifiers.alt
}

const SAVED_NOTICE: &str = "Guardado";

/// Footer text when a save was refused or failed; the draft is untouched.
fn save_failed_notice(rust: &Path, error: &SaveError) -> String {
    format!("No se pudo guardar {}: {error}", rust.display())
}

/// Footer text when the file was written but the review could not be read back.
fn reload_failed_notice(rust: &Path, error: &io::Error) -> String {
    format!(
        "Guardado, pero no se pudo recargar {}: {error}",
        rust.display()
    )
}

/// A read-back is not authoritative if another writer replaced the saved text.
fn confirmed_reload(reloaded: io::Result<Review>, written: &str) -> io::Result<Review> {
    let review = reloaded?;
    if review.source != written {
        return Err(io::Error::other(
            "el contenido leído no coincide con lo guardado",
        ));
    }
    Ok(review)
}

/// Text next to the source heading: line count, plus `modificado` for an edited draft.
fn source_detail(lines: usize, modified: bool) -> String {
    let count = if lines == 1 {
        "1 línea".to_string()
    } else {
        format!("{lines} líneas")
    };
    if modified {
        format!("{count} · modificado")
    } else {
        count
    }
}

/// Shown when loading another file or workspace throws an edited draft away.
fn discarded_notice(rust: &Path) -> String {
    format!(
        "Se descartaron los cambios sin guardar de {}",
        rust.display()
    )
}

fn neighbor(index: usize, count: usize, step: isize) -> Option<usize> {
    index.checked_add_signed(step).filter(|&i| i < count)
}

/// Which theorems the Lean list shows. It only acts when the statements check is ready and
/// never persists between sessions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum StatementFilter {
    #[default]
    All,
    /// Only theorems whose statement is not the accepted one.
    Pending,
}

fn filter_label(filter: StatementFilter) -> &'static str {
    match filter {
        StatementFilter::All => "Todos",
        StatementFilter::Pending => "Pendientes",
    }
}

const EMPTY_FILTERED: &str = "Nada pendiente de aceptar";

/// With the filter on, a theorem is hidden only when it is known to be unchanged. A theorem
/// the check has no state for is never hidden.
fn theorem_shown(filtered: bool, state: Option<StatementState>) -> bool {
    !(filtered && state == Some(StatementState::Unchanged))
}

/// Indices of the functions the Lean list shows, in order. `states` is the name → state map of
/// a ready check, or `None` when there is none (pending, failed, no workspace): then every
/// function is visible whatever the filter says. Under `Pending` a function is visible iff one
/// of its linked theorems is not `Unchanged`; functions with no contract are hidden.
fn visible_functions(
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

/// The visible function closest to `selected`; the earlier one on a tie. `None` if none is visible.
fn nearest_visible(visible: &[usize], selected: usize) -> Option<usize> {
    visible
        .iter()
        .copied()
        .min_by_key(|&f| (f.abs_diff(selected), f))
}

/// The visible function one step from `selected`. A hidden `selected` (clicked in the Rust
/// pane) steps to the closest visible function on that side.
fn step_visible(visible: &[usize], selected: usize, step: isize) -> Option<usize> {
    match visible.iter().position(|&f| f == selected) {
        Some(pos) => neighbor(pos, visible.len(), step).map(|p| visible[p]),
        None if step > 0 => visible.iter().copied().find(|&f| f > selected),
        None => visible.iter().rev().copied().find(|&f| f < selected),
    }
}

/// Footer position: `Función k de n`, or `Función k de n (filtrado)` over the visible functions.
/// A selected function hidden by the filter has no position (`–`).
fn selection_text(
    filtered: bool,
    visible: &[usize],
    selected: usize,
    count: usize,
) -> Option<String> {
    if !filtered {
        return (count > 0).then(|| format!("Función {} de {count}", selected + 1));
    }
    let n = visible.len();
    (n > 0).then(|| match visible.iter().position(|&f| f == selected) {
        Some(pos) => format!("Función {} de {n} (filtrado)", pos + 1),
        None => format!("Función – de {n} (filtrado)"),
    })
}

/// A run starts only with all its inputs, when neither a save nor a run is in progress.
fn may_start(has_root: bool, missing: Option<&str>, activity: Activity) -> bool {
    has_root && missing.is_none() && activity == Activity::Idle
}

/// Why verification is not offered, if it is not.
fn unavailable(has_root: bool, missing: Option<&str>) -> Option<String> {
    match (has_root, missing) {
        (false, _) => Some("Verificación no disponible: sin workspace".into()),
        (true, Some(item)) => Some(format!("Verificación no disponible: falta {item}")),
        (true, None) => None,
    }
}

/// `✓2 !1 ✕0 ?3 ○4` as (text, color) pieces: proved, sorry, failed, stale or unverified, without contract.
fn coverage_parts(c: &Coverage) -> [(String, u32); 5] {
    let part = |state: FunctionState, glyph: &str, n: usize| {
        (format!("{glyph}{n}"), function_state_color(state))
    };
    let has = FunctionState::Contracts;
    [
        part(
            has(Standing::Proved),
            glyph_text(Standing::Proved),
            c.proved,
        ),
        part(
            has(Standing::HasSorry),
            glyph_text(Standing::HasSorry),
            c.sorry,
        ),
        part(
            has(Standing::Failed),
            glyph_text(Standing::Failed),
            c.failed,
        ),
        part(
            has(Standing::Unverified),
            glyph_text(Standing::Unverified),
            c.pending,
        ),
        part(FunctionState::NoContract, "○", c.uncovered),
    ]
}

#[cfg(test)]
fn coverage_text(c: &Coverage) -> String {
    let parts = coverage_parts(c).map(|(text, _)| text);
    parts.join(" ")
}

fn is_verify_key(key: &str) -> bool {
    key == "v"
}

fn empty_review() -> Review {
    Review {
        source: String::new(),
        linked: Vec::new(),
        source_spans: Vec::new(),
        statement_spans: Vec::new(),
    }
}

impl ReviewView {
    fn target(&self) -> Option<&Target> {
        self.current.and_then(|i| self.targets.get(i))
    }

    fn rust_label(&self) -> String {
        self.target()
            .map_or_else(String::new, |t| t.rust.display().to_string())
    }

    fn lean_label(&self) -> String {
        match self.target().map(|t| t.lean.as_slice()) {
            Some([only]) => only.display().to_string(),
            Some([]) => "Sin archivos Lean".into(),
            Some(many) => format!("{} archivos Lean", many.len()),
            None => String::new(),
        }
    }

    fn title(&self) -> String {
        match (self.target(), &self.root) {
            (Some(t), _) => t.module.clone(),
            (None, Some(root)) => root.display().to_string(),
            (None, None) => "Sin workspace".into(),
        }
    }

    fn pick_workspace(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Abrir workspace".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(root) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| this.open_workspace(root, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn open_workspace(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.activity == Activity::Saving {
            return;
        }
        self.confirm_clear = false;
        self.epoch += 1;
        let epoch = self.epoch;
        let discover = self.services.discover.clone();
        let searched = root.clone();
        let availability = self.services.availability.clone();
        let found = cx.background_executor().spawn(async move {
            let found = discover(&searched);
            (found, availability(&searched))
        });
        cx.spawn(async move |this, cx| {
            let (found, missing) = found.await;
            this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match found {
                    Ok(targets) => {
                        // Restore after parking the old evidence so even reopening this
                        // same root cannot clear its pending manual recheck.
                        let evidence = std::mem::take(&mut this.evidence);
                        if evidence.needs_run
                            && let Some(previous) = this.root.take()
                        {
                            this.invalidated_evidence.insert(previous, evidence);
                        }
                        this.evidence = this.invalidated_evidence.remove(&root).unwrap_or_default();
                        this.root = Some(root);
                        this.targets = targets;
                        this.missing = missing;
                        this.workspace += 1;
                        this.verdict_epoch += 1;
                        this.analysed.clear();
                        this.notice = None;
                        this.current = None;
                        this.review = empty_review();
                        this.review_outdated = false;
                        // With nothing to open next, the draft of the old file goes now.
                        if this.targets.is_empty() {
                            this.drop_draft(cx);
                        }
                        this.open_target(0, cx);
                        cx.notify();
                    }
                    Err(e) => {
                        this.notice = Some(format!("No se pudo abrir {}: {e}", root.display()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_target(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(target) = self.targets.get(index).cloned() else {
            return;
        };
        if self.activity == Activity::Saving {
            return;
        }
        self.epoch += 1;
        let epoch = self.epoch;
        let load = self.services.load.clone();
        let loading = target.clone();
        let refresh = self.services.refresh.clone();
        let root = self.root.clone();
        let verdict_epoch = self.verdict_epoch;
        let loaded = cx.background_executor().spawn(async move {
            let review = load(&loading);
            // Every open re-judges the last run against the inputs on disk now.
            let verdicts = root.as_deref().and_then(|root| refresh(root));
            (review, verdicts)
        });
        cx.spawn(async move |this, cx| {
            let (loaded, fresh) = loaded.await;
            this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match loaded {
                    Ok(review) => {
                        if this.verdict_epoch == verdict_epoch
                            && let Some(verdicts) = fresh
                        {
                            this.evidence.refresh(verdicts);
                        }
                        this.show_review(index, review);
                        this.current = Some(index);
                        this.request_statements(cx);
                        this.selected = 0;
                        this.notice = None;
                        this.drop_draft(cx);
                        this.code.scroll_to_item(0, ScrollStrategy::Top);
                        this.contracts.scroll_to(ListOffset {
                            item_ix: 0,
                            offset_in_item: px(0.),
                        });
                    }
                    Err(e) => {
                        this.notice =
                            Some(format!("No se pudo leer {}: {e}", target.rust.display()));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Makes `review` the one on screen for target `index`; verdicts are judged against it.
    fn show_review(&mut self, index: usize, review: Review) {
        self.review_outdated = false;
        self.analysed.insert(index, review.clone());
        self.lines = review.source.lines().map(SharedString::new).collect();
        self.line_styles = review.source_spans.iter().map(line_highlights).collect();
        self.statement_styles = review
            .linked
            .iter()
            .zip(&review.statement_spans)
            .map(|(l, spans)| {
                l.contracts
                    .iter()
                    .zip(spans)
                    .map(|(c, lines)| text_highlights(&c.statement, lines))
                    .collect()
            })
            .collect();
        self.function_at = panes::function_at_line(
            self.lines.len(),
            review.linked.iter().map(|l| l.function.line),
        );
        // The statements of the new review are not known yet: everything is visible until
        // `request_statements` answers.
        self.visible = (0..review.linked.len()).collect();
        self.filtered = false;
        self.contracts
            .splice(0..self.contracts.item_count(), review.linked.len());
        self.review = review;
    }

    /// Recomputes `visible` from the filter, the review and the statements result, and makes
    /// the Lean list follow it. Flipping between filtered and unfiltered goes back to the top;
    /// otherwise the rows before the first change keep their place. A selection the filter
    /// hides moves to the nearest visible function (it stays if none is visible).
    fn refresh_visible(&mut self) {
        let states = match &self.statements {
            StatementsView::Ready(ready) => Some(&ready.states),
            _ => None,
        };
        let filtered = self.statement_filter == StatementFilter::Pending && states.is_some();
        let visible = visible_functions(self.statement_filter, &self.review.linked, states);
        let old = std::mem::replace(&mut self.visible, visible);
        if filtered != self.filtered {
            self.filtered = filtered;
            self.contracts.reset(self.visible.len());
        } else if old != self.visible {
            let kept = old
                .iter()
                .zip(&self.visible)
                .take_while(|(a, b)| a == b)
                .count();
            self.contracts
                .splice(kept..old.len(), self.visible.len() - kept);
        }
        if self.filtered
            && !self.visible.contains(&self.selected)
            && let Some(nearest) = nearest_visible(&self.visible, self.selected)
        {
            self.selected = nearest;
        }
    }

    fn set_statement_filter(&mut self, filter: StatementFilter, cx: &mut Context<Self>) {
        if self.statement_filter == filter {
            return;
        }
        self.confirm_clear = false;
        self.statement_filter = filter;
        self.refresh_visible();
        cx.notify();
    }

    /// Moves the selection one visible function up or down, revealing it on both sides.
    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(i) = step_visible(&self.visible, self.selected, step) {
            self.select(i, View::Both, cx);
        }
    }

    /// Compares the statements of the open file with the accepted ones, off the UI thread.
    /// Run when a review is shown, never per frame. The answer is dropped if anything newer
    /// was requested or another file or workspace is open by then.
    fn request_statements(&mut self, cx: &mut Context<Self>) {
        self.statements_epoch += 1;
        let epoch = self.statements_epoch;
        self.confirm_clear = false;
        self.statements = StatementsView::Pending;
        let (Some(index), Some(target)) = (self.current, self.target().cloned()) else {
            return;
        };
        let Some(root) = self.root.clone() else {
            self.statements = StatementsView::NoWorkspace;
            self.refresh_visible();
            return;
        };
        let workspace = self.workspace;
        let check = self.services.statements.check.clone();
        let task = cx
            .background_executor()
            .spawn(async move { check(&root, &target) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.statements_epoch == epoch
                    && this.workspace == workspace
                    && this.current == Some(index)
                {
                    this.statements = StatementsView::from_result(result);
                    this.refresh_visible();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Key `a` and the toolbar button: writes the baseline at once, with no confirmation, and
    /// replaces any earlier one. Accepts exactly the statements the last check showed.
    fn start_accept(&mut self, cx: &mut Context<Self>) {
        if !may_accept(self.root.is_some(), &self.statements, self.activity) {
            return;
        }
        self.confirm_clear = false;
        let (Some(root), Some(index), Some(target)) =
            (self.root.clone(), self.current, self.target().cloned())
        else {
            return;
        };
        let StatementsView::Ready(ready) = &self.statements else {
            return;
        };
        let check = ready.check.clone();
        let count = check.snapshot.len();
        // Supersede any check in flight and block a second accept until this one answers.
        self.statements_epoch += 1;
        self.statements = StatementsView::Pending;
        let workspace = self.workspace;
        let accept = self.services.statements.accept.clone();
        let task = cx
            .background_executor()
            .spawn(async move { accept(&root, &target, &check) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.workspace == workspace {
                    this.notice = Some(match &result {
                        Ok(()) => accepted_notice(count),
                        Err(reason) => accept_failed_notice(reason),
                    });
                    if this.current == Some(index) {
                        this.request_statements(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The «Aceptar» button of one theorem or disappeared name: writes only that change.
    /// Same conditions and stale-answer guard as `start_accept`; afterwards the file is
    /// checked again. The check shown is what is accepted from, so a baseline that changed
    /// since is refused by the use case.
    fn start_accept_one(&mut self, name: String, cx: &mut Context<Self>) {
        if !may_accept_one(self.root.is_some(), &self.statements, self.activity, &name) {
            return;
        }
        self.confirm_clear = false;
        let (Some(root), Some(index), Some(target)) =
            (self.root.clone(), self.current, self.target().cloned())
        else {
            return;
        };
        let StatementsView::Ready(ready) = &self.statements else {
            return;
        };
        let check = ready.check.clone();
        // Supersede any check in flight and block a second accept until this one answers.
        self.statements_epoch += 1;
        self.statements = StatementsView::Pending;
        let workspace = self.workspace;
        let accept_one = self.services.statements.accept_one.clone();
        let task = cx.background_executor().spawn({
            let name = name.clone();
            async move { accept_one(&root, &target, &check, &name) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.workspace == workspace {
                    this.notice = Some(match &result {
                        Ok(()) => accepted_one_notice(&name),
                        Err(reason) => accept_one_failed_notice(&name, reason),
                    });
                    if this.current == Some(index) {
                        this.request_statements(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Runs one statement-changing use case on the background executor with `start_accept_one`'s
    /// guards: it works from the check shown, supersedes any check in flight, blocks other
    /// actions until it answers, drops the answer if the workspace changed, and checks the file
    /// again afterwards. The caller has already verified that the action is available.
    fn start_statement_change(
        &mut self,
        change: impl FnOnce(&Path, &Target, &StatementCheck) -> Result<(), String> + Send + 'static,
        notice: impl FnOnce(&Result<(), String>) -> String + 'static,
        cx: &mut Context<Self>,
    ) {
        let (Some(root), Some(index), Some(target)) =
            (self.root.clone(), self.current, self.target().cloned())
        else {
            return;
        };
        let StatementsView::Ready(ready) = &self.statements else {
            return;
        };
        let check = ready.check.clone();
        self.confirm_clear = false;
        self.statements_epoch += 1;
        self.statements = StatementsView::Pending;
        let workspace = self.workspace;
        let task = cx
            .background_executor()
            .spawn(async move { change(&root, &target, &check) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.workspace == workspace {
                    this.notice = Some(notice(&result));
                    if this.current == Some(index) {
                        this.request_statements(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The «Quitar» button of one theorem: takes only its entry out of the baseline.
    fn start_revoke(&mut self, name: String, cx: &mut Context<Self>) {
        if !may_revoke(self.root.is_some(), &self.statements, self.activity, &name) {
            return;
        }
        let revoke_one = self.services.statements.revoke_one.clone();
        let target = name.clone();
        self.start_statement_change(
            move |root, t, check| revoke_one(root, t, check, &target),
            move |result| match result {
                Ok(()) => revoked_notice(&name),
                Err(reason) => revoke_failed_notice(&name, reason),
            },
            cx,
        );
    }

    /// The «Quitar todas las aceptaciones» button: the first press arms it, the second removes
    /// every acceptance. Not available, it does nothing and disarms.
    fn press_clear(&mut self, cx: &mut Context<Self>) {
        let available = may_clear(self.root.is_some(), &self.statements, self.activity);
        match clear_step(available, self.confirm_clear) {
            ClearStep::Ignore => {
                self.confirm_clear = false;
                cx.notify();
            }
            ClearStep::Arm => {
                self.confirm_clear = true;
                cx.notify();
            }
            ClearStep::Run => {
                let clear_all = self.services.statements.clear_all.clone();
                self.start_statement_change(
                    move |root, target, check| clear_all(root, target, check),
                    |result| match result {
                        Ok(()) => cleared_notice(),
                        Err(reason) => clear_failed_notice(reason),
                    },
                    cx,
                );
            }
        }
    }

    /// Key `z` and the toolbar button: puts back the statements the last acceptance replaced.
    /// Same stale-answer guard as accepting; afterwards the file is checked again.
    fn start_undo(&mut self, cx: &mut Context<Self>) {
        if !may_undo(self.root.is_some(), &self.statements, self.activity) {
            return;
        }
        self.confirm_clear = false;
        let (Some(root), Some(index), Some(target)) =
            (self.root.clone(), self.current, self.target().cloned())
        else {
            return;
        };
        // Supersede any check in flight and block a second undo until this one answers.
        self.statements_epoch += 1;
        self.statements = StatementsView::Pending;
        let workspace = self.workspace;
        let undo = self.services.statements.undo.clone();
        let task = cx
            .background_executor()
            .spawn(async move { undo(&root, &target) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.workspace == workspace {
                    this.notice = Some(match &result {
                        Ok(()) => undone_notice(),
                        Err(reason) => undo_failed_notice(reason),
                    });
                    if this.current == Some(index) {
                        this.request_statements(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Capture the compare-before-write baseline and the text to write.
    /// A successful write invalidates the last run even if it cannot be read back.
    fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(index), Some(draft)) = (self.current, &self.editor) else {
            return;
        };
        if self.targets.get(index).is_none_or(|t| t.rust != draft.rust)
            || !self.activity.start(Activity::Saving)
        {
            return;
        }
        let editor = draft.editor.clone();
        let edited = editor.read(cx).text().to_owned();
        let persisted = editor.read(cx).persisted().to_owned();
        let target = self.targets[index].clone();
        let rust = target.rust.clone();
        // Invalidate pending opens. New opens wait until write and read-back finish.
        self.epoch += 1;
        cx.notify();
        let root = self.root.clone();
        let (save, load) = (self.services.save.clone(), self.services.load.clone());
        let task = cx.background_executor().spawn(async move {
            let result = save(root.as_deref(), &target.rust, &persisted, &edited)
                .map(|()| confirmed_reload(load(&target), &edited));
            (edited, result)
        });
        cx.spawn(async move |this, cx| {
            let (written, result) = task.await;
            this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                match result {
                    Err(e) => {
                        if matches!(e, SaveError::ChangedOnDisk | SaveError::Unreadable(_)) {
                            this.review_outdated = true;
                        }
                        this.notice = Some(save_failed_notice(&rust, &e));
                    }
                    Ok(reloaded) => {
                        editor.update(cx, |editor, cx| editor.mark_persisted(written, cx));
                        this.evidence.invalidate_after_save();
                        this.notice = Some(match reloaded {
                            Ok(review) => {
                                this.show_review(index, review);
                                this.request_statements(cx);
                                SAVED_NOTICE.into()
                            }
                            Err(e) => {
                                this.review_outdated = true;
                                reload_failed_notice(&rust, &e)
                            }
                        });
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Forgets the draft of the file being left. An edited one is reported in `notice`;
    /// nothing was written to disk.
    fn drop_draft(&mut self, cx: &App) {
        let Some(draft) = self.editor.take() else {
            return;
        };
        if self.editing {
            self.refocus = true;
        }
        self.editing = false;
        if draft.editor.read(cx).modified() {
            self.notice = Some(discarded_notice(&draft.rust));
        }
    }

    /// Key `v` and the toolbar button. Never automatic, and never overlaps a save.
    fn start_verify(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.confirm_clear = false;
        if !may_start(true, self.missing.as_deref(), self.activity)
            || !self.activity.start(Activity::Verifying)
        {
            return;
        }
        cx.notify();
        let workspace = self.workspace;
        let verify = self.services.verify.clone();
        let task = cx.background_executor().spawn(async move { verify(&root) });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                if this.workspace == workspace {
                    this.evidence.record_run(done);
                    this.verdict_epoch += 1;
                    this.analyse_unopened(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After a run: load, off the UI thread, the files not analysed yet, so the file list
    /// can count their functions. Nothing is loaded at open time.
    fn analyse_unopened(&mut self, cx: &mut Context<Self>) {
        let pending: Vec<(usize, Target)> = self
            .targets
            .iter()
            .cloned()
            .enumerate()
            .filter(|(i, _)| !self.analysed.contains_key(i))
            .collect();
        if pending.is_empty() {
            return;
        }
        let workspace = self.workspace;
        let load = self.services.load.clone();
        let loaded = cx.background_executor().spawn(async move {
            pending
                .into_iter()
                .filter_map(|(i, target)| load(&target).ok().map(|review| (i, review)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let loaded = loaded.await;
            this.update(cx, |this, cx| {
                if this.workspace == workspace {
                    for (i, review) in loaded {
                        this.analysed.entry(i).or_insert(review);
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn select(&mut self, index: usize, reveal: View, cx: &mut Context<Self>) {
        self.selected = index;
        // Keep the row under the pointer still. Keyboard navigation reveals both sides.
        if reveal != View::Lean {
            let line = self.review.linked[index].function.line;
            self.code
                .scroll_to_item(line.saturating_sub(4), ScrollStrategy::Top);
        }
        // A function the filter hides has no row in the Lean list: nothing to scroll to.
        if reveal != View::Rust
            && let Some(position) = self.visible.iter().position(|&f| f == index)
        {
            self.contracts.scroll_to(ListOffset {
                item_ix: position,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
    }

    /// Key `e`: the draft of the open Rust file, created from its source the first time.
    fn start_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current.is_none() {
            return;
        }
        if self.editor.is_none() {
            let text = self.review.source.clone();
            let rust = self.target().map(|t| t.rust.clone()).unwrap_or_default();
            let editor = cx.new(|cx| Editor::new(text, cx));
            let observation =
                cx.subscribe(&editor, |_, _, _: &editor::SummaryChanged, cx| cx.notify());
            self.editor = Some(Draft {
                rust,
                editor,
                _observation: observation,
            });
        }
        if let Some(draft) = &self.editor {
            window.focus(&draft.editor.focus_handle(cx));
        }
        // The source pane is hidden in the Lean-only view.
        if self.view == View::Lean {
            self.view = View::Both;
        }
        self.editing = true;
        cx.notify();
    }

    /// `Escape`: back to the review, keeping the draft.
    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = false;
        window.focus(&self.focus);
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if std::mem::take(&mut self.confirm_clear) {
            cx.notify();
        }
        if self.editing {
            if is_save_key(key, &event.keystroke.modifiers) {
                self.save(cx);
            } else if handled_while_editing(key) {
                self.stop_editing(window, cx);
            }
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        if key == "e" {
            self.start_editing(window, cx);
            return;
        }
        let step = match event.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            key if is_verify_key(key) => {
                self.start_verify(cx);
                return;
            }
            key if is_accept_key(key) => {
                self.start_accept(cx);
                return;
            }
            key if is_undo_key(key) => {
                self.start_undo(cx);
                return;
            }
            "c" => {
                self.colors = !self.colors;
                cx.notify();
                return;
            }
            "1" | "2" | "3" => {
                self.view = match event.keystroke.key.as_str() {
                    "1" => View::Rust,
                    "3" => View::Lean,
                    _ => View::Both,
                };
                cx.notify();
                return;
            }
            _ => return,
        };
        self.move_selection(step, cx);
    }

    fn toolbar(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let views = [
            (View::Rust, "Rust"),
            (View::Both, "Ambos"),
            (View::Lean, "Lean"),
        ];
        row()
            .flex_none()
            .h(px(56.))
            .px(px(20.))
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap(px(9.))
                    .text_color(rgb(WHITE))
                    .font_family(self.mono)
                    .font_weight(FontWeight::BOLD)
                    .child(icon(Icon::Logo, WHITE))
                    .when(wide, |el| el.child("PROOFVIEW")),
            )
            .child(separator())
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(self.mono)
                    .child(self.title()),
            )
            .child(
                div()
                    .id("open-workspace")
                    .flex_none()
                    .px(px(13.))
                    .line_height(px(30.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .text_size(px(12.))
                    .text_color(rgb(WHITE))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_workspace(cx)))
                    .child("Abrir…"),
            )
            .child(self.verify_button(cx))
            .child(self.accept_button(cx))
            .child(self.undo_button(cx))
            .child(self.clear_button(cx))
            .child(
                row()
                    .flex_none()
                    .p(px(3.))
                    .rounded(px(6.))
                    .bg(rgb(0x171717))
                    .children(views.into_iter().map(|(view, label)| {
                        div()
                            .id(label)
                            .px(px(13.))
                            .line_height(px(26.))
                            .rounded(px(4.))
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .cursor_pointer()
                            .when(view == self.view, |el| {
                                el.bg(rgb(0x363636)).text_color(rgb(WHITE))
                            })
                            .when(view != self.view, |el| {
                                el.hover(|s| s.bg(rgb(SELECTED)).text_color(rgb(WHITE)))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_clear = false;
                                this.view = view;
                                cx.notify();
                            }))
                            .child(label)
                    })),
            )
    }

    fn verify_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = may_start(self.root.is_some(), self.missing.as_deref(), self.activity);
        let label = if self.activity == Activity::Verifying {
            "Verificando…"
        } else {
            "Verificar (v)"
        };
        div()
            .id("verify")
            .flex_none()
            .px(px(13.))
            .line_height(px(30.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(LINE))
            .text_size(px(12.))
            .text_color(rgb(if enabled { WHITE } else { 0x606060 }))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _, _, cx| this.start_verify(cx)))
            })
            .child(label)
    }

    fn accept_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = may_accept(self.root.is_some(), &self.statements, self.activity);
        div()
            .id("accept-statements")
            .flex_none()
            .px(px(13.))
            .line_height(px(30.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(LINE))
            .text_size(px(12.))
            .text_color(rgb(if enabled { WHITE } else { 0x606060 }))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _, _, cx| this.start_accept(cx)))
            })
            .child("Aceptar enunciados (a)")
    }

    fn undo_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = may_undo(self.root.is_some(), &self.statements, self.activity);
        div()
            .id("undo-statements")
            .flex_none()
            .px(px(13.))
            .line_height(px(30.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(LINE))
            .text_size(px(12.))
            .text_color(rgb(if enabled { WHITE } else { 0x606060 }))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _, _, cx| this.start_undo(cx)))
            })
            .child("Deshacer aceptación (z)")
    }

    fn clear_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = may_clear(self.root.is_some(), &self.statements, self.activity);
        let armed = enabled && self.confirm_clear;
        div()
            .id("clear-statements")
            .flex_none()
            .px(px(13.))
            .line_height(px(30.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(LINE))
            .text_size(px(12.))
            .text_color(rgb(if enabled { WHITE } else { 0x606060 }))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _, _, cx| this.press_clear(cx)))
            })
            .child(clear_label(armed))
    }

    /// One line for the footer: the run outcome or why there is none.
    fn verification_line(&self, verdicts: &[Verdict]) -> String {
        if self.activity == Activity::Verifying {
            return "Verificando…".into();
        }
        let off = unavailable(self.root.is_some(), self.missing.as_deref());
        match (&self.evidence.run, off) {
            (None, Some(off)) => off,
            (run, off) => {
                let line = run_line(run.as_ref(), &Tally::of(verdicts));
                match off {
                    Some(off) => format!("{line} · {off}"),
                    None => line,
                }
            }
        }
    }

    fn footer(&self, wide: bool, verdicts: &[Verdict], cx: &mut Context<Self>) -> Div {
        let count = self.review.linked.len();
        let nav = [(-1, Icon::Previous), (1, Icon::Next)];
        row()
            .flex_none()
            .h(px(42.))
            .px(px(20.))
            .gap(px(14.))
            .border_t_1()
            .border_color(rgb(LINE))
            .text_color(rgb(MUTED))
            .text_size(px(12.))
            .when(wide && count > 0, |el| {
                el.children(self.function_counts().map(|(state, n, label)| {
                    row()
                        .gap(px(7.))
                        .child(marker(state))
                        .child(format!("{n} {label}"))
                }))
                .child(separator())
            })
            .child(
                div()
                    .min_w_0()
                    .flex_shrink()
                    .truncate()
                    .child(self.verification_line(verdicts)),
            )
            .when_some(self.statements.footer_note(), |el, note| {
                el.child(div().min_w_0().flex_shrink().truncate().child(note))
            })
            .when_some(
                self.notice.clone(), // Empty workspaces can also discard a draft.
                |el, n| el.child(div().min_w_0().flex_shrink().truncate().child(n)),
            )
            .when(wide && self.evidence.run.is_some(), |el| {
                el.child(div().flex_none().child(SUFFICIENCY_NOTE))
            })
            .child(separator())
            .child(if self.colors {
                "Color (c)"
            } else {
                "Sin color (c)"
            })
            .child(div().flex_1())
            .children(selection_text(
                self.filtered,
                &self.visible,
                self.selected,
                count,
            ))
            .when(self.visible.len() > 1, |el| {
                el.child(row().gap(px(4.)).children(nav.into_iter().enumerate().map(
                    |(id, (step, arrow))| {
                        let target = step_visible(&self.visible, self.selected, step);
                        row()
                            .id(("nav", id))
                            .justify_center()
                            .size(px(28.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(icon(arrow, if target.is_some() { WHITE } else { 0x606060 }))
                            .when_some(target, |el, i| {
                                el.cursor_pointer().hover(|s| s.bg(rgb(SELECTED))).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.select(i, View::Both, cx)
                                    }),
                                )
                            })
                    },
                )))
            })
    }
}

impl ReviewView {
    /// Functions of the open file by state, in footer order.
    fn function_counts(&self) -> [(FunctionState, usize, &'static str); 5] {
        let c = Coverage::of(&self.states.functions);
        [
            (
                FunctionState::Contracts(Standing::Proved),
                c.proved,
                "probadas",
            ),
            (
                FunctionState::Contracts(Standing::HasSorry),
                c.sorry,
                "con sorry",
            ),
            (
                FunctionState::Contracts(Standing::Failed),
                c.failed,
                "fallidas",
            ),
            (
                FunctionState::Contracts(Standing::Unverified),
                c.pending,
                "pendientes",
            ),
            (FunctionState::NoContract, c.uncovered, "sin contrato"),
        ]
    }

    /// Counters for a file row; `None` while the file has not been analysed.
    fn row_coverage(&self, index: usize, verdicts: &[Verdict]) -> Option<Coverage> {
        let analysed = self.analysed.get(&index)?;
        // The open file already has its states for these verdicts: `render` just computed them.
        if self.current == Some(index) {
            return Some(Coverage::of(&self.states.functions));
        }
        Some(review_states(analysed, verdicts).coverage())
    }

    fn file_list(&self, verdicts: &[Verdict], cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.root.clone().unwrap_or_default();
        div()
            .id("files")
            .flex_none()
            .w(px(260.))
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .children(self.targets.iter().enumerate().map(|(index, target)| {
                let active = self.current == Some(index);
                let shown = target.rust.strip_prefix(&root).unwrap_or(&target.rust);
                div()
                    .id(("file", index))
                    .px(px(16.))
                    .py(px(9.))
                    .border_l_2()
                    .border_color(if active { rgb(WHITE) } else { rgb(PANEL) })
                    .cursor_pointer()
                    .when(active, |el| el.bg(rgb(SELECTED)).text_color(rgb(WHITE)))
                    .when(!active, |el| el.hover(|s| s.bg(rgb(0x191919))))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_target(index, cx)))
                    .child(
                        div()
                            .truncate()
                            .font_family(self.mono)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(target.module.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(shown.display().to_string()),
                    )
                    .when_some(self.row_coverage(index, verdicts), |el, c| {
                        el.child(
                            row()
                                .gap(px(5.))
                                .overflow_hidden()
                                .font_family(self.mono)
                                .text_size(px(11.))
                                .children(
                                    coverage_parts(&c).map(|(text, color)| {
                                        div().text_color(rgb(color)).child(text)
                                    }),
                                ),
                        )
                    })
            }))
    }

    fn empty_state(&self) -> Div {
        let message = self
            .notice
            .clone()
            .unwrap_or_else(|| "Elegí la carpeta de un workspace con “Abrir…”.".into());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .p(px(20.))
            .text_color(rgb(MUTED))
            .child(message)
            .child("Convención: código en src/ y contratos Lean en verification/.")
    }
}

impl Render for ReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) {
            window.focus(&self.focus);
        }
        let width = window.viewport_size().width;
        let stacked = width < px(880.);
        let dirty = self
            .editor
            .as_ref()
            .is_some_and(|draft| draft.editor.read(cx).modified());
        let verdicts = self
            .evidence
            .visible(self.activity, dirty, self.review_outdated);
        self.states = review_states(&self.review, &verdicts);
        div()
            .id("review")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PAGE))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .line_height(px(20.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.toolbar(width >= px(540.), cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(width >= px(720.) && self.targets.len() > 1, |el| {
                        el.child(self.file_list(&verdicts, cx))
                    })
                    .child(match self.current {
                        Some(_) => div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .when(stacked, |el| el.flex_col())
                            .when(self.view != View::Lean, |el| el.child(self.source(cx)))
                            .when(self.view != View::Rust, |el| {
                                el.child(self.lean(stacked, cx))
                            }),
                        None => self.empty_state(),
                    }),
            )
            .child(self.footer(width >= px(720.), &verdicts, cx))
    }
}

/// Opens the review window and blocks until it closes.
pub fn run(mode: Mode, services: Services) {
    Application::new().run(move |cx: &mut App| {
        editor::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
        let fonts = cx.text_system().all_font_names();
        let mono = [
            "JetBrains Mono",
            "JetBrainsMono Nerd Font",
            "Adwaita Mono",
            "Menlo",
            "Consolas",
            "Liberation Mono",
        ]
        .into_iter()
        .find(|name| fonts.iter().any(|font| font == name))
        .unwrap_or("DejaVu Sans Mono");
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(380.), px(360.))),
                    app_id: Some("proofview".into()),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Proofview".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        focus.focus(window);
                        ReviewView {
                            services: Arc::new(services),
                            root: None,
                            targets: Vec::new(),
                            current: None,
                            notice: None,
                            epoch: 0,
                            review: empty_review(),
                            lines: Vec::new(),
                            line_styles: Vec::new(),
                            statement_styles: Vec::new(),
                            colors: true,
                            evidence: Evidence::default(),
                            invalidated_evidence: HashMap::new(),
                            states: ReviewStates::default(),
                            activity: Activity::Idle,
                            review_outdated: false,
                            missing: None,
                            workspace: 0,
                            verdict_epoch: 0,
                            analysed: HashMap::new(),
                            mono,
                            selected: 0,
                            view: View::Both,
                            focus,
                            editor: None,
                            editing: false,
                            refocus: false,
                            code: UniformListScrollHandle::new(),
                            contracts: ListState::new(0, ListAlignment::Top, px(300.)),
                            function_at: Vec::new(),
                            statements: StatementsView::default(),
                            statements_epoch: 0,
                            confirm_clear: false,
                            statement_filter: StatementFilter::default(),
                            visible: Vec::new(),
                            filtered: false,
                        }
                    })
                },
            )
            .expect("failed to open window");
        window
            .update(cx, |view, _, cx| match mode {
                Mode::Workspace(Some(root)) => view.open_workspace(root, cx),
                Mode::Workspace(None) => view.pick_workspace(cx),
                // `main` runs an install and exits before a window opens.
                Mode::Install(_) => {}
                Mode::Files(target) => {
                    view.targets = vec![target];
                    view.open_target(0, cx);
                }
            })
            .ok();
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_and_verification_exclude_one_another_until_completion() {
        let mut activity = Activity::Idle;
        assert!(activity.start(Activity::Saving));
        assert!(!activity.start(Activity::Verifying));
        assert!(!activity.start(Activity::Saving));
        assert_eq!(activity, Activity::Saving);
        activity = Activity::Idle;
        assert!(activity.start(Activity::Verifying));
        assert!(!activity.start(Activity::Saving));
        assert!(!activity.start(Activity::Verifying));
        assert_eq!(activity, Activity::Verifying);
    }

    #[test]
    fn a_conflicting_or_failed_reload_cannot_replace_the_written_review() {
        let review = |text: &str| Review {
            source: text.into(),
            ..empty_review()
        };
        assert_eq!(confirmed_reload(Ok(review("B")), "B").unwrap().source, "B");
        let message = |result| match confirmed_reload(result, "B") {
            Ok(_) => panic!("expected the reload to be rejected"),
            Err(error) => reload_failed_notice(Path::new("src/a.rs"), &error),
        };
        assert_eq!(
            message(Ok(review("C"))),
            "Guardado, pero no se pudo recargar src/a.rs: el contenido leído no coincide con lo guardado"
        );
        assert_eq!(
            message(Err(io::Error::other("disk unavailable"))),
            "Guardado, pero no se pudo recargar src/a.rs: disk unavailable"
        );
    }

    #[test]
    fn dirty_drafts_and_completed_saves_mask_run_evidence_without_losing_diagnostics() {
        use proofview_core::application::standing::CacheNote;

        let summary = RunSummary {
            finished_at: 60,
            cache: CacheNote::Miss,
            error: Some("tool diagnostic".into()),
        };
        let original = vec![
            Verdict {
                theorem: "good".into(),
                status: Status::Proved,
                detail: String::new(),
                axioms: vec!["propext".into()],
            },
            Verdict {
                theorem: "bad".into(),
                status: Status::Failed,
                detail: "theorem diagnostic\nsecond line".into(),
                axioms: Vec::new(),
            },
        ];
        let run = || Verification {
            verdicts: original.clone(),
            summary: summary.clone(),
        };
        let mut evidence = Evidence::default();
        evidence.record_run(run());
        let visible = evidence.visible(Activity::Idle, true, false);
        assert!(
            visible
                .iter()
                .all(|verdict| verdict.status == Status::Stale)
        );
        assert_eq!(Tally::of(&visible).stale, 2);
        assert_eq!(Tally::of(&visible).proved, 0);
        assert_eq!(visible[0].axioms, original[0].axioms);
        assert_eq!(visible[1].detail, original[1].detail);
        assert_eq!(evidence.run.as_ref(), Some(&summary));
        assert_eq!(
            evidence.visible(Activity::Idle, false, false).as_ref(),
            original
        );

        assert_eq!(
            evidence.visible(Activity::Saving, false, false)[0].status,
            Status::Stale
        );
        evidence.invalidate_after_save();
        evidence.refresh(vec![original[0].clone()]);
        let visible = evidence.visible(Activity::Idle, false, false);
        assert_eq!(Tally::of(&visible).stale, 2);
        assert_eq!(visible[1].detail, original[1].detail);
        evidence.record_run(run());
        assert_eq!(
            evidence.visible(Activity::Idle, false, true)[0].status,
            Status::Stale
        );
        assert_eq!(
            evidence.visible(Activity::Idle, true, false)[0].status,
            Status::Stale
        );
        assert_eq!(
            evidence.visible(Activity::Idle, false, false).as_ref(),
            original
        );
    }

    #[test]
    fn navigation_stops_at_either_end_and_handles_empty_reviews() {
        assert_eq!(neighbor(0, 0, 1), None);
        assert_eq!(neighbor(0, 1, -1), None);
        assert_eq!(neighbor(0, 1, 1), None);
        assert_eq!(neighbor(0, 3, 1), Some(1));
        assert_eq!(neighbor(2, 3, -1), Some(1));
        assert_eq!(neighbor(2, 3, 1), None);
    }

    #[test]
    fn a_run_starts_only_with_a_workspace_and_all_inputs_and_none_running() {
        assert!(may_start(true, None, Activity::Idle));
        assert!(!may_start(true, None, Activity::Verifying));
        assert!(!may_start(true, None, Activity::Saving));
        assert!(!may_start(true, Some("x"), Activity::Idle));
        assert!(!may_start(false, None, Activity::Idle));
    }

    #[test]
    fn unavailability_names_the_cause() {
        assert_eq!(unavailable(true, None), None);
        assert_eq!(
            unavailable(true, Some("verification/check.sh")).as_deref(),
            Some("Verificación no disponible: falta verification/check.sh")
        );
        assert_eq!(
            unavailable(false, None).as_deref(),
            Some("Verificación no disponible: sin workspace")
        );
    }

    #[test]
    fn every_state_has_its_own_glyph_and_label() {
        let states = [
            FunctionState::NoContract,
            FunctionState::Contracts(Standing::Unverified),
            FunctionState::Contracts(Standing::Proved),
            FunctionState::Contracts(Standing::HasSorry),
            FunctionState::Contracts(Standing::Failed),
            FunctionState::Contracts(Standing::Stale),
        ];
        let labels: Vec<_> = states.iter().map(|s| function_label(*s)).collect();
        assert_eq!(
            labels,
            [
                "Sin contrato",
                "Sin verificar",
                "Probada",
                "Con sorry",
                "Fallida",
                "Desactualizada"
            ]
        );
        let glyphs: Vec<_> = states[1..]
            .iter()
            .map(|s| match s {
                FunctionState::Contracts(c) => glyph_text(*c),
                FunctionState::NoContract => unreachable!(),
            })
            .collect();
        let mut unique = glyphs.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), glyphs.len(), "{glyphs:?}");
        assert!(glyphs.iter().all(|g| !g.is_empty()));
    }

    #[test]
    fn coverage_keeps_its_text_and_tints_each_counter() {
        let c = Coverage {
            proved: 2,
            sorry: 1,
            failed: 0,
            pending: 3,
            uncovered: 4,
        };
        assert_eq!(coverage_text(&c), "✓2 !1 ✕0 ?3 ○4");
        let colors = coverage_parts(&c).map(|(_, color)| color);
        assert_eq!(colors, [GREEN, AMBER, RED, SLATE, MUTED]);
    }

    #[test]
    fn the_v_key_is_the_only_trigger_besides_the_button() {
        assert!(is_verify_key("v"));
        assert!(!is_verify_key("V1"));
    }

    #[test]
    fn only_escape_is_handled_while_editing() {
        assert!(handled_while_editing("escape"));
        for key in ["c", "v", "e", "1", "2", "3", "up", "down", "enter"] {
            assert!(!handled_while_editing(key), "{key}");
        }
    }

    #[test]
    fn the_source_detail_counts_lines_and_flags_a_modified_draft() {
        assert_eq!(source_detail(1, false), "1 línea");
        assert_eq!(source_detail(12, false), "12 líneas");
        assert_eq!(source_detail(12, true), "12 líneas · modificado");
        assert_eq!(source_detail(1, true), "1 línea · modificado");
    }

    #[test]
    fn ctrl_s_and_cmd_s_save_and_nothing_else_does() {
        let with = |control, platform, shift, alt| Modifiers {
            control,
            platform,
            shift,
            alt,
            ..Default::default()
        };
        assert!(is_save_key("s", &with(true, false, false, false)));
        assert!(is_save_key("s", &with(false, true, false, false)));
        assert!(
            !is_save_key("s", &with(false, false, false, false)),
            "typing s"
        );
        assert!(!is_save_key("s", &with(true, false, true, false)));
        assert!(!is_save_key("s", &with(true, false, false, true)));
        assert!(!is_save_key("v", &with(true, false, false, false)));
    }

    #[test]
    fn save_notices_carry_the_reason_and_the_file() {
        assert_eq!(SAVED_NOTICE, "Guardado");
        assert_eq!(
            save_failed_notice(Path::new("src/a.rs"), &SaveError::ChangedOnDisk),
            "No se pudo guardar src/a.rs: El archivo cambió en disco desde que se abrió; no se guardó"
        );
        assert_eq!(
            save_failed_notice(
                Path::new("src/a.rs"),
                &SaveError::Write(io::Error::other("disk full"))
            ),
            "No se pudo guardar src/a.rs: disk full"
        );
        assert_eq!(
            reload_failed_notice(Path::new("src/a.rs"), &io::Error::other("gone")),
            "Guardado, pero no se pudo recargar src/a.rs: gone"
        );
    }

    #[test]
    fn a_discarded_draft_names_its_file() {
        assert_eq!(
            discarded_notice(Path::new("src/a.rs")),
            "Se descartaron los cambios sin guardar de src/a.rs"
        );
    }

    #[test]
    fn outside_edit_mode_the_global_keys_keep_their_meaning() {
        // The keys `on_key` routes when not editing are exactly these; `e` is the new one.
        assert!(is_verify_key("v"));
        assert!(
            !handled_while_editing("v"),
            "v only verifies outside edit mode"
        );
        assert_eq!(neighbor(0, 3, 1), Some(1));
        assert_eq!(neighbor(1, 3, -1), Some(0));
    }

    fn check_of(names: &[&str], theorems: &[StatementState], removed: &[&str]) -> StatementCheck {
        StatementCheck {
            names: names.iter().map(|n| n.to_string()).collect(),
            report: proofview_core::domain::statement::StatementReport {
                theorems: theorems.to_vec(),
                removed: removed.iter().map(|n| n.to_string()).collect(),
            },
            snapshot: Vec::new(),
            baseline: None,
            can_undo: false,
        }
    }

    #[test]
    fn states_are_looked_up_by_theorem_name_and_duplicates_are_ambiguous() {
        use StatementState::*;
        let view = StatementsView::from_result(Ok(check_of(
            &["a", "b", "dup", "dup"],
            &[Unchanged, Changed, Changed, Unchanged],
            &[],
        )));
        assert_eq!(view.state_of("a"), Some(Unchanged));
        assert_eq!(view.state_of("b"), Some(Changed));
        assert_eq!(view.state_of("dup"), Some(Ambiguous));
        assert_eq!(view.state_of("missing"), None);
    }

    #[test]
    fn no_badge_while_pending_unavailable_or_failed() {
        for view in [
            StatementsView::Pending,
            StatementsView::NoWorkspace,
            StatementsView::Failed("corrupt".into()),
        ] {
            assert_eq!(view.state_of("a"), None);
            assert_eq!(view.heading_note(), None);
            assert_eq!(view.removed_note(), None);
        }
    }

    #[test]
    fn a_failed_check_names_its_reason_and_is_never_unchanged() {
        assert_eq!(
            StatementsView::Failed("checksum mismatch".into())
                .footer_note()
                .as_deref(),
            Some("Enunciados: checksum mismatch")
        );
        assert_eq!(
            StatementsView::NoWorkspace.footer_note().as_deref(),
            Some("Enunciados no disponibles: sin workspace")
        );
        assert_eq!(StatementsView::Pending.footer_note(), None);
        assert_eq!(
            StatementsView::from_result(Err("x".into())),
            StatementsView::Failed("x".into())
        );
    }

    #[test]
    fn the_heading_counts_changed_new_and_removed() {
        use StatementState::*;
        let note = |theorems: &[StatementState], removed: &[&str]| {
            let names: Vec<&str> = ["a", "b", "c", "d"][..theorems.len()].to_vec();
            StatementsView::from_result(Ok(check_of(&names, theorems, removed))).heading_note()
        };
        assert_eq!(
            note(&[Changed, New, New, Unchanged], &["gone"]).as_deref(),
            Some("1 cambió · 2 nuevos · 1 desaparecido")
        );
        assert_eq!(
            note(&[Changed, Changed], &[]).as_deref(),
            Some("2 cambiaron")
        );
        assert_eq!(note(&[Unchanged], &[]).as_deref(), Some("sin cambios"));
        assert_eq!(
            note(&[NoBaseline, NoBaseline], &[]).as_deref(),
            Some("sin base")
        );
        assert_eq!(note(&[Ambiguous], &[]).as_deref(), Some("1 ambiguo"));
        assert_eq!(note(&[], &[]), None);
        assert_eq!(note(&[], &["x", "y"]).as_deref(), Some("2 desaparecidos"));
    }

    #[test]
    fn removed_names_are_listed_and_capped() {
        let names = |n: usize| (0..n).map(|i| format!("t{i}")).collect::<Vec<_>>();
        assert_eq!(removed_text(&[]), None);
        assert_eq!(
            removed_text(&names(2)).as_deref(),
            Some("Desaparecidos: t0, t1")
        );
        assert_eq!(
            removed_text(&names(7)).as_deref(),
            Some("Desaparecidos: t0, t1, t2, t3, t4 y 2 más")
        );
    }

    #[test]
    fn accepting_needs_a_workspace_a_successful_check_and_no_other_activity() {
        let ready = StatementsView::from_result(Ok(check_of(&[], &[], &[])));
        assert!(may_accept(true, &ready, Activity::Idle));
        assert!(!may_accept(false, &ready, Activity::Idle));
        assert!(!may_accept(true, &ready, Activity::Saving));
        assert!(!may_accept(true, &ready, Activity::Verifying));
        for view in [
            StatementsView::Pending,
            StatementsView::NoWorkspace,
            StatementsView::Failed("x".into()),
        ] {
            assert!(!may_accept(true, &view, Activity::Idle), "{view:?}");
        }
    }

    #[test]
    fn the_accept_key_is_a_and_the_notices_count() {
        assert!(is_accept_key("a"));
        assert!(!is_accept_key("v"));
        assert_eq!(accepted_notice(1), "Aceptado 1 enunciado");
        assert_eq!(accepted_notice(0), "Aceptados 0 enunciados");
        assert_eq!(accepted_notice(3), "Aceptados 3 enunciados");
        assert_eq!(
            accept_failed_notice("disk full"),
            "No se pudieron aceptar los enunciados: disk full"
        );
        assert!(!handled_while_editing("a"));
    }

    #[test]
    fn undoing_needs_a_workspace_a_ready_check_with_something_to_undo_and_no_other_activity() {
        let with = |can_undo| {
            let mut check = check_of(&[], &[], &[]);
            check.can_undo = can_undo;
            StatementsView::from_result(Ok(check))
        };
        assert!(may_undo(true, &with(true), Activity::Idle));
        assert!(!may_undo(true, &with(false), Activity::Idle));
        assert!(!may_undo(false, &with(true), Activity::Idle));
        assert!(!may_undo(true, &with(true), Activity::Saving));
        assert!(!may_undo(true, &with(true), Activity::Verifying));
        for view in [
            StatementsView::Pending,
            StatementsView::NoWorkspace,
            StatementsView::Failed("x".into()),
        ] {
            assert!(!may_undo(true, &view, Activity::Idle), "{view:?}");
        }
    }

    #[test]
    fn the_undo_key_is_z_and_the_notices_say_what_happened() {
        assert!(is_undo_key("z"));
        assert!(!is_undo_key("a"));
        assert!(
            !handled_while_editing("z"),
            "z only undoes outside edit mode"
        );
        assert_eq!(undone_notice(), "Aceptación deshecha");
        assert_eq!(
            undo_failed_notice("nothing to undo"),
            "No se pudo deshacer: nothing to undo"
        );
    }

    #[test]
    fn only_pending_states_offer_to_accept_one() {
        use StatementState::*;
        for (state, offered) in [
            (Changed, true),
            (New, true),
            (NoBaseline, true),
            (Unchanged, false),
            (Ambiguous, false),
        ] {
            assert_eq!(offers_accept(state), offered, "{state:?}");
        }
    }

    #[test]
    fn accepting_one_needs_what_accepting_needs_and_a_pending_name() {
        use StatementState::*;
        let view = StatementsView::from_result(Ok(check_of(
            &["c", "u", "amb", "amb"],
            &[Changed, Unchanged, New, New],
            &["gone"],
        )));
        for name in ["c", "gone"] {
            assert!(may_accept_one(true, &view, Activity::Idle, name), "{name}");
            assert!(!may_accept_one(false, &view, Activity::Idle, name));
            assert!(!may_accept_one(true, &view, Activity::Saving, name));
            assert!(!may_accept_one(true, &view, Activity::Verifying, name));
        }
        for name in ["u", "amb", "missing"] {
            assert!(!may_accept_one(true, &view, Activity::Idle, name), "{name}");
        }
        for view in [
            StatementsView::Pending,
            StatementsView::NoWorkspace,
            StatementsView::Failed("x".into()),
        ] {
            assert!(
                !may_accept_one(true, &view, Activity::Idle, "c"),
                "{view:?}"
            );
        }
    }

    #[test]
    fn at_most_five_disappeared_names_get_a_button() {
        let names = |n: usize| (0..n).map(|i| format!("t{i}")).collect::<Vec<_>>();
        assert_eq!(removed_shown(&names(2)), &names(2)[..]);
        assert_eq!(removed_shown(&names(5)).len(), 5);
        assert_eq!(removed_shown(&names(7)), &names(5)[..]);
        let none = StatementsView::from_result(Ok(check_of(&[], &[], &[])));
        assert!(none.removed_offered().is_empty());
        let many =
            StatementsView::from_result(Ok(check_of(&[], &[], &["a", "b", "c", "d", "e", "f"])));
        assert_eq!(many.removed_offered(), ["a", "b", "c", "d", "e"]);
        assert!(StatementsView::Pending.removed_offered().is_empty());
    }

    #[test]
    fn the_accept_one_notices_name_the_theorem() {
        assert_eq!(accepted_one_notice("grid.one"), "Aceptado grid.one");
        assert_eq!(
            accept_one_failed_notice("grid.one", "la base cambió"),
            "No se pudo aceptar grid.one: la base cambió"
        );
    }

    #[test]
    fn only_theorems_with_an_entry_in_the_baseline_offer_to_revoke() {
        use StatementState::*;
        for (state, offered) in [
            (Unchanged, true),
            (Changed, true),
            (New, false),
            (NoBaseline, false),
            (Ambiguous, false),
        ] {
            assert_eq!(offers_revoke(state), offered, "{state:?}");
        }
    }

    #[test]
    fn revoking_one_needs_what_accepting_needs_and_an_accepted_name() {
        use StatementState::*;
        let view = StatementsView::from_result(Ok(check_of(
            &["u", "c", "n", "amb", "amb"],
            &[Unchanged, Changed, New, Ambiguous, Ambiguous],
            &["gone"],
        )));
        for name in ["u", "c"] {
            assert!(may_revoke(true, &view, Activity::Idle, name), "{name}");
            assert!(!may_revoke(false, &view, Activity::Idle, name));
            assert!(!may_revoke(true, &view, Activity::Saving, name));
            assert!(!may_revoke(true, &view, Activity::Verifying, name));
        }
        for name in ["n", "amb", "gone", "missing"] {
            assert!(!may_revoke(true, &view, Activity::Idle, name), "{name}");
        }
        for view in [
            StatementsView::Pending,
            StatementsView::NoWorkspace,
            StatementsView::Failed("x".into()),
        ] {
            assert!(!may_revoke(true, &view, Activity::Idle, "u"), "{view:?}");
        }
    }

    #[test]
    fn clearing_needs_a_ready_check_with_a_baseline_and_no_other_activity() {
        let with = |baseline: Option<Vec<(String, String)>>| {
            let mut check = check_of(&[], &[], &[]);
            check.baseline = baseline;
            StatementsView::from_result(Ok(check))
        };
        let some = with(Some(Vec::new()));
        assert!(may_clear(true, &some, Activity::Idle), "even an empty one");
        assert!(!may_clear(false, &some, Activity::Idle));
        assert!(!may_clear(true, &some, Activity::Saving));
        assert!(!may_clear(true, &some, Activity::Verifying));
        assert!(!may_clear(true, &with(None), Activity::Idle));
        for view in [
            StatementsView::Pending,
            StatementsView::NoWorkspace,
            StatementsView::Failed("x".into()),
        ] {
            assert!(!may_clear(true, &view, Activity::Idle), "{view:?}");
        }
    }

    #[test]
    fn clearing_arms_on_the_first_press_and_runs_on_the_second() {
        assert_eq!(clear_step(true, false), ClearStep::Arm);
        assert_eq!(clear_step(true, true), ClearStep::Run);
        assert_eq!(clear_step(false, false), ClearStep::Ignore);
        assert_eq!(clear_step(false, true), ClearStep::Ignore);
        assert_eq!(clear_label(false), "Quitar todas las aceptaciones");
        assert_eq!(clear_label(true), "¿Seguro? Quitar todas");
    }

    #[test]
    fn the_revoke_and_clear_notices_say_what_happened() {
        assert_eq!(revoked_notice("grid.one"), "Aceptación de grid.one quitada");
        assert_eq!(
            revoke_failed_notice("grid.one", "la base cambió"),
            "No se pudo quitar la aceptación de grid.one: la base cambió"
        );
        assert_eq!(cleared_notice(), "Aceptaciones quitadas");
        assert_eq!(
            clear_failed_notice("nothing to clear"),
            "No se pudieron quitar las aceptaciones: nothing to clear"
        );
    }
    fn linked_of(contracts: &[&[&str]]) -> Vec<proofview_core::domain::link::Linked> {
        use proofview_core::domain::{
            link::Linked,
            symbols::{RustFn, Theorem},
        };
        contracts
            .iter()
            .enumerate()
            .map(|(i, names)| Linked {
                function: RustFn {
                    name: format!("f{i}"),
                    line: i + 1,
                },
                contracts: names
                    .iter()
                    .map(|n| Theorem {
                        name: (*n).into(),
                        line: 1,
                        statement: "s".into(),
                        has_sorry: false,
                    })
                    .collect(),
            })
            .collect()
    }

    fn states_of(pairs: &[(&str, StatementState)]) -> HashMap<String, StatementState> {
        pairs.iter().map(|(n, s)| ((*n).into(), *s)).collect()
    }

    #[test]
    fn all_shows_every_function_and_pending_hides_unchanged_only_and_no_contract() {
        use StatementState::*;
        // f0 only unchanged, f1 mixed, f2 no contract, f3 changed, f4 ambiguous, f5 new.
        let linked = linked_of(&[&["a"], &["b", "c"], &[], &["d"], &["e"], &["f"]]);
        let states = states_of(&[
            ("a", Unchanged),
            ("b", Unchanged),
            ("c", Changed),
            ("d", Changed),
            ("e", Ambiguous),
            ("f", New),
        ]);
        assert_eq!(
            visible_functions(StatementFilter::All, &linked, Some(&states)),
            [0, 1, 2, 3, 4, 5]
        );
        assert_eq!(
            visible_functions(StatementFilter::Pending, &linked, Some(&states)),
            [1, 3, 4, 5]
        );
        assert!(visible_functions(StatementFilter::All, &[], Some(&states)).is_empty());
        assert!(visible_functions(StatementFilter::Pending, &[], Some(&states)).is_empty());
    }

    #[test]
    fn no_baseline_counts_as_pending_and_an_unknown_name_is_never_hidden() {
        use StatementState::*;
        let linked = linked_of(&[&["a"], &["ghost"]]);
        let states = states_of(&[("a", NoBaseline)]);
        assert_eq!(
            visible_functions(StatementFilter::Pending, &linked, Some(&states)),
            [0, 1]
        );
    }

    #[test]
    fn without_a_ready_check_the_pending_filter_behaves_as_all() {
        let linked = linked_of(&[&["a"], &[]]);
        assert_eq!(
            visible_functions(StatementFilter::Pending, &linked, None),
            [0, 1]
        );
    }

    #[test]
    fn only_a_known_unchanged_theorem_is_hidden_by_the_filter() {
        use StatementState::*;
        for (state, shown) in [
            (Some(Unchanged), false),
            (Some(Changed), true),
            (Some(New), true),
            (Some(NoBaseline), true),
            (Some(Ambiguous), true),
            (None, true),
        ] {
            assert_eq!(theorem_shown(true, state), shown, "{state:?}");
            assert!(theorem_shown(false, state), "{state:?} without the filter");
        }
    }

    #[test]
    fn a_hidden_selection_moves_to_the_nearest_visible_function() {
        assert_eq!(nearest_visible(&[1, 4, 5], 4), Some(4));
        assert_eq!(nearest_visible(&[1, 4, 5], 0), Some(1));
        assert_eq!(nearest_visible(&[1, 4, 5], 2), Some(1), "closer one wins");
        assert_eq!(nearest_visible(&[1, 4, 5], 3), Some(4));
        assert_eq!(
            nearest_visible(&[1, 5], 3),
            Some(1),
            "a tie goes to the earlier"
        );
        assert_eq!(nearest_visible(&[1, 4], 9), Some(4));
        assert_eq!(nearest_visible(&[], 2), None);
    }

    #[test]
    fn arrows_walk_the_visible_functions_and_stop_at_the_ends() {
        let visible = [1, 3, 4];
        assert_eq!(step_visible(&visible, 1, 1), Some(3));
        assert_eq!(step_visible(&visible, 3, 1), Some(4));
        assert_eq!(step_visible(&visible, 4, 1), None);
        assert_eq!(step_visible(&visible, 4, -1), Some(3));
        assert_eq!(step_visible(&visible, 1, -1), None);
        // A function hidden by the filter (clicked in the Rust pane) steps to its neighbours.
        assert_eq!(step_visible(&visible, 2, 1), Some(3));
        assert_eq!(step_visible(&visible, 2, -1), Some(1));
        assert_eq!(step_visible(&visible, 0, -1), None);
        assert_eq!(step_visible(&visible, 9, 1), None);
        assert_eq!(step_visible(&[], 0, 1), None);
        // Unfiltered it is the same walk as `neighbor`.
        let all = [0, 1, 2];
        for selected in 0..3 {
            for step in [-1, 1] {
                assert_eq!(
                    step_visible(&all, selected, step),
                    neighbor(selected, 3, step)
                );
            }
        }
    }

    #[test]
    fn the_footer_position_counts_all_functions_or_the_visible_ones() {
        assert_eq!(
            selection_text(false, &[0, 1, 2], 1, 3).as_deref(),
            Some("Función 2 de 3")
        );
        assert_eq!(selection_text(false, &[], 0, 0), None);
        assert_eq!(
            selection_text(true, &[1, 4], 4, 6).as_deref(),
            Some("Función 2 de 2 (filtrado)")
        );
        assert_eq!(
            selection_text(true, &[1, 4], 0, 6).as_deref(),
            Some("Función – de 2 (filtrado)")
        );
        assert_eq!(selection_text(true, &[], 0, 6), None);
    }

    #[test]
    fn the_filter_options_have_their_labels() {
        assert_eq!(filter_label(StatementFilter::All), "Todos");
        assert_eq!(filter_label(StatementFilter::Pending), "Pendientes");
        assert_eq!(StatementFilter::default(), StatementFilter::All);
        assert_eq!(EMPTY_FILTERED, "Nada pendiente de aceptar");
    }
}
