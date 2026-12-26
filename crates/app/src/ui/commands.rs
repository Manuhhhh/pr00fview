//! The commands agents declared: the footer button that lists them with what each does, and
//! the only place where one is approved. What is shown here is what an agent wrote, so each
//! command is written out whole before the user says yes to it.
use std::path::PathBuf;
use std::time::Duration;

use super::settings::BesideView;
use super::settings::zpx;
use super::style::*;
use super::terminals::{footer_button, spinner};
use super::theme::ink;
use super::{Context, ReviewView, localize, tr};
use gpui::{
    Anchor, Div, MouseDownEvent, SharedString, anchored, deferred, div, prelude::*, relative, rgb,
};
use pr00fview_core::domain::agent::AiFeature;
use pr00fview_core::domain::commands::{Declaration, Kind, Limit, Outcome};
use pr00fview_core::ports::terminal::{Command, CommandAction, CommandEntry};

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
    fn of(entry: &CommandEntry) -> Option<Self> {
        match entry.run {
            Some(run) if run.running => Some(match Kind::of(&entry.declaration.label) {
                Kind::Run => Self::Serving,
                _ => Self::Running,
            }),
            Some(_) => Some(Self::Queued),
            None if !entry.declaration.approved => Some(Self::Unapproved),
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

/// One step of the margin and of the floor.
const MARGIN_STEP: u32 = 10;
const FLOOR_STEP: Duration = Duration::from_secs(30);

fn took(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match seconds / 60 {
        0 => format!("{seconds} s"),
        minutes => format!("{minutes} min {} s", seconds % 60),
    }
}

/// What it is doing or how it last ended, with its color.
fn state(entry: &CommandEntry) -> (String, u32) {
    if let Some(run) = entry.run {
        let elapsed = took(run.elapsed);
        return match (run.running, run.overdue) {
            (false, _) => (tr("En cola", "Queued").into(), ink::muted()),
            (true, false) => (
                localize!("Corriendo · {elapsed}", "Running · {elapsed}"),
                ink::blue(),
            ),
            (true, true) => (
                localize!(
                    "Corriendo · {elapsed}, más de lo habitual: ¿colgado?",
                    "Running · {elapsed}, longer than usual: hung?"
                ),
                ink::amber(),
            ),
        };
    }
    if !entry.declaration.approved {
        return (tr("Sin aprobar", "Not approved").into(), ink::amber());
    }
    match entry.declaration.last {
        None => (tr("Aprobado", "Approved").into(), ink::muted()),
        Some(Outcome::Passed(time)) => {
            let time = took(time);
            (localize!("Pasó · {time}", "Passed · {time}"), ink::green())
        }
        Some(Outcome::Failed(code, time)) => {
            let time = took(time);
            let code = code.map_or_else(String::new, |c| format!(" ({c})"));
            (
                localize!("Falló{code} · {time}", "Failed{code} · {time}"),
                ink::red(),
            )
        }
        Some(Outcome::Stopped(time)) => {
            let time = took(time);
            (
                localize!("Detenido · {time}", "Stopped · {time}"),
                ink::muted(),
            )
        }
    }
}

impl ReviewView {
    /// The approved command that the button of `kind` runs: the one of the open project.
    pub(super) fn declared_for(&self, kind: Kind) -> Option<&CommandEntry> {
        let root = self.root.as_ref()?;
        if kind == Kind::Custom || !super::ai::enabled(AiFeature::Commands) {
            return None;
        }
        self.terminals.commands.iter().find(|entry| {
            let declared = &entry.declaration;
            self.may_run(declared) && declared.folder == *root && Kind::of(&declared.label) == kind
        })
    }

    /// Approved by its line or repository, or by yolo mode.
    fn may_run(&self, declared: &Declaration) -> bool {
        declared.approved || self.terminals.yolo
    }

    fn ask_commands(&mut self, action: CommandAction, cx: &mut Context<Self>) {
        self.terminals.command(Command::Commands(action));
        cx.notify();
    }

    pub(super) fn approve_command(&mut self, shown: &Declaration, cx: &mut Context<Self>) {
        let action = CommandAction::Approve {
            folder: shown.folder.clone(),
            label: shown.label.clone(),
            command: shown.command.clone(),
            overrides: shown.overrides,
        };
        self.ask_commands(action, cx);
    }

    /// Queues it and shows the list, where it can be followed and stopped.
    pub(super) fn run_declared(&mut self, folder: PathBuf, label: String, cx: &mut Context<Self>) {
        // The view beside the terminal already lists it.
        let listed = self.terminals.shown
            && self.terminals.diff.open
            && self.beside_view() == BesideView::Commands;
        self.terminals.commands_open = !listed;
        self.ask_commands(CommandAction::Run { folder, label }, cx);
    }

    /// Takes what the service told, noting the runs that just ended.
    pub(super) fn hear_commands(
        &mut self,
        entries: Vec<CommandEntry>,
        limit: Limit,
        cx: &mut Context<Self>,
    ) {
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
        self.terminals.commands = entries;
        self.terminals.commands_heard = true;
        self.terminals.command_limit = limit;
    }

    /// Running, else queued, else how the latest run of those `of` picks just ended.
    fn mark_of(&self, of: impl Fn(&CommandEntry) -> bool) -> Option<Mark> {
        let picked = || self.terminals.commands.iter().filter(|e| of(e));
        let now = |mark| picked().any(|e| Mark::of(e) == Some(mark)).then_some(mark);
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
        self.mark_of(|e| e.declaration.folder == *root && Kind::of(&e.declaration.label) == kind)
    }

    /// The mark of every declared command together.
    pub(super) fn commands_mark(&self) -> Option<Mark> {
        self.mark_of(|_| true)
    }

    /// What the Commands view shows, apart from the time passing; `None` before the service
    /// told.
    pub(super) fn commands_digest(&self) -> Option<(u64, u64)> {
        let shown = self.terminals.commands.iter().map(|e| {
            let declared = &e.declaration;
            let run = e.run.map(|run| (run.running, run.overdue));
            format!(
                "{:?}",
                (
                    declared.id,
                    &declared.label,
                    &declared.command,
                    declared.approved,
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
            BesideView::Tasks if super::ai::enabled(AiFeature::Agents) => BesideView::Tasks,
            BesideView::Commands if self.commands_viewable() => BesideView::Commands,
            _ => BesideView::Diff,
        }
    }

    /// The declared commands beside the terminal: what runs and waits first, then what
    /// needs a yes, then how the others last ended.
    pub(super) fn commands_beside(&self, cx: &mut Context<Self>) -> Div {
        let on = super::ai::enabled(AiFeature::Commands);
        let all = &self.terminals.commands;
        let section = |e: &CommandEntry| match e.run {
            Some(run) if run.running => 0,
            Some(_) => 1,
            None if on && !e.declaration.approved => 2,
            None => 3,
        };
        let titles = [
            tr("En ejecución", "Running"),
            tr("En cola", "Queued"),
            tr("Por aprobar", "To approve"),
            tr("Últimas corridas", "Last runs"),
        ];
        let mut list = div()
            .id("beside-commands")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(zpx(4.));
        for (at, title) in titles.into_iter().enumerate() {
            let found: Vec<_> = all.iter().filter(|e| section(e) == at).collect();
            if found.is_empty() {
                continue;
            }
            list = list.child(
                div()
                    .flex_none()
                    .px(zpx(12.))
                    .pt(zpx(8.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(ink::muted()))
                    .child(title),
            );
            for entry in found {
                list = list.child(
                    div()
                        .flex_none()
                        .mx(zpx(8.))
                        .mt(zpx(6.))
                        .rounded(zpx(6.))
                        .border_1()
                        .border_color(rgb(ink::line()))
                        .child(self.command_row(entry, cx)),
                );
            }
        }
        if all.is_empty() {
            return div().flex_1().min_h_0().child(self.yolo_row(cx)).child(
                div()
                    .p(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(tr("Sin comandos declarados", "No declared commands")),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list.child(self.yolo_row(cx)).child(self.limit_row(cx)))
    }

    /// Shown once something was declared. With the feature off it stays only while something
    /// runs, so that it can be stopped.
    pub(super) fn commands_button(&self, cx: &mut Context<Self>) -> Option<Div> {
        let entries = &self.terminals.commands;
        let on = super::ai::enabled(AiFeature::Commands);
        let running = entries.iter().filter(|e| e.run.is_some()).count();
        let yolo = self.terminals.yolo;
        if !yolo && (entries.is_empty() || (!on && running == 0)) {
            return None;
        }
        let waiting = entries.iter().filter(|e| on && !e.declaration.approved);
        let waiting = waiting.count();
        let hung = entries.iter().any(|e| e.run.is_some_and(|r| r.overdue));
        let open = self.terminals.commands_open;
        let note = |text: String, color: u32| div().text_color(rgb(color)).child(text);
        let button = footer_button(
            "footer-commands",
            Icon::Server,
            tr("Comandos", "Commands"),
            ink::muted(),
        )
        .when(open, |el| el.track_scroll(&self.terminals.commands_button))
        .when_some(self.commands_mark(), |el, mark| {
            el.border_color(rgb(mark.color()))
                .child(mark_view(mark, "footer-commands-mark"))
        })
        .when(running > 0, |el| {
            let color = if hung { ink::amber() } else { ink::blue() };
            el.child(note(
                localize!("{running} en curso", "{running} running"),
                color,
            ))
        })
        .when(yolo, |el| {
            el.border_color(rgb(ink::red())).child(note(
                tr("YOLO: todo aprobado", "YOLO: all approved").into(),
                ink::red(),
            ))
        })
        .when(waiting > 0 && !yolo, |el| {
            el.child(note(
                localize!("{waiting} por aprobar", "{waiting} to approve"),
                ink::amber(),
            ))
        })
        .on_click(cx.listener(move |v, _, _, cx| {
            v.terminals.actions_menu = None;
            v.terminals.commands_open = !open;
            cx.notify();
        }));
        let panel = open.then(|| self.commands_panel(cx));
        Some(div().relative().flex_none().child(button).children(panel))
    }

    fn commands_panel(&self, cx: &mut Context<Self>) -> Div {
        // Those with a button of their own first, then the rest under their own name.
        let kind = |e: &&CommandEntry| Kind::of(&e.declaration.label);
        let all = self.terminals.commands.iter();
        let (custom, built_in): (Vec<_>, Vec<_>) = all.partition(|e| kind(e) == Kind::Custom);
        let heading = |text: &'static str| {
            div()
                .px(zpx(14.))
                .pt(zpx(6.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let mut panel = menu_panel("footer-commands-list")
            .w(zpx(460.))
            .max_h(zpx(420.))
            .overflow_y_scroll();
        for entry in built_in {
            panel = panel.child(self.command_row(entry, cx));
        }
        if !custom.is_empty() {
            panel = panel.child(heading(tr("Comandos", "Commands")));
            for entry in custom {
                panel = panel.child(self.command_row(entry, cx));
            }
        }
        let panel = panel
            .child(self.yolo_row(cx))
            .child(self.limit_row(cx))
            .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, _, cx| {
                // The button opens and closes by itself.
                if !v.terminals.commands_button.bounds().contains(&e.position) {
                    v.terminals.commands_open = false;
                    cx.notify();
                }
            }));
        div()
            .absolute()
            .bottom(relative(1.))
            .left_0()
            .child(deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window()
                    .child(panel),
            ))
    }

    fn command_row(&self, entry: &CommandEntry, cx: &mut Context<Self>) -> Div {
        let declared = entry.declaration.clone();
        let id = declared.id;
        let on = super::ai::enabled(AiFeature::Commands);
        let (said, color) = state(entry);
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
        let approve = (on && !declared.approved).then(|| {
            let shown = declared.clone();
            small("approve", tr("Aprobar", "Approve"))
                .on_click(cx.listener(move |v, _, _, cx| v.approve_command(&shown, cx)))
        });
        // While a replaced line still runs, the new one can be approved and nothing else.
        let busy = self
            .terminals
            .commands
            .iter()
            .any(|e| e.declaration.id == id && e.run.is_some());
        let run = (on && self.may_run(&declared) && !busy).then(|| {
            let (folder, label) = (declared.folder.clone(), declared.label.clone());
            small("run", tr("Ejecutar", "Run")).on_click(
                cx.listener(move |v, _, _, cx| v.run_declared(folder.clone(), label.clone(), cx)),
            )
        });
        let stop = entry.run.is_some().then(|| {
            small("stop", tr("Detener", "Stop")).on_click(
                cx.listener(move |v, _, _, cx| v.ask_commands(CommandAction::Stop(id), cx)),
            )
        });
        let remove = (!busy).then(|| {
            small("remove", tr("Quitar", "Remove")).on_click(
                cx.listener(move |v, _, _, cx| v.ask_commands(CommandAction::Remove(id), cx)),
            )
        });
        let log = entry.log.as_ref().map(|log| {
            let log = log.display();
            muted(localize!("Salida: {log}", "Output: {log}"))
        });
        div()
            .flex()
            .flex_col()
            .px(zpx(14.))
            .py(zpx(6.))
            .gap(zpx(2.))
            .child(
                row()
                    .gap(zpx(8.))
                    .children(Mark::of(entry).map(|mark| {
                        mark_view(mark, SharedString::from(format!("command-mark-{id}")))
                    }))
                    .child(
                        div()
                            .text_color(rgb(ink::white()))
                            .child(declared.label.clone()),
                    )
                    .child(div().text_color(rgb(color)).child(said)),
            )
            // Never cut short: this is what a yes covers.
            .child(
                div()
                    .text_color(rgb(ink::text()))
                    .child(declared.command.clone()),
            )
            .child(muted(declared.folder.display().to_string()))
            .children(replaces.map(|text| muted(text.into())))
            .children(log)
            .child(
                row()
                    .gap(zpx(6.))
                    .children(approve)
                    .children(run)
                    .children(stop)
                    .children(remove),
            )
    }

    /// The only switch of yolo mode, marked while it is on.
    fn yolo_row(&self, cx: &mut Context<Self>) -> Div {
        let on = self.terminals.yolo;
        let (said, color, label) = match on {
            true => (
                tr(
                    "Modo YOLO: todo comando declarado corre sin aprobación",
                    "YOLO mode: every declared command runs without approval",
                ),
                ink::red(),
                tr("Apagar", "Turn off"),
            ),
            false => (
                tr("Modo YOLO: apagado", "YOLO mode: off"),
                ink::muted(),
                tr("Aprobar todo", "Approve everything"),
            ),
        };
        let allowed = on || super::ai::enabled(AiFeature::Commands);
        row()
            .flex_none()
            .gap(zpx(6.))
            .px(zpx(14.))
            .pt(zpx(8.))
            .text_size(zpx(11.))
            .text_color(rgb(color))
            .child(div().flex_1().child(said))
            .children(allowed.then(|| {
                small_button("yolo", label.into(), true).on_click(
                    cx.listener(move |v, _, _, cx| v.ask_commands(CommandAction::Yolo(!on), cx)),
                )
            }))
    }

    /// The margin and the floor of the warning, to be changed here.
    fn limit_row(&self, cx: &mut Context<Self>) -> Div {
        let limit = self.terminals.command_limit;
        let change = |id: &'static str, label: &'static str, to: Limit| {
            small_button(id, label.into(), true).on_click(
                cx.listener(move |v, _, _, cx| v.ask_commands(CommandAction::Limit(to), cx)),
            )
        };
        let margin = |margin: u32| Limit { margin, ..limit };
        let floor = |floor: Duration| Limit { floor, ..limit };
        let (percent, seconds) = (limit.margin, limit.floor.as_secs());
        let line = |text: String, less, more| {
            row()
                .gap(zpx(6.))
                .child(div().flex_1().child(text))
                .child(less)
                .child(more)
        };
        div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .px(zpx(14.))
            .pt(zpx(8.))
            .pb(zpx(2.))
            .text_size(zpx(11.))
            .text_color(rgb(ink::muted()))
            .child(tr(
                "Avisa, sin cortar, cuando algo pasa su corrida exitosa más larga.",
                "Warns, without stopping, once one passes its longest successful run.",
            ))
            .child(line(
                localize!("Margen: {percent}%", "Margin: {percent}%"),
                change(
                    "margin-less",
                    "−",
                    margin(limit.margin.saturating_sub(MARGIN_STEP)),
                ),
                change("margin-more", "+", margin(limit.margin + MARGIN_STEP)),
            ))
            .child(line(
                localize!("Mínimo: {seconds} s", "Floor: {seconds} s"),
                change(
                    "floor-less",
                    "−",
                    floor(limit.floor.saturating_sub(FLOOR_STEP)),
                ),
                change("floor-more", "+", floor(limit.floor + FLOOR_STEP)),
            ))
    }
}
