//! What the user does to files from the explorer: the context menu, the name typed in the
//! tree, drag and drop, and undo. The files themselves are handled by the `Explorer` port,
//! always off the UI thread.
use super::*;
use crate::ui::keys;
use crate::ui::theme::ink;
use crate::ui::windows::WindowRef;
use gpui::{ClipboardItem, ElementId, MouseMoveEvent, Pixels, Point};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::{
    domain::explorer::{
        Done, History, MoveError, NameError, Operation, check_move, check_name, edge_speed, rebase,
        target_folder,
    },
    domain::surface::Creation,
    ports::explorer::Failure,
};

/// Pointer travel that turns a press into a drag.
const SLACK: f32 = 4.;
const FRAME: Duration = Duration::from_millis(16);
/// How long a notice of a file operation stays on screen.
pub(super) const TOAST_LIFETIME: Duration = Duration::from_secs(4);
/// How long an extension has to create a file before the user is told.
const PATIENCE: Duration = Duration::from_secs(10);
/// Older notices make room for newer ones.
const TOASTS: usize = 3;

struct Menu {
    at: Point<Pixels>,
    /// The row it was opened on, and whether it is a folder; `None` is the empty area.
    target: Option<(PathBuf, bool)>,
    /// What the extensions offer to create there, each with its panel.
    creations: Vec<(String, Creation)>,
}

#[derive(Clone, Copy)]
enum Action {
    NewFile,
    NewFolder,
    /// One of the menu's creations.
    Extension(usize),
    Reveal,
    Terminal,
    Cut,
    Copy,
    Paste,
    CopyPath,
    CopyRelativePath,
    Rename,
    Delete,
    Undo,
}

impl Action {
    fn id(self) -> ElementId {
        let name = match self {
            Self::Extension(at) => return ("menu-extension", at).into(),
            Self::NewFile => "menu-new-file",
            Self::NewFolder => "menu-new-folder",
            Self::Reveal => "menu-reveal",
            Self::Terminal => "menu-terminal",
            Self::Cut => "menu-cut",
            Self::Copy => "menu-copy",
            Self::Paste => "menu-paste",
            Self::CopyPath => "menu-copy-path",
            Self::CopyRelativePath => "menu-copy-relative",
            Self::Rename => "menu-rename",
            Self::Delete => "menu-delete",
            Self::Undo => "menu-undo",
        };
        name.into()
    }
}

/// A name being typed in the tree.
pub(in crate::ui) struct Naming {
    parent: PathBuf,
    /// The entry being renamed; `None` while creating one.
    rename: Option<PathBuf>,
    folder: bool,
    /// The panel and the creation that make the file, instead of an empty one.
    maker: Option<(String, String)>,
    /// The name went to the maker with this number, and there is no answer yet.
    asked: Option<u64>,
    pub(in crate::ui) error: Option<String>,
}

impl Naming {
    /// The path of the row that holds the input. A new entry has a name no file can have.
    pub(super) fn row(&self) -> PathBuf {
        self.rename
            .clone()
            .unwrap_or_else(|| self.parent.join("\0"))
    }
}

struct Clip {
    path: PathBuf,
    cut: bool,
}

pub(super) struct Drag {
    source: PathBuf,
    from: Point<Pixels>,
    at: Point<Pixels>,
    pub(super) active: bool,
}

/// A notice in the lower right corner.
pub(super) struct Toast {
    id: u64,
    pub(super) text: String,
    failed: bool,
}

#[derive(Debug, Clone)]
enum Request {
    Create(PathBuf, bool),
    /// Exactly to this path.
    Relocate(PathBuf, PathBuf),
    /// Into this folder, under a free name.
    PasteCut(PathBuf, PathBuf),
    Copy(PathBuf, PathBuf),
    Trash(PathBuf),
    Undo(Done),
}

pub(crate) struct ExplorerState {
    /// Holds the keyboard after a press in the tree: only then does Ctrl+Z undo a file
    /// operation.
    pub(crate) focus: FocusHandle,
    /// The window takes the keyboard back to the tree, not to the review.
    pub(crate) keep: bool,
    name: Entity<Editor>,
    pub(in crate::ui) naming: Option<Naming>,
    menu: Option<Menu>,
    clip: Option<Clip>,
    history: History,
    /// Files asked to extensions so far.
    tickets: u64,
    pub(super) drag: Option<Drag>,
    drags: u64,
    pub(super) empty: Vec<PathBuf>,
    pub(super) toasts: Vec<Toast>,
    /// Tells a notice apart from the ones before it.
    announced: u64,
}

impl ExplorerState {
    pub(super) fn new(cx: &mut Context<ReviewView>) -> Self {
        let name = cx.new(Editor::search_input);
        cx.subscribe(&name, |v, _, _: &editor::TextChanged, cx| {
            if let Some(naming) = &mut v.nav.explorer.naming
                && naming.error.take().is_some()
            {
                v.nav.remeasure_naming();
            }
            cx.notify();
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            keep: false,
            name,
            naming: None,
            menu: None,
            clip: None,
            history: History::default(),
            tickets: 0,
            drag: None,
            drags: 0,
            empty: Vec::new(),
            toasts: Vec::new(),
            announced: 0,
        }
    }

    /// Where the pointer is during a drag.
    pub(super) fn drag_at(&self) -> Option<Point<Pixels>> {
        self.drag.as_ref().map(|d| d.at)
    }

    pub(in crate::ui) fn name_input(&self) -> &Entity<Editor> {
        &self.name
    }
}

fn leaf(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn name_error(error: NameError) -> &'static str {
    match error {
        NameError::Empty => tr("Escribí un nombre", "Type a name"),
        NameError::Separator => tr("El nombre no puede llevar «/»", "A name cannot contain “/”"),
        NameError::Reserved => tr("Ese nombre está reservado", "That name is reserved"),
        NameError::Character => tr(
            "El nombre no puede llevar \\ : * ? \" < > |",
            "A name cannot contain \\ : * ? \" < > |",
        ),
        NameError::Ending => tr(
            "El nombre no puede terminar en punto ni en espacio",
            "A name cannot end in a point or a space",
        ),
    }
}

fn reason(failure: &Failure) -> String {
    match failure {
        Failure::Taken => tr(
            "ya existe algo con ese nombre",
            "something already has that name",
        )
        .into(),
        Failure::Missing => tr("ya no existe", "it no longer exists").into(),
        Failure::Outside => tr(
            "sale del proyecto o pasa por un enlace simbólico",
            "it leaves the project or goes through a symbolic link",
        )
        .into(),
        Failure::IntoItself => tr(
            "una carpeta no puede ir dentro de sí misma",
            "a folder cannot go into itself",
        )
        .into(),
        Failure::Changed => tr(
            "el contenido cambió; se conserva",
            "its content changed; it is kept",
        )
        .into(),
        Failure::NoTrash(e) => localize!(
            "la papelera no está disponible, no se borró nada: {e}",
            "the trash is not available, nothing was deleted: {e}"
        ),
        Failure::NoEntry => tr(
            "no se puede identificar el elemento en la papelera",
            "its entry in the trash cannot be identified",
        )
        .into(),
        Failure::Io(e) => e.clone(),
    }
}

/// Where a path is shown to be: a folder of the project, or its root.
fn place(folder: &Path) -> String {
    if folder.as_os_str().is_empty() {
        tr("la raíz del proyecto", "the project root").into()
    } else {
        format!("{}/", folder.display())
    }
}

/// What to say once an operation worked.
fn announcement(request: &Request, done: Option<&Done>) -> String {
    match (request, done) {
        (Request::Undo(step), _) => {
            let name = operation_name(step.operation());
            localize!("Se deshizo: {name}", "Undone: {name}")
        }
        (Request::Trash(path), _) => {
            let name = leaf(path);
            match keys::label(Command::UndoFile) {
                undo if undo.is_empty() => {
                    localize!("{name} está en la papelera", "{name} moved to the trash")
                }
                undo => localize!(
                    "{name} está en la papelera ({undo} lo recupera)",
                    "{name} moved to the trash ({undo} brings it back)"
                ),
            }
        }
        (_, Some(Done::Moved { from, to })) if from.parent() == to.parent() => {
            let (old, new) = (leaf(from), leaf(to));
            localize!("Se renombró {old} a {new}", "Renamed {old} to {new}")
        }
        (_, Some(Done::Moved { from, to })) => {
            let name = leaf(from);
            let into = place(to.parent().unwrap_or(Path::new("")));
            localize!("Se movió {name} a {into}", "Moved {name} to {into}")
        }
        (_, Some(Done::Copied { path, .. })) => {
            let to = path.display().to_string();
            localize!("Se copió en {to}", "Copied to {to}")
        }
        (Request::Create(path, _), _) => {
            let name = path.display().to_string();
            localize!("Se creó {name}", "Created {name}")
        }
        _ => tr("Listo", "Done").into(),
    }
}

/// What releasing a dragged `source` over `into` would do, and whether it is allowed.
fn drop_hint(source: &Path, into: Option<&Path>) -> (String, bool) {
    let Some(into) = into else {
        return (tr("Soltá sobre el árbol", "Drop on the tree").into(), false);
    };
    match check_move(source, into) {
        Ok(()) => {
            let into = place(into);
            (localize!("Mover a {into}", "Move to {into}"), true)
        }
        Err(MoveError::SameFolder) => (tr("Ya está ahí", "Already there").into(), false),
        Err(MoveError::IntoItself) => (reason(&Failure::IntoItself), false),
        Err(MoveError::Outside) => (reason(&Failure::Outside), false),
    }
}

fn operation_name(operation: Operation) -> &'static str {
    match operation {
        Operation::NewFile => tr("nuevo archivo", "new file"),
        Operation::NewFolder => tr("nueva carpeta", "new folder"),
        Operation::Copy => tr("copia", "copy"),
        Operation::Move => tr("mover", "move"),
        Operation::Rename => tr("renombrar", "rename"),
        Operation::Delete => tr("eliminar", "delete"),
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "explorer_tests.rs"]
mod tests;

impl Navigator {
    pub(super) fn remeasure_naming(&mut self) {
        if let Some(row) = self.explorer.naming.as_ref().map(Naming::row)
            && let Some(i) = self.rows.iter().position(|r| r.path == row)
        {
            self.tree_list.splice(i..i + 1, 1);
        }
    }

    /// Adds the row of the entry being created under its folder.
    pub(super) fn insert_naming_row(&mut self) {
        let Some(naming) = &self.explorer.naming else {
            return;
        };
        if naming.rename.is_some() {
            return;
        }
        let at = self.rows.iter().position(|r| r.path == naming.parent);
        let (at, depth) = at.map_or((0, 0), |i| (i + 1, self.rows[i].depth + 1));
        let row = Row {
            path: naming.row(),
            depth,
            folder: naming.folder,
        };
        self.rows.insert(at, row);
    }

    /// The folder that would receive a drop at `at`; `None` outside the tree.
    pub(super) fn drop_folder_at(&self, at: Point<Pixels>) -> Option<PathBuf> {
        let view = self.tree_list.viewport_bounds();
        if !view.contains(&at) {
            return None;
        }
        let first = self.tree_list.logical_scroll_top().item_ix;
        for (i, row) in self.rows.iter().enumerate().skip(first) {
            let Some(bounds) = self.tree_list.bounds_for_item(i) else {
                break;
            };
            if bounds.contains(&at) {
                return Some(target_folder(Some((&row.path, row.folder))));
            }
        }
        Some(PathBuf::new())
    }
}

impl ReviewView {
    pub(super) fn explorer_menu_open(&self) -> bool {
        self.nav.explorer.menu.is_some()
    }

    pub(in crate::ui) fn close_explorer_menu(&mut self) {
        self.nav.explorer.menu = None;
    }

    pub(in crate::ui) fn open_explorer_menu(
        &mut self,
        target: Option<(PathBuf, bool)>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_naming(cx);
        self.nav.explorer.drag = None;
        self.close_file_menu();
        let into = target_folder(target.as_ref().map(|(p, folder)| (p.as_path(), *folder)));
        let creations = self.creations(&into);
        self.nav.explorer.menu = Some(Menu {
            at,
            target,
            creations,
        });
        self.nav.explorer.keep = true;
        window.focus(&self.nav.explorer.focus, cx);
        cx.notify();
    }

    pub(in crate::ui) fn explorer_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let menu = self.nav.explorer.menu.as_ref()?;
        let row = menu.target.as_ref();
        let has_row = row.is_some();
        let last = self.nav.explorer.history.last().map(Done::operation);
        let undo = last.map_or_else(
            || tr("Deshacer", "Undo").to_string(),
            |operation| {
                let name = operation_name(operation);
                let keys = keys::hint(Command::UndoFile);
                localize!("Deshacer {name}{keys}", "Undo {name}{keys}")
            },
        );
        use Action::*;
        let text = |es, en| String::from(tr(es, en));
        let creations = menu.creations.iter().enumerate().map(|(at, (_, made))| {
            let spanish = made.spanish.as_ref().unwrap_or(&made.label);
            (Extension(at), text(spanish, &made.label), true)
        });
        let groups = [
            vec![
                (NewFile, text("Nuevo archivo", "New file"), true),
                (NewFolder, text("Nueva carpeta", "New folder"), true),
            ],
            creations.collect(),
            vec![
                (
                    Reveal,
                    text(
                        "Revelar en explorador de archivos",
                        "Reveal in file manager",
                    ),
                    true,
                ),
                (
                    Terminal,
                    text("Abrir en terminal", "Open in terminal"),
                    true,
                ),
            ],
            vec![
                (Cut, text("Cortar", "Cut"), has_row),
                (Copy, text("Copiar", "Copy"), has_row),
                (
                    Paste,
                    text("Pegar", "Paste"),
                    self.nav.explorer.clip.is_some(),
                ),
            ],
            vec![
                (CopyPath, text("Copiar ruta", "Copy path"), true),
                (
                    CopyRelativePath,
                    text("Copiar ruta relativa", "Copy relative path"),
                    true,
                ),
            ],
            vec![
                (Rename, text("Renombrar", "Rename"), has_row),
                (Delete, text("Eliminar", "Delete"), has_row),
            ],
            vec![(Undo, undo, last.is_some())],
        ];
        let mut panel =
            menu_panel("explorer-menu").on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.close_explorer_menu();
                cx.notify();
            }));
        let groups = groups.into_iter().filter(|entries| !entries.is_empty());
        for (group, entries) in groups.enumerate() {
            if group > 0 {
                panel = panel.child(div().my(zpx(4.)).h(zpx(1.)).bg(rgb(ink::line())));
            }
            for (action, label, on) in entries {
                let id = action.id();
                panel = panel.child(menu_entry(id, label, on).when(on, |el| {
                    el.on_click(cx.listener(move |v, _, window, cx| v.choose(action, window, cx)))
                }));
            }
        }
        Some(context_menu(menu.at, panel))
    }

    /// An entry of the menu, applied to the row it was opened on.
    fn choose(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.nav.explorer.menu.take() else {
            return;
        };
        let row = menu.target;
        let folder = row.as_ref().is_none_or(|(_, folder)| *folder);
        let into = target_folder(row.as_ref().map(|(p, folder)| (p.as_path(), *folder)));
        let path = row.map(|(path, _)| path).unwrap_or_default();
        let parent = path.parent().unwrap_or(Path::new("")).to_path_buf();
        // The press on the menu was outside the tree: give it the keyboard back.
        self.nav.explorer.keep = true;
        window.focus(&self.nav.explorer.focus, cx);
        match action {
            Action::NewFile => self.start_naming(into, None, false, window, cx),
            Action::NewFolder => self.start_naming(into, None, true, window, cx),
            Action::Extension(at) => {
                let (panel, creation) = &menu.creations[at];
                if self.creation_ready(panel, cx) {
                    self.start_naming(into, None, false, window, cx);
                    if let Some(naming) = &mut self.nav.explorer.naming {
                        naming.maker = Some((panel.clone(), creation.id.clone()));
                    }
                }
            }
            Action::Reveal => self.reveal_in_files(parent, cx),
            Action::Terminal => self.terminal_in(into, cx),
            Action::Cut => self.nav.explorer.clip = Some(Clip { path, cut: true }),
            Action::Copy => self.nav.explorer.clip = Some(Clip { path, cut: false }),
            Action::Paste => self.paste_into(into, cx),
            Action::CopyPath => self.copy_path(&path, false, cx),
            Action::CopyRelativePath => self.copy_path(&path, true, cx),
            Action::Rename => self.start_naming(parent, Some(path), folder, window, cx),
            Action::Delete => self.ask_delete(path, folder, cx),
            Action::Undo => self.undo_file_operation(cx),
        }
        cx.notify();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::ui) fn menu_creations(&self) -> Vec<&str> {
        let menu = self.nav.explorer.menu.as_ref().unwrap();
        menu.creations.iter().map(|(_, c)| c.id.as_str()).collect()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::ui) fn choose_creation(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choose(Action::Extension(at), window, cx);
    }

    fn start_naming(
        &mut self,
        parent: PathBuf,
        rename: Option<PathBuf>,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.nav.query(Field::Files, cx).is_empty() {
            self.nav.clear(Field::Files, cx);
        }
        let text = rename.as_deref().map(leaf).unwrap_or_default();
        self.nav.explorer.name.update(cx, |input, cx| {
            input.clear_query(cx);
            input.type_text(&text, cx);
        });
        self.nav.expanded.extend(
            parent
                .ancestors()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_owned),
        );
        self.nav.explorer.naming = Some(Naming {
            parent,
            rename,
            folder,
            maker: None,
            asked: None,
            error: None,
        });
        self.nav.rebuild("", false);
        let row = self.nav.explorer.naming.as_ref().map(Naming::row);
        if let Some(i) = self
            .nav
            .rows
            .iter()
            .position(|r| Some(&r.path) == row.as_ref())
        {
            self.nav.tree_list.scroll_to_reveal_item(i);
        }
        window.focus(&self.nav.explorer.name.focus_handle(cx), cx);
        cx.notify();
    }

    pub(in crate::ui) fn cancel_naming(&mut self, cx: &mut Context<Self>) {
        if let Some(naming) = self.nav.explorer.naming.take() {
            if let Some(ticket) = naming.asked {
                self.forget_creation(ticket);
            }
            let query = self.nav.query(Field::Files, cx);
            self.nav.rebuild(query, false);
            cx.notify();
        }
    }

    fn naming_error(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(naming) = &mut self.nav.explorer.naming {
            naming.error = Some(error);
            self.nav.remeasure_naming();
            cx.notify();
        }
    }

    /// Enter in the name input.
    pub(in crate::ui) fn commit_naming(&mut self, cx: &mut Context<Self>) {
        let name = self.nav.explorer.name.read(cx).text().to_string();
        let Some(naming) = &self.nav.explorer.naming else {
            return;
        };
        if let Err(error) = check_name(&name) {
            return self.naming_error(name_error(error).into(), cx);
        }
        if let Some((panel, creation)) = naming.maker.clone() {
            if naming.asked.is_some() {
                return;
            }
            let parts = naming.parent.components();
            let parts = parts.map(|part| part.as_os_str().to_string_lossy());
            let folder = parts.collect::<Vec<_>>().join("/");
            self.nav.explorer.tickets += 1;
            let ticket = self.nav.explorer.tickets;
            return match self.ask_creation(&panel, ticket, creation, (folder, name), cx) {
                Ok(()) => {
                    if let Some(naming) = &mut self.nav.explorer.naming {
                        (naming.asked, naming.error) = (Some(ticket), None);
                    }
                    self.nav.remeasure_naming();
                    self.hurry_creation(ticket, cx);
                    cx.notify();
                }
                Err(why) => self.naming_error(why, cx),
            };
        }
        let path = naming.parent.join(&name);
        let request = match &naming.rename {
            Some(old) if *old == path => return self.cancel_naming(cx),
            Some(old) => Request::Relocate(old.clone(), path),
            None => Request::Create(path, naming.folder),
        };
        self.run_explorer(request, cx);
    }

    /// Says so when the program takes too long. The name can be given again.
    fn hurry_creation(&mut self, ticket: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            this.update(cx, |v, cx| {
                v.forget_creation(ticket);
                let why = tr("La extensión no contesta", "The extension does not answer");
                v.creation_answered(ticket, Err(why.into()), cx);
            })
            .ok();
        })
        .detach();
    }

    /// The number of the file asked to the program of `panel` that has no answer.
    pub(in crate::ui) fn awaited_creation(&self, panel: &str) -> Option<u64> {
        let naming = self.nav.explorer.naming.as_ref()?;
        naming.maker.as_ref().filter(|maker| maker.0 == panel)?;
        naming.asked
    }

    /// What a program answered to the name it was given with `ticket`.
    pub(in crate::ui) fn creation_answered(
        &mut self,
        ticket: u64,
        answer: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let naming = self.nav.explorer.naming.as_mut();
        let naming = naming.filter(|n| n.asked == Some(ticket));
        let awaited = naming.is_some();
        if let Some(naming) = naming {
            naming.asked = None;
        }
        let path = match answer {
            Ok(path) => PathBuf::from(path),
            // Of one that was given up, nothing is left to tell.
            Err(why) if awaited => return self.naming_error(why, cx),
            Err(_) => return,
        };
        self.evidence.invalidate_after_save();
        self.verdict_epoch += 1;
        let request = Request::Create(path, false);
        self.announce(announcement(&request, None), false, cx);
        if awaited {
            self.nav.explorer.keep = true;
            self.refocus = true;
            self.show_created(&request, cx);
        }
        // The file came from outside: it is listed and what ran is out of date.
        self.invalidate_execution();
        self.outdate_execution();
        self.index_files(cx);
        self.refresh_execution(cx);
    }

    /// Ends the naming of what was created, and opens it when it is a file.
    fn show_created(&mut self, request: &Request, cx: &mut Context<Self>) {
        let Request::Create(path, folder) = request else {
            return;
        };
        self.cancel_naming(cx);
        self.nav.reveal(path, cx);
        if !folder {
            self.browse(path.clone(), None, cx);
        }
    }

    fn paste_into(&mut self, into: PathBuf, cx: &mut Context<Self>) {
        let Some(clip) = &self.nav.explorer.clip else {
            return;
        };
        let source = clip.path.clone();
        if !clip.cut {
            return self.run_explorer(Request::Copy(source, into), cx);
        }
        match check_move(&source, &into) {
            Ok(()) => self.run_explorer(Request::PasteCut(source, into), cx),
            Err(MoveError::SameFolder) => self.nav.explorer.clip = None,
            Err(MoveError::IntoItself) => self.refuse(&Failure::IntoItself, cx),
            Err(MoveError::Outside) => self.refuse(&Failure::Outside, cx),
        }
    }

    /// Drop of a dragged entry: it keeps its name, and nothing happens if that is taken.
    fn move_into(&mut self, source: PathBuf, into: PathBuf, cx: &mut Context<Self>) {
        match check_move(&source, &into) {
            Ok(()) => {
                if let Some(name) = source.file_name() {
                    let to = into.join(name);
                    self.run_explorer(Request::Relocate(source, to), cx);
                }
            }
            Err(MoveError::IntoItself) => self.refuse(&Failure::IntoItself, cx),
            Err(MoveError::SameFolder | MoveError::Outside) => {}
        }
    }

    fn refuse(&mut self, failure: &Failure, cx: &mut Context<Self>) {
        let why = reason(failure);
        let text = localize!("No se pudo completar: {why}", "Could not do that: {why}");
        self.fail(text, cx);
    }

    /// A problem stays in the footer and is also announced.
    pub(in crate::ui) fn fail(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text.clone());
        self.announce(text, true, cx);
    }

    pub(in crate::ui) fn announce(&mut self, text: String, failed: bool, cx: &mut Context<Self>) {
        let explorer = &mut self.nav.explorer;
        explorer.announced += 1;
        let id = explorer.announced;
        explorer.toasts.push(Toast { id, text, failed });
        if explorer.toasts.len() > TOASTS {
            explorer.toasts.remove(0);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_LIFETIME).await;
            this.update(cx, |v, cx| v.dismiss_toast(id, cx)).ok();
        })
        .detach();
        cx.notify();
    }

    fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        self.nav.explorer.toasts.retain(|t| t.id != id);
        cx.notify();
    }

    /// The notices, above the footer in the lower right corner.
    pub(in crate::ui) fn toasts(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let toasts = &self.nav.explorer.toasts;
        let offer = self.lsp_offer(cx);
        if toasts.is_empty() && offer.is_none() {
            return None;
        }
        let stack = div()
            .absolute()
            .right(zpx(16.))
            .bottom(zpx(54.))
            .flex()
            .flex_col()
            .items_end()
            .gap(zpx(8.))
            .children(toasts.iter().map(|toast| {
                let id = toast.id;
                div()
                    .id(("toast", id as usize))
                    .max_w(zpx(420.))
                    .px(zpx(14.))
                    .py(zpx(10.))
                    .bg(rgb(ink::panel()))
                    .border_1()
                    .border_l_4()
                    .border_color(rgb(if toast.failed {
                        ink::amber()
                    } else {
                        ink::blue()
                    }))
                    .rounded(zpx(6.))
                    .shadow_lg()
                    .text_color(rgb(ink::white()))
                    .text_size(zpx(13.))
                    .cursor_pointer()
                    .occlude()
                    .on_click(cx.listener(move |v, _, _, cx| v.dismiss_toast(id, cx)))
                    .child(toast.text.clone())
            }))
            .children(offer);
        Some(gpui::deferred(stack))
    }

    /// The label that follows the pointer while an entry is dragged.
    pub(in crate::ui) fn drag_label(&self) -> Option<impl IntoElement + use<>> {
        let drag = self.nav.explorer.drag.as_ref().filter(|d| d.active)?;
        let into = self.nav.drop_folder_at(drag.at);
        let (hint, allowed) = drop_hint(&drag.source, into.as_deref());
        let label = div()
            .flex()
            .flex_col()
            .px(zpx(10.))
            .py(zpx(6.))
            .bg(rgb(ink::panel()))
            .border_1()
            .border_color(rgb(if allowed { ink::blue() } else { ink::amber() }))
            .rounded(zpx(6.))
            .shadow_lg()
            .text_size(zpx(12.))
            .child(
                div()
                    .text_color(rgb(ink::white()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(leaf(&drag.source)),
            )
            .child(
                div()
                    .text_color(rgb(if allowed { ink::blue() } else { ink::amber() }))
                    .child(hint),
            );
        let at = drag.at + Point::new(zpx(14.), zpx(14.));
        Some(context_menu(at, label))
    }

    /// The entry being dragged, to dim its row.
    pub(super) fn dragged(&self) -> Option<&Path> {
        let drag = self.nav.explorer.drag.as_ref().filter(|d| d.active)?;
        Some(&drag.source)
    }

    /// Whether the unsaved draft is `path` or lies under it.
    fn draft_under(&self, path: &Path, cx: &App) -> bool {
        let Some(root) = self.root.as_ref() else {
            return false;
        };
        let under = root.join(path);
        self.editor
            .iter()
            .chain(&self.windows.parked)
            .any(|d| d.path.starts_with(&under) && d.editor.read(cx).modified())
    }

    fn ask_delete(&mut self, path: PathBuf, folder: bool, cx: &mut Context<Self>) {
        let unsaved = self.draft_under(&path, cx);
        self.ask(
            Pending::Delete {
                path,
                folder,
                unsaved,
            },
            cx,
        );
    }

    /// The confirmed deletion.
    pub(in crate::ui) fn trash_entry(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // So that Ctrl+Z right away brings it back.
        self.nav.explorer.keep = true;
        self.refocus = true;
        self.run_explorer(Request::Trash(path), cx);
    }

    pub(super) fn undo_file_operation(&mut self, cx: &mut Context<Self>) {
        if self.activity != Activity::Idle || self.discard.is_some() {
            return;
        }
        let Some(done) = self.nav.explorer.history.pop() else {
            return;
        };
        if let Done::Created { path, .. } | Done::Copied { path, .. } = &done
            && self.draft_under(path, cx)
        {
            let text = localize!(
                "No se deshizo: {} tiene cambios sin guardar",
                "Not undone: {} has unsaved changes",
                path.display()
            );
            self.fail(text, cx);
            return;
        }
        self.run_explorer(Request::Undo(done), cx);
    }

    /// Runs one operation off the UI thread, then reads the project again.
    fn run_explorer(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        // Like a save: nothing else writes, opens or verifies meanwhile.
        if !self.activity.start(Activity::Saving) {
            if let Request::Undo(done) = request {
                self.nav.explorer.history.push(done);
            }
            let text = tr(
                "Esperá a que termine el guardado o la verificación",
                "Wait for the save or verification to finish",
            );
            self.fail(text.into(), cx);
            return;
        }
        self.confirm_clear = false;
        self.epoch += 1;
        self.invalidate_execution();
        self.outdate_execution();
        let ws = self.workspace;
        let explorer = self.services.explorer.clone();
        let navigation = self.services.navigation.clone();
        let discover = self.services.discover.clone();
        let job = cx.background_executor().spawn(async move {
            let at = root.as_path();
            let done = match &request {
                Request::Create(path, folder) => explorer.create(at, path, *folder).map(Some),
                Request::Relocate(from, to) => explorer.relocate(at, from, to).map(Some),
                Request::PasteCut(from, into) => explorer.move_into(at, from, into).map(Some),
                Request::Copy(from, into) => explorer.copy(at, from, into).map(Some),
                Request::Trash(path) => explorer.trash(at, path).map(Some),
                Request::Undo(done) => explorer.undo(at, done).map(|()| None),
            };
            let targets = discover(at).ok();
            let files = navigation.files(at);
            (request, done, targets, files, explorer.empty_folders(at))
        });
        cx.spawn(async move |this, cx| {
            let (request, done, targets, files, empty) = job.await;
            this.update(cx, |v, cx| {
                // A project change waits for this, so the answer is always for it.
                v.activity = Activity::Idle;
                if v.workspace != ws {
                    return;
                }
                if let Some(targets) = targets {
                    v.retarget(targets);
                }
                v.nav.explorer.empty = empty;
                v.apply_index(files, cx);
                match done {
                    Ok(done) => v.applied(request, done, cx),
                    Err(failure) => v.failed(request, &failure, cx),
                }
                v.refresh_execution(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn failed(&mut self, request: Request, failure: &Failure, cx: &mut Context<Self>) {
        let why = reason(failure);
        if matches!(request, Request::Create(..) | Request::Relocate(..))
            && self.nav.explorer.naming.is_some()
        {
            return self.naming_error(why, cx);
        }
        let text = match request {
            Request::Undo(done) => {
                let name = operation_name(done.operation());
                localize!(
                    "No se pudo deshacer {name}: {why}",
                    "Could not undo {name}: {why}"
                )
            }
            _ => localize!("No se pudo completar: {why}", "Could not do that: {why}"),
        };
        self.fail(text, cx);
    }

    fn applied(&mut self, request: Request, done: Option<Done>, cx: &mut Context<Self>) {
        self.evidence.invalidate_after_save();
        self.verdict_epoch += 1;
        self.announce(announcement(&request, done.as_ref()), false, cx);
        // The name input goes away: the tree takes its keyboard.
        if self.nav.explorer.naming.is_some() {
            self.nav.explorer.keep = true;
            self.refocus = true;
        }
        match (&request, &done) {
            (_, Some(Done::Moved { from, to })) => {
                if matches!(request, Request::PasteCut(..)) {
                    self.nav.explorer.clip = None;
                }
                self.cancel_naming(cx);
                self.follow(from, to, cx);
            }
            (Request::Create(..), _) => self.show_created(&request, cx),
            (_, Some(Done::Copied { path, .. })) => self.nav.reveal(path, cx),
            (Request::Trash(path), _) => self.removed(path, cx),
            (Request::Undo(step), _) => match step {
                Done::Moved { from, to } => self.follow(to, from, cx),
                Done::Created { path, .. } | Done::Copied { path, .. } => self.removed(path, cx),
                Done::Deleted { path, .. } => self.nav.reveal(path, cx),
            },
            _ => {}
        }
        if let Some(done) = done {
            self.nav.explorer.history.push(done);
        }
        self.load_panel(cx);
        if self.nav.has_lean && self.using_catalog() {
            self.load_catalog(cx);
        }
    }

    /// The editor, the clipboard and the open folders follow what moved. The draft stays.
    fn follow(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        if let Some(clip) = &mut self.nav.explorer.clip
            && let Some(path) = rebase(&clip.path, from, to)
        {
            clip.path = path;
        }
        self.nav.expanded = std::mem::take(&mut self.nav.expanded)
            .into_iter()
            .map(|p| rebase(&p, from, to).unwrap_or(p))
            .collect();
        let query = self.nav.query(Field::Files, cx);
        self.nav.rebuild(query, false);
        let Some(root) = self.root.clone() else {
            return;
        };
        let moved = |full: &Path| {
            let relative = full.strip_prefix(&root).ok()?;
            Some(root.join(rebase(relative, from, to)?))
        };
        self.move_pins(moved);
        for window in &mut self.windows.files {
            if let WindowRef::File(file) = window
                && let Some(full) = moved(file)
            {
                *file = full;
            }
        }
        for draft in &mut self.windows.parked {
            if let Some(full) = moved(&draft.path) {
                draft.path = full;
            }
        }
        let Some(draft) = &mut self.editor else {
            return;
        };
        let Some(path) = draft
            .path
            .strip_prefix(&root)
            .ok()
            .and_then(|p| rebase(p, from, to))
        else {
            return;
        };
        draft.path = root.join(&path);
        let full = draft.path.clone();
        self.lsp_open(cx);
        self.current = self.targets.iter().position(|t| t.rust == full);
        self.nav.reveal(&path, cx);
        if self.draft_modified(cx) {
            self.recheck_disk(cx);
            self.request_statements(cx);
        } else {
            self.open_document(self.current, full, None, cx);
        }
    }

    /// Closes what was open under a path that is gone.
    fn removed(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self
            .nav
            .explorer
            .clip
            .as_ref()
            .is_some_and(|c| c.path.starts_with(path))
        {
            self.nav.explorer.clip = None;
        }
        if let Some(root) = &self.root {
            let gone = root.join(path);
            self.windows.files.retain(|w| match w {
                WindowRef::File(file) => !file.starts_with(&gone),
                WindowRef::Diff((_, relative)) => !relative.starts_with(path),
                WindowRef::Tab(_) | WindowRef::Settings | WindowRef::Workspace(_) => true,
            });
            self.windows.parked.retain(|d| !d.path.starts_with(&gone));
        }
        let open = self
            .editor
            .as_ref()
            .zip(self.root.as_ref())
            .is_some_and(|(draft, root)| draft.path.starts_with(root.join(path)));
        if open {
            self.drop_draft(cx);
            self.current = None;
            self.show_review(None, empty_review());
            self.gathered = Default::default();
            self.load_panel(cx);
            self.request_statements(cx);
        }
    }

    /// The review targets after files changed place. Indices move, so what is keyed by them
    /// is read again.
    fn retarget(&mut self, targets: Vec<Target>) {
        self.targets = targets;
        self.index_targets();
        self.analysed.clear();
        self.current = self
            .editor
            .as_ref()
            .and_then(|d| self.targets.iter().position(|t| t.rust == d.path));
    }

    fn copy_path(&mut self, path: &Path, relative: bool, cx: &mut Context<Self>) {
        let text = match &self.root {
            _ if relative && path.as_os_str().is_empty() => ".".into(),
            _ if relative => path.display().to_string(),
            // Joining the empty path would leave a trailing separator.
            Some(root) if path.as_os_str().is_empty() => root.display().to_string(),
            Some(root) => root.join(path).display().to_string(),
            None => return,
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Resolves the real folder off the UI thread, then runs `then` with it.
    fn with_folder(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
        then: fn(&mut Self, PathBuf, &mut Context<Self>),
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let ws = self.workspace;
        let explorer = self.services.explorer.clone();
        let job = cx
            .background_executor()
            .spawn(async move { explorer.folder(&root, &path) });
        cx.spawn(async move |this, cx| {
            let folder = job.await;
            this.update(cx, |v, cx| {
                if v.workspace != ws {
                    return;
                }
                match folder {
                    Ok(folder) => then(v, folder, cx),
                    Err(failure) => {
                        let why = reason(&failure);
                        v.notice = Some(localize!(
                            "No se pudo abrir la carpeta: {why}",
                            "Could not open the folder: {why}"
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reveal_in_files(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.with_folder(folder, cx, |_, folder, cx| cx.open_with_system(&folder));
    }

    fn terminal_in(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.with_folder(folder, cx, |v, folder, cx| {
            v.add_terminal_in(&folder, cx);
            v.nav.explorer.keep = false;
            v.refocus = true;
        });
    }

    pub(super) fn press_row(&mut self, source: PathBuf, at: Point<Pixels>) {
        self.nav.explorer.drag = Some(Drag {
            source,
            from: at,
            at,
            active: false,
        });
    }

    pub(in crate::ui) fn drag_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &mut self.nav.explorer.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.cancel_drag(cx);
            return;
        }
        drag.at = event.position;
        let travel = drag.at - drag.from;
        if !drag.active && f32::from(travel.x).abs().max(f32::from(travel.y).abs()) > SLACK {
            drag.active = true;
            self.nav.explorer.drags += 1;
            self.scroll_while_dragging(cx);
        }
        cx.notify();
    }

    /// Keeps scrolling near an edge even while the pointer rests there.
    fn scroll_while_dragging(&self, cx: &mut Context<Self>) {
        let id = self.nav.explorer.drags;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                let going = this.update(cx, |v, cx| {
                    let live = v.nav.explorer.drags == id;
                    let Some(drag) = v.nav.explorer.drag.as_ref().filter(|d| d.active && live)
                    else {
                        return false;
                    };
                    let view = v.nav.tree_list.viewport_bounds();
                    if drag.at.x >= view.left() && drag.at.x <= view.right() {
                        let speed =
                            edge_speed(drag.at.y.into(), view.top().into(), view.bottom().into());
                        if speed != 0. {
                            v.nav.tree_list.scroll_by(px(speed * FRAME.as_secs_f32()));
                            cx.notify();
                        }
                    }
                    true
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(in crate::ui) fn dragging(&self) -> bool {
        self.nav.explorer.drag.as_ref().is_some_and(|d| d.active)
    }

    pub(in crate::ui) fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        if self.nav.explorer.drag.take().is_some() {
            cx.notify();
        }
    }

    pub(in crate::ui) fn release_drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.nav.explorer.drag.take() else {
            return;
        };
        if drag.active {
            if let Some(into) = self.nav.drop_folder_at(at) {
                self.move_into(drag.source, into, cx);
            }
            cx.notify();
        }
    }

    /// Keys that belong to the explorer. True when nothing else may act on this one.
    pub(super) fn explorer_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let key = event.keystroke.key.as_str();
        if self.dragging() {
            if key == "escape" {
                self.cancel_drag(cx);
            }
            return Some(true);
        }
        let naming = self.nav.explorer.naming.is_some()
            && self.nav.explorer.name.focus_handle(cx).is_focused(window);
        if naming {
            match key {
                "enter" => self.commit_naming(cx),
                "escape" => {
                    self.cancel_naming(cx);
                    window.focus(&self.nav.explorer.focus, cx);
                }
                // Typing goes to the input and to nothing else.
                _ => return Some(false),
            }
            return Some(true);
        }
        let undo = keys::pressed(Command::UndoFile, &event.keystroke);
        if undo && self.nav.explorer.focus.is_focused(window) {
            self.undo_file_operation(cx);
            return Some(true);
        }
        None
    }
}
