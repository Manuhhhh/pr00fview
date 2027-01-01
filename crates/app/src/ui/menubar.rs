//! The menu bar: which entries each menu offers, when they act, and its keys.
use super::settings::zpx;
use super::steps::step_around;
use crate::ui::keys;
use crate::ui::theme::ink;
use gpui::{
    Action, App, Context, FocusHandle, Focusable, KeystrokeEvent, MouseButton, MouseDownEvent,
    ScrollHandle, SharedString, Window, div, prelude::*, rgb,
};
use pr00fview_core::application::standing::SUFFICIENCY_NOTE;
use pr00fview_core::domain::keymap::Command;

use super::{
    Activity, Pending, ReviewView, View, clear_label, editor, may_accept, may_clear, may_start,
    may_undo,
    navigation::Panel,
    settings::{self, Zoom},
    step_visible,
    style::*,
};
use crate::language::{localize, tr};

/// The menus, in bar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    File,
    Edit,
    View,
    Go,
    Run,
    Terminal,
    Help,
}

const MENUS: [Menu; 7] = [
    Menu::File,
    Menu::Edit,
    Menu::View,
    Menu::Go,
    Menu::Run,
    Menu::Terminal,
    Menu::Help,
];

/// One entry of a menu.
const REPOSITORY: &str = "https://github.com/Manuhhhh/pr00fview";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    OpenWorkspace,
    GoToFile,
    Save,
    Discard,
    Settings,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Rust,
    Both,
    Lean,
    Colors,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Explorer,
    Projects,
    Git,
    Search,
    Diff,
    RefreshDiff,
    Previous,
    Next,
    Verify,
    Accept,
    UndoAccept,
    ClearAccepted,
    NewTerminal,
    BackToCode,
    CloseTerminal,
    Version,
    Sufficiency,
    Repository,
}

/// What the enablement of the entries depends on.
#[derive(Debug, Clone, Copy, Default)]
struct Facts {
    has_root: bool,
    /// A terminal is shown instead of the code.
    terminal: bool,
    /// A comparison covers the code.
    diff_shown: bool,
    /// The draft is on screen inside that comparison.
    diff_edits: bool,
    terminal_selected: bool,
    diff_open: bool,
    editor: bool,
    /// The editor pane is on screen.
    editor_shown: bool,
    selection: bool,
    dirty: bool,
    idle: bool,
    panel_offered: bool,
    previous: bool,
    next: bool,
    contracts: bool,
    catalog: bool,
    may_verify: bool,
    may_accept: bool,
    may_undo: bool,
    may_clear: bool,
    can_zoom_in: bool,
    can_zoom_out: bool,
}

/// The groups of a menu, each entry with whether it can act now.
fn entries(menu: Menu, f: &Facts) -> Vec<Vec<(Item, bool)>> {
    use Item::*;
    let code = !f.terminal && !f.diff_shown;
    let typing = f.editor && ((code && f.editor_shown) || f.diff_edits);
    let saving = f.editor && (code || f.diff_edits);
    let statements = code && f.contracts && !f.catalog;
    match menu {
        Menu::File => vec![
            vec![(OpenWorkspace, true), (GoToFile, f.has_root)],
            vec![
                (Save, saving && f.dirty && f.idle),
                (Discard, saving && f.dirty && f.idle),
            ],
            vec![(Settings, true)],
        ],
        Menu::Edit => vec![
            vec![(Undo, typing), (Redo, typing)],
            vec![
                (Cut, typing && f.selection),
                (Copy, typing && f.selection),
                (Paste, typing),
            ],
            vec![(SelectAll, typing)],
        ],
        Menu::View => vec![
            vec![
                (Rust, f.panel_offered),
                (Both, f.panel_offered),
                (Lean, f.panel_offered),
            ],
            vec![
                (Explorer, true),
                (Git, true),
                (Search, true),
                (Projects, true),
            ],
            vec![(Colors, code)],
            vec![
                (ZoomIn, f.can_zoom_in),
                (ZoomOut, f.can_zoom_out),
                (ZoomReset, true),
            ],
            vec![(Diff, f.terminal), (RefreshDiff, f.terminal && f.diff_open)],
        ],
        Menu::Go => vec![
            vec![(GoToFile, f.has_root)],
            vec![(Previous, f.previous), (Next, f.next)],
        ],
        Menu::Run => vec![
            vec![(Verify, code && f.contracts && f.may_verify)],
            vec![
                (Accept, statements && f.may_accept),
                (UndoAccept, statements && f.may_undo),
                (ClearAccepted, statements && f.may_clear),
            ],
        ],
        Menu::Terminal => vec![
            vec![(NewTerminal, true)],
            vec![
                (BackToCode, f.terminal),
                (CloseTerminal, f.terminal && f.terminal_selected),
            ],
        ],
        Menu::Help => vec![
            vec![(Repository, true)],
            vec![(Version, false), (Sufficiency, false)],
        ],
    }
}

/// What a key does while a menu is open. Every key is the menu's: none goes further.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuKey {
    Close,
    /// To the menu at the left or right.
    Switch(isize),
    /// To the entry above or below.
    Step(isize),
    Run,
    Swallow,
}

pub(super) fn menu_key(key: &str, modified: bool) -> MenuKey {
    match key {
        _ if modified => MenuKey::Swallow,
        "escape" => MenuKey::Close,
        "left" => MenuKey::Switch(-1),
        "right" => MenuKey::Switch(1),
        "up" => MenuKey::Step(-1),
        "down" => MenuKey::Step(1),
        "enter" | "space" => MenuKey::Run,
        _ => MenuKey::Swallow,
    }
}

/// The one `step` places away from `from`, wrapping around.
fn beside<'a, T: PartialEq>(all: &'a [T], from: &T, step: isize) -> Option<&'a T> {
    let at = all.iter().position(|one| one == from)?;
    all.get(step_around(at, step, all.len()))
}

/// One of the menus of the bar: of Pr00fview, or of the header of an extension.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Title {
    Own(Menu),
    Added(super::surface::Spot, String),
}

/// The next entry that can act, wrapping around; `None` when none can.
pub(super) fn step_entry(enabled: &[bool], from: Option<usize>, step: isize) -> Option<usize> {
    let len = enabled.len();
    // With nothing chosen, the first step lands on the first entry, or going back the last.
    let start = from.unwrap_or(if step > 0 { len.saturating_sub(1) } else { 0 });
    (1..=len as isize)
        .map(|n| step_around(start, n * step, len))
        .find(|&i| enabled[i])
}

/// The open menu of the bar.
#[derive(Default)]
pub(super) struct Bar {
    open: Option<Menu>,
    /// Entry chosen with the arrows, counted over the groups.
    highlight: Option<usize>,
    /// Who had the keyboard before a menu took it.
    back: Option<FocusHandle>,
    /// Where the titles are: a press there is not a press outside the menu.
    titles: ScrollHandle,
}

impl Menu {
    fn label(self) -> &'static str {
        match self {
            Self::File => tr("Archivo", "File"),
            Self::Edit => tr("Editar", "Edit"),
            Self::View => tr("Ver", "View"),
            Self::Go => tr("Ir", "Go"),
            Self::Run => tr("Ejecutar", "Run"),
            Self::Terminal => "Terminal",
            Self::Help => tr("Ayuda", "Help"),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::File => "menu-file",
            Self::Edit => "menu-edit",
            Self::View => "menu-view",
            Self::Go => "menu-go",
            Self::Run => "menu-run",
            Self::Terminal => "menu-terminal",
            Self::Help => "menu-help",
        }
    }
}

impl Item {
    fn id(self) -> &'static str {
        match self {
            Self::OpenWorkspace => "open-workspace",
            Self::GoToFile => "go-to-file",
            Self::Save => "menu-save",
            Self::Discard => "menu-discard",
            Self::Settings => "menu-settings",
            Self::Undo => "menu-undo",
            Self::Redo => "menu-redo",
            Self::Cut => "menu-cut",
            Self::Copy => "menu-copy",
            Self::Paste => "menu-paste",
            Self::SelectAll => "menu-select-all",
            Self::Rust => "menu-rust",
            Self::Both => "menu-both",
            Self::Lean => "menu-lean",
            Self::Colors => "menu-colors",
            Self::ZoomIn => "menu-zoom-in",
            Self::ZoomOut => "menu-zoom-out",
            Self::ZoomReset => "menu-zoom-reset",
            Self::Explorer => "menu-explorer",
            Self::Projects => "menu-projects",
            Self::Git => "menu-git",
            Self::Search => "menu-search",
            Self::Diff => "menu-diff",
            Self::RefreshDiff => "menu-refresh-diff",
            Self::Previous => "menu-previous",
            Self::Next => "menu-next",
            Self::Verify => "menu-verify",
            Self::Accept => "accept-statements",
            Self::UndoAccept => "undo-statements",
            Self::ClearAccepted => "clear-statements",
            Self::NewTerminal => "menu-new-terminal",
            Self::BackToCode => "menu-back-to-code",
            Self::CloseTerminal => "menu-close-terminal",
            Self::Version => "menu-version",
            Self::Sufficiency => "menu-sufficiency",
            Self::Repository => "menu-repository",
        }
    }

    /// The key that does the same, as it is set now.
    fn shortcut(self) -> String {
        keys::label(match self {
            Self::GoToFile => Command::GoToFile,
            Self::Save => Command::Save,
            Self::NewTerminal => Command::NewTerminal,
            Self::Undo => Command::Undo,
            Self::Redo => Command::Redo,
            Self::Cut => Command::Cut,
            Self::Copy => Command::Copy,
            Self::Paste => Command::Paste,
            Self::SelectAll => Command::SelectAll,
            Self::Rust => Command::ViewCode,
            Self::Both => Command::ViewBoth,
            Self::Lean => Command::ViewChecks,
            Self::ZoomIn => Command::ZoomIn,
            Self::ZoomOut => Command::ZoomOut,
            Self::ZoomReset => Command::ZoomReset,
            Self::Previous => Command::PreviousTheorem,
            Self::Next => Command::NextTheorem,
            Self::Verify => Command::Verify,
            Self::Accept => Command::Accept,
            Self::UndoAccept => Command::UndoAccept,
            _ => return String::new(),
        })
    }
}

impl ReviewView {
    pub(super) fn menus_open(&self) -> bool {
        self.menus.open.is_some() || self.selector.open || self.added_menu_open()
    }

    fn menu_facts(&self, cx: &App) -> Facts {
        let root = self.root.is_some();
        let idle = self.activity == Activity::Idle;
        let terminal = self.terminals.shown;
        let lean_only = self.panel_offered() && self.view == View::Lean;
        let editor = self.editor.as_ref().map(|d| d.editor.read(cx));
        // The footer arrows: the same rule, and they too go back to the code.
        let arrows =
            self.provider_tab().is_none() && !self.using_catalog() && self.visible.len() > 1;
        let step = |by| arrows && step_visible(&self.visible, self.selected, by).is_some();
        Facts {
            has_root: root,
            terminal,
            diff_shown: self.code_covered(),
            diff_edits: self.git_edits_draft(),
            terminal_selected: self.terminals.selected.is_some(),
            diff_open: self.terminals.diff.open,
            editor: editor.is_some(),
            editor_shown: !lean_only,
            selection: editor.is_some_and(|e| e.has_selection()),
            dirty: self.draft_modified(cx),
            idle,
            panel_offered: self.panel_offered(),
            previous: step(-1),
            next: step(1),
            contracts: self.contracts_shown(),
            catalog: self.using_catalog(),
            may_verify: may_start(root, self.missing.as_deref(), self.activity),
            may_accept: may_accept(root, &self.statements, self.activity),
            may_undo: may_undo(root, &self.statements, self.activity),
            may_clear: may_clear(root, &self.statements, self.activity),
            can_zoom_in: settings::zoom() < settings::MAX_ZOOM,
            can_zoom_out: settings::zoom() > settings::MIN_ZOOM,
        }
    }

    fn open_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        if self.menus.open.is_none() {
            self.menus.back = self.take_keys(window, cx);
        }
        self.close_file_menu();
        self.close_explorer_menu();
        self.close_added_menu();
        self.confirm_clear = false;
        self.menus.open = Some(menu);
        self.menus.highlight = None;
        cx.notify();
    }

    /// Gives the window the keyboard before a list of the top bar opens, and returns who
    /// had it. An open list hands that over to the next one.
    pub(super) fn take_keys(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FocusHandle> {
        self.cancel_naming(cx);
        self.cancel_drag(cx);
        // A held space must not be typed when it is released over the list.
        self.nav.forget_space();
        self.close_file_menu();
        self.close_explorer_menu();
        self.close_window_menu();
        self.close_added_menu();
        self.confirm_clear = false;
        let held = if std::mem::take(&mut self.selector.open) {
            self.selector.back.take()
        } else if self.menus.open.take().is_some() {
            self.menus.back.take()
        } else {
            window.focused(cx)
        };
        window.focus(&self.focus, cx);
        held
    }

    pub(super) fn on_menu_titles(&self, at: gpui::Point<gpui::Pixels>) -> bool {
        self.menus.titles.bounds().contains(&at)
    }

    /// The titles from left to right. Those of extensions go before Help, which stays last.
    fn titles(&self) -> Vec<Title> {
        let added = self.added_menus().into_iter();
        let mut titles: Vec<Title> = MENUS.map(Title::Own).into();
        let help = titles.len() - 1;
        titles.splice(
            help..help,
            added.map(|(spot, id, _)| Title::Added(spot, id)),
        );
        titles
    }

    /// Opens the menu `step` places away from the one of `from`, wrapping around the bar.
    pub(super) fn step_title(
        &mut self,
        from: &Title,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(next) = beside(&self.titles(), from, step) {
            self.open_title(next, window, cx);
        }
    }

    fn open_title(&mut self, title: &Title, window: &mut Window, cx: &mut Context<Self>) {
        match title {
            Title::Own(menu) => self.open_menu(*menu, window, cx),
            Title::Added(spot, id) => {
                let at = Default::default();
                self.open_added_menu(*spot, id.clone(), None, at, window, cx);
            }
        }
    }

    /// The menu of the bar that is open.
    fn open_one(&self) -> Option<Title> {
        let added = || {
            let (spot, id) = self.added_title_open()?;
            Some(Title::Added(spot, id.to_owned()))
        };
        self.menus.open.map(Title::Own).or_else(added)
    }

    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menus.open.take().is_none() {
            return;
        }
        self.confirm_clear = false;
        if let Some(back) = self.menus.back.take() {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    /// Keys of the menu bar. True when nothing else may act on this one.
    pub(super) fn menu_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selector.open {
            self.selector_keystroke(event, window, cx);
            return true;
        }
        let key = event.keystroke.key.as_str();
        let modified = event.keystroke.modifiers.modified();
        let opens = keys::pressed(Command::Menu, &event.keystroke);
        if self.confirming_restart() {
            if event.keystroke.key == "escape" {
                self.cancel_restart(cx);
            }
            return true;
        }
        if self.new_menu_open() {
            self.new_menu_key(&event.keystroke, window, cx);
            return true;
        }
        if self.added_menu_open() {
            let key = if opens { "escape" } else { key };
            self.added_menu_key(key, modified && !opens, window, cx);
            return true;
        }
        let Some(menu) = self.menus.open else {
            // F10 opens the bar, unless a program or something over the window has the keys.
            let free = !(self.terminals.visible() && self.terminals.focus.is_focused(window))
                && self.terminals.closing.is_none()
                && !self.only_ai()
                && !self.nav.captures_overlay();
            if opens && free {
                self.open_menu(Menu::File, window, cx);
                return true;
            }
            return free && self.project_key(event, window, cx);
        };
        let items: Vec<(Item, bool)> = entries(menu, &self.menu_facts(cx)).concat();
        let enabled: Vec<bool> = items.iter().map(|&(_, on)| on).collect();
        match menu_key(key, modified) {
            _ if opens => self.close_menu(window, cx),
            MenuKey::Close => self.close_menu(window, cx),
            MenuKey::Switch(step) => self.step_title(&Title::Own(menu), step, window, cx),
            MenuKey::Step(step) => {
                self.confirm_clear = false;
                self.menus.highlight = step_entry(&enabled, self.menus.highlight, step);
                cx.notify();
            }
            MenuKey::Run => {
                if let Some(&(item, true)) = self.menus.highlight.and_then(|i| items.get(i)) {
                    self.run_item(item, window, cx);
                }
            }
            MenuKey::Swallow => {}
        }
        true
    }

    fn run_item(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        if item == Item::ClearAccepted {
            // The first press only arms it: the menu stays to take the second.
            let armed = self.confirm_clear;
            self.press_clear(cx);
            if armed {
                self.close_menu(window, cx);
            }
            return;
        }
        self.close_menu(window, cx);
        match item {
            Item::OpenWorkspace => self.pick_workspace(cx),
            Item::GoToFile => self.show_picker(window, cx),
            Item::Save => self.save(cx),
            Item::Discard => self.ask(Pending::Discard, cx),
            Item::Settings => {
                window.focus(&self.focus, cx);
                self.show_settings_bar(cx);
            }
            Item::Undo => self.edit(&editor::Undo, window, cx),
            Item::Redo => self.edit(&editor::Redo, window, cx),
            Item::Cut => self.edit(&editor::Cut, window, cx),
            Item::Copy => self.edit(&editor::Copy, window, cx),
            Item::Paste => self.edit(&editor::Paste, window, cx),
            Item::SelectAll => self.edit(&editor::SelectAll, window, cx),
            Item::Rust => self.show_view(View::Rust, cx),
            Item::Both => self.show_view(View::Both, cx),
            Item::Lean => self.show_view(View::Lean, cx),
            Item::Colors => self.colors = !self.colors,
            Item::ZoomIn => self.apply_zoom(Zoom::In, cx),
            Item::ZoomOut => self.apply_zoom(Zoom::Out, cx),
            Item::ZoomReset => self.apply_zoom(Zoom::Reset, cx),
            Item::Explorer => self.toggle_panel(Panel::Files, window, cx),
            Item::Projects => self.toggle_panel(Panel::Projects, window, cx),
            Item::Git => self.toggle_panel(Panel::Git, window, cx),
            Item::Search => self.toggle_panel(Panel::Search, window, cx),
            Item::Diff => self.toggle_diff(cx),
            Item::RefreshDiff => self.load_terminal_diff(cx),
            Item::Previous | Item::Next => {
                let by = if item == Item::Next { 1 } else { -1 };
                if let Some(index) = step_visible(&self.visible, self.selected, by) {
                    self.leave_terminal(cx);
                    self.select(index, View::Both, cx);
                }
            }
            Item::Verify => self.start_verify(cx),
            Item::Accept => self.start_accept(cx),
            Item::UndoAccept => self.start_undo(cx),
            Item::NewTerminal => self.new_terminal(window, cx),
            Item::BackToCode => self.back_to_code(window, cx),
            Item::CloseTerminal => {
                if let Some(id) = self.terminals.selected {
                    self.request_close_terminal(id, cx);
                }
            }
            Item::Repository => cx.open_url(REPOSITORY),
            Item::ClearAccepted | Item::Version | Item::Sufficiency => {}
        }
        cx.notify();
    }

    /// The editor's own action, as its shortcut would run it.
    fn edit(&mut self, action: &dyn Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = &self.editor {
            window.focus(&draft.editor.focus_handle(cx), cx);
            window.dispatch_action(action.boxed_clone(), cx);
        }
    }

    fn item_label(&self, item: Item) -> String {
        let text = |es, en| String::from(tr(es, en));
        let marked = |on: bool, label: String| {
            if on { format!("✓ {label}") } else { label }
        };
        let view = |view| self.view == view && !self.terminals.shown;
        let panel = |panel| self.nav.shows(panel);
        match item {
            Item::OpenWorkspace => text("Abrir…", "Open…"),
            Item::GoToFile => text("Ir a un archivo…", "Go to file…"),
            Item::Save => text("Guardar", "Save"),
            Item::Discard => text("Descartar cambios…", "Discard changes…"),
            Item::Settings => text("Configuración…", "Settings…"),
            Item::Undo => text("Deshacer", "Undo"),
            Item::Redo => text("Rehacer", "Redo"),
            Item::Cut => text("Cortar", "Cut"),
            Item::Copy => text("Copiar", "Copy"),
            Item::Paste => text("Pegar", "Paste"),
            Item::SelectAll => text("Seleccionar todo", "Select all"),
            Item::Rust => marked(view(View::Rust), text("Código", "Code")),
            Item::Both => marked(view(View::Both), text("Ambos", "Both")),
            Item::Lean => marked(view(View::Lean), text("Pruebas", "Checks")),
            Item::Colors => marked(self.colors, text("Colores de sintaxis", "Syntax colors")),
            Item::ZoomIn => text("Agrandar la interfaz", "Zoom in"),
            Item::ZoomOut => text("Achicar la interfaz", "Zoom out"),
            Item::ZoomReset => {
                let percent = settings::zoom();
                localize!("Tamaño normal ({percent} %)", "Reset zoom ({percent}%)")
            }
            Item::Explorer => marked(panel(Panel::Files), text("Explorador", "Explorer")),
            Item::Projects => marked(panel(Panel::Projects), text("Proyectos", "Projects")),
            Item::Git => marked(panel(Panel::Git), text("Cambios de Git", "Git changes")),
            Item::Search => marked(
                panel(Panel::Search),
                text("Buscar en el proyecto", "Search project"),
            ),
            Item::Diff if self.terminals.diff.open => text("Ocultar diff", "Hide diff"),
            Item::Diff => text("Ver diff", "Show diff"),
            Item::RefreshDiff => text("Actualizar diff", "Refresh diff"),
            Item::Previous => text("Función anterior", "Previous function"),
            Item::Next => text("Función siguiente", "Next function"),
            Item::Verify if self.activity == Activity::Verifying => {
                text("Verificando…", "Verifying…")
            }
            Item::Verify => text("Verificar", "Verify"),
            Item::Accept => text("Aceptar enunciados", "Accept statements"),
            Item::UndoAccept => text("Deshacer aceptación", "Undo acceptance"),
            Item::ClearAccepted => clear_label(self.confirm_clear).into(),
            Item::NewTerminal => text("Nueva sesión", "New session"),
            Item::BackToCode => text("Volver al código", "Back to code"),
            Item::CloseTerminal => text("Cerrar sesión…", "Close session…"),
            Item::Version => format!("Pr00fview {}", env!("CARGO_PKG_VERSION")),
            Item::Repository => tr("Repositorio en GitHub", "Repository on GitHub").into(),
            Item::Sufficiency => tr(
                SUFFICIENCY_NOTE,
                "A proved contract may still be insufficient",
            )
            .into(),
        }
    }

    /// The titles of the bar; the open one carries its list.
    pub(super) fn menu_titles(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (opened, added) = (self.open_one(), self.added_menus());
        div()
            .id("menu-titles")
            .flex()
            .flex_wrap()
            .min_w_0()
            .track_scroll(&self.menus.titles)
            .children(self.titles().into_iter().map(|title| {
                let open = opened.as_ref() == Some(&title);
                let (id, label): (SharedString, SharedString) = match &title {
                    Title::Own(menu) => (menu.id().into(), menu.label().into()),
                    Title::Added(spot, id) => {
                        let label = added.iter().find(|(s, i, _)| s == spot && i == id);
                        let label = label.map_or("", |(_, _, label)| label).to_owned();
                        (format!("{spot:?}-{id}").into(), SharedString::from(label))
                    }
                };
                let list = match &title {
                    _ if !open => None,
                    Title::Own(menu) => Some(self.menu_list(*menu, cx).into_any_element()),
                    Title::Added(..) => self.added_menu(cx),
                };
                let (pressed, passed) = (title.clone(), title);
                div()
                    .relative()
                    .flex_none()
                    .child(
                        div()
                            .id(id)
                            .px(zpx(8.))
                            .line_height(zpx(24.))
                            .rounded(zpx(4.))
                            .text_size(zpx(12.))
                            .text_color(rgb(if open { ink::white() } else { ink::text() }))
                            .when(open, |el| el.bg(rgb(ink::selected())))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::selected())))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, _, window, cx| {
                                    // The root would take the keyboard before it is remembered.
                                    window.prevent_default();
                                    if v.open_one().as_ref() != Some(&pressed) {
                                        v.open_title(&pressed, window, cx);
                                    } else {
                                        v.close_added_menu();
                                        v.close_menu(window, cx);
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_mouse_move(cx.listener(move |v, _, window, cx| {
                                if v.open_one().is_some_and(|open| open != passed) {
                                    v.open_title(&passed, window, cx);
                                }
                            }))
                            .child(label),
                    )
                    .children(list.map(dropdown))
            }))
    }

    fn menu_list(&self, menu: Menu, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = menu_panel("menu-list")
            .min_w(zpx(240.))
            .whitespace_nowrap()
            .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, window, cx| {
                // A title opens, closes or switches by itself.
                if !v.menus.titles.bounds().contains(&e.position) {
                    v.close_menu(window, cx);
                }
            }));
        let mut index = 0;
        for (group, items) in entries(menu, &self.menu_facts(cx)).into_iter().enumerate() {
            if group > 0 {
                panel = panel.child(div().my(zpx(4.)).h(zpx(1.)).bg(rgb(ink::line())));
            }
            for (item, on) in items {
                let at = index;
                index += 1;
                panel = panel.child(
                    menu_entry(item.id(), self.item_label(item), on)
                        .flex()
                        .justify_between()
                        .gap(zpx(24.))
                        .when(self.menus.highlight == Some(at), |el| {
                            el.bg(rgb(ink::selected()))
                        })
                        .child(div().text_color(rgb(ink::muted())).child(item.shortcut()))
                        .when(on, |el| {
                            el.on_click(
                                cx.listener(move |v, _, window, cx| v.run_item(item, window, cx)),
                            )
                        }),
                );
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn everything() -> Facts {
        Facts {
            has_root: true,
            terminal: false,
            diff_shown: false,
            diff_edits: false,
            terminal_selected: true,
            diff_open: true,
            editor: true,
            editor_shown: true,
            selection: true,
            dirty: true,
            idle: true,
            panel_offered: true,
            previous: true,
            next: true,
            contracts: true,
            catalog: false,
            may_verify: true,
            may_accept: true,
            may_undo: true,
            may_clear: true,
            can_zoom_in: true,
            can_zoom_out: true,
        }
    }

    fn enabled(facts: &Facts) -> Vec<Item> {
        MENUS
            .into_iter()
            .flat_map(|menu| entries(menu, facts))
            .flatten()
            .filter_map(|(item, on)| on.then_some(item))
            .collect()
    }

    #[test]
    fn help_links_to_the_repository() {
        assert!(enabled(&Facts::default()).contains(&Item::Repository));
        assert_eq!(REPOSITORY, "https://github.com/Manuhhhh/pr00fview");
    }

    #[test]
    fn a_terminal_disables_what_would_act_on_the_hidden_code() {
        use Item::*;
        let on = enabled(&Facts {
            terminal: true,
            ..everything()
        });
        for item in [
            Save,
            Discard,
            Undo,
            Redo,
            Cut,
            Copy,
            Paste,
            SelectAll,
            Colors,
            Verify,
            Accept,
            UndoAccept,
            ClearAccepted,
        ] {
            assert!(!on.contains(&item), "{item:?}");
        }
        for item in [
            OpenWorkspace,
            GoToFile,
            Settings,
            Rust,
            Previous,
            NewTerminal,
            BackToCode,
            CloseTerminal,
            Diff,
            RefreshDiff,
        ] {
            assert!(on.contains(&item), "{item:?}");
        }
    }

    #[test]
    fn the_view_menu_offers_zoom_within_its_bounds() {
        let view = |facts: &Facts| entries(Menu::View, facts).concat();
        let all = view(&everything());
        for item in [Item::ZoomIn, Item::ZoomOut, Item::ZoomReset] {
            assert!(all.contains(&(item, true)), "{item:?}");
        }
        let largest = view(&Facts {
            can_zoom_in: false,
            ..everything()
        });
        assert!(largest.contains(&(Item::ZoomIn, false)));
    }

    #[test]
    fn a_comparison_over_the_code_disables_saving_it() {
        let facts = Facts {
            diff_shown: true,
            ..everything()
        };
        let enabled = enabled(&facts);
        assert!(!enabled.contains(&Item::Save));
        assert!(!enabled.contains(&Item::Paste));
    }

    #[test]
    fn a_draft_inside_the_comparison_is_edited_and_saved_but_not_reviewed() {
        let on = enabled(&Facts {
            diff_shown: true,
            diff_edits: true,
            editor_shown: false,
            ..everything()
        });
        for item in [Item::Save, Item::Undo, Item::Paste, Item::SelectAll] {
            assert!(on.contains(&item), "{item:?}");
        }
        for item in [Item::Verify, Item::Accept, Item::Colors] {
            assert!(!on.contains(&item), "{item:?}");
        }
    }

    #[test]
    fn a_hidden_editor_is_not_edited() {
        let on = enabled(&Facts {
            editor_shown: false,
            ..everything()
        });
        assert!(!on.contains(&Item::Paste));
        assert!(on.contains(&Item::Save));
    }

    #[test]
    fn run_follows_the_rules_of_each_action() {
        let on = enabled(&Facts {
            may_verify: false,
            catalog: true,
            ..everything()
        });
        for item in [Item::Verify, Item::Accept, Item::ClearAccepted] {
            assert!(!on.contains(&item), "{item:?}");
        }
    }

    #[test]
    fn every_key_of_an_open_menu_stays_in_it() {
        assert_eq!(menu_key("escape", false), MenuKey::Close);
        assert_eq!(menu_key("left", false), MenuKey::Switch(-1));
        assert_eq!(menu_key("down", false), MenuKey::Step(1));
        assert_eq!(menu_key("enter", false), MenuKey::Run);
        for (key, modified) in [("a", false), ("v", false), ("s", true), ("enter", true)] {
            assert_eq!(menu_key(key, modified), MenuKey::Swallow);
        }
    }

    #[test]
    fn menus_and_entries_wrap_and_disabled_entries_are_skipped() {
        assert_eq!(beside(&MENUS, &Menu::File, -1), Some(&Menu::Help));
        assert_eq!(beside(&MENUS, &Menu::Help, 1), Some(&Menu::File));
        let on = [false, true, false, true];
        assert_eq!(step_entry(&on, None, 1), Some(1));
        assert_eq!(step_entry(&on, Some(1), 1), Some(3));
        assert_eq!(step_entry(&on, Some(3), 1), Some(1));
        assert_eq!(step_entry(&on, None, -1), Some(3));
        assert_eq!(step_entry(&[false], None, 1), None);
    }
}
