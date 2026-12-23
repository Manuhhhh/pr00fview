//! The terminal as a panel under the code, and the footer buttons that act on the open file.
use std::path::{Path, PathBuf};

use gpui::{
    Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, Window, div, prelude::*, rgb,
};
use pr00fview_core::{
    domain::{
        keys::KeyPress,
        panel::{Category, Identity, Mode, Relation},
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

/// `text` as one word of a shell command.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

impl ReviewView {
    /// Shows the panel with the terminal chosen for it, or with a new one.
    pub(in crate::ui) fn open_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_dock_tab(cx);
        self.terminals.docked = true;
        if matches!(self.terminals.link, Link::Unavailable(_)) {
            self.terminals.command(Command::Connect);
        }
        window.focus(&self.terminals.focus, cx);
        self.sync_terminals();
        cx.notify();
    }

    /// Keeps the chosen tab; without one, a new shell is listed and chosen.
    pub(in crate::ui) fn choose_dock_tab(&mut self, cx: &mut Context<Self>) {
        let chosen = self.terminals.dock_tab;
        if chosen.is_some_and(|tab| self.terminals.sessions.tab(tab).is_some()) {
            return;
        }
        let selected = self.terminals.selected;
        let id = match selected.filter(|&id| self.terminals.sessions.get(id).is_some()) {
            Some(id) => {
                if let Some(tab) = self.terminals.sessions.open_tab(id) {
                    self.launch(id, tab);
                }
                id
            }
            None => self.create_terminal(&self.new_session_folder(), cx),
        };
        self.terminals.selected = Some(id);
        let session = self.terminals.sessions.get(id);
        self.terminals.dock_tab = session.map(|s| s.active_tab().id);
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

    /// The command that runs the open file, and the folder it is run in. Only for a language
    /// whose extension is on.
    fn run_command(&self, cx: &gpui::App) -> Option<(PathBuf, String)> {
        let root = self.root.as_ref()?;
        let draft = self.editor.as_ref()?;
        let file = draft.path.strip_prefix(root).ok()?;
        let name = file.to_str()?;
        // A name with a line break would be typed as another command.
        if name.chars().any(char::is_control) {
            return None;
        }
        let on = |id: &str| self.extension_mode(id) != Mode::Off;
        let package = |id: &str| {
            let (_, found) = self.gathered.detections.iter().find(|(p, _)| p == id)?;
            found
                .iter()
                .filter(|d| file.starts_with(&d.root))
                .max_by_key(|d| d.root.components().count())
                .filter(|_| on(id))
                .map(|d| d.root.clone())
        };
        let inside = |package: &Path| file.strip_prefix(package).ok()?.to_str().map(quoted);
        match file.extension()?.to_str()? {
            "rs" => {
                let package = package("rust-tests")?;
                let tool = match self.ext.settings.get("flint").map(|p| p.0) {
                    Some(Mode::On) if root.join("flint").is_file() => {
                        quoted(root.join("flint").to_str()?)
                    }
                    Some(Mode::On) => "flint".to_owned(),
                    _ => "cargo".to_owned(),
                };
                Some((root.join(package), format!("{tool} run")))
            }
            "blood" if draft.editor.read(cx).text().contains("fn main(") => {
                let package = package("blood-tests").unwrap_or_default();
                let file = inside(&package)?;
                on("blood-tests").then(|| (root.join(package), format!("blood run {file}")))
            }
            "ts" | "tsx" => {
                let package = package("bun")?;
                let file = inside(&package)?;
                Some((root.join(package), format!("bun run {file}")))
            }
            _ => None,
        }
    }

    /// Types the run command in a shell of its own, where it can be read and stopped.
    fn run_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((folder, command)) = self.run_command(cx) else {
            return;
        };
        let id = self.create_terminal(&folder, cx);
        self.terminals.selected = Some(id);
        let session = self.terminals.sessions.get(id);
        self.terminals.dock_tab = session.map(|s| s.active_tab().id);
        self.open_dock(window, cx);
        self.terminals.command(Command::Paste(command));
        self.terminals.command(Command::Key(KeyPress {
            key: "enter".into(),
            text: None,
            control: false,
            alt: false,
            shift: false,
            platform: false,
        }));
    }

    /// The tests of the open file that can be run from here.
    fn file_tests(&self) -> Option<Identity> {
        self.gathered
            .declarations(Category::Tests)
            .iter()
            .filter(|d| d.relation == Relation::DeclaredHere)
            .map(|d| execution::file_identity(&d.identity))
            .find(|file| self.execution_allowed(Category::Tests, file))
    }

    fn run_file_tests(&mut self, cx: &mut Context<Self>) {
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

    /// Verify, run, test, lint and terminal: each only where something installed can do it.
    pub(in crate::ui) fn footer_actions(&self, cx: &mut Context<Self>) -> Div {
        let lintable = self.editor.as_ref().is_some_and(|d| self.lintable(&d.path));
        let button = |id: &'static str, mark: Icon, label: &'static str, color: u32| {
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
                .text_color(rgb(ink::text()))
                .child(icon(mark, color))
                .child(label)
        };
        // Offered where the contracts extension can check this project.
        let verifies = self.contracts_shown() && self.root.is_some() && self.missing.is_none();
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
                button("footer-verify", Icon::Theorem, label, ink::blue()).on_click(cx.listener(
                    |v, _, _, cx| {
                        // It acts on the review, so the code comes back on screen.
                        v.leave_terminal(cx);
                        v.start_verify(cx);
                    },
                ))
            }))
            .children(self.run_command(cx).map(|_| {
                button(
                    "footer-run",
                    Icon::Play,
                    tr("Ejecutar", "Run"),
                    ink::green(),
                )
                .on_click(cx.listener(|v, _, w, cx| v.run_file(w, cx)))
            }))
            .children(self.file_tests().map(|_| {
                button("footer-test", Icon::Flask, "Tests", ink::blue())
                    .on_click(cx.listener(|v, _, _, cx| v.run_file_tests(cx)))
            }))
            .children(lintable.then(|| {
                button("footer-lint", Icon::Check, "Lint", ink::amber())
                    .on_click(cx.listener(|v, _, _, cx| v.lint_open(cx)))
            }))
            .child(
                button("footer-terminal", Icon::Terminal, "Terminal", ink::muted())
                    .on_click(cx.listener(|v, _, w, cx| v.toggle_dock(w, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_name_stays_one_word_of_the_command() {
        assert_eq!(super::quoted("a b.blood"), "'a b.blood'");
        assert_eq!(super::quoted("x'; rm -rf ~ #"), r"'x'\''; rm -rf ~ #'");
    }
}
