//! Language servers: one session per server and workspace, started when a file it serves
//! opens and the project allows it. It gives diagnostics, hover and go to definition.
//! A diagnostic is never verification evidence.
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{App, ClickEvent, Div, FontWeight, Pixels, Point, Stateful, div, prelude::*, rgb};
use pr00fview_core::{
    domain::{completion, diagnostic::Diagnostic, files::claims, panel::Mode},
    ports::lsp::{LanguageSession, Location, Position, SyncError},
};

use super::editor::Mark;
use super::editor::Squiggle;
use super::lint::severity_mark;
use super::settings::zpx;
use super::style::*;
use super::theme::ink;
use super::{Context, Draft, ReviewView, localize, tr};

/// An installed language server: what it is called and which files it serves.
#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub id: String,
    pub name: String,
    pub suffixes: Vec<String>,
}

impl ServerInfo {
    fn handles(&self, file: &Path) -> bool {
        self.suffixes.iter().any(|s| claims(s, file))
    }
}

/// Name under which the server chosen for each file suffix is stored, one `suffix=id` a line.
pub(super) const CHOICE: &str = "lsp-servers";

thread_local! {
    /// Read and written on the GPUI thread only.
    static CHOSEN: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(super) fn set_stored(stored: &str) {
    CHOSEN.set(stored.into());
}

/// What a choice is remembered by: the extension of the file, or its name without one.
fn suffix(file: &Path) -> String {
    match (file.extension(), file.file_name()) {
        (Some(extension), _) => format!(".{}", extension.to_string_lossy()),
        (None, name) => name.map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
    }
}

/// The server chosen for `file`; none stands for all of them.
fn chosen(file: &Path) -> Option<String> {
    let suffix = suffix(file);
    CHOSEN.with_borrow(|stored| {
        stored
            .lines()
            .filter_map(|line| line.split_once('='))
            .find_map(|(of, id)| (of == suffix).then(|| id.to_owned()))
    })
}

/// Typing has to pause this long before the text is sent.
const SYNC_DEBOUNCE: Duration = Duration::from_millis(300);
/// The pointer has to rest this long before the server is asked about it.
const HOVER_DELAY: Duration = Duration::from_millis(500);
/// How often what the servers published is looked at.
const POLL: Duration = Duration::from_millis(200);

enum Slot {
    Starting {
        ticket: u64,
        cancel: Arc<AtomicBool>,
    },
    Running(Arc<dyn LanguageSession>),
    /// Not retried until the permission or the workspace changes.
    Failed(String),
}

/// The open file, as the servers know it.
pub(super) struct Document {
    path: PathBuf,
    /// Relative to the workspace.
    file: PathBuf,
    /// The text last sent: findings and positions are about it.
    synced: String,
    /// Why the draft as it reads now did not reach a server; nothing is applied to it.
    unsent: Option<String>,
    pub(super) findings: Vec<Diagnostic>,
    pub(super) problems: Vec<String>,
}

pub(super) struct Hover {
    pub(super) text: String,
    at: Point<Pixels>,
}

#[derive(Default)]
pub(super) struct Lsp {
    slots: HashMap<String, Slot>,
    ticket: u64,
    /// Servers whose permission is being written: nothing starts them meanwhile.
    blocked: HashSet<String>,
    /// Servers the user would not be asked about again while the app runs.
    pub(super) declined: HashSet<String>,
    pub(super) document: Option<Document>,
    sync_epoch: u64,
    hover_epoch: u64,
    definition_epoch: u64,
    /// The word the pointer is on, as a byte range.
    pointed: Option<(usize, usize)>,
    pub(super) hover: Option<Hover>,
    polling: bool,
    /// Where the list of servers to choose from is open.
    menu: Option<Point<Pixels>>,
}

/// The word around `offset`, or the character there.
fn word(text: &str, offset: usize) -> (usize, usize) {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let offset = offset.min(text.len());
    let Some(after) = text.get(offset..) else {
        return (offset, offset);
    };
    if !after.starts_with(part) {
        return (
            offset,
            offset + after.chars().next().map_or(0, char::len_utf8),
        );
    }
    let start = text[..offset].trim_end_matches(part).len();
    let end = text.len() - after.trim_start_matches(part).len();
    (start, end)
}

fn position(text: &str, offset: usize) -> Position {
    let before = &text.as_bytes()[..offset.min(text.len())];
    let start = before
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |n| n + 1);
    Position {
        line: before.iter().filter(|&&b| b == b'\n').count() + 1,
        column: before.len() - start,
    }
}

impl ReviewView {
    /// The ids of the servers that serve `file`, in order: the chosen one, or all of them
    /// without a choice or when it is no longer installed and on.
    fn servers_for(&self, file: &Path) -> Vec<String> {
        let mut all = self.handlers(file);
        if let Some(id) = chosen(file)
            && self.installed(file).contains(&id)
        {
            all.retain(|other| *other == id);
        }
        all
    }

    /// The servers for `file` that are on and not known to be missing.
    fn installed(&self, file: &Path) -> Vec<String> {
        let mut all = self.handlers(file);
        all.retain(|id| !self.ext.missing.contains_key(id));
        all
    }

    /// The ids of the servers for `file` that are on, in order.
    fn handlers(&self, file: &Path) -> Vec<String> {
        self.services
            .external
            .servers
            .iter()
            .filter(|s| s.handles(file) && self.extension_mode(&s.id) != Mode::Off)
            .map(|s| s.id.clone())
            .collect()
    }

    /// The sessions still answering for `file`, in the servers' order.
    fn sessions_for(&self, file: &Path) -> Vec<Arc<dyn LanguageSession>> {
        self.servers_for(file)
            .iter()
            .filter_map(|id| match self.lsp.slots.get(id) {
                // A dead one must not hold back the others: it only has its problem to tell.
                Some(Slot::Running(session)) if session.problem().is_none() => {
                    Some(session.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// The open draft, when it is the file the servers were told about.
    fn served(&self) -> Option<(&Draft, &Document)> {
        let (draft, document) = (self.editor.as_ref()?, self.lsp.document.as_ref()?);
        (draft.path == document.path).then_some((draft, document))
    }

    /// The draft on screen changed place or is new: tells the servers, starting the ones
    /// allowed here that are not running.
    pub(super) fn lsp_open(&mut self, cx: &mut Context<Self>) {
        let open = self.editor.as_ref().and_then(|draft| {
            let file = draft.path.strip_prefix(self.root.as_ref()?).ok()?;
            let text = draft.editor.read(cx).text().to_owned();
            Some((draft.path.clone(), file.to_owned(), text))
        });
        // Whether a server or a linter of this file still has to be installed.
        if let Some((_, file, _)) = &open
            && self.tools_for(file).next().is_some()
        {
            self.check_tools(cx);
        }
        let Some((path, file, text)) =
            open.filter(|(_, file, _)| !self.servers_for(file).is_empty())
        else {
            self.lsp_leave();
            return;
        };
        if self.lsp.document.as_ref().is_none_or(|d| d.path != path) {
            self.lsp_leave();
            self.lsp.document = Some(Document {
                path,
                file: file.clone(),
                synced: text,
                unsent: None,
                findings: Vec::new(),
                problems: Vec::new(),
            });
        }
        self.lsp_sync(cx);
        self.lsp_start_wanted(cx);
    }

    /// Starts the servers of the open file that are not running.
    pub(super) fn lsp_start_wanted(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.lsp.document.as_ref().map(|d| d.file.clone()) else {
            return;
        };
        for id in self.servers_for(&file) {
            if !self.lsp.slots.contains_key(&id) && !self.lsp.blocked.contains(&id) {
                self.lsp_start(id, cx);
            }
        }
    }

    /// What can be chosen for the open file; nothing when a single server serves it.
    pub(super) fn lsp_choices(&self) -> Vec<String> {
        let Some((_, document)) = self.served() else {
            return Vec::new();
        };
        let installed = self.installed(&document.file);
        if installed.len() > 1 {
            installed
        } else {
            Vec::new()
        }
    }

    /// Serves the open file, and those with its suffix, with `id` alone, or with all.
    pub(super) fn lsp_choose(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let choices = self.lsp_choices();
        let Some(file) = self.lsp.document.as_ref().map(|d| d.file.clone()) else {
            return;
        };
        if choices.is_empty() {
            return;
        }
        let suffix = suffix(&file);
        let stored = CHOSEN.with_borrow(|stored| {
            let mut kept: String = stored
                .lines()
                .filter(|line| line.split_once('=').is_some_and(|(of, _)| of != suffix))
                .map(|line| format!("{line}\n"))
                .collect();
            if let Some(id) = &id {
                kept.push_str(&format!("{suffix}={id}\n"));
            }
            kept
        });
        set_stored(&stored);
        self.persist(CHOICE, stored, cx);
        for other in choices {
            if id.as_ref().is_some_and(|id| *id != other) {
                self.stop_server(&other, cx);
            }
        }
        self.lsp_open(cx);
        cx.notify();
    }

    /// The footer entry, which opens the list when there is something to choose.
    pub(super) fn lsp_entry(&self, status: String, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("lsp-status")
            .min_w_0()
            .flex_shrink(1.)
            .truncate()
            .child(status)
            .when(!self.lsp_choices().is_empty(), |el| {
                el.cursor_pointer()
                    .hover(|s| s.text_color(rgb(ink::white())))
                    .on_click(cx.listener(|v, event: &ClickEvent, _, cx| {
                        v.lsp.menu = Some(event.position());
                        cx.notify();
                    }))
            })
    }

    /// The servers of the open file, to choose one or all.
    pub(super) fn lsp_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let at = self.lsp.menu?;
        let choices = self.lsp_choices();
        let current = chosen(&self.served()?.1.file).filter(|id| choices.contains(id));
        if choices.is_empty() {
            return None;
        }
        let all = (None, tr("Todos", "All").to_owned());
        let servers = choices
            .into_iter()
            .map(|id| (Some(id.clone()), self.server_name(&id).to_owned()));
        let entries = std::iter::once(all)
            .chain(servers)
            .enumerate()
            .map(|(at, (id, name))| {
                let mark = if id == current { "✓ " } else { "   " };
                menu_entry(("lsp-choice", at), format!("{mark}{name}"), true).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.lsp.menu = None;
                        v.lsp_choose(id.clone(), cx);
                    },
                ))
            })
            .collect::<Vec<_>>();
        let panel = menu_panel("lsp-menu")
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.lsp.menu = None;
                cx.notify();
            }))
            .children(entries);
        Some(context_menu(at, panel))
    }

    fn server_name<'a>(&'a self, id: &'a str) -> &'a str {
        let info = self.services.external.servers.iter().find(|s| s.id == id);
        info.map_or(id, |s| s.name.as_str())
    }

    /// Stops the servers that were turned off and starts those of the open file.
    pub(super) fn lsp_apply_activation(&mut self, cx: &mut Context<Self>) {
        let off: Vec<String> = self
            .services
            .external
            .servers
            .iter()
            .filter(|s| !self.active(&s.id))
            .map(|s| s.id.clone())
            .collect();
        for id in off {
            if let Some(session) = self.lsp_remove(&id) {
                cx.background_executor()
                    .spawn(async move { session.stop() })
                    .detach();
            }
        }
        self.lsp_open(cx);
    }

    /// Starts a server again after it was installed.
    pub(super) fn lsp_retry(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lsp_remove(id);
        self.lsp_open(cx);
    }

    /// The servers and then the linters for `file` that are on: id, name and whether it is a
    /// server.
    fn tools_for<'a>(&'a self, file: &'a Path) -> impl Iterator<Item = (&'a str, &'a str, bool)> {
        let external = &self.services.external;
        let servers = external.servers.iter().filter(|s| s.handles(file));
        let linters = external.linters.iter().filter(|l| l.handles(file));
        servers
            .map(|s| (s.id.as_str(), s.name.as_str(), true))
            .chain(linters.map(|l| (l.id.as_str(), l.name.as_str(), false)))
            .filter(|(id, ..)| self.extension_mode(id) != Mode::Off)
    }

    /// The tool of the open file that is not installed and can be, if it was not declined:
    /// id, name, command and whether it is a server.
    pub(super) fn lsp_offered(&self) -> Option<(&str, &str, &str, bool)> {
        let file = &self.editor.as_ref()?.path;
        file.strip_prefix(self.root.as_ref()?).ok()?;
        self.tools_for(file)
            .filter(|(id, ..)| !self.lsp.declined.contains(*id) && !self.lsp.blocked.contains(*id))
            .find_map(|(id, name, server)| {
                let command = self.ext.missing.get(id)?.as_deref()?;
                Some((id, name, command, server))
            })
    }

    /// Asks, at the bottom right, whether to install it. The command is shown first, as it
    /// downloads a program.
    pub(super) fn lsp_offer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (id, name, command, server) = self.lsp_offered()?;
        let installing = self.ext.installing.contains(id);
        let button = |key: &'static str, label: &'static str, reply: Reply| {
            div()
                .id(key)
                .px(zpx(12.))
                .line_height(zpx(26.))
                .rounded(zpx(4.))
                .border_1()
                .text_color(rgb(reply.color()))
                .border_color(rgb(reply.color()))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(label)
        };
        let (yes, no) = (id.to_owned(), id.to_owned());
        let title = match server {
            true => localize!(
                "¿Instalar el servidor de lenguaje de {name}?",
                "Install the {name} language server?"
            ),
            false => localize!("¿Instalar el linter {name}?", "Install the {name} linter?"),
        };
        Some(
            div()
                .id("lsp-offer")
                .w(zpx(380.))
                .flex()
                .flex_col()
                .gap(zpx(8.))
                .px(zpx(14.))
                .py(zpx(10.))
                .bg(rgb(ink::panel()))
                .border_1()
                .border_l_4()
                .border_color(rgb(ink::blue()))
                .rounded(zpx(6.))
                .shadow_lg()
                .occlude()
                .text_size(zpx(13.))
                .text_color(rgb(ink::white()))
                .child(title)
                .child(
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(command.to_owned()),
                )
                .child(match installing {
                    true => row().child(tr("Instalando…", "Installing…")),
                    false => row()
                        .gap(zpx(8.))
                        .child(
                            button(
                                "lsp-offer-install",
                                tr("Instalar", "Install"),
                                Reply::Accept,
                            )
                            .on_click(cx.listener(
                                move |v, _, _, cx| {
                                    // The command was on screen: this press is the second.
                                    v.ext.confirming = Some(yes.clone());
                                    v.install_tool(&yes, cx);
                                },
                            )),
                        )
                        .child(
                            button("lsp-offer-later", tr("Ahora no", "Not now"), Reply::Cancel)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.lsp.declined.insert(no.clone());
                                    cx.notify();
                                })),
                        ),
                }),
        )
    }

    /// The file on screen is left: the servers forget it and late answers are dropped.
    pub(super) fn lsp_leave(&mut self) {
        self.lsp.sync_epoch += 1;
        self.lsp.definition_epoch += 1;
        self.lsp_hide_hover();
        if let Some(document) = self.lsp.document.take() {
            for session in self.sessions_for(&document.file) {
                session.close(&document.file);
            }
        }
    }

    /// Sends the draft as it reads now.
    fn lsp_sync(&mut self, cx: &mut Context<Self>) {
        let Some((draft, document)) = self.served() else {
            return;
        };
        let (text, file) = (
            draft.editor.read(cx).text().to_owned(),
            document.file.clone(),
        );
        let (mut unsent, mut busy) = (None, false);
        for session in self.sessions_for(&file) {
            match session.sync(&file, &text) {
                Ok(()) => {}
                Err(SyncError::Busy) => {
                    busy = true;
                    unsent = Some(
                        tr(
                            "El servidor todavía no recibe el texto",
                            "The server has not taken the text yet",
                        )
                        .to_owned(),
                    );
                }
                // One that just died says why in `problem`; the text is not at fault.
                Err(SyncError::Refused(why)) => {
                    if session.problem().is_none() {
                        unsent = Some(why);
                    }
                }
            }
        }
        if let Some(document) = &mut self.lsp.document {
            if unsent.is_none() && document.synced != text {
                document.synced = text;
                // The margin hides its marks until this moment, whatever the findings say.
                cx.notify();
            }
            document.unsent = unsent;
        }
        if busy {
            self.lsp_sync_later(cx);
        }
        self.lsp_refresh(cx);
    }

    /// Sends the draft after a pause; a newer request replaces this one.
    fn lsp_sync_later(&mut self, cx: &mut Context<Self>) {
        self.lsp.sync_epoch += 1;
        let epoch = self.lsp.sync_epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SYNC_DEBOUNCE).await;
            this.update(cx, |v, cx| {
                if v.lsp.sync_epoch == epoch {
                    v.lsp_sync(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Every edit: what was asked is stale, and the text goes out after a pause.
    pub(super) fn lsp_edited(&mut self, cx: &mut Context<Self>) {
        if self.lsp.document.is_none() {
            return;
        }
        self.lsp_hide_hover();
        self.lsp.definition_epoch += 1;
        self.lsp_sync_later(cx);
    }

    /// The draft was written to disk.
    pub(super) fn lsp_saved(&mut self, cx: &mut Context<Self>) {
        self.lsp_sync(cx);
        if let Some((_, document)) = self.served()
            && document.unsent.is_none()
        {
            for session in self.sessions_for(&document.file) {
                session.saved(&document.file);
            }
        }
    }

    fn lsp_start(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.lsp.ticket += 1;
        let ticket = self.lsp.ticket;
        let cancel: Arc<AtomicBool> = Arc::default();
        self.lsp.slots.insert(
            id.clone(),
            Slot::Starting {
                ticket,
                cancel: cancel.clone(),
            },
        );
        let (serve, allowed) = (
            self.services.external.serve.clone(),
            self.services.external.allowed.clone(),
        );
        let wanted = id.clone();
        let job = cx.background_executor().spawn(async move {
            // Without permission nothing is even asked to start.
            if cancel.load(Ordering::Relaxed) || !allowed(&root).contains(&wanted) {
                return Ok(None);
            }
            let server = serve(&root).into_iter().find(|s| s.id() == wanted);
            server.map(|s| s.start(&cancel)).transpose()
        });
        cx.spawn(async move |this, cx| {
            let started = job.await;
            this.update(cx, |v, cx| {
                let wanted = matches!(
                    v.lsp.slots.get(&id),
                    Some(Slot::Starting { ticket: t, .. }) if *t == ticket
                );
                if !wanted {
                    if let Ok(Some(session)) = started {
                        cx.background_executor()
                            .spawn(async move { session.stop() })
                            .detach();
                    }
                    return;
                }
                match started {
                    Ok(Some(session)) => {
                        v.lsp.slots.insert(id, Slot::Running(Arc::from(session)));
                        v.lsp_sync(cx);
                        v.lsp_poll(cx);
                    }
                    Ok(None) => {
                        v.lsp.slots.remove(&id);
                    }
                    Err(error) => {
                        v.lsp.slots.insert(id, Slot::Failed(error));
                        v.lsp_refresh(cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The language servers of the workspace, for the footer; none when there are none.
    pub(super) fn lsp_status(&self) -> Option<String> {
        let mut states: Vec<(&str, String)> = self
            .lsp
            .slots
            .iter()
            .map(|(id, slot)| {
                let name = self.server_name(id);
                let note = match slot {
                    Slot::Starting { .. } => tr(" (iniciando…)", " (starting…)"),
                    Slot::Running(session) if session.problem().is_none() => "",
                    Slot::Running(_) | Slot::Failed(_) => tr(" (falló)", " (failed)"),
                };
                (id.as_str(), format!("{name}{note}"))
            })
            .collect();
        states.sort();
        let mut states: Vec<String> = states.into_iter().map(|(_, state)| state).collect();
        // A chosen server that is not allowed here would take the way back with it.
        if states.is_empty()
            && !self.lsp_choices().is_empty()
            && let Some(id) = self.served().and_then(|(_, d)| chosen(&d.file))
        {
            let name = self.server_name(&id);
            states.push(format!("{name}{}", tr(" (sin iniciar)", " (not running)")));
        }
        (!states.is_empty()).then(|| format!("LSP: {}", states.join(", ")))
    }

    /// Takes up what the servers published and why any of them stopped.
    fn lsp_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.lsp.document.as_ref().map(|d| d.file.clone()) else {
            return;
        };
        let (mut findings, mut problems) = (Vec::new(), Vec::new());
        for id in self.servers_for(&file) {
            match self.lsp.slots.get(&id) {
                Some(Slot::Running(session)) => match session.problem() {
                    Some(why) => problems.push(why),
                    None => findings.extend(session.diagnostics(&file)),
                },
                Some(Slot::Failed(why)) => problems.push(why.clone()),
                _ => {}
            }
        }
        findings.sort_by_key(|d| (d.line, d.severity));
        if let Some(why) = self.lsp.document.as_ref().and_then(|d| d.unsent.clone()) {
            findings.clear();
            if !problems.contains(&why) {
                problems.push(why);
            }
        }
        if let Some(document) = &mut self.lsp.document
            && (document.findings != findings || document.problems != problems)
        {
            (document.findings, document.problems) = (findings, problems);
            cx.notify();
        }
    }

    /// Looks at the sessions while there is any.
    fn lsp_poll(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.lsp.polling, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let again = this.update(cx, |v, cx| {
                    v.lsp_refresh(cx);
                    v.lsp.polling = v.lsp.slots.values().any(|s| matches!(s, Slot::Running(_)));
                    v.lsp.polling
                });
                if !matches!(again, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Takes one server out; the caller stops the session it returns.
    fn lsp_remove(&mut self, id: &str) -> Option<Arc<dyn LanguageSession>> {
        match self.lsp.slots.remove(id)? {
            Slot::Starting { cancel, .. } => {
                cancel.store(true, Ordering::Relaxed);
                None
            }
            Slot::Running(session) => Some(session),
            Slot::Failed(_) => None,
        }
    }

    /// Stops one server, off the UI thread.
    pub(super) fn stop_server(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lsp_hide_hover();
        self.lsp.definition_epoch += 1;
        if let Some(session) = self.lsp_remove(id) {
            cx.background_executor()
                .spawn(async move { session.stop() })
                .detach();
        }
        self.lsp_refresh(cx);
    }

    /// Stops every server, off the UI thread: the workspace is being left.
    pub(super) fn stop_servers(&mut self, cx: &mut Context<Self>) {
        self.lsp_leave();
        self.lsp.menu = None;
        self.lsp.blocked.clear();
        let ids: Vec<String> = self.lsp.slots.keys().cloned().collect();
        for id in ids {
            self.stop_server(&id, cx);
        }
    }

    /// Kills the server processes, before returning, when the window releases the view and
    /// when the app quits. Neither can go through the sessions: a request in flight keeps
    /// them alive, and GPUI releases the view before the quit observers run.
    pub(super) fn guard_servers(&mut self, cx: &mut Context<Self>) {
        let kill = self.services.external.kill_servers.clone();
        let released = kill.clone();
        cx.on_release(move |_, _| released()).detach();
        let app: &App = cx;
        app.on_app_quit(move |_| {
            kill();
            async {}
        })
        .detach();
    }

    /// The permission of `id` is being written: it stops and waits.
    pub(super) fn lsp_block(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lsp.blocked.insert(id.to_owned());
        self.stop_server(id, cx);
    }

    /// The permission of `id` was written.
    pub(super) fn lsp_unblock(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lsp.blocked.remove(id);
        self.lsp_open(cx);
    }

    fn lsp_hide_hover(&mut self) {
        self.lsp.hover_epoch += 1;
        self.lsp.pointed = None;
        self.lsp.hover = None;
    }

    /// The pointer is over byte `offset` of the draft, at `at` in the window; `None` when
    /// it is over no text.
    pub(super) fn lsp_pointed(
        &mut self,
        pointed: Option<(usize, Point<Pixels>)>,
        cx: &mut Context<Self>,
    ) {
        let over = pointed.and_then(|(offset, at)| {
            let (draft, _) = self.served()?;
            Some((offset, at, word(draft.editor.read(cx).text(), offset)))
        });
        if over.map(|o| o.2) == self.lsp.pointed {
            return;
        }
        let shown = self.lsp.hover.is_some();
        self.lsp_hide_hover();
        if shown {
            cx.notify();
        }
        let Some((offset, at, word)) = over else {
            return;
        };
        self.lsp.pointed = Some(word);
        let epoch = self.lsp.hover_epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_DELAY).await;
            let Ok(Some((sessions, file, position))) = this.update(cx, |v, cx| {
                if v.lsp.hover_epoch != epoch {
                    return None;
                }
                v.lsp_sync(cx);
                let (_, document) = v.served()?;
                if document.unsent.is_some() {
                    return None;
                }
                Some((
                    v.sessions_for(&document.file),
                    document.file.clone(),
                    position(&document.synced, offset),
                ))
            }) else {
                return;
            };
            let answer = cx
                .background_executor()
                .spawn(async move {
                    // A server that cannot answer a hover is quiet: it is not a failure to
                    // interrupt the reading with.
                    sessions
                        .iter()
                        .find_map(|s| s.hover(&file, position).ok().flatten())
                })
                .await;
            this.update(cx, |v, cx| {
                if v.lsp.hover_epoch != epoch {
                    return;
                }
                v.lsp.hover = answer.map(|text| Hover { text, at });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Go to where what is at byte `offset` of the draft is defined.
    pub(super) fn lsp_definition(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.lsp_sync(cx);
        self.lsp_hide_hover();
        let served = self.served();
        if served
            .is_none_or(|(_, d)| self.sessions_for(&d.file).is_empty() && d.problems.is_empty())
        {
            self.declaration_here(offset, cx);
            return;
        }
        let Some((_, document)) = self.served() else {
            return;
        };
        if let Some(why) = &document.unsent {
            self.notice = Some(why.clone());
            cx.notify();
            return;
        }
        let (file, at) = (document.file.clone(), position(&document.synced, offset));
        let sessions = self.sessions_for(&file);
        if sessions.is_empty() {
            // Every server of this file stopped: say why instead of doing nothing.
            if let Some(why) = document.problems.first() {
                self.notice = Some(why.clone());
                cx.notify();
            }
            return;
        }
        self.lsp.definition_epoch += 1;
        let (epoch, workspace) = (self.lsp.definition_epoch, self.session.workspace());
        let job = cx.background_executor().spawn(async move {
            let mut failed = None;
            for session in sessions {
                match session.definition(&file, at) {
                    Ok(Some(found)) => return Ok(Some(found)),
                    Ok(None) => {}
                    Err(error) => failed = Some(error),
                }
            }
            failed.map_or(Ok(None), Err)
        });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                if v.lsp.definition_epoch != epoch || v.session.workspace() != workspace {
                    return;
                }
                v.show_definition(found, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Has the word underlined when going to its definition would lead somewhere.
    pub(super) fn lsp_link(&mut self, word: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref().map(|draft| draft.editor.clone()) else {
            return;
        };
        let leads = self.leads_somewhere(word.clone(), cx);
        cx.spawn(async move |_, cx| {
            if leads.await {
                editor.update(cx, |e, cx| e.link(word, cx));
            }
        })
        .detach();
    }

    /// Whether going to the definition of `word` of the draft would lead somewhere.
    pub(super) fn leads_somewhere(
        &mut self,
        word: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> gpui::Task<bool> {
        self.lsp_sync(cx);
        let Some(draft) = self.editor.as_ref() else {
            return gpui::Task::ready(false);
        };
        let served = self.served().and_then(|(_, document)| {
            let sessions = self.sessions_for(&document.file);
            (!sessions.is_empty() && document.unsent.is_none()).then(|| {
                let at = position(&document.synced, word.start);
                (sessions, document.file.clone(), at)
            })
        });
        let Some((sessions, file, at)) = served else {
            let text = draft.editor.read(cx).text();
            return gpui::Task::ready(completion::declaration(text, word.start).is_some());
        };
        cx.background_executor().spawn(async move {
            sessions
                .iter()
                .any(|s| matches!(s.definition(&file, at), Ok(Some(_))))
        })
    }

    /// Whether a running server of the open file can rename.
    pub(super) fn lsp_renames(&self) -> bool {
        self.served().is_some_and(|(_, d)| {
            d.unsent.is_none() && self.sessions_for(&d.file).iter().any(|s| s.renames())
        })
    }

    /// Asks the first server that renames for the new texts and puts them in the drafts.
    pub(super) fn lsp_rename(&mut self, offset: usize, name: String, cx: &mut Context<Self>) {
        self.lsp_sync(cx);
        let Some((_, document)) = self.served() else {
            return;
        };
        let session = self
            .sessions_for(&document.file)
            .into_iter()
            .find(|s| s.renames());
        let (Some(session), None) = (session, &document.unsent) else {
            return;
        };
        let (file, at) = (document.file.clone(), position(&document.synced, offset));
        let workspace = self.session.workspace();
        let job = cx
            .background_executor()
            .spawn(async move { session.rename(&file, at, &name) });
        cx.spawn(async move |this, cx| {
            let changes = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != workspace {
                    return;
                }
                match changes {
                    Ok(changes) => v.apply_rename(changes, cx),
                    Err(why) => {
                        v.notice = Some(why);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Without a server, the declaration is looked for in the file itself.
    fn declaration_here(&mut self, offset: usize, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref().map(|draft| draft.editor.clone()) else {
            return;
        };
        let text = editor.read(cx).text();
        match completion::declaration(text, offset) {
            Some(at) => {
                let at = position(text, at);
                editor.update(cx, |e, cx| {
                    e.go_to_in(at.line - 1, at.column..at.column, cx);
                    e.flash(cx);
                });
            }
            None => {
                self.notice = Some(
                    tr(
                        "Sin definición en este archivo: para buscar en el proyecto, permití un language server en Extensiones",
                        "No definition in this file: to search the project, allow a language server in Extensions",
                    )
                    .into(),
                );
            }
        }
        cx.notify();
    }

    /// Asks the servers what could be written at `offset` and hands it to the editor.
    pub(super) fn lsp_completion(&mut self, offset: usize, request: u64, cx: &mut Context<Self>) {
        self.lsp_sync(cx);
        let Some((draft, document)) = self.served() else {
            return;
        };
        let sessions = self.sessions_for(&document.file);
        if sessions.is_empty() || document.unsent.is_some() {
            return;
        }
        let editor = draft.editor.clone();
        let (file, at) = (document.file.clone(), position(&document.synced, offset));
        let job = cx.background_executor().spawn(async move {
            // A server that cannot answer is quiet: the words of the file are still offered.
            sessions
                .iter()
                .flat_map(|s| s.completion(&file, at).unwrap_or_default())
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |_, cx| {
            let offered = job.await;
            editor.update(cx, |e, cx| e.offer(request, offered, cx));
        })
        .detach();
    }

    fn show_definition(&mut self, found: Result<Option<Location>, String>, cx: &mut Context<Self>) {
        match found {
            Ok(Some(Location { path, at })) if path.is_relative() => {
                self.browse_definition(path, at.line, at.column, cx);
            }
            Ok(Some(Location { path, .. })) => {
                let path = path.display();
                self.notice = Some(localize!(
                    "La definición está fuera del workspace: {path}",
                    "The definition is outside the workspace: {path}"
                ));
            }
            Ok(None) => {
                self.notice = Some(tr("Sin definición", "No definition").into());
            }
            Err(error) => self.notice = Some(error),
        }
        cx.notify();
    }

    /// What to underline in the draft, errors first, while it is the text the server has.
    pub(super) fn lsp_squiggles(&self, draft: &Draft, cx: &gpui::App) -> Vec<Squiggle> {
        let editor = draft.editor.read(cx);
        let Some(document) = self.lsp.document.as_ref().filter(|d| {
            !d.findings.is_empty()
                && d.path == draft.path
                && d.unsent.is_none()
                && d.synced == editor.text()
        }) else {
            return Vec::new();
        };
        let mut findings: Vec<_> = document.findings.iter().collect();
        findings.sort_by_key(|d| d.severity);
        findings
            .into_iter()
            .map(|found| {
                let (from, to) = found.columns.unwrap_or((0, usize::MAX));
                Squiggle {
                    line: found.line.saturating_sub(1),
                    from,
                    to,
                    color: severity_mark(found.severity).1,
                }
            })
            .collect()
    }

    /// Adds the findings to the margin while the draft is the text the server has. A line
    /// that already has a mark keeps it.
    pub(super) fn lsp_marks(&self, draft: &Draft, cx: &gpui::App, marks: &mut Vec<Option<Mark>>) {
        let editor = draft.editor.read(cx);
        let Some(document) = self.lsp.document.as_ref().filter(|d| {
            !d.findings.is_empty()
                && d.path == draft.path
                && d.unsent.is_none()
                && d.synced == editor.text()
        }) else {
            return;
        };
        let lines = editor.line_count();
        if marks.len() < lines {
            marks.resize(lines, None);
        }
        for found in &document.findings {
            if let Some(mark @ None) = marks.get_mut(found.line - 1) {
                let (glyph, color) = severity_mark(found.severity);
                *mark = Some(Mark {
                    glyph,
                    color,
                    active: false,
                    function: None,
                });
            }
        }
    }

    /// The list under the editor; nothing without findings or problems.
    pub(super) fn lsp_panel(&self, draft: &Draft) -> Option<Stateful<Div>> {
        let document = self.lsp.document.as_ref().filter(|d| {
            d.path == draft.path && !(d.findings.is_empty() && d.problems.is_empty())
        })?;
        let count = document.findings.len();
        let file = document.file.display().to_string();
        let editor = draft.editor.clone();
        Some(
            div()
                .id("lsp-panel")
                .flex_none()
                .max_h(zpx(140.))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(rgb(ink::line()))
                .text_size(zpx(12.))
                .line_height(zpx(22.))
                .child(
                    div()
                        .px(zpx(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(localize!(
                            "LSP · {count} diagnósticos",
                            "LSP · {count} diagnostics"
                        )),
                )
                .children(document.problems.iter().map(|problem| {
                    div()
                        .px(zpx(16.))
                        .text_color(rgb(ink::amber()))
                        .child(problem.clone())
                }))
                .children(document.findings.iter().enumerate().map(|(at, found)| {
                    let (glyph, color) = severity_mark(found.severity);
                    let (line, editor) = (found.line, editor.clone());
                    row()
                        .id(("lsp-finding", at))
                        .px(zpx(16.))
                        .gap(zpx(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::selected())))
                        .child(div().w(zpx(10.)).text_color(rgb(color)).child(glyph))
                        .child(
                            div()
                                .text_color(rgb(ink::muted()))
                                .child(format!("{file}:{line}")),
                        )
                        .child(div().flex_1().min_w_0().child(found.message.clone()))
                        .child(
                            div()
                                .text_color(rgb(ink::muted()))
                                .child(found.source.clone()),
                        )
                        .on_click(move |_, _, cx| {
                            editor.update(cx, |e, cx| e.go_to(line - 1, cx));
                        })
                })),
        )
    }

    /// What the server says about what the pointer rests on.
    pub(super) fn lsp_popup(&self) -> Option<Div> {
        let hover = self.lsp.hover.as_ref()?;
        if self.terminals.shown || self.discard.is_some() {
            return None;
        }
        Some(
            div()
                .absolute()
                .left(hover.at.x)
                .top(hover.at.y + zpx(18.))
                .max_w(zpx(520.))
                .max_h(zpx(260.))
                .overflow_hidden()
                .px(zpx(10.))
                .py(zpx(6.))
                .bg(rgb(ink::panel()))
                .border_1()
                .border_color(rgb(ink::line()))
                .rounded(zpx(4.))
                .font_family(self.mono)
                .text_size(zpx(12.))
                .line_height(zpx(18.))
                .child(hover.text.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_lines_from_one_and_columns_in_bytes() {
        let text = "one\né𝄞x\n";
        assert_eq!(position(text, 0), Position { line: 1, column: 0 });
        assert_eq!(position(text, 10), Position { line: 2, column: 6 });
        assert_eq!(word("a foo_1 b", 4), (2, 7));
        assert_eq!(word("a + b", 2), (2, 3));
    }
}
