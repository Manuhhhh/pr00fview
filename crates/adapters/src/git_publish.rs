//! Publishing the current branch. Never forces, and sends only the commit that was shown.
use super::*;
use crate::bounded::bounded;
use pr00fview_core::{
    domain::remote::{github_slug, web_address},
    ports::git::{Upstream, WriteError},
};
use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};

/// One publication at a time; staging and committing go on meanwhile.
static PUBLISHING: Mutex<()> = Mutex::new(());
const PUSH_LIMIT: Duration = Duration::from_secs(120);
const LOOK_LIMIT: Duration = Duration::from_secs(20);

fn setting(root: &Path, key: &str) -> Option<String> {
    let value = output(git(root).args(["config", "--get", key])).ok()?;
    Some(value.trim_end_matches(['\n', '\r']).to_owned())
}

/// The settings that choose where a push goes. The last value of a key is the one in force.
fn push_settings(root: &Path) -> HashMap<String, String> {
    let keys = r"^(branch\..*\.(pushremote|remote)|remote\.pushdefault)$";
    let listed = raw(git(root).args(["config", "-z", "--get-regexp", keys])).unwrap_or_default();
    records(&listed)
        .filter_map(|record| std::str::from_utf8(record).ok()?.split_once('\n'))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

/// The remote a push of `branch` goes to, as Git would choose it.
pub(super) fn remote_of(root: &Path, branch: &str) -> Option<String> {
    let listed = output(git(root).arg("remote")).ok()?;
    let listed: Vec<&str> = listed.lines().collect();
    let mut settings = push_settings(root);
    let chosen = settings
        .remove(&format!("branch.{branch}.pushremote"))
        .or_else(|| settings.remove("remote.pushdefault"))
        .or_else(|| {
            let followed = settings.remove(&format!("branch.{branch}.remote"));
            followed.filter(|r| r != ".")
        });
    match chosen {
        // Naming a remote that does not exist is how pushing is turned off: no fallback.
        Some(name) => listed.contains(&name.as_str()).then_some(name),
        None if listed.contains(&"origin") => Some("origin".into()),
        None => (listed.len() == 1).then(|| listed[0].to_owned()),
    }
}

/// The addresses a push goes to.
pub(super) fn addresses(root: &Path, remote: &str) -> Vec<String> {
    let listed = output(git(root).args(["remote", "get-url", "--push", "--all", remote]));
    listed
        .map(|urls| urls.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Where `branch` would be published: always under its own name, so a branch that follows
/// another one never writes to it.
pub(super) fn upstream(root: &Path, branch: &str) -> Option<Upstream> {
    let remote = remote_of(root, branch)?;
    let tracking = format!("refs/remotes/{remote}/{branch}");
    let range = format!("{tracking}..HEAD");
    // Fails while the branch was never published.
    let ahead = output(git(root).args(["rev-list", "--count", &range, "--"]))
        .ok()
        .and_then(|n| n.trim().parse().ok());
    let web = match addresses(root, &remote).as_slice() {
        [url] => web_address(url),
        _ => None,
    };
    Some(Upstream {
        remote,
        branch: branch.to_owned(),
        ahead,
        web,
    })
}

/// Whether the remote's branch is at `sha`; `None` when it cannot be asked.
fn holds(root: &Path, url: &str, branch: &str, sha: &str) -> Option<bool> {
    let name = format!("refs/heads/{branch}");
    let mut cmd = write::writer(root);
    cmd.args(["ls-remote", "--", url, &name]);
    let out = bounded(&mut cmd, None, LOOK_LIMIT).ok()??;
    out.status.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line.split_once('\t') == Some((sha, name.as_str())))
    })
}

pub(super) fn publish(root: &Path, seen: &Status) -> Result<(), WriteError> {
    let _one = PUBLISHING.lock().unwrap_or_else(PoisonError::into_inner);
    let failed = |e: io::Error| WriteError::Git(e.to_string());
    let Some(branch) = &seen.branch else {
        return Err(WriteError::Detached);
    };
    write::same_commit(root, seen)?;
    let Some(sha) = &seen.revision.head else {
        return Err(WriteError::Changed);
    };
    let Some(now) = upstream(root, branch) else {
        return Err(WriteError::NoRemote);
    };
    let shown = seen.upstream.as_ref().map(|u| &u.remote);
    if shown != Some(&now.remote) {
        return Err(WriteError::Changed);
    }
    // With several, one could refuse unnoticed, and only one destination is shown.
    let [url] = &addresses(root, &now.remote)[..] else {
        return Err(WriteError::SeveralAddresses);
    };
    let refspec = format!("{sha}:refs/heads/{branch}");
    let mut cmd = write::writer(root);
    cmd.args(["-c", "push.followTags=false", "push", "--porcelain"]);
    // An explicit refspec without `+`: nothing configured can make this a forced push.
    cmd.args(["--no-force", "--recurse-submodules=no", "--"]);
    cmd.args([&now.remote, &refspec]);
    let pushed = bounded(&mut cmd, None, PUSH_LIMIT).map_err(failed)?;
    let said = match &pushed {
        Some(out) if out.status.success() => None,
        Some(out) => {
            let said = [&out.stderr[..], &out.stdout[..]].concat();
            Some(String::from_utf8_lossy(&said).trim().to_owned())
        }
        None => Some(format!("no answer in {} s", PUSH_LIMIT.as_secs())),
    };
    if let Some(said) = said {
        // The answer may be all that was lost.
        match holds(root, url, branch, sha) {
            Some(true) => {}
            Some(false) => return Err(WriteError::Rejected(said)),
            None => return Err(WriteError::Unconfirmed(said)),
        }
    }
    // Published either way; remembering it here is what follows. Git itself records nothing
    // for a branch its fetch rules leave out.
    let tracking = format!("refs/remotes/{}/{branch}", now.remote);
    let _ = output(write::writer(root).args(["update-ref", &tracking, sha]));
    if setting(root, &format!("branch.{branch}.remote")).is_none() {
        let merge = format!("refs/heads/{branch}");
        for (key, value) in [("remote", &now.remote), ("merge", &merge)] {
            let key = format!("branch.{branch}.{key}");
            let _ = output(write::writer(root).args(["config", &key, value]));
        }
    }
    Ok(())
}

/// The remote the current branch publishes to and its `owner/name`, when it is one GitHub
/// repository to fetch from and to push to.
pub(crate) fn github(root: &Path) -> Option<(String, String)> {
    let branch = output(git(root).args(["symbolic-ref", "--quiet", "--short", "HEAD"])).ok()?;
    let remote = remote_of(root, branch.trim_end_matches(['\n', '\r']))?;
    let [url] = &addresses(root, &remote)[..] else {
        return None;
    };
    let slug = github_slug(url)?;
    let fetched = output(git(root).args(["remote", "get-url", &remote])).ok()?;
    let same = github_slug(&fetched).is_some_and(|f| f.eq_ignore_ascii_case(&slug));
    same.then_some((remote, slug))
}

/// A branch name Git accepts as it is written.
pub(super) fn branch_name(root: &Path, name: &str) -> Result<(), WriteError> {
    let mut cmd = git(root);
    cmd.args(["check-ref-format", "--branch", name]);
    // It expands `@{-1}`, which is not the name that was asked for.
    let kept = !name.starts_with('-') && output(&mut cmd).is_ok_and(|n| n.trim_end() == name);
    kept.then_some(())
        .ok_or_else(|| WriteError::Git(format!("invalid branch name: {name}")))
}

/// Runs a command that reaches the remote and returns what it printed.
fn reach(cmd: &mut Command, limit: Duration) -> Result<String, WriteError> {
    let out = bounded(cmd, None, limit).map_err(|e| WriteError::Git(e.to_string()))?;
    let Some(out) = out else {
        return Err(WriteError::Git(format!(
            "no answer in {} s",
            limit.as_secs()
        )));
    };
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(WriteError::Git(said));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(super) fn remote_head(
    root: &Path,
    remote: &str,
    branch: &str,
) -> Result<Option<String>, WriteError> {
    branch_name(root, branch)?;
    // Where a push goes, which is what the answer is compared with.
    let [url] = &addresses(root, remote)[..] else {
        return Err(WriteError::SeveralAddresses);
    };
    let name = format!("refs/heads/{branch}");
    let mut cmd = write::writer(root);
    cmd.args(["ls-remote", "--", url, &name]);
    let listed = reach(&mut cmd, LOOK_LIMIT)?;
    Ok(listed
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(_, found)| *found == name)
        .map(|(sha, _)| sha.to_owned()))
}

pub(super) fn fetch(root: &Path, remote: &str, branch: &str) -> Result<(), WriteError> {
    branch_name(root, branch)?;
    let listed = output(git(root).arg("remote")).map_err(|e| WriteError::Git(e.to_string()))?;
    if !listed.lines().any(|name| name == remote) {
        return Err(WriteError::NoRemote);
    }
    // The `+` rewrites only the note of where the remote's branch is, as `git fetch` does.
    let refspec = format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}");
    let mut cmd = write::writer(root);
    for setting in [
        "core.hooksPath=/dev/null",
        "gc.auto=0",
        "maintenance.auto=false",
    ] {
        cmd.args(["-c", setting]);
    }
    cmd.args(["fetch", "--quiet", "--no-tags", "--no-recurse-submodules"]);
    cmd.args(["--no-write-fetch-head", "--", remote, &refspec]);
    reach(&mut cmd, PUSH_LIMIT).map(drop)
}

/// Branch `name` at the shown commit, checked out. Nothing else moves.
pub(super) fn create_branch(root: &Path, seen: &Status, name: &str) -> Result<(), WriteError> {
    write::same_commit(root, seen)?;
    branch_name(root, name)?;
    let mut cmd = write::writer(root);
    cmd.args(["switch", "--quiet", "--create", name]);
    output(&mut cmd)
        .map(drop)
        .map_err(|e| WriteError::Git(e.to_string()))
}
