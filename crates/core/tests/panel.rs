//! The review panel groups what providers discover by category. Providers are fakes here.
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
};

use pr00fview_core::{
    application::panel::{Gathered, Layout, PanelState, Settings, gather},
    domain::panel::{Category, Declaration, Identity, Mode, Relation, Scope, relation},
    ports::{
        extension::{Detection, Discovery, Inventory, Provider, ProviderError},
        files::FileReader,
    },
};

struct NoFiles;

impl FileReader for NoFiles {
    fn read(&self, _path: &Path) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }
}

fn detection(root: &str) -> Detection {
    Detection {
        root: PathBuf::from(root),
        reason: "test".into(),
        files: vec![],
    }
}

struct Fake {
    id: &'static str,
    category: Category,
    result: Result<Vec<Declaration>, String>,
    /// `None`: one detection at the workspace root.
    detected: Option<Result<Vec<Detection>, String>>,
}

fn run(providers: &[Box<dyn Provider>], settings: &[(&str, Settings)]) -> Gathered {
    let settings: HashMap<String, Settings> = settings
        .iter()
        .map(|(id, s)| ((*id).to_string(), s.clone()))
        .collect();
    let inventory = Inventory {
        root: Path::new("."),
        files: &[],
    };
    gather(
        providers,
        &settings,
        &inventory,
        Path::new("src/counter.ts"),
        &NoFiles,
    )
}

impl Provider for Fake {
    fn id(&self) -> &str {
        self.id
    }
    fn category(&self) -> Category {
        self.category
    }
    fn detect(&self, _inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        match &self.detected {
            None => Ok(vec![detection("")]),
            Some(Ok(found)) => Ok(found.clone()),
            Some(Err(message)) => Err(ProviderError(message.clone())),
        }
    }
    fn discover(
        &self,
        _detection: &Detection,
        _file: &Path,
        _reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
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
        links: vec![],
    }
}

fn fake(id: &'static str, category: Category, found: Vec<Declaration>) -> Box<dyn Provider> {
    Box::new(Fake {
        id,
        category,
        result: Ok(found),
        detected: None,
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
    let gathered = run(&providers, &[]);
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
            detected: None,
        }) as Box<dyn Provider>,
        fake(
            "tla",
            Category::Properties,
            vec![decl("tla", "small", Relation::DeclaredHere)],
        ),
    ];
    let gathered = run(&providers, &[]);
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
    let gathered = run(&providers, &[]);
    assert_eq!(gathered.categories(), vec![Category::Properties]);
    assert!(gathered.failures.is_empty());
}

#[test]
fn a_failing_provider_alone_keeps_its_category() {
    let providers = [Box::new(Fake {
        id: "vitest",
        category: Category::Tests,
        result: Err("boom".into()),
        detected: None,
    }) as Box<dyn Provider>];
    let gathered = run(&providers, &[]);
    assert_eq!(gathered.categories(), vec![Category::Tests]);
}

fn fake_with(
    detected: Result<Vec<Detection>, String>,
    found: Vec<Declaration>,
) -> Box<dyn Provider> {
    Box::new(Fake {
        id: "vitest",
        category: Category::Tests,
        result: Ok(found),
        detected: Some(detected),
    })
}

fn settings(mode: Mode, manual: Vec<Detection>) -> [(&'static str, Settings); 1] {
    [("vitest", Settings { mode, manual })]
}

#[test]
fn off_skips_the_provider_without_a_category_or_a_failure() {
    let providers = [Box::new(Fake {
        id: "vitest",
        category: Category::Tests,
        result: Err("must not run".into()),
        detected: Some(Err("must not detect".into())),
    }) as Box<dyn Provider>];
    let gathered = run(&providers, &settings(Mode::Off, vec![]));
    assert!(gathered.categories().is_empty());
    assert!(gathered.failures.is_empty());
}

#[test]
fn off_wins_over_manual_files_and_detections() {
    let providers = [fake_with(
        Ok(vec![detection("")]),
        vec![decl("vitest", "a", Relation::DeclaredHere)],
    )];
    let gathered = run(&providers, &settings(Mode::Off, vec![detection("manual")]));
    assert!(gathered.categories().is_empty());
    assert!(gathered.failures.is_empty());
}

#[test]
fn on_runs_manual_detections_when_auto_finds_nothing() {
    let providers = [fake_with(
        Ok(vec![]),
        vec![decl("vitest", "a", Relation::DeclaredHere)],
    )];
    let gathered = run(&providers, &settings(Mode::On, vec![detection("manual")]));
    assert_eq!(gathered.categories(), vec![Category::Tests]);
    assert_eq!(gathered.declarations(Category::Tests).len(), 1);
}

#[test]
fn manual_detections_are_ignored_unless_the_mode_is_on() {
    let providers = [fake_with(
        Ok(vec![]),
        vec![decl("vitest", "a", Relation::DeclaredHere)],
    )];
    let gathered = run(&providers, &settings(Mode::Auto, vec![detection("manual")]));
    assert!(gathered.categories().is_empty());
}

#[test]
fn auto_is_silent_when_nothing_is_detected() {
    let providers = [fake_with(
        Ok(vec![]),
        vec![decl("vitest", "a", Relation::DeclaredHere)],
    )];
    let gathered = run(&providers, &[]);
    assert!(gathered.categories().is_empty());
    assert!(gathered.failures.is_empty());
    assert!(gathered.warnings.is_empty());
}

#[test]
fn a_detect_error_is_that_providers_failure_and_hides_no_other() {
    let providers = [
        fake_with(Err("bad manifest".into()), vec![]),
        fake(
            "tla",
            Category::Properties,
            vec![decl("tla", "small", Relation::DeclaredHere)],
        ),
    ];
    let gathered = run(&providers, &[]);
    assert_eq!(
        gathered.categories(),
        vec![Category::Tests, Category::Properties]
    );
    assert_eq!(gathered.declarations(Category::Properties).len(), 1);
    assert_eq!(gathered.failures.len(), 1);
    assert_eq!(gathered.failures[0].provider, "vitest");
    assert_eq!(gathered.failures[0].message, "bad manifest");
}

fn rel(declared: &str, links: &[&str], open: &str) -> Relation {
    let links: Vec<PathBuf> = links.iter().map(PathBuf::from).collect();
    relation(Path::new(declared), &links, Path::new(open))
}

#[test]
fn a_declaration_in_the_open_file_is_declared_here() {
    assert_eq!(
        rel("src/counter.ts", &[], "src/counter.ts"),
        Relation::DeclaredHere
    );
}

#[test]
fn an_explicit_link_to_the_open_file_is_explicit() {
    assert_eq!(
        rel("tests/model.ts", &["src/counter.ts"], "src/counter.ts"),
        Relation::Explicit
    );
    assert_eq!(
        rel("tests/model.ts", &["src/other.ts"], "src/counter.ts"),
        Relation::Unlinked
    );
}

#[test]
fn a_shared_name_is_only_possible() {
    for declared in [
        "src/counter.test.ts",
        "src/counter.spec.ts",
        "src/counter.tla.ts",
        "src/__tests__/counter.test.ts",
        "tests/counter.test.ts",
    ] {
        assert_eq!(
            rel(declared, &[], "src/counter.ts"),
            Relation::Possible,
            "{declared}"
        );
    }
}

#[test]
fn unrelated_names_and_places_are_unlinked() {
    assert_eq!(
        rel("src/other.test.ts", &[], "src/counter.ts"),
        Relation::Unlinked
    );
    assert_eq!(
        rel("lib/counter.test.ts", &[], "src/counter.ts"),
        Relation::Unlinked
    );
}

#[test]
fn gather_recomputes_relations_so_a_provider_cannot_assert_explicit() {
    let mut stale = decl("vitest", "a", Relation::Explicit);
    stale.identity.path = PathBuf::from("src/counter.test.ts");
    let mut linked = decl("vitest", "b", Relation::Unlinked);
    linked.identity.path = PathBuf::from("src/model.ts");
    linked.links = vec![PathBuf::from("src/counter.ts")];
    let mut far = decl("vitest", "c", Relation::DeclaredHere);
    far.identity.path = PathBuf::from("src/zzz.ts");
    let providers = [fake("vitest", Category::Tests, vec![stale, linked, far])];
    let gathered = run(&providers, &[]);
    let found: Vec<_> = gathered
        .declarations(Category::Tests)
        .iter()
        .map(|d| (d.label.as_str(), d.relation))
        .collect();
    assert_eq!(
        found,
        [
            ("a", Relation::Possible),
            ("b", Relation::Explicit),
            ("c", Relation::Unlinked)
        ]
    );
}

#[test]
fn a_declaration_root_is_part_of_its_workspace_path() {
    let mut d = decl("vitest", "a", Relation::Unlinked);
    d.identity.root = PathBuf::from("pkg");
    d.identity.path = PathBuf::from("src/counter.ts");
    let providers = [fake("vitest", Category::Tests, vec![d])];
    let gathered = run(&providers, &[]);
    // `pkg/src/counter.ts` is not the open `src/counter.ts`, and it sits elsewhere.
    assert_eq!(
        gathered.declarations(Category::Tests)[0].relation,
        Relation::Unlinked
    );
}

#[test]
fn gather_reports_the_detections_of_providers_that_ran_and_none_for_off() {
    let providers: Vec<Box<dyn Provider>> = vec![
        Box::new(Fake {
            id: "a",
            category: Category::Tests,
            result: Ok(vec![]),
            detected: Some(Ok(vec![detection("pkg")])),
        }),
        Box::new(Fake {
            id: "b",
            category: Category::Properties,
            result: Ok(vec![]),
            detected: None,
        }),
    ];
    let off = Settings {
        mode: Mode::Off,
        manual: vec![],
    };
    let gathered = run(&providers, &[("b", off)]);
    assert_eq!(
        gathered.detections,
        vec![("a".to_string(), vec![detection("pkg")])]
    );
}
