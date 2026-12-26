//! The commands agents declared: the footer button that lists them with what each does, and
//! the only place where one is approved. What is shown here is what an agent wrote, so each
//! command is written out whole before the user says yes to it.
use std::path::PathBuf;
use std::time::Duration;

use super::settings::zpx;
use super::style::*;
use super::terminals::footer_button;
use super::theme::ink;
use super::{Context, ReviewView, localize, tr};
use gpui::{
    Anchor, Div, MouseDownEvent, SharedString, anchored, deferred, div, prelude::*, relative, rgb,
};
use pr00fview_core::domain::agent::AiFeature;
use pr00fview_core::domain::commands::{Declaration, Kind, Limit, Outcome};
use pr00fview_core::ports::terminal::{Command, CommandAction, CommandEntry};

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
            declared.approved && declared.folder == *root && Kind::of(&declared.label) == kind
        })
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
        self.terminals.commands_open = true;
        self.ask_commands(CommandAction::Run { folder, label }, cx);
    }

    /// Shown once something was declared. With the feature off it stays only while something
    /// runs, so that it can be stopped.
    pub(super) fn commands_button(&self, cx: &mut Context<Self>) -> Option<Div> {
        let entries = &self.terminals.commands;
        let on = super::ai::enabled(AiFeature::Commands);
        let running = entries.iter().filter(|e| e.run.is_some()).count();
        if entries.is_empty() || (!on && running == 0) {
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
        .when(running > 0, |el| {
            let color = if hung { ink::amber() } else { ink::blue() };
            el.child(note(
                localize!("{running} en curso", "{running} running"),
                color,
            ))
        })
        .when(waiting > 0, |el| {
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
        let run = (on && declared.approved && !busy).then(|| {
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
