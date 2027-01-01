//! The Manage profiles view: the profiles of this computer on the left and the one chosen
//! on the right. Files are read and written off the GPUI thread, through the services.
use std::io;

use gpui::{
    AnyElement, Div, Entity, FocusHandle, Focusable, FontWeight, ScrollHandle, SharedString,
    Stateful,
};
use pr00fview_core::domain::agent::Agent;
use pr00fview_core::domain::profile::{Autocompact, Change, Profile, Refused, Setup};
use pr00fview_core::domain::session::Model;

use super::editor::{Editor, TextChanged};
use super::profiles::{EditFailure, Edited, set_stored, stored};
use super::settings::zpx;
use super::style::*;
use super::theme::ink;
use super::*;

/// The part of a profile a select or a field is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Orchestrator,
    Workers,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Agent,
    Model,
    Effort,
    Compact,
    Tokens,
}

impl Part {
    fn field(self) -> usize {
        match self {
            Self::Model => 0,
            Self::Effort => 1,
            Self::Tokens => 2,
            Self::Agent | Self::Compact => unreachable!("select only"),
        }
    }
}

fn native_limit(agent: Agent, window: Option<u64>) -> String {
    use pr00fview_core::domain::profile::native_tokens;
    if agent == Agent::ClaudeCode {
        return tr(
            "Claude ajusta el límite por modelo. En varios modelos recientes usa 400 000 tokens.",
            "Claude varies by model. Several recent models use 400,000 tokens.",
        )
        .into();
    }
    let size = window.unwrap_or(200_000);
    let name = agent.name();
    let Some(limit) = native_tokens(agent, size) else {
        return localize!(
            "{name} gestiona su propio límite.",
            "{name} manages its own limit."
        );
    };
    let count = ai::token_count(limit);
    let total = ai::token_count(size);
    if window.is_some() {
        localize!(
            "{name} por defecto · {count} de {total} tokens",
            "{name} default · {count} of {total} tokens"
        )
    } else {
        localize!(
            "Ejemplo con {name} · {count} de {total} tokens",
            "{name} example · {count} of {total} tokens"
        )
    }
}

const ROLES: [Role; 2] = [Role::Orchestrator, Role::Workers];

impl Role {
    fn at(self) -> usize {
        self as usize
    }

    fn setup(self, profile: &Profile) -> &Setup {
        match self {
            Self::Orchestrator => &profile.orchestrator,
            Self::Workers => &profile.workers,
        }
    }

    fn setup_mut(self, profile: &mut Profile) -> &mut Setup {
        match self {
            Self::Orchestrator => &mut profile.orchestrator,
            Self::Workers => &mut profile.workers,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Orchestrator => tr("Orquestador", "Orchestrator"),
            Self::Workers => "Workers",
        }
    }

    fn id(self, part: Part) -> &'static str {
        match (self, part) {
            (Self::Orchestrator, Part::Agent) => "orchestrator-agent",
            (Self::Orchestrator, Part::Model) => "orchestrator-model",
            (Self::Orchestrator, Part::Effort) => "orchestrator-effort",
            (Self::Orchestrator, Part::Compact) => "orchestrator-compact",
            (Self::Orchestrator, Part::Tokens) => "orchestrator-tokens",
            (Self::Workers, Part::Compact) => "workers-compact",
            (Self::Workers, Part::Tokens) => "workers-tokens",
            (Self::Workers, Part::Agent) => "workers-agent",
            (Self::Workers, Part::Model) => "workers-model",
            (Self::Workers, Part::Effort) => "workers-effort",
        }
    }
}

/// A name being written, and what it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Naming {
    New,
    Rename(String),
    Duplicate(String),
}

pub(super) struct Sheet {
    number: u64,
    profiles: Vec<Profile>,
    /// The name of the profile on the right; kept among those listed.
    chosen: String,
    pub(super) error: Option<String>,
    /// Why the last edit failed, shown once the list is read again.
    unsaved: Option<String>,
    loading: bool,
    /// An edit is being saved: another would be made from a stale list.
    busy: bool,
    models: Vec<(Agent, Vec<Model>)>,
    filter: Option<Agent>,
    more: bool,
    deleting: bool,
    naming: Option<Naming>,
    choosing: Option<(Role, Part)>,
    search: Entity<Editor>,
    name: Entity<Editor>,
    /// Model and effort of each role, written by hand when no catalog says what there is.
    fields: [[Entity<Editor>; 3]; 2],
    custom: [bool; 2],
    selects: [[ScrollHandle; 4]; 2],
    back: Option<FocusHandle>,
}

impl Sheet {
    #[cfg(all(test, target_os = "linux"))]
    fn selected(&self) -> Option<&str> {
        self.current().map(|profile| profile.name.as_str())
    }

    fn current(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name == self.chosen)
    }
}

/// Whether the profile is listed for what was typed and the agent chosen to filter by.
pub(super) fn matches_search(profile: &Profile, typed: &str, agent: Option<Agent>) -> bool {
    if agent.is_some_and(|agent| profile.orchestrator.agent != agent) {
        return false;
    }
    let typed = typed.trim().to_lowercase();
    let setups = [&profile.orchestrator, &profile.workers];
    let tuned = setups
        .iter()
        .flat_map(|setup| [&setup.tuning.model, &setup.tuning.effort])
        .flatten();
    std::iter::once(&profile.name)
        .chain(tuned)
        .any(|text| text.to_lowercase().contains(&typed))
}

type Choices = Vec<(Option<String>, String)>;

fn last_chosen() -> String {
    tr("Último elegido", "Last chosen").into()
}

/// The models to pick from, `None` meaning the one chosen last; empty when none is known.
/// The stored one stays listed even when the agent no longer announces it.
fn model_choices(models: &[Model], current: Option<&str>) -> Choices {
    if models.is_empty() {
        return Vec::new();
    }
    let listed = models.iter().map(|m| (Some(m.id.clone()), m.name.clone()));
    let mut choices: Choices = std::iter::once((None, last_chosen()))
        .chain(listed)
        .collect();
    if let Some(current) = current
        && !models.iter().any(|m| m.id == current)
    {
        choices.push((Some(current.into()), current.into()));
    }
    choices
}

/// The efforts of `model`, or of every model without one; empty when none is known.
fn effort_choices(models: &[Model], model: Option<&str>, current: Option<&str>) -> Choices {
    let mut efforts: Vec<&str> = Vec::new();
    let of_model = models
        .iter()
        .filter(|m| model.is_none_or(|model| m.id == model));
    for effort in of_model.flat_map(|m| &m.efforts) {
        if !efforts.contains(&effort.as_str()) {
            efforts.push(effort);
        }
    }
    if efforts.is_empty() {
        return Vec::new();
    }
    if let Some(current) = current
        && !efforts.contains(&current)
    {
        efforts.push(current);
    }
    let listed = efforts
        .into_iter()
        .map(|e| (Some(e.to_owned()), e.to_owned()));
    std::iter::once((None, last_chosen()))
        .chain(listed)
        .collect()
}

fn refusal(why: Refused) -> String {
    match why {
        Refused::EmptyName => tr("El nombre no puede estar vacío", "The name cannot be empty"),
        Refused::NameTaken => tr(
            "Ya hay un perfil con ese nombre",
            "There is already a profile with that name",
        ),
        Refused::ModelChanged => tr(
            "El modelo del perfil cambió. Revisá el perfil.",
            "The profile model changed. Check the profile.",
        ),
        Refused::Missing => tr(
            "Ese perfil ya no existe: recargá la lista",
            "That profile is gone: reload the list",
        ),
    }
    .into()
}

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_color(rgb(ink::muted())).child(text.into())
}

/// The color that tells an agent apart, wherever a profile names it.
pub(super) fn agent_color(agent: Agent) -> u32 {
    match agent {
        Agent::ClaudeCode => ink::amber(),
        Agent::Codex => ink::green(),
        Agent::OpenCode => ink::blue(),
        Agent::Antigravity => ink::red(),
        Agent::Pi => ink::slate(),
    }
}

/// The mark of an agent in its color.
pub(super) fn agent_mark(agent: Agent) -> AnyElement {
    sized_icon(agent_icon(agent), agent_color(agent), 1.)
}

/// A button that shows what it does with an icon.
fn marked(button: Stateful<Div>, mark: Icon, color: u32) -> Stateful<Div> {
    button
        .flex()
        .items_center()
        .gap(zpx(5.))
        .flex_row_reverse()
        .child(sized_icon(mark, color, 0.8))
}

pub(super) fn field(input: &Entity<Editor>) -> Div {
    div()
        .h(zpx(26.))
        .px(zpx(6.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(ink::border()))
        .child(input.clone())
}

impl ReviewView {
    /// A one-line field of the profile lists, which redraws as it is written.
    pub(super) fn profile_input(cx: &mut Context<Self>) -> Entity<Editor> {
        let input = cx.new(Editor::search_input);
        cx.subscribe(&input, |_, _, _: &TextChanged, cx| cx.notify())
            .detach();
        input
    }

    fn new_sheet(&mut self, cx: &mut Context<Self>) -> Sheet {
        let input = |cx: &mut Context<Self>| Self::profile_input(cx);
        thread_local! {
            static OPENED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        }
        OPENED.set(OPENED.get() + 1);
        Sheet {
            number: OPENED.get(),
            profiles: Vec::new(),
            chosen: self.profile_in_use(),
            error: None,
            unsaved: None,
            loading: true,
            busy: false,
            models: Vec::new(),
            filter: None,
            more: false,
            deleting: false,
            naming: None,
            choosing: None,
            search: input(cx),
            name: input(cx),
            fields: std::array::from_fn(|_| std::array::from_fn(|_| input(cx))),
            custom: [false; 2],
            selects: Default::default(),
            back: None,
        }
    }

    pub(super) fn open_manage_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.terminals.profile_menu = None;
        let mut sheet = self.new_sheet(cx);
        sheet.back = window.focused(cx);
        window.focus(&sheet.search.focus_handle(cx), cx);
        self.terminals.manage = Some(sheet);
        self.reload_profiles(cx);
        cx.notify();
    }

    fn close_manage_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(back) = self.terminals.manage.take().and_then(|sheet| sheet.back) {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    fn reload_profiles(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.terminals.manage else {
            return;
        };
        sheet.loading = true;
        let default = self.services.default_profile;
        let number = sheet.number;
        let (load, models) = (self.services.profiles, self.services.agent_models);
        let job = cx.background_executor().spawn(async move {
            // A catalog that cannot be read only means writing the name by hand.
            let models = Agent::ALL
                .map(|agent| (agent, models(agent).unwrap_or_default()))
                .to_vec();
            (load(), models, default())
        });
        cx.spawn(async move |this, cx| {
            let (read, models, default) = job.await;
            this.update(cx, |v, cx| {
                if let Ok(default) = default {
                    set_stored(&default);
                }
                // Closed meanwhile.
                if let Some(sheet) = &mut v.terminals.manage
                    && sheet.number == number
                {
                    sheet.models = models;
                    v.show_profiles(read, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Lists what was read, or says why it cannot be.
    fn show_profiles(&mut self, read: io::Result<Vec<Profile>>, cx: &mut Context<Self>) {
        let mut sheet = match self.terminals.manage.take() {
            Some(sheet) => sheet,
            None => self.new_sheet(cx),
        };
        sheet.loading = false;
        match read {
            Ok(profiles) => {
                self.terminals
                    .talks
                    .compact_settings
                    .replace(profiles.clone());
                sheet.profiles = profiles;
                sheet.error = sheet.unsaved.take();
            }
            Err(e) => {
                sheet.profiles.clear();
                sheet.error = Some(localize!(
                    "No se pudieron leer los perfiles: {e}",
                    "Could not read the profiles: {e}"
                ));
            }
        }
        self.terminals.manage = Some(sheet);
        let chosen = self.terminals.manage.as_ref().map(|s| s.chosen.clone());
        self.choose_listed(chosen.unwrap_or_default(), cx);
    }

    /// Shows `name` on the right, else the profile in use, else the first.
    fn choose_listed(&mut self, name: String, cx: &mut Context<Self>) {
        let in_use = self.profile_in_use();
        let Some(sheet) = &mut self.terminals.manage else {
            return;
        };
        let listed = |name: &str| sheet.profiles.iter().any(|p| p.name == name);
        sheet.chosen = [name, in_use]
            .into_iter()
            .find(|name| listed(name))
            .or_else(|| sheet.profiles.first().map(|p| p.name.clone()))
            .unwrap_or_default();
        sheet.more = false;
        sheet.deleting = false;
        sheet.naming = None;
        sheet.choosing = None;
        let current = sheet.current().cloned();
        for role in ROLES {
            let tuning = current.as_ref().map(|p| &role.setup(p).tuning);
            let tokens = current
                .as_ref()
                .and_then(|p| match role.setup(p).autocompact {
                    Autocompact::Tokens(n) => Some(n.to_string()),
                    _ => None,
                });
            sheet.custom[role.at()] = tokens.is_some();
            let texts = [
                tuning.and_then(|t| t.model.clone()),
                tuning.and_then(|t| t.effort.clone()),
                tokens,
            ];
            for (input, text) in sheet.fields[role.at()].iter().zip(texts) {
                input.update(cx, |input, cx| {
                    input.reset(text.as_deref().unwrap_or_default(), cx);
                });
            }
        }
        cx.notify();
    }

    fn edit_listed(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.terminals.manage else {
            return;
        };
        if std::mem::replace(&mut sheet.busy, true) {
            return;
        }
        self.save_profile_change(change, cx);
    }

    pub(super) fn save_profile_change(&mut self, change: Change, cx: &mut Context<Self>) {
        let edit = self.services.edit_profiles;
        let job = cx.background_executor().spawn(async move {
            let edited = edit(&change);
            (change, edited)
        });
        cx.spawn(async move |this, cx| {
            let (change, edited) = job.await;
            this.update(cx, |v, cx| v.profiles_edited(&change, edited, cx))
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn profiles_edited(&mut self, change: &Change, edited: Edited, cx: &mut Context<Self>) {
        if let Some(sheet) = &mut self.terminals.manage {
            sheet.busy = false;
        }
        if matches!(change, Change::Compact { .. }) {
            self.terminals.talks.compact_settings.saving = false;
            if edited.is_err() {
                self.refresh_compact_settings(cx);
            }
        }
        let (profiles, default) = match edited {
            Ok(edited) => edited,
            Err(failure) => {
                // Part of it may be on disk: what is listed is read again.
                let partly = matches!(failure, EditFailure::Io(_));
                let why = match failure {
                    EditFailure::Refused(why) => refusal(why),
                    EditFailure::Io(e) => {
                        localize!("No se pudo guardar: {e}", "Could not save: {e}")
                    }
                };
                if partly && let Some(sheet) = &mut self.terminals.manage {
                    sheet.unsaved = Some(why.clone());
                    self.reload_profiles(cx);
                }
                match &mut self.terminals.manage {
                    Some(sheet) => sheet.error = Some(why),
                    None => self.notice = Some(why),
                }
                return cx.notify();
            }
        };
        set_stored(&default);
        self.terminals
            .talks
            .compact_settings
            .replace(profiles.clone());
        let mut shown = None;
        match change {
            Change::Create(new) | Change::Set(new) => shown = Some(new.name.trim().to_owned()),
            Change::Duplicate { to, .. } => shown = Some(to.trim().to_owned()),
            Change::Rename { name, to } => {
                let to = to.trim();
                for profile in self.terminals.session_profiles.values_mut() {
                    if profile == name {
                        *profile = to.to_owned();
                    }
                }
                shown = Some(to.to_owned());
            }
            Change::Compact { .. } | Change::Delete { .. } | Change::SetDefault(_) => {}
        }
        if let Some(sheet) = &mut self.terminals.manage {
            let shown = shown.unwrap_or_else(|| sheet.chosen.clone());
            sheet.profiles = profiles;
            sheet.error = None;
            self.choose_listed(shown, cx);
        }
        cx.notify();
    }

    fn start_profile_name(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.terminals.manage else {
            return;
        };
        let text = match &naming {
            Naming::New => String::new(),
            Naming::Rename(name) => name.clone(),
            Naming::Duplicate(name) => localize!("{name} copia", "{name} copy"),
        };
        sheet.name.update(cx, |input, cx| input.reset(&text, cx));
        window.focus(&sheet.name.focus_handle(cx), cx);
        sheet.naming = Some(naming);
        sheet.more = false;
        sheet.deleting = false;
        sheet.error = None;
        cx.notify();
    }

    fn submit_name(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &self.terminals.manage else {
            return;
        };
        let to = sheet.name.read(cx).text().to_owned();
        let change = match sheet.naming.clone() {
            Some(Naming::New) => {
                let agent = ai::default_agent().map_or(Agent::ClaudeCode, ai::Starter::agent);
                Change::Create(Profile {
                    name: to,
                    orchestrator: Setup::plain(agent),
                    workers: Setup::plain(agent),
                })
            }
            Some(Naming::Rename(name)) => Change::Rename { name, to },
            Some(Naming::Duplicate(name)) => Change::Duplicate { name, to },
            None => return,
        };
        self.edit_listed(change, cx);
    }

    /// Saves one part of the chosen profile. Another agent has models of its own, so those
    /// of the one before are dropped.
    fn set_part(&mut self, role: Role, part: Part, value: Option<String>, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.terminals.manage else {
            return;
        };
        sheet.choosing = None;
        let Some(mut profile) = sheet.current().cloned() else {
            return;
        };
        let setup = role.setup_mut(&mut profile);
        match part {
            Part::Agent => {
                let Some(agent) = Agent::ALL
                    .into_iter()
                    .find(|a| Some(a.command()) == value.as_deref())
                    .filter(|agent| *agent != setup.agent)
                else {
                    return cx.notify();
                };
                *setup = Setup::plain(agent);
            }
            Part::Model => {
                if setup.tuning.model != value {
                    setup.tuning.model = value;
                    setup.autocompact = Autocompact::Global;
                }
            }
            Part::Compact if value.as_deref() == Some("tokens") => {
                sheet.custom[role.at()] = true;
                return cx.notify();
            }
            Part::Compact => {
                setup.autocompact = value
                    .as_deref()
                    .and_then(Autocompact::preset)
                    .unwrap_or_default();
            }
            Part::Tokens => {
                let Some(n) = value.and_then(|s| s.parse().ok()) else {
                    return cx.notify();
                };
                setup.autocompact = Autocompact::Tokens(n);
            }
            Part::Effort => setup.tuning.effort = value,
        }
        self.edit_listed(Change::Set(profile), cx);
    }

    fn save_field(&mut self, role: Role, part: Part, cx: &mut Context<Self>) {
        let Some(sheet) = &self.terminals.manage else {
            return;
        };
        let at = part.field();
        let text = sheet.fields[role.at()][at]
            .read(cx)
            .text()
            .trim()
            .to_owned();
        self.set_part(role, part, (!text.is_empty()).then_some(text), cx);
    }

    /// The keys while the view is open: nothing behind it may act. `false` leaves the key to
    /// the field that is being written.
    pub(super) fn manage_profiles_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(sheet) = &mut self.terminals.manage else {
            return false;
        };
        let is_focused = |input: &Entity<Editor>| input.focus_handle(cx).is_focused(window);
        let written = ROLES.into_iter().find_map(|role| {
            let fields = &sheet.fields[role.at()];
            let parts = [Part::Model, Part::Effort, Part::Tokens];
            let found = fields
                .iter()
                .zip(parts)
                .find(|(input, _)| is_focused(input));
            found.map(|(_, part)| (role, part))
        });
        let naming = is_focused(&sheet.name);
        let typing = naming || written.is_some() || is_focused(&sheet.search);
        match key {
            "escape" if sheet.choosing.take().is_some() => {}
            "escape" if sheet.naming.take().is_some() => {}
            "escape" if std::mem::take(&mut sheet.deleting) => {}
            "escape" if std::mem::take(&mut sheet.more) => {}
            "escape" => self.close_manage_profiles(window, cx),
            "enter" if naming => self.submit_name(cx),
            "enter" => {
                if let Some((role, part)) = written {
                    self.save_field(role, part, cx);
                }
            }
            _ => return !typing,
        }
        cx.notify();
        true
    }

    pub(super) fn manage_profiles(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let sheet = self.terminals.manage.as_ref()?;
        let header = row()
            .flex_none()
            .gap(zpx(10.))
            .px(zpx(18.))
            .py(zpx(12.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                div()
                    .text_size(zpx(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(ink::white()))
                    .child(tr("Perfiles", "Profiles")),
            )
            .child(muted(tr("En esta computadora", "On this computer")))
            .child(div().flex_1())
            .child(
                marked(
                    small_button(
                        "profiles-new",
                        tr("Nuevo perfil", "New profile").into(),
                        true,
                    ),
                    Icon::Plus,
                    ink::blue(),
                )
                .on_click(cx.listener(|v, _, window, cx| {
                    v.start_profile_name(Naming::New, window, cx);
                })),
            )
            .child(
                icon_button(
                    "profiles-refresh",
                    Icon::Refresh,
                    ink::blue(),
                    tr("Recargar", "Reload"),
                )
                .on_click(cx.listener(|v, _, _, cx| v.reload_profiles(cx))),
            )
            .child(
                icon_button(
                    "profiles-close",
                    Icon::Close,
                    ink::muted(),
                    tr("Cerrar", "Close"),
                )
                .on_click(cx.listener(|v, _, window, cx| v.close_manage_profiles(window, cx))),
            );
        let panel = div()
            .id("profiles-panel")
            .flex()
            .flex_col()
            .w(zpx(900.))
            .h(zpx(560.))
            .max_w_full()
            .max_h_full()
            .rounded(zpx(8.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::panel()))
            .text_size(zpx(12.))
            .text_color(rgb(ink::text()))
            .child(header)
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.profiles_list(sheet, cx))
                    .child(self.profile_detail(sheet, cx)),
            );
        Some(
            div()
                .id("profiles-modal")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(ink::scrim()))
                .child(panel),
        )
    }

    fn profiles_list(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Stateful<Div> {
        let typed = sheet.search.read(cx).text().to_owned();
        let chips = Agent::ALL.into_iter().filter_map(|agent| {
            let of_agent = sheet.profiles.iter();
            let count = of_agent.filter(|p| p.orchestrator.agent == agent).count();
            let on = sheet.filter == Some(agent);
            (count > 0).then(|| {
                marked(
                    small_button(
                        SharedString::from(format!("profiles-filter-{}", agent.command())),
                        format!("{} {count}", agent.name()),
                        true,
                    ),
                    agent_icon(agent),
                    agent_color(agent),
                )
                .when(on, |el| el.border_color(rgb(agent_color(agent))))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(sheet) = &mut v.terminals.manage {
                        sheet.filter = (!on).then_some(agent);
                        cx.notify();
                    }
                }))
            })
        });
        let in_use = self.profile_in_use();
        let found = sheet
            .profiles
            .iter()
            .enumerate()
            .filter(|(_, p)| matches_search(p, &typed, sheet.filter));
        let (used, others): (Vec<_>, Vec<_>) = found.partition(|(_, p)| p.name == in_use);
        let mut entry = |(at, profile): (usize, &Profile)| {
            let name = profile.name.clone();
            let model = profile.orchestrator.tuning.model.clone();
            let (leads, works) = (profile.orchestrator.agent, profile.workers.agent);
            row()
                .id(("profiles-entry", at))
                .flex_none()
                .gap(zpx(8.))
                .px(zpx(10.))
                .py(zpx(6.))
                .rounded(zpx(4.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::hover())))
                .when(sheet.chosen == name, |el| el.bg(rgb(ink::selected())))
                .child(agent_mark(leads))
                .children((works != leads).then(|| agent_mark(works)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(ink::white()))
                        .child(name.clone()),
                )
                .children(model.map(|model| muted(model).flex_none()))
                .on_click(cx.listener(move |v, _, _, cx| v.choose_listed(name.clone(), cx)))
        };
        let used: Vec<_> = used.into_iter().map(&mut entry).collect();
        let count = others.len();
        let others: Vec<_> = others.into_iter().map(&mut entry).collect();
        div()
            .id("profiles-list")
            .flex()
            .flex_col()
            .flex_none()
            .gap(zpx(6.))
            .w(zpx(280.))
            .p(zpx(12.))
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(ink::line()))
            .child(muted(tr(
                "Nombre, modelo o esfuerzo",
                "Name, model or effort",
            )))
            .child(field(&sheet.search).flex_none())
            .child(row().flex_none().flex_wrap().gap(zpx(4.)).children(chips))
            .when(!used.is_empty(), |el| {
                el.child(muted(tr("EN USO", "IN USE"))).children(used)
            })
            .child(muted(localize!(
                "TODOS LOS PERFILES {count}",
                "ALL PROFILES {count}"
            )))
            .children(others)
    }

    fn profile_detail(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Stateful<Div> {
        let detail = div()
            .id("profile-detail")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(zpx(12.))
            .p(zpx(18.))
            .overflow_y_scroll()
            .children(
                sheet
                    .error
                    .clone()
                    .map(|why| div().text_color(rgb(ink::red())).child(why)),
            )
            .children(sheet.naming.as_ref().map(|_| self.name_form(sheet, cx)));
        let Some(profile) = sheet.current() else {
            let why = match () {
                () if sheet.loading => tr("Leyendo los perfiles…", "Reading the profiles…"),
                () if sheet.error.is_some() => "",
                () => tr("Todavía no hay perfiles", "There are no profiles yet"),
            };
            // A file that cannot be understood is fixed by hand.
            let open = sheet.error.is_some().then(|| {
                small_button(
                    "profiles-file",
                    tr("Abrir profiles.json", "Open profiles.json").into(),
                    true,
                )
                .on_click(cx.listener(|v, _, window, cx| {
                    v.close_manage_profiles(window, cx);
                    v.open_profiles_file(window, cx);
                }))
            });
            return detail.child(muted(why)).child(row().children(open));
        };
        let name = profile.name.clone();
        let usable = self.profile_in_use() != name || stored() != name;
        let used = name.clone();
        let use_here = marked(
            small_button(
                "profile-use",
                tr("Usar perfil", "Use profile").into(),
                usable,
            ),
            Icon::Check,
            if usable { ink::blue() } else { ink::disabled() },
        )
        .when(usable, |el| {
            el.border_color(rgb(ink::blue()))
                .on_click(cx.listener(move |v, _, _, cx| v.select_profile(&used, cx)))
        });
        let more =
            small_button("profile-more", "⋯".into(), true).on_click(cx.listener(|v, _, _, cx| {
                if let Some(sheet) = &mut v.terminals.manage {
                    sheet.more = !sheet.more;
                    cx.notify();
                }
            }));
        let title = row()
            .flex_none()
            .gap(zpx(8.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(zpx(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(ink::white()))
                    .child(name.clone()),
            )
            .child(div().flex_1())
            .child(use_here)
            .child(
                div().relative().child(more).children(
                    sheet
                        .more
                        .then(|| dropdown(self.profile_actions(&name, cx))),
                ),
            );
        detail
            .child(title)
            .children(sheet.deleting.then(|| self.delete_question(&name, cx)))
            .children(ROLES.map(|role| self.role_box(sheet, profile, role, cx)))
    }

    fn profile_actions(&self, name: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let renamed = name.to_owned();
        let copied = name.to_owned();
        let entry = |id: &'static str, label: &'static str, mark: Icon, color: u32| {
            menu_entry(id, "", true)
                .flex()
                .items_center()
                .gap(zpx(8.))
                .child(sized_icon(mark, color, 0.8))
                .child(label)
        };
        menu_panel("profile-actions")
            .child(
                entry(
                    "profile-rename",
                    tr("Renombrar", "Rename"),
                    Icon::Edit,
                    ink::blue(),
                )
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.start_profile_name(Naming::Rename(renamed.clone()), window, cx);
                })),
            )
            .child(
                entry(
                    "profile-duplicate",
                    tr("Duplicar", "Duplicate"),
                    Icon::Plus,
                    ink::green(),
                )
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.start_profile_name(Naming::Duplicate(copied.clone()), window, cx);
                })),
            )
            .child(
                entry(
                    "profile-delete",
                    tr("Eliminar", "Delete"),
                    Icon::Trash,
                    ink::red(),
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    if let Some(sheet) = &mut v.terminals.manage {
                        sheet.more = false;
                        sheet.naming = None;
                        sheet.deleting = true;
                        cx.notify();
                    }
                })),
            )
    }

    fn name_form(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let save = small_reply_button(
            "profile-name-save",
            tr("Guardar", "Save").into(),
            Reply::Accept,
            !sheet.busy,
        )
        .on_click(cx.listener(|v, _, _, cx| v.submit_name(cx)));
        let cancel = small_reply_button(
            "profile-name-cancel",
            tr("Cancelar", "Cancel").into(),
            Reply::Cancel,
            true,
        )
        .on_click(cx.listener(|v, _, _, cx| {
            if let Some(sheet) = &mut v.terminals.manage {
                sheet.naming = None;
                cx.notify();
            }
        }));
        row()
            .flex_none()
            .gap(zpx(8.))
            .child(muted(tr("Nombre", "Name")))
            .child(field(&sheet.name).flex_1())
            .child(save)
            .child(cancel)
    }

    fn delete_question(&self, name: &str, cx: &mut Context<Self>) -> Div {
        let gone = name.to_owned();
        let delete = small_reply_button(
            "profile-delete-yes",
            tr("Eliminar", "Delete").into(),
            Reply::Accept,
            true,
        )
        .on_click(cx.listener(move |v, _, _, cx| {
            let name = gone.clone();
            v.edit_listed(Change::Delete { name }, cx);
        }));
        let cancel = small_reply_button(
            "profile-delete-no",
            tr("Cancelar", "Cancel").into(),
            Reply::Cancel,
            true,
        )
        .on_click(cx.listener(|v, _, _, cx| {
            if let Some(sheet) = &mut v.terminals.manage {
                sheet.deleting = false;
                cx.notify();
            }
        }));
        row()
            .flex_none()
            .flex_wrap()
            .gap(zpx(8.))
            .child(localize!(
                "¿Eliminar {name}? Las sesiones que lo usan no podrán crear workers.",
                "Delete {name}? Sessions that use it will not be able to spawn workers."
            ))
            .child(delete)
            .child(cancel)
    }

    fn role_box(
        &self,
        sheet: &Sheet,
        profile: &Profile,
        role: Role,
        cx: &mut Context<Self>,
    ) -> Div {
        let setup = role.setup(profile);
        let known = sheet.models.iter().find(|(agent, _)| *agent == setup.agent);
        let models = known.map_or(&[][..], |(_, models)| models.as_slice());
        let model = setup.tuning.model.as_deref();
        let effort = setup.tuning.effort.as_deref();
        let agents = Agent::ALL
            .into_iter()
            .map(|a| (Some(a.command().to_owned()), a.name().to_owned()))
            .collect();
        let agent = Some(setup.agent.command());
        let line = |label: &'static str, control: AnyElement| {
            row()
                .gap(zpx(10.))
                .child(muted(label).flex_none().w(zpx(94.)))
                .child(control)
        };
        let custom = sheet.custom[role.at()];
        let current = match setup.autocompact {
            _ if custom => Some("tokens".to_owned()),
            Autocompact::Global => None,
            Autocompact::Native => Some("native".to_owned()),
            Autocompact::Max => Some("max".to_owned()),
            Autocompact::Percent(p) => Some(p.to_string()),
            Autocompact::Tokens(_) => Some("tokens".to_owned()),
        };
        let window = self.compact_window(Some(setup));
        let inherited = ai::limit_label(ai::autocompact(), window);
        let mut choices = vec![
            (None, format!("Global · {inherited}")),
            (
                Some("native".into()),
                format!("{} · {}", setup.agent.name(), tr("por defecto", "default")),
            ),
        ];
        if let Autocompact::Percent(p) = setup.autocompact {
            choices.push((
                Some(p.to_string()),
                ai::limit_label(setup.autocompact, window),
            ));
        }
        choices.push((
            Some("max".into()),
            ai::limit_label(Autocompact::Max, window),
        ));
        choices.push((
            Some("tokens".into()),
            tr("Límite en tokens", "Token limit").into(),
        ));
        let compact = self.chosen_part(sheet, role, Part::Compact, choices, current.as_deref(), cx);
        let agent = self.chosen_part(sheet, role, Part::Agent, agents, agent, cx);
        let [model_part, effort_part] = [
            (Part::Model, model_choices(models, model), model),
            (Part::Effort, effort_choices(models, model, effort), effort),
        ]
        .map(|(part, choices, current)| {
            if choices.is_empty() {
                self.written_part(sheet, role, part, current, cx)
            } else {
                self.chosen_part(sheet, role, part, choices, current, cx)
            }
        });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(zpx(8.))
            .p(zpx(14.))
            .rounded(zpx(6.))
            .border_1()
            .border_color(rgb(ink::line()))
            .border_l_2()
            .border_color(rgb(agent_color(setup.agent)))
            .child(
                row()
                    .gap(zpx(8.))
                    .child(agent_mark(setup.agent))
                    .child(div().text_color(rgb(ink::white())).child(role.name())),
            )
            .child(line(tr("Agente", "Agent"), agent))
            .child(line(tr("Modelo", "Model"), model_part))
            .child(line(tr("Esfuerzo", "Effort"), effort_part))
            .child(line(tr("Compactar", "Auto-compact"), compact))
            .when(custom, |el| {
                let saved = match setup.autocompact {
                    Autocompact::Tokens(n) => Some(n.to_string()),
                    _ => None,
                };
                let input = &sheet.fields[role.at()][Part::Tokens.field()];
                let text = input.read(cx).text().trim();
                let valid = text.parse::<std::num::NonZeroU64>().is_ok();
                let save = small_reply_button(
                    role.id(Part::Tokens),
                    tr("Guardar", "Save").into(),
                    Reply::Accept,
                    valid && !sheet.busy && Some(text) != saved.as_deref(),
                )
                .on_click(cx.listener(move |v, _, _, cx| v.save_field(role, Part::Tokens, cx)));
                el.child(line(
                    "Tokens",
                    row()
                        .gap(zpx(8.))
                        .child(field(input).w(zpx(160.)))
                        .child(save)
                        .into_any_element(),
                ))
                .when(!valid, |el| {
                    el.child(
                        muted(tr(
                            "Ingresá un número entero mayor que cero.",
                            "Enter a whole number greater than zero.",
                        ))
                        .pl(zpx(104.)),
                    )
                })
            })
            .child(muted(native_limit(setup.agent, window)).pl(zpx(104.)))
    }

    fn chosen_part(
        &self,
        sheet: &Sheet,
        role: Role,
        part: Part,
        choices: Choices,
        current: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = choices
            .iter()
            .find(|(value, _)| value.as_deref() == current)
            .map_or_else(last_chosen, |(_, label)| label.clone());
        let open = sheet.choosing == Some((role, part));
        let choices = open.then(|| {
            choices
                .into_iter()
                .map(|(value, label)| {
                    let on = value.as_deref() == current;
                    let pick: Press = Box::new(cx.listener(move |v, _, _, cx| {
                        v.set_part(role, part, value.clone(), cx);
                    }));
                    (label, on, pick)
                })
                .collect()
        });
        let view = cx.entity().downgrade();
        select_box(
            role.id(part),
            label,
            &sheet.selects[role.at()][part as usize],
            choices,
            Box::new(cx.listener(move |v, _, _, cx| {
                if let Some(sheet) = &mut v.terminals.manage {
                    sheet.choosing = (!open).then_some((role, part));
                    cx.notify();
                }
            })),
            Box::new(move |_, cx| {
                view.update(cx, |v, cx| {
                    if let Some(sheet) = &mut v.terminals.manage {
                        sheet.choosing = None;
                        cx.notify();
                    }
                })
                .ok();
            }),
        )
        .into_any_element()
    }

    /// A model or an effort written by hand, saved with Enter or its button.
    fn written_part(
        &self,
        sheet: &Sheet,
        role: Role,
        part: Part,
        current: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = &sheet.fields[role.at()][part.field()];
        let changed = input.read(cx).text().trim() != current.unwrap_or_default();
        let save = changed.then(|| {
            small_reply_button(
                role.id(part),
                tr("Guardar", "Save").into(),
                Reply::Accept,
                !sheet.busy,
            )
            .on_click(cx.listener(move |v, _, _, cx| v.save_field(role, part, cx)))
        });
        row()
            .gap(zpx(8.))
            .child(field(input).w(zpx(260.)))
            .children(save)
            .children(current.is_none().then(|| muted(last_chosen())))
            .into_any_element()
    }
}

// Only Linux opens windows without a screen.
#[cfg(all(test, target_os = "linux"))]
#[path = "profiles_view_tests.rs"]
mod tests;
