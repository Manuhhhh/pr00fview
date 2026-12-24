use pr00fview_core::ports::navigation::Navigation;
#[cfg(unix)]
use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use verify_core::navigation::Project;

#[cfg(unix)]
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

fn listed(entries: &[(&str, bool)]) -> Vec<(PathBuf, bool)> {
    entries.iter().map(|(p, dir)| (p.into(), *dir)).collect()
}

#[test]
fn what_git_ignores_is_listed_without_looking_inside_its_folders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let made = Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(root)
        .status()
        .unwrap();
    assert!(made.success());
    fs::create_dir_all(root.join("target/debug")).unwrap();
    fs::write(root.join("target/debug/out"), "").unwrap();
    fs::write(root.join(".env"), "").unwrap();
    fs::write(root.join(".gitignore"), "target/\n.env\n").unwrap();
    assert_eq!(
        Project.hidden(root),
        listed(&[(".env", false), ("target", true)])
    );
    assert_eq!(
        Project.folder(root, Path::new("target")),
        listed(&[("target/debug", true)])
    );
    assert_eq!(
        Project.folder(root, Path::new("target/debug")),
        listed(&[("target/debug/out", false)])
    );
    assert_eq!(Project.folder(root, Path::new("..")), []);
}

#[test]
fn without_git_the_folders_the_listing_skips_are_the_hidden_ones() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("a/node_modules")).unwrap();
    fs::create_dir(root.join(".cache")).unwrap();
    fs::write(root.join("a/main.ts"), "").unwrap();
    assert_eq!(
        Project.hidden(root),
        listed(&[(".cache", true), ("a/node_modules", true)])
    );
}

fn run_git(root: &Path, args: &[&str]) {
    let done = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(done.success(), "{args:?}");
}

#[cfg(unix)]
#[test]
fn the_diffs_read_together_are_the_ones_read_one_by_one() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    run_git(root, &["init", "--quiet"]);
    let odd = PathBuf::from(OsStr::from_bytes(b"caf\xe9 b/x.txt"));
    fs::create_dir(root.join(odd.parent().unwrap())).unwrap();
    let names = [
        "a b/c.rs",
        "ñandú.rs",
        "ta\tb.rs",
        "gone.rs",
        "link",
        "same.rs",
    ]
    .map(PathBuf::from);
    fs::create_dir(root.join("a b")).unwrap();
    for name in names.iter().chain([&odd]) {
        fs::write(root.join(name), "one\ndiff --git a/x b/x\n").unwrap();
    }
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-qm", "initial"]);
    for name in names[..3].iter().chain([&odd]) {
        fs::write(
            root.join(name),
            "two\ndiff --git a/x b/x\n* Unmerged path x\n",
        )
        .unwrap();
    }
    fs::remove_file(root.join("gone.rs")).unwrap();
    fs::remove_file(root.join("link")).unwrap();
    std::os::unix::fs::symlink("same.rs", root.join("link")).unwrap();
    fs::write(root.join("new.rs"), "new\n").unwrap();

    let changes = Project.changes(root).unwrap();
    assert_eq!(changes.len(), 7, "{changes:?}");
    assert!(changes.iter().any(|c| c.path == odd));
    let together = Project.diffs(root, &changes);
    assert_eq!(together.len(), changes.len());
    for (change, patch) in changes.iter().zip(together) {
        let alone = Project.diff(root, change).unwrap();
        assert!(!alone.is_empty());
        assert_eq!(patch.unwrap(), alone, "{change:?}");
    }
}

#[test]
fn a_folder_in_place_of_a_file_is_not_counted_in_the_diff_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    run_git(root, &["init", "--quiet"]);
    fs::write(root.join("thing"), "old\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-qm", "initial"]);
    fs::remove_file(root.join("thing")).unwrap();
    fs::create_dir(root.join("thing")).unwrap();
    fs::write(root.join("thing/in"), "new\n").unwrap();
    run_git(root, &["add", "thing/in"]);

    let changes = Project.changes(root).unwrap();
    let patches = Project.diffs(root, &changes);
    let shown: Vec<_> = changes
        .iter()
        .zip(&patches)
        .map(|(change, patch)| {
            let patch = patch.as_ref().unwrap();
            let (gone, came) = (patch.contains("\n-old"), patch.contains("\n+new"));
            (change.path.to_str().unwrap(), gone, came)
        })
        .collect();
    assert_eq!(shown, [("thing", true, false), ("thing/in", false, true)]);
}
