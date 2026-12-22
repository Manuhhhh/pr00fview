//! The commit history of the current branch, against disposable repositories.
use pr00fview_core::ports::git::{CommitFiles, Compared, Entry, GitRead, History, Query, Sides};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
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
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn commit(root: &Path, message: &str) -> String {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", message, "--allow-empty"]);
    git(root, &["rev-parse", "HEAD"])
}

fn history(root: &Path, query: Query) -> History {
    Project
        .history(root, &Query { limit: 10, ..query })
        .unwrap()
}

fn subjects(history: &History) -> Vec<&str> {
    history.commits.iter().map(|c| c.subject.as_str()).collect()
}

fn found(root: &Path, text: &str) -> Vec<String> {
    let query = Query {
        text: text.into(),
        ..Query::default()
    };
    let page = history(root, query);
    page.commits.into_iter().map(|c| c.subject).collect()
}

fn files(root: &Path, sha: &str, parent: Option<&str>) -> (Compared, CommitFiles) {
    let compared = Compared {
        sha: sha.into(),
        parent: parent.map(str::to_owned),
    };
    let files = Project.commit_files(root, &compared).unwrap();
    (compared, files)
}

fn listed(files: &CommitFiles) -> Vec<(char, String)> {
    let row = |e: &Entry| (e.status, e.path.display().to_string());
    files.entries.iter().map(row).collect()
}

fn texts(old: &str, new: &str) -> Option<Sides> {
    Some(Sides {
        old: old.into(),
        new: Some(new.into()),
        modes: None,
    })
}

#[test]
fn an_unborn_branch_has_an_empty_history() {
    let dir = repository();
    let page = history(dir.path(), Query::default());
    assert_eq!(page.branch.as_deref(), Some("main"));
    assert_eq!((page.tip, page.commits.len(), page.more), (None, 0, false));
}

#[test]
fn commits_are_listed_newest_first_in_pages_that_do_not_shift() {
    let dir = repository();
    let root = dir.path();
    let first = commit(root, "one");
    commit(root, "two");
    let third = commit(root, "three\n\nwith a body");

    let page = Project
        .history(
            root,
            &Query {
                limit: 2,
                ..Query::default()
            },
        )
        .unwrap();
    assert_eq!(subjects(&page), ["three", "two"]);
    assert_eq!(page.tip.as_deref(), Some(third.as_str()));
    assert!(page.more);
    let newest = &page.commits[0];
    assert_eq!(newest.sha, third);
    assert_eq!(newest.author, "Test");
    assert_eq!(newest.date.len(), "2026-01-01 00:00".len());
    assert_eq!(newest.parents.len(), 1);
    // No remote: nothing is published.
    assert!(!newest.published);
    assert_eq!(newest.link, None);

    commit(root, "four");
    let older = history(
        root,
        Query {
            from: page.tip,
            skip: 2,
            ..Query::default()
        },
    );
    assert_eq!(subjects(&older), ["one"]);
    assert!(!older.more);
    assert_eq!(older.commits[0].sha, first);
    assert_eq!(older.commits[0].parents, Vec::<String>::new());
    assert_eq!(Project.show(root, &third).unwrap().subject, "three");
}

#[test]
fn a_search_matches_message_author_or_sha_and_a_file_filters_them() {
    let dir = repository();
    let root = dir.path();
    write(root, "src/a file.txt", "1\n");
    let first = commit(root, "Add parser\n\nHandles the Tricky case");
    write(root, "b.txt", "1\n");
    git(root, &["config", "user.name", "Grace"]);
    commit(root, "Fix totals");

    assert_eq!(found(root, "PARSER"), ["Add parser"]);
    assert_eq!(found(root, "tricky"), ["Add parser"]);
    assert_eq!(found(root, "grace"), ["Fix totals"]);
    assert_eq!(found(root, &first[..7].to_uppercase()), ["Add parser"]);
    assert_eq!(found(root, "nothing like it"), Vec::<String>::new());

    // A setting that changes what a path filter means to `git log`.
    git(root, &["config", "log.follow", "true"]);
    for path in ["src/a file.txt", "src"] {
        let query = Query {
            path: Some(path.into()),
            ..Query::default()
        };
        assert_eq!(subjects(&history(root, query)), ["Add parser"], "{path}");
    }
}

#[test]
fn published_commits_are_the_ones_the_remote_had_and_link_to_known_hosts() {
    let dir = repository();
    let root = dir.path();
    let pushed = commit(root, "pushed");
    git(root, &["remote", "add", "origin", "git@github.com:o/r.git"]);
    // What a push or a fetch leaves behind.
    git(root, &["update-ref", "refs/remotes/origin/main", &pushed]);
    commit(root, "local");

    let page = history(root, Query::default());
    let known: Vec<_> = page
        .commits
        .iter()
        .map(|c| (c.published, c.link.clone()))
        .collect();
    let link = format!("https://github.com/o/r/commit/{pushed}");
    assert_eq!(known, [(false, None), (true, Some(link))]);
}

#[test]
fn a_commit_shows_its_files_against_the_parent_before_and_after_the_first() {
    let dir = repository();
    let root = dir.path();
    write(root, "old name.txt", "keep\nthese\nlines\n");
    write(root, "gone.txt", "bye\n");
    fs::write(root.join("image.bin"), [0, 1, 2]).unwrap();
    let first = commit(root, "one");
    fs::remove_file(root.join("gone.txt")).unwrap();
    git(root, &["mv", "old name.txt", "new name.txt"]);
    fs::write(root.join("image.bin"), [0, 3]).unwrap();
    let second = commit(root, "two");
    // The working tree does not take part.
    write(root, "new name.txt", "other\n");

    let (compared, all) = files(root, &first, None);
    assert_eq!(
        listed(&all),
        [
            ('A', "gone.txt".into()),
            ('A', "image.bin".into()),
            ('A', "old name.txt".into())
        ]
    );
    assert_eq!(all.entries[2].lines, Some((3, 0)));
    assert_eq!(
        Project
            .commit_sides(root, &compared, &all.entries[2])
            .unwrap(),
        texts("", "keep\nthese\nlines\n")
    );

    let (compared, changed) = files(root, &second, Some(&first));
    assert_eq!(
        listed(&changed),
        [
            ('D', "gone.txt".into()),
            ('M', "image.bin".into()),
            ('R', "new name.txt".into())
        ]
    );
    let [gone, image, renamed] = &changed.entries[..] else {
        panic!("three files");
    };
    assert_eq!(renamed.old_path, Some(PathBuf::from("old name.txt")));
    let sides = |e| Project.commit_sides(root, &compared, e).unwrap();
    assert_eq!(sides(gone), texts("bye\n", ""));
    assert_eq!(
        sides(renamed),
        texts("keep\nthese\nlines\n", "keep\nthese\nlines\n")
    );
    assert_eq!(sides(image), None);
    let patch = Project.commit_patch(root, &compared, image).unwrap();
    assert!(patch.contains("Binary files"), "{patch}");
}

#[test]
fn a_merge_is_compared_with_the_chosen_parent() {
    let dir = repository();
    let root = dir.path();
    write(root, "base.txt", "1\n");
    commit(root, "base");
    git(root, &["checkout", "-qb", "side"]);
    write(root, "side.txt", "1\n");
    let side = commit(root, "side");
    git(root, &["checkout", "-q", "main"]);
    write(root, "main.txt", "1\n");
    let main = commit(root, "main");
    git(root, &["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    let merge = Project
        .show(root, &git(root, &["rev-parse", "HEAD"]))
        .unwrap();

    assert_eq!(merge.parents, [main.clone(), side.clone()]);
    let (_, first) = files(root, &merge.sha, Some(&main));
    assert_eq!(listed(&first), [('A', "side.txt".into())]);
    let (_, second) = files(root, &merge.sha, Some(&side));
    assert_eq!(listed(&second), [('A', "main.txt".into())]);
}

#[test]
fn a_folder_of_the_repository_counts_the_files_it_cannot_show() {
    let dir = repository();
    let root = dir.path();
    write(root, "sub/in.txt", "1\n");
    write(root, "out.txt", "1\n");
    let sha = commit(root, "both");

    let inside = root.join("sub");
    let (_, shown) = files(&inside, &sha, None);
    assert_eq!(listed(&shown), [('A', "in.txt".into())]);
    assert_eq!(shown.outside, 1);
    assert_eq!(subjects(&history(&inside, Query::default())), ["both"]);
}

#[cfg(unix)]
#[test]
fn reading_history_runs_no_program_the_repository_configures() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repository();
    let root = dir.path();
    write(root, "a.txt", "1\n");
    write(root, ".gitattributes", "*.txt diff=odd filter=odd\n");
    let first = commit(root, "one");
    write(root, "a.txt", "2\n");
    commit(root, "two");
    // A commit that claims to be signed, so that showing signatures would run a program.
    let raw = git(root, &["cat-file", "commit", "HEAD"]);
    let signed = raw.replacen(
        "\n\n",
        "\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n -----END PGP SIGNATURE-----\n\n",
        1,
    );
    write(root, ".git/signed", &(signed + "\n"));
    let second = git(root, &["hash-object", "-t", "commit", "-w", ".git/signed"]);
    git(root, &["update-ref", "HEAD", &second]);
    let marker = root.join("ran");
    let program = root.join(".git/program.sh");
    fs::write(
        &program,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let program = program.display().to_string();
    for key in [
        "gpg.program",
        "diff.external",
        "diff.odd.textconv",
        "diff.odd.command",
        "filter.odd.smudge",
        "filter.odd.clean",
        "core.fsmonitor",
    ] {
        git(root, &["config", key, &program]);
    }
    git(root, &["config", "log.showSignature", "true"]);

    assert_eq!(subjects(&history(root, Query::default())), ["two", "one"]);
    Project.show(root, &second).unwrap();
    let (compared, changed) = files(root, &second, Some(&first));
    Project
        .commit_sides(root, &compared, &changed.entries[0])
        .unwrap();
    Project
        .commit_patch(root, &compared, &changed.entries[0])
        .unwrap();
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn a_submodule_change_never_runs_the_programs_of_the_submodule() {
    use pr00fview_core::ports::git::Group;
    use std::os::unix::fs::PermissionsExt;

    let library = repository();
    write(library.path(), "lib.txt", "one\n");
    commit(library.path(), "one");

    let dir = repository();
    let root = dir.path();
    let url = library.path().to_str().unwrap();
    git(
        root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            url,
            "m",
        ],
    );
    let added = commit(root, "add the module");
    let module = root.join("m");
    for (key, value) in [("user.name", "Test"), ("user.email", "test@example.org")] {
        git(&module, &["config", key, value]);
    }
    git(&module, &["config", "commit.gpgsign", "false"]);
    write(&module, "lib.txt", "two\n");
    commit(&module, "two");
    let moved = commit(root, "move the module");

    let tools = tempfile::tempdir().unwrap();
    let marker = tools.path().join("ran");
    let script = tools.path().join("diff.sh");
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    git(root, &["config", "diff.submodule", "diff"]);
    git(
        &module,
        &["config", "diff.external", script.to_str().unwrap()],
    );

    let (compared, changed) = files(root, &moved, Some(&added));
    let entry = &changed.entries[0];
    assert_eq!(Project.commit_sides(root, &compared, entry).unwrap(), None);
    let patch = Project.commit_patch(root, &compared, entry).unwrap();
    assert!(patch.contains("+Subproject commit"), "{patch}");
    assert!(!marker.exists(), "the commit ran the submodule's program");

    git(&module, &["checkout", "-q", "HEAD~1"]);
    let status = Project.status(root).unwrap();
    let entry = status
        .entries
        .iter()
        .find(|e| e.group == Group::Unstaged)
        .unwrap();
    let patch = Project.patch(root, entry).unwrap();
    assert!(patch.contains("+Subproject commit"), "{patch}");
    assert_eq!(Project.sides(root, entry).unwrap(), None);
    assert!(!marker.exists(), "the change ran the submodule's program");
}
