use pr00fview_core::domain::diff::{elide, is_elsewhere, is_generated};
use std::path::Path;

#[test]
fn a_diff_is_from_elsewhere_only_outside_the_open_project() {
    let project = Some(Path::new("/w/app"));
    assert!(!is_elsewhere(Path::new("/w/app"), project));
    assert!(!is_elsewhere(Path::new("/w/app/crates/core"), project));
    assert!(is_elsewhere(Path::new("/w/other"), project));
    // A sibling whose name starts the same, and the folder above.
    assert!(is_elsewhere(Path::new("/w/app-old"), project));
    assert!(is_elsewhere(Path::new("/w"), project));
    assert!(!is_elsewhere(Path::new("/w/other"), None));
}

#[test]
fn app_data_lockfiles_and_build_output_are_generated_and_sources_are_not() {
    for path in [
        ".pr00fview/cache/beea.json",
        "crates/x/.pr00fview/baseline/a.txt",
        "Cargo.lock",
        "web/package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "uv.lock",
        "go.sum",
        "flake.lock",
        "lake-manifest.json",
        "target/debug/build.rs",
        "node_modules/a/index.js",
        ".aeneas/Extracted.lean",
        ".lake/build/x.olean",
        "dist/app.min.js",
        "static/site.min.css",
        "static/site.js.map",
        "src/api.generated.ts",
    ] {
        assert!(is_generated(path), "{path}");
    }
    for path in [
        "Cargo.toml",
        "src/main.rs",
        "src/target.rs",
        "tests/terminal.rs",
        "src/lock.rs",
        "package.json",
        ".gitignore",
        "docs/distribution.md",
    ] {
        assert!(!is_generated(path), "{path}");
    }
}

#[test]
fn a_long_path_loses_the_start_of_its_folder_and_never_its_name() {
    let path = "crates/adapters/src/terminal/wire.rs";
    assert_eq!(elide(path, 40), path);
    assert_eq!(elide(path, 24), "…/src/terminal/wire.rs");
    assert_eq!(elide(path, 18), "…/terminal/wire.rs");
    assert_eq!(elide(path, 4), "…/wire.rs");
    assert_eq!(elide("a-very-long-name.lean", 4), "a-very-long-name.lean");
    assert_eq!(elide("ñandú/漢字/a.rs", 9), "…/漢字/a.rs");
}

#[test]
fn a_file_opens_from_the_diffs_folder_and_never_from_its_namesake() {
    use pr00fview_core::domain::diff::{FileOpen, open_file};
    let project = Some(Path::new("/w/app"));
    let lib = Path::new("src/lib.rs");
    let inside = FileOpen::Editor("src/lib.rs".into());
    assert_eq!(open_file(Path::new("/w/app"), lib, false, project), inside);
    assert_eq!(
        open_file(Path::new("/w/app/crates/a"), lib, false, project),
        FileOpen::Editor("crates/a/src/lib.rs".into())
    );
    // The open project has a `src/lib.rs` too: the other folder's one is read, not edited.
    assert_eq!(
        open_file(Path::new("/w/other"), lib, false, project),
        FileOpen::ReadOnly
    );
    assert_eq!(
        open_file(Path::new("/w/other"), lib, false, None),
        FileOpen::ReadOnly
    );
    assert_eq!(
        open_file(Path::new("/w/app"), lib, true, project),
        FileOpen::Deleted
    );
}
