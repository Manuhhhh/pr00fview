//! GPUI presentation of a review. Consumes review data without reading files or running Lean.
use crate::ui::theme::ink;
use pr00fview_core::domain::activation::{Activation, Scope};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::domain::terminal::CloseAnswer;
mod actions;
mod ai;
mod aligned;
mod appearance;
mod backdrop;
mod catalog;
mod chat;
mod checks_side;
mod commands;
mod dotenv;
mod drafts;
mod editor;
mod editor_menu;
#[cfg(all(test, target_os = "linux"))]
mod editor_regressions;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use editor_regressions::language_servers::close_window;
mod execution;
mod extensions;
mod find;
mod flash;
mod framing;
mod glide;
mod keys;
mod lint;
mod lsp;
mod markdown;
mod media;
mod menubar;
mod modals;
pub use extensions::{AppearanceInfo, External, NativeInfo, Prefs};
pub use external_open::Instance;
pub use lint::LinterInfo;
pub use lsp::ServerInfo;
pub use navigation::set_always_shown;
pub use reloading::{ExtensionSource, LoadedExtensions};
#[cfg(test)]
pub use settings::set_coloring;
pub use settings::{colored, read_as};
pub use style::set_file_icons;
pub use surface::{PanelInfo, ViewerInfo};
pub use theme::set_palettes;
pub use update::Updates;
mod navigation;
mod new_terminal;
mod notes;
mod own_extensions;
mod panel;
mod panes;
mod preferences_view;
mod profiles;
mod profiles_view;
pub use profiles::{EditFailure, Edited};
mod recheck;
mod reloading;
mod review_session;
mod scrollbar;
mod settings;
mod side_slide;
mod slider;
mod sound_modal;
mod sounds;
#[cfg(test)]
use modals::SAVE_CHOICE;
use modals::{ModalKey, Pending};
use navigation::{Divider, Field, Layout, Navigator, layout_left};
use pr00fview_core::ports::navigation::Navigation;
use settings::{zf, zpx};
mod style;
mod summary;
mod surface;
mod terminal_diff;
mod terminals;
mod theme;
mod trust;
mod update;
#[cfg(test)]
pub use theme::{SYNTAX, SYNTAX_PLAIN};
mod external_open;
mod welcome;
mod windows;
mod workspaces;
mod worktrees;
mod worktrees_view;

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    cli::Mode,
    language::{Language, localize, tr},
    reading::Summary,
};
use editor::Editor;
use gpui::{
    App, Bounds, Context, CursorHideMode, Div, Entity, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, ListAlignment, ListOffset, ListState, Modifiers, PathPromptOptions, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, rgba, size,
};
use pr00fview_core::{
    application::{
        review::{Review, UnreadLean},
        save::SaveError,
        standing::{ReviewStates, RunSummary, SUFFICIENCY_NOTE, review_states, run_line},
        statements::StatementCheck,
        workspace::Target,
    },
    domain::{
        highlight::{LineSpans, fit, language_name},
        link::Linked,
        standing::{Coverage, FunctionState, Standing, Tally},
        statement::StatementState,
        verdict::Verdict,
    },
};
use review_session::ReviewSession;
use style::*;

/// The user's own folder, as `~` means it.
fn home() -> Option<PathBuf> {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(variable).map(PathBuf::from)
}

/// Blocking capabilities supplied by the composition root. The window runs them on the
/// background executor and never touches the filesystem itself.
#[derive(Clone)]
pub struct Services {
    /// Installed providers; empty when none are installed.
    pub external: extensions::External,
    /// Reads the installed extensions again while the window is open. `None` never does.
    pub extensions: Option<ExtensionSource>,
    pub functions: fn(&str) -> Vec<pr00fview_core::domain::symbols::RustFn>,
    pub declarations: fn(&str) -> pr00fview_core::domain::symbols::LeanScan,
    pub explain: fn(&str) -> Option<Summary>,
    /// Parses Markdown. A file is never parsed on the GPUI thread; the message of a
    /// conversation that changed is, as it arrives.
    pub markdown: fn(&str) -> Vec<pr00fview_core::domain::markdown::Block>,
    /// The saved conversations of Claude Code in a folder, the last one used first.
    pub past_sessions: fn(&Path) -> Vec<pr00fview_core::domain::session::Past>,
    /// Keeps a pasted image, by its bytes and extension, where an agent can read it.
    pub save_attachment: fn(&[u8], &str) -> std::io::Result<PathBuf>,
    pub save_language: fn(&str) -> io::Result<()>,
    /// Stores one interface preference by name. Blocking.
    pub save_preference: fn(&str, &str) -> io::Result<()>,
    /// What the user wrote for every worker. Blocking.
    pub worker_instructions: fn() -> io::Result<Option<String>>,
    pub orchestrator_instructions: fn() -> io::Result<Option<String>>,
    /// Keeps a first prompt in a private file and gives its path. Blocking.
    pub save_prompt: fn(&str) -> io::Result<PathBuf>,
    /// The task list of a project, by its main folder. Blocking.
    pub tasks: fn(&Path) -> io::Result<pr00fview_core::domain::task_list::TaskList>,
    /// The stored AI choices, after making these changes; none only reads them. Blocking.
    pub ai_choices: fn(&[(pr00fview_core::domain::agent::AiFeature, bool)]) -> io::Result<String>,
    /// Whether a program of this name can be run here. Blocking.
    pub installed: fn(&str) -> bool,
    /// The agent profiles the user wrote. Blocking.
    pub profiles: fn() -> io::Result<Vec<pr00fview_core::domain::profile::Profile>>,
    /// The file that holds them, written with examples when there is none. Blocking.
    pub profiles_file: fn() -> io::Result<PathBuf>,
    /// The default profile as stored, empty for none.
    pub default_profile: fn() -> io::Result<String>,
    /// Makes an edit of the profiles and saves it. Blocking.
    pub edit_profiles: fn(&pr00fview_core::domain::profile::Change) -> Edited,
    /// The models an agent announced last; empty when it never did. Blocking.
    pub agent_models: fn(
        pr00fview_core::domain::agent::Agent,
    ) -> io::Result<Vec<pr00fview_core::domain::session::Model>>,
    /// Images and videos for the media viewer. Blocking; never called on the GPUI thread.
    pub media: Arc<dyn pr00fview_core::ports::media::MediaFiles>,
    /// Decodes the background images. Blocking; never called on the GPUI thread.
    pub pictures: Arc<dyn pr00fview_core::ports::picture::Pictures>,
    /// The workspaces opened before. Blocking; never called on the GPUI thread.
    pub recent: Arc<dyn pr00fview_core::ports::recent::RecentWorkspaces>,
    /// Unsaved edits between runs. Blocking; off the GPUI thread except as the window closes.
    pub drafts: Arc<dyn pr00fview_core::ports::drafts::Drafts>,
    /// Notes on diffs between runs. Blocking; off the GPUI thread except as the window closes.
    pub notes: Arc<dyn pr00fview_core::ports::notes::Notes>,
    /// Plays the agents' sounds. Blocking; never called on the GPUI thread.
    pub sounds: Arc<dyn pr00fview_core::ports::sound::Sounds>,
    pub navigation: Arc<dyn Navigation>,
    /// Blocking; never called on the GPUI thread.
    pub git: Arc<dyn pr00fview_core::ports::git::GitRead>,
    pub git_write: Arc<dyn pr00fview_core::ports::git::GitWrite>,
    /// Blocking; never called on the GPUI thread.
    pub worktrees: Arc<dyn pr00fview_core::ports::worktree::Worktrees>,
    /// Pull requests of the hosting service. Blocking; never called on the GPUI thread.
    pub pulls: Arc<dyn pr00fview_core::ports::pull_request::PullRequests>,
    /// The file operations of the explorer. Blocking; never called on the GPUI thread.
    pub explorer: Arc<dyn pr00fview_core::ports::explorer::Explorer>,
    pub discover: Discover,
    pub load: Load,
    /// Like `load`, but may color only the first screenful of the Rust source so a file
    /// opens at once; the window then asks `highlight` for the rest.
    pub load_first: Load,
    /// The first required item missing from a workspace root, if any.
    pub availability: Availability,
    /// Runs the verification. Blocking; never called on the GPUI thread.
    pub verify: Verify,
    /// Verdicts of the last run in this root as observed now; `None` when there is no run.
    pub refresh: Refresh,
    /// Writes the edited text over a file if the disk still holds the persisted baseline.
    /// Blocking; never called on the GPUI thread.
    pub save: Save,
    /// The text of a file as it is on disk now.
    pub read_disk: ReadDisk,
    /// Syntax spans of `text` for a file `extension`, already fitted to the text. Blocking;
    /// never called on the GPUI thread.
    pub highlight: Highlight,
    /// Compares and accepts theorem statements. Blocking; never called on the GPUI thread.
    pub statements: StatementServices,
    /// Optional explicit runner for non-proof extensions, called only off-thread.
    pub execution: Option<Arc<dyn pr00fview_core::ports::execution::Execution>>,
    /// Review extensions that feed the panel. Shared with the background gather.
    pub providers: Arc<Vec<Box<dyn pr00fview_core::ports::extension::Provider>>>,
    /// Stored extension preferences of a project, and the reasons part of them was ignored.
    pub load_prefs: LoadPrefs,
    /// Which extensions are on. `None` leaves every one on.
    pub activation: Option<Activations>,
    /// Looks for and installs newer releases. `None` never looks.
    pub updates: Option<update::Updates>,
    /// Stores one integration's mode and manual files. Blocking.
    pub save_prefs: SavePrefs,
    /// Why the local tool of a provider cannot run under a package root; `None` when it can.
    /// Looks only at the project; never starts anything.
    pub tool_status: ToolStatus,
    /// Reads a workspace-relative file for the providers. Blocking.
    pub read_text: ReadText,
}

/// Reads and writes the activation of a project; both block.
#[derive(Clone)]
pub struct Activations {
    pub load: LoadActivation,
    pub set: SetActivation,
}

pub type LoadActivation = Arc<dyn Fn(Option<&Path>) -> (Activation, Vec<String>) + Send + Sync>;
pub type SetActivation =
    Arc<dyn Fn(Option<&Path>, &[String], Scope) -> io::Result<()> + Send + Sync>;

pub type LoadPrefs = Arc<dyn Fn(&Path) -> (extensions::Prefs, Vec<String>) + Send + Sync>;
pub type SavePrefs = Arc<
    dyn Fn(&Path, &str, pr00fview_core::domain::panel::Mode, &[PathBuf]) -> io::Result<()>
        + Send
        + Sync,
>;
pub type ToolStatus = Arc<dyn Fn(&Path, &str) -> Option<String> + Send + Sync>;
pub type ReadText = Arc<dyn Fn(&Path, &Path) -> io::Result<Vec<u8>> + Send + Sync>;

/// The blocking operations on the accepted statements of one target. `root` is the
/// workspace root; the composition root derives the baseline key from it and the target.
#[derive(Clone)]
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

pub type ReadDisk = Arc<dyn Fn(&Path) -> io::Result<String> + Send + Sync>;

/// `(open workspace root, path, persisted baseline, edited text)`.
/// The root is absent only in explicit file mode.
pub type Save =
    Arc<dyn Fn(Option<&Path>, &Path, &str, &str) -> Result<(), SaveError> + Send + Sync>;

/// `(file extension, text)`: one entry of spans per line of the text.
pub type Highlight = Arc<dyn Fn(&str, &str) -> Vec<LineSpans> + Send + Sync>;

pub type Discover = Arc<dyn Fn(&Path) -> io::Result<Vec<Target>> + Send + Sync>;
pub type Load = Arc<dyn Fn(&Target) -> io::Result<Review> + Send + Sync>;

#[derive(Clone, Copy, PartialEq)]
enum View {
    Rust,
    Both,
    /// The panel alone (key 3), whichever tab it shows: Lean theorems or a provider list.
    Lean,
}

/// Save, Lean verification and provider execution never overlap, including read-back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Activity {
    Idle,
    Saving,
    Verifying,
    Executing,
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
    unconfirmed: Vec<String>,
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
            unconfirmed: check.unconfirmed.clone(),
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
        if s.theorems == 0 && s.removed.is_empty() && s.unconfirmed.is_empty() {
            return None;
        }
        if s.no_baseline == s.theorems && s.theorems > 0 {
            return Some(tr("sin base", "no baseline").into());
        }
        let parts: Vec<String> = [
            (
                s.changed,
                tr("cambió", "changed"),
                tr("cambiaron", "changed"),
            ),
            (s.new, tr("nuevo", "new"), tr("nuevos", "new")),
            (
                s.removed.len(),
                tr("desaparecido", "removed"),
                tr("desaparecidos", "removed"),
            ),
            (
                s.unconfirmed.len(),
                tr("sin confirmar", "unconfirmed"),
                tr("sin confirmar", "unconfirmed"),
            ),
            (
                s.ambiguous,
                tr("ambiguo", "ambiguous"),
                tr("ambiguos", "ambiguous"),
            ),
        ]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| counted(n, one, many))
        .collect();
        Some(if parts.is_empty() {
            tr("sin cambios", "unchanged").into()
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

    /// Accepted names that may be past where reading stopped, above the Lean list.
    fn unconfirmed_note(&self) -> Option<String> {
        let Self::Ready(ready) = self else {
            return None;
        };
        let names = &ready.summary.unconfirmed;
        (!names.is_empty()).then(|| {
            let names = names.join(", ");
            localize!(
                "Sin confirmar, la lectura se detuvo: {names}",
                "Unconfirmed, reading stopped: {names}"
            )
        })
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
            Self::NoWorkspace => Some(
                tr(
                    "Enunciados no disponibles: sin workspace",
                    "Statements unavailable: no workspace",
                )
                .into(),
            ),
            Self::Failed(reason) => Some(localize!("Enunciados: {reason}", "Statements: {reason}")),
            Self::Pending | Self::Ready(_) => None,
        }
    }
}

/// The scanner's reason in the language of the window; an unknown one is shown as it is.
fn reason_text(reason: &str) -> &str {
    let es = match reason {
        "unterminated block comment" => "comentario de bloque sin cerrar",
        "unterminated raw string" => "cadena cruda sin cerrar",
        "unterminated interpolation" => "interpolación sin cerrar",
        "unterminated string" => "cadena sin cerrar",
        "string that may be interpolated" => "cadena que puede estar interpolada",
        "unrecognized theorem declaration" => "declaración de teorema no reconocida",
        "`example` has no name to check" => "`example` no tiene nombre que comprobar",
        "theorem without a name" => "teorema sin nombre",
        "scope command that is not alone on its line" => {
            "comando de ámbito que no está solo en su línea"
        }
        _ => reason,
    };
    tr(es, reason)
}

/// `file:line · reason`, the file relative to the workspace when it is inside it.
fn unread_text(gap: &UnreadLean, root: Option<&Path>) -> String {
    let path = root
        .and_then(|root| gap.path.strip_prefix(root).ok())
        .unwrap_or(&gap.path);
    let (path, line, reason) = (path.display(), gap.line, reason_text(gap.reason));
    if gap.stops {
        localize!(
            "{path}:{line} · {reason}; no se leyó nada más del archivo",
            "{path}:{line} · {reason}; nothing else in the file was read"
        )
    } else {
        format!("{path}:{line} · {reason}")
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
        0 => localize!("Desaparecidos: {names}", "Removed: {names}"),
        more => localize!(
            "Desaparecidos: {names} y {more} más",
            "Removed: {names} and {more} more"
        ),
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
    localize!("Aceptado {name}", "Accepted {name}")
}

fn accept_one_failed_notice(name: &str, reason: &str) -> String {
    localize!(
        "No se pudo aceptar {name}: {reason}",
        "Could not accept {name}: {reason}"
    )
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
        tr("¿Seguro? Quitar todas", "Confirm removal")
    } else {
        tr("Quitar todas las aceptaciones", "Clear all acceptances")
    }
}

fn revoked_notice(name: &str) -> String {
    localize!(
        "Aceptación de {name} quitada",
        "Removed acceptance of {name}"
    )
}

fn revoke_failed_notice(name: &str, reason: &str) -> String {
    localize!(
        "No se pudo quitar la aceptación de {name}: {reason}",
        "Could not remove acceptance of {name}: {reason}"
    )
}

fn cleared_notice() -> String {
    tr("Aceptaciones quitadas", "Acceptances cleared").into()
}

fn clear_failed_notice(reason: &str) -> String {
    localize!(
        "No se pudieron quitar las aceptaciones: {reason}",
        "Could not clear acceptances: {reason}"
    )
}

/// Undoing needs what accepting needs, plus an acceptance to go back from.
fn may_undo(has_root: bool, statements: &StatementsView, activity: Activity) -> bool {
    has_root
        && matches!(statements, StatementsView::Ready(ready) if ready.check.can_undo)
        && activity == Activity::Idle
}

fn undone_notice() -> String {
    tr("Aceptación deshecha", "Acceptance undone").into()
}

fn undo_failed_notice(reason: &str) -> String {
    localize!("No se pudo deshacer: {reason}", "Could not undo: {reason}")
}

fn accepted_notice(count: usize) -> String {
    match count {
        1 => tr("Aceptado 1 enunciado", "Accepted 1 statement").into(),
        n => localize!("Aceptados {n} enunciados", "Accepted {n} statements"),
    }
}

fn accept_failed_notice(reason: &str) -> String {
    localize!(
        "No se pudieron aceptar los enunciados: {reason}",
        "Could not accept statements: {reason}"
    )
}

type Readings = Vec<Vec<Option<Summary>>>;

struct ReviewView {
    update: update::Update,
    panel: pr00fview_core::application::panel::PanelState,
    /// What the providers found for the open file.
    gathered: pr00fview_core::application::panel::Gathered,
    ext: extensions::Extensions,
    lint: lint::Lint,
    lsp: lsp::Lsp,
    editing: editor_menu::EditorMenu,
    new_terminal: new_terminal::NewTerminal,
    task_popups: terminals::TaskPopups,
    execution: execution::State,
    saving_language: bool,
    /// Preferences waiting to be written, and whether a write is running.
    unsaved: BTreeMap<&'static str, String>,
    persisting: bool,
    readings: Readings,
    nav: Navigator,
    chat: chat::Chat,
    terminals: terminals::Terminals,
    find: find::Find,
    selector: workspaces::Selector,
    menus: menubar::Bar,
    layout: Layout,
    side: side_slide::SideSlide,
    services: Arc<Services>,
    root: Option<PathBuf>,
    targets: Vec<Target>,
    current: Option<usize>,
    /// Message for the last workspace or file that could not be loaded.
    notice: Option<String>,
    /// The epochs that drop late answers, and the evidence each change invalidates.
    session: ReviewSession,
    review: Review,
    /// `review.source` split once per load, so a frame clones handles instead of text.
    lines: Vec<SharedString>,
    /// GPUI highlights built once per load from the review's spans: one entry per line.
    line_styles: Vec<Highlights>,
    /// `[function][contract]`: highlights over the whole statement text.
    statement_styles: Vec<Vec<Highlights>>,
    /// Key `c`: the colors of the installed theme, or the plain monochrome look.
    colors: bool,
    /// Review and visible evidence for the current frame.
    states: ReviewStates,
    activity: Activity,
    /// First missing verification input of the open workspace.
    missing: Option<String>,
    /// Reviews already loaded, by target index, for the file name colors.
    analysed: HashMap<usize, Review>,
    mono: &'static str,
    view: View,
    selected: usize,
    /// Scroll and measured heights of the Lean groups; one item per linked function.
    contracts: ListState,
    /// Function index that starts on each source line (index 0 = line 1).
    function_at: Vec<Option<usize>>,
    focus: FocusHandle,
    /// Draft of the open file: the source pane is always its editor. Written only by `save`.
    editor: Option<Draft>,
    /// The panels of the extensions.
    surfaces: surface::Surfaces,
    /// The values of the `.env` file on screen were asked for; opening a file covers them.
    env_shown: bool,
    /// The Markdown file on screen as its reader sees it, while asked for.
    markdown: markdown::Reader,
    /// The image or video on screen, the drawing of an SVG, and full screen.
    media: media::Screen,
    /// A draft discard or a trusted run waiting for the modal's answer.
    discard: Option<Pending>,
    /// Bumped by every text change so only the last debounced recolor runs.
    highlight_epoch: u64,
    /// The review window must take the keyboard back on the next frame.
    refocus: bool,
    /// The title last given to the window.
    window_titled: String,
    /// The user trusts the open folder to run its code.
    folder_trusted: bool,
    /// Statement states of the open file, precomputed; render only reads them.
    statements: StatementsView,
    /// «Quitar todas las aceptaciones» was pressed once and waits for the confirming press.
    /// Any other action, key, file or workspace change or new check result clears it.
    confirm_clear: bool,
    /// The button the keyboard is on in the confirmation modal, counted from «Cancel».
    modal_choice: usize,
    /// The open files and where their bar is scrolled.
    windows: windows::Windows,
    kept: drafts::Kept,
    notes: notes::Notes,
    worktrees: worktrees::Worktrees,
    /// The user's choice in the Lean pane. Not persisted; it acts only with a ready check.
    statement_filter: StatementFilter,
    /// Function index shown at each position of the Lean list. Recomputed only when the filter,
    /// the review or the statements result changes, never per frame; `contracts` has one item
    /// per entry. Every function while the filter does not act.
    visible: Vec<usize>,
    /// `visible` was computed with the pending filter acting (a ready check was in hand).
    filtered: bool,
}

/// The editor of one file, with the path it was opened from.
struct Draft {
    path: PathBuf,
    editor: Entity<Editor>,
    _subscriptions: Vec<gpui::Subscription>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Jump {
    Line(usize),
    Definition(pr00fview_core::domain::symbols::Theorem),
}

/// What a key press does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyRoute {
    /// Close the modal without acting.
    Cancel,
    Save,
    /// One of the single-key shortcuts (`v`, `a`, `z`, `c`, `1`–`3`, arrows).
    Shortcut,
    Ignore,
}

/// Where a key goes. The modal takes only `Escape`; the editor, once focused, takes every
/// key as typing except the save chord; the shortcuts work when the review window has focus.
fn route_key(
    key: &str,
    modifiers: &Modifiers,
    modal_open: bool,
    editor_focused: bool,
    modified: bool,
) -> KeyRoute {
    if modal_open {
        return if key == "escape" {
            KeyRoute::Cancel
        } else {
            KeyRoute::Ignore
        };
    }
    if is_save_key(key, modifiers) {
        return if modified {
            KeyRoute::Save
        } else {
            KeyRoute::Ignore
        };
    }
    let review = |c: &Command| {
        c.scope() == pr00fview_core::domain::keymap::Scope::Review && keys::runs(*c, key, modifiers)
    };
    if editor_focused || modifiers.modified() && !Command::ALL.iter().any(review) {
        KeyRoute::Ignore
    } else {
        KeyRoute::Shortcut
    }
}

/// `Ctrl+S` or `Cmd+S`, with no other modifier, unless changed.
fn is_save_key(key: &str, modifiers: &Modifiers) -> bool {
    keys::runs(Command::Save, key, modifiers)
}

fn english_run_line(summary: Option<&RunSummary>, tally: &Tally) -> String {
    use pr00fview_core::{application::standing::CacheNote, domain::standing::first_line};
    let Some(run) = summary else {
        return "Unverified · no runs yet".into();
    };
    let secs = run.finished_at % 86_400;
    let cache = match &run.cache {
        CacheNote::Hit => "hit".into(),
        CacheNote::Miss => "miss".into(),
        CacheNote::Disabled(why) => format!("disabled ({why})"),
    };
    let mut line = format!(
        "Checked {:02}:{:02} UTC · cache {cache} · {} proved, {} with sorry, {} failed, {} stale",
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

const SAVED_NOTICE: &str = "Guardado";

/// Footer text when a save was refused or failed; the draft is untouched.
fn save_failed_notice(rust: &Path, error: &SaveError) -> String {
    if Language::current() == Language::English {
        let reason = match error {
            SaveError::ChangedOnDisk => "The file changed on disk after it was opened".into(),
            SaveError::Unreadable(e) => format!("Could not read the file for comparison: {e}"),
            SaveError::Write(e) => e.to_string(),
        };
        return format!("Could not save {}: {reason}", rust.display());
    }
    format!("No se pudo guardar {}: {error}", rust.display())
}

/// Footer text when the file was written but the review could not be read back.
fn reload_failed_notice(rust: &Path, error: &io::Error) -> String {
    localize!(
        "Guardado, pero no se pudo recargar {}: {error}",
        "Saved but could not reload {}: {error}",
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

/// Shown when loading another file or workspace throws an edited draft away.
fn discarded_notice(rust: &Path) -> String {
    localize!(
        "Se descartaron los cambios sin guardar de {}",
        "Discarded unsaved changes to {}",
        rust.display()
    )
}

/// Quiet time after the last edit before the text is highlighted again.
const HIGHLIGHT_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(120);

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
        StatementFilter::All => tr("Todos", "All"),
        StatementFilter::Pending => tr("Pendientes", "Pending"),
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
        return (count > 0).then(|| {
            localize!(
                "Función {} de {count}",
                "Function {} of {count}",
                selected + 1
            )
        });
    }
    let n = visible.len();
    (n > 0).then(|| match visible.iter().position(|&f| f == selected) {
        Some(pos) => localize!(
            "Función {} de {n} (filtrado)",
            "Function {} of {n} (filtered)",
            pos + 1
        ),
        None => localize!(
            "Función – de {n} (filtrado)",
            "Function – of {n} (filtered)"
        ),
    })
}

/// Contracts exist only where Lean specs were found; a plain Rust folder is just an editor.
fn has_contracts(targets: &[Target]) -> bool {
    targets.iter().any(|t| !t.lean.is_empty())
}

/// A run starts only with all its inputs, when neither a save nor a run is in progress.
fn may_start(has_root: bool, missing: Option<&str>, activity: Activity) -> bool {
    has_root && missing.is_none() && activity == Activity::Idle
}

/// Why verification is not offered, if it is not.
fn unavailable(has_root: bool, missing: Option<&str>) -> Option<String> {
    match (has_root, missing) {
        (false, _) => Some(
            tr(
                "Verificación no disponible: sin workspace",
                "Verification unavailable: no workspace",
            )
            .into(),
        ),
        (true, Some(item)) => Some(localize!(
            "Verificación no disponible: falta {item}",
            "Verification unavailable: missing {item}"
        )),
        (true, None) => None,
    }
}

fn file_tint(c: &Coverage) -> Option<u32> {
    if c.failed > 0 {
        Some(ink::red())
    } else if c.sorry > 0 {
        Some(ink::amber())
    } else {
        None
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

fn empty_review() -> Review {
    Review {
        source: String::new(),
        linked: Vec::new(),
        source_spans: Vec::new(),
        statement_spans: Vec::new(),
        shared_names: Vec::new(),
        unread: Vec::new(),
    }
}

impl ReviewView {
    fn target(&self) -> Option<&Target> {
        self.current.and_then(|i| self.targets.get(i))
    }

    /// Whether the contract pane, its Verify and statement controls and its footer info are offered.
    fn contracts_shown(&self) -> bool {
        self.current.is_some() && has_contracts(&self.targets) && self.native_contracts_enabled()
    }

    fn lean_label(&self) -> String {
        match self.target().map(|t| t.lean.as_slice()) {
            Some([only]) => only.display().to_string(),
            Some([]) => tr("Sin archivos Lean", "No Lean files").into(),
            Some(many) => localize!("{} archivos Lean", "{} Lean files", many.len()),
            None => String::new(),
        }
    }

    fn title(&self) -> String {
        match (self.target(), &self.root) {
            (Some(t), _) => t.module.clone(),
            // The selector beside it already names the workspace.
            (None, Some(root)) => self.editor.as_ref().map_or_else(String::new, |draft| {
                draft
                    .path
                    .strip_prefix(root)
                    .unwrap_or(&draft.path)
                    .display()
                    .to_string()
            }),
            (None, None) => String::new(),
        }
    }

    fn pick_workspace(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("Abrir workspace", "Open workspace").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(root) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| this.request_open_workspace(root, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn draft_modified(&self, cx: &App) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|draft| draft.editor.read(cx).modified())
    }

    /// Asks before an action that would drop an edited draft; otherwise just runs it.
    fn request_open_workspace(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.unsaved_file(cx).is_some() {
            self.ask(Pending::OpenWorkspace(root), cx);
        } else {
            self.open_workspace(root, cx);
        }
    }

    /// A press in the file list.
    fn request_open_target(&mut self, index: usize, cx: &mut Context<Self>) {
        self.leave_terminal(cx);
        self.open_target(index, cx);
    }

    fn open_workspace(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.activity == Activity::Saving {
            return;
        }
        self.confirm_clear = false;
        self.cancel_lint();
        let epoch = self.session.begin_open();
        self.execution_opening(cx);
        let discover = self.services.discover.clone();
        let searched = root.clone();
        let availability = self.services.availability.clone();
        let kept = self.services.drafts.clone();
        let trust = self.services.external.trust.clone();
        let found = cx.background_executor().spawn(async move {
            let found = discover(&searched);
            (
                found,
                availability(&searched),
                kept.load(&searched),
                trust(&searched),
            )
        });
        cx.spawn(async move |this, cx| {
            let (found, missing, drafts, trusted) = found.await;
            this.update(cx, |this, cx| {
                if this.session.open_epoch() != epoch {
                    return;
                }
                match found {
                    Ok(targets) => {
                        let previous = this.enter_workspace(Some(root), targets, cx);
                        this.missing = missing;
                        this.folder_trusted = trusted == Some(true);
                        // Leaving with edits was confirmed: they do not come back.
                        let reopened = previous.as_ref() == this.root.as_ref();
                        if let Some(previous) = previous {
                            this.forget_drafts(previous, cx);
                        }
                        match drafts {
                            Ok(drafts) if !reopened => this.restore_drafts(drafts, cx),
                            Ok(_) => {}
                            Err(e) => {
                                if let Some(root) = this.root.clone() {
                                    this.drafts_unread(&root, &e);
                                }
                            }
                        }
                        // No file opens by itself: the previous answer must not stay.
                        this.request_statements(cx);
                        this.open_waiting(cx);
                        if trusted.is_none()
                            && this.discard.is_none()
                            && let Some(root) = this.root.clone()
                        {
                            this.ask(Pending::Trust(trust::Ask { root, then: None }), cx);
                        }
                        this.remember_workspace(cx);
                        cx.notify();
                    }
                    Err(e) => {
                        this.execution_opened(false);
                        this.refresh_execution(cx);
                        this.notice = Some(localize!(
                            "No se pudo abrir {}: {e}",
                            "Could not open {}: {e}",
                            root.display()
                        ));
                        this.open_waiting(cx);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Puts away everything of the project being left, returned here, and makes `root` the
    /// open one; `None` leaves the window without a project.
    fn enter_workspace(
        &mut self,
        root: Option<PathBuf>,
        targets: Vec<Target>,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        self.execution_opened(self.root != root);
        let previous = self.root.clone();
        self.session
            .enter_workspace(previous.as_deref(), root.as_deref());
        self.root = root;
        self.folder_trusted = false;
        // A question about the folder being left has no answer any more.
        if matches!(self.discard, Some(Pending::Trust(_))) {
            self.discard = None;
        }
        self.targets = targets;
        self.missing = None;
        self.gathered = Default::default();
        self.ext.leave_project();
        self.load_activation(cx);
        self.load_extension_prefs(cx);
        self.setup_navigation(cx);
        self.analysed.clear();
        self.notice = None;
        self.current = None;
        self.stop_servers(cx);
        self.stop_surfaces(cx);
        self.close_media(cx);
        self.review = empty_review();
        // Never leave a previous root's draft editable in the new workspace.
        self.drop_draft(cx);
        self.windows.leave_project();
        previous
    }

    /// Leaves the window without a project and takes that one off the recent list. Its folder
    /// and the terminals stay as they are.
    fn close_workspace(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        // Another one was opened meanwhile, or its file is being written.
        if self.root.as_ref() != Some(&root) || self.activity == Activity::Saving {
            return;
        }
        self.confirm_clear = false;
        self.cancel_lint();
        // An opening on its way must not bring a project back.
        self.session.begin_open();
        self.execution_opening(cx);
        self.enter_workspace(None, Vec::new(), cx);
        self.notice = None;
        self.session.begin_statements();
        self.statements = StatementsView::NoWorkspace;
        self.selector.trees.clear();
        self.selector.here = None;
        self.forget_drafts(root.clone(), cx);
        self.forget_recent(root, cx);
        cx.notify();
    }

    fn open_target(&mut self, index: usize, cx: &mut Context<Self>) {
        self.open_at(index, None, cx);
    }

    fn open_at(&mut self, index: usize, jump: Option<Jump>, cx: &mut Context<Self>) {
        if let Some(target) = self.targets.get(index) {
            self.open_document(Some(index), target.rust.clone(), jump, cx);
        }
    }

    // Only a discovered Rust target participates in linking, baselines and verification.
    fn open_document(
        &mut self,
        index: Option<usize>,
        path: PathBuf,
        jump: Option<Jump>,
        cx: &mut Context<Self>,
    ) {
        self.nav.settings = false;
        // It belongs to this open alone: one that fails or is superseded takes it along.
        let replacing = std::mem::take(&mut self.windows.replacing);
        let beside = self.windows.beside;
        if self.activity == Activity::Saving {
            return;
        }
        let epoch = self.session.begin_open();
        self.execution_opening(cx);
        let load = self.document_loader(index, &path, true);
        let loaded = cx.background_executor().spawn(async move { load() });
        cx.spawn(async move |this, cx| {
            let loaded = loaded.await;
            this.update(cx, |this, cx| {
                if this.session.open_epoch() != epoch {
                    return;
                }
                this.execution_opened(false);
                match loaded {
                    Ok((review, readings)) => {
                        // Resolve against the new review before replacing a draft. The
                        // definition may have moved or disappeared since the click.
                        let definition = if let Some(Jump::Definition(theorem)) = &jump {
                            let Some(found) = catalog::definition(&review, theorem) else {
                                this.refresh_execution(cx);
                                return;
                            };
                            Some(found)
                        } else {
                            None
                        };
                        this.readings = readings;
                        this.show_review(index, review);
                        // Every open re-judges the last run against the inputs on disk now.
                        this.rejudge(cx);
                        this.current = index;
                        this.request_statements(cx);
                        this.selected = 0;
                        this.notice = this.kept.warning.take();
                        this.windows.beside = beside;
                        this.switch_draft(path.clone(), replacing, cx);
                        this.git_draft_opened(cx);
                        // The previous file's declarations must not show under the new one.
                        this.gathered = Default::default();
                        this.load_panel(cx);
                        // Following a declaration in the global list keeps its selection and scroll.
                        if this.nav.has_lean && !this.nav.catalog.all && this.using_catalog() {
                            this.load_catalog(cx);
                        }
                        if let Some(root) = &this.root
                            && let Ok(path) = path.strip_prefix(root)
                        {
                            this.nav.reveal(path, cx);
                        }
                        this.refresh_visible();
                        // The review may have colored only the top of the file.
                        this.schedule_highlight_after(std::time::Duration::ZERO, cx);
                        this.contracts.scroll_to(ListOffset {
                            item_ix: 0,
                            offset_in_item: px(0.),
                        });
                        if let Some((function, contract)) = definition {
                            this.reveal_definition(function, contract, cx);
                        } else if let Some(Jump::Line(line)) = jump {
                            this.reveal_line(Some(line), cx);
                        }
                    }
                    // An edit kept from before is all that is left: it goes on screen
                    // over the text it started from, so it can be read, copied or saved.
                    Err(e) if let Some(baseline) = this.kept_baseline(&path, cx) => {
                        let review = Review {
                            source: baseline,
                            ..empty_review()
                        };
                        this.show_review(None, review);
                        this.current = None;
                        this.switch_draft(path.clone(), replacing, cx);
                        this.notice = Some(localize!(
                            "No se pudo leer el archivo ({e}): se muestra lo que no guardaste",
                            "Could not read the file ({e}): showing what you had not saved"
                        ));
                        cx.notify();
                    }
                    Err(e) => {
                        this.git_open_failed(&path);
                        this.refresh_execution(cx);
                        this.notice = Some(localize!(
                            "No se pudo leer {}: {e}",
                            "Could not read {}: {e}",
                            path.display()
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Compares the last run with the inputs on disk off the UI thread. Its verdicts are
    /// masked until the answer for the latest request arrives.
    fn rejudge(&mut self, cx: &mut Context<Self>) {
        let Some(ticket) = self.session.begin_rejudge(self.root.is_some()) else {
            return;
        };
        let Some(root) = self.root.clone() else {
            return;
        };
        let refresh = self.services.refresh.clone();
        let task = cx
            .background_executor()
            .spawn(async move { refresh(&root) });
        cx.spawn(async move |this, cx| {
            let verdicts = task.await;
            this.update(cx, |this, cx| {
                if this.session.finish_rejudge(ticket, verdicts) {
                    this.rejudge(cx);
                    return;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn document_loader(
        &self,
        index: Option<usize>,
        path: &Path,
        first: bool,
    ) -> impl FnOnce() -> io::Result<(Review, Readings)> + Send + use<> {
        let services = self.services.clone();
        let target = index.and_then(|i| self.targets.get(i)).cloned();
        let root = self.root.clone();
        let path = path.to_owned();
        move || {
            if let Some(target) = target {
                let load = if first {
                    &services.load_first
                } else {
                    &services.load
                };
                let review = load(&target)?;
                let readings = review
                    .linked
                    .iter()
                    .map(|l| {
                        l.contracts
                            .iter()
                            .map(|t| (services.explain)(&t.statement))
                            .collect()
                    })
                    .collect();
                return Ok((review, readings));
            }
            let root = root.filter(|root| path.starts_with(root));
            let folder = root
                .as_deref()
                .or(path.parent().filter(|_| path.is_absolute()));
            let folder = folder.ok_or_else(|| io::Error::other("Missing folder"))?;
            let relative = path.strip_prefix(folder).map_err(io::Error::other)?;
            let source = services.navigation.read(folder, relative)?;
            Ok((
                Review {
                    source,
                    ..empty_review()
                },
                vec![],
            ))
        }
    }

    fn show_review(&mut self, index: Option<usize>, review: Review) {
        self.session.set_review_outdated(false);
        if let Some(index) = index {
            self.analysed.insert(index, review.clone());
        }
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
        self.statements = StatementsView::Pending;
        self.refresh_visible();
    }

    fn search_theorems(&mut self, query: &str, cx: &mut Context<Self>) {
        self.nav.theorem_query = query.trim().to_lowercase();
        self.filter_catalog();
        self.refresh_visible();
        self.contracts.reset(self.visible.len());
        cx.notify();
    }

    fn matches_theorem(&self, contract: &pr00fview_core::domain::symbols::Theorem) -> bool {
        theorem_shown(self.filtered, self.statements.state_of(&contract.name))
            && catalog::matches(contract, &self.nav.theorem_query)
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
        let mut visible = visible_functions(self.statement_filter, &self.review.linked, states);
        let changed = filtered != self.filtered;
        self.filtered = filtered;
        if !self.nav.theorem_query.is_empty() {
            visible.retain(|&index| {
                self.review.linked[index]
                    .contracts
                    .iter()
                    .any(|t| self.matches_theorem(t))
            });
        }
        let old = std::mem::replace(&mut self.visible, visible);
        if changed {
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
        if (self.filtered || !self.nav.theorem_query.is_empty())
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
        let ticket = self.session.begin_statements();
        self.confirm_clear = false;
        self.statements = StatementsView::Pending;
        let (Some(index), Some(target)) = (self.current, self.target().cloned()) else {
            self.statements = StatementsView::NoWorkspace;
            return;
        };
        let Some(root) = self.root.clone() else {
            self.statements = StatementsView::NoWorkspace;
            self.refresh_visible();
            return;
        };
        let check = self.services.statements.check.clone();
        let task = cx
            .background_executor()
            .spawn(async move { check(&root, &target) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.session.is_current_statements(ticket) && this.current == Some(index) {
                    this.statements = StatementsView::from_result(result);
                    this.refresh_visible();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Key `a` and its menu entry: writes the baseline at once, with no confirmation, and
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
        self.session.begin_statements();
        self.statements = StatementsView::Pending;
        let workspace = self.session.workspace();
        let accept = self.services.statements.accept.clone();
        let task = cx
            .background_executor()
            .spawn(async move { accept(&root, &target, &check) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.session.workspace() == workspace {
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
        self.session.begin_statements();
        self.statements = StatementsView::Pending;
        let workspace = self.session.workspace();
        let accept_one = self.services.statements.accept_one.clone();
        let task = cx.background_executor().spawn({
            let name = name.clone();
            async move { accept_one(&root, &target, &check, &name) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.session.workspace() == workspace {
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
        self.session.begin_statements();
        self.statements = StatementsView::Pending;
        let workspace = self.session.workspace();
        let task = cx
            .background_executor()
            .spawn(async move { change(&root, &target, &check) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.session.workspace() == workspace {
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

    /// Key `z` and its menu entry: puts back the statements the last acceptance replaced.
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
        self.session.begin_statements();
        self.statements = StatementsView::Pending;
        let workspace = self.session.workspace();
        let undo = self.services.statements.undo.clone();
        let task = cx
            .background_executor()
            .spawn(async move { undo(&root, &target) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.session.workspace() == workspace {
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
        if let Some(path) = self.editor.as_ref().map(|d| d.path.clone()) {
            self.save_draft(path, None, None, cx);
        }
    }

    /// Writes the draft of `path`, on screen or waiting in its window, if the disk still holds
    /// `expected`, by default what was opened. `closing` is closed once everything is written.
    fn save_draft(
        &mut self,
        path: PathBuf,
        expected: Option<String>,
        closing: Option<windows::WindowRef>,
        cx: &mut Context<Self>,
    ) {
        let on_screen = self.editor.as_ref().is_some_and(|d| d.path == path);
        let index = if on_screen {
            self.current
        } else {
            self.targets.iter().position(|t| t.rust == path)
        };
        let Some(editor) = self.draft_of(&path).map(|d| d.editor.clone()) else {
            return;
        };
        if index.is_some_and(|i| self.targets.get(i).is_none_or(|t| t.rust != path))
            || !self.activity.start(Activity::Saving)
        {
            // Asked for in a question that is gone by now: say why the window stays.
            if closing.is_some() {
                let file = path.display();
                self.notice = Some(localize!(
                    "No se puede guardar {file} ahora: sigue abierto",
                    "Cannot save {file} right now: it stays open"
                ));
                cx.notify();
            }
            return;
        }
        let edited = editor.read(cx).text().to_owned();
        let persisted = expected.unwrap_or_else(|| editor.read(cx).persisted().to_owned());
        let destination = path.clone();
        let load = self.document_loader(index, &path, false);
        let look = self.document_loader(index, &path, false);
        // Invalidate pending opens. New opens wait until write and read-back finish.
        self.session.begin_open();
        self.invalidate_execution();
        cx.notify();
        let root = self.root.clone();
        let save = self.services.save.clone();
        let task = cx.background_executor().spawn(async move {
            let result = save(root.as_deref(), &destination, &persisted, &edited).map(|()| {
                load().and_then(|(review, readings)| {
                    confirmed_reload(Ok(review), &edited).map(|review| (review, readings))
                })
            });
            // What the question to overwrite is about.
            let theirs = matches!(result, Err(SaveError::ChangedOnDisk))
                .then(|| look().ok().map(|(review, _)| review.source))
                .flatten();
            (edited, result, theirs)
        });
        cx.spawn(async move |this, cx| {
            let (written, result, theirs) = task.await;
            this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                this.refresh_execution(cx);
                match result {
                    Err(e) => {
                        if on_screen
                            && matches!(e, SaveError::ChangedOnDisk | SaveError::Unreadable(_))
                        {
                            this.session.set_review_outdated(true);
                        }
                        this.notice = Some(save_failed_notice(&path, &e));
                        if let Some(theirs) = theirs {
                            let pending = Pending::Overwrite {
                                path,
                                theirs,
                                closing,
                            };
                            this.ask(pending, cx);
                        }
                    }
                    Ok(reloaded) => {
                        editor.update(cx, |editor, cx| editor.mark_persisted(written, cx));
                        if on_screen {
                            this.lsp_saved(cx);
                        }
                        this.outdate_execution();
                        this.session.invalidate_after_save();
                        if path.extension().is_some_and(|e| e == "lean") {
                            this.analysed.clear();
                        }
                        this.refresh_navigation(&path, cx);
                        this.notice = Some(match reloaded {
                            // The review on screen is of another file.
                            _ if !on_screen => tr(SAVED_NOTICE, "Saved").into(),
                            Ok((review, readings)) => {
                                this.readings = readings;
                                this.show_review(index, review);
                                if index.is_some() {
                                    this.apply_review_colors(cx);
                                } else {
                                    this.schedule_highlight(cx);
                                }
                                this.request_statements(cx);
                                tr(SAVED_NOTICE, "Saved").into()
                            }
                            Err(e) => {
                                this.session.set_review_outdated(true);
                                reload_failed_notice(&path, &e)
                            }
                        });
                        // What was typed while it was being written keeps the window open.
                        if let Some(window) = closing
                            && !editor.read(cx).modified()
                        {
                            this.drop_file(&window, cx);
                        }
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
        self.lsp_leave();
        let Some(draft) = self.editor.take() else {
            return;
        };
        // The editor had the keyboard, or the window should: shortcuts work again.
        self.refocus = true;
        self.discard = None;
        if draft.editor.read(cx).modified() {
            self.notice = Some(discarded_notice(&draft.path));
        }
    }

    /// Key `v`, the menu entry and the bar button. Never automatic, and never overlaps a save.
    pub(super) fn start_verify(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if !self.native_contracts_enabled() {
            return;
        }
        self.confirm_clear = false;
        if may_start(true, self.missing.as_deref(), self.activity)
            && !self.trusted_for(trust::Then::Verify, cx)
        {
            return;
        }
        if !may_start(true, self.missing.as_deref(), self.activity)
            || !self.activity.start(Activity::Verifying)
        {
            return;
        }
        cx.notify();
        let workspace = self.session.workspace();
        let verify = self.services.verify.clone();
        let task = cx.background_executor().spawn(async move { verify(&root) });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                if this.session.workspace() == workspace {
                    this.session.record_run(done);
                    this.analyse_unopened(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After a run: load, off the UI thread, the files not analysed yet, so the file list
    /// can tint their names. Nothing is loaded at open time.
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
        let ticket = self.session.verdict_ticket();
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
                if this.session.is_current_verdicts(ticket) {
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
        if reveal != View::Lean
            && let Some(draft) = &self.editor
            && !draft.editor.read(cx).modified()
        {
            // Line `n` is row `n - 1`. A draft with edits no longer lines up with the review.
            let row = self.review.linked[index].function.line.saturating_sub(1);
            draft
                .editor
                .update(cx, |editor, cx| editor.scroll_to_line(row, cx));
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

    /// The editor of the file just opened, from its source and colors. Subscribes to what the
    /// editor reports: text changes (recolor) and presses on the gutter (select a function).
    fn new_draft(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let text = self.review.source.clone();
        let colors = editor::Colors::new(text.clone(), &self.review.source_spans);
        let draft = self.make_draft(path, text, None, cx);
        draft
            .editor
            .update(cx, |editor, cx| editor.set_colors(colors, cx));
        self.editor = Some(draft);
        self.lsp_open(cx);
    }

    /// `kept` is an edit from before, put over `text` before anything listens: restoring
    /// it is not typing, and must not cancel a file that is being opened.
    fn make_draft(
        &mut self,
        path: PathBuf,
        text: String,
        kept: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Draft {
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(text, cx);
            if let Some(kept) = kept {
                editor.restore(kept, cx);
            }
            editor
        });
        let subscriptions = vec![
            cx.subscribe(&editor, |_, _, _: &editor::SummaryChanged, cx| cx.notify()),
            cx.subscribe(&editor, |this, _, _: &editor::TextChanged, cx| {
                // An open requested before this edit must not overwrite a new draft.
                this.session.begin_open();
                this.schedule_highlight(cx);
                this.git_text_changed(cx);
                this.lsp_edited(cx);
            }),
            cx.subscribe(&editor, |this, _, event: &editor::Pointed, cx| {
                this.lsp_pointed(event.0, cx)
            }),
            cx.subscribe(&editor, |this, _, event: &editor::Completing, cx| {
                this.lsp_completion(event.offset, event.request, cx)
            }),
            cx.subscribe(&editor, |this, _, event: &editor::LinkAsked, cx| {
                this.lsp_link(event.0.clone(), cx)
            }),
            cx.subscribe(&editor, |this, _, event: &editor::MenuAsked, cx| {
                this.open_editor_menu(event.0, event.1, cx)
            }),
            cx.subscribe(&editor, |this, _, event: &editor::DefinitionAsked, cx| {
                this.lsp_definition(event.0, cx)
            }),
            cx.subscribe(&editor, |this, _, event: &editor::FoldClicked, cx| {
                this.git_unfold(event.0, cx)
            }),
            cx.subscribe(&editor, |this, _, event: &editor::LineClicked, cx| {
                // Marks exist only while the draft matches the review, so the row is a review line.
                if let Some(&Some(index)) = this.function_at.get(event.0) {
                    this.select(index, View::Lean, cx);
                }
            }),
        ];
        Draft {
            path,
            editor,
            _subscriptions: subscriptions,
        }
    }

    /// Colors the editor from the review on screen (same text right after a load or a save).
    fn apply_review_colors(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.editor else {
            return;
        };
        let colors = editor::Colors::new(self.review.source.clone(), &self.review.source_spans);
        draft
            .editor
            .update(cx, |editor, cx| editor.set_colors(colors, cx));
    }

    /// Recolors the editor text shortly after the last edit, off the UI thread. Only the
    /// newest request runs, and its answer is used only if the text is still the same.
    fn schedule_highlight(&mut self, cx: &mut Context<Self>) {
        self.schedule_highlight_after(HIGHLIGHT_DEBOUNCE, cx);
    }

    fn schedule_highlight_after(&mut self, delay: std::time::Duration, cx: &mut Context<Self>) {
        let Some(draft) = &self.editor else {
            return;
        };
        self.highlight_epoch += 1;
        let epoch = self.highlight_epoch;
        let editor = draft.editor.clone();
        let name = language_name(&draft.path).to_string();
        let highlight = self.services.highlight.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let Ok(Some(text)) = this.update(cx, |this, cx| {
                (this.highlight_epoch == epoch).then(|| editor.read(cx).text().to_string())
            }) else {
                return;
            };
            let spans = cx
                .background_executor()
                .spawn({
                    let text = text.clone();
                    async move { fit(&text, highlight(&name, &text)) }
                })
                .await;
            this.update(cx, |this, cx| {
                if this.highlight_epoch != epoch {
                    return;
                }
                editor.update(cx, |editor, cx| {
                    if editor.text() == text {
                        editor.set_colors(editor::Colors::new(text, &spans), cx);
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    /// The pointer let go: `at` is `None` when it did so outside the window.
    fn release_pointer(&mut self, at: Option<gpui::Point<gpui::Pixels>>, cx: &mut Context<Self>) {
        match at {
            Some(at) => self.release_drag(at, cx),
            None => self.cancel_drag(cx),
        }
        self.release_seek(cx);
        self.settle_switch(cx);
        self.release_slider(cx);
        self.release_frame(cx);
        self.terminals.dock_grab = None;
        self.release_below();
        if self.layout.drag.take().is_some() | self.terminals.grabbed.take().is_some() {
            cx.notify()
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Of the review's keys, only those of a dialog act there.
        if self.renaming()
            || self.terminals.manage.is_some()
            // What is written there is a search.
            || self.terminals.profile_menu.is_some()
            || self.only_ai() && self.discard.is_none()
        {
            return;
        }
        if self.discard.is_none()
            && (self.nav.captures(window, cx)
                || self.terminals.captures(window, cx)
                || self.surface_captures(window, cx)
                || (self.find.captures(window, cx)
                    && !keys::pressed(Command::Save, &event.keystroke)))
        {
            return;
        }
        let key = event.keystroke.key.as_str();
        let plain = !event.keystroke.modifiers.modified();
        if self.discard.is_none() && plain && self.media_key(key, window, cx) {
            return;
        }
        if std::mem::take(&mut self.confirm_clear) {
            cx.notify();
        }
        let editor_focused = self
            .editor
            .as_ref()
            .is_some_and(|d| d.editor.focus_handle(cx).contains_focused(window, cx));
        if keys::pressed(Command::GoToDefinition, &event.keystroke) {
            if editor_focused
                && self.discard.is_none()
                && let Some(draft) = &self.editor
            {
                let cursor = draft.editor.read(cx).cursor();
                self.lsp_definition(cursor, cx);
            }
            return;
        }
        let route = route_key(
            key,
            &event.keystroke.modifiers,
            self.discard.is_some(),
            editor_focused,
            self.draft_modified(cx),
        );
        // The draft is hidden behind the terminal or a comparison: nothing saves it from there.
        if (self.terminals.shown || self.draft_hidden()) && route == KeyRoute::Save {
            return;
        }
        match route {
            KeyRoute::Cancel => {
                self.cancel_discard(window, cx);
                return;
            }
            KeyRoute::Save => {
                self.save(cx);
                return;
            }
            KeyRoute::Ignore => return,
            KeyRoute::Shortcut => {}
        }
        // The review is hidden: its shortcuts must not act on it.
        if self.terminals.shown || self.code_covered() {
            return;
        }
        let runs = |command| keys::pressed(command, &event.keystroke);
        let view = [
            (Command::ViewCode, View::Rust),
            (Command::ViewBoth, View::Both),
            (Command::ViewChecks, View::Lean),
        ]
        .into_iter()
        .find(|(command, _)| runs(*command));
        let step = if runs(Command::PreviousTheorem) {
            -1
        } else if runs(Command::NextTheorem) {
            1
        } else {
            let statements = !self.using_catalog() && self.lean_actions_on();
            if runs(Command::Verify) && self.contracts_shown() && self.lean_actions_on() {
                self.start_verify(cx);
            } else if runs(Command::Accept) && statements {
                self.start_accept(cx);
            } else if runs(Command::UndoAccept) && statements {
                self.start_undo(cx);
            } else if let Some((_, view)) = view.filter(|_| self.panel_offered()) {
                self.view = view;
                cx.notify();
            }
            return;
        };
        if self.provider_tab().is_some() {
            self.step_provider_row(step, cx);
        } else if self.using_catalog() {
            self.catalog_step(step, cx);
        } else {
            self.move_selection(step, cx);
        }
    }

    /// The menu bar.
    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        // A narrow window wraps the bar instead of hiding any of it.
        row()
            .flex_none()
            .flex_wrap()
            .min_h(zpx(36.))
            .py(zpx(3.))
            .px(zpx(10.))
            .gap(zpx(8.))
            .bg(rgb(ink::panel()))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                row()
                    .flex_none()
                    .gap(zpx(7.))
                    .text_color(rgb(ink::white()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(Icon::Logo, ink::white()))
                    .child(
                        // The monospace font's slashed zero, so the name is not read as "OO".
                        div()
                            .font(gpui::Font {
                                features: gpui::FontFeatures(Arc::new(vec![("zero".into(), 1)])),
                                weight: FontWeight::SEMIBOLD,
                                ..gpui::font(self.mono)
                            })
                            .child("Pr00fview"),
                    ),
            )
            .child(self.menu_titles(cx))
            .children(self.worktree_selector(cx))
            .children(self.header_tools(cx))
            .children(self.role_heading())
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(ink::muted()))
                    .text_size(zpx(12.))
                    .font_family(self.mono)
                    .child(self.title()),
            )
            .children(
                self.update_button(cx)
                    .map(|button| row().flex_1().justify_end().child(button)),
            )
    }

    /// The Rust / Both / Lean choice; it goes back to the code.
    fn show_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.leave_terminal(cx);
        self.surface_behind(cx);
        if self.git_view_shown() {
            self.close_git_view(cx);
        }
        self.confirm_clear = false;
        self.view = view;
        cx.notify();
    }

    /// One line for the footer: the run outcome or why there is none.
    fn verification_line(&self, verdicts: &[Verdict]) -> String {
        if self.activity == Activity::Verifying {
            return tr("Verificando…", "Verifying…").into();
        }
        let off = unavailable(self.root.is_some(), self.missing.as_deref());
        match (&self.session.evidence().run, off) {
            (None, Some(off)) => off,
            (run, off) => {
                let tally = Tally::of(verdicts);
                let line = match Language::current() {
                    Language::Spanish => run_line(run.as_ref(), &tally),
                    Language::English => english_run_line(run.as_ref(), &tally),
                };
                match off {
                    Some(off) => format!("{line} · {off}"),
                    None => line,
                }
            }
        }
    }

    fn footer(&self, wide: bool, verdicts: &[Verdict], cx: &mut Context<Self>) -> Div {
        let count = self.review.linked.len();
        // A provider tab shows its own count and none of Lean's counters.
        let provider = self.provider_tab();
        let lean = provider.is_none();
        let contracts = self.contracts_shown() && lean;
        let nav = [(-1, Icon::Previous), (1, Icon::Next)];
        row()
            .relative()
            .flex_none()
            .h(zpx(42.))
            .px(zpx(20.))
            .gap(zpx(14.))
            .border_t_1()
            .border_color(rgb(ink::line()))
            .text_color(rgb(ink::muted()))
            .text_size(zpx(12.))
            .children(self.profile_button(cx))
            .when_some(self.lsp_status(), |el, status| {
                el.child(self.lsp_entry(status, cx)).child(separator())
            })
            .when(wide && count > 0 && contracts, |el| {
                el.children(self.function_counts().map(|(state, n, label)| {
                    row()
                        .gap(zpx(7.))
                        .child(marker(state))
                        .child(format!("{n} {label}"))
                }))
                .child(separator())
            })
            .when(contracts, |el| {
                el.child(
                    div()
                        .min_w_0()
                        .flex_shrink(1.)
                        .truncate()
                        .child(self.verification_line(verdicts)),
                )
            })
            .when_some(
                self.statements
                    .footer_note()
                    .filter(|_| self.editor.is_some() && !self.using_catalog() && lean),
                |el, note| el.child(div().min_w_0().flex_shrink(1.).truncate().child(note)),
            )
            .when_some(
                self.notice.clone(), // Empty workspaces can also discard a draft.
                |el, n| el.child(div().min_w_0().flex_shrink(1.).truncate().child(n)),
            )
            .when(
                contracts && wide && self.session.evidence().run.is_some(),
                |el| {
                    el.child(div().flex_none().child(tr(
                        SUFFICIENCY_NOTE,
                        "A proved contract may still be insufficient",
                    )))
                },
            )
            .child(div().flex_1())
            .child(self.footer_actions(cx))
            .when(lean && self.using_catalog() && self.has_theorems(), |el| {
                el.child(counted(
                    self.nav.catalog.visible.len(),
                    tr("teorema", "theorem"),
                    tr("teoremas", "theorems"),
                ))
            })
            .when(lean && !self.using_catalog(), |el| {
                el.children(selection_text(
                    self.filtered || !self.nav.theorem_query.is_empty(),
                    &self.visible,
                    self.selected,
                    count,
                ))
            })
            .when(
                lean && !self.using_catalog() && self.visible.len() > 1,
                |el| {
                    el.child(row().gap(zpx(4.)).children(nav.into_iter().enumerate().map(
                        |(id, (step, arrow))| {
                            let target = step_visible(&self.visible, self.selected, step);
                            row()
                                .id(("nav", id))
                                .justify_center()
                                .size(zpx(28.))
                                .rounded(zpx(4.))
                                .border_1()
                                .border_color(rgb(ink::line()))
                                .child(icon(
                                    arrow,
                                    if target.is_some() {
                                        ink::white()
                                    } else {
                                        ink::disabled()
                                    },
                                ))
                                .when_some(target, |el, i| {
                                    el.cursor_pointer()
                                        .hover(|s| s.bg(rgb(ink::selected())))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            // What it selects is in the code view.
                                            this.leave_terminal(cx);
                                            this.select(i, View::Both, cx)
                                        }))
                                })
                        },
                    )))
                },
            )
            .child(separator())
            .child(self.terminal_button(cx))
            .child(self.dock_grip("footer-grip", cx))
    }

    fn function_counts(&self) -> [(FunctionState, usize, &'static str); 5] {
        let c = Coverage::of(&self.states.functions);
        [
            (
                FunctionState::Contracts(Standing::Proved),
                c.proved,
                tr("probadas", "proved"),
            ),
            (
                FunctionState::Contracts(Standing::HasSorry),
                c.sorry,
                tr("con sorry", "with sorry"),
            ),
            (
                FunctionState::Contracts(Standing::Failed),
                c.failed,
                tr("fallidas", "failed"),
            ),
            (
                FunctionState::Contracts(Standing::Unverified),
                c.pending,
                tr("pendientes", "pending"),
            ),
            (
                FunctionState::NoContract,
                c.uncovered,
                tr("sin contrato", "unlinked"),
            ),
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

    fn empty_state(&self) -> Div {
        let message = self.notice.clone().unwrap_or_else(|| {
            if self.root.is_some() {
                tr(
                    "Elegí un archivo en el explorador.",
                    "Choose a file in the explorer.",
                )
                .into()
            } else {
                tr(
                    "Elegí la carpeta de un workspace en Archivo › Abrir….",
                    "Choose a workspace folder with File › Open….",
                )
                .into()
            }
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(zpx(8.))
            .p(zpx(20.))
            .text_color(rgb(ink::muted()))
            .child(message)
            .child(tr(
                "Convención: código en src/ y contratos Lean en verification/.",
                "Code goes in src/ and Lean contracts in verification/.",
            ))
    }
}

impl Render for ReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.note_beside();
        if std::mem::take(&mut self.refocus) {
            let chat = self.only_ai().then(|| self.chat_focus(cx));
            window.focus(
                if let Some(chat) = &chat {
                    chat
                } else if self.terminals.shown {
                    &self.terminals.focus
                } else if self.nav.explorer.keep {
                    &self.nav.explorer.focus
                } else {
                    &self.focus
                },
                cx,
            );
        }
        self.leave_closed_box(window, cx);
        self.surface_focus(window, cx);
        scrollbar::nothing_over();
        // Once the folder is open: a shell opened before would start elsewhere.
        if self.root.is_some() && std::mem::take(&mut self.nav.arranging) {
            self.arrange(window, cx);
        }
        let title = self.window_title();
        if title != self.window_titled {
            window.set_window_title(&title);
            self.window_titled = title;
        }
        // The sizes GPUI counts in rems follow the zoom with the rest.
        window.set_rem_size(zpx(16.));
        self.nav.look.window = window.viewport_size();
        let width = window.viewport_size().width;
        self.follow_side(cx);
        let widths = self.widths(window);
        // What the bar takes while it shows, also on its way out.
        let side_width = self.layout.widths(width.into(), true, true).side;
        let wide = width >= zpx(620.);
        let stacked = widths.stacked;
        self.git_scrolled(cx);
        self.git_prepare(f32::from(width) - layout_left(widths.side), window, cx);
        self.prepare_markdown(cx);
        self.prepare_media(window, cx);
        let dirty = self.draft_modified(cx);
        let verdicts = self.session.visible(self.activity, dirty);
        self.states = review_states(&self.review, &verdicts);
        let modal = self.discard.clone();
        div()
            .id("review")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(ink::page()))
            .text_color(rgb(ink::text()))
            .text_size(zpx(13.))
            .line_height(zpx(20.))
            .track_focus(&self.focus)
            // Every click, before whatever it opens: Shift asks for a new window.
            .capture_any_mouse_down(cx.listener(|v, e: &gpui::MouseDownEvent, _, _| {
                v.windows.beside = e.modifiers.shift;
            }))
            .on_key_down(cx.listener(Self::on_key))
            .on_key_up(cx.listener(|v, e: &gpui::KeyUpEvent, _, cx| {
                if e.keystroke.key == "space" {
                    v.release_space(cx)
                }
            }))
            .on_mouse_move(cx.listener(Self::resize))
            .on_mouse_move(cx.listener(Self::drag_move))
            .on_mouse_move(cx.listener(Self::drag_dock))
            .on_mouse_move(cx.listener(Self::drag_below))
            .on_mouse_move(cx.listener(Self::slide_switch))
            .on_mouse_move(cx.listener(Self::drag_slider))
            .on_mouse_move(cx.listener(Self::drag_frame))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, _, cx| {
                    v.release_pointer(Some(e.position), cx)
                }),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|v, _, _, cx| v.release_pointer(None, cx)),
            )
            .map(|el| {
                if self.only_ai() {
                    return el.child(self.chat_view(window, cx));
                }
                if self.full_screen_shown() {
                    return el.child(self.full_screen_view(cx));
                }
                el.child(self.toolbar(cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .child(self.rail(widths.side <= 0., cx))
                            .when(wide && (widths.side > 0. || self.side.sliding), |el| {
                                el.child(self.sliding_side(side_width, cx))
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .children({
                                        let aside = (!self.terminals.shown
                                            && !self.settings_shown()
                                            && !self.code_covered())
                                        .then(|| self.file_actions(cx))
                                        .flatten();
                                        self.file_bar(aside, cx)
                                    })
                                    .children(self.terminal_bar(cx))
                                    .child(if self.terminals.shown {
                                        let available = f32::from(width) - layout_left(widths.side);
                                        self.terminal_view(available, window, cx)
                                    } else if self.settings_shown() {
                                        div()
                                            .flex()
                                            .flex_1()
                                            .min_w_0()
                                            .min_h_0()
                                            .child(self.settings_view(cx))
                                    } else if self.git_view_shown() {
                                        self.git_diff(cx)
                                    } else if self.media_shown() {
                                        self.media_view(cx)
                                    } else if self.surface_shown() {
                                        self.surface_view(cx)
                                    } else {
                                        self.code_and_checks(stacked, widths.lean, cx)
                                    })
                                    .children(self.surface_below(window, cx))
                                    .children(self.terminal_dock(window, cx)),
                            )
                            .when(widths.side > 0. && width < zpx(620.), |el| {
                                el.child(self.narrow_sidebar(widths.side, cx))
                            }),
                    )
                    .child(self.footer(width >= zpx(720.), &verdicts, cx))
            })
            .children(self.file_menu(cx))
            .children(self.notes_menu(cx))
            .children(self.explorer_menu(cx))
            .children(self.item_menu(cx))
            .children(self.editor_menu(cx))
            .children(self.new_menu(cx))
            .children(self.profile_menu(cx))
            .children(self.manage_profiles(cx))
            .children(self.lsp_menu(cx))
            .children(self.rename_field(cx))
            .children(self.window_menu(cx))
            .children(self.sound_modal(window, cx))
            .children(self.task_popups(window, cx))
            .children(self.link_modal(cx))
            .children(self.worktrees_modal(cx))
            .children(self.toasts(cx))
            .children(self.flash_message())
            .children(self.font_warning(cx))
            .children(self.drag_label())
            .children(self.lsp_popup())
            .when(self.dragging(), |el| {
                el.cursor(gpui::CursorStyle::ClosedHand)
            })
            .children(self.navigation_overlay(cx))
            .children(modal.map(|pending| self.discard_modal(&pending, cx)))
            .children(self.close_terminal_modal(cx))
            .children(self.worker_modal(cx))
            .children(self.restart_modal(cx))
            .children(self.welcome_view(window, cx))
    }
}

pub use welcome::ask_how_to_personalize;

/// Applies the stored interface preferences; call it before `run`.
pub fn load_preferences(stored: impl Fn(&str) -> io::Result<String>) {
    if let Ok(code) = stored(settings::ZOOM) {
        settings::set_zoom(settings::zoom_from(&code));
    }
    settings::set_wrapped(settings::wrap_from(stored(settings::WRAP).ok().as_deref()));
    settings::set_hidden_files(
        stored(settings::HIDDEN_FILES).is_ok_and(|code| code.trim() == settings::wrap_code(true)),
    );
    settings::set_beside_view(stored(settings::BESIDE_VIEW).ok().as_deref());
    settings::set_sessions_view(stored(settings::SESSIONS_VIEW).ok().as_deref());
    if let Ok(images) = stored(appearance::IMAGES) {
        appearance::set_added_images(&images);
    }
    if let Ok(custom) = stored(theme::CUSTOM_PALETTES) {
        theme::load_custom(&custom);
    }
    let chosen = |name| stored(name).is_ok_and(|code| code.trim() == settings::wrap_code(true));
    settings::set_reduced_motion(chosen(settings::REDUCED_MOTION));
    theme::set_high_contrast(chosen(theme::HIGH_CONTRAST));
    // On unless it was switched off.
    let copies = stored(settings::COPY_ON_SELECT_NAME);
    settings::set_copy_on_select(
        !copies.is_ok_and(|code| code.trim() == settings::wrap_code(false)),
    );
    settings::set_unlisted(&stored(settings::UNLISTED).unwrap_or_default());
    settings::set_hidden_commands(&stored(settings::HIDDEN_COMMANDS).unwrap_or_default());
    settings::set_pinned_commands(&stored(settings::PINNED_COMMANDS).unwrap_or_default());
    theme::choose_palette(None);
    // Before the appearance, which is stored as what differs from the palette.
    if let Ok(name) = stored(theme::PALETTE) {
        theme::choose_palette(Some(name.trim()));
    }
    settings::load_colorings(|name| stored(name).ok());
    settings::set_env_hidden(settings::switched_on(
        stored(settings::HIDE_ENV).ok().as_deref(),
    ));
    if let Ok(appearance) = stored(theme::APPEARANCE) {
        theme::set(theme::Appearance::from_stored(&appearance));
    }
    if let Ok(chosen) = stored(ai::AI_PREFERENCE) {
        ai::set_stored(&chosen);
    }
    ai::set_default_agent(&stored(ai::DEFAULT_AGENT).unwrap_or_default());
    profiles::set_stored(&stored(profiles::SELECTED).unwrap_or_default());
    welcome::set_stored(stored(welcome::FRONT).ok().as_deref());
    if let Ok(chosen) = stored(sounds::SOUNDS) {
        sounds::set_stored(&chosen);
    }
    lsp::set_stored(&stored(lsp::CHOICE).unwrap_or_default());
    if let Ok(chosen) = stored(keys::KEYS) {
        keys::set_stored(&chosen);
    }
    if let Ok(roots) = stored(settings::HISTORY) {
        settings::load_git_views(&roots);
    }
}

/// The stored terminal list and the service that keeps its processes.
pub type TerminalService = (
    pr00fview_core::ports::terminal::SavedList,
    Box<dyn pr00fview_core::ports::terminal::TerminalHost>,
);

/// Opens the review window and blocks until it closes.
pub fn run(mode: Mode, services: Services, terminals: TerminalService, instance: Option<Instance>) {
    let kill_servers = services.external.kill_servers.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        // Without a display server GPUI opens windows nobody sees instead of failing.
        if cx.compositor_name() == "headless" {
            panic!("failed to open window: neither DISPLAY nor WAYLAND_DISPLAY is set");
        }
        editor::bind_keys(cx);
        // GPUI would otherwise hide the pointer on typing and shortcuts.
        cx.set_cursor_hide_mode(CursorHideMode::Never);
        let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
        let fonts = cx.text_system().all_font_names();
        theme::set_installed(fonts.clone());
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
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(380.), px(360.))),
                app_id: Some("pr00fview".into()),
                // No frame cap while unfocused or on battery: terminals keep their pace.
                inactive_frame_interval: None,
                low_power_frame_interval: None,
                thermal_frame_interval: None,
                titlebar: Some(TitlebarOptions {
                    title: Some("Pr00fview".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(window, cx);
                    let intercept = cx.listener(ReviewView::intercept);
                    cx.intercept_keystrokes(intercept).detach();
                    cx.defer_in(window, |v, window, cx| {
                        v.terminals.window_active = window.is_window_active();
                        v.watch_disk(cx);
                        v.watch_drafts(cx);
                        v.watch_tasks(cx);
                        v.watch_extensions(cx);
                        let view = cx.entity().downgrade();
                        window.on_window_should_close(cx, move |_, cx| {
                            view.update(cx, |v, cx| {
                                v.flush_drafts(cx);
                                v.flush_notes();
                            })
                            .ok();
                            true
                        });
                        v.watch_git(cx);
                    });
                    cx.observe_window_activation(window, |v, window, cx| {
                        v.release_space(cx);
                        v.layout.drag = None;
                        v.terminals.window_active = window.is_window_active();
                        if window.is_window_active() {
                            v.invalidate_execution();
                            v.refresh_execution(cx);
                            if v.terminals.shown {
                                v.load_terminal_diff(cx);
                            } else {
                                v.reload_git(cx);
                            }
                            cx.notify();
                        }
                    })
                    .detach();
                    let mut view = ReviewView {
                        update: Default::default(),
                        panel: Default::default(),
                        gathered: Default::default(),
                        ext: Default::default(),
                        lint: Default::default(),
                        lsp: Default::default(),
                        editing: Default::default(),
                        new_terminal: Default::default(),
                        task_popups: Default::default(),
                        execution: Default::default(),
                        nav: Navigator::new(cx),
                        chat: chat::Chat::new(cx),
                        terminals: terminals::Terminals::new(cx),
                        notes: notes::Notes::new(cx),
                        worktrees: Default::default(),
                        find: find::Find::new(cx),
                        menus: Default::default(),
                        selector: Default::default(),
                        saving_language: false,
                        unsaved: Default::default(),
                        persisting: false,
                        readings: Vec::new(),
                        layout: Layout::default(),
                        side: Default::default(),
                        services: Arc::new(services),
                        root: None,
                        targets: Vec::new(),
                        current: None,
                        notice: None,
                        session: Default::default(),
                        review: empty_review(),
                        lines: Vec::new(),
                        line_styles: Vec::new(),
                        statement_styles: Vec::new(),
                        colors: true,
                        env_shown: false,
                        surfaces: Default::default(),
                        markdown: Default::default(),
                        media: Default::default(),
                        states: ReviewStates::default(),
                        activity: Activity::Idle,
                        missing: None,
                        analysed: HashMap::new(),
                        mono,
                        selected: 0,
                        view: View::Both,
                        focus,
                        editor: None,
                        discard: None,
                        highlight_epoch: 0,
                        refocus: false,
                        window_titled: "Pr00fview".into(),
                        folder_trusted: false,
                        contracts: ListState::new(0, ListAlignment::Top, zpx(300.)).measure_all(),
                        function_at: Vec::new(),
                        statements: StatementsView::default(),
                        confirm_clear: false,
                        modal_choice: 0,
                        windows: Default::default(),
                        kept: Default::default(),
                        statement_filter: StatementFilter::default(),
                        visible: Vec::new(),
                        filtered: false,
                    };
                    view.load_activation(cx);
                    view.check_update(cx);
                    view.check_releases(false, cx);
                    view.terminals.window_active = window.is_window_active();
                    view.guard_servers(cx);
                    view
                })
            },
        );
        // The window opens on the next turn of the event loop; the rest waits for it.
        cx.spawn(async move |cx| {
            let window = open.await.expect("failed to open window");
            cx.update(|cx| {
                window
                    .update(cx, |view, _, cx| {
                        let (list, host) = terminals;
                        view.connect_terminals(list, host, cx);
                        view.refresh_backdrops(cx);
                    })
                    .ok();
                window
                    .update(cx, |view, window, cx| {
                        let Some(instance) = instance else { return };
                        let publish = instance.publish.clone();
                        view.serve_instance(instance, cx);
                        cx.observe_window_activation(window, move |v, window, _| {
                            if window.is_window_active() {
                                publish(v.root.as_deref(), true);
                            }
                        })
                        .detach();
                    })
                    .ok();
                window
                    .update(cx, |view, _, cx| {
                        view.nav.welcome = welcome::asked();
                        view.nav.arranging =
                            !view.nav.welcome && matches!(mode, Mode::Workspace(_));
                        match mode {
                            Mode::Workspace(Some(root)) => view.open_workspace(root, cx),
                            Mode::Workspace(None) => view.open_last_workspace(cx),
                            // `main` runs these and exits before a window opens.
                            Mode::Help
                            | Mode::Version
                            | Mode::Install(_)
                            | Mode::Agents
                            | Mode::Tell(..)
                            | Mode::Spawn(..)
                            | Mode::Close(_)
                            | Mode::Status(_)
                            | Mode::Report(_)
                            | Mode::TaskAdd { .. }
                            | Mode::TaskDone(_)
                            | Mode::TaskList(_)
                            | Mode::Worktrees
                            | Mode::RemoveWorktree(_)
                            | Mode::Command(_)
                            | Mode::Wait => {}
                            Mode::Open(files) => view.open_at_start(files, cx),
                            Mode::Files(target) => {
                                view.targets = vec![target];
                                view.open_target(0, cx);
                            }
                        }
                    })
                    .ok();
                cx.activate(true);
            });
        })
        .detach();
    });
    // The app is over even if no release or quit hook ran.
    kill_servers();
}

#[cfg(test)]
mod tests;
