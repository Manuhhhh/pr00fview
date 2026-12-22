//! Settings → Extensions: one row per integration and the preference behind it.
use super::*;
use crate::ui::theme::ink;
use gpui::{SharedString, Stateful};
use pr00fview_core::{
    application::panel::Settings,
    domain::panel::Mode,
    ports::{
        extension::{Detection, Provider},
        lint::Linter,
        lsp::LanguageServer,
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// The native Lean integration. It has no provider: the theorem catalog is its reader.
pub(super) const LEAN: &str = "lean";

pub type Bind = Arc<dyn Fn(&Path, Arc<AtomicBool>) -> Vec<Box<dyn Provider>> + Send + Sync>;
pub type Allowed = Arc<dyn Fn(&Path) -> HashSet<String> + Send + Sync>;
pub type Allow = Arc<dyn Fn(&Path, &str, bool) -> std::io::Result<()> + Send + Sync>;

pub type BindLinters = Arc<dyn Fn(&Path) -> Vec<Box<dyn Linter>> + Send + Sync>;
pub type BindServers = Arc<dyn Fn(&Path) -> Vec<Box<dyn LanguageServer>> + Send + Sync>;

/// What a program that is not a provider does, for the permission it asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Runs {
    Provider,
    Linter,
    Server,
}

/// An integration that ships with Pr00fview, as its manifest declares it.
#[derive(Clone)]
pub struct NativeInfo {
    pub id: String,
    pub name: String,
    pub category: String,
    pub suffixes: Vec<String>,
}

/// Installed providers and their per-project permission to run.
#[derive(Clone)]
pub struct External {
    /// What ships with Pr00fview; listed in Settings, never asking for permission.
    pub natives: Vec<NativeInfo>,
    /// Id and display name of each one.
    pub names: Vec<(String, String)>,
    /// The providers for a workspace; the flag cancels their running reads.
    pub bind: Bind,
    /// Ids allowed to run their current files in a workspace.
    pub allowed: Allowed,
    pub allow: Allow,
    /// Installed linters; they are not providers and have no panel.
    pub linters: Vec<LinterInfo>,
    /// The linters for a workspace.
    pub lint: BindLinters,
    /// Installed language servers; like linters, they have no panel.
    pub servers: Vec<ServerInfo>,
    /// The language servers for a workspace.
    pub serve: BindServers,
    /// Kills every server process before returning, and lets no other one start.
    pub kill_servers: Arc<dyn Fn() + Send + Sync>,
}

impl Default for External {
    fn default() -> Self {
        Self {
            natives: Vec::new(),
            names: Vec::new(),
            bind: Arc::new(|_, _| Vec::new()),
            allowed: Arc::new(|_| HashSet::new()),
            allow: Arc::new(|_, _, _| Ok(())),
            linters: Vec::new(),
            lint: Arc::new(|_| Vec::new()),
            servers: Vec::new(),
            serve: Arc::new(|_| Vec::new()),
            kill_servers: Arc::new(|| {}),
        }
    }
}

/// Stored choice of every integration: its mode and the files picked by hand.
pub type Prefs = HashMap<String, (Mode, Vec<PathBuf>)>;

/// The extension settings of the open project and what the last gather learned.
#[derive(Default)]
pub(super) struct Extensions {
    pub settings: Prefs,
    /// What detection found, per provider that ran in the last gather.
    pub detections: HashMap<String, Vec<Detection>>,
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

fn built_in() -> &'static str {
    tr("Extensión nativa", "Built-in extension")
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
        !self.ext.pending && self.ext.settings.get(LEAN).map(|p| p.0) != Some(Mode::Off)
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

    /// The built-in integrations without a row of their own: nothing to choose in them.
    pub(super) fn native_lines(&self) -> Vec<String> {
        let rows = self.extension_rows();
        let natives = self.services.external.natives.iter();
        natives
            .filter(|n| rows.iter().all(|r| r.id != n.id) || self.native(&n.id).is_none())
            .map(|n| {
                let kind = match n.category.as_str() {
                    "contracts" => tr("contratos", "contracts"),
                    "coloring" => tr("coloreado", "coloring"),
                    "palette" => tr("paleta", "palette"),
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

    /// Reads the stored preferences off the GPUI thread; the panel waits for them so a
    /// disabled integration never flashes. An answer for another project is dropped.
    pub(super) fn load_extension_prefs(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.provider_ids().is_empty() {
            return;
        }
        self.ext.pending = true;
        let ws = self.workspace;
        let load = self.services.load_prefs.clone();
        let job = cx.background_executor().spawn(async move { load(&root) });
        cx.spawn(async move |this, cx| {
            let (prefs, problems) = job.await;
            this.update(cx, |v, cx| {
                if v.workspace != ws {
                    return;
                }
                v.ext.settings = prefs;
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

    /// A choice changed: ask the providers again (an older answer is dropped by the epoch)
    /// and store it. The gathered tabs go at once, so an `Off` shows no stale tab.
    fn extension_changed(&mut self, id: &str, cx: &mut Context<Self>) {
        self.ext.confirming = None;
        self.cancel_execution(Some(id));
        self.invalidate_execution();
        self.gathered = Default::default();
        if id == LEAN {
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
        self.gathered = Default::default();
        let (store, id) = (self.services.external.allow.clone(), id.to_owned());
        let server = id.clone();
        let job = cx
            .background_executor()
            .spawn(async move { store(&root, &id, allow) });
        let ws = self.workspace;
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |v, cx| {
                if v.workspace != ws {
                    return;
                }
                if let Err(e) = result {
                    v.notice = Some(localize!(
                        "No se pudo guardar el permiso: {e}",
                        "Could not save the permission: {e}"
                    ));
                }
                v.lsp_unblock(&server, cx);
                v.load_panel(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn permission_line(&self, id: &str, allowed: bool, runs: Runs, cx: &mut Context<Self>) -> Div {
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
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(state),
            )
            .child(
                self.small_button(SharedString::from(format!("ext-allow-{id}")), action)
                    .on_click(cx.listener(move |v, _, _, cx| v.set_permission(&id, !allowed, cx))),
            )
    }

    /// The open file, relative to the workspace, becomes one of the integration's files.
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

    pub(super) fn small_button(&self, id: SharedString, label: &'static str) -> Stateful<Div> {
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
            .child(label)
    }

    fn extension_row(&self, row_model: IntegrationRow, cx: &mut Context<Self>) -> Div {
        let open = self.editor.is_some();
        let id = row_model.id.clone();
        let muted = |text: String| {
            div()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .child(
                row()
                    .gap(zpx(12.))
                    .child(div().flex_1().child(row_model.name.clone()))
                    .child(
                        row()
                            .p(zpx(3.))
                            .bg(rgb(ink::page()))
                            .rounded(zpx(5.))
                            .children([Mode::Auto, Mode::On, Mode::Off].map(|mode| {
                                let selected = row_model.mode == mode;
                                let id = id.clone();
                                div()
                                    .id(SharedString::from(format!("ext-{id}-{mode:?}")))
                                    .px(zpx(10.))
                                    .line_height(zpx(26.))
                                    .rounded(zpx(4.))
                                    .text_size(zpx(12.))
                                    .when(selected, |el| {
                                        el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
                                    })
                                    .when(!selected, |el| {
                                        el.cursor_pointer()
                                            .hover(|s| s.bg(rgb(ink::selected())))
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                v.set_extension_mode(&id, mode, cx)
                                            }))
                                    })
                                    .child(mode_label(mode))
                            })),
                    ),
            )
            .children(
                self.native(&row_model.id)
                    .map(|_| muted(built_in().to_owned())),
            )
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
            .when(row_model.mode == Mode::On, |el| {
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
                                .on_click(
                                    cx.listener(move |v, _, _, cx| v.drop_manual_file(&id, i, cx)),
                                )
                                .child(icon(Icon::Close, ink::muted())),
                        )
                }))
                .when(open, |el| {
                    let id = id.clone();
                    el.child(
                        self.small_button(
                            SharedString::from(format!("ext-use-{id}")),
                            tr("Usar este archivo", "Use this file"),
                        )
                        .on_click(cx.listener(move |v, _, _, cx| v.use_open_file(&id, cx))),
                    )
                })
            })
    }

    fn linter_row(&self, linter: &LinterInfo, cx: &mut Context<Self>) -> Div {
        let allowed = self.ext.allowed.contains(&linter.id);
        div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .child(div().child(format!(
                "{} · linter {}",
                linter.name,
                linter.suffixes.join(", ")
            )))
            .child(self.permission_line(&linter.id, allowed, Runs::Linter, cx))
    }

    fn server_row(&self, server: &ServerInfo, cx: &mut Context<Self>) -> Div {
        let allowed = self.ext.allowed.contains(&server.id);
        div()
            .flex()
            .flex_col()
            .gap(zpx(4.))
            .child(div().child(format!(
                "{} · LSP {}",
                server.name,
                server.suffixes.join(", ")
            )))
            .child(self.permission_line(&server.id, allowed, Runs::Server, cx))
    }

    /// The «Extensiones» block of the settings overlay; empty without providers.
    pub(super) fn extensions_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        let linters = &self.services.external.linters;
        let servers = &self.services.external.servers;
        let natives = self.native_lines();
        if self.provider_ids().is_empty()
            && linters.is_empty()
            && servers.is_empty()
            && natives.is_empty()
        {
            return None;
        }
        let rows = self.extension_rows();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(zpx(14.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr("Extensiones", "Extensions")),
                )
                .children(rows.into_iter().map(|r| self.extension_row(r, cx)))
                .children(linters.iter().map(|l| self.linter_row(l, cx)))
                .children(servers.iter().map(|s| self.server_row(s, cx)))
                .children(natives.into_iter().map(|line| div().child(line))),
        )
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
