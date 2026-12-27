//! The command queue: what agents declared, what the user approved and what runs. Pure data:
//! whoever holds it starts and ends the processes.
//!
//! A declaration is untrusted input. It never runs unless the user approved that exact text
//! for that exact folder, and any change takes the approval back.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Declarations kept at once, so that a program cannot fill the list without end.
pub const MAX_DECLARATIONS: usize = 64;
pub const MAX_LABEL: usize = 40;
pub const MAX_COMMAND: usize = 300;

/// The category of a command. The first six have buttons of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Build,
    Run,
    Lint,
    Check,
    Test,
    Debug,
    /// Listed under "Commands".
    Custom,
}

impl Kind {
    pub fn of(label: &str) -> Self {
        match label.to_ascii_lowercase().as_str() {
            "build" => Self::Build,
            "run" => Self::Run,
            "lint" => Self::Lint,
            "check" => Self::Check,
            "test" => Self::Test,
            "debug" => Self::Debug,
            _ => Self::Custom,
        }
    }

    /// How it is written where commands are stored and declared.
    pub fn name(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Run => "run",
            Self::Lint => "lint",
            Self::Check => "check",
            Self::Test => "test",
            Self::Debug => "debug",
            Self::Custom => "custom",
        }
    }
}

/// A built-in label is written one way, whatever case it was declared in.
fn normal(label: &str) -> String {
    match Kind::of(label) {
        Kind::Custom => label.into(),
        _ => label.to_ascii_lowercase(),
    }
}

/// Whether `c` draws nothing or changes how the text around it is drawn: controls, the line
/// and paragraph separators, and Unicode's format (`Cf`) and default-ignorable characters.
/// Listed here because the core has no dependencies.
pub(crate) fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
            | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// Text that is shown as it runs: one line, with nothing that hides or reorders.
fn plain(text: &str, most: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= most && !text.contains(unseen)
}

/// A program and fixed words that can be split without interpreting shell syntax.
pub fn accepts_args(command: &str) -> bool {
    plain(command, MAX_COMMAND)
        && command
            .chars()
            .all(|c| c.is_alphanumeric() || " _-./:+,@=".contains(c))
        && command
            .split_whitespace()
            .next()
            .is_some_and(|program| !program.contains('=') && !program.starts_with('-'))
}

/// Only a plain Flint invocation. Keep distinct launcher paths distinct.
fn flint(command: &str) -> Option<(&str, &str, bool)> {
    if !accepts_args(command) {
        return None;
    }
    let mut words = command.split_whitespace();
    let program = words.next()?;
    let action = words.next()?;
    (program.rsplit('/').next() == Some("flint")
        && matches!(action, "test" | "build" | "check" | "clippy" | "lint"))
    .then(|| (program, action, words.next().is_some()))
}

/// Literal arguments, including empty strings, that fit on a visible line.
pub fn valid_args(args: &[String]) -> bool {
    args.len() <= 128
        && args
            .iter()
            .flat_map(|arg| arg.chars())
            .enumerate()
            .all(|(i, c)| i < 1024 && !unseen(c))
}

/// Whether all of a declaration can be shown as it would run.
fn showable(folder: &Path, label: &str, command: &str) -> bool {
    folder.is_absolute()
        && folder.to_str().is_some_and(|f| plain(f, 4096))
        && plain(label, MAX_LABEL)
        && plain(command, MAX_COMMAND)
}

/// How a finished run ended, and how long it took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed(Duration),
    /// With its exit code, when it had one.
    Failed(Option<i32>, Duration),
    /// Ended by the user or the orchestrator.
    Stopped(Duration),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub id: u64,
    /// The folder it runs in, absolute.
    pub folder: PathBuf,
    pub label: String,
    /// The shell line, or a program with fixed words when arguments are allowed.
    pub command: String,
    pub allow_args: bool,
    /// Last completed arguments in storage, current arguments in a busy entry.
    pub args: Vec<String>,
    /// Its footer button runs it in place of what an extension offers.
    pub overrides: bool,
    /// The button that lists it, whatever its label.
    pub kind: Kind,
    /// The user said yes to exactly what is above.
    pub approved: bool,
    /// The longest run that passed.
    pub longest: Option<Duration>,
    pub last: Option<Outcome>,
}

// Reserve a separate number space so a saved command never shares a log or stop ID.
const ONCE: u64 = 1 << 63;

impl Declaration {
    pub fn is_once(&self) -> bool {
        self.id >= ONCE
    }
}

/// Grants kept at once; the oldest go first.
const MAX_GRANTS: usize = 256;

/// A folder as part of a repository: the same in every worktree of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// What the worktrees of one repository share.
    pub repository: PathBuf,
    /// The folder inside its worktree.
    pub within: PathBuf,
}

/// The user's yes to a line, for every worktree of a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub place: Place,
    pub label: String,
    pub command: String,
    pub allow_args: bool,
    pub overrides: bool,
    pub kind: Kind,
}

/// The terminal whose program asked for a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asker {
    pub list: String,
    pub tab: u64,
}

/// A command waiting or running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub id: u64,
    /// `None`: the user asked.
    pub by: Option<Asker>,
    pub args: Vec<String>,
    pub running: bool,
    /// It passed its limit, and whoever judges it was told.
    pub overdue: bool,
    /// The declaration as it was when this run started, once it changed: what is running,
    /// and what its limit comes from. What it measures is not of what is now declared.
    pub replaced: Option<Box<Declaration>>,
}

/// Why it was not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejected {
    /// The folder, label or command cannot be shown as it would run.
    Invalid,
    /// Run this reusable Flint declaration with literal arguments instead.
    Reuse(u64),
    Full,
    Unknown,
    Unapproved,
    /// It is already queued or running.
    Busy,
}

/// How long a command that never passed may run before it is judged.
pub const FIRST_RUN: Duration = Duration::from_secs(600);

/// When a running command is taken to be hung: the longest run that passed plus `margin`
/// percent, and never before `floor`. Without one, [`FIRST_RUN`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub margin: u32,
    pub floor: Duration,
}

impl Default for Limit {
    fn default() -> Self {
        Self {
            margin: 20,
            floor: Duration::from_secs(30),
        }
    }
}

impl Limit {
    pub const MAX_MARGIN: u32 = 1000;
    pub const MAX_FLOOR: Duration = Duration::from_secs(3600);

    /// The one stored in `text`, one `name=value` per line; what does not read is the default.
    pub fn from_stored(text: &str) -> Self {
        let value = |name: &str| {
            text.lines()
                .filter_map(|line| line.trim().split_once('='))
                .find(|(key, _)| *key == name)
                .and_then(|(_, value)| value.parse::<u64>().ok())
        };
        let usual = Self::default();
        Self {
            margin: value("margin")
                .map_or(usual.margin, |m| m.min(u64::from(Self::MAX_MARGIN)) as u32),
            floor: value("floor")
                .map_or(usual.floor, Duration::from_secs)
                .min(Self::MAX_FLOOR),
        }
    }

    pub fn stored(self) -> String {
        format!("margin={}\nfloor={}\n", self.margin, self.floor.as_secs())
    }

    fn after(self, longest: Duration) -> Duration {
        let margin = longest.saturating_mul(self.margin) / 100;
        longest.saturating_add(margin).max(self.floor)
    }
}

#[derive(Debug, Default)]
pub struct Queue {
    declarations: Vec<Declaration>,
    one_offs: Vec<Declaration>,
    next_once: u64,
    // A fast exit can precede the waiter's first poll. Keep only recent results.
    completed: std::collections::VecDeque<Declaration>,
    /// In the order they were asked for.
    runs: Vec<Run>,
    /// One per place and label, the oldest first.
    grants: Vec<Grant>,
    /// Every declared command is taken as approved.
    yolo: bool,
}

impl Queue {
    /// What was declared before, as it was stored. A line that could not be declared now is
    /// left out: it cannot be shown to be approved. So is a second one of a number or of a
    /// label, which would run under the approval of the other, and whatever is past the most
    /// that are kept.
    pub fn stored(declarations: Vec<Declaration>) -> Self {
        let mut queue = Self::default();
        for mut declared in declarations {
            if declared.is_once()
                || queue.declarations.len() == MAX_DECLARATIONS
                || (declared.allow_args && !accepts_args(&declared.command))
                || (!declared.allow_args && !declared.args.is_empty())
                || !valid_args(&declared.args)
                || !showable(&declared.folder, &declared.label, &declared.command)
            {
                continue;
            }
            declared.label = normal(&declared.label);
            let taken = queue.declaration(declared.id).is_some()
                || queue.position(&declared.folder, &declared.label).is_some();
            if !taken {
                queue.declarations.push(declared);
            }
        }
        queue
    }

    /// What was granted before, as it was stored.
    pub fn with_grants(mut self, grants: Vec<Grant>) -> Self {
        self.grants = grants;
        self
    }

    pub fn grants(&self) -> &[Grant] {
        &self.grants
    }

    /// Makes the yes to `id`, whose folder is at `place`, one for its repository.
    pub fn grant(&mut self, id: u64, place: &Place) {
        let Some(declared) = self.declarations.iter().find(|d| d.id == id && d.approved) else {
            return;
        };
        let grant = Grant {
            place: place.clone(),
            label: declared.label.clone(),
            command: declared.command.clone(),
            allow_args: declared.allow_args,
            overrides: declared.overrides,
            kind: declared.kind,
        };
        self.grants
            .retain(|g| g.place != grant.place || g.label != grant.label);
        self.grants.push(grant);
        if self.grants.len() > MAX_GRANTS {
            self.grants.remove(0);
        }
    }

    /// Applies what the repository of `folder`, at `place`, was granted: approves the same
    /// line declared there, or declares it when the folder has no such label. Whether
    /// anything changed.
    pub fn cover(&mut self, folder: &Path, label: &str, place: &Place) -> bool {
        let label = normal(label);
        let Some(grant) = self
            .grants
            .iter()
            .find(|g| g.place == *place && g.label == label)
            .cloned()
        else {
            return false;
        };
        if self.position(folder, &label).is_none()
            && self
                .declare_mode(
                    folder,
                    &label,
                    &grant.command,
                    grant.overrides,
                    grant.kind,
                    grant.allow_args,
                )
                .is_err()
        {
            return false;
        }
        let at = self.position(folder, &label);
        let Some(declared) = at.map(|at| &mut self.declarations[at]) else {
            return false;
        };
        let covered = !declared.approved
            && declared.command == grant.command
            && declared.overrides == grant.overrides
            && declared.kind == grant.kind
            && declared.allow_args == grant.allow_args;
        declared.approved |= covered;
        covered
    }

    /// What `folder`, at `place`, can run by a yes of its repository and has not declared:
    /// what [`Self::cover`] would take along, numbered 0 as nothing is declared yet. A label
    /// declared in the folder takes precedence, whatever its line.
    pub fn inherited(&self, folder: &Path, place: &Place) -> Vec<Declaration> {
        let grants = self.grants.iter().filter(|g| {
            g.place == *place
                && self.position(folder, &g.label).is_none()
                && showable(folder, &g.label, &g.command)
                && (!g.allow_args || accepts_args(&g.command))
                && self.base_for(folder, &g.label, &g.command).is_none()
        });
        grants
            .map(|g| Declaration {
                id: 0,
                folder: folder.into(),
                label: g.label.clone(),
                command: g.command.clone(),
                allow_args: g.allow_args,
                args: Vec::new(),
                overrides: g.overrides,
                kind: g.kind,
                approved: true,
                longest: None,
                last: None,
            })
            .collect()
    }

    /// Revoke only the approval that was removed, including its argument policy.
    pub fn revoke_declaration(&mut self, place: Option<&Place>, d: &Declaration) {
        self.grants.retain(|g| {
            place.is_some_and(|place| g.place != *place)
                || g.label != d.label
                || g.command != d.command
                || g.overrides != d.overrides
                || g.kind != d.kind
                || g.allow_args != d.allow_args
        });
    }

    /// Takes back the yes to this line at `place`.
    pub fn revoke(&mut self, place: &Place, label: &str, command: &str, overrides: bool) {
        self.grants.retain(|g| {
            g.place != *place
                || g.label != label
                || g.command != command
                || g.overrides != overrides
        });
    }

    /// Takes the approval of `id` back, with a queued run of it.
    pub fn unapprove(&mut self, id: u64) {
        if let Some(declared) = self.declarations.iter_mut().find(|d| d.id == id) {
            declared.approved = false;
            self.cancel(id);
        }
    }

    /// Takes back every grant of this line, wherever it was: for a folder that is gone, whose
    /// repository cannot be told any more.
    pub fn revoke_everywhere(&mut self, label: &str, command: &str, overrides: bool) {
        self.grants
            .retain(|g| g.label != label || g.command != command || g.overrides != overrides);
    }

    /// When no more declarations fit, forgets those whose folder is `gone`, such as a removed
    /// worktree, and whose yes is kept for its repository.
    pub fn make_room(&mut self, gone: impl Fn(&Path) -> bool) {
        if self.declarations.len() < MAX_DECLARATIONS {
            return;
        }
        self.forget(|queue, d| d.approved && queue.kept_by_grant(d) && gone(&d.folder));
    }

    /// Forgets what was declared in `folder`, which was removed, or below it. The grants of
    /// the repository stay. What is queued or running is kept: it has yet to say how it ends.
    /// What was forgotten, and how many queued or running commands were kept. A folder that
    /// is not absolute names none: every path starts with the empty one.
    pub fn forget_under(&mut self, folder: &Path) -> (Vec<u64>, usize) {
        if !folder.is_absolute() {
            return (Vec::new(), 0);
        }
        let busy = self.busy_folders().filter(|at| at.starts_with(folder));
        let busy = busy.count();
        (self.forget(|_, d| d.folder.starts_with(folder)), busy)
    }

    /// Forgets what was declared and never approved in folders that are `gone`. A folder may
    /// only be out of reach for a while, and the repository of a gone one cannot be told, so
    /// a grant of the same line may be another repository's: approvals stay.
    pub fn forget_gone(&mut self, gone: impl Fn(&Path) -> bool) -> Vec<u64> {
        self.forget(|_, d| !d.approved && gone(&d.folder))
    }

    /// Forgets the declarations `which` picks, but those queued or running.
    fn forget(&mut self, which: impl Fn(&Self, &Declaration) -> bool) -> Vec<u64> {
        let picked = self.declarations.iter();
        let ids: Vec<u64> = picked
            .filter(|d| self.run(d.id).is_none() && which(self, d))
            .map(|d| d.id)
            .collect();
        self.declarations.retain(|d| !ids.contains(&d.id));
        ids
    }

    fn kept_by_grant(&self, d: &Declaration) -> bool {
        self.grants.iter().any(|g| {
            g.label == d.label
                && g.command == d.command
                && g.overrides == d.overrides
                && g.allow_args == d.allow_args
                && g.kind == d.kind
        })
    }

    pub fn yolo(&self) -> bool {
        self.yolo
    }

    /// Turning it off drops the queued runs it alone allowed; running ones go on.
    pub fn set_yolo(&mut self, on: bool) {
        if self.yolo && !on {
            self.one_offs
                .retain(|d| d.approved || self.runs.iter().any(|r| r.id == d.id && r.running));
        }
        self.yolo = on;
        if !on {
            let declarations = &self.declarations;
            self.runs.retain(|r| {
                r.running
                    || r.id >= ONCE && self.one_offs.iter().any(|d| d.id == r.id)
                    || declarations.iter().any(|d| d.id == r.id && d.approved)
            });
        }
    }

    pub fn declarations(&self) -> &[Declaration] {
        &self.declarations
    }

    pub fn declaration(&self, id: u64) -> Option<&Declaration> {
        self.declarations
            .iter()
            .chain(&self.one_offs)
            .find(|d| d.id == id)
    }

    pub fn run(&self, id: u64) -> Option<&Run> {
        self.runs.iter().find(|r| r.id == id)
    }

    /// What the run of `id` is running, when that is no longer what is declared.
    pub fn replaced(&self, id: u64) -> Option<&Declaration> {
        self.run(id)?.replaced.as_deref()
    }

    /// Where each queued or running command runs.
    pub fn busy_folders(&self) -> impl Iterator<Item = &Path> {
        let declared = self.runs.iter().filter_map(|r| self.declaration(r.id));
        declared.map(|d| d.folder.as_path())
    }

    pub fn running(&self) -> impl Iterator<Item = &Run> {
        self.runs.iter().filter(|r| r.running)
    }

    pub fn named(&self, folder: &Path, label: &str) -> Option<&Declaration> {
        self.position(folder, label)
            .map(|at| &self.declarations[at])
    }

    fn position(&self, folder: &Path, label: &str) -> Option<usize> {
        let label = normal(label);
        self.declarations
            .iter()
            .position(|d| d.folder == folder && d.label == label)
    }

    /// [`Self::declare_as`] the category its label names.
    pub fn declare(
        &mut self,
        folder: &Path,
        label: &str,
        command: &str,
        overrides: bool,
    ) -> Result<u64, Rejected> {
        self.declare_as(folder, label, command, overrides, Kind::of(label))
    }

    /// What the user wrote: declared, and approved by writing it.
    pub fn add(
        &mut self,
        folder: &Path,
        label: &str,
        command: &str,
        kind: Kind,
    ) -> Result<u64, Rejected> {
        let id = self.declare_as(folder, label, command, false, kind)?;
        self.approve(folder, label, command, false, kind);
        Ok(id)
    }

    /// Adds or changes what `label` is in `folder`. A change takes the approval, the times
    /// measured and a queued run; a running one goes on.
    pub fn declare_as(
        &mut self,
        folder: &Path,
        label: &str,
        command: &str,
        overrides: bool,
        kind: Kind,
    ) -> Result<u64, Rejected> {
        self.declare_mode(folder, label, command, overrides, kind, false)
    }

    pub fn declare_mode(
        &mut self,
        folder: &Path,
        label: &str,
        command: &str,
        overrides: bool,
        kind: Kind,
        allow_args: bool,
    ) -> Result<u64, Rejected> {
        if !showable(folder, label, command) || (allow_args && !accepts_args(command)) {
            return Err(Rejected::Invalid);
        }
        if let Some(base) = self.base_for(folder, label, command) {
            return Err(Rejected::Reuse(base));
        }
        if let Some(at) = self.position(folder, label) {
            let declared = &mut self.declarations[at];
            let id = declared.id;
            let same = declared.command == command
                && declared.overrides == overrides
                && declared.kind == kind
                && declared.allow_args == allow_args;
            if !same {
                self.runs.retain(|r| r.id != id || r.running);
                for run in self.runs.iter_mut().filter(|r| r.id == id) {
                    run.replaced
                        .get_or_insert_with(|| Box::new(declared.clone()));
                }
                declared.command = command.into();
                declared.allow_args = allow_args;
                declared.args.clear();
                declared.overrides = overrides;
                declared.kind = kind;
                declared.approved = false;
                declared.longest = None;
                declared.last = None;
            }
            return Ok(id);
        }
        if self.declarations.len() >= MAX_DECLARATIONS {
            return Err(Rejected::Full);
        }
        let id = self.declarations.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        if id >= ONCE {
            return Err(Rejected::Full);
        }
        self.declarations.push(Declaration {
            id,
            folder: folder.into(),
            label: normal(label),
            command: command.into(),
            allow_args,
            args: Vec::new(),
            overrides,
            kind,
            approved: false,
            longest: None,
            last: None,
        });
        Ok(id)
    }

    /// The reusable Flint base of `folder` that `label` must run instead of declaring this.
    fn base_for(&self, folder: &Path, label: &str, command: &str) -> Option<u64> {
        let (program, action, extra) = flint(command)?;
        let label = normal(label);
        let base = self.declarations.iter().find(|d| {
            d.folder == folder
                && d.allow_args
                && (extra || d.label != label)
                && flint(&d.command) == Some((program, action, false))
        });
        base.map(|d| d.id)
    }

    /// The user's yes to what they were shown. `false` when it changed since.
    pub fn approve(
        &mut self,
        folder: &Path,
        label: &str,
        command: &str,
        overrides: bool,
        kind: Kind,
    ) -> bool {
        self.approve_mode(folder, label, command, overrides, kind, false)
    }

    pub fn approve_mode(
        &mut self,
        folder: &Path,
        label: &str,
        command: &str,
        overrides: bool,
        kind: Kind,
        allow_args: bool,
    ) -> bool {
        let Some(at) = self.position(folder, label) else {
            return false;
        };
        let declared = &mut self.declarations[at];
        let same = declared.command == command
            && declared.overrides == overrides
            && declared.kind == kind
            && declared.allow_args == allow_args;
        declared.approved |= same;
        same
    }

    /// Seed IDs at service startup so a restart does not immediately reuse logs.
    pub fn with_once_seed(mut self, seed: u64) -> Self {
        self.next_once = self.next_once.max(seed & (ONCE - 1));
        self
    }

    pub fn one_offs(&self) -> &[Declaration] {
        &self.one_offs
    }

    pub fn completed_once(&self, id: u64) -> Option<&Declaration> {
        self.completed.iter().find(|d| d.id == id)
    }

    /// Enter the ordinary queue, without acquiring a name or a repository grant.
    pub fn request_once(
        &mut self,
        folder: &Path,
        command: &str,
        by: Asker,
    ) -> Result<u64, Rejected> {
        if !showable(folder, "once", command) {
            return Err(Rejected::Invalid);
        }
        if self.one_offs.len() >= MAX_DECLARATIONS {
            return Err(Rejected::Full);
        }
        let id = ONCE.checked_add(self.next_once).ok_or(Rejected::Full)?;
        self.next_once += 1;
        self.one_offs.push(Declaration {
            id,
            folder: folder.into(),
            label: format!("once {id}"),
            command: command.into(),
            allow_args: false,
            args: Vec::new(),
            overrides: false,
            kind: Kind::Custom,
            approved: false,
            longest: None,
            last: None,
        });
        self.runs.push(Run {
            id,
            by: Some(by),
            args: Vec::new(),
            running: false,
            overdue: false,
            replaced: None,
        });
        Ok(id)
    }

    pub fn approve_once(&mut self, id: u64, folder: &Path, command: &str) -> bool {
        let Some(d) = self
            .one_offs
            .iter_mut()
            .find(|d| d.id == id && d.folder == folder && d.command == command)
        else {
            return false;
        };
        d.approved = true;
        true
    }

    /// Queues the approved command of `label` in `folder`.
    pub fn request(
        &mut self,
        folder: &Path,
        label: &str,
        by: Option<Asker>,
    ) -> Result<u64, Rejected> {
        self.request_args(folder, label, by, None, Vec::new())
    }

    pub fn request_args(
        &mut self,
        folder: &Path,
        label: &str,
        by: Option<Asker>,
        expected_base: Option<&str>,
        args: Vec<String>,
    ) -> Result<u64, Rejected> {
        let declared = self.named(folder, label).ok_or(Rejected::Unknown)?;
        if !valid_args(&args)
            || (!declared.allow_args && (!args.is_empty() || expected_base.is_some()))
            || expected_base.is_some_and(|base| base != declared.command)
        {
            return Err(Rejected::Invalid);
        }
        if !declared.approved && !self.yolo {
            return Err(Rejected::Unapproved);
        }
        let id = declared.id;
        if self.run(id).is_some() {
            return Err(Rejected::Busy);
        }
        self.runs.push(Run {
            id,
            by,
            args,
            running: false,
            overdue: false,
            replaced: None,
        });
        Ok(id)
    }

    fn kind(&self, id: u64) -> Kind {
        self.declaration(id).map_or(Kind::Custom, |d| d.kind)
    }

    /// Marks as running what may start now and gives their ids. A `run` command stays up, so
    /// it waits for nobody; the others go one at a time.
    pub fn start(&mut self) -> Vec<u64> {
        let mut taken = self.running().any(|r| self.kind(r.id) != Kind::Run);
        let mut started = Vec::new();
        for at in 0..self.runs.len() {
            let run = &self.runs[at];
            if run.running || (!self.yolo && self.declaration(run.id).is_none_or(|d| !d.approved)) {
                continue;
            }
            if self.kind(run.id) != Kind::Run {
                if taken {
                    continue;
                }
                taken = true;
            }
            started.push(run.id);
            self.runs[at].running = true;
        }
        started
    }

    /// The end of a run. Its times stay only if the command did not change meanwhile.
    pub fn finish(&mut self, id: u64, outcome: Outcome) {
        let Some(at) = self.runs.iter().position(|r| r.id == id) else {
            return;
        };
        let run = self.runs.remove(at);
        if let Some(at) = self.one_offs.iter().position(|d| d.id == id) {
            let mut done = self.one_offs.remove(at);
            done.last = Some(outcome);
            if self.completed.len() == MAX_DECLARATIONS {
                self.completed.pop_front();
            }
            self.completed.push_back(done);
            return;
        }
        let Some(declared) = self.declarations.iter_mut().find(|d| d.id == id) else {
            return;
        };
        // What just ended is not what is declared now.
        if run.replaced.is_some() {
            return;
        }
        declared.args = run.args;
        declared.last = Some(outcome);
        if let Outcome::Passed(took) = outcome {
            declared.longest = declared.longest.max(Some(took));
        }
    }

    /// Drops a queued run. `true`: it is running, and ending it is the caller's.
    pub fn cancel(&mut self, id: u64) -> bool {
        let running = self.run(id).is_some_and(|r| r.running);
        if !running {
            self.one_offs.retain(|d| d.id != id);
            self.runs.retain(|r| r.id != id);
        }
        running
    }

    /// Forgets a declaration that is not running.
    pub fn remove(&mut self, id: u64) -> bool {
        if self.cancel(id) {
            return false;
        }
        let before = self.declarations.len();
        self.declarations.retain(|d| d.id != id);
        self.declarations.len() != before
    }

    /// The longest `id` is expected to take. None for `run`.
    pub fn limit(&self, id: u64, limit: Limit) -> Option<Duration> {
        if self.kind(id) == Kind::Run {
            return None;
        }
        let running = self.replaced(id).or_else(|| self.declaration(id))?;
        let first = FIRST_RUN.max(limit.floor);
        Some(running.longest.map_or(first, |took| limit.after(took)))
    }

    /// Whether `id`, running for `elapsed`, has just passed its limit. Said once; it does not
    /// stop anything.
    pub fn overdue(&mut self, id: u64, elapsed: Duration, limit: Limit) -> bool {
        let past = self.limit(id, limit).is_some_and(|most| elapsed > most);
        let run = self.runs.iter_mut().find(|r| r.id == id && r.running);
        match run {
            Some(run) if past && !run.overdue => {
                run.overdue = true;
                true
            }
            _ => false,
        }
    }
}
