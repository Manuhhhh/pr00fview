//! What a branch proposes, new branches and reaching the remote, against a local bare one.
use pr00fview_core::domain::feedback::{Checks, Discussion};
use pr00fview_core::{
    application::pull_request::{Request, Submitted, prepare, submit},
    ports::{
        git::{Compared, GitRead, GitWrite, Status, WriteError},
        pull_request::{
            Listing, NewPull, PrError, PrFilter, PullRequest, PullRequests, Repository,
        },
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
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

fn commit(root: &Path, file: &str) -> String {
    fs::write(root.join(file), file).unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", file]);
    git(root, &["rev-parse", "HEAD"])
}

struct Fixture {
    dir: tempfile::TempDir,
    root: PathBuf,
    remote: PathBuf,
    /// The published commit of `main`.
    base: String,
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
    let base = commit(&root, "base");
    git(&root, &["push", "-q", "origin", "main"]);
    Fixture {
        dir,
        root,
        remote,
        base,
    }
}

fn status(root: &Path) -> Status {
    Project.status(root).unwrap()
}

/// Another clone moves `branch` of the remote on.
fn elsewhere(f: &Fixture, branch: &str, file: &str) -> String {
    let other = f.dir.path().join(file);
    git(
        f.dir.path(),
        &["clone", "-q", "-b", branch, "remote.git", file],
    );
    configure(&other);
    let sha = commit(&other, file);
    git(&other, &["push", "-q", "origin", branch]);
    sha
}

#[test]
fn a_branch_is_created_at_the_shown_commit_without_moving_any_other() {
    let f = fixture();
    let local = commit(&f.root, "on-main");
    fs::write(f.root.join("base"), "draft").unwrap();
    let seen = status(&f.root);

    assert_eq!(Project.create_branch(&f.root, &seen, "feat/x"), Ok(()));

    assert_eq!(git(&f.root, &["branch", "--show-current"]), "feat/x");
    assert_eq!(git(&f.root, &["rev-parse", "HEAD"]), local);
    assert_eq!(git(&f.root, &["rev-parse", "main"]), local);
    assert_eq!(fs::read_to_string(f.root.join("base")).unwrap(), "draft");

    let seen = status(&f.root);
    for name in ["main", "-f", "a..b", "@{-1}", ""] {
        let refused = Project.create_branch(&f.root, &seen, name);
        assert!(matches!(refused, Err(WriteError::Git(_))), "{name}");
    }
    commit(&f.root, "moved");
    let stale = Project.create_branch(&f.root, &seen, "other");
    assert_eq!(stale, Err(WriteError::Changed));
}

#[test]
fn a_proposal_holds_every_commit_since_the_common_base() {
    let f = fixture();
    git(&f.root, &["switch", "-qc", "feat"]);
    commit(&f.root, "one");
    let tip = commit(&f.root, "two");
    let moved = elsewhere(&f, "main", "theirs");

    assert_eq!(
        Project.remote_head(&f.root, "origin", "main"),
        Ok(Some(moved.clone()))
    );
    assert_eq!(Project.remote_head(&f.root, "origin", "feat"), Ok(None));
    assert_eq!(Project.fetch(&f.root, "origin", "main"), Ok(()));
    assert_eq!(git(&f.root, &["rev-parse", "origin/main"]), moved);

    let proposal = Project
        .proposal(&f.root, "refs/remotes/origin/main", &tip, 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        (proposal.merge_base.as_str(), proposal.base_sha),
        (&*f.base, moved)
    );
    assert_eq!(proposal.head.sha, tip);
    assert_eq!(proposal.commits.len(), 1);
    assert_eq!(proposal.commits[0].subject, "two");
    assert!(proposal.more);
    let compared = Compared {
        sha: tip.clone(),
        parent: Some(proposal.merge_base),
    };
    let files = Project.commit_files(&f.root, &compared).unwrap();
    let paths: Vec<_> = files.entries.iter().map(|e| e.path.clone()).collect();
    assert_eq!(paths, [PathBuf::from("one"), PathBuf::from("two")]);

    for missing in ["refs/remotes/origin/gone", "--all"] {
        let none = Project.proposal(&f.root, missing, &tip, 10).unwrap();
        assert_eq!(none, None, "{missing}");
    }
}

/// A provider that keeps what it is asked to create.
#[derive(Default)]
struct Provider(Mutex<Option<PullRequest>>);

impl PullRequests for Provider {
    fn repository(&self, _: &Path) -> Result<Repository, PrError> {
        Ok(Repository {
            remote: "origin".into(),
            slug: "o/r".into(),
        })
    }
    fn default_branch(&self, _: &Path, _: &Repository) -> Result<String, PrError> {
        Ok("main".into())
    }
    fn list(&self, _: &Path, _: &Repository, _: PrFilter, _: usize) -> Result<Listing, PrError> {
        Ok(Listing::default())
    }
    fn find_open(
        &self,
        _: &Path,
        _: &Repository,
        _: &str,
        _: &str,
    ) -> Result<Option<PullRequest>, PrError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn create(&self, _: &Path, _: &Repository, new: &NewPull) -> Result<PullRequest, PrError> {
        let made = PullRequest {
            number: 1,
            head: new.head.clone(),
            ..PullRequest::default()
        };
        *self.0.lock().unwrap() = Some(made.clone());
        Ok(made)
    }

    fn checks(&self, _: &Path, _: &Repository, _: u64) -> Result<Checks, PrError> {
        unreachable!()
    }

    fn discussion(&self, _: &Path, _: &Repository, _: u64) -> Result<Discussion, PrError> {
        unreachable!()
    }
}

#[test]
fn submitting_publishes_the_branch_and_never_overwrites_it() {
    let f = fixture();
    git(&f.root, &["switch", "-qc", "feat"]);
    let tip = commit(&f.root, "one");
    let provider = Provider::default();
    let preview = prepare(&Project, &Project, &provider, &f.root, None).unwrap();
    assert!(preview.needs_push && !preview.stale);
    let request = Request {
        title: "one".into(),
        ..Request::default()
    };

    let done = submit(&Project, &provider, &f.root, &preview, &request).unwrap();

    assert!(matches!(done, Submitted::Created(_)));
    assert_eq!(git(&f.remote, &["rev-parse", "feat"]), tip);

    let theirs = elsewhere(&f, "feat", "theirs");
    commit(&f.root, "mine");
    let preview = prepare(&Project, &Project, &provider, &f.root, None).unwrap();
    let refused = submit(&Project, &provider, &f.root, &preview, &request);
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(git(&f.remote, &["rev-parse", "feat"]), theirs);
}

#[test]
fn nothing_is_published_for_a_target_the_remote_does_not_have() {
    let f = fixture();
    // Deleted in the remote, still noted here.
    git(&f.root, &["push", "-q", "origin", "main:gone"]);
    git(&f.remote, &["branch", "-qD", "gone"]);
    git(
        &f.root,
        &["update-ref", "refs/remotes/origin/gone", &f.base],
    );
    commit(&f.root, "local");
    let provider = Provider::default();
    let request = Request {
        title: "one".into(),
        ..Request::default()
    };

    for base in ["HEAD", "main~0", "gone"] {
        let preview = prepare(&Project, &Project, &provider, &f.root, Some(base)).unwrap();
        let refused = submit(&Project, &provider, &f.root, &preview, &request);
        assert!(refused.is_err(), "{base}: {refused:?}");
        assert_eq!(git(&f.remote, &["rev-parse", "main"]), f.base, "{base}");
    }
}
