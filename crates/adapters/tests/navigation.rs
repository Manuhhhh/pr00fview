use proofview_core::ports::navigation::Navigation;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use verify_core::navigation::Project;

#[test]
fn search_is_relative_bounded_and_skips_binary_and_build_output() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("a/b")).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("target/x.rs"), "token").unwrap();
    fs::write(root.join("bin"), "token\0").unwrap();
    fs::write(root.join("a/b/file.lean"), "first\nToken ∀ n\ntoken").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("a"), root.join("link")).unwrap();
    let files = Project.files(root).unwrap();
    assert_eq!(files, [PathBuf::from("a/b/file.lean"), "bin".into()]);
    // One hit per file, with one entry for every occurrence.
    let hits = Project.search(root, &files, "tokEN");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, Path::new("a/b/file.lean"));
    let found: Vec<_> = hits[0]
        .matches
        .iter()
        .map(|m| {
            let (snippet, at) = m.snippet();
            (m.number, m.column.clone(), snippet[at].to_owned())
        })
        .collect();
    assert_eq!(
        found,
        [(2, 0..5, "Token".to_owned()), (3, 0..5, "token".to_owned())]
    );
    // A line matching twice is listed twice, and a long one keeps its word in the snippet.
    let long = format!("  Ñ token {} Token", "x".repeat(400));
    fs::write(root.join("a/b/file.lean"), &long).unwrap();
    let matches = &Project.search(root, &files, "token")[0].matches;
    assert_eq!(matches.len(), 2);
    for m in matches {
        let (snippet, at) = m.snippet();
        assert_eq!(snippet[at].to_lowercase(), "token");
        assert_eq!(long[m.column.clone()].to_lowercase(), "token");
    }
    assert!(Project.search(root, &files, "").is_empty());
    // Every match is listed, however many there are.
    fs::write(root.join("a/b/file.lean"), "token\n".repeat(1000)).unwrap();
    assert_eq!(Project.search(root, &files, "token")[0].matches.len(), 1000);
    assert!(Project.read(root, Path::new("../secret")).is_err());
    assert!(Project.read(root, Path::new("link/b/file.lean")).is_err());
    assert!(Project.changes(root).is_err());
}

#[test]
fn git_compares_staged_and_unstaged_text_and_previews_new_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(root)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.org",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null"
                ])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "--quiet"]);
    let file = root.join("a file.rs");
    fs::write(&file, "original\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "initial"]);
    fs::write(&file, "staged\n").unwrap();
    git(&["add", "."]);
    fs::write(&file, "edited\n").unwrap();
    fs::write(root.join("new.rs"), "new\n").unwrap();
    let changes = Project.changes(root).unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].path, Path::new("a file.rs"));
    let patch = Project.diff(root, &changes[0]).unwrap();
    assert!(patch.contains("-original\n+edited"));
    assert_eq!(Project.diff(root, &changes[1]).unwrap(), "+new\n");
    git(&["config", "filter.example.clean", "false"]);
    assert!(Project.changes(root).is_err());
}

#[test]
fn a_folder_that_is_not_a_repository_says_so_without_the_git_usage_text() {
    let dir = tempfile::tempdir().unwrap();
    let error = Project.changes(dir.path()).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert_eq!(error.to_string(), "Not a Git repository");
}

#[test]
fn initializing_git_turns_the_folder_into_a_repository_listing_its_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "a\n").unwrap();
    Project.init(dir.path()).unwrap();
    let changes = Project.changes(dir.path()).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].status, '?');
}
