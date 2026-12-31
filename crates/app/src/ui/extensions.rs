//! Settings → Extensions: one row per integration and the preference behind it.
use super::preferences_view::Category as Page;
use super::surface::{BindPanel, PanelInfo};
use super::*;
use crate::ui::{glide::Glide, theme::ink};
use gpui::{MouseDownEvent, ScrollHandle, SharedString, Stateful};
use pr00fview_core::domain::actions::Action;
use pr00fview_core::domain::activation::{Activation, Scope};
use pr00fview_core::{
    application::panel::Settings,
    domain::{
        panel::{Category, Mode},
        remote::{ExtensionLink, NewerRelease, Offer, ReleaseCheck},
    },
    ports::{
        extension::{Detection, Provider},
        lint::Linter,
        lsp::LanguageServer,
    },
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

mod board;

/// The native Lean integration. It has no provider: the theorem catalog is its reader.
pub(super) const LEAN: &str = "lean";
/// Where a project's choice about the native Aeneas + Lean contracts is stored. It is not
/// the manifest id, which an installed program may take for itself.
const NATIVE_CONTRACTS: &str = "native-aeneas";
/// The compiler of Rust tests: Flint when its mode is on for the project, else Cargo.
pub(super) const FLINT: &str = "flint";
/// Always on, so that no value is shown for want of turning it on.
const DOTENV: &str = "dotenv";
const MARKDOWN: &str = "markdown";

pub type Bind = Arc<dyn Fn(&Path, Arc<AtomicBool>) -> Vec<Box<dyn Provider>> + Send + Sync>;
pub type Allowed = Arc<dyn Fn(&Path) -> HashSet<String> + Send + Sync>;
pub type Allow = Arc<dyn Fn(&Path, &str, bool) -> std::io::Result<()> + Send + Sync>;

pub type BindLinters = Arc<dyn Fn(&Path) -> Vec<Box<dyn Linter>> + Send + Sync>;
pub type BindServers = Arc<dyn Fn(&Path) -> Vec<Box<dyn LanguageServer>> + Send + Sync>;

/// What a program that is not a provider does, for the permission it asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Runs {
    Provider,
    Linter,
    Server,
    Panel,
    Viewer,
}

/// An integration that ships with Pr00fview, as its manifest declares it.
#[derive(Clone)]
pub struct NativeInfo {
    pub id: String,
    pub name: String,
    pub category: String,
    #[cfg_attr(not(all(test, target_os = "linux")), allow(dead_code))]
    pub suffixes: Vec<String>,
}

/// An installed appearance extension: what it brings, to list it and remove it.
#[derive(Clone)]
pub struct AppearanceInfo {
    pub folder: String,
    pub palettes: bool,
    pub icons: bool,
    pub coloring: bool,
    pub actions: Vec<Action>,
}

/// Removes an appearance extension and returns the palettes that remain. Blocking.
pub type Uninstall = Arc<
    dyn Fn(&str) -> std::io::Result<Vec<pr00fview_core::domain::palette::Palette>> + Send + Sync,
>;

/// Which built-in tools a project is missing, each with the command that installs it.
pub type Missing = Arc<dyn Fn(&Path) -> HashMap<String, Option<String>> + Send + Sync>;
/// Installs a built-in tool. Blocking, and it goes to the network.
pub type Install = Arc<dyn Fn(&Path, &str) -> std::io::Result<()> + Send + Sync>;

/// Installs the extension in a folder and returns where it went. Blocking.
pub type Add = Arc<dyn Fn(&Path) -> std::io::Result<PathBuf> + Send + Sync>;
/// Installs what was downloaded and returns where each extension went. Blocking.
pub type InstallOffer = Arc<dyn Fn() -> std::io::Result<Vec<PathBuf>> + Send + Sync>;
/// Downloads the extensions of a GitHub repository, to be seen before they are installed.
/// Blocking, and it goes to the network.
pub type FetchLink =
    Arc<dyn Fn(&ExtensionLink) -> std::io::Result<(Offer, InstallOffer)> + Send + Sync>;

/// Looks for later releases of what came from GitHub. Blocking, and it goes to the network.
pub type CheckReleases = Arc<dyn Fn() -> std::io::Result<ReleaseCheck> + Send + Sync>;
/// Puts a release in the place of what is installed. Blocking, and it goes to the network.
pub type InstallRelease = Arc<dyn Fn(&NewerRelease) -> std::io::Result<()> + Send + Sync>;

/// Installed providers and their per-project permission to run.
type Trusted = Arc<dyn Fn(&Path) -> Option<bool> + Send + Sync>;
type RememberTrust = Arc<dyn Fn(&Path, bool) -> std::io::Result<()> + Send + Sync>;

#[derive(Clone)]
pub struct External {
    /// What ships with Pr00fview; listed in Settings, never asking for permission.
    pub natives: Vec<NativeInfo>,
    /// Installed palettes and icons.
    pub appearances: Vec<AppearanceInfo>,
    /// What the built-in extensions offer to run, by their id.
    pub actions: Vec<(String, Vec<Action>)>,
    pub uninstall: Uninstall,
    pub add: Add,
    pub fetch_link: FetchLink,
    pub check_releases: CheckReleases,
    pub install_release: InstallRelease,
    /// Ids of the linters and servers that ship with Pr00fview.
    pub bundled: HashSet<String>,
    pub missing: Missing,
    pub install: Install,
    /// Id and display name of each one.
    pub names: Vec<(String, String)>,
    /// Ids of the installed ones that also run the tests they list.
    pub runners: HashSet<String>,
    /// The providers for a workspace; the flag cancels their running reads.
    pub bind: Bind,
    /// Ids allowed to run their current files in a workspace.
    pub allowed: Allowed,
    pub allow: Allow,
    /// Whether the user trusts a folder to run its code; `None` when never asked.
    pub trust: Trusted,
    pub remember_trust: RememberTrust,
    /// Installed linters; they are not providers and have no panel.
    pub linters: Vec<LinterInfo>,
    /// The linters for a workspace.
    pub lint: BindLinters,
    /// Installed language servers; like linters, they have no panel.
    pub servers: Vec<ServerInfo>,
    /// The language servers for a workspace.
    pub serve: BindServers,
    /// The extensions with a panel of their own, in the order of their buttons.
    pub panels: Vec<PanelInfo>,
    pub viewers: Vec<super::surface::ViewerInfo>,
    pub panel: BindPanel,
    /// Kills every server and panel process before returning, and lets no other one start.
    pub kill_servers: Arc<dyn Fn() + Send + Sync>,
}

impl Default for External {
    fn default() -> Self {
        Self {
            natives: Vec::new(),
            appearances: Vec::new(),
            actions: Vec::new(),
            uninstall: Arc::new(|_| Err(std::io::ErrorKind::Unsupported.into())),
            add: Arc::new(|_| Err(std::io::ErrorKind::Unsupported.into())),
            fetch_link: Arc::new(|_| Err(std::io::ErrorKind::Unsupported.into())),
            check_releases: Arc::new(|| Ok(ReleaseCheck::default())),
            install_release: Arc::new(|_| Err(std::io::ErrorKind::Unsupported.into())),
            bundled: HashSet::new(),
            missing: Arc::new(|_| HashMap::new()),
            install: Arc::new(|_, _| Err(std::io::ErrorKind::Unsupported.into())),
            names: Vec::new(),
            runners: HashSet::new(),
            bind: Arc::new(|_, _| Vec::new()),
            allowed: Arc::new(|_| HashSet::new()),
            // Unwired: nothing is trusted, and no folder is asked about on opening.
            trust: Arc::new(|_| Some(false)),
            remember_trust: Arc::new(|_, _| Ok(())),
            allow: Arc::new(|_, _, _| Ok(())),
            linters: Vec::new(),
            lint: Arc::new(|_| Vec::new()),
            servers: Vec::new(),
            serve: Arc::new(|_| Vec::new()),
            panels: Vec::new(),
            viewers: Vec::new(),
            panel: Arc::new(|_, _, _| None),
            kill_servers: Arc::new(|| {}),
        }
    }
}

/// Stored choice of every integration: its mode and the files picked by hand.
pub type Prefs = HashMap<String, (Mode, Vec<PathBuf>)>;

/// The extension settings of the open project and what the last gather learned.
#[derive(Default)]
pub(super) struct Programs {
    pub cargo: Vec<PathBuf>,
    /// The Blood packages with an entry, and the namespace it is in.
    pub blood: Vec<(PathBuf, String)>,
}

type Shrunk = Glide<3>;

impl Default for Shrunk {
    fn default() -> Self {
        Self::at([0.; 3])
    }
}

#[derive(Default)]
pub(super) struct Extensions {
    pub settings: Prefs,
    pub activation: Activation,
    /// What detection found, per provider that ran in the last gather.
    pub detections: HashMap<String, Vec<Detection>>,
    /// The packages with something to run, as of the last gather.
    pub programs: Programs,
    /// Where the last gather looked for the project's own Flint launcher, and whether it was there.
    pub local_flint: Option<(PathBuf, bool)>,
    /// Where each extension's commands run for the project as a whole.
    pub folders: HashMap<String, Vec<PathBuf>>,
    /// The file name endings of the commands that some file of the project has.
    pub suffixes: HashSet<String>,
    /// The colors of the code quoted in the panel's rows, by their text.
    pub code_colors: HashMap<String, super::style::Highlights>,
    /// Installed providers allowed to run here, as of the last gather.
    pub allowed: HashSet<String>,
    /// The provider whose permission waits for a second press.
    pub confirming: Option<String>,
    /// Stops the reads of the last gather.
    pub cancel: Arc<AtomicBool>,
    /// A provider's missing local tool, as text.
    pub tools: HashMap<String, String>,
    /// Stored preferences are still being read; the panel waits so an `Off` never flashes.
    pub pending: bool,
    pub saving: bool,
    /// Integrations changed while a save was running: saved again with the latest choice.
    pub resave: Vec<String>,
    /// The switch being dragged.
    sliding: Option<board::Sliding>,
    /// The selected extension and its available actions.
    menu: Option<board::ScopeMenu>,
    /// The extension whose gear was pressed: its card is marked in Settings.
    pub marked: Option<String>,
    /// The scroll of the cards in Settings.
    pub page: ScrollHandle,
    /// The only category the side panel lists; all of them when none.
    pub category: Option<String>,
    /// The list of the side panel that takes the room of the others.
    expanded: Option<Scope>,
    /// How much each list has given way to it, from 0 to 1.
    shrunk: Shrunk,
    /// The extensions of the side panel are folded in Settings.
    pub listed_folded: bool,
    /// Those hidden from it are unfolded there.
    pub hidden_open: bool,
    /// The list of categories is open.
    pub picking_category: bool,
    /// Where the select is: a press there is not a press outside its list.
    select: ScrollHandle,
    /// The menu of the «+», which installs or creates an extension, is open.
    pub adding: bool,
    /// The window where the link of a repository is written.
    pub linking: Option<super::own_extensions::Linking>,
    /// Counts the links looked up; only what the last one names is shown.
    pub link_epoch: u64,
    /// An extension from a repository is being installed or updated.
    pub downloading: bool,
    /// The later releases found and not installed yet.
    pub newer: Vec<NewerRelease>,
    /// Counts the looks for them; only what the last one found is used.
    pub release_epoch: u64,
    /// Where the «+» is, like `select`.
    pub plus: ScrollHandle,
    /// Appearance extensions removed since they were last read.
    pub removed: HashSet<String>,
    /// What the folders of the extensions held when they were last read.
    pub seen: super::reloading::Stamp,
    /// The folders that something was writing in at the last look.
    pub restless: BTreeSet<PathBuf>,
    /// The data extensions that were off then.
    pub off: BTreeSet<String>,
    /// Counts the times they were asked to be read again; only the last one is used.
    pub reload_epoch: u64,
    pub reloading: bool,
    /// Built-in tools not found, as of the last look.
    pub missing: HashMap<String, Option<String>>,
    pub installing: HashSet<String>,
}

impl Extensions {
    /// Keep machine-wide installation state and the snapshot of the loaded services.
    pub fn leave_project(&mut self) {
        let old = std::mem::take(self);
        *self = Self {
            seen: old.seen,
            off: old.off,
            restless: old.restless,
            // Discard loads started with the previous project's activation.
            reload_epoch: old.reload_epoch + 1,
            linking: old.linking,
            listed_folded: old.listed_folded,
            hidden_open: old.hidden_open,
            link_epoch: old.link_epoch,
            downloading: old.downloading,
            newer: old.newer,
            release_epoch: old.release_epoch,
            ..Self::default()
        };
    }
}

/// The languages whose parts share one entry: id, name and parts, in the order shown.
const STACKS: [(&str, &str, &[&str]); 5] = [
    ("stack-rust", "Rust", &["rust", "rust-lsp", "rust-tests"]),
    (
        "stack-typescript",
        "TypeScript",
        &["typescript", "typescript-lsp"],
    ),
    (
        "stack-docker",
        "Docker",
        &["docker", "docker-lsp", "docker-lint"],
    ),
    ("stack-lean", "Lean", &["lean-coloring", "lean-lsp", "lean"]),
    (
        "stack-blood",
        "Blood",
        &[
            "blood",
            "blood-lsp",
            "blood-contracts",
            "blood-refinements",
            "blood-tests",
        ],
    ),
];

impl Listed {
    /// The names of the installed folders it stands for.
    pub(super) fn folders(&self) -> Vec<&str> {
        match &self.kind {
            Kind::Stack(parts) => parts.iter().flat_map(Self::folders).collect(),
            _ if self.built_in => Vec::new(),
            _ => vec![&self.id],
        }
    }

    /// Its categories, or those of its parts.
    fn categories(&self) -> Vec<&str> {
        match &self.kind {
            Kind::Stack(parts) => parts.iter().map(|p| p.category.as_str()).collect(),
            _ => vec![&self.category],
        }
    }

    /// Whether its name or description, or that of a part, holds `query` (lowercase).
    fn matches(&self, query: &str) -> bool {
        self.name.to_lowercase().contains(query)
            || self.description.to_lowercase().contains(query)
            || matches!(&self.kind, Kind::Stack(parts) if parts.iter().any(|p| p.matches(query)))
    }
}

/// Puts the parts of a language under one entry, where the first of them was listed.
/// A language with a single part installed keeps that part as it is.
fn grouped(mut listed: Vec<Listed>) -> Vec<Listed> {
    for (id, name, ids) in STACKS {
        let Some(at) = listed.iter().position(|e| ids.contains(&e.id.as_str())) else {
            continue;
        };
        if listed
            .iter()
            .filter(|e| ids.contains(&e.id.as_str()))
            .count()
            < 2
        {
            continue;
        }
        let parts: Vec<Listed> = ids
            .iter()
            .filter_map(|id| {
                let found = listed.iter().position(|e| e.id == *id)?;
                Some(listed.remove(found))
            })
            .collect();
        let labels: Vec<&str> = parts.iter().map(|p| category_label(&p.category)).collect();
        let stack = Listed {
            id: id.into(),
            name: name.into(),
            description: labels.join(" · "),
            category: String::new(),
            built_in: parts.iter().all(|p| p.built_in),
            kind: Kind::Stack(parts),
        };
        listed.insert(at.min(listed.len()), stack);
    }
    listed
}

/// One extension as the side panel lists it.
pub(super) struct Listed {
    pub id: String,
    pub name: String,
    pub description: String,
    /// As a manifest names it: "tests", "coloring"…
    pub category: String,
    /// Shipped with Pr00fview, or installed on this machine.
    pub built_in: bool,
    kind: Kind,
}

enum Kind {
    /// The parts of one language, under one entry.
    Stack(Vec<Listed>),
    Row(IntegrationRow),
    Program(Runs),
    Native,
    Appearance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct IntegrationRow {
    pub id: String,
    pub name: String,
    pub mode: Mode,
    pub reason: Option<String>,
    pub tool_missing: Option<String>,
    pub manual: Vec<PathBuf>,
    /// Whether an installed provider may run here; `None` for built-in integrations.
    pub permission: Option<bool>,
}

pub(super) fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Auto => tr("Automática", "Automatic"),
        Mode::On => tr("Activada", "On"),
        Mode::Off => tr("Desactivada", "Off"),
    }
}

#[cfg(all(test, target_os = "linux"))]
fn built_in() -> &'static str {
    tr("Extensión nativa", "Built-in extension")
}

pub(super) fn category_label(category: &str) -> &'static str {
    match category {
        "actions" => tr("Comandos", "Commands"),
        "compiler" => tr("Compiladores", "Compilers"),
        "tests" => "Tests",
        "properties" => tr("Propiedades", "Properties"),
        "catalog" => tr("Catálogo", "Catalog"),
        "contracts" => tr("Contratos", "Contracts"),
        "effects" => tr("Efectos", "Effects"),
        "refinements" => tr("Refinamientos", "Refinements"),
        "coloring" => tr("Coloreado", "Coloring"),
        "palette" => tr("Paleta", "Palette"),
        "icons" => tr("Iconos", "Icons"),
        "viewer" => tr("Visores", "Viewers"),
        "panel" => tr("Paneles", "Panels"),
        "linter" => "Linter",
        "lsp" => "LSP",
        _ => tr("Otras", "Other"),
    }
}

pub(super) fn provider_name(id: &str) -> String {
    match id {
        "vitest" => "Vitest".into(),
        "tla-ts" => "TLA-ts".into(),
        LEAN => "Lean".into(),
        other => other.into(),
    }
}

/// The rows to show. An `Off` integration did not run, so it has no reason or missing tool.
pub(super) fn integration_rows(
    ids: &[String],
    settings: &Prefs,
    detections: &HashMap<String, Vec<Detection>>,
    tools: &HashMap<String, String>,
) -> Vec<IntegrationRow> {
    ids.iter()
        .map(|id| {
            let (mode, manual) = settings.get(id).cloned().unwrap_or_default();
            let ran = mode != Mode::Off;
            let reasons: Vec<&str> = detections
                .get(id)
                .into_iter()
                .flatten()
                .map(|d| d.reason.as_str())
                .collect();
            IntegrationRow {
                id: id.clone(),
                name: provider_name(id),
                mode,
                reason: ran.then(|| match reasons.is_empty() {
                    true => tr("sin señales de detección", "no detection signals").to_owned(),
                    false => reasons.join(" · "),
                }),
                tool_missing: tools.get(id).cloned().filter(|_| ran),
                manual,
                permission: None,
            }
        })
        .collect()
}

/// The core's settings: files chosen by hand become detections at the workspace root.
pub(super) fn core_settings(prefs: &Prefs) -> HashMap<String, Settings> {
    prefs
        .iter()
        .map(|(id, (mode, files))| {
            let manual = files
                .iter()
                .map(|file| Detection {
                    root: PathBuf::new(),
                    reason: "chosen by hand".into(),
                    files: vec![file.clone()],
                })
                .collect();
            (
                id.clone(),
                Settings {
                    mode: *mode,
                    manual,
                },
            )
        })
        .collect()
}

impl ReviewView {
    fn provider_ids(&self) -> Vec<String> {
        let providers = &self.services.providers;
        let installed = self.services.external.names.iter();
        providers
            .iter()
            .map(|p| p.id().to_owned())
            .chain(installed.map(|(id, _)| id.clone()))
            .collect()
    }

    /// False while the preference is unknown, so an `Off` never flashes, and when it is `Off`.
    /// Contracts linked to Rust belong to another integration and do not depend on this.
    pub(super) fn native_lean_enabled(&self) -> bool {
        !self.ext.pending && self.extension_mode(LEAN) != Mode::Off
    }

    /// Whether the contracts linked to Rust are offered in this project.
    pub(super) fn native_contracts_enabled(&self) -> bool {
        !self.ext.pending && self.extension_mode(NATIVE_CONTRACTS) != Mode::Off
    }

    /// Files picked by hand for native Lean; they only count in `On`.
    pub(super) fn manual_lean_files(&self) -> &[PathBuf] {
        match self.ext.settings.get(LEAN) {
            Some((Mode::On, files)) => files,
            _ => &[],
        }
    }

    /// The built-in integration behind the row `id`. An installed program that already uses
    /// one of these ids owns its row: it is never shown as shipped with Pr00fview.
    fn native(&self, id: &str) -> Option<&NativeInfo> {
        let external = &self.services.external;
        if external.names.iter().any(|(installed, _)| installed == id) {
            return None;
        }
        external.natives.iter().find(|n| n.id == id)
    }

    /// The built-in integrations without a row of their own.
    fn natives_without_row(&self) -> impl Iterator<Item = &NativeInfo> {
        let rows = self.extension_rows();
        let natives = self.services.external.natives.iter();
        natives.filter(move |n| rows.iter().all(|r| r.id != n.id) || self.native(&n.id).is_none())
    }

    /// What each of them is, as one line.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn native_lines(&self) -> Vec<String> {
        self.natives_without_row()
            .map(|n| {
                let kind = match n.category.as_str() {
                    "contracts" => tr("contratos", "contracts"),
                    "coloring" => tr("coloreado", "coloring"),
                    "palette" => tr("paleta", "palette"),
                    "icons" => tr("iconos", "icons"),
                    "tests" => "tests",
                    "compiler" => tr("compilador", "compiler"),
                    _ => tr("integración", "integration"),
                };
                let suffixes = match n.suffixes.is_empty() {
                    true => String::new(),
                    false => format!(" {}", n.suffixes.join(", ")),
                };
                format!("{} · {kind}{suffixes} · {}", n.name, built_in())
            })
            .collect()
    }

    /// One row per integration, native Lean last.
    pub(super) fn extension_rows(&self) -> Vec<IntegrationRow> {
        let mut ids = self.provider_ids();
        ids.push(LEAN.to_owned());
        let mut detections = self.ext.detections.clone();
        let count = self
            .nav
            .files
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "lean"))
            .count();
        if count > 0 {
            let reason = localize!("archivos .lean: {count}", ".lean files: {count}");
            detections.insert(
                LEAN.to_owned(),
                vec![Detection {
                    root: PathBuf::new(),
                    reason,
                    files: vec![],
                }],
            );
        }
        let mut rows = integration_rows(&ids, &self.ext.settings, &detections, &self.ext.tools);
        for row in &mut rows {
            if let Some(native) = self.native(&row.id) {
                row.name = native.name.clone();
            }
            if let Some((_, name)) = self.services.external.names.iter().find(|n| n.0 == row.id) {
                row.name = name.clone();
                row.permission = Some(self.ext.allowed.contains(&row.id));
            }
        }
        rows
    }

    /// Whether the user turned `id` on, here or everywhere.
    pub(super) fn active(&self, id: &str) -> bool {
        self.services.activation.is_none() || self.ext.activation.active(id)
    }

    /// Whether something here checks code, with or without an open file.
    pub(super) fn checks_enabled(&self) -> bool {
        const CHECKS: [&str; 5] = ["contracts", "effects", "refinements", "tests", "properties"];
        if self.has_theorems() {
            return true;
        }
        let natives = self.services.external.natives.iter();
        let natives = natives
            .filter(|n| CHECKS.contains(&n.category.as_str()))
            .map(|n| n.id.clone());
        !self.ext.pending
            && self
                .provider_ids()
                .into_iter()
                .chain(natives)
                .any(|id| self.active(&id) && self.extension_mode(&id) != Mode::Off)
    }

    /// The stored choices, with whatever is not on as `Off`.
    pub(super) fn effective_prefs(&self) -> Prefs {
        let mut prefs = self.ext.settings.clone();
        let natives = self.services.external.natives.iter().map(|n| n.id.clone());
        for id in self.provider_ids().into_iter().chain(natives) {
            if !self.active(&id) {
                prefs.entry(id).or_default().0 = Mode::Off;
            }
        }
        prefs
    }

    pub(super) fn load_activation(&mut self, cx: &mut Context<Self>) {
        let Some(activations) = &self.services.activation else {
            return;
        };
        let (load, root, ws) = (
            activations.load.clone(),
            self.root.clone(),
            self.session.workspace(),
        );
        let job = cx
            .background_executor()
            .spawn(async move { load(root.as_deref()) });
        cx.spawn(async move |this, cx| {
            let (activation, problems) = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws {
                    return;
                }
                v.ext.activation = activation;
                if let Some(problem) = problems.first() {
                    v.notice = Some(localize!(
                        "Activación de extensiones ignorada en parte: {problem}",
                        "Extension activation partly ignored: {problem}"
                    ));
                }
                v.apply_activation(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Turns everything that depends on the activation on or off.
    pub(super) fn apply_activation(&mut self, cx: &mut Context<Self>) {
        for id in settings::COLORED {
            settings::set_coloring(id, self.active(id));
        }
        self.media_apply_activation(cx);
        self.reload_moved(cx);
        self.schedule_highlight_after(std::time::Duration::ZERO, cx);
        self.reload_git(cx);
        // Both diffs keep the colors they were read with.
        self.git_recolor();
        self.terminals.diff.forget_colors();
        self.load_terminal_diff(cx);
        self.cancel_lint();
        self.invalidate_execution();
        self.gathered = Default::default();
        self.reload_catalog(cx);
        self.load_panel(cx);
        self.lsp_apply_activation(cx);
        self.surfaces_apply_activation(cx);
        cx.refresh_windows();
    }

    pub(super) fn set_activation(
        &mut self,
        ids: Vec<String>,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        let Some(activations) = &self.services.activation else {
            return;
        };
        if scope == Scope::Project && self.root.is_none() {
            return;
        }
        let (set, root) = (activations.set.clone(), self.root.clone());
        for id in &ids {
            self.ext.activation.set(id, scope);
        }
        self.apply_activation(cx);
        let job = cx
            .background_executor()
            .spawn(async move { set(root.as_deref(), &ids, scope) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = job.await {
                this.update(cx, |v, cx| {
                    v.notice = Some(localize!(
                        "No se pudo guardar la activación: {e}",
                        "Could not store the activation: {e}"
                    ));
                    // What is stored is what counts.
                    v.load_activation(cx);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Reads the stored preferences off the GPUI thread; the panel waits for them so a
    /// disabled integration never flashes. An answer for another project is dropped.
    pub(super) fn load_extension_prefs(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.provider_ids().is_empty() && self.services.external.natives.is_empty() {
            return;
        }
        self.ext.pending = true;
        let ws = self.session.workspace();
        let load = self.services.load_prefs.clone();
        let job = cx.background_executor().spawn(async move { load(&root) });
        cx.spawn(async move |this, cx| {
            let (prefs, problems) = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws {
                    return;
                }
                v.ext.settings = prefs;
                v.tests_are_on();
                v.ext.pending = false;
                if let Some(problem) = problems.first() {
                    v.notice = Some(localize!(
                        "Preferencias de extensiones ignoradas en parte: {problem}",
                        "Extension preferences partly ignored: {problem}"
                    ));
                }
                v.reload_catalog(cx);
                v.load_panel(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether `id` runs tests: those are on or off, with nothing left to detect by itself.
    fn runs_tests(&self, id: &str) -> bool {
        self.services
            .providers
            .iter()
            .any(|p| p.id() == id && p.category() == Category::Tests)
    }

    /// A test extension left unset, or stored as automatic, is on.
    fn tests_are_on(&mut self) {
        let mut ids = self.provider_ids();
        ids.retain(|id| self.runs_tests(id));
        for id in ids {
            let mode = &mut self.ext.settings.entry(id).or_default().0;
            if *mode == Mode::Auto {
                *mode = Mode::On;
            }
        }
    }

    /// A choice changed: ask the providers again (an older answer is dropped by the epoch)
    /// and store it. The gathered tabs go at once, so an `Off` shows no stale tab.
    fn extension_changed(&mut self, id: &str, cx: &mut Context<Self>) {
        self.ext.confirming = None;
        self.cancel_execution(Some(id));
        self.invalidate_execution();
        self.gathered = Default::default();
        if id == LEAN || id == NATIVE_CONTRACTS {
            self.reload_catalog(cx);
        }
        self.load_panel(cx);
        self.persist_extension(id, cx);
        cx.notify();
    }

    pub(super) fn set_extension_mode(&mut self, id: &str, mode: Mode, cx: &mut Context<Self>) {
        self.ext.settings.entry(id.to_owned()).or_default().0 = mode;
        self.extension_changed(id, cx);
    }

    /// Allowing takes two presses, since the program runs with the user's permissions;
    /// taking the permission back takes one.
    pub(super) fn set_permission(&mut self, id: &str, allow: bool, cx: &mut Context<Self>) {
        if allow && self.ext.confirming.as_deref() != Some(id) {
            self.ext.confirming = Some(id.to_owned());
            cx.notify();
            return;
        }
        self.ext.confirming = None;
        let Some(root) = self.root.clone() else {
            return;
        };
        // Stop what is running before the permission changes.
        self.ext.cancel.store(true, Ordering::Relaxed);
        self.cancel_lint();
        self.lsp_block(id, cx);
        if !allow || !self.viewer_waiting(id) {
            self.stop_surface(id, cx);
        }
        self.gathered = Default::default();
        let (store, id) = (self.services.external.allow.clone(), id.to_owned());
        let server = id.clone();
        let job = cx
            .background_executor()
            .spawn(async move { store(&root, &id, allow) });
        let ws = self.session.workspace();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws {
                    return;
                }
                if let Err(e) = result {
                    v.notice = Some(localize!(
                        "No se pudo guardar el permiso: {e}",
                        "Could not save the permission: {e}"
                    ));
                }
                v.lsp_unblock(&server, cx);
                v.surface_permitted(&server, cx);
                v.load_panel(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn permission_line(
        &self,
        id: &str,
        allowed: bool,
        runs: Runs,
        cx: &mut Context<Self>,
    ) -> Div {
        let confirming = self.ext.confirming.as_deref() == Some(id);
        let (state, action) = match (allowed, confirming) {
            (true, _) => (
                tr(
                    "Puede ejecutarse en este proyecto",
                    "Can run in this project",
                ),
                tr("Quitar permiso", "Revoke"),
            ),
            (false, false) => (
                tr(
                    "No se ejecuta en este proyecto",
                    "Does not run in this project",
                ),
                tr("Permitir…", "Allow…"),
            ),
            (false, true) => (
                match runs {
                    Runs::Linter => tr(
                        "Correrá con tus permisos al pedir «Lint» y puede ejecutar código del proyecto; no es un sandbox",
                        "It will run with your permissions when you press Lint and may run code of the project; it is not a sandbox",
                    ),
                    Runs::Provider => tr(
                        "Correrá con tus permisos al abrir archivos; no es un sandbox",
                        "It will run with your permissions when files open; it is not a sandbox",
                    ),
                    Runs::Server => tr(
                        "Correrá con tus permisos al abrir un archivo suyo, sigue corriendo hasta que cambies de proyecto, le quites el permiso o cierres la aplicación, y puede ejecutar código del proyecto (scripts de compilación, macros); no es un sandbox",
                        "It will run with your permissions once you open a file it serves, keeps running until you switch projects, revoke it or quit, and may execute code of the project (build scripts, macros); it is not a sandbox",
                    ),
                    Runs::Viewer => tr(
                        "Se ejecutará con tus permisos al abrir un archivo compatible. No está aislado.",
                        "It will run with your permissions when you open a matching file. It is not sandboxed.",
                    ),
                    Runs::Panel if self.starts_with_project(id) => tr(
                        "Correrá con tus permisos cada vez que abras este proyecto, porque agrega opciones a la barra de arriba, y sigue corriendo hasta que cambies de proyecto, le quites el permiso o cierres la aplicación; no es un sandbox",
                        "It will run with your permissions each time you open this project, because it adds to the bar at the top, and keeps running until you switch projects, revoke it or quit; it is not a sandbox",
                    ),
                    Runs::Panel => tr(
                        "Correrá con tus permisos al abrir su panel y sigue corriendo hasta que cambies de proyecto, le quites el permiso o cierres la aplicación; no es un sandbox",
                        "It will run with your permissions once you open its panel and keeps running until you switch projects, revoke it or quit; it is not a sandbox",
                    ),
                },
                tr("Confirmar", "Confirm"),
            ),
        };
        let id = id.to_owned();
        row()
            .gap(zpx(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(state),
            )
            .child(
                self.small_button(SharedString::from(format!("ext-allow-{id}")), action)
                    .flex_none()
                    .on_click(cx.listener(move |v, _, _, cx| v.set_permission(&id, !allowed, cx))),
            )
    }

    /// The open file, relative to the workspace, becomes one of the integration's files.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn use_open_file(&mut self, id: &str, cx: &mut Context<Self>) {
        let (Some(root), Some(open)) = (&self.root, self.editor.as_ref().map(|d| &d.path)) else {
            return;
        };
        let rel = open.strip_prefix(root).unwrap_or(open).to_owned();
        let files = &mut self.ext.settings.entry(id.to_owned()).or_default().1;
        if !files.contains(&rel) {
            files.push(rel);
            self.extension_changed(id, cx);
        }
    }

    pub(super) fn drop_manual_file(&mut self, id: &str, index: usize, cx: &mut Context<Self>) {
        let files = &mut self.ext.settings.entry(id.to_owned()).or_default().1;
        if index < files.len() {
            files.remove(index);
            self.extension_changed(id, cx);
        }
    }

    /// Stores the in-memory choice off-thread. A failure only shows a notice: the choice stays.
    /// Saves never overlap; a change made meanwhile is saved when the running one ends.
    fn persist_extension(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.ext.saving {
            if !self.ext.resave.iter().any(|queued| queued == id) {
                self.ext.resave.push(id.to_owned());
            }
            return;
        }
        self.ext.saving = true;
        let (mode, manual) = self.ext.settings.get(id).cloned().unwrap_or_default();
        let (save, id) = (self.services.save_prefs.clone(), id.to_owned());
        let job = cx
            .background_executor()
            .spawn(async move { save(&root, &id, mode, &manual) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |v, cx| {
                v.ext.saving = false;
                if let Err(e) = result {
                    v.notice = Some(localize!(
                        "No se pudo guardar la preferencia: {e}",
                        "Could not save the preference: {e}"
                    ));
                }
                for queued in std::mem::take(&mut v.ext.resave) {
                    v.persist_extension(&queued, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn small_button(
        &self,
        id: SharedString,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .px(zpx(10.))
            .line_height(zpx(24.))
            .rounded(zpx(4.))
            .border_1()
            .border_color(rgb(ink::line()))
            .text_size(zpx(12.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .active(|s| s.bg(rgb(ink::hover_strong())))
            .child(label.into())
    }

    /// What an integration says about itself; `part` adds its own switch.
    fn extension_row(&self, row_model: IntegrationRow, part: bool, cx: &mut Context<Self>) -> Div {
        let id = row_model.id.clone();
        let on = row_model.mode != Mode::Off;
        let muted = |text: String| {
            div()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let own = part.then(|| {
            let id = id.clone();
            let name = SharedString::from(format!("ext-part-{id}"));
            row().child(switch(name, on).on_click(cx.listener(move |v, _, _, cx| {
                let next = if on { Mode::Off } else { Mode::Auto };
                v.set_extension_mode(&id, next, cx)
            })))
        });
        div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .children(own)
            .children(row_model.reason.clone().map(muted))
            .children(row_model.tool_missing.clone().map(muted))
            .children(
                row_model
                    .permission
                    .filter(|_| row_model.mode != Mode::Off)
                    .map(|allowed| {
                        self.permission_line(&row_model.id, allowed, Runs::Provider, cx)
                    }),
            )
            .when(on, |el| {
                el.children(row_model.manual.iter().enumerate().map(|(i, file)| {
                    let id = id.clone();
                    row()
                        .gap(zpx(8.))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(zpx(12.))
                                .font_family(self.mono)
                                .child(file.display().to_string()),
                        )
                        .child(
                            row()
                                .id(SharedString::from(format!("ext-drop-{id}-{i}")))
                                .size(zpx(22.))
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(ink::selected())))
                                .active(|s| s.bg(rgb(ink::hover_strong())))
                                .on_click(
                                    cx.listener(move |v, _, _, cx| v.drop_manual_file(&id, i, cx)),
                                )
                                .child(icon(Icon::Close, ink::muted())),
                        )
                }))
            })
    }

    /// What is installed that matches `query` in its name or description.
    pub(super) fn listed_extensions(&self, query: &str) -> Vec<Listed> {
        let installed = |id: &str| self.services.external.names.iter().any(|n| n.0 == id);
        let rows = self.extension_rows().into_iter().map(|r| {
            let description = match r.id.as_str() {
                _ if installed(&r.id) => tr("Proveedor instalado", "Installed provider"),
                "vitest" => tr("Tests con Vitest", "Vitest tests"),
                "rust-tests" => tr("Tests de Rust", "Rust tests"),
                "blood-contracts" => tr("Efectos de Blood", "Blood effects"),
                "blood-refinements" => {
                    tr("Tipos de refinamiento de Blood", "Blood refinement types")
                }
                "blood-tests" => tr("Tests de Blood", "Blood tests"),
                "bun" => tr("Tests con Bun", "Bun tests"),
                "tla-ts" => tr("Modelos TLA+ en TypeScript", "TLA+ models in TypeScript"),
                LEAN => tr("Lista de teoremas de Lean", "Lean theorem list"),
                _ => tr("Proveedor", "Provider"),
            };
            let category = match self.native(&r.id) {
                Some(native) => native.category.clone(),
                None => self
                    .services
                    .providers
                    .iter()
                    .find(|p| p.id() == r.id)
                    .map_or(
                        if r.id == LEAN { "catalog" } else { "provider" },
                        |p| match p.category() {
                            Category::Tests => "tests",
                            Category::Effects => "effects",
                            Category::Refinements => "refinements",
                            Category::Properties => "properties",
                            Category::Theorems => "catalog",
                        },
                    )
                    .into(),
            };
            Listed {
                category,
                id: r.id.clone(),
                name: r.name.clone(),
                description: description.into(),
                built_in: !installed(&r.id),
                kind: Kind::Row(r),
            }
        });
        let program = |id: &str, name: &str, kind: &str, suffixes: &[String], runs| Listed {
            id: id.into(),
            name: name.into(),
            category: kind.to_lowercase(),
            description: format!("{kind} {}", suffixes.join(", ")),
            built_in: self.services.external.bundled.contains(id),
            kind: Kind::Program(runs),
        };
        let external = &self.services.external;
        let linters = external
            .linters
            .iter()
            .map(|l| program(&l.id, &l.name, "Linter", &l.suffixes, Runs::Linter));
        let servers = external
            .servers
            .iter()
            .map(|s| program(&s.id, &s.name, "LSP", &s.suffixes, Runs::Server));
        let viewers = external
            .viewers
            .iter()
            .map(|v| program(&v.id, &v.name, "Viewer", &v.suffixes, Runs::Viewer));
        let panels = external.panels.iter().filter(|p| !p.built_in);
        let panels = panels.map(|p| Listed {
            description: tr("Panel en la barra lateral", "Panel in the side bar").into(),
            ..program(&p.id, &p.name, "Panel", &[], Runs::Panel)
        });
        let natives = self.natives_without_row().map(|n| Listed {
            category: n.category.clone(),
            id: n.id.clone(),
            name: n.name.clone(),
            description: match n.category.as_str() {
                _ if n.id == DOTENV => tr(
                    "Archivos .env con sus valores ocultos",
                    ".env files with their values hidden",
                ),
                _ if n.id == super::media::EXTENSION => tr(
                    "Imágenes y videos, y el dibujo de un SVG junto a su texto",
                    "Images and videos, and the drawing of an SVG beside its text",
                ),
                "viewer" => tr(
                    "Archivos .md con formato, desde el pie",
                    "Formatted .md files, from the footer",
                ),
                "panel" => tr(
                    "Bases PostgreSQL y SQLite: tablas, datos y consultas",
                    "PostgreSQL and SQLite: tables, data and queries",
                ),
                "contracts" => tr("Contratos de Lean para Rust", "Lean contracts for Rust"),
                "coloring" => tr("Coloreado de sintaxis", "Syntax coloring"),
                "palette" => tr("Paleta de colores", "Color palette"),
                "icons" => tr("Iconos de archivos", "File icons"),
                "compiler" => tr("Compila los tests de Rust", "Builds Rust tests"),
                _ => tr("Integración", "Integration"),
            }
            .into(),
            built_in: true,
            kind: Kind::Native,
        });
        let packs = external
            .appearances
            .iter()
            .filter(|p| !self.ext.removed.contains(&p.folder))
            .map(|p| Listed {
                id: p.folder.clone(),
                name: p.folder.clone(),
                description: match (p.palettes, p.icons) {
                    (true, true) => tr("Paleta e iconos", "Palette and icons"),
                    (true, false) => tr("Paleta de colores", "Color palette"),
                    (false, true) => tr("Iconos de archivos", "File icons"),
                    _ if p.coloring => tr("Coloreado de sintaxis", "Syntax coloring"),
                    _ => tr("Comandos", "Commands"),
                }
                .into(),
                category: match (p.palettes, p.icons) {
                    (true, _) => "palette",
                    (_, true) => "icons",
                    _ if p.coloring => "coloring",
                    _ => "actions",
                }
                .into(),
                built_in: false,
                kind: Kind::Appearance,
            });
        let query = query.trim().to_lowercase();
        let all = rows
            .chain(linters)
            .chain(servers)
            .chain(viewers)
            .chain(panels)
            .chain(natives)
            .chain(packs)
            .collect();
        let mut listed = grouped(all);
        listed.retain(|e| e.matches(&query));
        listed
    }

    /// Those that were not hidden from the side panel.
    pub(super) fn shown_extensions(&self, query: &str) -> Vec<Listed> {
        let mut listed = self.listed_extensions(query);
        listed.retain(|e| !settings::unlisted(&e.id));
        listed
    }

    /// The categories that have something listed, each once, in listing order.
    pub(super) fn listed_categories(&self) -> Vec<String> {
        let mut categories: Vec<String> = Vec::new();
        for entry in self.shown_extensions("") {
            for category in entry.categories() {
                if !categories.iter().any(|c| c == category) {
                    categories.push(category.to_owned());
                }
            }
        }
        categories
    }

    /// The category the list is narrowed to, chosen from a drop-down.
    fn category_select(&self, cx: &mut Context<Self>) -> Div {
        let open = self.ext.picking_category;
        let name = |category: &Option<String>| match category {
            Some(category) => category_label(category),
            None => tr("Todas las categorías", "All categories"),
        };
        let button = row()
            .id("extension-category")
            .h(zpx(26.))
            .px(zpx(8.))
            .gap(zpx(8.))
            .rounded(zpx(4.))
            .border_1()
            .border_color(rgb(ink::line()))
            .text_size(zpx(12.))
            .text_color(rgb(ink::text()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .active(|s| s.bg(rgb(ink::hover_strong())))
            .when(open, |el| el.bg(rgb(ink::selected())))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(name(&self.ext.category)),
            )
            .child(icon(Icon::Down, ink::muted()))
            .on_click(cx.listener(|v, _, _, cx| {
                v.ext.picking_category = !v.ext.picking_category;
                cx.notify();
            }));
        let list = open.then(|| {
            let choices =
                std::iter::once(None).chain(self.listed_categories().into_iter().map(Some));
            let mut panel = menu_panel("extension-categories")
                .max_h(zpx(300.))
                .overflow_y_scroll()
                .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, _, cx| {
                    // The select opens and closes by itself.
                    if !v.ext.select.bounds().contains(&e.position) {
                        v.ext.picking_category = false;
                        cx.notify();
                    }
                }));
            for (at, category) in choices.enumerate() {
                let mark = if category == self.ext.category {
                    "✓ "
                } else {
                    ""
                };
                panel = panel.child(
                    div()
                        .id(("extension-category-choice", at))
                        .flex_none()
                        .px(zpx(14.))
                        .py(zpx(5.))
                        .text_color(rgb(ink::white()))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::selected())))
                        .active(|s| s.bg(rgb(ink::hover_strong())))
                        .child(format!("{mark}{}", name(&category)))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.ext.category = category.clone();
                            v.ext.picking_category = false;
                            cx.notify();
                        })),
                );
            }
            dropdown(panel)
        });
        row()
            .flex_none()
            .px(zpx(10.))
            .pb(zpx(8.))
            .gap(zpx(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .id("extension-category-anchor")
                    .relative()
                    .track_scroll(&self.ext.select)
                    .child(button)
                    .children(list),
            )
            .child(self.add_menu(cx))
    }

    fn filtered_extensions(&self, cx: &App) -> Vec<Listed> {
        let query = self.nav.field(Field::Extensions).read(cx).text();
        let mut listed = self.shown_extensions(query);
        if let Some(category) = &self.ext.category {
            listed.retain(|e| e.categories().contains(&category.as_str()));
        }
        listed
    }

    pub(super) fn extensions_panel(&self, cx: &mut Context<Self>) -> Div {
        let listed = self.filtered_extensions(cx);
        // Without activation there is nothing to sort them by.
        let lists = match self.services.activation.is_some() {
            true => self.scope_lists(listed, cx),
            false => {
                let entries: Vec<Div> = listed
                    .into_iter()
                    .map(|e| self.listed_entry(e, false, cx))
                    .collect();
                div().flex_1().min_h_0().child(
                    div()
                        .id("extensions-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .children(entries),
                )
            }
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.category_select(cx))
            .child(lists)
    }

    /// What can be chosen about an entry; for a language, about each of its parts.
    fn entry_choices(&self, id: &str, kind: Kind, cx: &mut Context<Self>) -> Div {
        match kind {
            Kind::Stack(parts) => div().flex().flex_col().gap(zpx(10.)).children(
                parts
                    .into_iter()
                    .map(|part| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(zpx(4.))
                            .child(
                                div()
                                    .text_size(zpx(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(category_label(&part.category)),
                            )
                            .child(match part.kind {
                                Kind::Row(model) => self.extension_row(model, true, cx),
                                kind => self.entry_choices(&part.id, kind, cx),
                            })
                    })
                    .collect::<Vec<_>>(),
            ),
            Kind::Row(model) => self.extension_row(model, false, cx),
            Kind::Program(_) if self.ext.missing.contains_key(id) => self.install_row(id, cx),
            Kind::Program(runs) => {
                let allowed = self.ext.allowed.contains(id);
                self.permission_line(id, allowed, runs, cx)
            }
            Kind::Native => self.native_row(id, None, cx),
            Kind::Appearance => self.uninstall_row(id, cx),
        }
    }

    /// Opens the page of extensions in Settings at the card of `id`.
    fn configure_extension(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // The card is looked for among all of them.
        let search = self.nav.field(Field::ExtensionSettings).clone();
        search.update(cx, |input, cx| input.clear_query(cx));
        self.ext.listed_folded = false;
        let at = self.shown_extensions("").iter().position(|e| e.id == id);
        if let Some(at) = at {
            // Their title is the item before them, and stays in sight over the first one.
            self.ext
                .page
                .scroll_to_top_of_item(if at == 0 { 0 } else { at + 1 });
        }
        self.ext.marked = Some(id);
        self.ext.confirming = None;
        self.nav.category = Page::Extensions;
        self.show_settings_window(cx);
        self.check_tools(cx);
        // A narrow window has the bar over the page: it makes way.
        if window.viewport_size().width < zpx(620.) {
            self.nav.panel = None;
        }
        cx.notify();
    }

    /// The page of extensions: a search over one card for each, in two folds.
    pub(super) fn extension_cards(&self, cx: &mut Context<Self>) -> Div {
        let query = self
            .nav
            .field(Field::ExtensionSettings)
            .read(cx)
            .text()
            .to_owned();
        let (hidden, listed): (Vec<_>, Vec<_>) = self
            .listed_extensions(&query)
            .into_iter()
            .partition(|e| settings::unlisted(&e.id));
        let nothing = hidden.is_empty() && listed.is_empty();
        // What is looked for is never left folded.
        let searched = !query.trim().is_empty();
        let mut cards: Vec<gpui::AnyElement> = Vec::new();
        let folds = [
            (false, listed, !self.ext.listed_folded),
            (true, hidden, self.ext.hidden_open),
        ];
        for (hidden, entries, open) in folds {
            if searched && entries.is_empty() {
                continue;
            }
            let open = open || searched;
            cards.push(self.fold_title(hidden, entries.len(), open, cx));
            if open {
                let entries = entries.into_iter();
                cards.extend(entries.map(|e| self.listed_entry(e, true, cx).into_any_element()));
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(zpx(10.))
            .child(row().flex_none().child(self.search_box(
                Field::ExtensionSettings,
                tr("Buscar extensiones", "Search extensions"),
                cx,
            )))
            .when(nothing, |el| {
                el.child(
                    div()
                        .text_color(rgb(ink::muted()))
                        .child(tr("Sin resultados.", "No results.")),
                )
            })
            .child(
                div()
                    .id("extension-cards")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(zpx(10.))
                    .overflow_y_scroll()
                    .track_scroll(&self.ext.page)
                    .children(cards),
            )
    }

    /// The title of the extensions of the side panel, or of the hidden ones, which folds them.
    fn fold_title(
        &self,
        hidden: bool,
        count: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let (id, label) = match hidden {
            true => ("ext-fold-hidden", tr("Ocultas", "Hidden")),
            false => ("ext-fold-visible", tr("Visibles", "Visible")),
        };
        let sign = if open { Icon::Down } else { Icon::Right };
        row()
            .id(id)
            .flex_none()
            .h(zpx(28.))
            .gap(zpx(6.))
            .rounded(zpx(4.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .active(|s| s.bg(rgb(ink::hover_strong())))
            .child(icon(sign, ink::muted()))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
            .child(div().text_color(rgb(ink::muted())).child(count.to_string()))
            .on_click(cx.listener(move |v, _, _, cx| {
                let fold = match hidden {
                    true => &mut v.ext.hidden_open,
                    false => &mut v.ext.listed_folded,
                };
                *fold = !*fold;
                cx.notify();
            }))
            .into_any_element()
    }

    /// One extension: in the side panel, or as a card with its choices in Settings.
    fn listed_entry(&self, entry: Listed, card: bool, cx: &mut Context<Self>) -> Div {
        let switch = card.then(|| self.entry_switch(&entry, cx)).flatten();
        let lock = (!card && entry.fixed()).then(|| board::padlock(&entry.id));
        let update = self.newer_release(&entry).map(|newer| {
            let id = SharedString::from(format!("ext-update-{}", entry.id));
            let tag = &newer.tag;
            let label = match self.ext.downloading {
                true => tr("Descargando…", "Downloading…").into(),
                false => localize!("Actualizar a {tag}", "Update to {tag}"),
            };
            let newer = newer.clone();
            self.small_button(id, label)
                .on_click(cx.listener(move |v, _, _, cx| {
                    cx.stop_propagation();
                    v.update_extensions(&newer, cx)
                }))
        });
        let Listed {
            id,
            name,
            description,
            built_in,
            kind,
            category: _,
        } = entry;
        let marked = self.ext.marked.as_ref() == Some(&id);
        let mark = brand_mark(&id);
        let muted = |text: String| {
            div()
                .truncate()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        // In the place of the publisher, or the side panel would cut it.
        let origin = match (update, built_in) {
            (Some(update), _) => row().child(update),
            (None, true) => muted(tr("nativa", "built-in").into()),
            (None, false) => muted(tr("local", "local").into()),
        };
        let configured = id.clone();
        let gear = (!card).then(|| {
            row()
                .id(SharedString::from(format!("ext-gear-{id}")))
                .size(zpx(22.))
                .flex_none()
                .justify_center()
                .rounded(zpx(4.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .active(|s| s.bg(rgb(ink::hover_strong())))
                .tooltip(|_, cx| cx.new(|_| Hint(tr("Configurar", "Configure"))).into())
                .on_click(cx.listener(move |v, _, w, cx| {
                    cx.stop_propagation();
                    v.configure_extension(configured.clone(), w, cx)
                }))
                .child(icon(Icon::Settings, ink::text()))
        });
        let hide = card.then(|| {
            let hidden = id.clone();
            let label = match settings::unlisted(&id) {
                true => tr("Mostrar", "Show"),
                false => tr("Ocultar", "Hide"),
            };
            self.small_button(SharedString::from(format!("ext-hide-{id}")), label)
                .on_click(cx.listener(move |v, _, _, cx| v.toggle_unlisted(&hidden, cx)))
        });
        let choices = card.then(|| self.card_choices(&id, kind, cx)).flatten();
        div()
            .flex_none()
            .when(card, |el| {
                let edge = if marked { ink::white() } else { ink::border() };
                el.border_1().border_color(rgb(edge)).rounded(zpx(6.))
            })
            .flex()
            .gap(zpx(12.))
            .px(zpx(12.))
            .py(zpx(10.))
            .children(switch.map(|switch| div().flex_none().pt(zpx(4.)).child(switch)))
            .child(div().flex_none().pt(zpx(4.)).child(match mark {
                Some(mark) => mark.into_any_element(),
                None => sized_icon(Icon::Extensions, ink::text(), 2.).into_any_element(),
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(zpx(2.))
                    .child(div().truncate().font_weight(FontWeight::BOLD).child(name))
                    .child(muted(description))
                    .child(
                        row()
                            .child(div().flex_1().min_w_0().child(origin))
                            .children(lock)
                            .children(gear)
                            .children(hide),
                    )
                    .children(choices),
            )
    }

    /// A built-in integration: its line and, when it can be switched off, its switch.
    fn native_row(&self, id: &str, line: Option<String>, cx: &mut Context<Self>) -> Div {
        if id == DOTENV {
            return self.env_setting(cx);
        }
        // With activation, coloring and icons have no switch of their own.
        let colored = settings::coloring_on(id).is_some();
        if self.services.activation.is_some() && (!self.active(id) || colored) {
            return div().children(line);
        }
        let on = match id {
            "aeneas-lean" => self.native_contracts_enabled(),
            "cargo" => !self.flint_chosen(),
            FLINT => self.flint_chosen(),
            "monochrome" | "themes" => {
                return div().flex().flex_col().gap(zpx(4.)).children(line).child(
                    div()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(tr(
                            "Paleta incluida: no se puede quitar. Elíjala en Configuración.",
                            "Built-in palette: it cannot be removed. Choose it in Settings.",
                        )),
                );
            }
            id => match settings::coloring_on(id) {
                Some(on) => on,
                None => return div().children(line),
            },
        };
        let switch = [true, false].map(|choice| {
            let id = id.to_owned();
            let label = match choice {
                true => mode_label(Mode::On),
                false => mode_label(Mode::Off),
            };
            div()
                .id(SharedString::from(format!("native-{id}-{choice}")))
                .px(zpx(10.))
                .line_height(zpx(26.))
                .rounded(zpx(4.))
                .text_size(zpx(12.))
                .when(on == choice, |el| {
                    el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
                })
                .when(on != choice, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::selected())))
                        .active(|s| s.bg(rgb(ink::hover_strong())))
                        .on_click(
                            cx.listener(move |v, _, _, cx| v.set_native_enabled(&id, choice, cx)),
                        )
                })
                .child(label)
        });
        div().flex().flex_col().gap(zpx(4.)).child(
            row()
                .flex_wrap()
                .gap(zpx(12.))
                .children(line.map(|line| div().flex_1().child(line)))
                .child(
                    row()
                        .p(zpx(3.))
                        .bg(rgb(ink::page()))
                        .rounded(zpx(5.))
                        .children(switch),
                ),
        )
    }

    /// Looks for the built-in tools of the open project, off the UI thread.
    pub(super) fn check_tools(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let (missing, allowed) = (
            self.services.external.missing.clone(),
            self.services.external.allowed.clone(),
        );
        let ws = self.session.workspace();
        let job = cx
            .background_executor()
            .spawn(async move { (missing(&root), allowed(&root)) });
        cx.spawn(async move |this, cx| {
            let (missing, allowed) = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() == ws {
                    v.ext.missing = missing;
                    v.ext.allowed = allowed;
                    v.start_headers(cx);
                    // A chosen server that turned out missing leaves the file to the others.
                    v.lsp_start_wanted(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn install_row(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let muted = |text: String| {
            div()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let Some(command) = self.ext.missing.get(id).cloned().flatten() else {
            let how = match id {
                "blood-lsp" => tr(
                    "No está instalado. Instale Blood desde blood-lang.org.",
                    "Not installed. Install Blood from blood-lang.org.",
                ),
                "docker-lint" => tr(
                    "No está instalado. Instale hadolint desde github.com/hadolint/hadolint.",
                    "Not installed. Install hadolint from github.com/hadolint/hadolint.",
                ),
                _ => tr(
                    "No está instalado. Instale Lean con elan.",
                    "Not installed. Install Lean with elan.",
                ),
            };
            return div().child(muted(how.into()));
        };
        let busy = self.ext.installing.contains(id);
        let armed = self.ext.confirming.as_deref() == Some(id);
        let label = match (busy, armed) {
            (true, _) => tr("Instalando…", "Installing…"),
            (false, true) => tr("Confirmar instalación", "Confirm install"),
            (false, false) => tr("Instalar…", "Install…"),
        };
        let id = id.to_owned();
        div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .child(muted(localize!(
                "No está instalado. Se ejecutará: {command}",
                "Not installed. This will run: {command}"
            )))
            .child(
                row().child(
                    self.small_button(SharedString::from(format!("ext-install-{id}")), label)
                        .on_click(cx.listener(move |v, _, _, cx| v.install_tool(&id, cx))),
                ),
            )
    }

    /// Two presses, as it downloads a program.
    pub(super) fn install_tool(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.ext.installing.contains(id) {
            return;
        }
        if self.ext.confirming.as_deref() != Some(id) {
            self.ext.confirming = Some(id.to_owned());
            cx.notify();
            return;
        }
        self.ext.confirming = None;
        self.ext.installing.insert(id.to_owned());
        let install = self.services.external.install.clone();
        let id = id.to_owned();
        let job = cx.background_executor().spawn({
            let id = id.clone();
            async move { install(&root, &id) }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |v, cx| {
                v.ext.installing.remove(&id);
                match result {
                    // It is there now: the open file gets its server.
                    Ok(()) => v.lsp_retry(&id, cx),
                    Err(e) => {
                        v.notice = Some(localize!(
                            "No se pudo instalar: {e}",
                            "Could not install: {e}"
                        ));
                    }
                }
                v.check_tools(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Removing deletes the folder, so it takes two presses.
    fn uninstall_row(&self, folder: &str, cx: &mut Context<Self>) -> Div {
        let armed = self.ext.confirming.as_deref() == Some(folder);
        let label = match armed {
            true => tr("Confirmar: borrar la carpeta", "Confirm: delete the folder"),
            false => tr("Desinstalar", "Uninstall"),
        };
        let folder = folder.to_owned();
        div().child(
            self.small_button(SharedString::from(format!("ext-uninstall-{folder}")), label)
                .on_click(cx.listener(move |v, _, _, cx| v.uninstall_extension(&folder, cx))),
        )
    }

    pub(super) fn uninstall_extension(&mut self, folder: &str, cx: &mut Context<Self>) {
        if self.ext.confirming.as_deref() != Some(folder) {
            self.ext.confirming = Some(folder.to_owned());
            cx.notify();
            return;
        }
        self.ext.confirming = None;
        let uninstall = self.services.external.uninstall.clone();
        let folder = folder.to_owned();
        let job = cx.background_executor().spawn({
            let folder = folder.clone();
            async move { uninstall(&folder) }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |v, cx| {
                match result {
                    Ok(palettes) => {
                        let chosen = theme::palettes().1;
                        theme::set_palettes(palettes);
                        v.choose_palette(chosen, cx);
                        v.ext.removed.insert(folder);
                        v.reload_extensions(cx);
                    }
                    Err(e) => {
                        v.notice = Some(localize!(
                            "No se pudo desinstalar: {e}",
                            "Could not uninstall: {e}"
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn flint_chosen(&self) -> bool {
        self.extension_mode(FLINT) == Mode::On
    }

    /// Contracts are chosen per project; coloring is an interface preference.
    pub(super) fn set_native_enabled(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        match id {
            // One compiler is always in use: switching one off chooses the other.
            "cargo" | FLINT => {
                let mode = match (id == FLINT) == on {
                    true => Mode::On,
                    false => Mode::Off,
                };
                self.set_extension_mode(FLINT, mode, cx);
            }
            "aeneas-lean" => {
                let mode = if on { Mode::Auto } else { Mode::Off };
                self.set_extension_mode(NATIVE_CONTRACTS, mode, cx);
            }
            _ => {
                if let Some(preference) = settings::set_coloring(id, on) {
                    self.persist(preference, settings::switch_code(on).into(), cx);
                    self.schedule_highlight_after(std::time::Duration::ZERO, cx);
                    self.reload_git(cx);
                    cx.refresh_windows();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(reason: &str) -> Detection {
        Detection {
            root: PathBuf::new(),
            reason: reason.into(),
            files: vec![],
        }
    }

    fn ids() -> Vec<String> {
        vec!["vitest".into(), "tla-ts".into()]
    }

    #[test]
    fn a_row_shows_the_joined_reasons_and_the_missing_tool() {
        let detections = HashMap::from([(
            "vitest".to_string(),
            vec![found("vitest in package.json"), found("vitest.config.ts")],
        )]);
        let tools = HashMap::from([("vitest".to_string(), "local vitest not found".to_string())]);
        let rows = integration_rows(&ids(), &Prefs::new(), &detections, &tools);
        assert_eq!(rows[0].name, "Vitest");
        assert_eq!(rows[0].mode, Mode::Auto);
        assert_eq!(
            rows[0].reason.as_deref(),
            Some("vitest in package.json · vitest.config.ts")
        );
        assert_eq!(
            rows[0].tool_missing.as_deref(),
            Some("local vitest not found")
        );
        assert_eq!(rows[1].name, "TLA-ts");
        assert_eq!(
            rows[1].reason.as_deref(),
            Some(tr("sin señales de detección", "no detection signals"))
        );
        assert_eq!(rows[1].tool_missing, None);
    }

    #[test]
    fn an_off_row_has_no_reason_and_no_tool_line_but_keeps_its_files() {
        let settings = Prefs::from([("vitest".to_string(), (Mode::Off, vec!["a.ts".into()]))]);
        let tools = HashMap::from([("vitest".to_string(), "missing".to_string())]);
        let rows = integration_rows(&ids(), &settings, &HashMap::new(), &tools);
        assert_eq!(rows[0].mode, Mode::Off);
        assert_eq!((&rows[0].reason, &rows[0].tool_missing), (&None, &None));
        assert_eq!(rows[0].manual, vec![PathBuf::from("a.ts")]);
    }

    #[test]
    fn manual_files_become_detections_at_the_workspace_root() {
        let prefs = Prefs::from([("vitest".to_string(), (Mode::On, vec!["t/a.ts".into()]))]);
        let settings = core_settings(&prefs);
        let vitest = &settings["vitest"];
        assert_eq!(vitest.mode, Mode::On);
        assert_eq!(
            vitest.manual,
            vec![Detection {
                root: PathBuf::new(),
                reason: "chosen by hand".into(),
                files: vec!["t/a.ts".into()],
            }]
        );
    }

    #[test]
    fn modes_have_a_label_each() {
        let labels = [Mode::Auto, Mode::On, Mode::Off].map(mode_label);
        assert_eq!(
            labels,
            [
                tr("Automática", "Automatic"),
                tr("Activada", "On"),
                tr("Desactivada", "Off")
            ]
        );
    }
}
