//! The box for the next prompt: what it sends, what it attaches and what waits in its queue.
use super::*;

impl ReviewView {
    /// Drops a queued prompt.
    pub(in crate::ui) fn chat_unqueue(&mut self, tab: u64, at: usize, cx: &mut Context<Self>) {
        let Some((shown, c, _)) = self.chat_talk() else {
            return;
        };
        let Some(text) = c.queued.get(at).cloned() else {
            return;
        };
        if shown != tab || self.terminals.link != Link::Connected {
            return;
        }
        let drop = AgentCommand::Unqueue { tab, at, text };
        self.terminals.command(Command::Agent(drop));
        cx.notify();
    }

    /// Takes the whole queue back into the box. False when nothing is queued.
    pub(in crate::ui) fn chat_edit_queue(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab, c, _)) = self.chat_talk() else {
            return false;
        };
        if c.queued.is_empty() {
            return false;
        }
        let commands = c.queued.iter().all(|text| text.starts_with('/'));
        let drafted = self
            .chat_talk()
            .is_some_and(|(.., input)| !input.read(cx).text().trim().is_empty());
        if commands && drafted {
            let why = tr(
                "Vacía la caja para editar un comando en cola",
                "Empty the box to edit a queued command",
            );
            self.notice = Some(why.into());
            cx.notify();
            return true;
        }
        // An image still being written keeps the number it was given.
        let talks = &mut self.terminals.talks;
        let busy = talks.editing.contains_key(&tab) || talks.saving.contains_key(&tab);
        if !busy && self.terminals.link == Link::Connected {
            talks.editing.insert(tab, c.reclaims);
            let back = AgentCommand::Reclaim { tab };
            self.terminals.command(Command::Agent(back));
            cx.notify();
        }
        true
    }

    /// Stops the turn so that what waits, and what is written, goes at once.
    pub(in crate::ui) fn send_now(&mut self, cx: &mut Context<Self>) {
        self.send_written(false, true, cx);
    }

    /// Whether the keys go into the prompt of the agent on screen.
    pub(in crate::ui) fn prompting(&self, window: &Window, cx: &App) -> bool {
        self.terminals.visible()
            && self.integrated_tab().is_some_and(|tab| {
                let input = self.terminals.talks.prompts.get(&tab);
                input.is_some_and(|input| input.focus_handle(cx).is_focused(window))
            })
    }

    /// Whether the keys turn the open wheel: from the box, and also after it lost them to
    /// no other field.
    pub(in crate::ui) fn turning(&self, window: &Window, cx: &App) -> bool {
        self.prompting(window, cx)
            || self.terminals.visible()
                && self.wheel().is_some()
                && (self.focus.is_focused(window) || window.focused(cx).is_none())
    }

    pub(in crate::ui) fn prompt_newline(&mut self, cx: &mut Context<Self>) {
        if let Some((.., input)) = self.chat_talk() {
            input.update(cx, |input, cx| input.type_text("\n", cx));
        }
    }

    /// Sends what was written, if the agent can take it now.
    pub(in crate::ui) fn send_prompt(&mut self, cx: &mut Context<Self>) {
        self.send_written(false, false, cx);
    }

    /// Sends it to a worker's chat, as the user confirmed.
    pub(in crate::ui::terminals) fn send_confirmed_prompt(
        &mut self,
        now: bool,
        cx: &mut Context<Self>,
    ) {
        self.send_written(true, now, cx);
    }

    /// `now` stops the turn under way, only once there is something that can be sent.
    fn send_written(&mut self, confirmed: bool, now: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.integrated_tab() else {
            return;
        };
        let ready = self
            .terminals
            .talks
            .shown
            .as_ref()
            .is_some_and(|(shown, c)| {
                // During a turn it waits in the queue.
                *shown == tab && matches!(c.phase, Phase::Ready | Phase::Working)
            });
        let Some(input) = self.terminals.talks.prompts.get(&tab).cloned() else {
            return;
        };
        let text = input.read(cx).text().trim().to_owned();
        if text.starts_with('/') && self.chat_choose(None, cx) {
            return;
        }
        // A prompt does not leave without the image that was just pasted into it.
        if self.terminals.talks.saving.contains_key(&tab) {
            self.notice = Some(
                tr(
                    "La imagen todavía se está adjuntando",
                    "The image is still being attached",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let files = self.terminals.talks.attached.get(&tab);
        let none = !files.is_some_and(|files| files.iter().any(|a| prompt::goes(a, &text)));
        if !ready || self.terminals.link != Link::Connected {
            return;
        }
        let shown = self.terminals.talks.shown.as_ref();
        let working = now && shown.is_some_and(|(_, c)| c.phase == Phase::Working);
        let cancel = Command::Agent(AgentCommand::Cancel { tab });
        if text.is_empty() && none {
            // Nothing written: what already waits goes now.
            if working && shown.is_some_and(|(_, c)| !c.queued.is_empty()) {
                self.terminals.command(cancel);
            }
            return;
        }
        // What would not fit in the queue stays in the box.
        if shown.is_some_and(|(_, c)| {
            matches!(c.phase, Phase::Working | Phase::Starting) && !c.fits(&text)
        }) {
            self.notice = Some(tr("La cola está llena", "The queue is full").into());
            cx.notify();
            return;
        }
        if !confirmed && self.orchestrator_tab(tab).is_some() {
            let files = self.terminals.talks.attached.get(&tab);
            let message = match text.starts_with('/') {
                true => text,
                false => prompt::compose(&text, files.map_or(&[][..], Vec::as_slice)),
            };
            self.ask_to_worker(tab, Some(message), true, cx);
            if let Some(asked) = &mut self.terminals.to_worker {
                asked.now = now;
            }
            return;
        }
        // A command of the agent stands alone: the files wait for a prompt.
        let text = match text.starts_with('/') {
            true => text,
            false => {
                let files = self.terminals.talks.attached.remove(&tab);
                self.terminals.talks.marks.remove(&tab);
                prompt::compose(&text, &files.unwrap_or_default())
            }
        };
        if working {
            self.terminals.command(cancel);
        }
        self.terminals
            .command(Command::Agent(AgentCommand::Prompt { tab, text }));
        input.update(cx, |input, cx| input.reset("", cx));
        self.terminals.talks.scroll.scroll_to_bottom();
        cx.notify();
    }

    pub(in crate::ui) fn attach(&mut self, tab: u64, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        for file in files {
            self.hold(tab, Attached { number: None, file }, cx);
        }
    }

    fn hold(&mut self, tab: u64, one: Attached, cx: &mut Context<Self>) {
        let held = self.terminals.talks.attached.entry(tab).or_default();
        if !held.contains(&one) {
            held.push(one);
        }
        cx.notify();
    }

    /// Writes the mark of one more pasted image in the box.
    fn mark_image(&mut self, tab: u64, cx: &mut Context<Self>) -> u32 {
        let talks = &mut self.terminals.talks;
        let held = talks.attached.get(&tab).into_iter().flatten();
        let highest = held.filter_map(|a| a.number).max().unwrap_or(0);
        let last = talks.marks.entry(tab).or_default();
        *last = highest.max(*last) + 1;
        let number = *last;
        if let Some(input) = talks.prompts.get(&tab) {
            let mark = format!("{} ", prompt::mark(number));
            input.update(cx, |input, cx| input.type_text(&mark, cx));
        }
        number
    }

    /// Asks for files to go with the next prompt.
    fn pick_attachments(&mut self, tab: u64, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("Adjuntar", "Attach").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(files))) = picked.await {
                let _ = this.update(cx, |v, cx| v.attach(tab, files, cx));
            }
        })
        .detach();
    }

    /// Attaches the images and files on the clipboard. False when it holds neither, so
    /// that its text is pasted as usual.
    pub(in crate::ui) fn chat_paste(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.integrated_tab() else {
            return false;
        };
        let mut images = Vec::new();
        let mut files = Vec::new();
        let mut text = false;
        for entry in cx
            .read_from_clipboard()
            .into_iter()
            .flat_map(|c| c.into_entries())
        {
            match entry {
                ClipboardEntry::Image(image) => images.push(image),
                ClipboardEntry::ExternalPaths(paths) => files.extend(paths.paths().to_vec()),
                ClipboardEntry::String(string) => text |= !string.text().is_empty(),
            }
        }
        if images.is_empty() && files.is_empty() {
            return false;
        }
        // The text of copied files is their paths; text beside an image is pasted too.
        let alone = !files.is_empty() || !text;
        // A number given now could be one of what is on its way back from the queue.
        let marked = !images.is_empty() || files.iter().any(|f| prompt::is_image(f));
        if marked && self.terminals.talks.editing.contains_key(&tab) {
            let why = tr(
                "Pega la imagen de nuevo: la cola está volviendo",
                "Paste the image again: the queue is coming back",
            );
            self.notice = Some(why.into());
            cx.notify();
            return true;
        }
        for file in files {
            let number = prompt::is_image(&file).then(|| self.mark_image(tab, cx));
            self.hold(tab, Attached { number, file }, cx);
        }
        if images.is_empty() {
            return true;
        }
        let numbers: Vec<u32> = images.iter().map(|_| self.mark_image(tab, cx)).collect();
        *self.terminals.talks.saving.entry(tab).or_default() += 1;
        let save = self.services.save_attachment;
        let saved = cx.background_spawn(async move {
            images
                .into_iter()
                .map(|image| save(&image.bytes, extension(image.format)))
                .collect::<std::io::Result<Vec<_>>>()
        });
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |v, cx| {
                let saving = &mut v.terminals.talks.saving;
                if let Some(left) = saving.get_mut(&tab) {
                    *left -= 1;
                    if *left == 0 {
                        saving.remove(&tab);
                    }
                }
                match saved {
                    Ok(files) => {
                        for (number, file) in numbers.into_iter().zip(files) {
                            let number = Some(number);
                            v.hold(tab, Attached { number, file }, cx);
                        }
                    }
                    Err(e) => {
                        for number in numbers {
                            v.unmark(tab, number, cx);
                        }
                        let why = tr(
                            "No se pudo adjuntar la imagen",
                            "The image was not attached",
                        );
                        v.notice = Some(format!("{why}: {e}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        alone
    }

    fn unmark(&mut self, tab: u64, number: u32, cx: &mut Context<Self>) {
        if let Some(input) = self.terminals.talks.prompts.get(&tab) {
            let mark = prompt::mark(number);
            let text = input.read(cx).text();
            let text = text.replace(&format!("{mark} "), "").replace(&mark, "");
            input.update(cx, |input, cx| input.rewrite(&text, cx));
        }
    }

    /// The files to go with the next prompt, each with a way to leave it out.
    fn attached(&self, tab: u64, text: &str, cx: &mut Context<Self>) -> Option<Div> {
        let files = self.terminals.talks.attached.get(&tab)?;
        let cards: Vec<_> = files
            .iter()
            .enumerate()
            .filter(|(_, one)| prompt::goes(one, text))
            .map(|(at, one)| {
                let number = one.number;
                file_card(("agent-attached", at), one, "×")
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(files) = v.terminals.talks.attached.get_mut(&tab)
                            && at < files.len()
                        {
                            files.remove(at);
                            if let Some(number) = number {
                                v.unmark(tab, number, cx);
                            }
                            cx.notify();
                        }
                    }))
            })
            .collect();
        (!cards.is_empty()).then(|| row().gap(zpx(6.)).flex_wrap().children(cards))
    }

    /// The prompts not sent yet, shown apart from what was.
    fn queue(&self, tab: u64, cx: &mut Context<Self>) -> Option<Div> {
        let c = self.chat_talk().map(|talk| talk.1)?;
        let count = c.queued.len();
        if count == 0 {
            return None;
        }
        let action = |id: gpui::ElementId, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .px(zpx(6.))
                .rounded(zpx(6.))
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())).text_color(rgb(ink::white())))
                .child(label)
        };
        let waiting = localize!(
            "{count} en cola · sin enviar",
            "{count} in queue · not sent yet"
        );
        let header = row()
            .gap(zpx(8.))
            .flex_wrap()
            .px(zpx(4.))
            .child(note(waiting, ink::amber()))
            .child(div().flex_1())
            .child(note(
                tr("Ctrl+Enter para enviar ya", "Ctrl+Enter to send now"),
                ink::muted(),
            ))
            .child(
                action(
                    "agent-queue-edit".into(),
                    tr("Editar (Ctrl+↑)", "Edit (Ctrl+↑)"),
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.chat_edit_queue(cx);
                })),
            );
        let rows = c.queued.iter().enumerate().map(|(at, text)| {
            let (written, system) = notices(text);
            let (body, files) = prompt::split(&written);
            let files = files.len();
            row()
                .justify_end()
                .gap(zpx(4.))
                .child(
                    div()
                        .min_w_0()
                        .max_w(zpx(COLUMN * 0.8))
                        .px(zpx(14.))
                        .py(zpx(6.))
                        .rounded(zpx(12.))
                        .border_1()
                        .border_dashed()
                        .border_color(rgb(ink::border()))
                        .text_color(rgb(ink::muted()))
                        .child(div().line_clamp(3).child(body.to_owned()))
                        .when(!system.is_empty(), |el| {
                            el.child(note(system_label(), ink::muted()))
                        })
                        .when(files > 0, |el| {
                            el.child(note(
                                localize!("Adjuntos: {files}", "Attachments: {files}"),
                                ink::muted(),
                            ))
                        }),
                )
                .child(
                    action(("agent-queue-remove", at).into(), "×")
                        .on_click(cx.listener(move |v, _, _, cx| v.chat_unqueue(tab, at, cx))),
                )
        });
        Some(
            div().flex().flex_col().gap(zpx(4.)).child(header).child(
                div()
                    .id("agent-queue")
                    .max_h(zpx(160.))
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(zpx(4.)).children(rows)),
            ),
        )
    }

    /// The box for the next prompt, with what it goes to under it.
    pub(super) fn prompt_box(
        &self,
        tab: u64,
        input: &Entity<Editor>,
        phase: Option<Phase>,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let focus = input.focus_handle(cx);
        let (press, drag) = (input.clone(), input.clone());
        // A button's press is its own: it does not place the caret.
        let button = || {
            let input = input.clone();
            move |_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App| {
                input.update(cx, |input, _| input.claim_press())
            }
        };
        let text = input.read(cx).text().to_owned();
        // Rows on screen, so a long line that wraps makes the box taller too.
        // A low window keeps room for the conversation above it.
        let most = ((height / zf(20.) / 6.) as usize).clamp(3, 10);
        let lines = input.read(cx).screen_rows().clamp(1, most) as f32;
        // One line is as tall as the buttons, so both sit centered; with more, the buttons
        // stay as far from the bottom as from the side.
        let (side, line) = (26., 20.);
        let inset = (side - line) / 2.;
        let round = |id: &'static str, mark: Icon, color: u32| {
            row()
                .id(id)
                .flex_none()
                .justify_center()
                .size(zpx(side))
                .rounded(zpx(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(icon(mark, color))
                .on_mouse_down(MouseButton::Left, button())
        };
        let attached = self.terminals.talks.attached.get(&tab);
        let written = !text.trim().is_empty()
            || attached.is_some_and(|a| a.iter().any(|a| prompt::goes(a, &text)));
        let send = || {
            let color = if written {
                ink::white()
            } else {
                ink::disabled()
            };
            round("agent-send", Icon::Up, color)
                .on_click(cx.listener(|v, _, _, cx| v.send_prompt(cx)))
        };
        let mut buttons_in_box = Vec::new();
        if phase == Some(Phase::Working) {
            // During a turn what is written is queued.
            buttons_in_box.extend(written.then(send));
            buttons_in_box.push(
                row()
                    .id("agent-stop")
                    .on_mouse_down(MouseButton::Left, button())
                    .flex_none()
                    .justify_center()
                    .size(zpx(side))
                    .rounded(zpx(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .child(div().size(zpx(10.)).rounded(zpx(2.)).bg(rgb(ink::amber())))
                    .on_click(cx.listener(move |v, _, _, _| {
                        v.terminals
                            .command(Command::Agent(AgentCommand::Cancel { tab }));
                    })),
            );
        } else if phase == Some(Phase::Ready) {
            buttons_in_box.push(send());
        }
        let status = match phase {
            None | Some(Phase::Starting) => Some(tr("Iniciando…", "Starting…")),
            // The sign at the end of the conversation says it.
            Some(Phase::Working) => None,
            Some(Phase::Over) => Some(tr("La sesión terminó.", "The session is over.")),
            Some(Phase::Ready) => None,
        };
        let folder = self
            .terminals
            .sessions
            .all()
            .iter()
            .find(|s| s.tabs.iter().any(|t| t.id == tab))
            .and_then(|s| s.cwd.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let conversation = self.chat_talk().map(|talk| talk.1);
        let can_compact = self
            .terminals
            .sessions
            .integrated_agent(tab)
            .zip(conversation.as_deref())
            .is_some_and(|(agent, chat)| compact::supports(agent, chat));
        let context = conversation
            .as_deref()
            .and_then(|c| self.context_group(c, cx));
        let limits = conversation.as_ref().and_then(|c| c.usage).map(used);
        let mut usage: Vec<AnyElement> = context
            .map(IntoElement::into_any_element)
            .into_iter()
            .chain(limits.unwrap_or_default())
            .collect();
        if can_compact {
            usage.push(
                self.chat_chooser(
                    "chat-autocompact",
                    "Auto compact ▾".into(),
                    Menu::Compact,
                    cx,
                )
                .into_any_element(),
            );
        }
        let buttons = conversation.as_ref().and_then(|c| {
            let model = c.model_in_use()?;
            let effort = (!model.efforts.is_empty()).then(|| {
                let level = c.effort_in_use().unwrap_or("default");
                self.chat_chooser("agent-effort", format!("{level} ▾"), Menu::Effort, cx)
            });
            let model =
                self.chat_chooser("agent-model", format!("{} ▾", model.name), Menu::Model, cx);
            Some([Some(model), effort].into_iter().flatten())
        });
        div()
            .flex()
            .flex_col()
            .gap(zpx(6.))
            .relative()
            // The pictures float over the conversation, so pasting one moves nothing.
            .children(self.attached(tab, &text, cx).map(|cards| {
                row()
                    .absolute()
                    .bottom(gpui::relative(1.))
                    .left_0()
                    .pb(zpx(6.))
                    .child(gpui::deferred(cards.occlude()))
            }))
            // The lists float over the conversation, so opening one moves nothing.
            // Those of the model and the effort hang from their buttons.
            .children(self.prompt_mentions(tab, input, cx))
            .children(self.chat_list_here(cx).map(|list| {
                row()
                    .absolute()
                    .bottom(gpui::relative(1.))
                    .left_0()
                    .right_0()
                    .pb(zpx(6.))
                    .child(gpui::deferred(list.occlude()))
            }))
            // Over the box and as wide as it.
            .children(self.chat_wheel().map(|wheel| {
                row()
                    .absolute()
                    .bottom(gpui::relative(1.))
                    .left_0()
                    .right_0()
                    .pb(zpx(6.))
                    .child(gpui::deferred(wheel.occlude()))
            }))
            .children(self.queue(tab, cx))
            .child(
                div()
                    .id("agent-prompt")
                    .flex()
                    .items_end()
                    .gap(zpx(8.))
                    .p(zpx(8.))
                    .border_1()
                    .border_color(rgb(ink::border()))
                    .rounded(zpx(12.))
                    .bg(rgb(ink::panel()))
                    .cursor_text()
                    // The text cursor shows all over it, so a press anywhere places
                    // the caret and a drag selects, also beside the text itself.
                    .on_mouse_down(MouseButton::Left, move |event, w, cx| {
                        w.focus(&focus, cx);
                        // Or what holds this view takes the keys right after.
                        w.prevent_default();
                        press.update(cx, |input, cx| input.press_beside(event, w, cx));
                    })
                    .on_mouse_move(move |event, _, cx| {
                        drag.update(cx, |input, cx| input.drag_beside(event.position, cx));
                    })
                    .child(
                        round("agent-attach", Icon::Plus, ink::muted())
                            .on_click(cx.listener(move |v, _, _, cx| v.pick_attachments(tab, cx))),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h(zpx(lines * line + 2. * inset))
                            .py(zpx(inset))
                            .line_height(zpx(line))
                            .overflow_hidden()
                            // The editor wraps by cells, which only fit a fixed width font.
                            .font_family(theme::family(Face::Text, self.mono))
                            .when(text.is_empty(), |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top(zpx(inset))
                                        .left(zpx(4.))
                                        .text_color(rgb(ink::muted()))
                                        .child(tr(
                                            "Escribe / para ver los comandos",
                                            "Type / for commands",
                                        )),
                                )
                            })
                            .child(input.clone()),
                    )
                    .children(buttons_in_box),
            )
            .child(
                row()
                    .gap(zpx(10.))
                    .flex_wrap()
                    .px(zpx(4.))
                    .children(folder.map(|f| note(f, ink::muted())))
                    .children(status.map(|s| note(s, ink::amber())))
                    .children((can_compact && phase == Some(Phase::Ready)).then(|| {
                        let asks = self.asks_to_compact(tab);
                        div()
                            .id("agent-compact")
                            .flex_none()
                            .px(zpx(6.))
                            .rounded(zpx(4.))
                            .text_size(zpx(12.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::selected())))
                            .when(asks, |el| el.text_color(rgb(ink::amber())))
                            .child(match asks {
                                true => tr("¿Seguro?", "Are you sure?"),
                                false => tr("Compactar", "Compact"),
                            })
                            .on_mouse_down_out(cx.listener(|v, _, _, cx| v.forget_compact(cx)))
                            .on_click(cx.listener(move |v, _, _, cx| v.compact_click(tab, cx)))
                    }))
                    .child(div().flex_1())
                    .children(self.chat_planning(cx))
                    .children(buttons.into_iter().flatten())
                    .children(
                        self.terminals
                            .sessions
                            .integrated_agent(tab)
                            .map(|a| note(a.name(), ink::white())),
                    ),
            )
            .children((!usage.is_empty()).then(|| {
                row()
                    .justify_end()
                    .flex_wrap()
                    .gap(zpx(14.))
                    .px(zpx(4.))
                    .children(usage)
            }))
    }

    /// The switch of parallel planning, which an integrated agent has under its box.
    fn chat_planning(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (tab, on) = self.planning_target().ok()?;
        let toggle = crate::ui::style::switch("chat-planning".into(), on).on_click(cx.listener(
            move |v, _, _, _| {
                if v.planning_target() == Ok((tab, on)) {
                    v.terminals.command(Command::Planning { tab, on: !on });
                }
            },
        ));
        let label = tr("Planificación en paralelo", "Parallel planning");
        Some(
            row()
                .gap(zpx(6.))
                .items_center()
                .child(note(label, ink::muted()))
                .child(crate::ui::style::planning_info("chat-planning-info"))
                .child(toggle),
        )
    }
}

fn extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Ico => "ico",
        _ => "pnm",
    }
}
