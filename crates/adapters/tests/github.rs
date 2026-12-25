//! Pull requests through the GitHub CLI, against a fake `gh`. Nothing here uses a network.
#![cfg(unix)]
use pr00fview_core::{
    domain::feedback::{CheckState, Decision},
    ports::pull_request::{NewPull, PrError, PrFilter, PrState, PullRequests, Repository},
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

fn run_check(name: &str, status: &str, conclusion: &str) -> String {
    format!(
        r#"{{"__typename":"CheckRun","workflowName":"CI","name":"{name}","status":"{status}",
        "conclusion":"{conclusion}","detailsUrl":"https://github.com/o/r/runs/1"}}"#
    )
}

#[test]
fn checks_are_those_of_the_last_commit_with_their_states() {
    let f = Fixture::new("git@github.com:o/r.git");
    let checks = [
        run_check("lint", "COMPLETED", "SUCCESS"),
        run_check("test", "COMPLETED", "FAILURE"),
        run_check("build", "IN_PROGRESS", ""),
        run_check("docs", "COMPLETED", "SKIPPED"),
        run_check("old", "COMPLETED", "CANCELLED"),
        r#"{"__typename":"StatusContext","context":"deploy","state":"PENDING",
            "targetUrl":"file:///etc"}"#
            .into(),
    ]
    .join(",");
    let gh = f.gh(&format!(
        r#"echo '{{"headRefOid":"abc","statusCheckRollup":[{checks}]}}'"#
    ));
    let read = gh.checks(&f.root, &repository(), 7).unwrap();
    assert_eq!(read.commit, "abc");
    let states: Vec<_> = read
        .checks
        .iter()
        .map(|c| (c.name.as_str(), c.state))
        .collect();
    use CheckState::*;
    assert_eq!(
        states,
        [
            ("CI / lint", Passed),
            ("CI / test", Failed),
            ("CI / build", Running),
            ("CI / docs", Skipped),
            ("CI / old", Cancelled),
            ("deploy", Running),
        ]
    );
    assert_eq!((read.count(Failed), read.count(Running)), (1, 2));
    // Only a web page is ever opened.
    assert_eq!(read.checks[5].url, None);
    assert_eq!(
        f.args(),
        [
            "pr",
            "view",
            "7",
            "--repo=github.com/o/r",
            "--json=headRefOid,statusCheckRollup"
        ]
    );
}

#[test]
fn a_check_answer_that_is_not_understood_is_never_read_as_no_failures() {
    let f = Fixture::new("git@github.com:o/r.git");
    for answer in [
        "nonsense".to_owned(),
        r#"{"headRefOid":"abc"}"#.into(),
        r#"{"statusCheckRollup":[]}"#.into(),
        format!(
            r#"{{"headRefOid":"abc","statusCheckRollup":[{}]}}"#,
            run_check("test", "COMPLETED", "SOMETHING_NEW")
        ),
    ] {
        let gh = f.gh(&format!("cat <<'END'\n{answer}\nEND"));
        let read = gh.checks(&f.root, &repository(), 7);
        assert!(matches!(read, Err(PrError::Failed(_))), "{answer}");
    }
}

fn page(threads: &str, next: &str) -> String {
    let more = !next.is_empty();
    format!(
        r#"{{"data":{{"repository":{{"pullRequest":{{"headRefOid":"abc",
        "reviewThreads":{{"pageInfo":{{"hasNextPage":{more},"endCursor":"{next}"}},
        "nodes":[{threads}]}},
        "reviews":{{"pageInfo":{{"hasPreviousPage":false}},"nodes":[
        {{"id":"r1","author":{{"login":"bo"}},"state":"CHANGES_REQUESTED","body":"no",
          "commit":{{"oid":"abc"}}}},
        {{"id":"r2","author":{{"login":"bo"}},"state":"COMMENTED","body":"","commit":null}},
        {{"id":"r3","author":{{"login":"me"}},"state":"PENDING","body":"draft","commit":null}}
        ]}}}}}}}}}}"#
    )
}

fn thread(id: &str, resolved: bool) -> String {
    format!(
        r#"{{"id":"{id}","isResolved":{resolved},"isOutdated":false,"path":"a.rs","line":4,
        "originalLine":3,"diffSide":"RIGHT","comments":{{"pageInfo":{{"hasNextPage":false}},
        "nodes":[{{"author":null,"body":"why?","originalCommit":{{"oid":"old"}}}}]}}}}"#
    )
}

#[test]
fn open_threads_of_every_page_and_reviews_that_say_something_are_listed() {
    let f = Fixture::new("git@github.com:o/r.git");
    let first = page(&[thread("t1", false), thread("t2", true)].join(","), "c1");
    let second = page(&thread("t3", false), "");
    let gh = f.gh(&format!(
        "case \"$*\" in *after=c1*) cat <<'END'\n{second}\nEND\n;; *) cat <<'END'\n{first}\nEND\n;; esac"
    ));
    let read = gh.discussion(&f.root, &repository(), 7).unwrap();
    let ids: Vec<_> = read.threads.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["t1", "t3"]);
    assert!(!read.more);
    let open = &read.threads[0];
    assert_eq!(
        (open.line, open.written, open.old_side),
        (Some(4), Some(3), false)
    );
    assert_eq!(open.commit, "old");
    assert_eq!(open.comments[0].author, "ghost");
    assert_eq!(read.reviews.len(), 1);
    assert_eq!(read.reviews[0].decision, Decision::ChangesRequested);
    let args = f.args();
    assert!(
        args.starts_with(&["api".into(), "graphql".into()]),
        "{args:?}"
    );
    for arg in ["--hostname", "github.com", "owner=o", "name=r", "number=7"] {
        assert!(args.iter().any(|a| a == arg), "{arg} in {args:?}");
    }
}

#[test]
fn a_discussion_that_does_not_end_says_there_is_more() {
    let f = Fixture::new("git@github.com:o/r.git");
    let page = page(&thread("t", false), "again");
    let gh = f.gh(&format!("cat <<'END'\n{page}\nEND"));
    let read = gh.discussion(&f.root, &repository(), 7).unwrap();
    assert!(read.more);
    let gh = f.gh(r#"echo '{"data":{"repository":null}}'"#);
    let read = gh.discussion(&f.root, &repository(), 7);
    assert!(matches!(read, Err(PrError::Failed(_))));
}

#[test]
fn a_discussion_says_where_the_open_folder_is_in_the_repository() {
    let f = Fixture::new("git@github.com:o/r.git");
    let page = page(&thread("t", false), "");
    let gh = f.gh(&format!("cat <<'END'\n{page}\nEND"));
    let read = gh.discussion(&f.root, &repository(), 7).unwrap();
    assert_eq!(read.folder, "");
    let web = f.root.join("web");
    fs::create_dir(&web).unwrap();
    let read = gh.discussion(&web, &repository(), 7).unwrap();
    assert_eq!(read.folder, "web/");
}
