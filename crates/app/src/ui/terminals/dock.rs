//! The terminal as a panel under the code, and the footer buttons that act on the open file.
use std::path::Path;

pub(in crate::ui) use crate::shell::quoted;

use gpui::{
    Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, Stateful, Window, div, prelude::*,
    rgb,
};
use pr00fview_core::{
    domain::{
        keys::KeyPress,
        panel::{Category, Identity, Relation},
        terminal::{Session, TabState},
    },
    ports::terminal::Command,
};

use super::super::{
    Activity, ReviewView, View, execution,
    settings::{zf, zpx},
    style::*,
    terminals::Link,
    theme::ink,
    tr,
};

/// Dragged shorter than this, the panel closes.
const CLOSES_BELOW: f32 = 60.;
const MIN_HEIGHT: f32 = 120.;

/// `command` after going to `folder`, and not run at all if that fails: one that joins
/// several is kept as one.
fn moved(folder: &Path, command: &str) -> String {
    let folder = quoted(&folder.to_string_lossy());
    match command.contains([';', '&', '|', '#']) {
        true => format!("cd {folder} && eval {}", quoted(command)),
        false => format!("cd {folder} && {command}"),
    }
}

/// A line for a shell.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::ui) struct Typed {
    pub line: String,
    /// The shell was there before, maybe with something written.
    pub reused: bool,
}

impl ReviewView {
    /// Shows the panel with the terminal chosen for it, or with a new one.
    pub(in crate::ui) fn open_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let created = self.choose_dock_tab(cx);
        self.terminal_asked();
        self.terminals.docked = true;
        if matches!(self.terminals.link, Link::Unavailable(_)) {
            self.terminals.command(Command::Connect);
        }
        window.focus(&self.terminals.focus, cx);
        self.sync_terminals();
        if created {
            self.start_agent(super::super::ai::default_agent());
        }
        cx.notify();
    }

    /// Keeps the chosen tab; without one, a new shell is listed and chosen. Says whether
    /// that made a session.
    pub(in crate::ui) fn choose_dock_tab(&mut self, cx: &mut Context<Self>) -> bool {
        let chosen = self.terminals.dock_tab;
        if chosen.is_some_and(|tab| self.terminals.sessions.tab(tab).is_some()) {
            return false;
        }
        let selected = self.terminals.selected;
        let mut created = false;
        let id = match selected.filter(|&id| self.terminals.sessions.get(id).is_some()) {
            Some(id) => {
                if let Some(tab) = self.terminals.sessions.open_tab(id) {
                    self.launch(id, tab);
                }
                id
            }
            None => {
                created = true;
                let starter = super::super::ai::default_agent();
                self.create_terminal(&self.new_session_folder(), starter, None, cx)
            }
        };
        self.terminals.selected = Some(id);
        let session = self.terminals.sessions.get(id);
        self.terminals.dock_tab = session.map(|s| s.active_tab().id);
        created
    }

    pub(in crate::ui) fn close_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.terminals.docked) {
            window.focus(&self.focus, cx);
            self.sync_terminals();
            self.recheck_disk(cx);
            cx.notify();
        }
    }

    fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminals.docked {
            self.close_dock(window, cx);
        } else {
            self.open_dock(window, cx);
        }
    }

    /// Puts `tab` in the panel; pressed on the one already chosen, leaves none chosen.
    pub(in crate::ui) fn toggle_dock_tab(
        &mut self,
        tab: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminals.dock_tab == Some(tab) {
            self.terminals.dock_tab = None;
            self.close_dock(window, cx);
            cx.notify();
        } else {
            self.terminals.dock_tab = Some(tab);
            self.open_dock(window, cx);
        }
    }

    /// The strip over a border that is dragged to open the panel or give it another height.
    pub(in crate::ui) fn dock_grip(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(zpx(6.))
            .cursor(gpui::CursorStyle::ResizeUpDown)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &MouseDownEvent, _, cx| {
                    let height = if v.terminals.docked {
                        v.terminals.dock_height
                    } else {
                        0.
                    };
                    v.terminals.dock_grab = Some((f32::from(e.position.y), height));
                    cx.stop_propagation();
                }),
            )
    }

    pub(in crate::ui) fn drag_dock(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((from, start)) = self.terminals.dock_grab else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.terminals.dock_grab = None;
            return;
        }
        let height = start + from - f32::from(event.position.y);
        if height < zf(CLOSES_BELOW) {
            self.close_dock(window, cx);
            return;
        }
        let most = f32::from(window.viewport_size().height) - zf(200.);
        self.terminals.dock_height = height.clamp(zf(MIN_HEIGHT), most.max(zf(MIN_HEIGHT)));
        if !self.terminals.docked {
            self.open_dock(window, cx);
        }
        cx.notify();
    }

    /// A shell for `command`, as a tab of the project's one workspace for commands, which is
    /// listed the first time: one of its tabs that waits for a command or, when all are in
    /// use, a new one. Gives the tab and what has to be typed in it.
    pub(in crate::ui) fn command_tab(
        &mut self,
        folder: &Path,
        command: &str,
        cx: &mut Context<Self>,
    ) -> Option<(u64, Typed)> {
        self.workspace_tab("run", folder, command, cx)
    }

    /// As `command_tab`, in the workspace kept for debuggers, which wait for what is typed.
    pub(in crate::ui) fn debug_tab(
        &mut self,
        folder: &Path,
        command: &str,
        cx: &mut Context<Self>,
    ) -> Option<(u64, Typed)> {
        self.workspace_tab("debug", folder, command, cx)
    }

    fn workspace_name(&self, root: &Path, purpose: &str) -> String {
        let project = root.file_name().unwrap_or(root.as_os_str());
        format!("{} · {purpose}", project.to_string_lossy())
    }

    /// Whether a debugger, or anything else, holds a tab of the project's debug workspace.
    pub(in crate::ui) fn debugging(&self) -> bool {
        let Some(root) = self.root.as_deref() else {
            return false;
        };
        let name = self.workspace_name(root, "debug");
        self.terminals.link == Link::Connected
            && self
                .terminals
                .sessions
                .all()
                .iter()
                .filter(|s| s.cwd == root && s.name == name)
                .flat_map(|s| &s.tabs)
                .any(|t| t.state == TabState::Live && !self.terminals.free.contains_key(&t.id))
    }

    fn workspace_tab(
        &mut self,
        purpose: &str,
        folder: &Path,
        command: &str,
        cx: &mut Context<Self>,
    ) -> Option<(u64, Typed)> {
        let root = self.root.clone().unwrap_or_else(|| folder.to_path_buf());
        let name = self.workspace_name(&root, purpose);
        // Found by what is stored of it, so it is still the one after a restart.
        let listed = self.terminals.sessions.all().iter();
        let listed = listed
            .filter(|s| s.cwd == root && s.name == name)
            .map(|s| (s.id, self.free_tab(s, folder, command)))
            .next();
        let (id, tab, typed) = match listed {
            Some((id, Some((tab, moves)))) => {
                self.terminals.sessions.select_tab(id, tab);
                // Not to be taken again before the service says that it waits.
                self.terminals.free.remove(&tab);
                let line = match moves {
                    true => moved(folder, command),
                    false => command.to_owned(),
                };
                (id, tab, Typed { line, reused: true })
            }
            listed => {
                let (id, tab) = match listed {
                    Some((id, _)) => (id, self.terminals.sessions.open_tab(id)?),
                    None => {
                        let id = self.list_terminal(&root, cx);
                        self.terminals.sessions.rename(id, &name);
                        (id, self.terminals.sessions.get(id)?.active_tab().id)
                    }
                };
                self.launch_in(tab, folder.to_path_buf(), None);
                let line = command.to_owned();
                (
                    id,
                    tab,
                    Typed {
                        line,
                        reused: false,
                    },
                )
            }
        };
        self.terminals.sessions.rename_tab(tab, command);
        self.terminals.selected = Some(id);
        self.terminals.dock_tab = Some(tab);
        Some((tab, typed))
    }

    /// The tab of `session` whose shell waits for a command, and whether it has to change its
    /// folder: rather the one that ran the same command, then one already in `folder`.
    fn free_tab(&self, session: &Session, folder: &Path, command: &str) -> Option<(u64, bool)> {
        if self.terminals.link != Link::Connected {
            return None;
        }
        let live = session.tabs.iter().filter(|t| t.state == TabState::Live);
        let free = live.filter_map(|t| Some((t.id, self.terminals.free.get(&t.id)? != folder)));
        // The shells of Windows do not share a way to change it and go on only if they could,
        // and a name with a line break would be typed as another command.
        let typed = !cfg!(windows) && !folder.to_string_lossy().chars().any(char::is_control);
        free.filter(|(_, moves)| typed || !*moves)
            .min_by_key(|(tab, moves)| (session.tab_name(*tab) != Some(command), *moves))
    }

    /// Types `command` in a shell where it can be read and stopped.
    pub(in crate::ui) fn run_line(
        &mut self,
        folder: &Path,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, typed)) = self.command_tab(folder, &command, cx) else {
            return;
        };
        self.open_dock(window, cx);
        self.type_line(typed);
    }

    pub(in crate::ui) fn type_line(&self, typed: Typed) {
        let press = |key: &str, control| {
            self.terminals.command(Command::Key(KeyPress {
                key: key.into(),
                control,
                ..KeyPress::default()
            }));
        };
        if typed.reused {
            // What was left half written is not part of the command.
            match cfg!(windows) {
                true => press("escape", false),
                false => {
                    press("e", true);
                    press("u", true);
                }
            }
        }
        self.terminals.command(Command::Paste(typed.line));
        press("enter", false);
    }

    /// Types `command` in a debug terminal, which takes the keyboard.
    pub(in crate::ui) fn debug_line(
        &mut self,
        folder: &Path,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, typed)) = self.debug_tab(folder, &command, cx) else {
            return;
        };
        self.open_dock(window, cx);
        self.type_line(typed);
    }

    /// The tests of the open file that can be run from here.
    pub(in crate::ui) fn file_tests(&self) -> Option<Identity> {
        self.gathered
            .declarations(Category::Tests)
            .iter()
            .filter(|d| d.relation == Relation::DeclaredHere)
            .map(|d| execution::file_identity(&d.identity))
            .find(|file| self.execution_allowed(Category::Tests, file))
    }

    pub(in crate::ui) fn run_file_tests(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.file_tests() else {
            return;
        };
        self.leave_terminal(cx);
        if self.view == View::Rust {
            self.view = View::Both;
        }
        self.choose_tab(Category::Tests, cx);
        self.request_execution(Category::Tests, &file, cx);
    }

    /// Verify, the file's own actions and the declared commands: each only where it can be
    /// done. Run, check, tests, lint and build are over the code.
    pub(in crate::ui) fn footer_actions(&self, cx: &mut Context<Self>) -> Div {
        let button = footer_button;
        // Offered where the project can be checked, whichever file is open: the check
        // runs over the whole project.
        let verifies =
            self.native_contracts_enabled() && self.root.is_some() && self.missing.is_none();
        let verifying = self.activity == Activity::Verifying;
        row()
            .flex_none()
            .gap(zpx(6.))
            .children(verifies.then(|| {
                let label = if verifying {
                    tr("Verificando…", "Verifying…")
                } else {
                    tr("Verificar", "Verify")
                };
                let turning = verifying.then(|| super::spinner("footer-verify-mark"));
                let button = button("footer-verify", Icon::Theorem, label, ink::blue())
                    .when(verifying, |el| el.border_color(rgb(ink::blue())))
                    .children(turning);
                button.on_click(cx.listener(|v, _, _, cx| {
                    // It acts on the review, so the code comes back on screen.
                    v.leave_terminal(cx);
                    v.start_verify(cx);
                }))
            }))
            .children(self.env_button(cx))
            .children(self.markdown_button(cx))
            .children(self.commands_button(cx))
    }
}

impl ReviewView {
    /// The square at the end of the footer that shows and hides the terminal panel.
    pub(in crate::ui) fn terminal_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        row()
            .id("footer-terminal")
            .flex_none()
            .size(zpx(26.))
            .justify_center()
            .rounded(zpx(4.))
            .border_1()
            .border_color(rgb(ink::line()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .active(|s| s.bg(rgb(ink::hover_strong())))
            .child(icon(Icon::Terminal, ink::muted()))
            .on_click(cx.listener(|v, _, w, cx| v.toggle_dock(w, cx)))
    }
}

/// A square button that shows its name on hover.
pub(in crate::ui) fn tool_button(
    id: &'static str,
    mark: Icon,
    label: &'static str,
    color: u32,
) -> Stateful<Div> {
    row()
        .id(id)
        .relative()
        .flex_none()
        .size(zpx(26.))
        .justify_center()
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(ink::line()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::selected())))
        .active(|s| s.bg(rgb(ink::hover_strong())))
        .tooltip(move |_, cx| cx.new(|_| Hint(label)).into())
        .child(icon(mark, color))
}

pub(in crate::ui) fn footer_button(
    id: &'static str,
    mark: Icon,
    label: impl Into<gpui::SharedString>,
    color: u32,
) -> Stateful<Div> {
    row()
        .id(id)
        .flex_none()
        .h(zpx(26.))
        .px(zpx(8.))
        .gap(zpx(6.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(ink::line()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::selected())))
        .active(|s| s.bg(rgb(ink::hover_strong())))
        .text_color(rgb(ink::text()))
        .child(icon(mark, color))
        .child(label.into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_name_stays_one_word_of_the_command() {
        assert_eq!(super::quoted("a b.blood"), "'a b.blood'");
        assert_eq!(super::quoted("x'; rm -rf ~ #"), r"'x'\''; rm -rf ~ #'");
    }

    #[test]
    fn a_command_of_several_runs_whole_in_its_folder_or_not_at_all() {
        let moved = |command| super::moved("/w/it's here".as_ref(), command);
        assert_eq!(moved("cargo run"), r"cd '/w/it'\''s here' && cargo run");
        for command in ["a; b", "a & b", "a || b", "a # b"] {
            let whole = format!(r"cd '/w/it'\''s here' && eval '{command}'");
            assert_eq!(moved(command), whole);
        }
    }
}
