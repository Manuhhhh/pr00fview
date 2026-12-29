//! Starting the program of a panel, hearing it, acting on it and stopping it.
use super::*;

impl ReviewView {
    /// Its panel was opened: the program starts, unless it already runs.
    pub(in crate::ui) fn open_surface(&mut self, at: usize, cx: &mut Context<Self>) {
        self.close_media(cx);
        self.close_viewer(cx);
        self.surfaces.front = true;
        let Some(info) = self.panel_info(at).cloned() else {
            return;
        };
        // One that started with the project may not have drawn its side yet.
        let starts = |s: &Surface| info.header && matches!(s.state, State::Running(_));
        let again = |s: &Surface| {
            matches!(s.state, State::Denied | State::NoProject) || s.side.is_none() && !starts(s)
        };
        match self.surfaces.open.get(&info.id) {
            Some(s) if matches!(s.state, State::Starting) || !again(s) => {}
            _ => self.start_surface(&info, cx),
        }
    }

    pub(super) fn start_surface(&mut self, info: &PanelInfo, cx: &mut Context<Self>) {
        self.start_program(&info.id, info.built_in, None, cx);
    }

    pub(super) fn start_program(
        &mut self,
        id: &str,
        built_in: bool,
        file: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.stop_surface(id, cx);
        self.surfaces.runs += 1;
        let run = self.surfaces.runs;
        let root = self.root.clone();
        let waiting = !built_in && root.is_none();
        self.surfaces.open.insert(
            id.to_owned(),
            Surface {
                run,
                state: match waiting {
                    true => State::NoProject,
                    false => State::Starting,
                },
                side: None,
                main: None,
                fields: HashMap::new(),
                confirming: None,
                picking: None,
                bottom: None,
                header: None,
                asked: false,
                asked_below: false,
                outside: false,
                waiting: None,
            },
        );
        cx.notify();
        if waiting {
            return;
        }
        let external = &self.services.external;
        let (bind, allowed) = (external.panel.clone(), external.allowed.clone());
        let id = id.to_owned();
        let language = match Language::current() {
            Language::Spanish => "es",
            Language::English => "en",
        };
        let (wake, woken) = smol::channel::bounded(1);
        let job = cx.background_executor().spawn({
            let id = id.clone();
            async move {
                let root = root.as_deref();
                if !built_in && !root.is_some_and(|root| allowed(root).contains(&id)) {
                    return Ok(None);
                }
                let program =
                    bind(root, &id, file.as_deref()).ok_or_else(|| "not found".to_owned())?;
                // One pending wake is enough: `poll` takes everything.
                let woken = Box::new(move || {
                    wake.try_send(()).ok();
                });
                program.start(language, woken).map(Some)
            }
        });
        cx.spawn(async move |this, cx| {
            let started = job.await;
            let running = this.update(cx, |v, cx| {
                cx.notify();
                let Some(surface) = v.surfaces.open.get_mut(&id).filter(|s| s.run == run) else {
                    // Closed meanwhile.
                    if let Ok(Some(session)) = started {
                        cx.background_executor()
                            .spawn(async move { session.stop() })
                            .detach();
                    }
                    return false;
                };
                surface.state = match started {
                    Ok(Some(session)) => State::Running(session),
                    Ok(None) => State::Denied,
                    Err(why) => State::Stopped(why),
                };
                if let Some(event) = surface.waiting.take() {
                    let ticket = event.revision;
                    if let Err(why) = surface.ask(event) {
                        v.creation_answered(ticket, Err(why), cx);
                    }
                }
                v.poll_surface(&id, run, cx)
            });
            if !running.unwrap_or(false) {
                return;
            }
            while woken.recv().await.is_ok() {
                let running = this.update(cx, |v, cx| v.poll_surface(&id, run, cx));
                if !running.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Takes what the program sent; false once it is over.
    pub(super) fn poll_surface(&mut self, id: &str, run: usize, cx: &mut Context<Self>) -> bool {
        let mut shown = self.surface_id() == Some(id);
        let Some(surface) = self.surfaces.open.get_mut(id).filter(|s| s.run == run) else {
            return false;
        };
        let State::Running(session) = &surface.state else {
            return false;
        };
        let (updates, problem) = (session.poll(), session.problem());
        let mut said = None;
        let mut arrived = false;
        let mut created = Vec::new();
        let (mut called, mut below) = (false, None);
        let mut opened = None;
        for update in updates {
            match update {
                Update::Frame {
                    width,
                    height,
                    bgra,
                } => {
                    if let Some(viewer) = self.surfaces.viewer.as_mut().filter(|v| v.id == id) {
                        viewer.frame(width, height, bgra, cx);
                    }
                }
                Update::Notice(text) => said = Some(text),
                Update::Created(ticket, answer) => created.push((ticket, answer)),
                Update::Open(path, at) => opened = Some((path, at)),
                Update::Show(place, view) => {
                    surface.confirming = surface.confirming.take().filter(|c| c.0 != place);
                    surface.picking = surface.picking.take().filter(|p| p.0 != place);
                    let (large, replaced) = surface.follow(place, view.as_ref(), cx);
                    if shown {
                        self.surfaces.replaced.extend(replaced);
                    }
                    let slot = match place {
                        Place::Side => &mut surface.side,
                        Place::Main => &mut surface.main,
                        Place::Bottom => &mut surface.bottom,
                        Place::Header => &mut surface.header,
                    };
                    let before = slot.take();
                    if place == Place::Bottom {
                        let asked = std::mem::take(&mut surface.asked_below);
                        below = match &view {
                            Some(_) => (asked || before.is_none()).then_some(Some(asked)),
                            None => Some(None),
                        };
                    }
                    let last = place == Place::Bottom && follows(before.as_ref());
                    *slot = view.map(|view| Shown::new(view, before));
                    if let Some(shown) = slot.as_ref().filter(|s| last && is_output(&s.view)) {
                        shown.scroll.scroll_to_bottom();
                    }
                    if place == Place::Main && surface.main.is_some() {
                        let asked = std::mem::take(&mut surface.asked);
                        arrived |= asked;
                        called |= asked && std::mem::take(&mut surface.outside);
                        shown |= called;
                        if asked && shown && large.is_some() {
                            self.surfaces.focus = large;
                        }
                    }
                }
            }
        }
        let running = problem.is_none();
        let mut ended = None;
        if let Some(problem) = problem {
            surface.state = State::Stopped(problem.clone());
            ended = Some(problem);
            surface.main = None;
            surface.side = None;
            surface.bottom = None;
            surface.header = None;
            surface.fields.clear();
            below = Some(None);
        }
        if opened.is_some() {
            // The code is what was asked for.
            surface.asked = false;
            arrived = false;
        }
        if said.is_some() {
            self.notice = said;
        }
        match below {
            Some(Some(asked)) => self.show_below(id, asked, cx),
            Some(None) => self.surfaces.around.leave(id),
            None => {}
        }
        self.forget_lost_menu();
        if called
            && arrived
            && let Some(at) = self.panel_at(id)
        {
            self.nav.show_extension(at);
        }
        // The answer to what was done in the panel shows itself over the code.
        if arrived && shown && !self.surfaces.front {
            self.close_media(cx);
            self.close_viewer(cx);
            self.surfaces.front = true;
        }
        if arrived && shown {
            self.nav.settings = false;
            self.leave_terminal(cx);
            // What the editor held of the keyboard would write out of sight.
            self.refocus |= self.surfaces.focus.is_none() && self.find.open;
            self.find.open = false;
        }
        for (ticket, answer) in created {
            self.creation_answered(ticket, answer, cx);
        }
        if let Some((path, at)) = opened {
            self.surfaces.front = false;
            self.nav.settings = false;
            match at {
                Some((line, column)) => {
                    self.browse_definition(path.into(), line, column.saturating_sub(1), cx);
                }
                None => self.browse(path.into(), None, cx),
            }
        }
        if let Some(why) = ended
            && let Some(ticket) = self.awaited_creation(id)
        {
            self.creation_answered(ticket, Err(why), cx);
        }
        cx.notify();
        running
    }

    /// What the extensions that are on offer to create in `folder`, each with its panel.
    pub(in crate::ui) fn creations(&self, folder: &Path) -> Vec<(String, Creation)> {
        let panels = self.surface_rail().into_iter();
        let all = panels.flat_map(|(_, p)| p.creates.iter().map(|c| (p.id.clone(), c.clone())));
        let files = || self.nav.files.iter().map(|file| file.as_path());
        all.filter(|(_, c)| c.offered(folder, files())).collect()
    }

    pub(super) fn panel_at(&self, id: &str) -> Option<usize> {
        let mut panels = self.services.external.panels.iter();
        panels.position(|p| p.id == id)
    }

    /// Those with a part of the header start with the project, once they are allowed to.
    pub(in crate::ui) fn start_headers(&mut self, cx: &mut Context<Self>) {
        if self.root.is_none() {
            return;
        }
        let panels = self.surface_rail().into_iter();
        let mine = panels.filter(|(_, p)| p.header && self.ext.allowed.contains(&p.id));
        let waits = mine.filter(|(_, p)| {
            let state = self.surfaces.open.get(&p.id).map(|s| &s.state);
            matches!(state, None | Some(State::Denied | State::NoProject))
        });
        for info in waits.map(|(_, p)| p.clone()).collect::<Vec<_>>() {
            self.start_surface(&info, cx);
        }
    }

    /// Whether the program of `id` may be asked for a file, starting it if it is not running.
    /// Without permission its panel opens, which is where that is given.
    pub(in crate::ui) fn creation_ready(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.panel_at(id) else {
            return false;
        };
        let info = self.services.external.panels[at].clone();
        if !info.built_in && !self.ext.allowed.contains(id) {
            self.nav.show_extension(at);
            self.open_surface(at, cx);
            let name = &info.name;
            self.notice = Some(localize!(
                "{name} necesita permiso para crear archivos: dáselo en su panel.",
                "{name} needs permission to create files: give it in its panel."
            ));
            return false;
        }
        let state = self.surfaces.open.get(id).map(|s| &s.state);
        if !matches!(state, Some(State::Starting | State::Running(_))) {
            self.start_surface(&info, cx);
        }
        true
    }

    /// The file asked for with `ticket` is not wanted any more: one not sent yet never is.
    pub(in crate::ui) fn forget_creation(&mut self, ticket: u64) {
        for surface in self.surfaces.open.values_mut() {
            surface.waiting = surface.waiting.take().filter(|e| e.revision != ticket);
        }
    }

    /// Asks the program of `id` for a file. Its answer goes to `creation_answered`, with `ticket`.
    pub(in crate::ui) fn ask_creation(
        &mut self,
        id: &str,
        ticket: u64,
        creation: String,
        (folder, name): (String, String),
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // It may have ended since the menu.
        if !self.creation_ready(id, cx) {
            return Err(no_permission());
        }
        let surface = self.surfaces.open.get_mut(id).ok_or_else(no_permission)?;
        surface.ask(Event {
            place: Place::Side,
            revision: ticket,
            id: creation,
            action: Action::Create { folder, name },
            fields: BTreeMap::new(),
        })
    }

    pub(in crate::ui) fn stop_surface(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.surfaces.viewer.as_ref().is_some_and(|v| v.id == id)
            && let Some(mut viewer) = self.surfaces.viewer.take()
        {
            viewer.release(cx);
        }
        let stopped = self.surfaces.open.remove(id);
        self.surfaces.around.leave(id);
        self.forget_lost_menu();
        if let Some(State::Running(session)) = stopped.map(|s| s.state) {
            // Killing a program waits for it.
            cx.background_executor()
                .spawn(async move { session.stop() })
                .detach();
        }
    }

    /// The project is being left: each panel starts again in the next one.
    pub(in crate::ui) fn stop_surfaces(&mut self, cx: &mut Context<Self>) {
        for id in self.surfaces.open.keys().cloned().collect::<Vec<_>>() {
            self.stop_surface(&id, cx);
        }
        self.surfaces.front = false;
    }

    /// Those switched off stop, and their panel leaves the side bar.
    pub(in crate::ui) fn surfaces_apply_activation(&mut self, cx: &mut Context<Self>) {
        if self.surface_id().is_some_and(|id| !self.active(id)) {
            self.nav.show_files();
        }
        for id in self.surfaces.open.keys().cloned().collect::<Vec<_>>() {
            if !self.active(&id) {
                self.stop_surface(&id, cx);
            }
        }
        self.start_headers(cx);
    }

    /// The extensions `ids` are not as they were. The one on screen starts again, which asks
    /// for its permission when that no longer holds.
    pub(in crate::ui) fn surface_changed(
        &mut self,
        ids: &BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        let shown = match self.nav.open_panel() {
            Some(Panel::Extension(at)) => self.panel_info(at).cloned(),
            _ => None,
        };
        if let Some(info) = shown.filter(|info| ids.contains(&info.id)) {
            self.start_surface(&info, cx);
        }
    }

    /// The permission of `id` was written: a panel that waits for it starts.
    pub(in crate::ui) fn surface_permitted(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.viewer_waiting(id)
            && let Some(viewer) = &self.surfaces.viewer
        {
            let path = viewer.path.clone();
            self.close_viewer(cx);
            self.open_viewer(&path, cx);
            return;
        }
        self.stop_surface(id, cx);
        if self.surface_id() == Some(id)
            && let Some(Panel::Extension(at)) = self.nav.open_panel()
        {
            self.open_surface(at, cx);
        }
    }

    pub(super) fn surface_act(
        &mut self,
        spot: Spot,
        id: &str,
        action: Action,
        cx: &mut Context<Self>,
    ) {
        let place = spot.place;
        let Some(surface) = self.surface_at(spot.panel) else {
            return;
        };
        surface.confirming = None;
        surface.picking = None;
        let (State::Running(session), Some(shown)) = (&surface.state, surface.shown(place)) else {
            return;
        };
        let sent = session.send(Event {
            place,
            revision: shown.view.revision,
            id: id.to_owned(),
            action,
            fields: surface.fields(place, cx),
        });
        // Closing one place leaves what the other waits for.
        match (id.is_empty(), place) {
            (true, Place::Bottom) => surface.asked_below = false,
            (true, _) => surface.asked = false,
            (false, _) => {
                (surface.asked, surface.asked_below) = (true, true);
                surface.outside = matches!(place, Place::Bottom | Place::Header);
            }
        }
        if let Err(problem) = sent {
            self.notice = Some(problem);
        }
        cx.notify();
    }

    pub(in crate::ui) fn close_surface(&mut self, cx: &mut Context<Self>) {
        if self.surfaces.viewer.is_some() {
            self.close_viewer(cx);
        } else if let Some(spot) = self.spot(Place::Main) {
            self.surface_act(spot, "", Action::Close, cx);
        }
        self.surfaces.front = false;
        self.refocus = true;
        cx.notify();
    }
}
