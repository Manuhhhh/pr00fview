//! The commands agents declared: the monitor that shows what they are doing, and the footer's
//! Permissions button, the only place where one is approved. What is shown here is what an agent
//! wrote, so each command is written out whole before the user says yes to it.
mod args;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::editor::Editor;
use super::settings::BesideView;
use super::settings::zpx;
use super::style::*;
use super::terminals::agent_view::modes;
use super::terminals::{footer_button, spinner};
use super::theme::ink;
use super::{Context, ReviewView, localize, tr};
use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, Div, Focusable, MouseButton, MouseDownEvent,
    MouseMoveEvent, ScrollHandle, SharedString, Window, div, ease_in_out, prelude::*, relative,
    rgb, rgba,
};
use pr00fview_core::domain::agent::AiFeature;
use pr00fview_core::domain::commands::{Declaration, Kind, Outcome, accepts_args};
use pr00fview_core::domain::session::YOLO;
use pr00fview_core::ports::terminal::{Command, CommandAction, CommandEntry};

fn command_field(label: &'static str, input: &gpui::Entity<Editor>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(zpx(2.))
        .child(div().text_color(rgb(ink::muted())).child(label))
        .child(
            div()
                .h(zpx(24.))
                .px(zpx(4.))
                .rounded(zpx(4.))
                .border_1()
                .border_color(rgb(ink::border()))
                .bg(rgb(ink::panel()))
                .child(input.clone()),
        )
}

/// How long the end of a run stays marked.
const ENDED: Duration = Duration::from_secs(8);

/// What the buttons and lists show of a command at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Running,
    /// A `run` command that is up: it may stay for hours, so its mark holds still.
    Serving,
    Queued,
    Passed,
    Failed,
    Stopped,
    Unapproved,
}

impl Mark {
    fn of(entry: &CommandEntry, yolo: bool) -> Option<Self> {
        match entry.run {
            Some(run) if run.running => Some(match entry.declaration.kind {
                Kind::Run => Self::Serving,
                _ => Self::Running,
            }),
            Some(_) if entry.declaration.is_once() && !entry.declaration.approved && !yolo => {
                Some(Self::Unapproved)
            }
            Some(_) => Some(Self::Queued),
            None if !entry.declaration.approved && !yolo => Some(Self::Unapproved),
            None => entry.declaration.last.map(Self::ended),
        }
    }

    fn ended(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Passed(_) => Self::Passed,
            Outcome::Failed(..) => Self::Failed,
            Outcome::Stopped(_) => Self::Stopped,
        }
    }

    pub(super) fn color(self) -> u32 {
        match self {
            Self::Running | Self::Serving => ink::blue(),
            Self::Queued | Self::Stopped => ink::muted(),
            Self::Passed => ink::green(),
            Self::Failed => ink::red(),
            Self::Unapproved => ink::amber(),
        }
    }
}

/// The mark as drawn: a turning one while running, which is all that animates.
pub(super) fn mark_view(mark: Mark, id: impl Into<gpui::ElementId>) -> Div {
    let glyph = match mark {
        Mark::Running => None,
        Mark::Serving => Some("●"),
        Mark::Queued => Some("◌"),
        Mark::Passed => Some("✓"),
        Mark::Failed => Some("✕"),
        Mark::Stopped => Some("■"),
        Mark::Unapproved => Some("!"),
    };
    let room = div().flex_none().text_color(rgb(mark.color()));
    match glyph {
        Some(glyph) => room.child(glyph),
        None => room.child(spinner(id)),
    }
}

fn took(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match seconds / 60 {
        0 => format!("{seconds} s"),
        minutes => format!("{minutes} min {} s", seconds % 60),
    }
}

/// What it is doing or how it last ended, with its color.
fn state(entry: &CommandEntry, yolo: bool) -> (String, u32) {
    if let Some(run) = entry.run {
        if run.running {
            let elapsed = took(run.elapsed);
            let color = if run.overdue {
                ink::amber()
            } else {
                ink::blue()
            };
            return (
                localize!("Corriendo · {elapsed}", "Running · {elapsed}"),
                color,
            );
        }
        if entry.declaration.is_once() && !entry.declaration.approved && !yolo {
            return (tr("Sin aprobar", "Not approved").into(), ink::amber());
        }
        return (tr("En cola", "Queued").into(), ink::muted());
    }
    let approved = entry.declaration.approved;
    if !approved && !yolo {
        return (tr("Sin aprobar", "Not approved").into(), ink::amber());
    }
    match entry.declaration.last {
        None if approved => (tr("Aprobado", "Approved").into(), ink::muted()),
        None => ("YOLO".into(), ink::muted()),
        Some(outcome) => result(outcome),
    }
}

/// How a run ended and how long it took, with its color.
fn result(outcome: Outcome) -> (String, u32) {
    match outcome {
        Outcome::Passed(time) => {
            let time = took(time);
            (localize!("Pasó · {time}", "Passed · {time}"), ink::green())
        }
        Outcome::Failed(code, time) => {
            let time = took(time);
            let code = code.map_or_else(String::new, |c| format!(" ({c})"));
            (
                localize!("Falló{code} · {time}", "Failed{code} · {time}"),
                ink::red(),
            )
        }
        Outcome::Stopped(time) => {
            let time = took(time);
            (
                localize!("Detenido · {time}", "Stopped · {time}"),
                ink::muted(),
            )
        }
    }
}

/// Where the monitor lists a command: running, queued or with a result. One that never
/// ran has nothing to watch.
fn phase(entry: &CommandEntry) -> Option<usize> {
    match entry.run {
        Some(run) if run.running => Some(0),
        Some(_) => Some(1),
        None => entry.declaration.last.map(|_| 2),
    }
}

/// What declared commands may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Level {
    /// None is declared, approved or run.
    Blocked,
    /// Each new or changed line waits for a yes.
    Ask,
    /// As asking, but integrated agents edit files without it.
    Edits,
    /// Yolo mode: every one runs.
    AllowAll,
}

impl Level {
    const ALL: [Self; 4] = [Self::Blocked, Self::Ask, Self::Edits, Self::AllowAll];

    fn of(allowed: bool, yolo: bool, edits: bool) -> Self {
        // With the feature off the service refuses every command, yolo or not.
        match (allowed, yolo, edits) {
            (false, ..) => Self::Blocked,
            (true, true, _) => Self::AllowAll,
            (true, false, true) => Self::Edits,
            (true, false, false) => Self::Ask,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Blocked => tr("Bloqueado", "Blocked"),
            Self::Ask => tr("Preguntar", "Ask"),
            Self::Edits => tr("Aceptar ediciones", "Accept edits"),
            Self::AllowAll => "YOLO",
        }
    }

    fn says(self) -> &'static str {
        match self {
            Self::Blocked => tr(
                "Nada nuevo se declara, aprueba ni corre",
                "Nothing new is declared, approved or run",
            ),
            Self::Ask => tr(
                "Cada comando nuevo o modificado pide un sí",
                "Each new or changed command needs a yes",
            ),
            Self::Edits => tr(
                "El agente integrado edita sin preguntar; los comandos piden un sí",
                "Integrated agents edit without asking; commands still need a yes",
            ),
            Self::AllowAll => tr(
                "No se pide permiso: ni para comandos declarados ni al agente integrado",
                "Nothing asks permission: declared commands and integrated agents",
            ),
        }
    }

    fn color(self) -> u32 {
        match self {
            Self::Blocked => ink::muted(),
            Self::Ask | Self::Edits => ink::green(),
            Self::AllowAll => ink::red(),
        }
    }
}

/// One choice of the panel of permissions, marked when in force.
fn choice_row(
    id: &str,
    name: &'static str,
    says: &'static str,
    color: u32,
    chosen: bool,
) -> gpui::Stateful<Div> {
    row()
        .id(SharedString::from(id.to_owned()))
        .flex_none()
        .gap(zpx(10.))
        .mx(zpx(8.))
        .mt(zpx(6.))
        .px(zpx(10.))
        .py(zpx(6.))
        .rounded(zpx(6.))
        .border_1()
        .border_color(rgb(if chosen { color } else { ink::line() }))
        .when(chosen, |el| el.bg(rgba((color << 8) | 0x1f)))
        .cursor_pointer()
        .hover(|s| s.bg(rgba((color << 8) | 0x14)))
        .child(
            div()
                .text_color(rgb(color))
                .child(if chosen { "●" } else { "○" }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().text_color(rgb(color)).child(name))
                .child(
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(says),
                ),
        )
}

fn mode_name(mode: &str) -> &'static str {
    let found = modes().into_iter().find(|m| m.0 == mode);
    found.map_or("", |m| m.1)
}

/// A one-off already started under Allow all needs no further decision.
fn needs_approval(entry: &CommandEntry) -> bool {
    !(entry.declaration.approved
        || entry.declaration.is_once() && entry.run.is_some_and(|run| run.running))
}

/// Whether the yes to `entry` can be taken back now: the service keeps one that is running.
fn revocable(entry: &CommandEntry) -> bool {
    entry.declaration.approved && !entry.run.is_some_and(|run| run.running)
}

/// The height of the card folded, and the least it is dragged to.
const HEADER: f32 = 38.;
const CARD_RADIUS: f32 = 8.;
const LEAST: f32 = 90.;
const FOLD: Duration = Duration::from_millis(180);

/// The commands card of the side panel: folded or not, and how tall it was dragged.
#[derive(Default)]
pub(in crate::ui) struct Card {
    folded: bool,
    /// `None` follows what it lists.
    height: Option<f32>,
    /// Where its border was taken: the pointer and the height it had.
    grab: Option<(f32, f32)>,
    /// Its height when it was last open, to move back to it.
    open_height: f32,
    folds: u32,
    since: Option<Instant>,
    bounds: ScrollHandle,
}

impl Card {
    fn toggle(&mut self) {
        if !self.folded {
            self.open_height = self.bounds.bounds().size.height.into();
        }
        self.folded = !self.folded;
        self.folds += 1;
        self.since = (!super::settings::reduced_motion()).then(Instant::now);
    }

    fn moving(&self) -> bool {
        self.since.is_some_and(|since| since.elapsed() < FOLD)
    }

    fn grab(&mut self, y: f32) {
        self.grab = Some((y, self.bounds.bounds().size.height.into()));
    }

    pub(in crate::ui) fn release(&mut self) {
        self.grab = None;
    }

    /// Follows the pointer while the border is held; false when it is not.
    pub(in crate::ui) fn drag(&mut self, event: &MouseMoveEvent, window: &Window) -> bool {
        let Some(grab) = self.grab else { return false };
        if event.pressed_button != Some(MouseButton::Left) {
            self.grab = None;
        } else {
            let most = f32::from(window.viewport_size().height) * 0.8;
            let least = f32::from(zpx(LEAST));
            self.height = Some(dragged(grab, event.position.y.into(), least, most));
        }
        true
    }
}

/// The card grows as its top border goes up.
fn dragged((from, height): (f32, f32), y: f32, least: f32, most: f32) -> f32 {
    (height + from - y).clamp(least, most.max(least))
}

#[cfg(test)]
mod card_tests {
    #[test]
    fn integrated_commands_card_grows_upwards_within_its_limits() {
        assert_eq!(super::dragged((500., 200.), 450., 90., 600.), 250.);
        assert_eq!(super::dragged((500., 200.), 900., 90., 600.), 90.);
        assert_eq!(super::dragged((500., 200.), 0., 90., 600.), 600.);
    }
}

impl ReviewView {
    fn permission_level(&self) -> Level {
        let (yolo, edits) = (self.terminals.yolo, self.terminals.edits);
        Level::of(super::ai::enabled(AiFeature::Commands), yolo, edits)
    }

    /// Blocked is the feature switched off, which the service obeys, and allowing all is yolo.
    pub(in crate::ui) fn choose_level(&mut self, level: Level, cx: &mut Context<Self>) {
        let allowed = level != Level::Blocked;
        self.change_ai(cx, move |v, cx| {
            // Another window may have chosen since this one last read them.
            v.load_ai_choices();
            // The stored choice first: the service reads it before it takes a yolo.
            if super::ai::enabled(AiFeature::Commands) == allowed {
                v.apply_level(level, cx);
                return None;
            }
            let then = move |v: &mut Self, stored: bool, cx: &mut Context<Self>| {
                // Switching them off ends what waits, too.
                if stored && !super::ai::enabled(AiFeature::Commands) {
                    v.end_commands(cx);
                }
                if allowed {
                    v.apply_level(level, cx);
                }
            };
            Some((vec![(AiFeature::Commands, allowed)], Box::new(then)))
        });
        cx.notify();
    }

    /// Asks the service for a level whose AI choice is already stored.
    fn apply_level(&mut self, level: Level, cx: &mut Context<Self>) {
        let allowed = level != Level::Blocked;
        if !allowed {
            self.end_commands(cx);
        } else {
            let yolo = level == Level::AllowAll && super::ai::enabled(AiFeature::Commands);
            // Allowing all covers edits, and leaves that choice as it was.
            let edits = match level {
                Level::AllowAll => self.terminals.edits,
                level => level == Level::Edits,
            };
            if (self.terminals.yolo, self.terminals.edits) != (yolo, edits) {
                // Chosen in Settings or on first run, no terminal may have connected yet.
                if self.terminals.link != pr00fview_core::ports::terminal::Link::Connected {
                    self.terminals.command(Command::Connect);
                }
            }
            // Said even when nothing seems to change: the service remembers it, and this
            // window may not know yet what was stored. Edits first, so agents go from yolo
            // straight to what was chosen.
            if level != Level::AllowAll {
                self.ask_commands(CommandAction::AcceptEdits(edits), cx);
            }
            self.ask_commands(CommandAction::Yolo(yolo), cx);
        }
        cx.notify();
    }

    /// The levels to choose from, the one in force marked. For Settings and the first run.
    pub(super) fn level_choice(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.permission_level();
        // One under the other and as wide as each other, from the strictest down.
        let mut choice = div().flex().flex_col();
        for level in Level::ALL {
            choice = choice.child(self.level_row(level, level == chosen, cx));
        }
        choice
    }

    /// With declared commands off, yolo ends and nothing that waits gets to start.
    pub(super) fn end_commands(&mut self, cx: &mut Context<Self>) {
        if self.terminals.yolo {
            self.ask_commands(CommandAction::Yolo(false), cx);
        }
        if self.terminals.edits {
            self.ask_commands(CommandAction::AcceptEdits(false), cx);
        }
        let queued = self.terminals.commands.iter();
        let queued: Vec<_> = queued
            .filter(|e| e.run.is_some_and(|run| !run.running))
            .map(|e| e.declaration.id)
            .collect();
        for id in queued {
            self.ask_commands(CommandAction::Stop(id), cx);
        }
    }

    /// The approved commands that the button of `kind` lists: those of the open project.
    pub(super) fn declared_for(&self, kind: Kind) -> Vec<&CommandEntry> {
        let root = self.root.as_ref();
        if kind == Kind::Custom || !super::ai::enabled(AiFeature::Commands) {
            return Vec::new();
        }
        let listed = self.terminals.commands.iter().filter(|entry| {
            let declared = &entry.declaration;
            self.may_run(declared) && Some(&declared.folder) == root && declared.kind == kind
        });
        listed.collect()
    }

    /// Approved by its line or repository, or by yolo mode.
    fn may_run(&self, declared: &Declaration) -> bool {
        declared.approved || self.terminals.yolo
    }

    /// The entries the card beside the terminals lists.
    pub(super) fn card_commands(&self) -> Vec<&CommandEntry> {
        let selected = self.terminals.current_tab().map(|tab| tab.id);
        let session = selected
            .and_then(|tab| self.terminals.session_of(tab))
            .and_then(|id| self.terminals.sessions.get(id));
        let on_screen = |tab: &u64| session.is_some_and(|s| s.tabs.iter().any(|t| t.id == *tab));
        let mut entries = self.panel_commands();
        entries.retain(|entry| {
            let used = entry.tabs.as_ref();
            used.is_none_or(|tabs| tabs.iter().any(on_screen))
        });
        entries
    }

    /// The entries the footer's Permissions panel picks its sections from.
    pub(super) fn panel_commands(&self) -> Vec<&CommandEntry> {
        let base = self.worktrees_base();
        let entries = self.terminals.commands.iter();
        entries
            .filter(|entry| {
                let folder = &entry.declaration.folder;
                base.as_ref()
                    .is_some_and(|base| self.same_project(folder, base))
            })
            .collect()
    }

    fn ask_commands(&mut self, action: CommandAction, cx: &mut Context<Self>) {
        self.terminals.command(Command::Commands(action));
        cx.notify();
    }

    pub(super) fn approve_command(&mut self, shown: &Declaration, cx: &mut Context<Self>) {
        let action = if shown.is_once() {
            CommandAction::ApproveOnce {
                id: shown.id,
                folder: shown.folder.clone(),
                command: shown.command.clone(),
            }
        } else if shown.allow_args {
            CommandAction::ApproveWithArgs {
                folder: shown.folder.clone(),
                label: shown.label.clone(),
                command: shown.command.clone(),
                overrides: shown.overrides,
                kind: shown.kind,
            }
        } else {
            CommandAction::Approve {
                folder: shown.folder.clone(),
                label: shown.label.clone(),
                command: shown.command.clone(),
                overrides: shown.overrides,
                kind: shown.kind,
            }
        };
        self.ask_commands(action, cx);
    }

    /// Runs a command listed here. A debugger reads the keyboard, which the queue has not:
    /// an approved one is typed into a debug terminal instead.
    pub(super) fn run_listed(
        &mut self,
        folder: PathBuf,
        label: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        match self.debugger_line(&folder, &label) {
            Some(line) => self.debug_line(&folder, line, window, cx),
            None => self.run_declared(folder, label, cx),
        }
    }

    /// The line of the declared debugger `label`, if it may run.
    pub(super) fn debugger_line(&self, folder: &Path, label: &str) -> Option<String> {
        if !super::ai::enabled(AiFeature::Commands) {
            return None;
        }
        let mut listed = self.terminals.commands.iter().map(|e| &e.declaration);
        let found = listed.find(|d| d.folder == folder && d.label == label)?;
        (found.kind == Kind::Debug && self.may_run(found)).then(|| found.command.clone())
    }

    /// Queues it and shows the list, where it can be followed and stopped.
    pub(super) fn run_declared(&mut self, folder: PathBuf, label: String, cx: &mut Context<Self>) {
        // The view beside the terminal already lists it.
        let listed = self.terminals.shown
            && self.terminals.diff.open
            && self.beside_view() == BesideView::Tasks
            && self.commands_viewable();
        self.terminals.commands_open = !listed;
        self.ask_commands(CommandAction::Run { folder, label }, cx);
    }

    /// Takes what the service told, noting the runs that just ended.
    pub(super) fn hear_commands(&mut self, entries: Vec<CommandEntry>, cx: &mut Context<Self>) {
        for entry in &entries {
            let id = entry.declaration.id;
            let before = self
                .terminals
                .commands
                .iter()
                .find(|e| e.declaration.id == id);
            // One removed from the queue never ran: its last outcome is an older one. A
            // new one may have ended before it was ever seen running; what the first list
            // holds is old news.
            let ran = match before {
                Some(before) => {
                    before.run.is_some_and(|run| run.running)
                        || before.declaration.last != entry.declaration.last
                }
                None => {
                    self.terminals.commands_heard
                        && matches!(entry.declaration.last, Some(Outcome::Failed(..)))
                }
            };
            if entry.run.is_some() {
                self.terminals.ended.remove(&id);
            } else if let Some(outcome) = entry.declaration.last.filter(|_| ran) {
                self.terminals.ended_count += 1;
                let serial = self.terminals.ended_count;
                self.terminals
                    .ended
                    .insert(id, (serial, Mark::ended(outcome)));
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(ENDED).await;
                    this.update(cx, |v, cx| {
                        v.terminals.ended.retain(|_, (at, _)| *at != serial);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
        if self.terminals.args_for.as_ref().is_some_and(|shown| {
            !entries
                .iter()
                .any(|entry| self.can_submit_args(entry, shown))
        }) {
            self.terminals.args_for = None;
        }
        let listed = &self.terminals.commands;
        let new_folder = entries.iter().any(|entry| {
            let folder = &entry.declaration.folder;
            !listed.iter().any(|e| &e.declaration.folder == folder)
        });
        self.terminals.commands = entries;
        self.terminals.commands_heard = true;
        if new_folder {
            self.place_terminals(cx);
        }
    }

    /// Running, else queued, else how the latest run of those `of` picks just ended.
    fn mark_of(&self, of: impl Fn(&CommandEntry) -> bool) -> Option<Mark> {
        let picked = || self.terminals.commands.iter().filter(|e| of(e));
        let now = |mark| {
            picked()
                .any(|e| Mark::of(e, self.terminals.yolo) == Some(mark))
                .then_some(mark)
        };
        now(Mark::Running)
            .or_else(|| now(Mark::Serving))
            .or_else(|| now(Mark::Queued))
            .or_else(|| {
                picked()
                    .filter_map(|e| self.terminals.ended.get(&e.declaration.id))
                    .max_by_key(|(serial, _)| *serial)
                    .map(|&(_, mark)| mark)
            })
    }

    /// The mark of the footer button of `kind`: the declared command of the open project.
    pub(super) fn footer_mark(&self, kind: Kind) -> Option<Mark> {
        let root = self.root.as_ref()?;
        self.mark_of(|e| e.declaration.folder == *root && e.declaration.kind == kind)
    }

    /// The mark of every declared command together.
    pub(super) fn commands_mark(&self) -> Option<Mark> {
        self.mark_of(|_| true)
    }

    /// What the Commands view shows, apart from the time passing; `None` before the service
    /// told.
    pub(super) fn commands_digest(&self) -> Option<(u64, u64)> {
        let listed = self.terminals.commands.iter();
        let shown = listed.filter(|e| phase(e).is_some()).map(|e| {
            let declared = &e.declaration;
            let run = e.run.map(|run| (run.running, run.overdue));
            format!(
                "{:?}",
                (
                    declared.id,
                    &declared.label,
                    &declared.command,
                    declared.allow_args,
                    &declared.args,
                    run,
                    declared.last
                )
            )
        });
        let shown = shown.collect::<Vec<_>>();
        self.terminals
            .commands_heard
            .then(|| (0, super::terminal_diff::digest(shown)))
    }

    /// With the feature off the list stays only while something runs, to stop it.
    pub(super) fn commands_viewable(&self) -> bool {
        super::ai::enabled(AiFeature::Commands)
            || self.terminals.commands.iter().any(|e| e.run.is_some())
    }

    /// What the panel beside the terminal is on. What was chosen and cannot be shown now
    /// leaves it on the diff.
    pub(super) fn beside_view(&self) -> BesideView {
        match super::settings::beside_view() {
            BesideView::Tasks
                if super::ai::enabled(AiFeature::Agents) || self.commands_viewable() =>
            {
                BesideView::Tasks
            }
            _ => BesideView::Diff,
        }
    }

    /// The tasks, and the commands in a card floating under them.
    pub(super) fn tasks_and_commands(&self, cx: &mut Context<Self>) -> Div {
        let tasks = super::ai::enabled(AiFeature::Agents).then(|| self.project_tasks(cx));
        let commands = self
            .commands_viewable()
            .then(|| self.commands_card(tasks.is_some(), cx));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(tasks)
            .children(commands)
    }

    /// What can be run, what runs, what waits and how the others ended. Approving stays in
    /// the footer's Permissions.
    fn commands_card(&self, over_tasks: bool, cx: &mut Context<Self>) -> AnyElement {
        let card = &self.layout.commands;
        let folded = card.folded;
        let moving = card.moving();
        let titles = [
            tr("En ejecución", "Running"),
            tr("En cola", "Queued"),
            tr("Resultados", "Results"),
            tr("Listos", "Ready"),
        ];
        let mut list = div()
            .id("beside-commands")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .pb(zpx(6.));
        let mut empty = true;
        for (at, title) in titles.into_iter().enumerate() {
            let all = self.card_commands().into_iter();
            let found: Vec<_> = all.filter(|e| self.listed_at(e) == Some(at)).collect();
            if found.is_empty() {
                continue;
            }
            empty = false;
            list = list.child(
                div()
                    .flex_none()
                    .px(zpx(12.))
                    .pt(zpx(6.))
                    .text_color(rgb(ink::muted()))
                    .child(title),
            );
            for entry in found {
                list = list.child(self.run_card(entry, cx));
            }
        }
        if empty {
            list = list.child(
                div()
                    .px(zpx(12.))
                    .py(zpx(6.))
                    .text_color(rgb(ink::muted()))
                    .child(tr("Todavía no hay comandos", "No commands yet")),
            );
        }
        let writable = !folded && super::ai::enabled(AiFeature::Commands) && self.root.is_some();
        let form = self.terminals.command_form.filter(|_| writable);
        let add = writable.then(|| {
            let name = match form {
                Some(_) => tr("Cancelar", "Cancel"),
                None => tr("Agregar", "Add"),
            };
            match form {
                Some(_) => small_reply_button("add-command", name.into(), Reply::Cancel, true),
                None => small_button("add-command", name.into(), true),
            }
            .on_click(cx.listener(|v, _, window, cx| v.toggle_command_form(window, cx)))
        });
        let grip = (!folded).then(|| {
            div()
                .id("commands-grip")
                .flex_none()
                .h(zpx(6.))
                .mx(zpx(2.))
                .rounded_t(zpx(6.))
                .cursor_row_resize()
                .hover(|s| s.bg(rgb(ink::hover_strong())))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        v.layout.commands.grab(e.position.y.into());
                    }),
                )
        });
        let fold = icon_button(
            "fold-commands",
            if folded { Icon::Next } else { Icon::Down },
            ink::muted(),
            match folded {
                true => tr("Extender", "Expand"),
                false => tr("Retraer", "Collapse"),
            },
        )
        .on_click(cx.listener(|v, _, _, cx| {
            v.layout.commands.toggle();
            cx.notify();
        }));
        let whole = div()
            .id("commands-card")
            .track_scroll(&card.bounds)
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .max_h(relative(if card.height.is_some() { 0.85 } else { 0.6 }))
            .when_some(card.height.filter(|_| !folded && !moving), |el, height| {
                el.h(gpui::px(height))
            })
            .m(zpx(8.))
            // Let the scrolling tasks show through the two curved corners.
            .when(over_tasks, |el| el.mt(-zpx(CARD_RADIUS)))
            .occlude()
            // The card occludes the root resize listener when moving down into it.
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, window, cx| {
                if v.layout.commands.drag(e, window) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _, _, _| v.layout.commands.release()),
            )
            .rounded(zpx(CARD_RADIUS))
            .border_1()
            .border_color(rgb(ink::border()))
            .bg(rgb(ink::raised()))
            .shadow_lg()
            .children(grip)
            .child(
                row()
                    .flex_none()
                    .px(zpx(12.))
                    .pb(zpx(6.))
                    .when(folded, |el| el.pt(zpx(6.)))
                    .gap(zpx(8.))
                    .child(fold)
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tr("Comandos", "Commands")),
                    )
                    .children(add),
            )
            .children(form.map(|kind| self.command_form(kind, cx)))
            // What folds away stays drawn while it moves.
            .children((!folded || moving).then_some(list));
        if !moving {
            return whole.into_any_element();
        }
        let (open, header) = (card.open_height, f32::from(zpx(HEADER)));
        let (from, to) = match folded {
            true => (open, header),
            false => (header, open),
        };
        whole
            .with_animation(
                ("commands-fold", card.folds),
                Animation::new(FOLD).with_easing(ease_in_out),
                move |el, done| el.h(gpui::px(from + (to - from) * done)),
            )
            .into_any_element()
    }

    /// The section of the card listing `entry`. One that never ran is listed once it can.
    fn listed_at(&self, entry: &CommandEntry) -> Option<usize> {
        phase(entry).or_else(|| self.may_run(&entry.declaration).then_some(3))
    }

    /// Opens or closes the form of a command written by hand, empty.
    pub(in crate::ui) fn toggle_command_form(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.terminals.command_form.is_none();
        self.terminals.command_form = open.then_some(Kind::Run);
        self.terminals.allow_args = false;
        for input in [&self.terminals.command_name, &self.terminals.command_line] {
            input.update(cx, |input, cx| input.clear_query(cx));
        }
        if open {
            let name = self.terminals.command_name.focus_handle(cx);
            window.focus(&name, cx);
        }
        cx.notify();
    }

    fn command_form(&self, chosen: Kind, cx: &mut Context<Self>) -> Div {
        let kinds = [
            (Kind::Run, "run"),
            (Kind::Build, "build"),
            (Kind::Test, "test"),
            (Kind::Check, "check"),
            (Kind::Lint, "lint"),
            (Kind::Debug, "debug"),
            (Kind::Install, "install"),
            (Kind::Custom, "other"),
        ];
        let kinds = kinds.map(|(kind, name)| {
            let id = SharedString::from(format!("command-kind-{name}"));
            let name = match kind {
                Kind::Custom => tr("otro", "other"),
                _ => name,
            };
            small_button(id, name.into(), true)
                .when(kind == chosen, |el| {
                    el.bg(rgb(ink::selected())).border_color(rgb(ink::blue()))
                })
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.terminals.command_form = Some(kind);
                    cx.notify();
                }))
        });
        let ready = self.written_command(cx).is_some();
        let save = small_reply_button(
            "save-command",
            tr("Guardar", "Save").into(),
            Reply::Accept,
            ready,
        )
        .on_click(cx.listener(|v, _, _, cx| {
            v.add_written_command(cx);
        }));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(zpx(6.))
            .px(zpx(12.))
            .pb(zpx(8.))
            .child(command_field(
                tr("Nombre", "Name"),
                &self.terminals.command_name,
            ))
            .child(command_field(
                tr("Comando", "Command"),
                &self.terminals.command_line,
            ))
            .child(row().flex_wrap().gap(zpx(4.)).children(kinds))
            .child(
                row().gap(zpx(6.)).flex_wrap().child(save).child(
                    small_button(
                        "allow-command-args",
                        if self.terminals.allow_args {
                            tr("✓ Permitir argumentos", "✓ Allow arguments")
                        } else {
                            tr("Permitir argumentos", "Allow arguments")
                        }
                        .into(),
                        true,
                    )
                    .when(self.terminals.allow_args, |el| {
                        el.bg(rgb(ink::selected())).border_color(rgb(ink::blue()))
                    })
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.terminals.allow_args = !v.terminals.allow_args;
                        cx.notify();
                    })),
                ),
            )
            .when(self.terminals.allow_args, |el| {
                el.child(args::warning()).when(
                    !accepts_args(self.terminals.command_line.read(cx).text().trim()),
                    |el| {
                        el.child(tr(
                            "Usá un programa y palabras fijas sin sintaxis de shell.",
                            "Use a program and fixed words without shell syntax.",
                        ))
                    },
                )
            })
    }

    /// The name and line of the form, once both say something.
    fn written_command(&self, cx: &gpui::App) -> Option<(String, String)> {
        let read = |input: &gpui::Entity<Editor>| input.read(cx).text().trim().to_owned();
        let name = read(&self.terminals.command_name);
        let line = read(&self.terminals.command_line);
        (!name.is_empty()
            && !line.is_empty()
            && (!self.terminals.allow_args || accepts_args(&line)))
        .then_some((name, line))
    }

    /// Sends what the form holds, approved by having been written, and closes it.
    pub(in crate::ui) fn add_written_command(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(kind) = self.terminals.command_form else {
            return false;
        };
        let (Some((label, command)), Some(folder)) = (self.written_command(cx), self.root.clone())
        else {
            return false;
        };
        self.terminals.command_form = None;
        // With no terminal yet, nothing has connected to the service.
        if self.terminals.link != pr00fview_core::ports::terminal::Link::Connected {
            self.terminals.command(Command::Connect);
        }
        let action = if self.terminals.allow_args {
            CommandAction::AddWithArgs {
                folder,
                label,
                command,
                kind,
            }
        } else {
            CommandAction::Add {
                folder,
                label,
                command,
                kind,
            }
        };
        self.ask_commands(action, cx);
        true
    }

    /// One command of the monitor, tinted with the color of how it is doing.
    fn run_card(&self, entry: &CommandEntry, cx: &mut Context<Self>) -> Div {
        let declared = &entry.declaration;
        let id = declared.id;
        let ended = declared.last.filter(|_| entry.run.is_none());
        let (mark, (said, color)) = match ended {
            Some(outcome) => (Some(Mark::ended(outcome)), result(outcome)),
            None => (
                Mark::of(entry, self.terminals.yolo),
                state(entry, self.terminals.yolo),
            ),
        };
        let muted = |text: String| {
            div()
                .text_size(zpx(11.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let elsewhere = (self.root.as_ref() != Some(&declared.folder))
            .then(|| muted(declared.folder.display().to_string()).truncate());
        // Where to read why it failed.
        let log = entry
            .log
            .as_ref()
            .filter(|_| matches!(ended, Some(Outcome::Failed(..))))
            .map(|log| {
                let log = log.display();
                muted(localize!("Salida: {log}", "Output: {log}"))
            });
        let stop = entry.run.is_some().then(|| {
            let name = SharedString::from(format!("watch-stop-{id}"));
            small_button(name, tr("Detener", "Stop").into(), true).on_click(
                cx.listener(move |v, _, _, cx| v.ask_commands(CommandAction::Stop(id), cx)),
            )
        });
        // What can be run again, from where it is listed.
        let again = (entry.run.is_none() && self.may_run(declared)).then(|| {
            let (folder, label) = (declared.folder.clone(), declared.label.clone());
            let name = SharedString::from(format!("watch-run-{id}"));
            small_button(name, tr("Ejecutar", "Run").into(), true).on_click(cx.listener(
                move |v, _, window, cx| {
                    v.run_listed(folder.clone(), label.clone(), window, cx);
                },
            ))
        });
        let reusable = again.is_some() && declared.allow_args;
        let editing = reusable
            && self
                .terminals
                .args_for
                .as_ref()
                .is_some_and(|shown| self.can_submit_args(entry, shown));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(zpx(2.))
            .mx(zpx(8.))
            .mt(zpx(6.))
            .px(zpx(10.))
            .py(zpx(6.))
            .rounded(zpx(6.))
            .border_1()
            .border_color(rgba((color << 8) | 0x66))
            .bg(rgba((color << 8) | 0x14))
            .child(
                row()
                    .gap(zpx(8.))
                    .children(mark.map(|mark| {
                        mark_view(mark, SharedString::from(format!("watch-mark-{id}")))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(ink::white()))
                            .child(declared.label.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(color))
                            .child(said),
                    )
                    .children(stop)
                    .when(reusable && !editing, |el| {
                        el.child(self.args_button(declared, cx))
                    })
                    .children(again),
            )
            .when(
                entry.run.is_some_and(|run| run.running && run.overdue),
                |el| {
                    el.child(div().text_color(rgb(color)).child(tr(
                        "Más de lo habitual: ¿colgado?",
                        "Longer than usual: hung?",
                    )))
                },
            )
            .child(muted(crate::commands::summary(&declared.command)).truncate())
            .when(editing, |el| {
                el.children(args::detail(entry).map(muted))
                    .child(self.args_form(cx))
            })
            .children(elsewhere)
            .children(log)
    }

    /// The footer's Permissions: the level in force, what runs and what waits for a yes.
    /// With AI agents off it stays only while something runs, so that it can be stopped.
    pub(super) fn commands_button(&self, cx: &mut Context<Self>) -> Option<Div> {
        // It counts what its panel lists.
        let entries = self.panel_commands();
        let running = entries.iter().filter(|e| e.run.is_some()).count();
        let level = self.permission_level();
        if !super::ai::enabled(AiFeature::Agents) && running == 0 {
            return None;
        }
        let waiting = entries.iter().filter(|e| needs_approval(e));
        let waiting = waiting.count();
        let hung = entries.iter().any(|e| e.run.is_some_and(|r| r.overdue));
        let open = self.terminals.commands_open;
        let note = |text: String, color: u32| div().text_color(rgb(color)).child(text);
        // With an integrated Claude Code on screen, the button shows and changes its mode.
        let chat = self.footer_mode();
        let (shown, color) = match chat {
            Some((_, mode)) if matches!(level, Level::Ask | Level::Edits) => {
                (mode_name(mode), level.color())
            }
            _ => (level.name(), level.color()),
        };
        let button = footer_button(
            "footer-commands",
            Icon::Server,
            tr("Permisos", "Permissions"),
            ink::muted(),
        )
        .when(open, |el| el.track_scroll(&self.terminals.commands_button))
        .border_color(rgb(color))
        .child(note(shown.into(), color))
        .when_some(self.commands_mark(), |el, mark| {
            el.child(mark_view(mark, "footer-commands-mark"))
        })
        .when(running > 0, |el| {
            let color = if hung { ink::amber() } else { ink::blue() };
            el.child(note(
                localize!("{running} en curso", "{running} running"),
                color,
            ))
        })
        .when(
            waiting > 0 && matches!(level, Level::Ask | Level::Edits),
            |el| {
                el.child(note(
                    localize!("{waiting} por aprobar", "{waiting} to approve"),
                    ink::amber(),
                ))
            },
        )
        .on_click(cx.listener(move |v, _, w, cx| {
            v.close_actions_menu(w, cx);
            v.terminals.commands_open = !open;
            v.load_ai_choices();
            cx.notify();
        }));
        let panel = open.then(|| self.commands_panel(cx));
        Some(div().relative().flex_none().child(button).children(panel))
    }

    fn commands_panel(&self, cx: &mut Context<Self>) -> Div {
        let level = self.permission_level();
        let heading = |text: &'static str| {
            div()
                .px(zpx(14.))
                .pt(zpx(8.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let mut panel = menu_panel("footer-commands-list")
            .w(zpx(420.))
            .max_h(zpx(420.))
            .overflow_y_scroll();
        // With AI agents off no level can be chosen: only what still runs is listed.
        let levels = super::ai::enabled(AiFeature::Agents);
        match self.footer_mode() {
            Some((tab, chosen)) if levels => {
                for (mode, name, about) in modes() {
                    let color = match mode == YOLO {
                        true => Level::AllowAll.color(),
                        false => Level::Ask.color(),
                    };
                    let row = choice_row(mode, name, about, color, mode == chosen);
                    panel = panel.child(row.on_click(cx.listener(move |v, _, _, cx| {
                        v.choose_mode(tab, mode, cx);
                    })));
                }
            }
            _ => {
                for each in Level::ALL.into_iter().filter(|_| levels) {
                    panel = panel.child(self.level_row(each, each == level, cx));
                }
            }
        }
        let entries = self.panel_commands();
        let waiting: Vec<_> = entries
            .iter()
            .copied()
            .filter(|e| matches!(level, Level::Ask | Level::Edits) && needs_approval(e))
            .collect();
        if !waiting.is_empty() {
            panel = panel.child(heading(tr("Por aprobar", "To approve")));
            for entry in waiting {
                panel = panel.child(self.command_row(entry, cx));
            }
        }
        let approved: Vec<_> = entries
            .iter()
            .copied()
            .filter(|e| {
                matches!(level, Level::Ask | Level::Edits)
                    && e.declaration.approved
                    && !e.declaration.is_once()
            })
            .collect();
        if !approved.is_empty() {
            panel = panel.child(heading(tr("Aprobados", "Approved")));
            for entry in approved {
                panel = panel.child(self.approved_row(entry, cx));
            }
        }
        // What a button of the bar just started is followed and stopped here.
        let running: Vec<_> = entries
            .iter()
            .copied()
            .filter(|e| e.run.is_some())
            .collect();
        if !running.is_empty() {
            panel = panel.child(heading(tr("En ejecución", "Running")));
            for entry in running {
                panel = panel.child(self.run_card(entry, cx));
            }
        }
        let panel = panel.on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, _, cx| {
            // The button opens and closes by itself.
            if !v.terminals.commands_button.bounds().contains(&e.position) {
                v.terminals.commands_open = false;
                cx.notify();
            }
        }));
        popup(Anchor::BottomLeft, panel)
    }

    fn level_row(&self, level: Level, chosen: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let id = format!("permission-{level:?}");
        choice_row(&id, level.name(), level.says(), level.color(), chosen)
            .on_click(cx.listener(move |v, _, _, cx| v.choose_level(level, cx)))
    }

    /// An approved line, with the way to take its yes back.
    fn approved_row(&self, entry: &CommandEntry, cx: &mut Context<Self>) -> Div {
        let declared = &entry.declaration;
        let id = declared.id;
        let muted = |text: String| {
            div()
                .text_size(zpx(11.))
                .text_color(rgb(ink::muted()))
                .truncate()
                .child(text)
        };
        let revoke = revocable(entry).then(|| {
            let name = SharedString::from(format!("revoke-{id}"));
            small_button(name, tr("Revocar", "Revoke").into(), true).on_click(
                cx.listener(move |v, _, _, cx| v.ask_commands(CommandAction::Remove(id), cx)),
            )
        });
        row()
            .flex_none()
            .gap(zpx(8.))
            .px(zpx(14.))
            .py(zpx(4.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_color(rgb(ink::white()))
                            .child(declared.label.clone()),
                    )
                    .child(muted(declared.command.clone()))
                    .when(declared.allow_args, |el| el.child(args::warning()))
                    .child(muted(declared.folder.display().to_string())),
            )
            .children(revoke)
    }

    /// A declaration that waits for a yes.
    fn command_row(&self, entry: &CommandEntry, cx: &mut Context<Self>) -> Div {
        let declared = entry.declaration.clone();
        let id = declared.id;
        let small = |name: &str, label: &str| {
            small_button(
                SharedString::from(format!("{name}-{id}")),
                label.into(),
                true,
            )
        };
        let muted = |text: String| {
            div()
                .text_size(zpx(11.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let replaces = declared.overrides.then(|| {
            tr(
                "Reemplaza el botón de la extensión",
                "Replaces the extension's button",
            )
        });
        let shown = declared.clone();
        let approve = small(
            "approve",
            if declared.is_once() {
                tr("Ejecutar una vez", "Run once")
            } else {
                tr("Aprobar", "Approve")
            },
        )
        .on_click(cx.listener(move |v, _, _, cx| v.approve_command(&shown, cx)));
        let remove = entry.run.is_none().then(|| {
            small("remove", tr("Quitar", "Remove")).on_click(
                cx.listener(move |v, _, _, cx| v.ask_commands(CommandAction::Remove(id), cx)),
            )
        });
        div()
            .flex()
            .flex_col()
            .px(zpx(14.))
            .py(zpx(6.))
            .gap(zpx(2.))
            .child(
                div()
                    .text_color(rgb(ink::white()))
                    .child(declared.label.clone()),
            )
            // Never cut short: this is what a yes covers.
            .child(
                div()
                    .text_color(rgb(ink::text()))
                    .child(declared.command.clone()),
            )
            .child(muted(declared.folder.display().to_string()))
            .when(declared.allow_args, |el| el.child(args::warning()))
            .children(replaces.map(|text| muted(text.into())))
            .child(row().gap(zpx(6.)).child(approve).children(remove))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::ports::terminal::Progress;

    #[test]
    fn the_level_is_blocked_asking_or_allowing_all() {
        assert_eq!(Level::of(false, false, false), Level::Blocked);
        assert_eq!(Level::of(true, false, false), Level::Ask);
        assert_eq!(Level::of(true, false, true), Level::Edits);
        assert_eq!(Level::of(true, true, true), Level::AllowAll);
        assert_eq!(Level::of(false, true, true), Level::Blocked);
    }

    #[test]
    fn a_yes_is_revoked_unless_its_command_is_running() {
        let entry = |approved, running: Option<bool>| CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: Vec::new(),
                id: 1,
                folder: "w".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                kind: Kind::Test,
                approved,
                longest: None,
                last: None,
            },
            run: running.map(|running| Progress {
                running,
                elapsed: Duration::ZERO,
                overdue: false,
                cpu: None,
            }),
            log: None,
            tabs: None,
        };
        assert!(revocable(&entry(true, None)));
        // A queued run goes with the yes.
        assert!(revocable(&entry(true, Some(false))));
        assert!(!revocable(&entry(true, Some(true))));
        assert!(!revocable(&entry(false, None)));
    }

    #[test]
    fn the_monitor_lists_what_runs_waits_or_ended_and_nothing_else() {
        let entry = |approved, last, running: Option<bool>| CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: Vec::new(),
                id: 1,
                folder: "w".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                kind: Kind::Test,
                approved,
                longest: None,
                last,
            },
            run: running.map(|running| Progress {
                running,
                elapsed: Duration::ZERO,
                overdue: false,
                cpu: None,
            }),
            log: None,
            tabs: None,
        };
        // The delay warning must not widen the header and push Stop off the card.
        let mut active = entry(true, None, Some(true));
        let progress = active.run.as_mut().unwrap();
        progress.elapsed = Duration::from_secs(91);
        let header = state(&active, false).0;
        active.run.as_mut().unwrap().overdue = true;
        assert_eq!(state(&active, false), (header, ink::amber()));

        let passed = Some(Outcome::Passed(Duration::ZERO));
        assert_eq!(phase(&entry(true, None, Some(true))), Some(0));
        assert_eq!(phase(&entry(true, passed, Some(false))), Some(1));
        assert_eq!(phase(&entry(true, passed, None)), Some(2));
        // A changed line keeps the result of its latest run.
        assert_eq!(phase(&entry(false, passed, None)), Some(2));
        assert_eq!(phase(&entry(true, None, None)), None);
        assert_eq!(phase(&entry(false, None, None)), None);
    }

    #[test]
    fn yolo_shows_an_unapproved_line_by_how_it_ran() {
        let entry = |last| CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: Vec::new(),
                id: 1,
                folder: "w".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                kind: Kind::Test,
                approved: false,
                longest: None,
                last,
            },
            run: None,
            log: None,
            tabs: None,
        };
        let passed = entry(Some(Outcome::Passed(Duration::ZERO)));
        assert_eq!(Mark::of(&passed, false), Some(Mark::Unapproved));
        assert_eq!(Mark::of(&passed, true), Some(Mark::Passed));
        assert_eq!(state(&passed, true).1, ink::green());
        assert_eq!(Mark::of(&entry(None), true), None);
        assert_eq!(state(&entry(None), true).0, "YOLO");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn commands_grip_tracks_the_pointer_inside_the_card_too() {
        use gpui::{Entity, MouseUpEvent, PlatformInput, point};
        struct Panel(Entity<ReviewView>);
        impl gpui::Render for Panel {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |v, cx| {
                    div()
                        .flex()
                        .w(zpx(320.))
                        .h(zpx(500.))
                        .on_mouse_move(cx.listener(ReviewView::resize))
                        .child(v.tasks_and_commands(cx))
                })
            }
        }
        gpui_platform::headless().run(|cx| {
            let view =
                cx.new(|cx| crate::ui::editor_regressions::plain_view(Path::new("demo"), "", cx));
            view.update(cx, |v, _| v.layout.commands.height = Some(zpx(200.).into()));
            let panel = Panel(view.clone());
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| panel));
            cx.spawn(async move |cx| {
                let handle: gpui::AnyWindowHandle = open.await.unwrap().into();
                handle
                    .update(cx, |_, w, cx| {
                        w.draw(cx).clear(cx);
                        let bounds = view.read(cx).layout.commands.bounds.bounds();
                        let from = point(bounds.center().x, bounds.top() + zpx(4.));
                        let button = MouseButton::Left;
                        w.dispatch_event(
                            PlatformInput::MouseDown(MouseDownEvent {
                                button,
                                position: from,
                                click_count: 1,
                                ..Default::default()
                            }),
                            cx,
                        );
                        assert!(view.read(cx).layout.commands.grab.is_some());
                        for delta in [40., -30., 60.] {
                            w.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    pressed_button: Some(button),
                                    position: point(from.x, from.y + zpx(delta)),
                                    ..Default::default()
                                }),
                                cx,
                            );
                            let height = view.read(cx).layout.commands.height.unwrap();
                            let expected = f32::from(bounds.size.height - zpx(delta));
                            assert!(
                                (height - expected).abs() < 1.,
                                "height {height}, expected {expected}"
                            );
                        }
                        w.dispatch_event(
                            PlatformInput::MouseUp(MouseUpEvent {
                                button,
                                position: point(from.x, from.y + zpx(60.)),
                                ..Default::default()
                            }),
                            cx,
                        );
                        assert!(view.read(cx).layout.commands.grab.is_none());
                    })
                    .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tasks_scroll_behind_the_rounded_top_of_the_commands_card() {
        use gpui::{Bounds, Pixels};
        use std::{cell::RefCell, rc::Rc};

        struct Panel(Rc<RefCell<Vec<Bounds<Pixels>>>>);

        impl gpui::Render for Panel {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let seen = self.0.clone();
                let view = cx
                    .new(|cx| crate::ui::editor_regressions::plain_view(Path::new("demo"), "", cx));
                let panel = view.update(cx, |v, cx| v.tasks_and_commands(cx));
                div().flex().w(zpx(300.)).h(zpx(400.)).child(
                    panel.on_children_prepainted(move |bounds, _, _| *seen.borrow_mut() = bounds),
                )
            }
        }

        let seen = Rc::new(RefCell::new(Vec::new()));
        let drawn = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| Panel(drawn)));
            cx.spawn(async move |cx| {
                open.await.expect("window");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let bounds = seen.borrow();
        let [tasks, card] = bounds.as_slice() else {
            panic!("missing panel: {bounds:?}")
        };
        assert!(tasks.bottom() >= card.top() + zpx(8.), "{bounds:?}");
    }
}
