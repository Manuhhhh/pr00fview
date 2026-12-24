//! The extensions of the workspace whose terminal is on screen, when it is not the open
//! project: what is on there, and the commands its files offer. The project keeps its own.
use super::{Prefs, Programs};
use crate::ui::{Context, ReviewView, localize, panel, settings};
use pr00fview_core::domain::{
    activation::{Activation, Scope},
    panel::Mode,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

pub(in crate::ui) struct Visited {
    pub(in crate::ui) folder: PathBuf,
    /// It was read; until then nothing is offered nor changed.
    ready: bool,
    pub(in crate::ui) trusted: bool,
    activation: Activation,
    settings: Prefs,
    commands: Commands,
    /// Tells its answer from that of an earlier visit.
    ticket: Arc<()>,
}

/// Where the commands of a project run.
#[derive(Default)]
pub(in crate::ui) struct Commands {
    pub(in crate::ui) programs: Programs,
    pub(in crate::ui) folders: HashMap<String, Vec<PathBuf>>,
    pub(in crate::ui) suffixes: HashSet<String>,
}

/// Whether listing the files of `folder` would go through everything the user has.
fn holds_home(folder: &Path) -> bool {
    std::env::var_os("HOME").is_some_and(|home| Path::new(&home).starts_with(folder))
}

impl ReviewView {
    /// The folder of the terminal on screen, when it is outside the open project.
    fn visited_folder(&self) -> Option<&Path> {
        if !self.terminals.shown {
            return None;
        }
        let session = self.terminals.sessions.get(self.terminals.selected?)?;
        let inside = |root: &PathBuf| session.cwd.starts_with(root);
        (!self.root.as_ref().is_some_and(inside)).then_some(&session.cwd)
    }

    /// Follows the terminal on screen to its workspace, and back to the project.
    pub(in crate::ui) fn follow_terminal(&mut self, cx: &mut Context<Self>) {
        let wanted = self.visited_folder();
        if self.ext.visited.as_ref().map(|v| v.folder.as_path()) == wanted {
            return;
        }
        let wanted = wanted.map(Path::to_owned);
        // They are about the workspace being left.
        self.ext.menu = None;
        self.ext.sliding = None;
        self.terminals.actions_menu = None;
        self.ext.visited = None;
        match wanted {
            Some(folder) => self.visit(folder, cx),
            None => self.color_as_active(cx),
        }
    }

    fn visit(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let ticket = Arc::new(());
        self.ext.visited = Some(Visited {
            folder: folder.clone(),
            ready: false,
            trusted: false,
            activation: Activation::default(),
            settings: Prefs::new(),
            commands: Commands::default(),
            ticket: ticket.clone(),
        });
        let services = self.services.clone();
        let job = cx.background_executor().spawn(async move {
            let (activation, problems) = match &services.activation {
                Some(activations) => (activations.load)(Some(&folder)),
                None => Default::default(),
            };
            let (settings, _) = (services.load_prefs)(&folder);
            let trusted = (services.external.trust)(&folder) == Some(true);
            let commands = match holds_home(&folder) {
                true => Commands::default(),
                false => panel::project_commands(&services, &folder),
            };
            (activation, problems, settings, trusted, commands)
        });
        cx.spawn(async move |this, cx| {
            let (activation, problems, settings, trusted, commands) = job.await;
            this.update(cx, |v, cx| {
                let visited = v.ext.visited.as_mut();
                let Some(visited) = visited.filter(|v| Arc::ptr_eq(&v.ticket, &ticket)) else {
                    return;
                };
                visited.ready = true;
                visited.trusted = trusted;
                visited.activation = activation;
                visited.settings = settings;
                visited.commands = commands;
                if let Some(problem) = problems.first() {
                    v.notice = Some(localize!(
                        "Activación de extensiones ignorada en parte: {problem}",
                        "Extension activation partly ignored: {problem}"
                    ));
                }
                v.color_as_active(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The visited workspace once read, for the commands of the footer.
    pub(in crate::ui) fn visited_commands(&self) -> Option<Option<&Commands>> {
        let visited = self.ext.visited.as_ref()?;
        Some(visited.ready.then_some(&visited.commands))
    }

    /// The workspace whose extensions are on screen.
    pub(in crate::ui) fn scoped_root(&self) -> Option<&PathBuf> {
        match &self.ext.visited {
            Some(visited) => Some(&visited.folder),
            None => self.root.as_ref(),
        }
    }

    /// In which list `id` is for that workspace.
    pub(super) fn scoped(&self, id: &str) -> Scope {
        match &self.ext.visited {
            Some(visited) => visited.activation.scope(id),
            None => self.ext.activation.scope(id),
        }
    }

    pub(in crate::ui) fn scoped_settings(&self) -> &Prefs {
        match &self.ext.visited {
            Some(visited) => &visited.settings,
            None => &self.ext.settings,
        }
    }

    /// Whether `id` is on for that workspace.
    pub(in crate::ui) fn scoped_active(&self, id: &str) -> bool {
        self.services.activation.is_none() || self.scoped(id) != Scope::Off
    }

    pub(in crate::ui) fn scoped_mode(&self, id: &str) -> Mode {
        match self.scoped_active(id) {
            true => self.scoped_settings().get(id).map_or(Mode::Auto, |p| p.0),
            false => Mode::Off,
        }
    }

    /// Colors code as the workspace on screen has it; whatever was read otherwise is
    /// colored again.
    fn color_as_active(&mut self, cx: &mut Context<Self>) {
        // Without activation each coloring has a switch of its own.
        if self.services.activation.is_none() {
            return;
        }
        let mut changed = false;
        for id in settings::COLORED {
            let on = self.scoped_active(id);
            if settings::coloring_on(id) != Some(on) {
                settings::set_coloring(id, on);
                changed = true;
            }
        }
        if changed {
            self.schedule_highlight_after(std::time::Duration::ZERO, cx);
            self.git_recolor();
            self.load_terminal_diff(cx);
            cx.refresh_windows();
        }
    }

    /// Moves extensions to a list of the visited workspace. One that is turned on is not
    /// left switched off there.
    pub(super) fn place_visited(&mut self, ids: Vec<String>, scope: Scope, cx: &mut Context<Self>) {
        let Some(set) = self.services.activation.as_ref().map(|a| a.set.clone()) else {
            return;
        };
        let Some(visited) = self.ext.visited.as_mut().filter(|v| v.ready) else {
            return;
        };
        let mut woken = Vec::new();
        for id in &ids {
            visited.activation.set(id, scope);
            // Which compiler builds the tests is a choice of its own.
            if scope == Scope::Off || [super::FLINT, "cargo"].contains(&id.as_str()) {
                continue;
            }
            let setting = match id.as_str() {
                "aeneas-lean" => super::NATIVE_CONTRACTS,
                id => id,
            };
            if let Some(prefs) = visited.settings.get_mut(setting)
                && prefs.0 == Mode::Off
            {
                prefs.0 = Mode::Auto;
                woken.push((setting.to_owned(), prefs.1.clone()));
            }
        }
        let folder = visited.folder.clone();
        self.color_as_active(cx);
        let save = self.services.save_prefs.clone();
        let job = cx.background_executor().spawn(async move {
            set(Some(&folder), &ids, scope)?;
            for (id, manual) in &woken {
                save(&folder, id, Mode::Auto, manual)?;
            }
            Ok::<_, std::io::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let stored = job.await;
            this.update(cx, |v, cx| {
                if let Err(e) = stored {
                    v.notice = Some(localize!(
                        "No se pudo guardar la activación: {e}",
                        "Could not store the activation: {e}"
                    ));
                    // What is stored is what counts: it is read again.
                    v.ext.visited = None;
                }
                // What is on or off everywhere is so in the project too.
                v.load_activation(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}
