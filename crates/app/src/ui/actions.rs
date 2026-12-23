//! The run, check, test and lint buttons of the footer. A button with one way does it at
//! once; with more, or with a command that did not come with the app, it lists them first.
use std::path::{Path, PathBuf};

use super::settings::zpx;
use super::style::*;
use super::terminals::{footer_button, quoted};
use super::theme::ink;
use super::{Context, ReviewView, tr};
use gpui::{
    Anchor, Div, MouseDownEvent, SharedString, anchored, deferred, div, prelude::*, relative, rgb,
};
use pr00fview_core::domain::actions::{Action, ActionKind};
use pr00fview_core::domain::panel::Mode;

/// Where an action comes from: its extension and whether it ships with Pr00fview.
struct Source<'a> {
    id: &'a str,
    built_in: bool,
    actions: &'a [Action],
}

/// A command ready to be typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Offer {
    kind: ActionKind,
    label: String,
    /// The folder it runs in, below the workspace.
    pub(super) folder: PathBuf,
    pub(super) line: String,
    built_in: bool,
}

/// What `sources` offer for `file`. `package` gives the package of an extension holding it.
fn offers(
    sources: &[Source],
    file: &str,
    text: &str,
    cargo: &str,
    package: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<Offer> {
    let mut out = Vec::new();
    for source in sources {
        let found = package(source.id);
        for action in source.actions.iter().filter(|a| a.handles(file, text)) {
            if action.in_package && found.is_none() {
                continue;
            }
            let folder = found.clone().unwrap_or_default();
            let Some(inside) = Path::new(file)
                .strip_prefix(&folder)
                .ok()
                .and_then(Path::to_str)
            else {
                continue;
            };
            out.push(Offer {
                kind: action.kind,
                label: action.label.clone(),
                line: action.line(&quoted(inside), cargo),
                folder,
                built_in: source.built_in,
            });
        }
    }
    out
}

/// One line of a button's list.
#[derive(Clone)]
enum Way {
    Type(Offer),
    /// The tests in their panel, with their results.
    Panel,
    /// The installed linters, with their findings.
    Linters,
}

impl ReviewView {
    pub(super) fn offered(&self, cx: &gpui::App) -> Vec<Offer> {
        let (Some(root), Some(draft)) = (self.root.as_ref(), self.editor.as_ref()) else {
            return Vec::new();
        };
        let Some(file) = draft.path.strip_prefix(root).ok().and_then(Path::to_str) else {
            return Vec::new();
        };
        // A name with a line break would be typed as another command.
        if file.chars().any(char::is_control) {
            return Vec::new();
        }
        let external = &self.services.external;
        let built_in = external.actions.iter().map(|(id, actions)| Source {
            id,
            built_in: true,
            actions,
        });
        let installed = external.appearances.iter().map(|p| Source {
            id: &p.folder,
            built_in: false,
            actions: &p.actions,
        });
        let sources: Vec<Source> = built_in
            .chain(installed)
            .filter(|s| !s.actions.is_empty() && self.extension_mode(s.id) != Mode::Off)
            .collect();
        if sources.is_empty() {
            return Vec::new();
        }
        let cargo = match self.ext.settings.get("flint").map(|p| p.0) {
            Some(Mode::On) if root.join("flint").is_file() => {
                root.join("flint").to_str().map(quoted)
            }
            Some(Mode::On) => Some("flint".to_owned()),
            _ => Some("cargo".to_owned()),
        };
        let Some(cargo) = cargo else {
            return Vec::new();
        };
        let text = draft.editor.read(cx).text();
        offers(&sources, file, text, &cargo, |id| {
            let found = self.ext.detections.get(id)?;
            found
                .iter()
                .filter(|d| Path::new(file).starts_with(&d.root))
                .max_by_key(|d| d.root.components().count())
                .map(|d| d.root.clone())
        })
    }

    fn take_way(&mut self, way: Way, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.terminals.actions_menu = None;
        match way {
            Way::Type(offer) => {
                if let Some(root) = self.root.clone() {
                    let folder = root.join(offer.folder);
                    let then = super::trust::Then::Command {
                        folder: folder.clone(),
                        line: offer.line.clone(),
                    };
                    if self.trusted_for(then, cx) {
                        self.run_line(&folder, offer.line, window, cx);
                    }
                }
            }
            Way::Panel => self.run_file_tests(cx),
            Way::Linters => self.lint_open(cx),
        }
        cx.notify();
    }

    pub(super) fn action_buttons(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let offered = self.offered(cx);
        let lintable = self.editor.as_ref().is_some_and(|d| self.lintable(&d.path));
        let tested = self.file_tests().is_some();
        let kinds = [
            (
                ActionKind::Run,
                "footer-run",
                Icon::Play,
                tr("Ejecutar", "Run"),
                ink::green(),
            ),
            (
                ActionKind::Check,
                "footer-check",
                Icon::Search,
                tr("Chequear", "Check"),
                ink::blue(),
            ),
            (
                ActionKind::Test,
                "footer-test",
                Icon::Flask,
                "Tests",
                ink::blue(),
            ),
            (
                ActionKind::Lint,
                "footer-lint",
                Icon::Check,
                "Lint",
                ink::amber(),
            ),
        ];
        let buttons = kinds
            .into_iter()
            .filter_map(|(kind, id, mark, label, color)| {
                let mut ways = Vec::new();
                if kind == ActionKind::Test && tested {
                    ways.push(Way::Panel);
                }
                if kind == ActionKind::Lint && lintable {
                    ways.push(Way::Linters);
                }
                let typed = offered.iter().filter(|o| o.kind == kind);
                ways.extend(typed.cloned().map(Way::Type));
                let first = ways.first()?.clone();
                // A command from an installed extension is read before it is run.
                let direct = ways.len() == 1 && !matches!(&first, Way::Type(o) if !o.built_in);
                let open = self.terminals.actions_menu == Some(kind);
                let button = footer_button(id, mark, label, color)
                    .when(open, |el| el.track_scroll(&self.terminals.actions_button))
                    .when(!direct, |el| {
                        el.child(div().text_color(rgb(ink::muted())).child("▴"))
                    })
                    .on_click(cx.listener(move |v, _, w, cx| {
                        if direct {
                            return v.take_way(first.clone(), w, cx);
                        }
                        v.terminals.actions_menu = (!open).then_some(kind);
                        cx.notify();
                    }));
                let menu = open.then(|| self.ways_menu(ways, cx));
                Some(div().relative().flex_none().child(button).children(menu))
            });
        buttons.collect()
    }

    /// The list above a button, each command written out.
    fn ways_menu(&self, ways: Vec<Way>, cx: &mut Context<Self>) -> Div {
        let entries = ways.into_iter().enumerate().map(|(at, way)| {
            let (label, line) = match &way {
                Way::Type(offer) => (offer.label.clone(), Some(offer.line.clone())),
                Way::Panel => (tr("En el panel", "In the panel").to_owned(), None),
                Way::Linters => (
                    tr("Linters instalados", "Installed linters").to_owned(),
                    None,
                ),
            };
            div()
                .id(SharedString::from(format!("way-{at}")))
                .px(zpx(14.))
                .py(zpx(5.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(div().text_color(rgb(ink::white())).child(label))
                .children(line.map(|line| {
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(line)
                }))
                .on_click(cx.listener(move |v, _, w, cx| v.take_way(way.clone(), w, cx)))
        });
        let panel = menu_panel("footer-ways")
            .children(entries)
            .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, _, cx| {
                // The button opens and closes by itself.
                if !v.terminals.actions_button.bounds().contains(&e.position) {
                    v.terminals.actions_menu = None;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(kind: ActionKind, label: &str, command: &str, in_package: bool) -> Action {
        Action {
            kind,
            label: label.into(),
            command: command.into(),
            suffixes: vec![".rs".into()],
            contains: None,
            in_package,
        }
    }

    #[test]
    fn each_way_runs_in_its_package_with_the_file_named_from_there() {
        let actions = [
            action(ActionKind::Run, "Dev", "{cargo} run", true),
            action(ActionKind::Run, "Release", "{cargo} run --release", true),
            action(ActionKind::Check, "One", "rustc {file}", false),
        ];
        let sources = [Source {
            id: "rust-tests",
            built_in: true,
            actions: &actions,
        }];
        let inside = offers(&sources, "app/src/a b.rs", "", "cargo", |_| {
            Some("app".into())
        });
        let lines: Vec<_> = inside.iter().map(|o| o.line.as_str()).collect();
        assert_eq!(
            lines,
            ["cargo run", "cargo run --release", "rustc 'src/a b.rs'"]
        );
        assert!(inside.iter().all(|o| o.folder == Path::new("app")));
        let outside = offers(&sources, "a.rs", "", "cargo", |_| None);
        assert_eq!(outside.len(), 1);
    }
}
