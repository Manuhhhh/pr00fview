//! The commits of the current branch and what each one changed. Everything comes from the
//! local repository: nothing is fetched, and no diff program, conversion or signature check
//! runs.
use super::*;
use pr00fview_core::{
    domain::remote::web_address,
    ports::git::{Commit, CommitFiles, Compared, History, Proposal, Query},
};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read},
    process::Stdio,
    thread,
};

/// Fields of one commit, each ended by a NUL.
const FORMAT: &str = "--format=%H%x00%P%x00%an%x00%ae%x00%ad%x00%s%x00%B";
const FIELDS: usize = 7;

fn line(root: &Path, args: &[&str]) -> Option<String> {
    let out = output(git(root).args(args)).ok()?;
    Some(out.trim_end_matches(['\n', '\r']).to_owned())
}

fn log(root: &Path) -> Command {
    let mut cmd = git(root);
    cmd.args([
        "log",
        "-z",
        "--no-show-signature",
        "--no-notes",
        "--no-decorate",
        "--no-color",
        "--no-patch",
        "--encoding=UTF-8",
        "--date=format-local:%Y-%m-%d %H:%M",
        FORMAT,
    ]);
    cmd
}

/// What tells whether a commit reached the remote the branch is published to.
struct Publication {
    /// Commits of the listed branch its tracking refs lack; `None` without a remote.
    local: Option<HashSet<String>>,
    web: Option<String>,
}

impl Publication {
    fn of(root: &Path, tip: &str) -> io::Result<Self> {
        let branch = line(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
        let Some(remote) = publish::remote_of(root, branch.as_deref().unwrap_or_default()) else {
            return Ok(Self {
                local: None,
                web: None,
            });
        };
        let remotes = format!("--remotes={remote}");
        let out = output(git(root).args(["rev-list", tip, "--not", &remotes, "--"]))?;
        let web = match publish::addresses(root, &remote).as_slice() {
            [url] => web_address(url),
            _ => None,
        };
        Ok(Self {
            local: Some(out.lines().map(str::to_owned).collect()),
            web,
        })
    }

    fn mark(&self, commit: &mut Commit) {
        commit.published = self
            .local
            .as_ref()
            .is_some_and(|local| !local.contains(&commit.sha));
        commit.link = self
            .web
            .as_ref()
            .filter(|_| commit.published)
            .map(|web| format!("{web}/commit/{}", commit.sha));
    }
}

/// The next NUL-ended field; `None` at the end.
fn field(from: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    if from.read_until(0, &mut bytes)? == 0 {
        return Ok(None);
    }
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    // A message in another encoding is still worth showing.
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// The next commit and the text a search looks at.
fn record(from: &mut impl BufRead) -> io::Result<Option<(Commit, String)>> {
    let mut fields: [String; FIELDS] = Default::default();
    for slot in &mut fields {
        let Some(value) = field(from)? else {
            return Ok(None);
        };
        *slot = value;
    }
    let [sha, parents, author, email, date, subject, message] = fields;
    let searched = format!("{author}\n{email}\n{message}").to_lowercase();
    let commit = Commit {
        sha,
        parents: parents.split_whitespace().map(str::to_owned).collect(),
        author,
        date,
        subject,
        published: false,
        link: None,
    };
    Ok(Some((commit, searched)))
}

/// Whether `text`, in lower case, is what was searched for.
fn matches(commit: &Commit, searched: &str, text: &str) -> bool {
    let sha = text.len() >= 4 && commit.sha.starts_with(text);
    text.is_empty() || sha || searched.contains(text)
}

/// The commits of `cmd` that match, stopping Git as soon as the page is full.
fn page(cmd: &mut Command, query: &Query) -> io::Result<(Vec<Commit>, bool)> {
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut said = child.stderr.take().expect("piped");
    let errors = thread::spawn(move || {
        let mut text = String::new();
        said.read_to_string(&mut text).map(|_| text)
    });
    let mut out = BufReader::new(child.stdout.take().expect("piped"));
    let text = query.text.trim().to_lowercase();
    let (mut commits, mut skipped, mut more) = (Vec::new(), 0, false);
    let read = loop {
        match record(&mut out) {
            Ok(Some((commit, searched))) => {
                if !matches(&commit, &searched, &text) {
                    continue;
                }
                if skipped < query.skip {
                    skipped += 1;
                } else if commits.len() < query.limit {
                    commits.push(commit);
                } else {
                    more = true;
                    break Ok(());
                }
            }
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    if more || read.is_err() {
        // Whatever it had left to say is not wanted.
        let _ = child.kill();
    }
    drop(out);
    let status = child.wait()?;
    let errors = errors.join().ok().and_then(Result::ok).unwrap_or_default();
    read?;
    if !more && !status.success() {
        return Err(io::Error::other(errors.trim().to_owned()));
    }
    Ok((commits, more))
}

pub(super) fn history(root: &Path, query: &Query) -> io::Result<History> {
    ensure_repository(root)?;
    let branch = line(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let tip = query
        .from
        .clone()
        .or_else(|| line(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]));
    // Before the first commit there is nothing to list.
    let Some(tip) = tip else {
        return Ok(History {
            branch,
            ..History::default()
        });
    };
    let mut cmd = log(root);
    if query.text.trim().is_empty() {
        cmd.arg(format!("--max-count={}", query.skip + query.limit + 1));
    }
    cmd.args(["--end-of-options", &tip, "--"]);
    cmd.args(&query.path);
    let (mut commits, more) = page(&mut cmd, query)?;
    let publication = Publication::of(root, &tip)?;
    commits.iter_mut().for_each(|c| publication.mark(c));
    Ok(History {
        branch,
        tip: Some(tip),
        commits,
        more,
    })
}

pub(super) fn show(root: &Path, sha: &str) -> io::Result<Commit> {
    let mut cmd = log(root);
    cmd.args(["--max-count=1", "--end-of-options", sha, "--"]);
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    let Some((mut commit, _)) = record(&mut out.stdout.as_slice())? else {
        return Err(io::ErrorKind::NotFound.into());
    };
    Publication::of(root, &commit.sha)?.mark(&mut commit);
    Ok(commit)
}

/// The commits of `head` that `base` lacks, and where both parted.
pub(super) fn proposal(
    root: &Path,
    base: &str,
    head: &str,
    limit: usize,
) -> io::Result<Option<Proposal>> {
    ensure_repository(root)?;
    let resolve = |rev: &str| {
        let commit = format!("{rev}^{{commit}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &commit,
        ];
        line(root, &args)
    };
    let (Some(base_sha), Some(head)) = (resolve(base), resolve(head)) else {
        return Ok(None);
    };
    // Both are object names Git itself gave, never options.
    let Some(merge_base) = line(root, &["merge-base", &base_sha, &head]) else {
        return Ok(None);
    };
    let mut cmd = log(root);
    cmd.arg(format!("--max-count={}", limit + 1));
    cmd.args([&format!("{base_sha}..{head}"), "--"]);
    let query = Query {
        limit,
        ..Query::default()
    };
    let (mut commits, more) = page(&mut cmd, &query)?;
    let publication = Publication::of(root, &head)?;
    commits.iter_mut().for_each(|c| publication.mark(c));
    Ok(Some(Proposal {
        head: show(root, &head)?,
        merge_base,
        base_sha,
        commits,
        more,
    }))
}

/// `git diff` between the two trees of `compared`.
pub(super) fn between(root: &Path, compared: &Compared) -> io::Result<Command> {
    let parent = match &compared.parent {
        Some(parent) => parent.clone(),
        // The empty tree of whatever hash the repository uses; nothing is written.
        None => line(root, &["hash-object", "-t", "tree", "--stdin"])
            .ok_or_else(|| io::Error::other("No empty tree"))?,
    };
    let mut cmd = diff(root, Group::Committed);
    // Both are object names Git itself gave, never options.
    cmd.args([&parent, &compared.sha]);
    Ok(cmd)
}

pub(super) fn files(root: &Path, compared: &Compared) -> io::Result<CommitFiles> {
    let prefix = line(root, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let lines = counts(between(root, compared)?)?;
    let out = output(between(root, compared)?.args(["--name-status", "-z", "--"]))?;
    let mut fields = out.split_terminator('\0');
    let mut entries = Vec::new();
    while let (Some(status), Some(mut path)) = (fields.next(), fields.next()) {
        let Some(letter) = status.chars().next() else {
            continue;
        };
        let mut old_path = None;
        if matches!(letter, 'R' | 'C') {
            old_path = Some(PathBuf::from(path));
            path = fields.next().unwrap_or_default();
        }
        let path = PathBuf::from(path);
        entries.push(Entry {
            group: Group::Committed,
            lines: lines.get(&path).copied(),
            path,
            old_path,
            status: letter,
        });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let mut outside = 0;
    if !prefix.is_empty() {
        let mut all = between(root, compared)?;
        let all = output(all.args(["--no-relative", "--name-only", "-z", "--"]))?;
        outside = all
            .split_terminator('\0')
            .filter(|p| !p.starts_with(&prefix))
            .count();
    }
    Ok(CommitFiles { entries, outside })
}
