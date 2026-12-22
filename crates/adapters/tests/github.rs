//! Pull requests through the GitHub CLI, against a fake `gh`. Nothing here uses a network.
#![cfg(unix)]
use pr00fview_core::ports::pull_request::{
    NewPull, PrError, PrFilter, PrState, PullRequests, Repository,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use verify_core::github::GitHub;

fn git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(root)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "{args:?}");
}

struct Fixture {
    dir: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new(url: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        git(dir.path(), &["init", "-q", "-b", "feat", "work"]);
        git(&root, &["remote", "add", "origin", url]);
        Self { dir, root }
    }

    /// A `gh` that records its arguments and input and then runs `body`.
    fn gh(&self, body: &str) -> GitHub {
        let dir = self.dir.path().display().to_string();
        let script = self.dir.path().join("gh.sh");
        let text = format!(
            "printf '%s\\n' \"$@\" >>'{dir}/args'\n\
             cat >>'{dir}/input'\n\
             env | grep '^GH_PROMPT_DISABLED=' >>'{dir}/env'\n\
             {body}\n"
        );
        fs::write(&script, text).unwrap();
        GitHub::with_command(["/bin/sh".into(), script.into_os_string()])
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }

    fn args(&self) -> Vec<String> {
        let args = self.read("args").lines().map(str::to_owned).collect();
        let _ = fs::remove_file(self.dir.path().join("args"));
        args
    }
}

fn repository() -> Repository {
    Repository {
        remote: "origin".into(),
        slug: "o/r".into(),
    }
}

fn item(number: u64, state: &str, draft: bool, cross: bool) -> String {
    format!(
        r#"{{"number":{number},"title":"T{number}","headRefName":"feat","baseRefName":"main",
        "headRefOid":"aaa","baseRefOid":"bbb","author":{{"login":"ann"}},"state":"{state}",
        "isDraft":{draft},"isCrossRepository":{cross},"updatedAt":"2026-01-02T03:04:05Z",
        "url":"https://github.com/o/r/pull/{number}"}}"#
    )
}

fn answer(items: &[String]) -> String {
    format!("echo '[{}]'", items.join(","))
}

#[test]
fn the_repository_is_the_one_the_branch_publishes_to() {
    let f = Fixture::new("git@github.com:o/r.git");
    let gh = f.gh("exit 1");
    assert_eq!(gh.repository(&f.root), Ok(repository()));
    assert!(f.args().is_empty());

    for url in ["https://gitlab.com/o/r.git", "/tmp/bare.git"] {
        let f = Fixture::new(url);
        assert_eq!(
            f.gh("exit 1").repository(&f.root),
            Err(PrError::Unsupported)
        );
    }
    // Fetching from one repository and pushing to another is a fork.
    git(
        &f.root,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "git@github.com:me/r.git",
        ],
    );
    assert_eq!(gh.repository(&f.root), Err(PrError::Unsupported));
}

#[test]
fn requests_are_listed_by_state_a_page_at_a_time() {
    let f = Fixture::new("git@github.com:o/r.git");
    let gh = f.gh(&answer(&[
        item(3, "OPEN", false, false),
        item(2, "OPEN", true, false),
        item(1, "OPEN", false, false),
    ]));
    let listing = gh.list(&f.root, &repository(), PrFilter::Open, 2).unwrap();
    assert!(listing.more);
    let first = &listing.pulls[0];
    let numbers: Vec<u64> = listing.pulls.iter().map(|p| p.number).collect();
    assert_eq!(numbers, [3, 1], "drafts have their own list");
    assert_eq!(
        (first.number, first.state, first.author.as_str()),
        (3, PrState::Open, "ann")
    );
    assert_eq!(first.updated, "2026-01-02 03:04 UTC");
    assert_eq!(first.head_sha.as_deref(), Some("aaa"));
    let args = f.args();
    for wanted in [
        "pr",
        "list",
        "--repo=github.com/o/r",
        "--state=open",
        "--limit=3",
    ] {
        assert!(args.iter().any(|a| a == wanted), "{wanted} in {args:?}");
    }
    assert_eq!(f.read("env").trim(), "GH_PROMPT_DISABLED=1");

    let gh = f.gh(&answer(&[
        item(2, "MERGED", false, false),
        item(1, "CLOSED", false, false),
    ]));
    let closed = gh
        .list(&f.root, &repository(), PrFilter::Closed, 30)
        .unwrap();
    assert_eq!(closed.pulls.len(), 1);
    assert_eq!(closed.pulls[0].state, PrState::Closed);
    assert!(!closed.more);
}

#[test]
fn an_open_request_is_found_only_within_the_repository() {
    let f = Fixture::new("git@github.com:o/r.git");
    let gh = f.gh(&answer(&[
        item(9, "OPEN", false, true),
        item(4, "OPEN", true, false),
    ]));
    let found = gh.find_open(&f.root, &repository(), "feat", "main");
    assert_eq!(found.unwrap().unwrap().number, 4);
    let args = f.args();
    assert!(args.iter().any(|a| a == "--head=feat"), "{args:?}");
    assert!(args.iter().any(|a| a == "--base=main"), "{args:?}");
}

#[test]
fn titles_and_bodies_are_never_read_as_options() {
    let f = Fixture::new("git@github.com:o/r.git");
    let gh = f.gh("echo https://github.com/o/r/pull/12");
    let new = NewPull {
        base: "main".into(),
        head: "feat".into(),
        title: "--web".into(),
        body: "-F /etc/passwd\nsecond line\n".into(),
        draft: true,
    };
    let made = gh.create(&f.root, &repository(), &new).unwrap();
    assert_eq!(
        (made.number, made.url.as_str(), made.state),
        (12, "https://github.com/o/r/pull/12", PrState::Draft)
    );
    assert_eq!(
        f.args(),
        [
            "pr",
            "create",
            "--repo=github.com/o/r",
            "--base=main",
            "--head=feat",
            "--title=--web",
            "--body-file=-",
            "--draft",
        ]
    );
    assert_eq!(f.read("input"), new.body);

    // GitHub answers with its own casing of the name.
    let gh = f.gh("echo https://github.com/O/R/pull/13");
    let made = gh.create(&f.root, &repository(), &new).unwrap();
    assert_eq!(made.number, 13);
}

#[test]
fn the_default_branch_is_asked_to_the_provider() {
    let f = Fixture::new("git@github.com:o/r.git");
    let gh = f.gh(r#"echo '{"defaultBranchRef":{"name":"trunk"}}'"#);
    assert_eq!(
        gh.default_branch(&f.root, &repository()),
        Ok("trunk".into())
    );
    assert_eq!(f.args()[..3], ["repo", "view", "github.com/o/r"]);
}

#[test]
fn a_missing_signed_out_or_silent_gh_is_told_apart() {
    let f = Fixture::new("git@github.com:o/r.git");
    let missing = GitHub::with_command([f.dir.path().join("no-gh").into_os_string()]);
    let ask = |gh: &GitHub| gh.default_branch(&f.root, &repository());
    assert_eq!(ask(&missing), Err(PrError::NotInstalled));
    for body in [
        "echo 'To get started with GitHub CLI, please run:  gh auth login' >&2; exit 4",
        "echo 'HTTP 401: Bad credentials' >&2; exit 1",
    ] {
        assert_eq!(ask(&f.gh(body)), Err(PrError::SignedOut), "{body}");
    }
    assert_eq!(
        ask(&f.gh("echo 'error connecting to api.github.com' >&2; exit 1")),
        Err(PrError::Failed("error connecting to api.github.com".into()))
    );
    let silent = f.gh("sleep 30").limit(Duration::from_millis(200));
    let start = std::time::Instant::now();
    assert_eq!(ask(&silent), Err(PrError::TimedOut));
    assert!(start.elapsed() < Duration::from_secs(10));
}
