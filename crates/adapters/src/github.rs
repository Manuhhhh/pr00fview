//! Pull requests through the GitHub CLI and the session it already has. No token is read or
//! stored here. Every call names its repository, never prompts and is bounded.
use crate::{bounded::bounded, git::publishing_repository};
use pr00fview_core::ports::pull_request::{
    Listing, NewPull, PrError, PrFilter, PrState, PullRequest, PullRequests, Repository,
};
use serde_json::Value;
use std::{ffi::OsString, io, path::Path, process::Command, time::Duration};

const LIMIT: Duration = Duration::from_secs(60);
const FIELDS: &str = "--json=number,title,headRefName,baseRefName,headRefOid,baseRefOid,\
                      author,state,isDraft,isCrossRepository,updatedAt,url";

/// `gh`, or what stands for it.
pub struct GitHub {
    command: Vec<OsString>,
    limit: Duration,
}

impl Default for GitHub {
    fn default() -> Self {
        Self::with_command(["gh".into()])
    }
}

fn selector(repository: &Repository) -> String {
    // With the host, whatever `GH_HOST` says.
    format!("github.com/{}", repository.slug)
}

fn repo(repository: &Repository) -> String {
    format!("--repo={}", selector(repository))
}

fn unreadable() -> PrError {
    PrError::Failed("unexpected answer from gh".into())
}

fn request(value: &Value) -> Option<PullRequest> {
    let text = |key: &str| value[key].as_str().map(str::to_owned);
    let state = match (value["state"].as_str()?, value["isDraft"].as_bool()?) {
        ("OPEN", true) => PrState::Draft,
        ("OPEN", false) => PrState::Open,
        ("MERGED", _) => PrState::Merged,
        ("CLOSED", _) => PrState::Closed,
        _ => return None,
    };
    let updated = text("updatedAt")?;
    let updated = match (updated.get(..10), updated.get(11..16)) {
        (Some(date), Some(time)) => format!("{date} {time} UTC"),
        _ => updated,
    };
    Some(PullRequest {
        number: value["number"].as_u64()?,
        title: text("title")?,
        head: text("headRefName")?,
        base: text("baseRefName")?,
        head_sha: text("headRefOid"),
        base_sha: text("baseRefOid"),
        author: value["author"]["login"].as_str().unwrap_or_default().into(),
        state,
        updated,
        // Only ever a web page: it is handed to the browser.
        url: text("url").filter(|u| u.starts_with("https://"))?,
    })
}

/// The address and number of a new request of `slug`, as `gh pr create` prints them.
fn created<'a>(line: &'a str, slug: &str) -> Option<(&'a str, u64)> {
    let path = line.strip_prefix("https://github.com/")?;
    let (found, number) = path.split_once("/pull/")?;
    // Names are not told apart by case there.
    let number = number.parse().ok()?;
    found.eq_ignore_ascii_case(slug).then_some((line, number))
}

/// The requests of this repository itself, forks apart.
fn requests(json: &str) -> Result<(Vec<PullRequest>, usize), PrError> {
    let values: Vec<Value> = serde_json::from_str(json).map_err(|_| unreadable())?;
    let pulls = values
        .iter()
        .filter(|v| v["isCrossRepository"] != Value::Bool(true))
        .map(|v| request(v).ok_or_else(unreadable))
        .collect::<Result<_, _>>()?;
    Ok((pulls, values.len()))
}

impl GitHub {
    /// The program and the arguments before those of each call.
    pub fn with_command(command: impl IntoIterator<Item = OsString>) -> Self {
        Self {
            command: command.into_iter().collect(),
            limit: LIMIT,
        }
    }

    pub fn limit(self, limit: Duration) -> Self {
        Self { limit, ..self }
    }

    fn run(&self, args: &[String], input: Option<&str>) -> Result<String, PrError> {
        let mut command = self.command.iter();
        let mut cmd = Command::new(command.next().ok_or(PrError::NotInstalled)?);
        cmd.args(command)
            .args(args)
            // Away from the checkout: its configuration has no say and every call is explicit.
            .current_dir("/")
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_PAGER", "cat")
            .env("NO_COLOR", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GH_REPO")
            .env_remove("GH_FORCE_TTY")
            .env_remove("GH_DEBUG");
        let input = input.map(|text| text.as_bytes().to_vec());
        let out = bounded(&mut cmd, input, self.limit).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => PrError::NotInstalled,
            _ => PrError::Failed(e.to_string()),
        })?;
        let out = out.ok_or(PrError::TimedOut)?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        let said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        // 4 is how `gh` says it has no session.
        let signed_out = out.status.code() == Some(4)
            || said.contains("gh auth login")
            || said.contains("HTTP 401");
        Err(match signed_out {
            true => PrError::SignedOut,
            false => PrError::Failed(said),
        })
    }

    fn search(
        &self,
        repository: &Repository,
        more: &[String],
    ) -> Result<(Vec<PullRequest>, usize), PrError> {
        let mut args = vec!["pr".into(), "list".into(), repo(repository), FIELDS.into()];
        args.extend_from_slice(more);
        requests(&self.run(&args, None)?)
    }
}

impl PullRequests for GitHub {
    fn repository(&self, root: &Path) -> Result<Repository, PrError> {
        publishing_repository(root)
            .map(|(remote, slug)| Repository { remote, slug })
            .ok_or(PrError::Unsupported)
    }

    fn default_branch(&self, _: &Path, repository: &Repository) -> Result<String, PrError> {
        let args = [
            "repo".into(),
            "view".into(),
            selector(repository),
            "--json=defaultBranchRef".into(),
        ];
        let json = self.run(&args, None)?;
        let value: Value = serde_json::from_str(&json).map_err(|_| unreadable())?;
        value["defaultBranchRef"]["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .ok_or_else(unreadable)
    }

    fn list(
        &self,
        _: &Path,
        repository: &Repository,
        filter: PrFilter,
        limit: usize,
    ) -> Result<Listing, PrError> {
        // `closed` also brings the merged ones, and `open` the drafts.
        let (state, draft, kept) = match filter {
            PrFilter::Open => ("open", false, PrState::Open),
            PrFilter::Draft => ("open", true, PrState::Draft),
            PrFilter::Merged => ("merged", false, PrState::Merged),
            PrFilter::Closed => ("closed", false, PrState::Closed),
        };
        // One more than asked tells whether there are others.
        let mut args = vec![format!("--state={state}"), format!("--limit={}", limit + 1)];
        if draft {
            args.push("--draft".into());
        }
        let (mut pulls, found) = self.search(repository, &args)?;
        pulls.retain(|p| p.state == kept);
        pulls.truncate(limit);
        Ok(Listing {
            pulls,
            more: found > limit,
        })
    }

    fn find_open(
        &self,
        _: &Path,
        repository: &Repository,
        head: &str,
        base: &str,
    ) -> Result<Option<PullRequest>, PrError> {
        let args = [
            "--state=open".into(),
            format!("--head={head}"),
            format!("--base={base}"),
            "--limit=100".into(),
        ];
        let (pulls, _) = self.search(repository, &args)?;
        Ok(pulls.into_iter().find(|p| p.head == head && p.base == base))
    }

    fn create(
        &self,
        _: &Path,
        repository: &Repository,
        new: &NewPull,
    ) -> Result<PullRequest, PrError> {
        // Values are joined to their option, so none is ever read as another one.
        let mut args = vec![
            "pr".into(),
            "create".into(),
            repo(repository),
            format!("--base={}", new.base),
            format!("--head={}", new.head),
            format!("--title={}", new.title),
            "--body-file=-".into(),
        ];
        if new.draft {
            args.push("--draft".into());
        }
        let out = self.run(&args, Some(&new.body))?;
        let (url, number) = out
            .lines()
            .rev()
            .find_map(|line| created(line.trim(), &repository.slug))
            .ok_or_else(unreadable)?;
        Ok(PullRequest {
            number,
            title: new.title.clone(),
            head: new.head.clone(),
            base: new.base.clone(),
            state: match new.draft {
                true => PrState::Draft,
                false => PrState::Open,
            },
            url: url.to_owned(),
            ..PullRequest::default()
        })
    }
}
