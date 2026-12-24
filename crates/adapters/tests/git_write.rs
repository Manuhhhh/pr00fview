//! Staging and committing, against disposable repositories.
use pr00fview_core::domain::compare::{Run, align, runs};
use pr00fview_core::ports::git::{Block, Entry, GitRead, GitWrite, Group, Status, WriteError};
use pr00fview_core::ports::navigation::Navigation;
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
        // Git for Windows is installed converting them.
        ("core.autocrlf", "false"),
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

/// The bytes the index holds for `path`.
fn staged_bytes(root: &Path, path: &str) -> Vec<u8> {
    let out = Command::new("git")
        .current_dir(root)
        .args(["cat-file", "blob", &format!(":{path}")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{path} is not in the index");
    out.stdout
}

/// What the comparison shows for block `n` of a change.
fn shown(root: &Path, group: Group, path: &str, n: usize) -> (Status, Entry, Block) {
    let seen = status(root);
    let entry = entries(&seen, group)
        .into_iter()
        .find(|e| e.path == Path::new(path))
        .unwrap();
    let sides = Project.sides(root, &entry).unwrap().unwrap();
    let new = sides
        .new
        .unwrap_or_else(|| Project.read(root, &entry.path).unwrap());
    let run = runs(&align(&sides.old, &new))[n].clone();
    let block = Block {
        old: sides.old,
        new,
        run,
    };
    (seen, entry, block)
}

fn stage_block(root: &Path, path: &str, n: usize) {
    let (seen, entry, block) = shown(root, Group::Unstaged, path, n);
    Project.stage_block(root, &seen, &entry, &block).unwrap();
}

fn unstage_block(root: &Path, path: &str, n: usize) {
    let (seen, entry, block) = shown(root, Group::Staged, path, n);
    Project.unstage_block(root, &seen, &entry, &block).unwrap();
}

/// Commits `before`, saves `after` and returns the repository.
fn changed(before: &str, after: &str) -> tempfile::TempDir {
    let dir = repository();
    write(dir.path(), "a.txt", before);
    commit_all(dir.path());
    write(dir.path(), "a.txt", after);
    dir
}

#[test]
fn one_block_is_staged_and_unstaged_and_nothing_else_moves() {
    let dir = changed("1\n2\n3\n4\n5\n6\n7\n", "1\ntwo\n3\n4\n5\nsix\n7\n");
    let root = dir.path();
    write(root, "b.txt", "other\n");
    git(root, &["add", "b.txt"]);

    stage_block(root, "a.txt", 1);

    assert_eq!(staged_bytes(root, "a.txt"), b"1\n2\n3\n4\n5\nsix\n7\n");
    assert_eq!(staged_bytes(root, "b.txt"), b"other\n");
    let working = "1\ntwo\n3\n4\n5\nsix\n7\n";
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), working);

    stage_block(root, "a.txt", 0);
    assert_eq!(staged_bytes(root, "a.txt"), working.as_bytes());

    unstage_block(root, "a.txt", 0);
    assert_eq!(staged_bytes(root, "a.txt"), b"1\n2\n3\n4\n5\nsix\n7\n");
    unstage_block(root, "a.txt", 0);
    assert_eq!(staged_bytes(root, "a.txt"), b"1\n2\n3\n4\n5\n6\n7\n");
    assert_eq!(staged_bytes(root, "b.txt"), b"other\n");
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), working);
}

#[test]
fn blocks_keep_line_endings_and_a_missing_final_newline() {
    // Saved and committed text, the block staged, and the index afterwards.
    let cases = [
        ("a\r\nb\r\n", "a\r\nB\r\n", 0, "a\r\nB\r\n"),
        ("a\nb", "a\nb\n", 0, "a\nb\n"),
        ("a\nb\n", "a\nb", 0, "a\nb"),
        ("a\nb", "a\nb\nc", 0, "a\nb\nc"),
        ("a\nb\nc", "a\nb", 0, "a\nb"),
        ("a\r\nb", "a\r\nb\r\nc", 0, "a\r\nb\r\nc"),
        ("a\r\nb\r\nc", "a\r\nb", 0, "a\r\nb"),
        ("b\nc\n", "a\nb\nc\nd\n", 0, "a\nb\nc\n"),
        ("b\nc\n", "a\nb\nc\nd\n", 1, "b\nc\nd\n"),
        ("a\nb\nc\nd\n", "b\nc\n", 0, "b\nc\nd\n"),
        ("a\nb\nc\nd\n", "b\nc\n", 1, "a\nb\nc\n"),
        ("a\nb\n", "", 0, ""),
    ];
    for (before, after, n, index) in cases {
        let dir = changed(before, after);
        stage_block(dir.path(), "a.txt", n);
        assert_eq!(
            staged_bytes(dir.path(), "a.txt"),
            index.as_bytes(),
            "{before:?} -> {after:?} block {n}"
        );
        // Taking it out again leaves the commit's bytes.
        if !entries(&status(dir.path()), Group::Staged).is_empty() {
            unstage_block(dir.path(), "a.txt", 0);
            assert_eq!(staged_bytes(dir.path(), "a.txt"), before.as_bytes());
        }
    }
}

#[test]
fn a_staged_block_is_converted_as_staging_the_file_would() {
    let dir = changed("1\n2\n3\n4\n5\n", "one\r\n2\r\n3\r\n4\r\nfive\r\n");
    let root = dir.path();
    git(root, &["config", "core.autocrlf", "true"]);

    stage_block(root, "a.txt", 1);

    assert_eq!(staged_bytes(root, "a.txt"), b"1\n2\n3\n4\nfive\n");
}

#[test]
fn a_staged_block_keeps_the_endings_git_add_keeps_for_a_file_committed_with_crlf() {
    for (key, value) in [("core.autocrlf", "true"), ("core.autocrlf", "input")] {
        let dir = repository();
        let root = dir.path();
        git(root, &["config", "core.autocrlf", "false"]);
        write(root, "a.txt", "a\r\nb\r\nc\r\n");
        commit_all(root);
        git(root, &["config", key, value]);
        write(root, "a.txt", "a\r\nB\r\nc\r\n");

        stage_block(root, "a.txt", 0);

        assert_eq!(staged_bytes(root, "a.txt"), b"a\r\nB\r\nc\r\n", "{value}");
        assert_eq!(git(root, &["status", "--porcelain"]), "M  a.txt", "{value}");
    }
}

#[test]
fn unstaging_a_block_keeps_the_flags_of_the_index_entry() {
    for (flag, tag) in [("--assume-unchanged", "h"), ("--skip-worktree", "S")] {
        let dir = changed("1\n2\n3\n", "1\ntwo\n3\n");
        let root = dir.path();
        git(root, &["add", "a.txt"]);
        git(root, &["update-index", flag, "a.txt"]);

        unstage_block(root, "a.txt", 0);

        assert_eq!(staged_bytes(root, "a.txt"), b"1\n2\n3\n", "{flag}");
        let listed = git(root, &["ls-files", "-v", "a.txt"]);
        assert_eq!(listed, format!("{tag} a.txt"), "{flag}");
    }
}

#[test]
fn blocks_work_before_the_first_commit_and_keep_the_executable_mode() {
    let dir = repository();
    let root = dir.path();
    write(root, "a.sh", "1\n2\n3\n");
    git(root, &["add", "a.sh"]);
    git(root, &["update-index", "--chmod=+x", "a.sh"]);
    write(root, "a.sh", "1\ntwo\n3\n");

    // A new file is one block: the box of its row takes it out.
    let (seen, entry, block) = shown(root, Group::Staged, "a.sh", 0);
    let refused = Project.unstage_block(root, &seen, &entry, &block);
    assert_eq!(refused, Err(WriteError::Changed));

    stage_block(root, "a.sh", 0);
    assert_eq!(staged_bytes(root, "a.sh"), b"1\ntwo\n3\n");
    assert!(git(root, &["ls-files", "--stage", "a.sh"]).starts_with("100755 "));
}

#[test]
fn a_block_of_a_renamed_file_is_unstaged_in_a_folder_of_the_repository() {
    let dir = repository();
    let root = dir.path();
    fs::create_dir(root.join("sub")).unwrap();
    write(root, "sub/old.txt", "1\n2\n3\n4\n5\n6\n7\n8\n");
    commit_all(root);
    git(root, &["mv", "sub/old.txt", "sub/new.txt"]);
    write(root, "sub/new.txt", "one\n2\n3\n4\n5\n6\n7\neight\n");
    git(root, &["add", "-A"]);

    unstage_block(&root.join("sub"), "new.txt", 0);

    assert_eq!(
        staged_bytes(root, "sub/new.txt"),
        b"1\n2\n3\n4\n5\n6\n7\neight\n"
    );
    assert_eq!(git(root, &["ls-files"]), "sub/new.txt");
}

#[test]
fn a_block_is_not_written_when_anything_shown_has_changed() {
    let dir = changed("1\n2\n", "one\n2\n");
    let root = dir.path();
    let (seen, entry, block) = shown(root, Group::Unstaged, "a.txt", 0);
    let refused = |seen: &Status, block: &Block| {
        let done = Project.stage_block(root, seen, &entry, block);
        assert_eq!(done, Err(WriteError::Changed));
        assert_eq!(staged_bytes(root, "a.txt"), b"1\n2\n");
    };

    // Not a block of the two texts.
    let mut other = block.clone();
    other.run = Run {
        old: 0..2,
        new: 0..2,
    };
    refused(&seen, &other);
    // Texts that are not the stored and saved ones.
    let mut other = block.clone();
    other.new = "uno\n2\n".into();
    refused(&seen, &other);

    write(root, "a.txt", "one\n2\n3\n");
    refused(&seen, &block);
    write(root, "a.txt", "one\n2\n");

    git(root, &["commit", "-qm", "moved", "--allow-empty"]);
    refused(&seen, &block);

    let (seen, ..) = shown(root, Group::Unstaged, "a.txt", 0);
    write(root, "b.txt", "new\n");
    git(root, &["add", "b.txt"]);
    refused(&seen, &block);
}

#[test]
fn a_file_that_is_not_text_has_no_block_to_stage() {
    let dir = repository();
    let root = dir.path();
    fs::write(root.join("a.txt"), b"caf\xe9\n").unwrap();
    commit_all(root);
    fs::write(root.join("a.txt"), b"caf\xe9s\n").unwrap();
    let seen = status(root);
    let entry = entries(&seen, Group::Unstaged).remove(0);
    assert_eq!(Project.sides(root, &entry).unwrap(), None);
    let block = Block {
        old: String::new(),
        new: String::new(),
        run: Run {
            old: 0..0,
            new: 0..0,
        },
    };

    let refused = Project.stage_block(root, &seen, &entry, &block);

    assert_eq!(refused, Err(WriteError::Changed));
    assert_eq!(staged_bytes(root, "a.txt"), b"caf\xe9\n");
}

/// As Git for Windows is installed: the disk has `\r\n` and the commits `\n`.
#[test]
fn converted_line_endings_are_not_changes() {
    let dir = repository();
    let root = dir.path();
    git(root, &["config", "core.autocrlf", "true"]);
    fs::create_dir_all(root.join("src/un nombre")).unwrap();
    let path = "src/un nombre/ñ.rs";
    write(root, path, "a\r\nb\r\nc\r\n");
    commit_all(root);
    assert_eq!(staged_bytes(root, path), b"a\nb\nc\n");
    // Saved again with the same bytes.
    write(root, path, "a\r\nb\r\nc\r\n");
    assert_eq!(listed(root), []);

    write(root, path, "a\r\nB\r\nc\r\n");
    let seen = status(root);
    let changes = entries(&seen, Group::Unstaged);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, Path::new(path));
    stage_block(root, path, 0);
    assert_eq!(staged_bytes(root, path), b"a\nB\nc\n");
    assert_eq!(fs::read(root.join(path)).unwrap(), b"a\r\nB\r\nc\r\n");
}

/// `core.hooksPath=/dev/null` must turn them off wherever Git runs.
#[test]
fn staging_never_runs_a_hook() {
    let dir = changed("a\n", "b\n");
    let root = dir.path();
    let hook = root.join(".git/hooks/post-index-change");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\ntouch ran\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    stage_block(root, "a.txt", 0);
    assert!(!root.join("ran").exists());
    // It would have run.
    git(root, &["reset", "-q"]);
    assert!(root.join("ran").exists());
}
