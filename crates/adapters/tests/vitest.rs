//! Vitest provider through its public port. Nothing here needs Node: no process is started.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use pr00fview_core::{
    domain::panel::{Category, Relation},
    ports::{
        extension::{Detection, Inventory, Provider},
        files::FileReader,
    },
};
use tempfile::TempDir;
use verify_core::{files::ProjectFiles, vitest::Vitest};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typescript-t0")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A workspace on disk from `(relative path, text)` pairs.
fn workspace(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }
    dir
}

fn detect(dir: &TempDir, files: &[&str]) -> Vec<Detection> {
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    Vitest
        .detect(&Inventory {
            root: dir.path(),
            files: &files,
        })
        .unwrap()
}

fn fixture_workspace() -> (TempDir, Detection) {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(&fixture().join("project"), dir.path());
    let found = detect(
        &dir,
        &[
            "package.json",
            "src/counter.ts",
            "src/counter.test.ts",
            "src/dup.test.ts",
            "src/counter.tla.ts",
        ],
    );
    assert_eq!(found.len(), 1);
    (dir, found.into_iter().next().unwrap())
}

fn dep_manifest(section: &str) -> String {
    format!(r#"{{"name":"x","{section}":{{"vitest":"^5"}}}}"#)
}

#[test]
fn identity_of_the_provider() {
    assert_eq!(Vitest.id(), "vitest");
    assert_eq!(Vitest.category(), Category::Tests);
}

#[test]
fn detected_by_each_dependency_section() {
    for section in ["dependencies", "devDependencies", "peerDependencies"] {
        let dir = workspace(&[("package.json", &dep_manifest(section))]);
        let found = detect(&dir, &["package.json"]);
        assert_eq!(found.len(), 1, "{section}");
        assert_eq!(found[0].root, Path::new(""));
        assert_eq!(found[0].reason, format!("vitest in package.json {section}"));
    }
}

#[test]
fn detected_by_config_file() {
    for config in ["vitest.config.ts", "vitest.workspace.mjs"] {
        let dir = workspace(&[("package.json", r#"{"name":"x"}"#), (config, "")]);
        let found = detect(&dir, &["package.json", config]);
        assert_eq!(found.len(), 1, "{config}");
        assert_eq!(found[0].reason, config);
    }
}

#[test]
fn vite_config_counts_only_with_a_test_block() {
    let with = workspace(&[
        ("package.json", "{}"),
        (
            "vite.config.ts",
            "export default { test: { globals: true } }",
        ),
    ]);
    let found = detect(&with, &["package.json", "vite.config.ts"]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].reason, "vite.config.ts has a test block");
    let without = workspace(&[
        ("package.json", "{}"),
        ("vite.config.ts", "export default {}"),
    ]);
    assert!(detect(&without, &["package.json", "vite.config.ts"]).is_empty());
}

#[test]
fn plain_typescript_project_is_not_detected() {
    let dir = workspace(&[(
        "package.json",
        r#"{"scripts":{"test":"vitest"},"devDependencies":{"typescript":"5"},"vitest":"1"}"#,
    )]);
    assert!(detect(&dir, &["package.json", "src/a.ts", "src/a.test.ts"]).is_empty());
    let none = workspace(&[]);
    assert!(detect(&none, &["src/a.ts"]).is_empty());
}

#[test]
fn monorepo_packages_are_detected_separately() {
    let dir = workspace(&[
        ("package.json", r#"{"private":true}"#),
        ("packages/a/package.json", &dep_manifest("devDependencies")),
        ("packages/b/package.json", &dep_manifest("dependencies")),
        ("packages/c/package.json", r#"{"name":"c"}"#),
    ]);
    let found = detect(
        &dir,
        &[
            "package.json",
            "packages/a/package.json",
            "packages/a/src/x.test.ts",
            "packages/b/package.json",
            "packages/b/y.spec.tsx",
            "packages/c/package.json",
            "packages/c/z.test.ts",
        ],
    );
    let roots: Vec<_> = found.iter().map(|d| d.root.clone()).collect();
    assert_eq!(roots, [Path::new("packages/a"), Path::new("packages/b")]);
    assert_eq!(found[0].files, [PathBuf::from("packages/a/src/x.test.ts")]);
    assert_eq!(found[1].files, [PathBuf::from("packages/b/y.spec.tsx")]);
}

#[test]
fn invalid_package_json_is_ignored() {
    for bad in [
        r#"{"devDependencies":{"vitest":"1""#,
        r#"{"devDependencies":{"vitest":"1"}} trailing"#,
        r#"{"devDependencies":{"vitest":}}"#,
        "",
        "[]",
    ] {
        let dir = workspace(&[("package.json", bad)]);
        assert!(detect(&dir, &["package.json"]).is_empty(), "{bad:?}");
    }
}

#[test]
fn oversized_package_json_is_ignored() {
    let padding = "x".repeat((1 << 20) + 10);
    let text = format!(r#"{{"pad":"{padding}","devDependencies":{{"vitest":"1"}}}}"#);
    let dir = workspace(&[("package.json", &text)]);
    assert!(detect(&dir, &["package.json"]).is_empty());
}

#[test]
fn manifest_scanner_handles_escapes_nesting_and_other_values() {
    let text = r#"{
      "a": [1, -2.5e3, true, null, {"vitest": "no"}, "q\"uote"],
      "nested": {"devDependencies": {"vitest": "1"}},
      "devDependencies": {"leftpad": "1", "vitest": "^5"}
    }"#;
    let dir = workspace(&[("package.json", text)]);
    let found = detect(&dir, &["package.json"]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].reason, "vitest in package.json devDependencies");
}

#[test]
fn detection_lists_test_files_of_its_root_and_skips_node_modules() {
    let dir = workspace(&[("package.json", &dep_manifest("devDependencies"))]);
    let found = detect(
        &dir,
        &[
            "package.json",
            "src/b.test.ts",
            "src/a.spec.js",
            "src/c.ts",
            "src/d.test.json",
            "node_modules/pkg/e.test.ts",
        ],
    );
    assert_eq!(
        found[0].files,
        [
            PathBuf::from("src/a.spec.js"),
            PathBuf::from("src/b.test.ts")
        ]
    );
}

#[test]
fn fixture_cases_match_the_captured_vitest_list() {
    let (dir, detection) = fixture_workspace();
    let reader = ProjectFiles::new(dir.path());
    let found = Vitest
        .discover(&detection, Path::new("src/counter.test.ts"), &reader)
        .unwrap();
    let rows: Vec<_> = found
        .declarations
        .iter()
        .map(|d| {
            (
                d.identity.path.to_str().unwrap(),
                d.identity.key.as_str(),
                d.line,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("src/counter.test.ts", "counter > incrementa de 0 a 1", 5),
            ("src/counter.test.ts", "counter > omitido", 9),
            ("src/counter.test.ts", "counter > pendiente", 10),
            ("src/dup.test.ts", "igual", 2),
            ("src/dup.test.ts", "igual #2", 3),
        ]
    );
    let first = &found.declarations[0];
    assert_eq!(first.label, "incrementa de 0 a 1");
    assert_eq!(first.identity.provider, "vitest");
    assert_eq!(first.identity.root, Path::new(""));
    assert_eq!(first.relation, Relation::DeclaredHere);
    assert!(first.links.is_empty());
    assert_eq!(
        found.warnings,
        ["src/dup.test.ts:4 dynamic case name not read"]
    );

    // Runnable cases keep the line `vitest list` reported.
    let captured = fs::read_to_string(fixture().join("captured/vitest-list.json")).unwrap();
    for (name, file, line) in [
        ("counter > incrementa de 0 a 1", "src/counter.test.ts", 5),
        ("igual", "src/dup.test.ts", 2),
    ] {
        assert!(captured.contains(&format!("\"name\": \"{name}\"")));
        assert!(captured.contains(&format!(
            "{file}\",\n    \"location\": {{\n      \"line\": {line},"
        )));
        assert!(rows.contains(&(file, name, line)));
    }
}

#[test]
fn related_files_come_first_and_others_stay_unlinked() {
    let dir = workspace(&[
        ("package.json", &dep_manifest("devDependencies")),
        ("src/counter.ts", ""),
        ("src/counter.test.ts", "it('uno', () => {})"),
        ("src/__tests__/counter.spec.ts", "it('dos', () => {})"),
        ("src/other.test.ts", "it('tres', () => {})"),
    ]);
    let detection = detect(
        &dir,
        &[
            "package.json",
            "src/counter.ts",
            "src/counter.test.ts",
            "src/__tests__/counter.spec.ts",
            "src/other.test.ts",
        ],
    )
    .remove(0);
    let found = Vitest
        .discover(
            &detection,
            Path::new("src/counter.ts"),
            &ProjectFiles::new(dir.path()),
        )
        .unwrap();
    let keys: Vec<_> = found
        .declarations
        .iter()
        .map(|d| d.label.as_str())
        .collect();
    assert_eq!(keys, ["dos", "uno", "tres"]);
}

fn cases_of(source: &str) -> (Vec<(String, usize)>, Vec<String>) {
    let dir = workspace(&[
        ("package.json", &dep_manifest("devDependencies")),
        ("src/t.test.ts", source),
    ]);
    let detection = detect(&dir, &["package.json", "src/t.test.ts"]).remove(0);
    let found = Vitest
        .discover(
            &detection,
            Path::new("src/t.test.ts"),
            &ProjectFiles::new(dir.path()),
        )
        .unwrap();
    let rows = found
        .declarations
        .iter()
        .map(|d| (d.identity.key.clone(), d.line))
        .collect();
    (rows, found.warnings)
}

#[test]
fn duplicates_keep_both_rows_with_distinct_keys() {
    let (rows, warnings) =
        cases_of("describe('s', () => {\n  it('a', f)\n  it('a', f)\n  it('a', f)\n})");
    assert_eq!(
        rows,
        [
            ("s > a".to_string(), 2),
            ("s > a #2".to_string(), 3),
            ("s > a #3".to_string(), 4)
        ]
    );
    assert!(warnings.is_empty());
}

#[test]
fn dynamic_names_warn_and_make_no_row() {
    let source = "const n = 1\n\
        it(`t ${n}`, f)\n\
        it(name, f)\n\
        it('a' + n, f)\n\
        test.each([1, 2])('e %s', f)\n\
        for (const x of [1]) { it('in loop', f) }\n\
        [1].forEach(() => { it('in callback', f) })\n\
        describe(title, () => { it('under unknown', f) })\n\
        it('fine', f)\n";
    let (rows, warnings) = cases_of(source);
    assert_eq!(rows, [("fine".to_string(), 9)]);
    let lines: Vec<_> = warnings.iter().map(String::as_str).collect();
    assert_eq!(
        lines,
        [
            "src/t.test.ts:2 dynamic case name not read",
            "src/t.test.ts:3 dynamic case name not read",
            "src/t.test.ts:4 dynamic case name not read",
            "src/t.test.ts:5 dynamic case name not read",
            "src/t.test.ts:6 dynamic case name not read",
            "src/t.test.ts:7 dynamic case name not read",
            "src/t.test.ts:8 dynamic case name not read",
            "src/t.test.ts:8 dynamic case name not read",
        ]
    );
}

#[test]
fn modifiers_and_nested_suites_build_the_key() {
    let source = "describe.skip('outer', () => {\n\
        describe('inner', () => {\n\
        test.only(\"uno\", f)\n\
        it.concurrent(`dos`, f)\n\
        test.todo('tres')\n\
        })\n\
        it('after inner', f)\n\
        })\n\
        it('top', f)\n";
    let (rows, warnings) = cases_of(source);
    assert_eq!(
        rows,
        [
            ("outer > inner > uno".to_string(), 3),
            ("outer > inner > dos".to_string(), 4),
            ("outer > inner > tres".to_string(), 5),
            ("outer > after inner".to_string(), 7),
            ("top".to_string(), 9)
        ]
    );
    assert!(warnings.is_empty());
}

#[test]
fn comments_and_strings_with_calls_are_not_cases() {
    let source = "// it('line comment', f)\n\
        /* test('block\n it('multi', f) */\n\
        const s = \"it('in string', f)\"\n\
        const t = `describe('in template ${'x'}', f)`\n\
        const submit = 1; submit('not a call'); obj.it('member', f)\n\
        import { it } from 'vitest'\n\
        it('real', f)\n";
    let (rows, warnings) = cases_of(source);
    assert_eq!(rows, [("real".to_string(), 8)]);
    assert!(warnings.is_empty());
}

#[test]
fn unreadable_open_file_is_a_provider_error_naming_it() {
    struct Missing;
    impl FileReader for Missing {
        fn read(&self, _: &Path) -> io::Result<Vec<u8>> {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
        }
    }
    let detection = Detection {
        root: PathBuf::new(),
        reason: "by hand".into(),
        files: vec![],
    };
    let error = Vitest
        .discover(&detection, Path::new("src/a.test.ts"), &Missing)
        .unwrap_err();
    assert!(
        error.0.contains("src/a.test.ts") && error.0.contains("denied"),
        "{error:?}"
    );
}

#[test]
fn another_unreadable_file_is_a_warning_and_the_rest_still_lists() {
    let dir = workspace(&[
        ("package.json", &dep_manifest("devDependencies")),
        ("src/a.test.ts", "it('a', f)"),
    ]);
    let detection = detect(&dir, &["package.json", "src/a.test.ts", "src/gone.test.ts"]).remove(0);
    let found = Vitest
        .discover(
            &detection,
            Path::new("src/a.test.ts"),
            &ProjectFiles::new(dir.path()),
        )
        .unwrap();
    assert_eq!(found.declarations.len(), 1);
    assert_eq!(found.warnings.len(), 1);
    assert!(found.warnings[0].starts_with("src/gone.test.ts: file not read"));
}

#[test]
fn package_in_a_subdirectory_keeps_paths_relative_to_its_root() {
    let dir = workspace(&[
        ("packages/a/package.json", &dep_manifest("devDependencies")),
        ("packages/a/src/x.test.ts", "it('x', f)"),
    ]);
    let detection = detect(
        &dir,
        &["packages/a/package.json", "packages/a/src/x.test.ts"],
    )
    .remove(0);
    let found = Vitest
        .discover(
            &detection,
            Path::new("packages/a/src/x.test.ts"),
            &ProjectFiles::new(dir.path()),
        )
        .unwrap();
    let id = &found.declarations[0].identity;
    assert_eq!(id.root, Path::new("packages/a"));
    assert_eq!(id.path, Path::new("src/x.test.ts"));
}

#[test]
fn provider_never_starts_a_process() {
    let source = include_str!("../src/vitest.rs");
    for forbidden in ["process::", "Command", "spawn("] {
        assert!(!source.contains(forbidden), "{forbidden}");
    }
}
