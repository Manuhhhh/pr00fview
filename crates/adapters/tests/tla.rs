//! TLA-ts provider through its public `Provider` interface. Reads only; no process.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use proofview_core::{
    domain::panel::Category,
    ports::{
        extension::{Detection, Inventory, Provider},
        files::FileReader,
    },
};
use verify_core::{files::ProjectFiles, tla::TlaTs};

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/typescript-t0/project/src"
);

fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

fn detect(files: &[&str]) -> Vec<Detection> {
    let files = paths(files);
    let inventory = Inventory {
        root: Path::new("/ws"),
        files: &files,
    };
    TlaTs.detect(&inventory).unwrap()
}

/// Fixture models copied into a tempdir, as `src/<name>` below the workspace.
fn workspace(names: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    for name in names {
        fs::copy(
            Path::new(FIXTURES).join(name),
            dir.path().join("src").join(name),
        )
        .unwrap();
    }
    dir
}

fn manual(files: &[&str]) -> Detection {
    Detection {
        root: PathBuf::new(),
        reason: "chosen by hand".into(),
        files: paths(files),
    }
}

#[test]
fn provider_identity() {
    assert_eq!(TlaTs.id(), "tla-ts");
    assert_eq!(TlaTs.category(), Category::Properties);
}

#[test]
fn detects_only_tla_models() {
    let found = detect(&[
        "src/counter.ts",
        "src/counter.tla.ts",
        "src/other.test.ts",
        "x.tla.ts.bak",
    ]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].files, paths(&["src/counter.tla.ts"]));
    assert_eq!(found[0].reason, "counter.tla.ts (separate model)");
}

#[test]
fn plain_typescript_never_activates() {
    assert!(detect(&["src/counter.ts", "package.json", "src/a/b.ts"]).is_empty());
}

#[test]
fn two_packages_are_detected_separately() {
    let found = detect(&[
        "package.json",
        "a/package.json",
        "a/src/one.tla.ts",
        "b/package.json",
        "b/models/two.tla.ts",
        "b/models/three.tla.ts",
        "top.tla.ts",
    ]);
    let roots: Vec<_> = found.iter().map(|d| d.root.clone()).collect();
    assert_eq!(roots, paths(&["", "a", "b"]));
    assert_eq!(found[0].files, paths(&["top.tla.ts"]));
    assert_eq!(
        found[2].files,
        paths(&["b/models/three.tla.ts", "b/models/two.tla.ts"])
    );
}

#[test]
fn counter_yields_only_the_property() {
    let ws = workspace(&["counter.tla.ts"]);
    let found = TlaTs
        .discover(
            &manual(&["src/counter.tla.ts"]),
            Path::new("src/counter.ts"),
            &ProjectFiles::new(ws.path()),
        )
        .unwrap();
    let keys: Vec<_> = found
        .declarations
        .iter()
        .map(|d| d.identity.key.as_str())
        .collect();
    assert_eq!(keys, ["small"]);
    let d = &found.declarations[0];
    assert_eq!(d.label, "small · count < 3");
    assert_eq!(d.line, 7);
    assert_eq!(d.identity.provider, "tla-ts");
    assert_eq!(d.identity.root, PathBuf::new());
    assert_eq!(d.identity.path, PathBuf::from("src/counter.tla.ts"));
    assert!(d.links.is_empty());
}

#[test]
fn two_models_in_source_order_with_lines() {
    let ws = workspace(&["two.tla.ts"]);
    let found = TlaTs
        .discover(
            &manual(&["src/two.tla.ts"]),
            Path::new("src/two.tla.ts"),
            &ProjectFiles::new(ws.path()),
        )
        .unwrap();
    let rows: Vec<_> = found
        .declarations
        .iter()
        .map(|d| (d.identity.key.as_str(), d.line))
        .collect();
    assert_eq!(rows, [("small", 3), ("positive", 4), ("tiny", 5)]);
}

#[test]
fn model_warning_says_result_is_global() {
    let ws = workspace(&["two.tla.ts"]);
    let found = TlaTs
        .discover(
            &manual(&["src/two.tla.ts"]),
            Path::new("src/two.tla.ts"),
            &ProjectFiles::new(ws.path()),
        )
        .unwrap();
    assert_eq!(
        found.warnings,
        ["src/two.tla.ts: result applies to the whole model, not to each property"]
    );
}

#[test]
fn plain_ts_chosen_by_hand_is_read_and_listed_for_another_open_file() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("model.ts"),
        "export const ok = () => true\nexport const inc = () => { n += 1 }\n",
    )
    .unwrap();
    let found = TlaTs
        .discover(
            &manual(&["model.ts"]),
            Path::new("src/unrelated.ts"),
            &ProjectFiles::new(dir.path()),
        )
        .unwrap();
    assert_eq!(found.declarations.len(), 1);
    assert_eq!(found.declarations[0].identity.key, "ok");
    assert_eq!(found.declarations[0].label, "ok · true");
}

#[test]
fn invalid_model_gives_a_warning_and_no_rows() {
    let ws = workspace(&["bad.tla.ts"]);
    let found = TlaTs
        .discover(
            &manual(&["src/bad.tla.ts"]),
            Path::new("src/bad.tla.ts"),
            &ProjectFiles::new(ws.path()),
        )
        .unwrap();
    assert!(found.declarations.is_empty());
    assert!(
        found
            .warnings
            .contains(&"src/bad.tla.ts:1 property not read".to_owned())
    );
}

#[test]
fn unsupported_exports_warn_and_never_invent_rows() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("m.tla.ts"),
        "export default () => true\nexport { a } from './a'\nexport * from './b'\nexport const [x] = pair\nexport function f() {\n  return count < 2\n}\nexport const limit = 3\n",
    )
    .unwrap();
    let found = TlaTs
        .discover(
            &manual(&["m.tla.ts"]),
            Path::new("m.tla.ts"),
            &ProjectFiles::new(dir.path()),
        )
        .unwrap();
    let rows: Vec<_> = found
        .declarations
        .iter()
        .map(|d| (&*d.identity.key, d.line))
        .collect();
    assert_eq!(rows, [("f", 5)]);
    for line in [1, 2, 3, 4] {
        assert!(
            found
                .warnings
                .contains(&format!("m.tla.ts:{line} property not read"))
        );
    }
}

struct Unreadable;

impl FileReader for Unreadable {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if path.ends_with("broken.tla.ts") {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
        } else {
            fs::read(Path::new(FIXTURES).join(path.file_name().unwrap()))
        }
    }
}

#[test]
fn unreadable_model_is_isolated() {
    let found = TlaTs
        .discover(
            &manual(&["src/broken.tla.ts", "src/two.tla.ts"]),
            Path::new("src/two.tla.ts"),
            &Unreadable,
        )
        .unwrap();
    assert_eq!(found.declarations.len(), 3);
    assert!(
        found
            .warnings
            .iter()
            .any(|w| w.starts_with("src/broken.tla.ts: cannot read"))
    );
}

#[test]
fn a_function_that_returns_a_value_is_not_a_property() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("src/values.tla.ts"),
        "let count = 0\nexport const total = () => count + 1\nexport const label = () => \"x\"\nexport const small = () => count < 3\n",
    )
    .unwrap();
    let found = TlaTs
        .discover(
            &manual(&["src/values.tla.ts"]),
            Path::new("src/values.ts"),
            &ProjectFiles::new(dir.path()),
        )
        .unwrap();
    let keys: Vec<_> = found
        .declarations
        .iter()
        .map(|d| d.identity.key.as_str())
        .collect();
    assert_eq!(keys, ["small"]);
}
