use pr00fview_core::{
    domain::compare::{align, runs},
    ports::git::{Block, Entry, GitRead, GitWrite, Group, Sides, Status, WriteError},
};
#[cfg(unix)]
use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use verify_core::navigation::Project;

fn git(root: &Path, args: &[&str]) -> bool {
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
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap()
        .status
        .success()
}

fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    assert!(git(dir.path(), &["init", "--quiet", "-b", "main"]));
    dir
}

fn commit_all(root: &Path) {
    assert!(git(root, &["add", "-A"]));
    assert!(git(root, &["commit", "-qm", "step"]));
}

fn listed(status: &Status) -> Vec<(Group, String, char)> {
    status
        .entries
        .iter()
        .map(|e| (e.group, e.path.display().to_string(), e.status))
        .collect()
}

fn entry<'a>(status: &'a Status, group: Group, path: &str) -> &'a Entry {
    status
        .entries
        .iter()
        .find(|e| e.group == group && e.path == Path::new(path))
        .unwrap()
}

#[test]
fn a_partially_staged_file_is_listed_twice_with_each_comparison() {
    let dir = repository();
    let root = dir.path();
    let file = root.join("grid size.rs");
    fs::write(&file, "10\n").unwrap();
    commit_all(root);
    fs::write(&file, "20\n").unwrap();
    assert!(git(root, &["add", "-A"]));
    fs::write(&file, "30\n").unwrap();
    let status = Project.status(root).unwrap();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert_eq!(
        listed(&status),
        [
            (Group::Staged, "grid size.rs".into(), 'M'),
            (Group::Unstaged, "grid size.rs".into(), 'M'),
        ]
    );
    assert!(status.entries.iter().all(|e| e.lines == Some((1, 1))));
    let staged = Project.patch(root, &status.entries[0]).unwrap();
    assert!(staged.contains("-10\n+20"), "{staged}");
    let unstaged = Project.patch(root, &status.entries[1]).unwrap();
    assert!(unstaged.contains("-20\n+30"), "{unstaged}");
}

#[test]
fn new_deleted_renamed_and_binary_files_are_told_apart() {
    let dir = repository();
    let root = dir.path();
    fs::write(root.join("gone.rs"), "gone\n").unwrap();
    fs::write(root.join("old name.rs"), "one\ntwo\nthree\n").unwrap();
    commit_all(root);
    fs::remove_file(root.join("gone.rs")).unwrap();
    assert!(git(root, &["mv", "old name.rs", "new name.rs"]));
    fs::write(root.join("image.bin"), b"\0\x01").unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/fresh.rs"), "a\nb\n").unwrap();
    let status = Project.status(root).unwrap();
    assert_eq!(
        listed(&status),
        [
            (Group::Staged, "new name.rs".into(), 'R'),
            (Group::Unstaged, "gone.rs".into(), 'D'),
            (Group::Untracked, "image.bin".into(), '?'),
            (Group::Untracked, "sub/fresh.rs".into(), '?'),
        ]
    );
    let renamed = entry(&status, Group::Staged, "new name.rs");
    assert_eq!(renamed.old_path, Some(PathBuf::from("old name.rs")));
    assert_eq!(renamed.lines, Some((0, 0)));
    let patch = Project.patch(root, renamed).unwrap();
    assert!(patch.contains("rename from old name.rs"), "{patch}");
    assert_eq!(entry(&status, Group::Untracked, "image.bin").lines, None);
    let fresh = entry(&status, Group::Untracked, "sub/fresh.rs");
    assert_eq!(fresh.lines, Some((2, 0)));
    assert_eq!(Project.patch(root, fresh).unwrap(), "+a\n+b\n");

    // A workspace below the repository root sees its own files, relative to it.
    assert_eq!(
        listed(&Project.status(&root.join("sub")).unwrap()),
        [(Group::Untracked, "fresh.rs".into(), '?')]
    );
}

#[test]
fn the_first_commit_compares_the_index_with_nothing_and_conflicts_stand_apart() {
    let dir = repository();
    let root = dir.path();
    fs::write(root.join("a.rs"), "first\n").unwrap();
    assert!(git(root, &["add", "-A"]));
    let status = Project.status(root).unwrap();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert_eq!(listed(&status), [(Group::Staged, "a.rs".into(), 'A')]);
    assert!(
        Project
            .patch(root, &status.entries[0])
            .unwrap()
            .contains("+first")
    );

    commit_all(root);
    assert!(git(root, &["switch", "-qc", "other"]));
    fs::write(root.join("a.rs"), "other\n").unwrap();
    commit_all(root);
    assert!(git(root, &["switch", "-q", "main"]));
    fs::write(root.join("a.rs"), "main\n").unwrap();
    commit_all(root);
    assert!(!git(root, &["merge", "other"]));
    let status = Project.status(root).unwrap();
    assert_eq!(listed(&status), [(Group::Conflict, "a.rs".into(), 'U')]);

    assert!(git(root, &["merge", "--abort"]));
    assert!(git(root, &["checkout", "-q", "--detach"]));
    assert_eq!(Project.status(root).unwrap().branch, None);
}

#[test]
fn a_status_never_runs_a_configured_filter_and_a_plain_folder_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let error = Project.status(dir.path()).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);

    let dir = repository();
    assert!(git(
        dir.path(),
        &["config", "filter.example.clean", "false"]
    ));
    assert!(Project.status(dir.path()).is_err());
}

#[test]
fn only_a_filter_of_the_repository_is_refused() {
    // The configuration of the user cannot be replaced for this process, so another runs.
    if std::env::var_os("PR00FVIEW_FILTER_TEST").is_none() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("config");
        fs::write(&config, "[filter \"up\"]\n\tclean = tr a-z A-Z\n").unwrap();
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "only_a_filter_of_the_repository_is_refused"])
            .env("PR00FVIEW_FILTER_TEST", "1")
            .env("GIT_CONFIG_GLOBAL", config)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        return;
    }
    let dir = repository();
    let root = dir.path();
    fs::write(root.join(".gitattributes"), "*.txt filter=up\n").unwrap();
    fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
    commit_all(root);
    fs::write(root.join("a.txt"), "one\nthree\n").unwrap();
    let status = Project.status(root).unwrap();
    let change = entry(&status, Group::Unstaged, "a.txt");
    assert!(Project.patch(root, change).unwrap().contains("+THREE"));

    // Its lines are not the stored ones, so a part of it is never staged.
    let (old, new) = ("ONE\nTWO\n", "one\nthree\n");
    let run = runs(&align(old, new)).remove(0);
    let block = Block {
        old: old.into(),
        new: new.into(),
        run,
    };
    let refused = Project.stage_block(root, &status, change, &block);
    assert!(
        matches!(&refused, Err(WriteError::Git(why)) if why.contains("filter")),
        "{refused:?}"
    );

    // Git LFS would run this one.
    // Git keeps the case of the middle of a key, and Git LFS does not look at it.
    for key in ["lfs.extension.x.clean", "lfs.Extension.x.clean"] {
        assert!(git(root, &["config", key, "false"]));
        assert!(Project.status(root).is_err(), "{key}");
        assert!(git(root, &["config", "--unset", key]));
        assert!(Project.status(root).is_ok(), "{key}");
    }
}

#[cfg(unix)]
#[test]
fn a_file_name_that_is_not_text_is_listed_like_any_other() {
    let dir = repository();
    let root = dir.path();
    let name = |bytes: &[u8]| PathBuf::from(OsStr::from_bytes(bytes));
    let (tracked, new) = (name(b"caf\xe9.txt"), name(b"\xff.txt"));
    fs::write(root.join(&tracked), "one\n").unwrap();
    commit_all(root);
    fs::write(root.join(&tracked), "two\n").unwrap();
    fs::write(root.join(&new), "new\n").unwrap();
    let status = Project.status(root).unwrap();
    let paths: Vec<_> = status.entries.iter().map(|e| (&e.path, e.lines)).collect();
    assert_eq!(paths, [(&tracked, Some((1, 1))), (&new, Some((1, 0)))]);
    assert!(Project.sides(root, &status.entries[0]).unwrap().is_some());
    Project.stage(root, &status, &status.entries).unwrap();
    let staged = Project.status(root).unwrap();
    assert!(staged.entries.iter().all(|e| e.group == Group::Staged));
    assert_eq!(staged.entries.len(), 2);
}

fn sides(root: &Path, group: Group, path: &str) -> Option<Sides> {
    let status = Project.status(root).unwrap();
    Project.sides(root, entry(&status, group, path)).unwrap()
}

fn texts(old: &str, new: Option<&str>) -> Option<Sides> {
    Some(Sides {
        old: old.into(),
        new: new.map(str::to_owned),
        modes: None,
    })
}

#[test]
fn each_group_compares_its_own_two_sides() {
    let dir = repository();
    let root = dir.path();
    fs::write(root.join("grid size.rs"), "10\n").unwrap();
    fs::write(root.join("gone.rs"), "gone\n").unwrap();
    fs::write(root.join("old.rs"), "one\ntwo\nthree\n").unwrap();
    commit_all(root);
    fs::write(root.join("grid size.rs"), "20\n").unwrap();
    assert!(git(root, &["add", "-A"]));
    fs::write(root.join("grid size.rs"), "30\n").unwrap();
    fs::remove_file(root.join("gone.rs")).unwrap();
    assert!(git(root, &["mv", "old.rs", "new.rs"]));
    fs::write(root.join("fresh.rs"), "a\n").unwrap();
    fs::write(root.join("added.rs"), "b\n").unwrap();
    assert!(git(root, &["add", "added.rs"]));

    assert_eq!(
        sides(root, Group::Staged, "grid size.rs"),
        texts("10\n", Some("20\n"))
    );
    assert_eq!(
        sides(root, Group::Unstaged, "grid size.rs"),
        texts("20\n", None)
    );
    assert_eq!(
        sides(root, Group::Unstaged, "gone.rs"),
        texts("gone\n", Some(""))
    );
    assert_eq!(
        sides(root, Group::Staged, "new.rs"),
        texts("one\ntwo\nthree\n", Some("one\ntwo\nthree\n"))
    );
    assert_eq!(sides(root, Group::Untracked, "fresh.rs"), texts("", None));
    assert_eq!(
        sides(root, Group::Staged, "added.rs"),
        texts("", Some("b\n"))
    );
    // A workspace below the repository root reads the same blobs.
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/in.rs"), "1\n").unwrap();
    assert!(git(root, &["add", "-A"]));
    assert!(git(root, &["commit", "-qm", "sub"]));
    fs::write(root.join("sub/in.rs"), "2\n").unwrap();
    assert_eq!(
        sides(&root.join("sub"), Group::Unstaged, "in.rs"),
        texts("1\n", None)
    );
}

#[cfg(unix)]
#[test]
fn what_is_not_two_texts_is_left_to_the_patch() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repository();
    let root = dir.path();
    fs::write(root.join("image.bin"), b"\0\x01").unwrap();
    fs::write(root.join("run.sh"), "echo\n").unwrap();
    commit_all(root);
    fs::write(root.join("image.bin"), b"\0\x02").unwrap();
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("run.sh", root.join("link")).unwrap();
    fs::write(root.join("big.rs"), "x".repeat(3 * 1024 * 1024)).unwrap();

    assert_eq!(sides(root, Group::Unstaged, "image.bin"), None);
    assert_eq!(sides(root, Group::Untracked, "link"), None);
    assert_eq!(sides(root, Group::Untracked, "big.rs"), None);
    assert_eq!(
        sides(root, Group::Unstaged, "run.sh").unwrap().modes,
        Some(("100644".into(), "100755".into()))
    );
}

#[test]
fn a_comparison_never_runs_a_configured_filter() {
    let dir = repository();
    let root = dir.path();
    fs::write(root.join("a.rs"), "a\n").unwrap();
    commit_all(root);
    fs::write(root.join("a.rs"), "b\n").unwrap();
    let status = Project.status(root).unwrap();
    assert!(git(root, &["config", "filter.example.clean", "false"]));
    assert!(Project.sides(root, &status.entries[0]).is_err());
}

#[test]
fn the_committed_text_of_a_file_is_read_whatever_the_index_and_the_disk_hold() {
    let dir = repository();
    let root = dir.path().join("sub [x]");
    fs::create_dir(&root).unwrap();
    // Before the first commit there is nothing to read.
    assert!(Project.committed(&root, Path::new("a b.rs")).is_err());
    fs::write(root.join("a b.rs"), "one\n").unwrap();
    fs::write(root.join("bin"), b"\0\x01").unwrap();
    commit_all(dir.path());
    fs::write(root.join("a b.rs"), "two\n").unwrap();
    assert!(git(dir.path(), &["add", "-A"]));
    fs::remove_file(root.join("a b.rs")).unwrap();

    let read = |path: &str| Project.committed(&root, Path::new(path));
    assert_eq!(read("a b.rs").unwrap().as_deref(), Some("one\n"));
    assert_eq!(read("new.rs").unwrap(), None);
    assert!(read("bin").is_err());
}
