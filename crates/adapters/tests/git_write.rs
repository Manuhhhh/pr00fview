//! Staging and committing, against disposable repositories.
use proofview_core::ports::git::{Entry, GitRead, GitWrite, Group, Status, WriteError};
use std::{fs, path::Path, process::Command};
use verify_core::navigation::Project;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A repository whose own settings shield it from the ones of whoever runs the test.
fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "--quiet", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.org"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/hooks"),
    ] {
        git(dir.path(), &["config", key, value]);
    }
    dir
}

fn write(root: &Path, path: &str, text: &str) {
    fs::write(root.join(path), text).unwrap();
}

fn commit_all(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "step"]);
}

fn status(root: &Path) -> Status {
    Project.status(root).unwrap()
}

fn listed(root: &Path) -> Vec<(Group, String)> {
    status(root)
        .entries
        .iter()
        .map(|e| (e.group, e.path.display().to_string()))
        .collect()
}

fn entries(seen: &Status, group: Group) -> Vec<Entry> {
    let of_group = |e: &&Entry| e.group == group;
    seen.entries.iter().filter(of_group).cloned().collect()
}

#[test]
fn a_commit_takes_what_was_staged_and_leaves_the_later_edit_on_disk() {
    let dir = repository();
    let root = dir.path();
    write(root, "a.txt", "10\n");
    commit_all(root);
    write(root, "a.txt", "20\n");
    let seen = status(root);
    Project
        .stage(root, &seen, &entries(&seen, Group::Unstaged))
        .unwrap();
    write(root, "a.txt", "30\n");

    let sha = Project.commit(root, &status(root), "twenty").unwrap();

    assert_eq!(sha, git(root, &["rev-parse", "HEAD"]));
    assert_eq!(git(root, &["log", "-1", "--format=%s"]), "twenty");
    assert_eq!(git(root, &["show", "HEAD:a.txt"]), "20");
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "30\n");
}

#[test]
fn files_are_staged_and_unstaged_before_and_after_the_first_commit() {
    let dir = repository();
    let root = dir.path();
    // A name Git would read as a pattern.
    write(root, "a[1].txt", "one\n");
    write(root, "a1.txt", "other\n");
    let seen = status(root);
    let odd: Vec<Entry> = entries(&seen, Group::Untracked)
        .into_iter()
        .filter(|e| e.path == Path::new("a[1].txt"))
        .collect();
    Project.stage(root, &seen, &odd).unwrap();
    assert_eq!(
        listed(root),
        [
            (Group::Staged, "a[1].txt".into()),
            (Group::Untracked, "a1.txt".into())
        ]
    );
    let seen = status(root);
    Project
        .unstage(root, &seen, &entries(&seen, Group::Staged))
        .unwrap();
    assert_eq!(listed(root).len(), 2);
    assert_eq!(entries(&status(root), Group::Staged), []);

    commit_all(root);
    fs::remove_file(root.join("a1.txt")).unwrap();
    let seen = status(root);
    Project
        .stage(root, &seen, &entries(&seen, Group::Unstaged))
        .unwrap();
    assert_eq!(listed(root), [(Group::Staged, "a1.txt".into())]);
    let seen = status(root);
    Project
        .unstage(root, &seen, &entries(&seen, Group::Staged))
        .unwrap();
    assert_eq!(listed(root), [(Group::Unstaged, "a1.txt".into())]);
}

#[test]
fn nothing_is_written_when_the_repository_changed_since_it_was_shown() {
    let dir = repository();
    let root = dir.path();
    write(root, "a.txt", "1\n");
    write(root, "b.txt", "1\n");
    commit_all(root);
    write(root, "a.txt", "2\n");
    let seen = status(root);
    write(root, "a.txt", "3\n");
    let stale = Project.stage(root, &seen, &entries(&seen, Group::Unstaged));
    assert_eq!(stale, Err(WriteError::Changed));
    assert_eq!(listed(root), [(Group::Unstaged, "a.txt".into())]);

    git(root, &["add", "a.txt"]);
    let seen = status(root);
    write(root, "b.txt", "2\n");
    git(root, &["add", "b.txt"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    assert_eq!(
        Project.commit(root, &seen, "late"),
        Err(WriteError::Changed)
    );
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head);
}

#[cfg(unix)]
#[test]
fn a_failing_hook_keeps_the_index_and_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repository();
    let root = dir.path();
    write(root, "a.txt", "1\n");
    git(root, &["add", "a.txt"]);
    let hook = root.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\necho no commits today >&2\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

    let Err(WriteError::Git(why)) = Project.commit(root, &status(root), "first") else {
        panic!("the hook refuses");
    };
    assert!(why.contains("no commits today"), "{why}");
    assert_eq!(listed(root), [(Group::Staged, "a.txt".into())]);
}

#[test]
fn a_commit_is_refused_without_a_message_staged_changes_or_a_settled_repository() {
    let dir = repository();
    let root = dir.path();
    write(root, "a.txt", "base\n");
    commit_all(root);
    assert_eq!(
        Project.commit(root, &status(root), "x"),
        Err(WriteError::NothingStaged)
    );
    write(root, "a.txt", "mine\n");
    git(root, &["add", "a.txt"]);
    assert_eq!(
        Project.commit(root, &status(root), "  "),
        Err(WriteError::EmptyMessage)
    );
    git(root, &["commit", "-qm", "mine"]);
    git(root, &["checkout", "-qb", "other", "HEAD~1"]);
    write(root, "a.txt", "theirs\n");
    commit_all(root);
    git(root, &["merge", "main"]);
    assert_eq!(
        Project.commit(root, &status(root), "merge"),
        Err(WriteError::Unfinished)
    );
}

#[test]
fn staged_files_outside_the_open_folder_are_named() {
    let dir = repository();
    let root = dir.path();
    fs::create_dir(root.join("app")).unwrap();
    write(root, "app/in.txt", "1\n");
    write(root, "out.txt", "1\n");
    git(root, &["add", "-A"]);
    let seen = status(&root.join("app"));
    assert_eq!(seen.outside, [Path::new("out.txt")]);
    assert_eq!(seen.entries.len(), 1);
}

#[test]
fn staging_a_deleted_file_does_not_take_the_folder_that_replaced_it() {
    let dir = repository();
    let root = dir.path();
    write(root, "a", "1\n");
    commit_all(root);
    fs::remove_file(root.join("a")).unwrap();
    fs::create_dir(root.join("a")).unwrap();
    write(root, "a/secret", "k\n");
    let seen = status(root);
    Project
        .stage(root, &seen, &entries(&seen, Group::Unstaged))
        .unwrap();
    assert_eq!(git(root, &["ls-files"]), "");
}

/// A commit of one file in the repository at `root`.
fn commit_in(root: &Path, text: &str) {
    write(root, "f", text);
    git(root, &["add", "-A"]);
    git(
        root,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            text,
        ],
    );
}

#[test]
fn a_nested_repository_is_staged_only_at_the_commit_that_was_shown() {
    let dir = repository();
    let root = dir.path();
    let nested = root.join("nested");
    fs::create_dir(&nested).unwrap();
    git(&nested, &["init", "--quiet"]);
    commit_in(&nested, "1");
    let seen = status(root);
    Project
        .stage(root, &seen, &entries(&seen, Group::Untracked))
        .unwrap();
    git(root, &["commit", "-qm", "link"]);
    commit_in(&nested, "2");
    let seen = status(root);
    let before = git(root, &["ls-files", "--stage"]);
    commit_in(&nested, "3");
    let stale = Project.stage(root, &seen, &entries(&seen, Group::Unstaged));
    assert_eq!(stale, Err(WriteError::Changed));
    assert_eq!(git(root, &["ls-files", "--stage"]), before);
}

#[test]
fn outside_paths_are_named_with_relative_diffs_configured() {
    let dir = repository();
    let root = dir.path();
    fs::create_dir(root.join("app")).unwrap();
    write(root, "app/in.txt", "1\n");
    write(root, "out.txt", "1\n");
    git(root, &["add", "-A"]);
    git(root, &["config", "diff.relative", "true"]);
    assert_eq!(status(&root.join("app")).outside, [Path::new("out.txt")]);
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_does_not_hide_the_other_changes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repository();
    let root = dir.path();
    write(root, "locked", "x\n");
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(listed(root), [(Group::Untracked, "locked".into())]);
}

#[test]
fn a_tag_named_like_the_branch_does_not_block_writes() {
    let dir = repository();
    let root = dir.path();
    write(root, "a.txt", "1\n");
    commit_all(root);
    git(root, &["tag", "main"]);
    write(root, "a.txt", "2\n");
    let seen = status(root);
    let staged = Project.stage(root, &seen, &entries(&seen, Group::Unstaged));
    assert_eq!(staged, Ok(()));
}

#[test]
fn a_tracked_file_in_an_ignored_folder_is_staged_without_an_error() {
    let dir = repository();
    let root = dir.path();
    fs::create_dir(root.join("build")).unwrap();
    write(root, "build/x", "1\n");
    write(root, ".gitignore", "build/\n");
    git(root, &["add", "-f", "build/x", ".gitignore"]);
    git(root, &["commit", "-qm", "step"]);
    write(root, "build/x", "2\n");
    let seen = status(root);
    let staged = Project.stage(root, &seen, &entries(&seen, Group::Unstaged));
    assert_eq!(staged, Ok(()));
}

#[test]
fn unstaging_a_copy_leaves_its_source_staged() {
    let dir = repository();
    let root = dir.path();
    git(root, &["config", "status.renames", "copies"]);
    write(root, "a", "one\ntwo\nthree\nfour\n");
    commit_all(root);
    fs::copy(root.join("a"), root.join("b")).unwrap();
    write(root, "a", "one\ntwo\nthree\nfour\nfive\n");
    git(root, &["add", "-A"]);
    let seen = status(root);
    let copy: Vec<Entry> = entries(&seen, Group::Staged)
        .into_iter()
        .filter(|e| e.path == Path::new("b"))
        .collect();
    Project.unstage(root, &seen, &copy).unwrap();
    assert_eq!(
        listed(root),
        [(Group::Staged, "a".into()), (Group::Untracked, "b".into())]
    );
}

#[test]
fn a_folder_replaced_by_a_file_is_still_listed() {
    let dir = repository();
    let root = dir.path();
    fs::create_dir(root.join("d")).unwrap();
    write(root, "d/x", "1\n");
    commit_all(root);
    fs::remove_dir_all(root.join("d")).unwrap();
    write(root, "d", "file\n");
    assert_eq!(
        listed(root),
        [
            (Group::Unstaged, "d/x".into()),
            (Group::Untracked, "d".into())
        ]
    );
}
