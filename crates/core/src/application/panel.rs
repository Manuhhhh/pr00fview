//! Use case: gather what providers discover and keep the panel's own state.
use std::{collections::HashMap, path::Path};

use crate::{
    domain::panel::{Category, Declaration, Mode, Scope, relation},
    ports::{
        extension::{Detection, Inventory, Provider},
        files::FileReader,
    },
};

/// What the panel shows for the open file: none, one list, or tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layout {
    Editor,
    List(Category),
    Tabs(Vec<Category>),
}

impl Layout {
    pub fn of(active: &[Category]) -> Self {
        let mut tabs = active.to_vec();
        tabs.sort();
        tabs.dedup();
        match tabs.as_slice() {
            [] => Self::Editor,
            [one] => Self::List(*one),
            _ => Self::Tabs(tabs),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub provider: String,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Gathered {
    by_category: Vec<(Category, Vec<Declaration>)>,
    pub warnings: Vec<(String, String)>,
    pub failures: Vec<Failure>,
    /// What detection found per provider that ran (not `Off`), before manual files are added.
    pub detections: Vec<(String, Vec<Detection>)>,
}

impl Gathered {
    /// Active categories in tab order. A category whose providers all failed stays listed.
    pub fn categories(&self) -> Vec<Category> {
        self.by_category.iter().map(|(c, _)| *c).collect()
    }

    pub fn declarations(&self, category: Category) -> &[Declaration] {
        self.by_category
            .iter()
            .find(|(c, _)| *c == category)
            .map_or(&[], |(_, found)| found.as_slice())
    }

    fn fail(&mut self, provider: &dyn Provider, message: String) {
        self.slot(provider.category());
        self.failures.push(Failure {
            provider: provider.id().to_string(),
            message,
        });
    }

    fn slot(&mut self, category: Category) -> &mut Vec<Declaration> {
        let at = self.by_category.iter().position(|(c, _)| *c >= category);
        let at = match at {
            Some(i) if self.by_category[i].0 == category => i,
            Some(i) => {
                self.by_category.insert(i, (category, vec![]));
                i
            }
            None => {
                self.by_category.push((category, vec![]));
                self.by_category.len() - 1
            }
        };
        &mut self.by_category[at].1
    }
}

/// One integration's local preference. `manual` is only used in `Mode::On`: roots the user
/// added for files outside the conventions, run in addition to what detection finds.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub mode: Mode,
    pub manual: Vec<Detection>,
}

/// Asks every provider about `file`. One that fails is reported and never hides the others.
/// `Off` skips a provider entirely, even before detection; no setting means `Auto`. A provider
/// with no detections adds nothing. Relations are always computed here, never taken from the
/// provider, so only declared `links` can make one `Explicit`.
pub fn gather<P: std::ops::Deref<Target = dyn Provider>>(
    providers: &[P],
    settings: &HashMap<String, Settings>,
    inventory: &Inventory,
    file: &Path,
    reader: &dyn FileReader,
) -> Gathered {
    let mut gathered = Gathered::default();
    for provider in providers {
        let setting = settings.get(provider.id()).cloned().unwrap_or_default();
        if setting.mode == Mode::Off {
            continue;
        }
        let mut detections = match provider.detect(inventory) {
            Ok(found) => found,
            Err(error) => {
                gathered.fail(&**provider, error.0);
                continue;
            }
        };
        gathered
            .detections
            .push((provider.id().to_string(), detections.clone()));
        if setting.mode == Mode::On {
            detections.extend(setting.manual);
        }
        for detection in &detections {
            match provider.discover(detection, file, reader) {
                Ok(found) => {
                    if !found.declarations.is_empty() {
                        let relate = |mut d: Declaration| {
                            let path = d.identity.root.join(&d.identity.path);
                            d.relation = relation(&path, &d.links, file);
                            d
                        };
                        gathered
                            .slot(provider.category())
                            .extend(found.declarations.into_iter().map(relate));
                    }
                    for warning in found.warnings {
                        gathered.warnings.push((provider.id().to_string(), warning));
                    }
                }
                Err(error) => gathered.fail(&**provider, error.0),
            }
        }
    }
    gathered
}

#[derive(Debug, Default)]
struct Tab {
    query: String,
    selected: usize,
}

/// Choices that outlive a change of file: the tab, the scope, and per tab the search and
/// selection. Pure state; the file's declarations are not stored here.
#[derive(Debug)]
pub struct PanelState {
    chosen: Option<Category>,
    scope: Scope,
    tabs: HashMap<Category, Tab>,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            chosen: None,
            scope: Scope::File,
            tabs: HashMap::new(),
        }
    }
}

impl PanelState {
    pub fn choose(&mut self, category: Category) {
        self.chosen = Some(category);
    }

    /// The tab to show: the chosen one while available, else the first. The choice is kept so
    /// it returns when its category is active again.
    pub fn current(&self, active: &[Category]) -> Option<Category> {
        self.chosen
            .filter(|c| active.contains(c))
            .or_else(|| active.iter().copied().min())
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn set_scope(&mut self, scope: Scope) {
        self.scope = scope;
    }

    pub fn query(&self, category: Category) -> &str {
        self.tabs.get(&category).map_or("", |t| t.query.as_str())
    }

    /// A new search starts from the first row of that tab only.
    pub fn set_query(&mut self, category: Category, query: &str) {
        let tab = self.tabs.entry(category).or_default();
        tab.query = query.to_string();
        tab.selected = 0;
    }

    pub fn selected(&self, category: Category) -> usize {
        self.tabs.get(&category).map_or(0, |t| t.selected)
    }

    pub fn select(&mut self, category: Category, index: usize) {
        self.tabs.entry(category).or_default().selected = index;
    }

    /// «Ver todo el proyecto» helps only when the file scope is empty and the project has rows.
    pub fn offers_project(&self, in_file: usize, in_project: usize) -> bool {
        self.scope == Scope::File && in_file == 0 && in_project > 0
    }
}
