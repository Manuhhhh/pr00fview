//! The lists opened over the box and what choosing one of their rows does.
use super::*;
use crate::ui::steps::step_around;
use crate::ui::style::popup;

/// A list opened with a button or a command: it belongs to its tab and to what the box
/// held then, so writing or changing tab closes it.
pub(super) struct Opened {
    pub(super) tab: u64,
    pub(super) draft: String,
    pub(super) menu: Menu,
}

/// A list opened over the box. The commands of what is typed need none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Menu {
    Resume,
    Model,
    Effort,
    Mode,
    /// The statistics of the context and of the tokens; it has no rows.
    Context,
}

/// What a row of a list does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
    New,
    Undo,
    Open(Menu),
    Resume(String),
    Tune(Option<String>, Option<String>),
    /// How permissions are asked from now on.
    Mode(&'static str),
    /// A command of the agent's own, written in the box to be sent to it.
    Write(String),
}

struct Choosable {
    name: String,
    about: String,
    act: Act,
}

fn choosable(name: impl Into<String>, about: impl Into<String>, act: Act) -> Choosable {
    Choosable {
        name: name.into(),
        about: about.into(),
        act,
    }
}

/// The permission modes offered and what they are called; none skips every permission.
pub(in crate::ui) fn modes() -> [(&'static str, &'static str, &'static str); 4] {
    [
        (
            "default",
            tr("Preguntar", "Ask"),
            tr("Pide permiso antes de actuar", "Asks before it acts"),
        ),
        (
            "acceptEdits",
            tr("Aceptar ediciones", "Accept edits"),
            tr("Edita archivos sin preguntar", "Edits files without asking"),
        ),
        (
            "plan",
            tr("Plan", "Plan"),
            tr(
                "Planifica sin cambiar nada",
                "Plans without changing anything",
            ),
        ),
        (
            YOLO,
            "YOLO",
            tr(
                "Acepta todo sin preguntar, también borrar y ejecutar",
                "Accepts everything without asking, deleting and running included",
            ),
        ),
    ]
}

/// The commands Pr00fview answers itself, and then the agent's own, that hold `typed`.
fn commands(c: &Conversation, typed: &str, claude: bool) -> Vec<Choosable> {
    let mut own = vec![
        (
            "new",
            tr(
                "Empieza una conversación nueva",
                "Starts a new conversation",
            ),
            Act::New,
        ),
        ("clear", tr("Igual que /new", "Same as /new"), Act::New),
        (
            "undo",
            tr(
                "Vuelve atrás en la conversación",
                "Goes back in the conversation",
            ),
            Act::Undo,
        ),
        (
            "resume",
            tr(
                "Continúa una conversación anterior",
                "Continues a past conversation",
            ),
            Act::Open(Menu::Resume),
        ),
        (
            "model",
            tr("Elige el modelo", "Chooses the model"),
            Act::Open(Menu::Model),
        ),
        (
            "effort",
            tr("Elige cuánto razona", "Chooses the effort"),
            Act::Open(Menu::Effort),
        ),
        (
            "tokens",
            tr(
                "Muestra el uso de contexto y tokens",
                "Shows the use of context and tokens",
            ),
            Act::Open(Menu::Context),
        ),
        (
            "permissions",
            tr("Elige cómo pide permiso", "Chooses how it asks permission"),
            Act::Open(Menu::Mode),
        ),
    ];
    if !claude {
        own.retain(|(_, _, act)| !matches!(act, Act::Open(Menu::Resume | Menu::Mode)));
    }
    let theirs = c
        .commands
        .iter()
        .filter(|command| !own.iter().any(|(name, ..)| *name == command.name))
        .map(|command| {
            let act = Act::Write(command.name.clone());
            choosable(format!("/{}", command.name), command.about.clone(), act)
        });
    let typed = typed.to_lowercase();
    let holds = |row: &Choosable| row.name[1..].to_lowercase().contains(&typed);
    let mut rows: Vec<_> = own
        .iter()
        .map(|(name, about, act)| choosable(format!("/{name}"), *about, act.clone()))
        .chain(theirs)
        .filter(holds)
        .collect();
    // Those that start with what was typed go first.
    rows.sort_by_key(|row| {
        let name = row.name[1..].to_lowercase();
        (name != typed, !name.starts_with(&typed))
    });
    rows
}

impl ReviewView {
    /// The rows of the list to show: the one that was opened, else the commands for what is
    /// being typed.
    fn chat_rows(&self, cx: &App) -> Vec<Choosable> {
        let Some((tab, c, input)) = self.chat_talk() else {
            return Vec::new();
        };
        let claude = self.terminals.sessions.integrated_agent(tab) == Some(Agent::ClaudeCode);
        let talks = &self.terminals.talks;
        let marked = |on: bool, name: &str| match on {
            true => format!("✓ {name}"),
            false => name.to_owned(),
        };
        let draft = input.read(cx).text();
        match self.chat_opened(tab, draft) {
            Some(Menu::Resume) => talks
                .past
                .iter()
                .map(|past| choosable(past.title.clone(), "", Act::Resume(past.id.clone())))
                .collect(),
            Some(Menu::Model) => {
                let typed = talks.search.to_lowercase();
                let selected = c.model_in_use();
                c.models
                    .iter()
                    .filter(|model| {
                        model.name.to_lowercase().contains(&typed)
                            || model.id.to_lowercase().contains(&typed)
                    })
                    .map(|model| {
                        let on = selected.is_some_and(|m| m.id == model.id);
                        choosable(
                            marked(on, &model.name),
                            &model.id,
                            Act::Tune(Some(model.id.clone()), None),
                        )
                    })
                    .collect()
            }
            Some(Menu::Effort) => c
                .efforts()
                .iter()
                .map(|level| choosable(level.clone(), "", Act::Tune(None, Some(level.clone()))))
                .collect(),
            Some(Menu::Mode) => modes()
                .into_iter()
                .map(|(id, name, about)| {
                    let on = c.options.mode.as_deref().unwrap_or("default") == id;
                    let act = Act::Mode(id);
                    choosable(marked(on, name), about, act)
                })
                .collect(),
            Some(Menu::Context) => Vec::new(),
            None => {
                let text = input.read(cx).text();
                let typed = text
                    .strip_prefix('/')
                    .filter(|t| !t.contains(char::is_whitespace));
                match typed {
                    Some(typed) if talks.hidden.as_deref() != Some(text) => {
                        commands(&c, typed, claude)
                    }
                    _ => Vec::new(),
                }
            }
        }
    }

    /// The list opened in `tab` while its box still holds what it held then.
    pub(super) fn chat_opened(&self, tab: u64, draft: &str) -> Option<Menu> {
        let opened = self.terminals.talks.menu.as_ref()?;
        (opened.tab == tab && opened.draft == draft).then_some(opened.menu)
    }

    /// The row the keys are on; the first one once something else is typed.
    fn chosen(&self, draft: &str) -> usize {
        let chosen = &self.terminals.talks.chosen;
        match chosen.1 == draft {
            true => chosen.0,
            false => 0,
        }
    }

    pub(in crate::ui) fn chat_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        let Some((tab, c, input)) = self.chat_talk() else {
            return;
        };
        if matches!(menu, Menu::Resume | Menu::Mode)
            && self.terminals.sessions.integrated_agent(tab) != Some(Agent::ClaudeCode)
        {
            return;
        }
        let draft = input.read(cx).text().to_owned();
        let menu = (self.chat_opened(tab, &draft) != Some(menu)).then_some(menu);
        let talks = &mut self.terminals.talks;
        talks.menu = menu.map(|menu| Opened {
            tab,
            draft: draft.clone(),
            menu,
        });
        talks.chosen = Default::default();
        talks.search.clear();
        // The slider opens with its knob on the level in use.
        if menu == Some(Menu::Effort) {
            let level = c
                .efforts()
                .iter()
                .position(|level| Some(level.as_str()) == c.effort_in_use());
            self.terminals.talks.chosen = (level.unwrap_or(0), draft);
        }
        cx.notify();
        let folder = self.terminals.current_tab().and_then(|tab| {
            let mut all = self.terminals.sessions.all().iter();
            let session = all.find(|s| s.tabs.iter().any(|t| t.id == tab.id))?;
            Some(session.cwd.clone())
        });
        let (Some(folder), Some(Menu::Resume)) = (folder, menu) else {
            return;
        };
        self.terminals.talks.past.clear();
        let past = self.services.past_sessions;
        let read = cx.background_executor().spawn(async move { past(&folder) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |v, cx| {
                v.terminals.talks.past = read;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Does what the row at `at`, or the one the keys are on, says. False when no list is
    /// shown, so what was typed is sent as written.
    pub(in crate::ui) fn chat_choose(&mut self, at: Option<usize>, cx: &mut Context<Self>) -> bool {
        let mut rows = self.chat_rows(cx);
        let Some((tab, c, input)) = self.chat_talk() else {
            return false;
        };
        if rows.is_empty() {
            return false;
        }
        let at = at.unwrap_or_else(|| self.chosen(input.read(cx).text()));
        let at = at.min(rows.len() - 1);
        let act = rows.swap_remove(at).act;
        let typed = input.read(cx).text().starts_with('/');
        let restart = match act {
            Act::Write(name) => {
                input.update(cx, |input, cx| {
                    input.reset("", cx);
                    input.type_text(&format!("/{name} "), cx);
                });
                return true;
            }
            Act::Open(menu) => {
                input.update(cx, |input, cx| input.reset("", cx));
                self.chat_menu(menu, cx);
                return true;
            }
            Act::Undo => {
                if typed {
                    input.update(cx, |input, cx| input.reset("", cx));
                }
                self.open_undo(tab, &c, cx);
                return true;
            }
            Act::New => (c.options.clone(), None),
            Act::Resume(id) => (c.options.clone(), Some(id)),
            // Changed where it runs, so a turn under way goes on.
            Act::Mode(mode) => {
                if self.terminals.link == Link::Connected {
                    self.choose_mode(tab, mode, cx);
                    if typed {
                        input.update(cx, |input, cx| input.reset("", cx));
                    }
                    self.terminals.talks.menu = None;
                    self.terminals.talks.chosen = Default::default();
                    cx.notify();
                }
                return true;
            }
            // Tuning is always live. An ended chat keeps its history until an explicit restart.
            Act::Tune(model, effort) => {
                if self.terminals.link == Link::Connected && c.phase != Phase::Over {
                    self.terminals.command(Command::Agent(AgentCommand::Tune {
                        tab,
                        model,
                        effort,
                    }));
                }
                self.terminals.talks.menu = None;
                self.terminals.talks.chosen = Default::default();
                cx.notify();
                return true;
            }
        };
        if c.phase == Phase::Working || self.terminals.link != Link::Connected {
            self.notice = Some(
                tr(
                    "Esperá a que termine el agente",
                    "Wait until the agent is done",
                )
                .into(),
            );
            cx.notify();
            return true;
        }
        let (options, resume) = restart;
        self.terminals
            .command(Command::Agent(AgentCommand::Restart {
                tab,
                options,
                resume,
            }));
        if typed {
            input.update(cx, |input, cx| input.reset("", cx));
        }
        self.terminals.talks.menu = None;
        self.terminals.talks.chosen = Default::default();
        self.terminals.talks.scroll.scroll_to_bottom();
        cx.notify();
        true
    }

    /// Leaves the command that runs going on by itself; false when the key is not for that.
    pub(in crate::ui) fn chat_background(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab, c, _)) = self.chat_talk() else {
            return false;
        };
        if c.phase != Phase::Working || self.terminals.link != Link::Connected {
            return false;
        }
        if self.terminals.sessions.integrated_agent(tab) != Some(Agent::ClaudeCode) {
            let why = tr(
                "Este agente no puede pasar un comando a segundo plano",
                "This agent cannot move a command to the background",
            );
            self.notice = Some(why.into());
        } else if c.runs_command() {
            let leave = AgentCommand::Background { tab };
            self.terminals.command(Command::Agent(leave));
        }
        cx.notify();
        true
    }

    /// Typing while the models are listed narrows them instead of reaching the box.
    pub(in crate::ui) fn chat_search(
        &mut self,
        stroke: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let held = stroke.modifiers;
        // Nothing is typed behind the open wheel.
        if self.wheel().is_some() {
            return !held.control
                && !held.platform
                && stroke.key_char.is_some()
                && !matches!(stroke.key.as_str(), "enter" | "escape");
        }
        let Some((tab, _, input)) = self.chat_talk() else {
            return false;
        };
        let listed = self.chat_opened(tab, input.read(cx).text()) == Some(Menu::Model);
        if !listed || held.control || held.platform {
            return false;
        }
        let talks = &mut self.terminals.talks;
        if stroke.key == "backspace" {
            talks.search.pop();
        } else {
            let typed = stroke.key_char.as_deref();
            let Some(typed) = typed.filter(|t| !t.chars().any(char::is_control)) else {
                return false;
            };
            talks.search.push_str(typed);
        }
        talks.chosen = Default::default();
        cx.notify();
        true
    }

    /// The keys a shown list takes before the box does.
    pub(in crate::ui) fn menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if let Some(wheel) = self.wheel() {
            self.wheel_key(wheel, key, cx);
            return true;
        }
        let rows = self.chat_rows(cx).len();
        let Some((tab, _, input)) = self.chat_talk() else {
            return false;
        };
        let draft = input.read(cx).text().to_owned();
        let open = self.chat_opened(tab, &draft).is_some();
        if rows == 0 && !open && self.mention_key(&input, key, cx) {
            return true;
        }
        if rows == 0 && !open && self.ask_key(key, cx) {
            return true;
        }
        if rows == 0 && !open {
            return key == "escape" && self.escape_turn(cx);
        }
        let chosen = self.chosen(&draft).min(rows.saturating_sub(1));
        let effort = self.chat_opened(tab, &draft) == Some(Menu::Effort);
        let talks = &mut self.terminals.talks;
        match key {
            "up" if rows > 0 => talks.chosen = (step_around(chosen, -1, rows), draft),
            "down" if rows > 0 => talks.chosen = (step_around(chosen, 1, rows), draft),
            // The effort slider stops at its ends.
            "left" | "right" if rows > 0 && open && effort => {
                let next = match key {
                    "left" => chosen.saturating_sub(1),
                    _ => (chosen + 1).min(rows - 1),
                };
                talks.chosen = (next, draft);
            }
            "enter" | "tab" if rows > 0 => return self.chat_choose(None, cx),
            "escape" => {
                if open {
                    talks.menu = None;
                } else {
                    talks.hidden = Some(draft);
                }
                talks.chosen = Default::default();
            }
            _ => return false,
        }
        let talks = &self.terminals.talks;
        talks.menu_scroll.scroll_to_item(talks.chosen.0);
        cx.notify();
        true
    }

    /// The list over the box.
    fn chat_list(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let rows = self.chat_rows(cx);
        let (tab, c, input) = self.chat_talk()?;
        let draft = input.read(cx).text();
        if rows.is_empty() && self.chat_opened(tab, draft).is_none() {
            return None;
        }
        let chosen = self.chosen(draft).min(rows.len().saturating_sub(1));
        if self.chat_opened(tab, draft) == Some(Menu::Context) {
            return self.stats_panel(cx);
        }
        if self.chat_opened(tab, draft) == Some(Menu::Effort) && !rows.is_empty() {
            return Some(self.effort_slider(rows, chosen, c.effort_in_use(), cx));
        }
        let talks = &self.terminals.talks;
        let none = rows.is_empty().then(|| {
            div().px(zpx(10.)).py(zpx(6.)).child(note(
                tr("No hay nada para elegir", "Nothing to choose"),
                ink::muted(),
            ))
        });
        let rows = rows.into_iter().enumerate().map(|(at, choice)| {
            row()
                .id(("agent-choice-row", at))
                .flex_none()
                .gap(zpx(10.))
                .px(zpx(10.))
                .py(zpx(4.))
                .rounded(zpx(6.))
                .cursor_pointer()
                .when(at == chosen, |el| el.bg(rgb(ink::selected())))
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(
                    div()
                        .flex_none()
                        .max_w(zpx(240.))
                        .truncate()
                        .child(choice.name),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(choice.about),
                )
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.chat_choose(Some(at), cx);
                    // The wheel is turned from the box.
                    if v.wheel().is_some()
                        && let Some((.., input)) = v.chat_talk()
                    {
                        window.focus(&input.focus_handle(cx), cx);
                    }
                }))
        });
        let search = (self.chat_opened(tab, draft) == Some(Menu::Model)).then(|| {
            let (text, color) = match talks.search.is_empty() {
                true => (tr("Buscar modelo", "Search models").into(), ink::muted()),
                false => (talks.search.clone(), ink::text()),
            };
            row()
                .gap(zpx(8.))
                .px(zpx(10.))
                .py(zpx(6.))
                .border_b_1()
                .border_color(rgb(ink::line()))
                .child(icon(Icon::Search, ink::muted()))
                .child(div().text_color(rgb(color)).child(text))
        });
        Some(
            div()
                .on_mouse_down_out(cx.listener(|v, _, window, cx| v.dismiss_chat_list(window, cx)))
                .id("agent-menu")
                .flex()
                .flex_col()
                .min_w(zpx(220.))
                .max_w(zpx(440.))
                .border_1()
                .border_color(rgb(ink::border()))
                .rounded(zpx(10.))
                .bg(rgb(ink::panel()))
                .children(search)
                .child(
                    div()
                        .id("agent-menu-rows")
                        .flex()
                        .flex_col()
                        .max_h(zpx(240.))
                        .overflow_y_scroll()
                        .track_scroll(&talks.menu_scroll)
                        .p(zpx(4.))
                        .children(none)
                        .children(rows),
                ),
        )
    }

    pub(super) fn prompt_mentions(
        &self,
        tab: u64,
        input: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.wheel().is_some() || self.chat_opened(tab, input.read(cx).text()).is_some() {
            return None;
        }
        self.mention_list(input, cx)
    }

    /// The list shown over the box itself: the commands of what is typed, and those opened
    /// by a command.
    pub(super) fn chat_list_here(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (tab, c, input) = self.chat_talk()?;
        match self.chat_opened(tab, input.read(cx).text()) {
            Some(Menu::Model) if !c.models.is_empty() => None,
            Some(Menu::Effort) if !c.efforts().is_empty() => None,
            // It hangs from its group in the usage bar, once there is one.
            Some(Menu::Context) if stats::has_group(&c) => None,
            _ => self.chat_list(cx),
        }
    }

    /// The levels of effort along a track: a press, or a drag let go, takes one.
    fn effort_slider(
        &self,
        rows: Vec<Choosable>,
        chosen: usize,
        in_use: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let last = rows.len().saturating_sub(1);
        let levels = rows.into_iter().enumerate().map(|(at, choice)| {
            let active = in_use == Some(choice.name.as_str());
            let dot = div()
                .size(zpx(if at == chosen { 12. } else { 8. }))
                .rounded_full()
                .bg(rgb(if at <= chosen {
                    ink::amber()
                } else {
                    ink::border()
                }));
            div()
                .id(("agent-effort", at))
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .gap(zpx(4.))
                .cursor_pointer()
                .child(
                    row()
                        .w_full()
                        .h(zpx(14.))
                        .child(div().flex_1().h(px(2.)).bg(rgb(if at == 0 {
                            ink::panel()
                        } else if at <= chosen {
                            ink::amber()
                        } else {
                            ink::border()
                        })))
                        .child(dot)
                        .child(div().flex_1().h(px(2.)).bg(rgb(if at == last {
                            ink::panel()
                        } else if at < chosen {
                            ink::amber()
                        } else {
                            ink::border()
                        }))),
                )
                .child(note(
                    choice.name,
                    if active { ink::green() } else { ink::muted() },
                ))
                // The knob follows a drag and snaps to the level under it.
                .on_mouse_move(cx.listener(move |v, e: &gpui::MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        v.chat_point(at, cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |v, _, _, cx| {
                        v.chat_choose(Some(at), cx);
                    }),
                )
        });
        div()
            .on_mouse_down_out(cx.listener(|v, _, window, cx| v.dismiss_chat_list(window, cx)))
            .id("agent-menu")
            .flex()
            .w(zpx(300.))
            .p(zpx(8.))
            .border_1()
            .border_color(rgb(ink::border()))
            .rounded(zpx(10.))
            .bg(rgb(ink::panel()))
            .children(levels)
    }

    fn chat_point(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some((.., input)) = self.chat_talk() else {
            return;
        };
        self.terminals.talks.chosen = (at, input.read(cx).text().to_owned());
        cx.notify();
    }

    /// A press outside a list only closes it: it reaches nothing underneath.
    pub(super) fn dismiss_chat_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        cx.stop_propagation();
        self.menu_key("escape", cx);
    }

    /// The integrated Claude Code on screen and how it asks permission.
    pub(in crate::ui) fn footer_mode(&self) -> Option<(u64, &'static str)> {
        let tab = self.terminals.current_tab()?.id;
        let claude = self.terminals.sessions.integrated_agent(tab) == Some(Agent::ClaudeCode);
        if !claude || !self.terminals.visible() {
            return None;
        }
        let chosen = self.chat_talk()?.1.options.mode.clone();
        let chosen = chosen.as_deref().unwrap_or("default");
        let mode = modes().into_iter().find(|m| m.0 == chosen)?;
        Some((tab, mode.0))
    }

    /// Yolo is the footer's level that allows everything; the other modes are of the tab.
    pub(in crate::ui) fn choose_mode(&mut self, tab: u64, mode: &str, cx: &mut Context<Self>) {
        if self.terminals.link != Link::Connected {
            return;
        }
        if mode == YOLO {
            self.choose_level(crate::ui::commands::Level::AllowAll, cx);
        } else {
            let mode = mode.into();
            let change = AgentCommand::Mode { tab, mode };
            self.terminals.command(Command::Agent(change));
            cx.notify();
        }
    }

    /// The buttons under the box that open what can be chosen.
    pub(super) fn chat_chooser(
        &self,
        id: &'static str,
        label: String,
        menu: Menu,
        cx: &mut Context<Self>,
    ) -> Div {
        let opened = self
            .chat_talk()
            .and_then(|(tab, _, input)| self.chat_opened(tab, input.read(cx).text()));
        let list = (opened == Some(menu)).then(|| self.chat_list(cx)).flatten();
        let button = div()
            .id(id)
            .flex_none()
            .max_w(zpx(240.))
            .truncate()
            .px(zpx(6.))
            .rounded(zpx(4.))
            .text_size(zpx(12.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .child(label)
            .on_click(cx.listener(move |v, _, _, cx| v.chat_menu(menu, cx)));
        // The list floats over the button that opened it, kept inside the window.
        let list = list.map(|list| {
            popup(
                gpui::Anchor::BottomRight,
                div().pb(zpx(6.)).child(list.occlude()),
            )
        });
        div().relative().flex_none().child(button).children(list)
    }
}
