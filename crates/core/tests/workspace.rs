//! Use case: workspace discovery by convention, exercised with fakes only.
mod support;

use std::{io, path::PathBuf};

use proofview_core::application::workspace::{Target, discover};
use support::MemFiles;

fn path(p: &str) -> PathBuf {
    PathBuf::from(p)
}

fn workspace() -> MemFiles {
    MemFiles::default()
        .with("ws/src/main.rs", "")
        .with("ws/src/sim/grid_index.rs", "")
        .with("ws/src/sim/mod.rs", "")
        .with("ws/src/notes.txt", "")
        .with("ws/verification/GridBounds.lean", "")
        .with("ws/verification/Other.lean", "")
        .with("ws/verification/nested/Deep.lean", "")
        .with("ws/verification/check.sh", "")
}

#[test]
fn every_rust_file_is_a_target_named_by_its_module() {
    let targets = discover(&workspace(), &path("ws")).unwrap();
    let modules: Vec<_> = targets
        .iter()
        .map(|t| (t.rust.clone(), t.module.as_str()))
        .collect();
    assert_eq!(
        modules,
        vec![
            (path("ws/src/main.rs"), "main"),
            (path("ws/src/sim/grid_index.rs"), "grid_index"),
            (path("ws/src/sim/mod.rs"), "sim"),
        ]
    );
}

#[test]
fn each_target_searches_the_top_level_lean_files_only() {
    let targets = discover(&workspace(), &path("ws")).unwrap();
    let want = vec![
        path("ws/verification/GridBounds.lean"),
        path("ws/verification/Other.lean"),
    ];
    assert!(targets.iter().all(|t| t.lean == want));
}

#[test]
fn a_workspace_without_verification_still_lists_its_rust_files() {
    let files = MemFiles::default().with("ws/src/lib.rs", "");
    assert_eq!(
        discover(&files, &path("ws")).unwrap(),
        vec![Target {
            rust: path("ws/src/lib.rs"),
            lean: vec![],
            module: "lib".into(),
        }]
    );
}

#[test]
fn a_folder_without_rust_sources_is_not_a_workspace() {
    let files = MemFiles::default().with("ws/verification/A.lean", "");
    let err = discover(&files, &path("ws")).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(err.to_string(), "no Rust files under ws");
}

#[test]
fn a_workspace_without_src_lists_the_rust_files_of_its_folder() {
    let files = MemFiles::default()
        .with("ws/crates/a/src/lib.rs", "")
        .with("ws/tools/build.rs", "")
        .with("ws/target/debug/gen.rs", "")
        .with("ws/.git/hook.rs", "")
        .with("ws/notes.txt", "");
    let targets = discover(&files, &path("ws")).unwrap();
    let rust: Vec<_> = targets.iter().map(|t| t.rust.clone()).collect();
    assert_eq!(
        rust,
        vec![path("ws/crates/a/src/lib.rs"), path("ws/tools/build.rs")]
    );
    assert!(targets.iter().all(|t| t.lean.is_empty()));
}
