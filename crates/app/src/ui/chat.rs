//! The Only AI level as its own interface: sessions at the side and, in the main area, the
//! chosen session or a box that starts one. No explorer, editor or review chrome leads here:
//! a path an agent wrote opens to be read, and closing it returns.
use super::ai::Starter;
use super::editor::{Editor, TextChanged};
use super::settings::zpx;
use super::style::*;
use super::terminals::Typed;
use super::theme::{self, Face, ink};
use super::workspaces::{ProjectPath, project_name, wrappable};
use super::{Context, ReviewView, ai, localize, tr, welcome};
use gpui::{
    AppContext, Div, Entity, Focusable, FontWeight, KeystrokeEvent, Stateful, Window, div,
    prelude::*, rgb,
};
use pr00fview_core::domain::agent::{
    Agent, AiFeature, Experience, first_prompt, first_prompt_line,
};
use pr00fview_core::ports::terminal::{Command, Link};
use std::path::PathBuf;

mod mentions;

/// Projects offered at once, the open one included.
const PROJECTS: usize = 6;

/// A file opened to be read.
struct Reading {
    path: PathBuf,
    /// Its text, or why there is none; neither while it is read.
    text: Option<Result<Entity<Editor>, String>>,
}

pub(super) struct Chat {
    mentions: Option<mentions::Mentions>,
    /// The task being written.
    pub(super) composer: Entity<Editor>,
    /// Where the next session starts; `None` follows the open project.
    pub(super) project: Option<PathBuf>,
    project_focus: gpui::FocusHandle,
    project_cursor: usize,
    project_scroll: gpui::ScrollHandle,
    /// The agent of the next session; `None` follows the default one.
    pub(super) agent: Option<Starter>,
    /// Keep the draft until the new integrated session has taken it.
    submitted: Option<(u64, String)>,
    /// The prompt is being kept: nothing else is sent meanwhile.
    sending: bool,
    reading: Option<Reading>,
}

impl Chat {
    pub(super) fn new(cx: &mut Context<ReviewView>) -> Self {
        let composer = cx.new(Editor::text_box);
        cx.subscribe(&composer, |v, _, _: &TextChanged, cx| v.home_mentions(cx))
            .detach();
        Self {
            composer,
            mentions: None,
            project: None,
            project_focus: cx.focus_handle(),
            project_cursor: 0,
            project_scroll: gpui::ScrollHandle::new(),
            agent: None,
            submitted: None,
            sending: false,
            reading: None,
        }
    }
}

/// The agents that take a first prompt when started.
fn takers() -> impl Iterator<Item = Starter> {
    Starter::all().filter(|s| *s != Starter::Terminal(Agent::Antigravity))
}

impl ReviewView {
    pub(super) fn only_ai(&self) -> bool {
        welcome::experience() == Experience::OnlyAi
    }

    /// A session chosen or started takes the main area from a file being read.
    pub(super) fn chat_leave_file(&mut self) {
        self.chat.reading = None;
    }

    /// Settings are on screen: no session was chosen over them.
    pub(super) fn chat_in_settings(&self) -> bool {
        self.settings_shown() && !self.terminals.shown
    }

    /// Back to the greeting, with the keyboard on the box.
    pub(super) fn chat_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.reading = None;
        self.nav.settings = false;
        self.terminals.shown = false;
        self.terminals.selected = None;
        self.terminals.docked = false;
        self.sync_terminals();
        window.focus(&self.chat.composer.focus_handle(cx), cx);
        cx.notify();
    }

    fn home_mentions(&mut self, cx: &mut Context<Self>) {
        let root = self.chat.project.clone().or_else(|| self.root.clone());
        self.update_mentions(&self.chat.composer.clone(), root, cx);
    }

    fn chat_project(&self) -> PathBuf {
        let chosen = self.chat.project.clone();
        chosen.unwrap_or_else(|| self.new_session_folder())
    }

    fn chat_agent(&self) -> Starter {
        self.chat
            .agent
            .or_else(ai::default_agent)
            .filter(|agent| takers().any(|a| a == *agent))
            .unwrap_or(Starter::Terminal(Agent::ClaudeCode))
    }

    pub(super) fn chat_prompt_taken(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some((_, text)) = self.chat.submitted.take_if(|(id, _)| *id == tab) {
            self.chat.composer.update(cx, |input, cx| {
                if input.text() == text {
                    input.clear_query(cx);
                }
            });
        }
    }

    /// Opens a session with the chosen agent on what is written in the box.
    pub(super) fn chat_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.sending {
            return;
        }
        let written = self.chat.composer.read(cx).text().to_string();
        let Some(prompt) = first_prompt(&written) else {
            if !written.trim().is_empty() {
                self.notice =
                    Some(tr("El texto es demasiado largo", "The text is too long").into());
                cx.notify();
            }
            return;
        };
        if !self.chat_connected(cx) {
            return;
        }
        let (starter, folder) = (self.chat_agent(), self.chat_project());
        let Starter::Terminal(agent) = starter else {
            if !ai::enabled(AiFeature::Agents) {
                return;
            }
            self.nav.settings = false;
            let text = prompt.trim().to_owned();
            let id = self.create_terminal(&folder, Some(starter), Some(text), cx);
            if let Some(session) = self.terminals.sessions.get(id) {
                self.chat.submitted = Some((session.active_tab().id, written));
            }
            self.open_terminal(id, window, cx);
            return;
        };
        let save = self.services.save_prompt;
        let there = folder.clone();
        let kept = cx
            .background_executor()
            .spawn(async move { there.is_dir().then(|| save(&prompt)) });
        self.chat.sending = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let kept = kept.await;
            this.update_in(cx, |v, window, cx| {
                v.chat.sending = false;
                // The service may have been lost while the prompt was saved.
                if !v.chat_connected(cx) {
                    return;
                }
                let kept = match kept {
                    Some(kept) => kept.map_err(|e| e.to_string()),
                    None => {
                        let folder = folder.display();
                        Err(localize!(
                            "la carpeta del proyecto ya no existe: {folder}",
                            "the project folder is gone: {folder}"
                        ))
                    }
                };
                let line = kept.and_then(|file| {
                    let line = file.to_str();
                    let line = line.and_then(|f| first_prompt_line(agent, f, cfg!(windows)));
                    line.ok_or_else(|| {
                        let file = file.display();
                        localize!(
                            "ruta que no se puede escribir: {file}",
                            "unsafe path: {file}"
                        )
                    })
                });
                match line {
                    Ok(line) => {
                        // What was typed meanwhile stays.
                        v.chat.composer.update(cx, |input, cx| {
                            if input.text() == written {
                                input.clear_query(cx);
                            }
                        });
                        v.nav.settings = false;
                        let id = v.add_terminal_in(&folder, cx);
                        v.type_line(Typed {
                            line,
                            reused: false,
                        });
                        v.open_terminal(id, window, cx);
                    }
                    Err(e) => {
                        v.notice = Some(localize!(
                            "No se pudo empezar la sesión: {e}",
                            "Could not start the session: {e}"
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether a session can be typed into; says why not. What is typed in a terminal without
    /// its service is lost, so the text stays in the box.
    fn chat_connected(&mut self, cx: &mut Context<Self>) -> bool {
        if matches!(self.terminals.link, Link::Idle | Link::Connected) {
            return true;
        }
        if matches!(self.terminals.link, Link::Unavailable(_)) {
            self.terminals.command(Command::Connect);
        }
        self.notice = Some(
            tr(
                "El servicio de terminales no está conectado",
                "The terminal service is not connected",
            )
            .into(),
        );
        cx.notify();
        false
    }

    /// Opens a file to be read over the session, on the line named.
    pub(super) fn chat_read(&mut self, path: PathBuf, line: Option<usize>, cx: &mut Context<Self>) {
        self.chat.reading = Some(Reading {
            path: path.clone(),
            text: None,
        });
        let read = self.services.read_disk.clone();
        let asked = path.clone();
        let text = cx.background_executor().spawn(async move { read(&asked) });
        cx.spawn(async move |this, cx| {
            let text = text.await;
            this.update(cx, |v, cx| {
                // Closed or replaced meanwhile.
                let Some(reading) = v.chat.reading.as_mut().filter(|r| r.path == path) else {
                    return;
                };
                reading.text = Some(match text {
                    Ok(text) => Ok(cx.new(|cx| {
                        let mut editor = Editor::read_only(text, cx);
                        if let Some(line) = line {
                            editor.go_to(line.saturating_sub(1), cx);
                        }
                        editor
                    })),
                    Err(e) => Err(e.to_string()),
                });
                v.refocus = true;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn chat_reading(&self) -> Option<&std::path::Path> {
        self.chat.reading.as_ref().map(|r| r.path.as_path())
    }

    fn close_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.reading = None;
        let focus = match self.terminals.shown {
            true => self.terminals.focus.clone(),
            false => self.chat.composer.focus_handle(cx),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Where the keyboard goes when something gave it up.
    pub(super) fn chat_focus(&self, cx: &Context<Self>) -> gpui::FocusHandle {
        match &self.chat.reading {
            Some(Reading {
                text: Some(Ok(editor)),
                ..
            }) => editor.focus_handle(cx),
            _ if self.terminals.shown => self.terminals.focus.clone(),
            _ => self.chat.composer.focus_handle(cx),
        }
    }

    /// Every key of this interface, after its dialogs: nothing opens the editor, the explorer,
    /// a search or a menu. True when the key was taken.
    pub(super) fn chat_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        if self.chat.reading.is_some() {
            let close = key == "escape"
                || super::keys::pressed(
                    pr00fview_core::domain::keymap::Command::CloseWindow,
                    stroke,
                );
            if close {
                self.close_reading(window, cx);
            }
            return close;
        }
        let composer = self.chat.composer.clone();
        if self.chat.project_focus.is_focused(window) {
            let folders = self.chat_folders();
            let count = folders.len();
            let at = self.chat.project_cursor.min(count);
            match key {
                "escape" | "tab" => window.focus(&composer.focus_handle(cx), cx),
                "up" => self.chat.project_cursor = (at + count) % (count + 1),
                "down" => self.chat.project_cursor = (at + 1) % (count + 1),
                "enter" | "space" => {
                    self.chat_home(window, cx);
                    self.chat.project = folders.get(at).map(|(path, _)| path.clone());
                    self.home_mentions(cx);
                    if at == count {
                        self.pick_workspace(cx);
                    }
                }
                _ => return false,
            }
            if self.chat.project_cursor < count {
                self.chat
                    .project_scroll
                    .scroll_to_item(self.chat.project_cursor);
            }
            cx.notify();
            return true;
        }
        let focused = composer.focus_handle(cx).is_focused(window);
        if focused
            && !stroke.modifiers.modified()
            && !stroke.modifiers.shift
            && self.mention_key(&composer, key, cx)
        {
            return true;
        }
        if focused && key == "tab" && !stroke.modifiers.modified() {
            let chosen = self.chat_project();
            self.chat.project_cursor = self
                .chat_folders()
                .iter()
                .position(|(path, _)| *path == chosen)
                .unwrap_or(0);
            self.chat
                .project_scroll
                .scroll_to_item(self.chat.project_cursor);
            window.focus(&self.chat.project_focus, cx);
            cx.notify();
            return true;
        }
        if focused && key == "enter" {
            let held = &stroke.modifiers;
            if held.shift && !held.control && !held.alt && !held.platform {
                composer.update(cx, |input, cx| input.type_text("\n", cx));
                return true;
            }
            if !held.modified() {
                self.chat_send(window, cx);
                return true;
            }
        }
        // Alt and a number pick among the tabs of the session on screen.
        if self.terminals.shown && self.window_keystroke(stroke, window, cx) {
            return true;
        }
        self.terminal_key(event, window, cx) == Some(true)
    }

    /// The whole window of the Only AI level, but for its dialogs.
    pub(super) fn chat_view(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let side = zpx(260.);
        let settings = self.chat_in_settings();
        let main = if let Some(reading) = &self.chat.reading {
            self.chat_reader(reading, cx).into_any_element()
        } else if settings {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(self.settings_view(cx))
                .into_any_element()
        } else if self.terminals.shown {
            let width = f32::from(window.viewport_size().width - side);
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .children(self.terminal_bar(cx))
                .child(self.terminal_view(width, window, cx))
                .into_any_element()
        } else {
            div()
                .id("chat-greeting-scroll")
                .flex()
                .flex_col()
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .child(self.chat_greeting(cx))
                .into_any_element()
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.chat_side(side.into(), settings, window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .children(self.notice.clone().map(|notice| {
                        div()
                            .id("chat-notice")
                            .flex_none()
                            .px(zpx(14.))
                            .py(zpx(4.))
                            .text_color(rgb(ink::amber()))
                            .cursor_pointer()
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.notice = None;
                                cx.notify();
                            }))
                            .child(notice)
                    }))
                    .child(main),
            )
    }

    fn chat_side(
        &self,
        width: gpui::Length,
        settings: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let item = |id: &'static str, mark: Icon, label: &'static str| {
            row()
                .id(id)
                .flex_none()
                .mx(zpx(8.))
                .px(zpx(8.))
                .h(zpx(30.))
                .gap(zpx(8.))
                .rounded(zpx(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::hover())))
                .child(icon(mark, ink::muted()))
                .child(label)
        };
        let column = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .min_h_0()
            .py(zpx(8.))
            .gap(zpx(2.))
            .bg(rgb(ink::panel()))
            .border_r_1()
            .border_color(rgb(ink::line()))
            .child(
                row()
                    .flex_none()
                    .px(zpx(16.))
                    .h(zpx(30.))
                    .gap(zpx(8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(ink::white()))
                    .child(icon(Icon::Logo, ink::white()))
                    .child("Pr00fview"),
            );
        if settings {
            return column
                .child(
                    item("chat-back", Icon::Left, tr("Volver", "Back")).on_click(cx.listener(
                        |v, _, window, cx| {
                            v.nav.settings = false;
                            match v.terminals.selected {
                                Some(id) => v.open_terminal(id, window, cx),
                                None => window.focus(&v.chat_focus(cx), cx),
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(self.settings_categories(cx));
        }
        column
            .child(
                item("chat-new", Icon::Plus, tr("Nueva tarea", "New task"))
                    .on_click(cx.listener(|v, _, window, cx| v.chat_home(window, cx))),
            )
            .child(self.chat_projects(window, cx))
            .child(self.chat_sessions(cx))
            // Declared commands wait here for the user's approval.
            .children(
                self.commands_button(cx)
                    .map(|button| row().flex_none().px(zpx(8.)).child(button)),
            )
            .children(
                self.update_button(cx)
                    .map(|button| row().flex_none().px(zpx(8.)).child(button)),
            )
            .child(
                item("chat-settings", Icon::Settings, tr("Ajustes", "Settings")).on_click(
                    cx.listener(|v, _, window, cx| {
                        v.chat.reading = None;
                        v.show_settings(cx);
                        window.focus(&v.focus, cx);
                    }),
                ),
            )
    }

    /// The open project and the recent ones.
    fn chat_folders(&self) -> Vec<(PathBuf, String)> {
        let name = |path: &std::path::Path| {
            let name = path.file_name().unwrap_or(path.as_os_str());
            name.to_string_lossy().into_owned()
        };
        let open = self.root.iter().map(|root| (root.clone(), name(root)));
        let recent = self.selector.entries.iter();
        let recent = recent
            .filter(|e| Some(&e.root) != self.root.as_ref())
            .map(|e| (e.root.clone(), e.name.clone()));
        let mut folders: Vec<_> = open.chain(recent).take(PROJECTS).collect();
        let chosen = self.chat_project();
        if !chosen.as_os_str().is_empty() && !folders.iter().any(|(path, _)| *path == chosen) {
            folders.truncate(PROJECTS - 1);
            folders.push((chosen.clone(), name(&chosen)));
        }
        folders
            .into_iter()
            .map(|(folder, name)| {
                let label = project_name(&folder, &name);
                (folder, label)
            })
            .collect()
    }

    fn chat_projects(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let chosen = self.chat_project();
        let folders = self.chat_folders().into_iter().enumerate();
        let focus = &self.chat.project_focus;
        let count = folders.len();
        let cursor = focus
            .is_focused(window)
            .then_some(self.chat.project_cursor.min(count));
        let rows = folders.map(|(at, (folder, name))| {
            let path = folder.display().to_string();
            let hint = path.clone();
            let open = Some(&folder) == self.root.as_ref();
            let target = folder == chosen;
            let status = match (open, target) {
                (true, true) => tr("Abierto · Destino de la tarea", "Open · Task destination"),
                (true, false) => tr("Abierto", "Open"),
                (false, true) => tr("Destino de la tarea", "Task destination"),
                _ => "",
            };
            row()
                .id(("chat-project", at))
                .flex_none()
                .mx(zpx(8.))
                .px(zpx(8.))
                .py(zpx(4.))
                .gap(zpx(8.))
                .rounded(zpx(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::hover())))
                .when(target, |el| el.bg(rgb(ink::selected())))
                .when(cursor == Some(at), |el| {
                    el.border_1().border_color(rgb(ink::blue()))
                })
                .tooltip(move |_, cx| cx.new(|_| ProjectPath(hint.clone())).into())
                .child(icon(Icon::Folder, ink::muted()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(name))
                        .when(!status.is_empty(), |el| {
                            el.child(div().text_size(zpx(11.)).child(status))
                        })
                        .when(cursor == Some(at), |el| {
                            el.child(
                                div()
                                    .whitespace_normal()
                                    .text_size(zpx(11.))
                                    .child(wrappable(&path)),
                            )
                        }),
                )
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.chat_home(window, cx);
                    v.chat.project = Some(folder.clone());
                    v.home_mentions(cx);
                }))
        });
        div()
            .flex()
            .flex_col()
            .track_focus(focus)
            .min_h_0()
            .child(
                row()
                    .px(zpx(16.))
                    .h(zpx(28.))
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::muted()))
                    .when(cursor == Some(count), |el| {
                        el.border_1().border_color(rgb(ink::blue()))
                    })
                    .child(div().flex_1().child(tr("Proyectos", "Projects")))
                    .child(
                        plus_button("chat-open-folder", tr("Abrir carpeta…", "Open folder…"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.chat.project = None;
                                v.home_mentions(cx);
                                v.pick_workspace(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("chat-project-list")
                    .track_scroll(&self.chat.project_scroll)
                    .min_h_0()
                    .max_h(zpx(245.))
                    .overflow_y_scroll()
                    .children(rows),
            )
    }

    fn chat_greeting(&self, cx: &mut Context<Self>) -> Div {
        let choice = |id: (&'static str, usize), label: String, on: bool| {
            div()
                .id(id)
                .flex_none()
                .px(zpx(10.))
                .h(zpx(24.))
                .rounded(zpx(12.))
                .border_1()
                .border_color(rgb(if on { ink::blue() } else { ink::line() }))
                .text_size(zpx(12.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::hover())))
                .when(on, |el| el.bg(rgb(ink::selected())))
                .child(label)
        };
        let project = self.chat_project();
        let agent = self.chat_agent();
        let projects = self.chat_folders().into_iter().enumerate();
        let projects = projects.map(|(at, (folder, name))| {
            let hint = folder.display().to_string();
            choice(("chat-in", at), name, folder == project)
                .max_w_full()
                .truncate()
                .tooltip(move |_, cx| cx.new(|_| ProjectPath(hint.clone())).into())
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.chat.project = Some(folder.clone());
                    v.home_mentions(cx);
                    cx.notify();
                }))
        });
        let agents = takers().enumerate().map(|(at, offered)| {
            choice(("chat-agent", at), offered.name().into(), offered == agent).on_click(
                cx.listener(move |v, _, _, cx| {
                    v.chat.agent = Some(offered);
                    cx.notify();
                }),
            )
        });
        let empty = self.chat.composer.read(cx).text().is_empty();
        let focus = self.chat.composer.focus_handle(cx);
        let input = div()
            .id("chat-composer")
            .relative()
            .min_h(zpx(72.))
            .max_h(zpx(240.))
            .overflow_y_scroll()
            .cursor_text()
            .on_mouse_down(gpui::MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
            .child(self.chat.composer.clone())
            .when(empty, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .text_color(rgb(ink::muted()))
                        .child(tr("Describí una tarea…", "Describe a task…")),
                )
            });
        let send = div()
            .id("chat-send")
            .flex_none()
            .px(zpx(14.))
            .h(zpx(28.))
            .rounded(zpx(6.))
            .bg(rgb(ink::selected()))
            .cursor_pointer()
            .text_color(rgb(match empty || self.chat.sending {
                true => ink::disabled(),
                false => ink::white(),
            }))
            .child(tr("Enviar ↵", "Send ↵"))
            .on_click(cx.listener(|v, _, window, cx| v.chat_send(window, cx)));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .p(zpx(24.))
            .gap(zpx(18.))
            .child(sized_icon(Icon::Logo, ink::blue(), 2.5))
            .child(
                div()
                    .text_size(zpx(24.))
                    .line_height(zpx(32.))
                    .text_color(rgb(ink::white()))
                    .child(tr("¿En qué trabajamos?", "What are we working on?")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(zpx(680.))
                    .p(zpx(14.))
                    .gap(zpx(12.))
                    .rounded(zpx(12.))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .bg(rgb(ink::panel()))
                    .relative()
                    .children(self.mention_list(&self.chat.composer, cx))
                    .child(input)
                    .child(div().text_size(zpx(12.)).whitespace_normal().child({
                        let path = wrappable(&project.display().to_string());
                        localize!("Destino de la tarea: {path}", "Task destination: {path}")
                    }))
                    .child(row().flex_wrap().gap(zpx(6.)).children(projects))
                    .child(
                        row()
                            .gap(zpx(8.))
                            .child(
                                row()
                                    .flex_1()
                                    .min_w_0()
                                    .flex_wrap()
                                    .gap(zpx(6.))
                                    .children(agents),
                            )
                            .child(send),
                    ),
            )
    }

    fn chat_reader(&self, reading: &Reading, cx: &mut Context<Self>) -> Div {
        let header = row()
            .flex_none()
            .h(zpx(32.))
            .px(zpx(12.))
            .gap(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(self.mono)
                    .text_size(zpx(12.))
                    .child(reading.path.display().to_string()),
            )
            .child(
                row()
                    .id("chat-close-file")
                    .flex_none()
                    .size(zpx(24.))
                    .justify_center()
                    .rounded(zpx(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::hover_strong())))
                    .child(icon(Icon::Close, ink::muted()))
                    .on_click(cx.listener(|v, _, window, cx| v.close_reading(window, cx))),
            );
        let body: Stateful<Div> = match &reading.text {
            None => div().id("chat-reading"),
            Some(Err(why)) => div()
                .id("chat-unread")
                .p(zpx(14.))
                .text_color(rgb(ink::amber()))
                .child(why.clone()),
            Some(Ok(editor)) => self
                .text_surface(ink::page(), div().flex_1().min_h_0())
                .py(zpx(16.))
                .font_family(theme::family(Face::Text, self.mono))
                .text_size(zpx(theme::text_size(13.)))
                .line_height(zpx(theme::text_line(23.)))
                .child(editor.clone())
                .id("chat-file"),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(header)
            .child(body.flex_1().min_h_0())
    }
}
