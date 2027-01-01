//! The agent profile selector of the footer and the orchestrator it opens. The profiles
//! are read through the services; the window only remembers which one is selected.
use std::cell::RefCell;

use gpui::{
    AnyElement, ElementId, Entity, FocusHandle, Focusable, MouseButton, Pixels, Point, Window, div,
    prelude::*, rgb,
};
use pr00fview_core::domain::agent::{Agent, AiFeature};
use pr00fview_core::domain::profile::{self, Profile, Setup};

use super::ai::{self, Starter};
use super::editor::Editor;
use super::profiles_view::{agent_mark, field, matches_search};
use super::settings::zpx;
use super::style::*;
use super::terminals::footer_button;
use super::theme::ink;
use super::{Context, ReviewView, keys};
use crate::language::{localize, tr};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::ports::terminal::Command as Terminal;

pub(super) use pr00fview_core::domain::profile::SELECTED_PREFERENCE as SELECTED;

thread_local! {
    /// The name of the selected profile. Read and written on the GPUI thread only.
    static STORED: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Why an edit of the profiles was not saved.
#[derive(Debug)]
pub enum EditFailure {
    Refused(profile::Refused),
    Io(std::io::Error),
}

/// The profiles and the default, empty for none, as an edit left them.
pub type Edited = Result<(Vec<Profile>, String), EditFailure>;

pub(super) fn set_stored(name: &str) {
    STORED.set(name.trim().into());
}

pub(super) fn stored() -> String {
    STORED.with_borrow(Clone::clone)
}

pub(super) struct Menu {
    at: Point<Pixels>,
    profiles: Vec<Profile>,
    search: Entity<Editor>,
    /// Where the keyboard goes back to.
    back: Option<FocusHandle>,
}

impl Menu {
    /// The profiles listed for what was written, with their place in the file.
    fn listed(&self, cx: &gpui::App) -> impl Iterator<Item = (usize, &Profile)> {
        let typed = self.search.read(cx).text().to_owned();
        let profiles = self.profiles.iter().enumerate();
        profiles.filter(move |(_, profile)| matches_search(profile, &typed, None))
    }
}

/// Who orchestrates: the selected profile's, else the default agent, else Claude Code.
/// A selected profile that is no longer there opens nothing.
fn orchestrator(profiles: &[Profile], selected: &str) -> Result<Setup, profile::Missing> {
    Ok(match profile::chosen(profiles, selected)? {
        Some(profile) => profile.orchestrator.clone(),
        None => Setup::plain(ai::default_agent().map_or(Agent::ClaudeCode, Starter::agent)),
    })
}

impl ReviewView {
    pub(super) fn profile_problem(&mut self, e: std::io::Error, cx: &mut Context<Self>) {
        self.notice = Some(localize!(
            "No se pudieron leer los perfiles: {e}",
            "Could not read the profiles: {e}"
        ));
        cx.notify();
    }

    /// Reads the profiles, then does `then` with them or with why they cannot be read.
    pub(super) fn with_profiles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, std::io::Result<Vec<Profile>>, &mut Window, &mut Context<Self>)
        + 'static,
    ) {
        let (load, default) = (self.services.profiles, self.services.default_profile);
        let job = cx
            .background_executor()
            .spawn(async move { (load(), default()) });
        cx.spawn_in(window, async move |this, cx| {
            let (read, default) = job.await;
            this.update_in(cx, |v, window, cx| {
                // Another window may have renamed or changed it.
                if let Ok(default) = default {
                    set_stored(&default);
                }
                then(v, read, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// A new integrated chat with the orchestrator of the selected profile.
    pub(super) fn open_orchestrator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !ai::enabled(AiFeature::Agents) {
            return;
        }
        self.open_profile_agent(self.profile_in_use(), None, window, cx);
    }

    /// Keep the profile and destination chosen when the shortcut was pressed.
    pub(super) fn open_profile_agent(
        &mut self,
        name: String,
        session: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_profiles(window, cx, move |v, read, window, cx| {
            if !ai::enabled(AiFeature::Agents) {
                return;
            }
            let read = match read {
                Err(e) if !name.is_empty() => return v.profile_problem(e, cx),
                read => read.unwrap_or_default(),
            };
            let Ok(setup) = orchestrator(&read, &name) else {
                v.notice = Some(localize!(
                    "El perfil {name} ya no existe: elegí otro",
                    "The profile {name} is gone: choose another"
                ));
                return cx.notify();
            };
            if let Some(id) = session
                && (v.terminals.selected != Some(id) || v.terminals.sessions.get(id).is_none())
            {
                return;
            }
            v.terminals.preset = setup.tuning;
            v.terminals.preset_profile = (!name.is_empty()).then_some(name);
            let starter = Some(Starter::Integrated(setup.agent));
            if session.is_some() {
                v.new_tab(starter, window, cx);
            } else {
                v.new_session_with(starter, window, cx);
            }
        });
    }

    /// The tab of the session on screen whose profile the selection changes: its
    /// orchestrator's chat, as a worker has none of its own. None with no session shown.
    pub(super) fn session_tab(&self) -> Option<u64> {
        if !self.terminals.visible() {
            return None;
        }
        let current = self.terminals.current_tab()?.id;
        let shown = self.terminals.session_of(current)?;
        let sessions = &self.terminals.sessions;
        let owner = sessions.orchestrator(shown).unwrap_or(shown);
        let session = sessions.get(owner)?;
        let chat = |tab: u64| sessions.integrated_agent(tab).is_some();
        if owner == shown && chat(current) {
            return Some(current);
        }
        let first = session.tabs.iter().find(|tab| chat(tab.id));
        Some(first.map_or_else(|| session.active_tab().id, |tab| tab.id))
    }

    /// The name of the profile of the session on screen, else the last selection; empty for none.
    pub(super) fn profile_in_use(&self) -> String {
        self.session_tab()
            .and_then(|tab| self.terminals.session_profiles.get(&tab).cloned())
            .unwrap_or_else(stored)
    }

    /// Remember every explicit choice, including "No profile", for the next launch.
    pub(super) fn select_profile(&mut self, name: &str, cx: &mut Context<Self>) {
        self.terminals.profile_menu = None;
        if let Some(tab) = self.session_tab() {
            self.terminals.command(Terminal::SessionProfile {
                tab,
                profile: name.into(),
            });
        }
        set_stored(name);
        self.persist(SELECTED, name.into(), cx);
    }

    pub(super) fn open_profiles_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file = self.services.profiles_file;
        let job = cx.background_executor().spawn(async move { file() });
        cx.spawn_in(window, async move |this, cx| {
            let file = job.await;
            this.update_in(cx, |v, _, cx| match file {
                Ok(file) => v.open_external(vec![file], cx),
                Err(e) => v.profile_problem(e, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Shows the list at `at` with its search taking the keyboard.
    pub(super) fn open_profile_menu(
        &mut self,
        at: Point<Pixels>,
        profiles: Vec<Profile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = Self::profile_input(cx);
        let back = window.focused(cx);
        window.focus(&search.focus_handle(cx), cx);
        self.terminals.profile_menu = Some(Menu {
            at,
            profiles,
            search,
            back,
        });
        cx.notify();
    }

    pub(super) fn close_profile_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(back) = self
            .terminals
            .profile_menu
            .take()
            .and_then(|menu| menu.back)
        {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    /// The keys while the list is open. `false` leaves the key to what is being searched.
    pub(super) fn profile_menu_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = &self.terminals.profile_menu else {
            return false;
        };
        let searching = menu.search.focus_handle(cx).is_focused(window);
        match key {
            "escape" => self.close_profile_menu(window, cx),
            "enter" => {
                let first = menu.listed(cx).next().map(|(_, p)| p.name.clone());
                if let Some(name) = first {
                    self.close_profile_menu(window, cx);
                    self.select_profile(&name, cx);
                }
            }
            _ => return !searching,
        }
        true
    }

    /// The footer entry naming the selected profile; none with AI agents off.
    pub(super) fn profile_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !ai::enabled(AiFeature::Agents) {
            return None;
        }
        let name = self.profile_in_use();
        let label = match name.is_empty() {
            true => tr("Sin perfil", "No profile").to_owned(),
            false => localize!("Perfil: {name}", "Profile: {name}"),
        };
        let button = footer_button("footer-profile", Icon::Logo, label, ink::blue());
        Some(button.on_mouse_down(
            MouseButton::Left,
            cx.listener(|v, event: &gpui::MouseDownEvent, window, cx| {
                window.prevent_default();
                let at = event.position;
                v.with_profiles(window, cx, move |v, read, window, cx| {
                    // The menu opens anyway: it is where the file is fixed or left.
                    let profiles = read.unwrap_or_else(|e| {
                        v.profile_problem(e, cx);
                        Vec::new()
                    });
                    v.open_profile_menu(at, profiles, window, cx);
                });
            }),
        ))
    }

    pub(super) fn profile_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.terminals.profile_menu.as_ref()?;
        let in_use = self.profile_in_use();
        let selected = profile::selected(&menu.profiles, &in_use).map(|p| p.name.clone());
        // The marks have a column of their own, so every name starts at the same place.
        let entry = |id: ElementId, marks: Vec<AnyElement>, label: String, on: bool| {
            menu_entry(id, "", true)
                .flex()
                .flex_none()
                .items_center()
                .gap(zpx(8.))
                .when(on, |el| el.bg(rgb(ink::selected())))
                .child(row().flex_none().w(zpx(36.)).gap(zpx(4.)).children(marks))
                .child(div().min_w_0().truncate().child(label))
        };
        let none = entry(
            "profile-none".into(),
            vec![],
            tr("Sin perfil", "No profile").into(),
            selected.is_none(),
        )
        .on_click(cx.listener(|v, _, window, cx| {
            v.close_profile_menu(window, cx);
            v.select_profile("", cx);
        }));
        let profiles = menu.listed(cx).map(|(at, profile)| {
            let name = profile.name.clone();
            let chosen = selected.as_ref() == Some(&name);
            let (leads, works) = (profile.orchestrator.agent, profile.workers.agent);
            let mut marks = vec![agent_mark(leads)];
            marks.extend((works != leads).then(|| agent_mark(works)));
            entry(("profile", at).into(), marks, name.clone(), chosen).on_click(cx.listener(
                move |v, _, window, cx| {
                    v.close_profile_menu(window, cx);
                    v.select_profile(&name, cx);
                },
            ))
        });
        let profiles: Vec<_> = profiles.collect();
        let key = keys::hint(Command::NewOrchestrator);
        let open = entry(
            "profile-open".into(),
            vec![sized_icon(Icon::Plus, ink::green(), 0.8)],
            localize!("Nuevo orquestador{key}", "New orchestrator{key}"),
            false,
        )
        .on_click(cx.listener(|v, _, window, cx| {
            v.close_profile_menu(window, cx);
            v.open_orchestrator(window, cx);
        }));
        let manage = entry(
            "profile-manage".into(),
            vec![sized_icon(Icon::Settings, ink::blue(), 0.8)],
            tr("Administrar perfiles…", "Manage profiles…").into(),
            false,
        )
        .on_click(cx.listener(|v, _, window, cx| {
            v.close_profile_menu(window, cx);
            v.open_manage_profiles(window, cx);
        }));
        let search = row()
            .flex_none()
            .gap(zpx(8.))
            .px(zpx(10.))
            .pb(zpx(4.))
            .child(sized_icon(Icon::Search, ink::muted(), 0.8))
            .child(field(&menu.search).flex_1());
        let panel = menu_panel("profile-menu")
            .max_h(self.nav.look.window.height * 0.8)
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|v, _, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                v.close_profile_menu(window, cx);
            }))
            .w(zpx(310.))
            .child(search)
            .child(none)
            .children(profiles)
            .child(div().h(zpx(1.)).my(zpx(4.)).bg(rgb(ink::line())))
            .child(open)
            .child(manage);
        Some(context_menu(menu.at, panel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::domain::profile::Tuning;

    #[test]
    fn the_orchestrator_is_of_the_selected_profile_or_the_default_agent() {
        let role = Setup {
            autocompact: profile::Autocompact::Global,
            agent: Agent::Codex,
            tuning: Tuning {
                model: Some("m".into()),
                effort: None,
            },
        };
        let profiles = [Profile {
            name: "Cheap".into(),
            orchestrator: role.clone(),
            workers: Setup::plain(Agent::Pi),
        }];
        assert_eq!(orchestrator(&profiles, "Cheap"), Ok(role));
        ai::set_default_agent("pi");
        assert_eq!(orchestrator(&profiles, ""), Ok(Setup::plain(Agent::Pi)));
        ai::set_default_agent("");
        assert_eq!(orchestrator(&profiles, "gone"), Err(profile::Missing));
    }
}
