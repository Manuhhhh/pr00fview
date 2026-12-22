//! Publishing a branch, against a disposable remote on the same disk.
use pr00fview_core::ports::git::{GitRead, GitWrite, Status, Upstream, WriteError};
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

fn configure(root: &Path) {
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.org"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/hooks"),
        ("push.gpgSign", "false"),
    ] {
        git(root, &["config", key, value]);
    }
}

fn commit(root: &Path, text: &str) -> String {
    fs::write(root.join("a.txt"), text).unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", text]);
    git(root, &["rev-parse", "HEAD"])
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    remote: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let (root, remote) = (dir.path().join("work"), dir.path().join("remote.git"));
    git(dir.path(), &["init", "-q", "--bare", "remote.git"]);
    git(dir.path(), &["init", "-q", "-b", "main", "work"]);
    configure(&root);
    git(
        &root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    Fixture {
        _dir: dir,
        root,
        remote,
    }
}

fn status(root: &Path) -> Status {
    Project.status(root).unwrap()
}

fn upstream(root: &Path) -> Upstream {
    status(root).upstream.unwrap()
}

#[test]
fn a_branch_is_published_and_then_has_nothing_pending() {
    let f = fixture();
    let first = commit(&f.root, "one");
    let before = upstream(&f.root);
    assert_eq!(
        (before.remote.as_str(), before.branch.as_str(), before.ahead),
        ("origin", "main", None)
    );

    assert_eq!(Project.publish(&f.root, &status(&f.root)), Ok(()));

    assert_eq!(git(&f.remote, &["rev-parse", "main"]), first);
    assert_eq!(upstream(&f.root).ahead, Some(0));
    assert_eq!(git(&f.root, &["config", "branch.main.remote"]), "origin");
    commit(&f.root, "two");
    assert_eq!(upstream(&f.root).ahead, Some(1));
}

#[test]
fn a_remote_that_moved_ahead_is_never_overwritten() {
    let f = fixture();
    commit(&f.root, "one");
    Project.publish(&f.root, &status(&f.root)).unwrap();
    let other = f.root.with_file_name("other");
    git(
        f.root.parent().unwrap(),
        &["clone", "-q", "-b", "main", "remote.git", "other"],
    );
    configure(&other);
    let theirs = commit(&other, "theirs");
    git(&other, &["push", "-q", "origin", "main"]);
    // A configured refspec that would force is not used.
    git(&f.root, &["config", "remote.origin.push", "+main:main"]);
    let mine = commit(&f.root, "mine");

    let refused = Project.publish(&f.root, &status(&f.root));

    assert!(
        matches!(refused, Err(WriteError::Rejected(_))),
        "{refused:?}"
    );
    assert_eq!(git(&f.remote, &["rev-parse", "main"]), theirs);
    assert_eq!(git(&f.root, &["rev-parse", "HEAD"]), mine);
}

#[test]
fn an_unreachable_remote_keeps_the_commit_and_the_retry_repeats_only_the_push() {
    let f = fixture();
    let first = commit(&f.root, "one");
    let away = f.remote.with_file_name("away.git");
    fs::rename(&f.remote, &away).unwrap();

    let lost = Project.publish(&f.root, &status(&f.root));
    assert!(matches!(lost, Err(WriteError::Unconfirmed(_))), "{lost:?}");

    fs::rename(&away, &f.remote).unwrap();
    assert_eq!(Project.publish(&f.root, &status(&f.root)), Ok(()));
    assert_eq!(git(&f.remote, &["rev-parse", "main"]), first);
    assert_eq!(git(&f.root, &["rev-list", "--count", "HEAD"]), "1");
}

#[test]
fn only_the_shown_commit_goes_to_the_shown_place() {
    let f = fixture();
    commit(&f.root, "one");
    let seen = status(&f.root);
    commit(&f.root, "unseen");
    assert_eq!(Project.publish(&f.root, &seen), Err(WriteError::Changed));
    let seen = status(&f.root);
    git(&f.root, &["remote", "add", "elsewhere", "/nowhere"]);
    git(&f.root, &["config", "remote.pushDefault", "elsewhere"]);
    assert_eq!(Project.publish(&f.root, &seen), Err(WriteError::Changed));
    assert_eq!(git(&f.remote, &["for-each-ref"]), "");

    git(&f.root, &["remote", "remove", "elsewhere"]);
    git(&f.root, &["remote", "remove", "origin"]);
    assert_eq!(status(&f.root).upstream, None);
    assert_eq!(
        Project.publish(&f.root, &status(&f.root)),
        Err(WriteError::NoRemote)
    );
}

#[test]
fn a_remote_with_a_second_push_address_is_not_published_from_here() {
    let f = fixture();
    commit(&f.root, "one");
    git(
        f.root.parent().unwrap(),
        &["init", "-q", "--bare", "second.git"],
    );
    let second = f.root.with_file_name("second.git");
    for url in [&f.remote, &second] {
        let url = url.to_str().unwrap();
        git(&f.root, &["config", "--add", "remote.origin.pushurl", url]);
    }

    let done = Project.publish(&f.root, &status(&f.root));

    assert_eq!(done, Err(WriteError::SeveralAddresses));
    assert_eq!(git(&f.remote, &["for-each-ref"]), "");
    assert_eq!(git(&second, &["for-each-ref"]), "");
}

#[test]
fn a_published_branch_outside_the_fetch_refspec_is_not_shown_as_local_only() {
    let f = fixture();
    commit(&f.root, "one");
    Project.publish(&f.root, &status(&f.root)).unwrap();
    let only_main = "+refs/heads/main:refs/remotes/origin/main";
    git(&f.root, &["config", "remote.origin.fetch", only_main]);
    git(&f.root, &["switch", "-qc", "feature"]);
    commit(&f.root, "feat");

    assert_eq!(Project.publish(&f.root, &status(&f.root)), Ok(()));

    assert_eq!(upstream(&f.root).ahead, Some(0));
    assert_eq!(git(&f.root, &["config", "branch.feature.remote"]), "origin");
}

#[test]
fn a_push_remote_that_does_not_exist_does_not_fall_back_to_origin() {
    let f = fixture();
    commit(&f.root, "one");
    git(&f.root, &["config", "branch.main.pushRemote", "no_push"]);

    let done = Project.publish(&f.root, &status(&f.root));

    assert_eq!(done, Err(WriteError::NoRemote));
    assert_eq!(git(&f.remote, &["for-each-ref"]), "");
}
