//! The run, check, test and lint buttons of the footer. A button with one way does it at
//! once; with more, or with a command that did not come with the app, it lists them first.
use std::path::{Path, PathBuf};

use super::extensions::{FLINT, Programs};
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

/// Built-in test commands the panel runs itself, with a result on each test. The others,
/// such as watching or a release build, are typed into a terminal.
const IN_PANEL: [&str; 4] = [
    "{cargo} test",
    "bun test",
    "blood test {file}",
    "npx --no-install vitest run {file}",
];

/// Where an action comes from: its extension and whether it ships with Pr00fview.
struct Source<'a> {
    id: &'a str,
    built_in: bool,
    actions: &'a [Action],
    /// What `{cargo}` is in its commands: always Flint in Flint's own.
    cargo: &'a str,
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
    /// The panel does the same and shows the results.
    in_panel: bool,
}

/// Where a program runs for a file of `package`: there, or in the project's only program
/// when it is a library.
fn program_of<'a>(
    package: &Path,
    mut programs: impl Iterator<Item = &'a PathBuf> + Clone,
) -> Option<PathBuf> {
    if programs.clone().any(|p| p == package) {
        return Some(package.to_path_buf());
    }
    let only = programs.next()?;
    programs.next().is_none().then(|| only.clone())
}

/// Whether `text` is the entry of the Blood program in `package`. Blood runs a file named by
/// its path alone, without the rest of its package.
fn is_blood_entry(package: Option<&PathBuf>, text: &str, programs: &Programs) -> bool {
    let namespace = text.lines().find_map(|l| l.strip_prefix("namespace "));
    programs.blood.iter().any(|(root, entry)| {
        Some(root) == package && Some(entry.as_str()) == namespace.map(str::trim)
    })
}

/// What `sources` offer for `file`. `package` gives the package of an extension holding it,
/// and `programs` are the packages that can be run.
fn offers(
    sources: &[Source],
    file: &str,
    text: &str,
    programs: &Programs,
    package: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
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
            let line = action.line(&quoted(inside), source.cargo);
            let command = action.command.as_str();
            let folder = if action.in_package && command.starts_with("{cargo} run") {
                program_of(&folder, programs.cargo.iter())
            } else if action.in_package && command.starts_with("blood run") {
                program_of(&folder, programs.blood.iter().map(|(root, _)| root))
            } else if command.starts_with("blood run")
                && is_blood_entry(found.as_ref(), text, programs)
            {
                None
            } else {
                Some(folder)
            };
            let Some(folder) = folder else {
                continue;
            };
            let offer = Offer {
                kind: action.kind,
                label: action.label.clone(),
                line,
                folder,
                built_in: source.built_in,
                // The panel may run them with Cargo, which says nothing of Flint.
                in_panel: source.built_in
                    && source.id != FLINT
                    && IN_PANEL.contains(&action.command.as_str()),
            };
            // With Flint as the compiler, the Rust commands are already its own.
            let same = |o: &Offer| {
                (o.kind, &o.folder, &o.line) == (offer.kind, &offer.folder, &offer.line)
            };
            if source.id != FLINT || !out.iter().any(same) {
                out.push(offer);
            }
        }
    }
    out
}

/// One line of a button's list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Way {
    Type(Offer),
    /// Every listed test of the project, run by the panel.
    AllTests,
    /// The tests of the open file, run by the panel.
    FileTests,
    /// The installed linters, with their findings.
    Linters,
}

/// The ways to test: the panel's own, then the commands it does not replace. With no test
/// listed the panel has nothing to run, so every command stays.
fn test_ways(tested: bool, listed: bool, typed: impl Iterator<Item = Offer>) -> Vec<Way> {
    let all = listed.then_some(Way::AllTests);
    let file = tested.then_some(Way::FileTests);
    let typed = typed.filter(|o| !(listed && o.in_panel)).map(Way::Type);
    all.into_iter().chain(file).chain(typed).collect()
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
        // Its path is typed as it reads; one that cannot be is not offered.
        let local = root.join(FLINT);
        let flint = match local.is_file() {
            true => local.to_str().map(quoted),
            false => Some(FLINT.to_owned()),
        };
        let compiler = match self.ext.settings.get(FLINT).map(|p| p.0) {
            Some(Mode::On) => flint.clone(),
            _ => Some("cargo".to_owned()),
        };
        let Some(compiler) = compiler else {
            return Vec::new();
        };
        let external = &self.services.external;
        let built_in = external.actions.iter().filter_map(|(id, actions)| {
            Some(Source {
                id,
                built_in: true,
                actions,
                cargo: match id.as_str() {
                    FLINT => flint.as_deref()?,
                    _ => &compiler,
                },
            })
        });
        let installed = external.appearances.iter().map(|p| Source {
            id: &p.folder,
            built_in: false,
            actions: &p.actions,
            cargo: &compiler,
        });
        let sources: Vec<Source> = built_in
            .chain(installed)
            .filter(|s| {
                // Flint's mode only says which compiler takes Cargo's place.
                let on = match s.id {
                    FLINT => self.active(FLINT),
                    id => self.extension_mode(id) != Mode::Off,
                };
                on && !s.actions.is_empty()
            })
            .collect();
        if sources.is_empty() {
            return Vec::new();
        }
        let text = draft.editor.read(cx).text();
        offers(&sources, file, text, &self.ext.programs, |id| {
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
            Way::AllTests => self.run_all_tests(cx),
            Way::FileTests => self.run_file_tests(cx),
            Way::Linters => self.lint_open(cx),
        }
        cx.notify();
    }

    pub(super) fn action_buttons(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let offered = self.offered(cx);
        let lintable = self.editor.as_ref().is_some_and(|d| self.lintable(&d.path));
        let tested = self.file_tests().is_some();
        let listed = !self.runnable_tests().is_empty();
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
                let typed = offered.iter().filter(|o| o.kind == kind).cloned();
                let ways = match kind {
                    ActionKind::Test => test_ways(tested, listed, typed),
                    ActionKind::Lint if lintable => std::iter::once(Way::Linters)
                        .chain(typed.map(Way::Type))
                        .collect(),
                    _ => typed.map(Way::Type).collect(),
                };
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
                Way::AllTests => (tr("Todos los tests", "All tests").to_owned(), None),
                Way::FileTests => (tr("Este archivo", "This file").to_owned(), None),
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

    fn cargo(programs: &[&str]) -> Programs {
        Programs {
            cargo: programs.iter().map(PathBuf::from).collect(),
            ..Programs::default()
        }
    }

    #[test]
    fn a_blood_package_runs_its_entry_and_a_loose_file_runs_itself() {
        let run = |label, command, in_package: bool| Action {
            suffixes: vec![".blood".into()],
            contains: (!in_package).then(|| "fn main(".into()),
            ..action(ActionKind::Run, label, command, in_package)
        };
        let actions = [
            run("Dev", "blood run", true),
            run("This file", "blood run {file}", false),
        ];
        let sources = [Source {
            id: "blood-tests",
            built_in: true,
            actions: &actions,
            cargo: "cargo",
        }];
        let programs = Programs {
            blood: vec![("app".into(), "sandbox".into())],
            ..cargo(&["other"])
        };
        let shown = |file: &str, text: &str, package: Option<&str>| -> Vec<(String, PathBuf)> {
            let found = offers(&sources, file, text, &programs, |_| {
                package.map(PathBuf::from)
            });
            found.into_iter().map(|o| (o.line, o.folder)).collect()
        };
        let entry = ("blood run".to_owned(), PathBuf::from("app"));
        let only = std::slice::from_ref(&entry);
        let main = "namespace sandbox\n\npub fn main() {}\n";
        // By its path, the entry would not find the rest of its package.
        assert_eq!(shown("app/main.blood", main, Some("app")), only);
        assert_eq!(shown("app/sim.blood", "", Some("app")), only);
        assert_eq!(shown("lib/a.blood", "", Some("lib")), only);
        let tool = "namespace sandbox.tool\n\npub fn main() {}\n";
        assert_eq!(
            shown("app/tool.blood", tool, Some("app")),
            [
                entry.clone(),
                ("blood run 'tool.blood'".into(), "app".into())
            ]
        );
        assert_eq!(
            shown("a.blood", "fn main() {}", None),
            [("blood run 'a.blood'".into(), "".into())]
        );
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
            cargo: "cargo",
        }];
        let inside = offers(&sources, "app/src/a b.rs", "", &cargo(&["app"]), |_| {
            Some("app".into())
        });
        let lines: Vec<_> = inside.iter().map(|o| o.line.as_str()).collect();
        assert_eq!(
            lines,
            ["cargo run", "cargo run --release", "rustc 'src/a b.rs'"]
        );
        assert!(inside.iter().all(|o| o.folder == Path::new("app")));
        let outside = offers(&sources, "a.rs", "", &cargo(&[]), |_| None);
        assert_eq!(outside.len(), 1);
    }

    #[test]
    fn a_library_runs_the_only_program_of_the_project_or_nothing() {
        let actions = [
            action(ActionKind::Run, "Dev", "{cargo} run", true),
            action(ActionKind::Test, "All tests", "{cargo} test", true),
        ];
        let sources = [Source {
            id: "rust-tests",
            built_in: true,
            actions: &actions,
            cargo: "cargo",
        }];
        let shown = |programs: &[&str]| -> Vec<(String, PathBuf)> {
            let found = offers(&sources, "lib/src/a.rs", "", &cargo(programs), |_| {
                Some("lib".into())
            });
            found.into_iter().map(|o| (o.line, o.folder)).collect()
        };
        let run = |folder: &str| ("cargo run".to_owned(), PathBuf::from(folder));
        let test = ("cargo test".to_owned(), PathBuf::from("lib"));
        assert_eq!(shown(&["app"]), [run("app"), test.clone()]);
        assert_eq!(shown(&["app", "lib"]), [run("lib"), test.clone()]);
        // Which of several is meant cannot be told.
        assert_eq!(shown(&["app", "tool"]), shown(&[]));
        assert_eq!(shown(&[]), [test]);
    }

    #[test]
    fn flint_offers_its_own_commands_beside_cargos_and_never_twice() {
        let command = |label| [action(ActionKind::Test, label, "{cargo} test", true)];
        let (rust, flint) = (command("All tests"), command("Flint, all tests"));
        let shown = |compiler: &str| {
            let source = |id, actions, cargo| Source {
                id,
                built_in: true,
                actions,
                cargo,
            };
            let sources = [
                source("rust-tests", &rust, compiler),
                source(FLINT, &flint, "flint"),
            ];
            let found = offers(&sources, "a.rs", "", &cargo(&[]), |_| Some("".into()));
            found
                .into_iter()
                .map(|o| (o.line, o.in_panel))
                .collect::<Vec<_>>()
        };
        // A run of the panel with Cargo does not stand for Flint's.
        assert_eq!(
            shown("cargo"),
            [("cargo test".into(), true), ("flint test".into(), false)]
        );
        assert_eq!(shown("flint"), [("flint test".into(), true)]);
    }

    #[test]
    fn the_panel_takes_the_place_of_the_plain_test_command() {
        let actions = [
            action(ActionKind::Test, "All tests", "{cargo} test", true),
            action(ActionKind::Test, "Release", "{cargo} test --release", true),
        ];
        let typed = |built_in| {
            let sources = [Source {
                id: "rust-tests",
                built_in,
                actions: &actions,
                cargo: "cargo",
            }];
            offers(&sources, "a.rs", "", &cargo(&[]), |_| Some("".into()))
        };
        let [plain, release] = <[Offer; 2]>::try_from(typed(true)).unwrap();
        let both = || vec![plain.clone(), release.clone()].into_iter();
        assert_eq!(
            test_ways(true, true, both()),
            [Way::AllTests, Way::FileTests, Way::Type(release.clone())]
        );
        // Nothing listed: the command is the only way left.
        assert_eq!(
            test_ways(false, false, both()),
            [Way::Type(plain.clone()), Way::Type(release.clone())]
        );
        // A command of an installed extension is never replaced.
        assert_eq!(test_ways(false, true, typed(false).into_iter()).len(), 3);
    }

    #[test]
    fn the_commands_the_panel_replaces_are_the_built_in_ones() {
        macro_rules! native {
            ($id:literal) => {
                include_str!(concat!(
                    "../../../../extensions/native/",
                    $id,
                    "/actions.json"
                ))
            };
        }
        let manifests = [
            native!("rust-tests"),
            native!("bun"),
            native!("blood-tests"),
            native!("vitest"),
        ]
        .concat();
        for command in IN_PANEL {
            assert!(manifests.contains(&format!("\"{command}\"")), "{command}");
        }
    }
}
