//! Which panel the right pane offers. Lean and the gathered providers each add a category;
//! with none, only the editor remains.
use super::*;
use crate::ui::theme::ink;
use gpui::{FontWeight, SharedString, Stateful, div, prelude::*, px, relative, rgb};
use pr00fview_core::ports::extension::Provider;
use pr00fview_core::{
    application::panel::{Gathered, Layout as PanelLayout, gather},
    domain::panel::{Category, Declaration, Relation, Scope},
    ports::{
        extension::{Detection, Inventory},
        files::FileReader,
    },
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

/// Reads workspace-relative files through the injected service: the UI never reads files.
struct ServiceReader {
    root: PathBuf,
    read: ReadText,
}

impl FileReader for ServiceReader {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        (self.read)(&self.root, path)
    }
}

fn category_name(category: Category) -> &'static str {
    match category {
        Category::Tests => "Tests",
        Category::Effects => tr("Efectos", "Effects"),
        Category::Refinements => tr("Refinamientos", "Refinements"),
        Category::Properties => tr("Propiedades", "Properties"),
        Category::Theorems => tr("Teoremas", "Theorems"),
    }
}

/// A tab's text: its category and the number of declarations it counts.
pub(super) fn tab_label(category: Category, count: usize) -> String {
    format!("{} {count}", category_name(category))
}

/// The relation of a declaration in another file to the open one, as text with its own glyph,
/// so color is never the only cue. `None` where the file heading already says it all.
pub(super) fn relation_text(relation: Relation) -> Option<&'static str> {
    match relation {
        Relation::Explicit => Some(tr("◆ vínculo explícito", "◆ explicit link")),
        Relation::Possible => Some(tr("◇ posible relación", "◇ possible relation")),
        Relation::DeclaredHere | Relation::Unlinked => None,
    }
}

/// The folders with a `Cargo.toml`.
fn cargo_packages(files: &[PathBuf]) -> Vec<Detection> {
    files
        .iter()
        .filter(|f| f.file_name().is_some_and(|n| n == "Cargo.toml"))
        .map(|f| Detection {
            root: f.parent().unwrap_or(Path::new("")).to_path_buf(),
            reason: "Cargo package".into(),
            files: Vec::new(),
        })
        .collect()
}

/// The Cargo packages with a program to run: Cargo's usual files, or a `[[bin]]`.
fn cargo_programs(files: &[PathBuf], reader: &dyn FileReader) -> Vec<PathBuf> {
    let named: HashSet<PathBuf> = files
        .iter()
        .filter_map(|file| {
            let folder = file.parent()?;
            if file.ends_with("src/main.rs") {
                return folder.parent();
            }
            // `src/bin/a.rs` and `src/bin/a/main.rs`.
            let bin = match file.file_name()?.to_str()? {
                "main.rs" if !folder.ends_with("src/bin") => folder.parent()?,
                name if name.ends_with(".rs") => folder,
                _ => return None,
            };
            bin.ends_with("src/bin").then(|| bin.ancestors().nth(2))?
        })
        .map(Path::to_path_buf)
        .collect();
    let declared = |root: &Path| {
        reader.read(&root.join("Cargo.toml")).is_ok_and(|text| {
            String::from_utf8_lossy(&text)
                .lines()
                .any(|line| line.trim_start().starts_with("[[bin]]"))
        })
    };
    cargo_packages(files)
        .into_iter()
        .map(|package| package.root)
        .filter(|root| named.contains(root) || declared(root))
        .collect()
}

/// The kind of code a declaration's name is written as: Vitest and Bun name a test with a
/// string, the others with an identifier.
fn name_kind(declaration: &Declaration) -> &'static str {
    let titled = matches!(declaration.identity.provider.as_str(), "vitest" | "bun");
    if titled || declaration.label.contains(char::is_whitespace) {
        "string"
    } else {
        "function"
    }
}

/// A declaration's name in the colors of the code it comes from, its modules dimmed.
fn colored_name(declaration: &Declaration) -> gpui::StyledText {
    let label = &declaration.label;
    let kind = name_kind(declaration);
    let modules = match kind {
        "function" => label.rfind("::").map_or(0, |at| at + 2),
        _ => 0,
    };
    let color = |color: u32| gpui::HighlightStyle {
        color: Some(rgb(color).into()),
        ..Default::default()
    };
    let name = theme::syntax_on(kind, ink::selected());
    let parts = [
        (0..modules, color(ink::muted())),
        (modules..label.len(), color(name)),
    ];
    gpui::StyledText::new(label.clone())
        .with_highlights(parts.into_iter().filter(|(part, _)| !part.is_empty()))
}

/// Case-insensitive match on the label or the provider id; a blank query matches everything.
fn matches_query(declaration: &Declaration, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || declaration.label.to_lowercase().contains(&query)
        || declaration
            .identity
            .provider
            .to_lowercase()
            .contains(&query)
}

/// One line with the providers that failed. Partial readings are not listed: the panel would
/// drown in them.
pub(super) fn notice_line(gathered: &Gathered) -> Option<String> {
    let parts: Vec<String> = gathered
        .failures
        .iter()
        .map(|f| format!("{}: {}", f.provider, f.message))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Categories with something to show: the gathered ones plus Lean's theorems.
pub(super) fn active_categories(lean: bool, gathered: &Gathered) -> Vec<Category> {
    let mut active = gathered.categories();
    if lean {
        active.push(Category::Theorems);
    }
    active
}

impl ReviewView {
    pub(super) fn panel_layout(&self) -> PanelLayout {
        PanelLayout::of(&active_categories(self.has_theorems(), &self.gathered))
    }

    /// The panel tab on show, if the panel is offered at all.
    pub(super) fn current_category(&self) -> Option<Category> {
        self.panel
            .current(&active_categories(self.has_theorems(), &self.gathered))
    }

    /// The current tab when a provider (not Lean) owns it.
    pub(super) fn provider_tab(&self) -> Option<Category> {
        self.current_category().filter(|c| *c != Category::Theorems)
    }

    /// The visible rows of a provider tab: the chosen scope and that tab's own search.
    pub(super) fn rows(&self, category: Category) -> Vec<&Declaration> {
        self.rows_in(category, self.panel.scope())
    }

    fn rows_in(&self, category: Category, scope: Scope) -> Vec<&Declaration> {
        let query = self.panel.query(category);
        // No declaration belongs to "this file" while none is open.
        let nothing = scope == Scope::File && self.editor.is_none();
        self.gathered
            .declarations(category)
            .iter()
            .filter(move |_| !nothing)
            .filter(|d| d.in_scope(scope) && matches_query(d, query))
            .collect()
    }

    /// The selection kept on the visible rows when a filter or the scope shrinks the list.
    pub(super) fn selected_row(&self, category: Category) -> usize {
        let last = self.rows(category).len().saturating_sub(1);
        self.panel.selected(category).min(last)
    }

    /// «Ver todo el proyecto» helps when the file has no visible rows but the project has.
    pub(super) fn offers_project(&self, category: Category) -> bool {
        self.panel.offers_project(
            self.rows_in(category, Scope::File).len(),
            self.rows_in(category, Scope::Project).len(),
        )
    }

    pub(super) fn choose_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.panel.set_scope(scope);
        self.refresh_execution(cx);
        cx.notify();
    }

    /// Makes the shared search input show the current tab's own text: a provider's query or
    /// Lean's. Each side keeps its text, so switching never loses or mixes them.
    pub(super) fn sync_search(&mut self, cx: &mut Context<Self>) {
        let want = match self.provider_tab() {
            Some(category) => self.panel.query(category).to_owned(),
            None => self.nav.theorem_text.clone(),
        };
        let input = self.nav.field(Field::Theorems).clone();
        if input.read(cx).text() == want {
            return;
        }
        input.update(cx, |input, cx| {
            input.clear_query(cx);
            if !want.is_empty() {
                input.type_text(&want, cx);
            }
        });
    }

    /// Enter in the search input: opens the selected visible row of the provider tab.
    pub(super) fn open_selected_row(&mut self, cx: &mut Context<Self>) {
        if let Some(category) = self.provider_tab() {
            self.pick_row(category, self.selected_row(category), cx);
        }
    }

    /// What a tab counts. Lean keeps its own number and is never added to the tests.
    pub(super) fn tab_count(&self, category: Category) -> usize {
        match category {
            Category::Theorems if self.using_catalog() => self.nav.catalog.visible.len(),
            Category::Theorems => self.review.linked.iter().map(|l| l.contracts.len()).sum(),
            // Counts follow the scope, not the search.
            _ => self
                .gathered
                .declarations(category)
                .iter()
                .filter(|d| d.in_scope(self.panel.scope()))
                .count(),
        }
    }

    /// Only the panel changes: the editor, cursor and draft stay as they are.
    pub(super) fn choose_tab(&mut self, category: Category, cx: &mut Context<Self>) {
        if self.current_category() != Some(category) {
            self.cancel_execution(None);
        }
        self.panel.choose(category);
        self.sync_search(cx);
        self.refresh_execution(cx);
        cx.notify();
    }

    /// Verify, accept and undo act on Lean theorems, so they stay off while a provider tab owns
    /// the panel: the reviewer would be acting on rows that are not on screen.
    pub(super) fn lean_actions_on(&self) -> bool {
        self.provider_tab().is_none()
    }

    /// Arrow keys on a provider tab move its selection, clamped to the rows.
    pub(super) fn step_provider_row(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(category) = self.provider_tab() else {
            return;
        };
        let last = self.rows(category).len().saturating_sub(1);
        let next = self
            .selected_row(category)
            .saturating_add_signed(step)
            .min(last);
        self.panel.select(category, next);
        cx.notify();
    }

    /// Selects a row and opens its declaration; `browse` asks before dropping a draft.
    pub(super) fn pick_row(&mut self, category: Category, index: usize, cx: &mut Context<Self>) {
        let Some(found) = self
            .rows(category)
            .get(index)
            .map(|d| (d.identity.root.join(&d.identity.path), d.line))
        else {
            return;
        };
        self.panel.select(category, index);
        self.browse(found.0, Some(found.1), cx);
    }

    /// Tabs for the layout with several categories; none otherwise.
    pub(super) fn tab_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let PanelLayout::Tabs(tabs) = self.panel_layout() else {
            return None;
        };
        let current = self.current_category();
        Some(
            row()
                .flex_none()
                .gap(zpx(4.))
                .px(zpx(12.))
                .h(zpx(44.))
                .border_b_1()
                .border_color(rgb(ink::line()))
                .children(tabs.into_iter().map(|category| {
                    let active = current == Some(category);
                    let label = tab_label(category, self.tab_count(category));
                    div()
                        .id(SharedString::from(format!(
                            "tab-{}",
                            category_name(category)
                        )))
                        .px(zpx(10.))
                        .line_height(zpx(28.))
                        .text_size(zpx(12.))
                        .rounded(zpx(4.))
                        .cursor_pointer()
                        .text_color(rgb(if active { ink::white() } else { ink::muted() }))
                        // Weight and underline mark the active tab besides its color.
                        .when(active, |el| {
                            el.font_weight(FontWeight::BOLD)
                                .bg(rgb(ink::active()))
                                .border_b_2()
                                .border_color(rgb(ink::white()))
                        })
                        .when(!active, |el| el.hover(|s| s.bg(rgb(ink::selected()))))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_tab(category, cx)))
                        .child(label)
                })),
        )
    }

    fn provider_row(
        &self,
        category: Category,
        index: usize,
        selected: bool,
        declaration: &Declaration,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        row()
            .id(("declaration", index))
            .gap(zpx(10.))
            .px(zpx(20.))
            .py(zpx(6.))
            .cursor_pointer()
            .when(selected, |el| el.bg(rgb(ink::selected())))
            .hover(|s| s.bg(rgb(ink::selected())))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_row(category, index, cx)))
            .child(div().w(zpx(10.)).child(if selected { "›" } else { "" }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(self.mono)
                    .text_color(rgb(ink::white()))
                    .child(colored_name(declaration)),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::muted()))
                    .child(declaration.identity.provider.clone()),
            )
            .children(relation_text(declaration.relation).map(|text| {
                div()
                    .flex_none()
                    .px(zpx(6.))
                    .rounded(zpx(4.))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .text_size(zpx(11.))
                    .child(text)
            }))
            .children(self.execution_badge(&declaration.identity, cx))
    }

    /// The shared search input and the scope switch of a provider tab.
    fn provider_tools(&self, cx: &mut Context<Self>) -> Div {
        let scope = self.panel.scope();
        row()
            .flex_none()
            .px(zpx(12.))
            .py(zpx(6.))
            .gap(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(self.search_box(Field::Theorems, tr("Buscar", "Search"), cx))
            .children(self.execution_cancel_button(cx))
            .child(
                row()
                    .flex_none()
                    .p(zpx(2.))
                    .rounded(zpx(6.))
                    .bg(rgb(ink::segments()))
                    .children(
                        [
                            (Scope::File, tr("Solo este archivo", "This file only")),
                            (Scope::Project, tr("Proyecto", "Project")),
                        ]
                        .map(|(each, label)| {
                            let on = each == scope;
                            div()
                                .id(SharedString::from(format!("scope-{label}")))
                                .px(zpx(10.))
                                .line_height(zpx(20.))
                                .rounded(zpx(4.))
                                .text_size(zpx(11.))
                                .cursor_pointer()
                                .text_color(rgb(if on { ink::white() } else { ink::muted() }))
                                .when(on, |el| el.bg(rgb(ink::active())))
                                .when(!on, |el| el.hover(|s| s.bg(rgb(ink::selected()))))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.choose_scope(each, cx)),
                                )
                                .child(label)
                        }),
                    ),
            )
    }

    fn provider_body(&self, category: Category, cx: &mut Context<Self>) -> Div {
        let rows = self.rows(category);
        let empty = rows.is_empty();
        let chosen = self.selected_row(category);
        let offer = empty && self.offers_project(category);
        let searching = !self.panel.query(category).trim().is_empty();
        let failure = notice_line(&self.gathered).filter(|_| empty);
        let notice = notice_line(&self.gathered).filter(|_| !empty);
        let mut files = HashSet::new();
        let items: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let file = execution::file_identity(&d.identity);
                let heading = files
                    .insert(file.clone())
                    .then(|| self.execution_file(category, file, i, cx))
                    .flatten();
                div()
                    .children(heading)
                    .child(self.provider_row(category, i, i == chosen, d, cx))
                    .children(self.execution_detail(&d.identity))
            })
            .collect();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when_some(notice, |el, line| {
                el.child(
                    div()
                        .flex_none()
                        .px(zpx(20.))
                        .py(zpx(6.))
                        .truncate()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .border_b_1()
                        .border_color(rgb(ink::line()))
                        .child(line),
                )
            })
            .when(!empty, |el| {
                el.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id("provider-rows")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.layout.panel_scroll)
                                .children(items),
                        )
                        .child(scrollbar::scrollbar(
                            "tests-bar",
                            scrollbar::Scrolled::Area(self.layout.panel_scroll.clone()),
                        )),
                )
            })
            .when(empty, |el| {
                el.child(
                    div()
                        .p(zpx(20.))
                        .text_color(rgb(ink::muted()))
                        .child(failure.unwrap_or_else(|| {
                            if searching {
                                tr("No hay coincidencias.", "No matches.")
                            } else if self.editor.is_none() && self.panel.scope() == Scope::File {
                                tr(
                                    "Abrí un archivo para ver sus pruebas.",
                                    "Open a file to see its checks.",
                                )
                            } else {
                                tr(
                                    "No hay declaraciones en este archivo.",
                                    "No declarations in this file.",
                                )
                            }
                            .to_owned()
                        }))
                        .when(offer, |el| {
                            el.child(
                                div()
                                    .id("show-project")
                                    .mt(zpx(10.))
                                    .px(zpx(10.))
                                    .line_height(zpx(26.))
                                    .rounded(zpx(4.))
                                    .border_1()
                                    .border_color(rgb(ink::line()))
                                    .text_color(rgb(ink::white()))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(ink::selected())))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.choose_scope(Scope::Project, cx)
                                    }))
                                    .child(tr("Ver todo el proyecto", "Show whole project")),
                            )
                        }),
                )
            })
    }

    /// The right pane for a provider category: tabs or a heading, then its list.
    pub(super) fn provider_pane(
        &self,
        category: Category,
        stacked: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .when(self.view == View::Both && !stacked, |el| {
                el.w(px(width)).flex_none()
            })
            .when(self.view == View::Both && stacked, |el| {
                el.h(relative(0.50)).border_t_1()
            })
            .when(self.view == View::Lean, |el| el.flex_1())
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::card()))
            .child(match self.tab_strip(cx) {
                Some(tabs) => tabs,
                None => {
                    self.heading_with(Icon::Theorem, category_name(category), String::new(), None)
                }
            })
            .child(self.provider_tools(cx))
            .child(self.provider_body(category, cx))
    }

    /// Whether the right pane (and the 1/2/3 view choice) is offered at all.
    pub(super) fn panel_offered(&self) -> bool {
        self.panel_layout() != PanelLayout::Editor
    }

    /// Asks the providers about the open file off the GPUI thread. An answer that arrives
    /// after another file, a save or another project began is dropped.
    pub(super) fn load_panel(&mut self, cx: &mut Context<Self>) {
        self.gather_epoch += 1;
        let epoch = self.gather_epoch;
        let ws = self.workspace;
        let providers = self.services.providers.clone();
        let external = self.services.external.clone();
        // The reads of an older gather are no longer wanted.
        self.ext.cancel.store(true, Ordering::Relaxed);
        self.ext.cancel = Arc::default();
        let cancel = self.ext.cancel.clone();
        // With no file open the project is still listed, under an empty path that is no file's.
        let file = self.editor.as_ref().map(|d| d.path.clone());
        if file.is_none() && self.root.is_none() {
            self.gathered = Gathered::default();
            self.sync_search(cx);
            return;
        }
        if providers.is_empty()
            && external.names.is_empty()
            && external.linters.is_empty()
            && external.servers.is_empty()
        {
            self.gathered = Gathered::default();
            return;
        }
        let file = file.unwrap_or_default();
        let file = match &self.root {
            Some(root) => file.strip_prefix(root).map_or(file.clone(), Path::to_owned),
            None => file,
        };
        if self.ext.pending {
            // Stored preferences are not known yet; an `Off` must not flash a tab.
            self.gathered = Gathered::default();
            return;
        }
        let root = self.root.clone().unwrap_or_default();
        let files = self.nav.files.clone();
        let settings = super::extensions::core_settings(&self.effective_prefs());
        let (read, tool_status) = (
            self.services.read_text.clone(),
            self.services.tool_status.clone(),
        );
        let job = cx.background_executor().spawn(async move {
            let inventory = Inventory {
                root: &root,
                files: &files,
            };
            let reader = ServiceReader {
                root: root.clone(),
                read,
            };
            let installed = (external.bind)(&root, cancel);
            let all: Vec<&dyn Provider> = providers
                .iter()
                .chain(&installed)
                .map(|p| p.as_ref())
                .collect();
            let mut gathered = gather(&all, &settings, &inventory, &file, &reader);
            let allowed = (external.allowed)(&root);
            // The first package root whose local tool is missing explains the row.
            let tools: HashMap<String, String> = gathered
                .detections
                .iter()
                .filter_map(|(id, found)| {
                    let why = found
                        .iter()
                        .find_map(|d| tool_status(&root.join(&d.root), id))?;
                    Some((id.clone(), why))
                })
                .collect();
            let mut detections = std::mem::take(&mut gathered.detections);
            // Flint lists no tests, so no provider finds the packages its commands run in.
            detections.push((super::extensions::FLINT.to_owned(), cargo_packages(&files)));
            let programs = cargo_programs(&files, &reader);
            (gathered, detections, programs, tools, allowed)
        });
        cx.spawn(async move |this, cx| {
            let (gathered, detections, programs, tools, allowed) = job.await;
            this.update(cx, |v, cx| {
                if ws != v.workspace || v.gather_epoch != epoch {
                    return;
                }
                v.ext.detections = detections.into_iter().collect();
                v.ext.programs = programs;
                v.ext.tools = tools;
                v.ext.allowed = allowed;
                v.gathered = gathered;
                v.refresh_execution(cx);
                v.sync_search(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flint_runs_in_every_folder_with_a_cargo_manifest() {
        let files = ["Cargo.toml", "app/Cargo.toml", "app/src/main.rs"].map(PathBuf::from);
        let roots: Vec<_> = cargo_packages(&files).into_iter().map(|d| d.root).collect();
        assert_eq!(roots, [PathBuf::new(), PathBuf::from("app")]);
    }

    #[test]
    fn a_package_has_a_program_by_its_files_or_its_manifest() {
        struct Manifests;
        impl FileReader for Manifests {
            fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
                Ok(match path.starts_with("declared") {
                    true => b"[package]\n[[bin]]\npath = \"x.rs\"\n".to_vec(),
                    false => b"[package]\n".to_vec(),
                })
            }
        }
        let files = [
            "Cargo.toml",
            "app/Cargo.toml",
            "app/src/main.rs",
            "lib/Cargo.toml",
            "lib/src/lib.rs",
            "lib/tests/main.rs",
            "one/Cargo.toml",
            "one/src/bin/tool.rs",
            "two/Cargo.toml",
            "two/src/bin/tool/main.rs",
            "declared/Cargo.toml",
        ]
        .map(PathBuf::from);
        assert_eq!(
            cargo_programs(&files, &Manifests),
            ["app", "one", "two", "declared"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_test_is_named_as_its_code_writes_it() {
        let kind = |provider: &str, label: &str| {
            name_kind(&Declaration {
                identity: pr00fview_core::domain::panel::Identity {
                    provider: provider.into(),
                    root: "".into(),
                    path: "a".into(),
                    key: label.into(),
                },
                label: label.into(),
                line: 1,
                relation: Relation::DeclaredHere,
                links: vec![],
            })
        };
        assert_eq!(kind("vitest", "is silent when muted"), "string");
        assert_eq!(kind("bun", "works"), "string");
        assert_eq!(kind("rust-tests", "tests::it_works"), "function");
        assert_eq!(kind("my-extension", "a sentence"), "string");
    }

    #[test]
    fn no_active_category_leaves_only_the_editor() {
        let none = Gathered::default();
        assert_eq!(
            PanelLayout::of(&active_categories(false, &none)),
            PanelLayout::Editor
        );
    }

    #[test]
    fn lean_alone_shows_the_theorem_list_directly() {
        let none = Gathered::default();
        assert_eq!(
            PanelLayout::of(&active_categories(true, &none)),
            PanelLayout::List(Category::Theorems)
        );
    }
}
