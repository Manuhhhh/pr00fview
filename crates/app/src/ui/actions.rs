//! The run, check, test, lint, build and debug buttons of the footer. They act on the whole workspace,
//! whatever file is open; what can be done with that file alone is listed after it. A button
//! with one way does it at once; with more, with a command that did not come with the app or
//! with one for the file only, it lists them first.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::commands::{Mark, mark_view};
use super::editor::{Editor, TextChanged};
use super::extensions::{FLINT, Programs};
use super::settings::{
    HIDDEN_COMMANDS, PINNED_COMMANDS, command_hidden, command_pinned, toggle_hidden_command,
    toggle_pinned_command, zpx,
};
use super::style::*;
use super::terminals::{quoted, tool_button};
use super::theme::ink;
use super::workspaces::ProjectPath;
use super::{Context, ReviewView, tr};
use gpui::{Anchor, Div, MouseButton, MouseDownEvent, SharedString, div, prelude::*, rgb};
use gpui::{Entity, FocusHandle, Focusable, Window};
use pr00fview_core::domain::actions::{Action, ActionKind};
use pr00fview_core::domain::activation::data_id;
use pr00fview_core::domain::commands::Kind;
use pr00fview_core::domain::panel::Mode;

/// Built-in test commands the panel runs itself, with a result on each test. The others,
/// such as watching or a release build, are typed into a terminal.
const IN_PANEL: [&str; 5] = [
    "{cargo} test",
    "bun test",
    "blood test",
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
    /// It is for the open file, not for the workspace.
    of_file: bool,
    /// What it is hidden by: its extension, its folder and what that declares, which stays
    /// the same whatever file is open or compiler is chosen.
    key: String,
}

/// The packages `action` runs a program of, if that is what it does.
fn runnable(action: &Action, programs: &Programs) -> Option<Vec<PathBuf>> {
    let runs = |start| action.in_package && action.command.starts_with(start);
    if runs("{cargo} run") {
        Some(programs.cargo.clone())
    } else if runs("blood run") {
        Some(
            programs
                .blood
                .iter()
                .map(|(root, _)| root.clone())
                .collect(),
        )
    } else {
        None
    }
}

/// Adds what `action` types in `folder`, once: two extensions of one toolchain offer the same,
/// and with Flint as the compiler the Rust commands are already its own.
fn offer(out: &mut Vec<Offer>, source: &Source, action: &Action, folder: PathBuf, file: &str) {
    let folder_name = folder.display().to_string();
    let offer = Offer {
        kind: action.kind,
        label: action.label.clone(),
        line: action.line(&quoted(file), source.cargo),
        folder,
        built_in: source.built_in,
        // The panel may run them with Cargo, which says nothing of Flint.
        in_panel: source.built_in
            && source.id != FLINT
            && IN_PANEL.contains(&action.command.as_str()),
        of_file: action.needs_file(),
        key: format!("{}\t{}\t{}", source.id, folder_name, action.command),
    };
    let same = |o: &Offer| (o.kind, &o.folder, &o.line) == (offer.kind, &offer.folder, &offer.line);
    if !out.iter().any(same) {
        out.push(offer);
    }
}

/// What `sources` offer for the project, whichever file is open: each of its programs, and each of its `folders` for the rest. An extension without any
/// known runs in the project's own folder, when a file of its kind is there.
fn project_offers(
    sources: &[Source],
    programs: &Programs,
    folders: &HashMap<String, Vec<PathBuf>>,
    suffixes: &HashSet<String>,
) -> Vec<Offer> {
    let mut out = Vec::new();
    for source in sources {
        for action in source.actions.iter().filter(|a| !a.needs_file()) {
            let present = action.suffixes.iter().any(|s| suffixes.contains(s));
            let places = match (runnable(action, programs), folders.get(source.id)) {
                (Some(programs), _) => programs,
                (None, Some(folders)) => folders.clone(),
                (None, None) if present && !action.in_package => vec![PathBuf::new()],
                (None, None) => Vec::new(),
            };
            for folder in places {
                offer(&mut out, source, action, folder, "");
            }
        }
    }
    out
}

/// Whether `text` is the entry of the Blood program in `package`. Blood runs a file named by
/// its path alone, without the rest of its package.
fn is_blood_entry(package: Option<&PathBuf>, text: &str, programs: &Programs) -> bool {
    let namespace = text.lines().find_map(|l| l.strip_prefix("namespace "));
    programs.blood.iter().any(|(root, entry)| {
        Some(root) == package && Some(entry.as_str()) == namespace.map(str::trim)
    })
}

/// What `sources` offer for `file` alone. `package` gives the package of an extension
/// holding it.
fn file_offers(
    sources: &[Source],
    file: &str,
    text: &str,
    programs: &Programs,
    package: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    for source in sources {
        let found = package(source.id);
        let folder = found.clone().unwrap_or_default();
        let Some(inside) = Path::new(file)
            .strip_prefix(&folder)
            .ok()
            .and_then(Path::to_str)
        else {
            continue;
        };
        let entry = is_blood_entry(found.as_ref(), text, programs);
        let of_file = source.actions.iter().filter(|a| {
            a.needs_file()
                && !a.project
                && a.handles(file, text)
                && (found.is_some() || !a.in_package)
                && !(entry && a.command.starts_with("blood run"))
        });
        for action in of_file {
            offer(&mut out, source, action, folder.clone(), inside);
        }
    }
    out
}

pub(super) struct Menu {
    kind: Kind,
    search: Entity<Editor>,
    back: Option<FocusHandle>,
    expanded: bool,
}

/// One line of a button's list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Way {
    Type(Offer),
    /// Every listed test of the project, run by the panel.
    AllTests,
    /// The tests of the open file, run by the panel.
    FileTests,
    /// The installed linters over the open file, with their findings.
    Linters,
    /// What an agent declared and the user approved, run by the queue.
    Declared {
        folder: PathBuf,
        label: String,
        command: String,
    },
}

impl Way {
    fn description(&self, several: bool) -> (String, Option<String>) {
        match self {
            Way::Type(offer) => {
                let place = match offer.folder.to_str() {
                    Some("") | None => ".",
                    Some(folder) => folder,
                };
                let label = match offer.of_file {
                    true => file_label(&offer.label),
                    false => offer.label.clone(),
                };
                let label = match several {
                    true => format!("{label} · {place}"),
                    false => label,
                };
                (label, Some(offer.line.clone()))
            }
            Way::AllTests => (tr("Todos los tests", "All tests").to_owned(), None),
            Way::FileTests => (tr("Este archivo", "This file").to_owned(), None),
            Way::Linters => (
                file_label(tr("linters instalados", "installed linters")),
                None,
            ),
            Way::Declared { label, command, .. } => (
                format!("{label} · {}", tr("declarado", "declared")),
                Some(command.clone()),
            ),
        }
    }

    fn matches(&self, query: &str, several: bool) -> bool {
        if query.is_empty() {
            return true;
        }
        let (label, line) = self.description(several);
        let text = format!("{label} {}", line.unwrap_or_default()).to_lowercase();
        query.split_whitespace().all(|part| text.contains(part))
    }

    /// What it is pinned and hidden by.
    fn key(&self) -> String {
        match self {
            Way::Type(offer) => offer.key.clone(),
            Way::AllTests => "panel\tall-tests".into(),
            Way::FileTests => "panel\tfile-tests".into(),
            Way::Linters => "panel\tlinters".into(),
            Way::Declared { label, .. } => format!("declared\t{label}"),
        }
    }

    /// Whether it leaves the rest of the workspace out.
    fn of_file(&self) -> bool {
        match self {
            Way::Type(offer) => offer.of_file,
            Way::AllTests | Way::Declared { .. } => false,
            Way::FileTests | Way::Linters => true,
        }
    }

    /// Whether the button may do it with no list before: a command of an installed extension
    /// is read first, and so is that the open file is all it covers.
    fn direct(&self) -> bool {
        !self.of_file() && !matches!(self, Way::Type(o) if !o.built_in)
    }
}

/// The name of a command for the open file, which says so once.
fn file_label(label: &str) -> String {
    let this = tr("Este archivo", "This file");
    let said = label.to_lowercase();
    match said.contains("this file") || said.contains("este archivo") {
        true => label.to_owned(),
        false => format!("{this} · {label}"),
    }
}

/// The ways to test: the panel's own, then the commands it does not replace. With no test
/// listed the panel has nothing to run, so every command stays.
fn test_ways(tested: bool, listed: bool, typed: impl Iterator<Item = Offer>) -> Vec<Way> {
    let all = listed.then_some(Way::AllTests);
    let file = tested.then_some(Way::FileTests);
    let typed = typed.filter(|o| !(listed && o.in_panel)).map(Way::Type);
    let (of_file, typed): (Vec<_>, Vec<_>) = typed.partition(Way::of_file);
    let whole = all.into_iter().chain(typed);
    whole.chain(file).chain(of_file).collect()
}

/// The ways of a button with the commands declared for its category, and what a click on it
/// does at once, if anything. Those that override go first, and the first takes the click.
fn with_declared(mut ways: Vec<Way>, declared: Vec<(Way, bool)>) -> (Vec<Way>, Option<Way>) {
    let (first, after): (Vec<_>, Vec<_>) = declared.into_iter().partition(|(_, over)| *over);
    let click = first.first().map(|(way, _)| way.clone());
    ways.splice(0..0, first.into_iter().map(|(way, _)| way));
    ways.extend(after.into_iter().map(|(way, _)| way));
    let direct = click.or_else(|| match ways.as_slice() {
        [only] if only.direct() => Some(only.clone()),
        _ => None,
    });
    (ways, direct)
}

fn searchable(visible: usize, hidden: usize) -> bool {
    visible + hidden > 7
}

/// A hidden override must never run from the main button.
fn group_ways(
    ways: Vec<Way>,
    declared: Vec<(Way, bool)>,
    hidden: impl Fn(&str) -> bool,
) -> (Vec<Way>, Vec<Way>, Option<Way>) {
    let (mut folded, visible): (Vec<_>, Vec<_>) = ways.into_iter().partition(|w| hidden(&w.key()));
    let (other, declared): (Vec<_>, Vec<_>) =
        declared.into_iter().partition(|(w, _)| hidden(&w.key()));
    folded.extend(other.into_iter().map(|(w, _)| w));
    let (visible, direct) = with_declared(visible, declared);
    (visible, folded, direct)
}

/// The pinned ways, then the others, each group in the order it had.
fn pinned_first(ways: Vec<Way>, pinned: impl Fn(&str) -> bool) -> Vec<Way> {
    let (mut first, after): (Vec<_>, Vec<_>) = ways.into_iter().partition(|w| pinned(&w.key()));
    first.extend(after);
    first
}

impl ReviewView {
    pub(super) fn offered(&self, cx: &gpui::App) -> Vec<Offer> {
        // Always those of the open project, whichever terminal is on screen.
        let Some(root) = &self.root else {
            return Vec::new();
        };
        // Its path is typed as it reads; one that cannot be is not offered.
        let local = root.join(FLINT);
        // The disk is asked only until this project has been gathered.
        let there = match &self.ext.local_flint {
            Some((at, there)) if *at == local => *there,
            _ => local.is_file(),
        };
        let flint = match there {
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
        let moved_by: Vec<String> = external
            .appearances
            .iter()
            .map(|p| data_id(&p.folder))
            .collect();
        let installed = external.appearances.iter().zip(&moved_by);
        let installed = installed.map(|(p, id)| Source {
            id,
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
        let open = self.editor.as_ref().and_then(|draft| {
            let file = draft.path.strip_prefix(root).ok()?.to_str()?;
            // A name with a line break would be typed as another command.
            let typed = !file.chars().any(char::is_control);
            typed.then(|| (file, draft.editor.read(cx).text()))
        });
        let ext = &self.ext;
        let mut offered = project_offers(&sources, &ext.programs, &ext.folders, &ext.suffixes);
        if let Some((file, text)) = open {
            offered.extend(file_offers(&sources, file, text, &ext.programs, |id| {
                let found = ext.detections.get(id)?;
                found
                    .iter()
                    .filter(|d| Path::new(file).starts_with(&d.root))
                    .max_by_key(|d| d.root.components().count())
                    .map(|d| d.root.clone())
            }));
        }
        offered
    }

    pub(super) fn close_actions_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.terminals.actions_menu.take() {
            if menu.search.focus_handle(cx).is_focused(window)
                && let Some(back) = menu.back
            {
                window.focus(&back, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn action_search_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.terminals
            .actions_menu
            .as_ref()
            .is_some_and(|menu| menu.search.focus_handle(cx).is_focused(window))
    }

    fn toggle_actions_menu(
        &mut self,
        kind: Kind,
        filter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .terminals
            .actions_menu
            .as_ref()
            .is_some_and(|m| m.kind == kind);
        self.close_actions_menu(window, cx);
        if open {
            return;
        }
        self.terminals.commands_open = false;
        let search = cx.new(Editor::search_input);
        cx.subscribe(&search, |v, input, _: &TextChanged, cx| {
            if let Some(menu) = &mut v.terminals.actions_menu
                && menu.search == input
            {
                menu.expanded = !input.read(cx).text().trim().is_empty();
                cx.notify();
            }
        })
        .detach();
        let back = window.focused(cx);
        if filter {
            window.focus(&search.focus_handle(cx), cx);
        }
        self.terminals.actions_menu = Some(Menu {
            kind,
            search,
            back,
            expanded: false,
        });
        cx.notify();
    }

    fn set_ways_hidden(&mut self, keys: &[String], hide: bool, cx: &mut Context<Self>) {
        if let Some(root) = self.root.as_deref() {
            if let Some(menu) = &mut self.terminals.actions_menu {
                menu.expanded = false;
            }
            let stored = super::settings::set_commands_hidden(root, keys, hide);
            self.persist(HIDDEN_COMMANDS, stored, cx);
        }
    }

    fn take_way(&mut self, way: Way, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.close_actions_menu(window, cx);
        match way {
            Way::Type(offer) => {
                if let Some(root) = self.root.clone() {
                    let folder = root.join(offer.folder);
                    let then = super::trust::Then::Command {
                        folder: folder.clone(),
                        line: offer.line.clone(),
                    };
                    if self.trusted_for(then, cx) {
                        match offer.kind {
                            ActionKind::Debug => self.debug_line(&folder, offer.line, window, cx),
                            _ => self.run_line(&folder, offer.line, window, cx),
                        }
                    }
                }
            }
            Way::AllTests => self.run_all_tests(cx),
            Way::FileTests => self.run_file_tests(cx),
            Way::Declared { folder, label, .. } => self.run_listed(folder, label, window, cx),
            Way::Linters => {
                // The findings are under the code, so it comes back on screen.
                self.leave_terminal(cx);
                self.lint_open(cx);
            }
        }
        cx.notify();
    }

    /// Hides a command of the open project from its button, or shows it again.
    pub(super) fn toggle_command(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(root) = &self.root {
            let stored = toggle_hidden_command(root, key);
            self.persist(HIDDEN_COMMANDS, stored, cx);
        }
    }

    /// Pins a command of the open project to the top of its button's list, or lets it go.
    pub(super) fn toggle_command_pin(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(root) = &self.root {
            let stored = toggle_pinned_command(root, key);
            self.persist(PINNED_COMMANDS, stored, cx);
        }
    }

    fn is_command_pinned(&self, key: &str) -> bool {
        self.root
            .as_deref()
            .is_some_and(|root| command_pinned(root, key))
    }

    /// Lint, Check, Tests, Build, Install, Debug and Run, as far as each can be done: the square buttons of
    /// the bar of open files.
    pub(super) fn action_buttons(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let offered = self.offered(cx);
        let lintable = self.editor.as_ref().is_some_and(|d| self.lintable(&d.path));
        let tested = self.file_tests().is_some();
        let listed = !self.runnable_tests().is_empty();
        // Left to right, so the most used ends at the right edge.
        let kinds = [
            (
                Kind::Lint,
                Some(ActionKind::Lint),
                "footer-lint",
                Icon::Check,
                "Lint",
                ink::amber(),
            ),
            (
                Kind::Check,
                Some(ActionKind::Check),
                "footer-check",
                Icon::Search,
                tr("Chequear", "Check"),
                ink::blue(),
            ),
            (
                Kind::Test,
                Some(ActionKind::Test),
                "footer-test",
                Icon::Flask,
                "Tests",
                ink::blue(),
            ),
            (
                Kind::Build,
                None,
                "footer-build",
                Icon::Extensions,
                tr("Compilar", "Build"),
                ink::amber(),
            ),
            (
                Kind::Install,
                None,
                "footer-install",
                Icon::Install,
                tr("Instalar", "Install"),
                ink::blue(),
            ),
            (
                Kind::Debug,
                Some(ActionKind::Debug),
                "footer-debug",
                Icon::Bug,
                tr("Depurar", "Debug"),
                ink::red(),
            ),
            (
                Kind::Run,
                Some(ActionKind::Run),
                "footer-run",
                Icon::Play,
                tr("Ejecutar", "Run"),
                ink::green(),
            ),
        ];
        kinds
            .into_iter()
            .filter_map(|(kind, of_extensions, id, mark, label, color)| {
                let of_kind = offered.iter().filter(|o| Some(o.kind) == of_extensions);
                let typed = of_kind.cloned();
                let ways = match kind {
                    Kind::Test => test_ways(tested, listed, typed),
                    Kind::Lint => {
                        let (of_file, whole): (Vec<_>, Vec<_>) = typed.partition(|o| o.of_file);
                        let whole = whole.into_iter().map(Way::Type);
                        whole
                            .chain(lintable.then_some(Way::Linters))
                            .chain(of_file.into_iter().map(Way::Type))
                            .collect()
                    }
                    _ => typed.map(Way::Type).collect(),
                };
                let declared = self.declared_for(kind).into_iter().map(|e| {
                    let way = Way::Declared {
                        folder: e.declaration.folder.clone(),
                        label: e.declaration.label.clone(),
                        command: e.declaration.command.clone(),
                    };
                    (way, e.declaration.overrides)
                });
                let (ways, hidden, direct) = group_ways(ways, declared.collect(), |key| {
                    self.root
                        .as_deref()
                        .is_some_and(|root| command_hidden(root, key))
                });
                // Only the order of the list changes: the click stays what it was.
                let ways = pinned_first(ways, |key| self.is_command_pinned(key));
                // With everything hidden the button stays, to show it again.
                if ways.is_empty() && hidden.is_empty() {
                    return None;
                }
                // A button that acts at once opens its list with the other button.
                // Each way can be pinned there.
                let menu = self
                    .terminals
                    .actions_menu
                    .as_ref()
                    .filter(|m| m.kind == kind);
                let open = menu.is_some();
                let listed = ways.len() > 1 || !hidden.is_empty();
                let filter = searchable(ways.len(), hidden.len());
                let toggle = move |v: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    v.toggle_actions_menu(kind, filter, window, cx);
                };
                let caret = || div().text_color(rgb(ink::muted())).child("▾");
                let split = direct.is_some() && listed;
                // What this kind of work is doing now, or how it just ended.
                let busy = match kind {
                    Kind::Lint => self.lint.report.as_ref().is_some_and(|r| r.running),
                    Kind::Test => self.tests_running(),
                    Kind::Debug => self.debugging(),
                    _ => false,
                };
                let state = busy.then_some(Mark::Running);
                let state = state.or_else(|| self.footer_mark(kind));
                let button = tool_button(id, mark, label, color)
                    .when_some(state, |el, state| {
                        let turning = SharedString::from(format!("{id}-mark"));
                        // Over the corner, so the button stays square.
                        el.border_color(rgb(state.color())).child(
                            mark_view(state, turning)
                                .absolute()
                                .right_0()
                                .bottom_0()
                                .text_size(zpx(9.))
                                .line_height(zpx(10.))
                                .bg(rgb(ink::panel())),
                        )
                    })
                    .when(open && !split, |el| {
                        el.track_scroll(&self.terminals.actions_button)
                    })
                    .on_click(cx.listener(move |v, _, w, cx| match &direct {
                        Some(way) => v.take_way(way.clone(), w, cx),
                        None => toggle(v, w, cx),
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |v, _, w, cx| toggle(v, w, cx)),
                    );
                // The click runs the declared command: what it replaces stays one click away.
                let more = split.then(|| {
                    div()
                        .id(SharedString::from(format!("{id}-more")))
                        .px(zpx(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::selected())))
                        .when(open, |el| el.track_scroll(&self.terminals.actions_button))
                        .child(caret())
                        .on_click(cx.listener(move |v, _, w, cx| toggle(v, w, cx)))
                });
                let menu = menu.map(|m| self.ways_menu(m, ways, hidden, cx));
                let buttons = row().child(button).children(more);
                Some(div().relative().flex_none().child(buttons).children(menu))
            })
            .collect()
    }

    /// The list above a button, each command written out.
    fn ways_menu(
        &self,
        menu: &Menu,
        mut ways: Vec<Way>,
        mut hidden: Vec<Way>,
        cx: &mut Context<Self>,
    ) -> Div {
        let folders: HashSet<&Path> = ways
            .iter()
            .chain(&hidden)
            .filter_map(|way| match way {
                Way::Type(offer) => Some(offer.folder.as_path()),
                _ => None,
            })
            .collect();
        // Which one is only said when there are several.
        let several = folders.len() > 1;
        let query = menu.search.read(cx).text().trim().to_lowercase();
        let search = (searchable(ways.len(), hidden.len()) || !query.is_empty()).then(|| {
            row()
                .flex_none()
                .gap(zpx(8.))
                .px(zpx(12.))
                .py(zpx(5.))
                .child(sized_icon(Icon::Search, ink::muted(), 0.8))
                .child(super::profiles_view::field(&menu.search).flex_1())
        });
        if !query.is_empty() {
            ways.retain(|w| w.matches(&query, several));
            hidden.retain(|w| w.matches(&query, several));
        }
        let empty = ways.is_empty() && hidden.is_empty();
        let expanded = menu.expanded && !hidden.is_empty();
        let all = |items: &[Way], hide: bool| {
            let keys: Vec<_> = items.iter().map(Way::key).collect();
            let (id, label) = if hide {
                ("hide-all-ways", tr("Ocultar todos", "Hide all"))
            } else {
                ("show-all-ways", tr("Mostrar todos", "Show all"))
            };
            small_button(id, label.into(), true).on_click(cx.listener(move |v, _, _, cx| {
                cx.stop_propagation();
                v.set_ways_hidden(&keys, hide, cx);
            }))
        };
        let hide_all = (ways.len() > 1 && query.is_empty()).then(|| all(&ways, true));
        let show_all =
            (expanded && hidden.len() > 1 && query.is_empty()).then(|| all(&hidden, false));
        let count = hidden.len();
        let visible = !ways.is_empty();
        let entries = ways.into_iter().enumerate().map(|(at, way)| {
            let (label, line) = way.description(several);
            let hide = {
                let key = way.key();
                let name = SharedString::from(format!("hide-way-{at}"));
                icon_button(name, Icon::EyeOff, ink::muted(), tr("Ocultar", "Hide")).on_click(
                    cx.listener(move |v, _, _, cx| {
                        cx.stop_propagation();
                        v.toggle_command(&key, cx);
                    }),
                )
            };
            let text = div()
                .flex_1()
                .min_w_0()
                .child(script_line("way-label", at, label).text_color(rgb(ink::white())))
                .children(line.map(|line| {
                    script_line("way-command", at, line)
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                }));
            let key = way.key();
            let (hint, color) = match self.is_command_pinned(&key) {
                true => (tr("Desfijar", "Unpin"), ink::amber()),
                false => (tr("Fijar", "Pin"), ink::muted()),
            };
            let name = SharedString::from(format!("pin-way-{at}"));
            let pin = icon_button(name, Icon::Pin, color, hint).on_click(cx.listener(
                move |v, _, _, cx| {
                    cx.stop_propagation();
                    v.toggle_command_pin(&key, cx);
                },
            ));
            row()
                .id(SharedString::from(format!("way-{at}")))
                .flex_none()
                .gap(zpx(10.))
                .px(zpx(14.))
                .py(zpx(5.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(text)
                .child(pin)
                .child(hide)
                .on_click(cx.listener(move |v, _, w, cx| v.take_way(way.clone(), w, cx)))
        });
        let shown_again = hidden.into_iter().enumerate().map(|(at, way)| {
            let name = SharedString::from(format!("show-way-{at}"));
            let key = way.key();
            let (label, line) = way.description(several);
            let show = icon_button(name, Icon::Eye, ink::muted(), tr("Mostrar", "Show"))
                .on_click(cx.listener(move |v, _, _, cx| v.toggle_command(&key, cx)));
            row()
                .flex_none()
                .gap(zpx(10.))
                .px(zpx(14.))
                .py(zpx(5.))
                .text_color(rgb(ink::muted()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(script_line("hidden-label", at, label))
                        .children(
                            line.map(|s| script_line("hidden-command", at, s).text_size(zpx(11.))),
                        ),
                )
                .child(show)
        });
        let heading = (count > 0).then(|| {
            let label = tr("Ocultos", "Hidden");
            let arrow = if expanded { Icon::Down } else { Icon::Right };
            row()
                .flex_none()
                .px(zpx(10.))
                .py(zpx(4.))
                .border_t_1()
                .border_color(rgb(ink::line()))
                .child(
                    row()
                        .id("hidden-ways")
                        .flex_1()
                        .py(zpx(4.))
                        .gap(zpx(6.))
                        .cursor_pointer()
                        .text_color(rgb(ink::muted()))
                        .hover(|s| s.text_color(rgb(ink::white())))
                        .child(sized_icon(arrow, ink::muted(), 0.8))
                        .child(format!("{label} ({count})"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            if let Some(menu) = &mut v.terminals.actions_menu {
                                menu.expanded = !menu.expanded;
                                cx.notify();
                            }
                        })),
                )
                .children(show_all)
        });
        let panel = menu_panel("footer-ways")
            .min_w(zpx(280.))
            .when(search.is_some(), |el| el.w(zpx(440.)))
            .max_w(zpx(480.).min(self.nav.look.window.width * 0.95))
            .max_h(zpx(420.).min(self.nav.look.window.height * 0.8))
            .when(search.is_some() || hide_all.is_some(), |el| {
                el.child(
                    row()
                        .flex_none()
                        .pr(zpx(10.))
                        .py(zpx(4.))
                        .child(div().flex_1().min_w_0().children(search))
                        .children(hide_all),
                )
            })
            .when(visible, |el| {
                el.child(
                    div()
                        .id("visible-ways")
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .children(entries),
                )
            })
            .when(empty, |el| {
                el.child(
                    div()
                        .px(zpx(14.))
                        .py(zpx(8.))
                        .text_color(rgb(ink::muted()))
                        .child(tr("Sin coincidencias", "No matching commands")),
                )
            })
            .children(heading)
            .when(expanded, |el| {
                el.child(
                    div()
                        .id("restorable-ways")
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .children(shown_again),
                )
            })
            .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, w, cx| {
                if !v.terminals.actions_button.bounds().contains(&e.position) {
                    v.close_actions_menu(w, cx);
                }
            }));
        // Under the button, towards the left: it sits at the right end of the top bar.
        popup(Anchor::TopRight, panel)
    }
}

fn script_preview(text: &str) -> String {
    let mut preview: String = text
        .chars()
        .take(60)
        .take_while(|c| !matches!(c, '\r' | '\n'))
        .collect();
    if preview.len() < text.len() {
        preview.push('…');
    }
    preview
}

fn script_line(id: &'static str, at: usize, text: String) -> gpui::Stateful<Div> {
    div()
        .id((id, at))
        .truncate()
        .child(script_preview(&text))
        .tooltip(move |_, cx| cx.new(|_| ProjectPath(text.clone())).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_preview_limits_long_and_multiline_text() {
        assert_eq!(script_preview("make install"), "make install");
        assert_eq!(script_preview("make\r\ninstall"), "make…");
        let limit = "á".repeat(60);
        assert_eq!(script_preview(&limit), limit);
        assert_eq!(script_preview(&format!("{limit}x")), format!("{limit}…"));
    }

    fn action(kind: ActionKind, label: &str, command: &str, in_package: bool) -> Action {
        Action {
            kind,
            label: label.into(),
            command: command.into(),
            suffixes: vec![".rs".into()],
            contains: None,
            in_package,
            project: false,
        }
    }

    fn cargo(programs: &[&str]) -> Programs {
        Programs {
            cargo: programs.iter().map(PathBuf::from).collect(),
            ..Programs::default()
        }
    }

    #[test]
    fn docker_builds_any_dockerfile_from_the_folder_of_the_project() {
        let actions = [Action {
            suffixes: vec!["Dockerfile".into()],
            ..action(ActionKind::Run, "Build", "docker build -f {file} .", false)
        }];
        let sources = [Source {
            id: "docker",
            built_in: true,
            actions: &actions,
            cargo: "cargo",
        }];
        let shown = |file: &str| -> Vec<(String, PathBuf)> {
            let found = file_offers(&sources, file, "FROM a\n", &Programs::default(), |_| None);
            found.into_iter().map(|o| (o.line, o.folder)).collect()
        };
        for file in ["Dockerfile", "api/Dockerfile.dev", "web.dockerfile"] {
            let line = format!("docker build -f {} .", quoted(file));
            assert_eq!(shown(file), [(line, PathBuf::new())]);
        }
        assert_eq!(shown("Dockerfile.dockerignore"), []);
    }

    #[test]
    fn a_blood_file_runs_itself_unless_it_is_the_entry_of_its_package() {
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
            let found = file_offers(&sources, file, text, &programs, |_| {
                package.map(PathBuf::from)
            });
            found.into_iter().map(|o| (o.line, o.folder)).collect()
        };
        let main = "namespace sandbox\n\npub fn main() {}\n";
        // By its path, the entry would not find the rest of its package.
        assert_eq!(shown("app/main.blood", main, Some("app")), []);
        assert_eq!(shown("app/sim.blood", "", Some("app")), []);
        let tool = "namespace sandbox.tool\n\npub fn main() {}\n";
        assert_eq!(
            shown("app/tool.blood", tool, Some("app")),
            [("blood run 'tool.blood'".into(), "app".into())]
        );
        assert_eq!(
            shown("a.blood", "fn main() {}", None),
            [("blood run 'a.blood'".into(), "".into())]
        );
    }

    #[test]
    fn whatever_file_is_open_the_programs_and_the_folders_of_the_project_are_offered() {
        let whole = |kind, command| Action {
            project: true,
            ..action(kind, "All", command, true)
        };
        let blood = [
            action(ActionKind::Run, "Dev", "blood run", true),
            action(ActionKind::Check, "File", "blood check {file}", false),
            whole(ActionKind::Check, "blood check"),
        ];
        let python = [action(ActionKind::Test, "All", "pytest", false)];
        let source = |id, actions| Source {
            id,
            built_in: true,
            actions,
            cargo: "cargo",
        };
        let sources = [source("blood-tests", &blood), source("python", &python)];
        let programs = Programs {
            blood: vec![("app".into(), "a".into()), ("tool".into(), "t".into())],
            ..Programs::default()
        };
        let folders = [("blood-tests".to_owned(), vec![PathBuf::new()])].into();
        let shown = |suffixes: &[&str]| -> Vec<(String, String)> {
            let suffixes = suffixes.iter().map(|s| (*s).to_owned()).collect();
            project_offers(&sources, &programs, &folders, &suffixes)
                .into_iter()
                .map(|o| (o.line, o.folder.to_str().unwrap().to_owned()))
                .collect()
        };
        let line = |line: &str, folder: &str| (line.to_owned(), folder.to_owned());
        let of_blood = [
            line("blood run", "app"),
            line("blood run", "tool"),
            line("blood check", ""),
        ];
        assert_eq!(shown(&[]), of_blood);
        // Nothing is known of the other's packages: a file of its kind is enough.
        assert_eq!(shown(&[".rs"])[..3], of_blood);
        assert_eq!(shown(&[".rs"])[3..], [line("pytest", "")]);
        // Those of the open file are only its own.
        let of_file = file_offers(&sources[..1], "app/a.rs", "", &programs, |_| {
            Some("app".into())
        });
        let of_file: Vec<_> = of_file.iter().map(|o| o.line.as_str()).collect();
        assert_eq!(of_file, ["blood check 'a.rs'"]);
    }

    #[test]
    fn what_is_for_the_file_runs_in_its_package_and_names_it_from_there() {
        let actions = [
            action(ActionKind::Run, "Dev", "{cargo} run", true),
            action(ActionKind::Check, "One", "rustc {file}", false),
            action(ActionKind::Check, "Inside", "tsc {file}", true),
        ];
        let sources = [Source {
            id: "rust-tests",
            built_in: true,
            actions: &actions,
            cargo: "cargo",
        }];
        let none = Programs::default();
        let inside = file_offers(&sources, "app/src/a b.rs", "", &none, |_| {
            Some("app".into())
        });
        let lines: Vec<_> = inside.iter().map(|o| o.line.as_str()).collect();
        assert_eq!(lines, ["rustc 'src/a b.rs'", "tsc 'src/a b.rs'"]);
        assert!(inside.iter().all(|o| o.folder == Path::new("app")));
        assert!(inside.iter().all(|o| o.of_file));
        let outside = file_offers(&sources, "a.rs", "", &none, |_| None);
        assert_eq!(outside.len(), 1);
        assert_eq!(
            file_label("One"),
            format!("{} · One", tr("Este archivo", "This file"))
        );
        assert_eq!(file_label("Vitest, this file"), "Vitest, this file");
    }

    #[test]
    fn a_button_does_at_once_only_what_covers_the_workspace() {
        let offer = |built_in, of_file| Offer {
            kind: ActionKind::Run,
            label: "Build".into(),
            folder: PathBuf::new(),
            line: "x".into(),
            built_in,
            in_panel: false,
            of_file,
            key: String::new(),
        };
        assert!(Way::Type(offer(true, false)).direct());
        assert!(Way::AllTests.direct());
        assert!(!Way::Type(offer(true, true)).direct());
        assert!(!Way::Type(offer(false, false)).direct());
        assert!(!Way::FileTests.direct() && !Way::Linters.direct());
        // The workspace comes first, then the file.
        let typed = [offer(true, true), offer(true, false)];
        assert_eq!(
            test_ways(true, true, typed.clone().into_iter()),
            [
                Way::AllTests,
                Way::Type(typed[1].clone()),
                Way::FileTests,
                Way::Type(typed[0].clone())
            ]
        );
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
            let root = || vec![PathBuf::new()];
            let folders = [("rust-tests".into(), root()), (FLINT.into(), root())].into();
            let found = project_offers(&sources, &cargo(&[]), &folders, &HashSet::new());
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
    fn two_extensions_with_the_same_command_offer_it_once_in_each_folder() {
        let of = |suffix: &str| Action {
            suffixes: vec![suffix.into()],
            ..action(ActionKind::Run, "Run", "dotnet run", false)
        };
        let (csharp, dotnet) = ([of(".cs")], [of(".fsproj")]);
        let source = |id, actions| Source {
            id,
            built_in: false,
            actions,
            cargo: "cargo",
        };
        let sources = [source("csharp", &csharp), source("dotnet", &dotnet)];
        let shown = |folders: &HashMap<String, Vec<PathBuf>>| -> Vec<PathBuf> {
            let suffixes = [".cs".to_owned(), ".fsproj".to_owned()].into();
            let found = project_offers(&sources, &cargo(&[]), folders, &suffixes);
            assert!(found.iter().all(|o| o.line == "dotnet run"));
            found.into_iter().map(|o| o.folder).collect()
        };
        assert_eq!(shown(&HashMap::new()), [PathBuf::new()]);
        // In another folder it is another command.
        let apart = [("dotnet".to_owned(), vec!["api".into()])].into();
        assert_eq!(shown(&apart), [PathBuf::new(), "api".into()]);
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
            let folders = [("rust-tests".to_owned(), vec![PathBuf::new()])].into();
            project_offers(&sources, &cargo(&[]), &folders, &HashSet::new())
        };
        let [plain, release] = <[Offer; 2]>::try_from(typed(true)).unwrap();
        let both = || vec![plain.clone(), release.clone()].into_iter();
        assert_eq!(
            test_ways(true, true, both()),
            [Way::AllTests, Way::Type(release.clone()), Way::FileTests]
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

    #[test]
    fn declared_commands_take_the_click_only_when_one_overrides_or_is_alone() {
        let declared = |label: &str| Way::Declared {
            folder: "/w".into(),
            label: label.into(),
            command: format!("make {label}"),
        };
        let extension = || vec![Way::AllTests];
        let (one, two) = (declared("unit"), declared("e2e"));
        assert_eq!(
            with_declared(extension(), vec![(one.clone(), true)]),
            (vec![one.clone(), Way::AllTests], Some(one.clone()))
        );
        assert_eq!(
            with_declared(extension(), vec![(one.clone(), false)]),
            (vec![Way::AllTests, one.clone()], None)
        );
        assert_eq!(
            with_declared(vec![], vec![(one.clone(), false)]),
            (vec![one.clone()], Some(one.clone()))
        );
        // Several of one category are all listed, the one that overrides first.
        assert_eq!(
            with_declared(extension(), vec![(one.clone(), false), (two.clone(), true)]),
            (
                vec![two.clone(), Way::AllTests, one.clone()],
                Some(two.clone())
            )
        );
        assert_eq!(
            with_declared(vec![], vec![(one.clone(), false), (two.clone(), false)]),
            (vec![one, two], None)
        );
        // Without one, a button does what it did.
        assert_eq!(
            with_declared(extension(), vec![]),
            (extension(), Some(Way::AllTests))
        );
        assert_eq!(
            with_declared(vec![Way::FileTests], vec![]),
            (vec![Way::FileTests], None)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn command_menu_opens_hidden_matches_and_resets_on_close() {
        gpui_platform::headless().run(|cx| {
            let open = cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| crate::ui::editor_regressions::plain_view(Path::new("demo"), "", cx))
            });
            cx.spawn(async move |cx| {
                let window = open.await.unwrap();
                window
                    .update(cx, |v, w, cx| {
                        v.toggle_actions_menu(Kind::Test, true, w, cx);
                        assert!(v.action_search_focused(w, cx));
                        let menu = v.terminals.actions_menu.as_ref().unwrap();
                        assert!(!menu.expanded);
                        menu.search
                            .update(cx, |input, cx| input.reset("cargo test", cx));
                    })
                    .unwrap();
                window
                    .update(cx, |v, w, cx| {
                        assert!(v.terminals.actions_menu.as_ref().unwrap().expanded);
                        v.close_actions_menu(w, cx);
                        v.toggle_actions_menu(Kind::Test, true, w, cx);
                        let menu = v.terminals.actions_menu.as_ref().unwrap();
                        assert!(menu.search.read(cx).text().is_empty());
                        assert!(!menu.expanded);
                    })
                    .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    #[test]
    fn command_menu_bulk_visibility_preserves_other_projects_and_pins() {
        use crate::ui::settings::{set_commands_hidden, set_hidden_commands};
        let project = Path::new("demo");
        let elsewhere = Path::new("other");
        let keys = [Way::AllTests.key(), "declared\ttest".into()];
        toggle_pinned_command(project, &keys[0]);
        set_commands_hidden(elsewhere, &keys, true);
        let stored = set_commands_hidden(project, &keys, true);
        set_hidden_commands(&stored);
        assert!(keys.iter().all(|key| command_hidden(project, key)));
        let stored = set_commands_hidden(project, &keys, false);
        set_hidden_commands(&stored);
        assert!(keys.iter().all(|key| !command_hidden(project, key)));
        assert!(keys.iter().all(|key| command_hidden(elsewhere, key)));
        assert!(command_pinned(project, &keys[0]));
        toggle_pinned_command(project, &keys[0]);
        set_commands_hidden(elsewhere, &keys, false);
    }

    #[test]
    fn command_menu_can_hide_every_way_including_an_override() {
        let declared = Way::Declared {
            folder: "project".into(),
            label: "CI".into(),
            command: "cargo test --release".into(),
        };
        let (visible, hidden, direct) = group_ways(
            vec![Way::AllTests, Way::FileTests, Way::Linters],
            vec![(declared.clone(), true)],
            |_| true,
        );
        assert!(visible.is_empty());
        assert_eq!(hidden.len(), 4);
        assert_eq!(direct, None);
        let (visible, hidden, direct) = group_ways(
            vec![Way::AllTests, Way::FileTests],
            vec![(declared.clone(), true)],
            |key| key == declared.key(),
        );
        assert_eq!(visible, [Way::AllTests, Way::FileTests]);
        assert_eq!(hidden, [declared]);
        assert_eq!(direct, None);
    }

    #[test]
    fn command_menu_filters_full_lines_and_hidden_labels() {
        let way = Way::Declared {
            folder: "project".into(),
            label: "CI".into(),
            command: format!("{}\ncargo test --release", "x".repeat(80)),
        };
        assert!(way.matches("ci", false));
        assert!(way.matches("cargo --release", false));
        assert!(!way.matches("cargo build", false));
        assert!(way.matches("", false));
        assert!(!searchable(7, 0));
        assert!(searchable(2, 6));
    }

    #[test]
    fn pinned_ways_go_first_and_the_others_keep_their_order() {
        let declared = |label: &str| Way::Declared {
            folder: "/w".into(),
            label: label.into(),
            command: format!("make {label}"),
        };
        let ways = vec![
            Way::AllTests,
            declared("unit"),
            Way::FileTests,
            declared("e2e"),
        ];
        let pinned = [declared("e2e").key(), Way::FileTests.key()];
        assert_eq!(
            pinned_first(ways.clone(), |key| pinned.iter().any(|p| p == key)),
            [
                Way::FileTests,
                declared("e2e"),
                Way::AllTests,
                declared("unit")
            ]
        );
        assert_eq!(pinned_first(ways.clone(), |_| false), ways);
    }
}
