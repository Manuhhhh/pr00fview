//! Preparing and creating a pull request, against faked Git and provider.
use pr00fview_core::domain::feedback::{Checks, Discussion};
use pr00fview_core::{
    application::pull_request::{Request, SubmitError, Submitted, prepare, submit},
    ports::{
        git::{
            Block, Commit, CommitFiles, Compared, Entry, GitRead, GitWrite, History, Proposal,
            Query, Revision, Sides, Status, Upstream, WriteError,
        },
        pull_request::{
            Listing, NewPull, PrError, PrFilter, PrState, PullRequest, PullRequests, Repository,
        },
    },
};
use std::{io, path::Path, sync::Mutex};

#[derive(Default)]
struct Fake {
    branch: &'static str,
    /// Where the remote's branches are.
    remote_head: Mutex<Option<String>>,
    /// The open pull request the provider has.
    open: Mutex<Option<PullRequest>>,
    /// The next creation loses its answer; `true` when the provider did create it.
    lose: Mutex<Option<bool>>,
    refuse_push: bool,
    calls: Mutex<Vec<String>>,
}

impl Fake {
    fn new(branch: &'static str) -> Self {
        Self {
            branch,
            ..Self::default()
        }
    }

    fn log(&self, call: impl Into<String>) {
        self.calls.lock().unwrap().push(call.into());
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }
}

fn pull(number: u64, head: &str) -> PullRequest {
    PullRequest {
        number,
        title: "A title".into(),
        head: head.into(),
        base: "main".into(),
        state: PrState::Open,
        url: format!("https://github.com/o/r/pull/{number}"),
        ..PullRequest::default()
    }
}

impl GitRead for Fake {
    fn status(&self, _: &Path) -> io::Result<Status> {
        Ok(Status {
            branch: Some(self.branch.into()),
            revision: Revision {
                head: Some("tip".into()),
                ..Revision::default()
            },
            upstream: Some(Upstream {
                remote: "origin".into(),
                branch: self.branch.into(),
                ahead: None,
                web: None,
            }),
            ..Status::default()
        })
    }
    fn patch(&self, _: &Path, _: &Entry) -> io::Result<String> {
        Ok(String::new())
    }
    fn sides(&self, _: &Path, _: &Entry) -> io::Result<Option<Sides>> {
        Ok(None)
    }
    fn history(&self, _: &Path, _: &Query) -> io::Result<History> {
        Ok(History::default())
    }
    fn show(&self, _: &Path, _: &str) -> io::Result<Commit> {
        Ok(Commit::default())
    }
    fn commit_files(&self, _: &Path, compared: &Compared) -> io::Result<CommitFiles> {
        self.log(format!("files {} {:?}", compared.sha, compared.parent));
        Ok(CommitFiles::default())
    }
    fn commit_patch(&self, _: &Path, _: &Compared, _: &Entry) -> io::Result<String> {
        Ok(String::new())
    }
    fn commit_sides(&self, _: &Path, _: &Compared, _: &Entry) -> io::Result<Option<Sides>> {
        Ok(None)
    }
    fn proposal(&self, _: &Path, base: &str, head: &str, _: usize) -> io::Result<Option<Proposal>> {
        self.log(format!("proposal {base} {head}"));
        Ok(Some(Proposal {
            head: Commit {
                sha: head.into(),
                ..Commit::default()
            },
            merge_base: "fork".into(),
            base_sha: "base".into(),
            commits: vec![Commit::default()],
            more: false,
        }))
    }
}

impl GitWrite for Fake {
    fn stage(&self, _: &Path, _: &Status, _: &[Entry]) -> Result<(), WriteError> {
        unreachable!()
    }
    fn unstage(&self, _: &Path, _: &Status, _: &[Entry]) -> Result<(), WriteError> {
        unreachable!()
    }
    fn stage_block(&self, _: &Path, _: &Status, _: &Entry, _: &Block) -> Result<(), WriteError> {
        unreachable!()
    }

    fn unstage_block(&self, _: &Path, _: &Status, _: &Entry, _: &Block) -> Result<(), WriteError> {
        unreachable!()
    }

    fn commit(&self, _: &Path, _: &Status, _: &str) -> Result<String, WriteError> {
        unreachable!()
    }
    fn publish(&self, _: &Path, _: &Status) -> Result<(), WriteError> {
        if self.refuse_push {
            return Err(WriteError::Rejected("moved".into()));
        }
        self.log("push");
        *self.remote_head.lock().unwrap() = Some("tip".into());
        Ok(())
    }
    fn create_branch(&self, _: &Path, _: &Status, _: &str) -> Result<(), WriteError> {
        unreachable!()
    }
    fn fetch(&self, _: &Path, _: &str, _: &str) -> Result<(), WriteError> {
        unreachable!()
    }
    fn remote_head(&self, _: &Path, _: &str, branch: &str) -> Result<Option<String>, WriteError> {
        Ok(match branch {
            "main" => Some("base".into()),
            _ => self.remote_head.lock().unwrap().clone(),
        })
    }
}

impl PullRequests for Fake {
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
        unreachable!()
    }
    fn find_open(
        &self,
        _: &Path,
        _: &Repository,
        head: &str,
        base: &str,
    ) -> Result<Option<PullRequest>, PrError> {
        self.log(format!("find {head} {base}"));
        Ok(self.open.lock().unwrap().clone())
    }
    fn create(&self, _: &Path, _: &Repository, new: &NewPull) -> Result<PullRequest, PrError> {
        self.log(format!("create {} {} {}", new.head, new.base, new.title));
        let made = pull(7, &new.head);
        if let Some(created) = self.lose.lock().unwrap().take() {
            *self.open.lock().unwrap() = created.then_some(made);
            return Err(PrError::Failed("connection reset".into()));
        }
        *self.open.lock().unwrap() = Some(made.clone());
        Ok(made)
    }

    fn checks(&self, _: &Path, _: &Repository, _: u64) -> Result<Checks, PrError> {
        unreachable!()
    }

    fn discussion(&self, _: &Path, _: &Repository, _: u64) -> Result<Discussion, PrError> {
        unreachable!()
    }
}

fn root() -> &'static Path {
    Path::new("w")
}

fn request() -> Request {
    Request {
        title: "A title".into(),
        body: String::new(),
        draft: false,
    }
}

#[test]
fn the_preview_compares_the_branch_with_the_default_branch_of_the_remote() {
    let fake = Fake::new("feat");
    let preview = prepare(&fake, &fake, &fake, root(), None).unwrap();
    assert_eq!(
        (preview.head.as_str(), preview.base.as_str()),
        ("feat", "main")
    );
    assert!(preview.needs_push && !preview.stale && !preview.same_branch());
    assert_eq!(
        fake.calls(),
        [
            "proposal refs/remotes/origin/main tip",
            "files tip Some(\"fork\")",
            "find feat main",
        ]
    );
}

#[test]
fn a_branch_is_published_before_the_request_is_created() {
    let fake = Fake::new("feat");
    let preview = prepare(&fake, &fake, &fake, root(), None).unwrap();
    fake.calls();

    let done = submit(&fake, &fake, root(), &preview, &request()).unwrap();

    assert_eq!(done, Submitted::Created(pull(7, "feat")));
    assert_eq!(
        fake.calls(),
        ["push", "find feat main", "create feat main A title"]
    );
}

#[test]
fn an_open_request_gets_the_pending_commits_and_no_twin() {
    let fake = Fake::new("feat");
    *fake.open.lock().unwrap() = Some(pull(3, "feat"));
    let preview = prepare(&fake, &fake, &fake, root(), None).unwrap();
    assert_eq!(preview.existing, Some(pull(3, "feat")));
    fake.calls();

    let done = submit(&fake, &fake, root(), &preview, &request()).unwrap();

    assert_eq!(done, Submitted::Existing(pull(3, "feat")));
    assert_eq!(fake.calls(), ["push", "find feat main"]);
}

#[test]
fn a_lost_answer_is_looked_up_and_a_failed_creation_is_retried_without_pushing() {
    let fake = Fake::new("feat");
    let preview = prepare(&fake, &fake, &fake, root(), None).unwrap();

    *fake.lose.lock().unwrap() = Some(true);
    let done = submit(&fake, &fake, root(), &preview, &request()).unwrap();
    assert_eq!(done, Submitted::Created(pull(7, "feat")));

    *fake.open.lock().unwrap() = None;
    *fake.lose.lock().unwrap() = Some(false);
    fake.calls();
    let failed = submit(&fake, &fake, root(), &preview, &request());
    assert_eq!(
        failed,
        Err(SubmitError::Provider(PrError::Failed(
            "connection reset".into()
        )))
    );
    submit(&fake, &fake, root(), &preview, &request()).unwrap();
    assert_eq!(
        fake.calls(),
        [
            "find feat main",
            "create feat main A title",
            "find feat main",
            "find feat main",
            "create feat main A title",
        ]
    );
}

#[test]
fn a_refused_push_the_same_branch_or_no_title_create_nothing() {
    let mut fake = Fake::new("feat");
    fake.refuse_push = true;
    let preview = prepare(&fake, &fake, &fake, root(), None).unwrap();
    fake.calls();
    let failed = submit(&fake, &fake, root(), &preview, &request());
    assert_eq!(
        failed,
        Err(SubmitError::Publish(WriteError::Rejected("moved".into())))
    );
    let blank = Request {
        title: "  ".into(),
        ..request()
    };
    let failed = submit(&fake, &fake, root(), &preview, &blank);
    assert_eq!(failed, Err(SubmitError::NoTitle));

    let main = Fake::new("main");
    let preview = prepare(&main, &main, &main, root(), None).unwrap();
    assert!(preview.same_branch());
    main.calls();
    let failed = submit(&main, &main, root(), &preview, &request());
    assert_eq!(failed, Err(SubmitError::SameBranch));
    assert!(fake.calls().is_empty() && main.calls().is_empty());
}

#[test]
fn nothing_is_published_when_the_remote_points_elsewhere_than_previewed() {
    let fake = Fake::new("feat");
    let mut preview = prepare(&fake, &fake, &fake, root(), None).unwrap();
    preview.repository.slug = "o/before".into();
    fake.calls();

    let failed = submit(&fake, &fake, root(), &preview, &request());

    assert_eq!(failed, Err(SubmitError::Publish(WriteError::Changed)));
    assert!(fake.calls().is_empty());
}
