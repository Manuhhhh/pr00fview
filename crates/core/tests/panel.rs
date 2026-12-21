//! The review panel groups what providers discover by category. Providers are fakes here.
use std::path::{Path, PathBuf};

use proofview_core::{
    application::panel::{Layout, PanelState, gather},
    domain::panel::{Category, Declaration, Identity, Relation, Scope},
    ports::extension::{Discovery, Provider, ProviderError},
};

struct Fake {
    id: &'static str,
    category: Category,
    result: Result<Vec<Declaration>, String>,
}

impl Provider for Fake {
    fn id(&self) -> &str {
        self.id
    }
    fn category(&self) -> Category {
        self.category
    }
    fn discover(&self, _file: &Path) -> Result<Discovery, ProviderError> {
        match &self.result {
            Ok(found) => Ok(Discovery {
                declarations: found.clone(),
                warnings: vec![],
            }),
            Err(message) => Err(ProviderError(message.clone())),
        }
    }
}

fn decl(provider: &str, key: &str, relation: Relation) -> Declaration {
    Declaration {
        identity: Identity {
            provider: provider.into(),
            root: PathBuf::new(),
            path: PathBuf::from("src/counter.test.ts"),
            key: key.into(),
        },
        label: key.into(),
        line: 1,
        relation,
    }
}

fn fake(id: &'static str, category: Category, found: Vec<Declaration>) -> Box<dyn Provider> {
    Box::new(Fake {
        id,
        category,
        result: Ok(found),
    })
}

#[test]
fn no_active_category_leaves_the_editor() {
    assert_eq!(Layout::of(&[]), Layout::Editor);
}

#[test]
fn one_category_shows_its_list_directly() {
    assert_eq!(
        Layout::of(&[Category::Tests]),
        Layout::List(Category::Tests)
    );
}

#[test]
fn several_categories_become_tabs_in_a_fixed_order() {
    assert_eq!(
        Layout::of(&[Category::Theorems, Category::Tests, Category::Properties]),
        Layout::Tabs(vec![
            Category::Tests,
            Category::Properties,
            Category::Theorems
        ])
    );
}

#[test]
fn two_test_providers_share_one_tab_and_keep_their_provider() {
    let providers = [
        fake(
            "vitest",
            Category::Tests,
            vec![decl("vitest", "a", Relation::DeclaredHere)],
        ),
        fake(
            "jest",
            Category::Tests,
            vec![decl("jest", "b", Relation::DeclaredHere)],
        ),
    ];
    let gathered = gather(&providers, Path::new("src/counter.ts"));
    assert_eq!(gathered.categories(), vec![Category::Tests]);
    let tests = gathered.declarations(Category::Tests);
    let from: Vec<_> = tests.iter().map(|d| d.identity.provider.as_str()).collect();
    assert_eq!(from, ["vitest", "jest"]);
}

#[test]
fn a_failing_provider_does_not_hide_the_others() {
    let providers = [
        Box::new(Fake {
            id: "vitest",
            category: Category::Tests,
            result: Err("cannot read config".into()),
        }) as Box<dyn Provider>,
        fake(
            "tla",
            Category::Properties,
            vec![decl("tla", "small", Relation::DeclaredHere)],
        ),
    ];
    let gathered = gather(&providers, Path::new("src/counter.ts"));
    assert_eq!(
        gathered.categories(),
        vec![Category::Tests, Category::Properties]
    );
    assert_eq!(gathered.declarations(Category::Properties).len(), 1);
    assert!(gathered.declarations(Category::Tests).is_empty());
    assert_eq!(gathered.failures.len(), 1);
    assert_eq!(gathered.failures[0].provider, "vitest");
    assert_eq!(gathered.failures[0].message, "cannot read config");
}

#[test]
fn the_file_scope_hides_unlinked_declarations_and_the_project_scope_shows_them() {
    let all = [
        decl("vitest", "here", Relation::DeclaredHere),
        decl("vitest", "linked", Relation::Explicit),
        decl("vitest", "maybe", Relation::Possible),
        decl("vitest", "alone", Relation::Unlinked),
    ];
    let keys = |scope| -> Vec<_> {
        all.iter()
            .filter(|d| d.in_scope(scope))
            .map(|d| d.label.as_str())
            .collect()
    };
    assert_eq!(keys(Scope::File), ["here", "linked", "maybe"]);
    assert_eq!(keys(Scope::Project), ["here", "linked", "maybe", "alone"]);
}

#[test]
fn the_chosen_tab_survives_a_change_of_file_while_it_stays_available() {
    let mut state = PanelState::default();
    let both = [Category::Tests, Category::Properties];
    assert_eq!(state.current(&both), Some(Category::Tests));
    state.choose(Category::Properties);
    assert_eq!(state.current(&both), Some(Category::Properties));
    // Another file: the same categories are active.
    assert_eq!(state.current(&both), Some(Category::Properties));
    // The category disappears: fall back to the first, and return when it comes back.
    assert_eq!(state.current(&[Category::Tests]), Some(Category::Tests));
    assert_eq!(state.current(&both), Some(Category::Properties));
    assert_eq!(state.current(&[]), None);
}

#[test]
fn query_and_selection_are_kept_per_tab() {
    let mut state = PanelState::default();
    state.set_query(Category::Tests, "inc");
    state.select(Category::Tests, 2);
    state.set_query(Category::Properties, "small");
    assert_eq!(state.query(Category::Tests), "inc");
    assert_eq!(state.selected(Category::Tests), 2);
    assert_eq!(state.query(Category::Properties), "small");
    assert_eq!(state.selected(Category::Properties), 0);
    assert_eq!(state.query(Category::Theorems), "");
}

#[test]
fn changing_the_query_resets_that_tabs_selection_only() {
    let mut state = PanelState::default();
    state.select(Category::Tests, 3);
    state.select(Category::Properties, 1);
    state.set_query(Category::Tests, "x");
    assert_eq!(state.selected(Category::Tests), 0);
    assert_eq!(state.selected(Category::Properties), 1);
}

#[test]
fn an_empty_file_scope_offers_the_whole_project_only_when_it_would_add_rows() {
    let state = PanelState::default();
    assert!(state.offers_project(0, 4));
    assert!(!state.offers_project(0, 0));
    assert!(!state.offers_project(2, 4));
}

#[test]
fn the_scope_starts_on_the_file_and_can_widen() {
    let mut state = PanelState::default();
    assert_eq!(state.scope(), Scope::File);
    state.set_scope(Scope::Project);
    assert_eq!(state.scope(), Scope::Project);
}

#[test]
fn a_provider_that_finds_nothing_adds_no_category() {
    let providers = [
        fake("vitest", Category::Tests, vec![]),
        fake(
            "tla",
            Category::Properties,
            vec![decl("tla", "small", Relation::DeclaredHere)],
        ),
    ];
    let gathered = gather(&providers, Path::new("src/counter.ts"));
    assert_eq!(gathered.categories(), vec![Category::Properties]);
    assert!(gathered.failures.is_empty());
}

#[test]
fn a_failing_provider_alone_keeps_its_category() {
    let providers = [Box::new(Fake {
        id: "vitest",
        category: Category::Tests,
        result: Err("boom".into()),
    }) as Box<dyn Provider>];
    let gathered = gather(&providers, Path::new("src/counter.ts"));
    assert_eq!(gathered.categories(), vec![Category::Tests]);
}
