//! Publishing the current branch. Never forces, and sends only the commit that was shown.
use super::*;
use pr00fview_core::{
    domain::remote::web_address,
    ports::git::{Upstream, WriteError},
};
use std::{
    io::Read,
    process::{Output, Stdio},
    sync::{Mutex, PoisonError, mpsc},
    thread,
    time::{Duration, Instant},
};

/// One publication at a time; staging and committing go on meanwhile.
static PUBLISHING: Mutex<()> = Mutex::new(());
const PUSH_LIMIT: Duration = Duration::from_secs(120);
const LOOK_LIMIT: Duration = Duration::from_secs(20);

fn setting(root: &Path, key: &str) -> Option<String> {
    let value = output(git(root).args(["config", "--get", key])).ok()?;
    Some(value.trim_end_matches(['\n', '\r']).to_owned())
}

/// The remote a push of `branch` goes to, as Git would choose it.
pub(super) fn remote_of(root: &Path, branch: &str) -> Option<String> {
    let listed = output(git(root).arg("remote")).ok()?;
    let listed: Vec<&str> = listed.lines().collect();
    let chosen = setting(root, &format!("branch.{branch}.pushRemote"))
        .or_else(|| setting(root, "remote.pushDefault"))
        .or_else(|| setting(root, &format!("branch.{branch}.remote")).filter(|r| r != "."));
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

/// Runs `cmd` without a terminal to ask on, killing it and its children after `limit`.
/// `None` when it took too long.
fn bounded(cmd: &mut Command, limit: Duration) -> io::Result<Option<Output>> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setsid` is async-signal-safe and nothing else runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = cmd.spawn()?;
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as _),
        child.stderr.take().map(|p| Box::new(p) as _),
    ];
    let [out, err] = pipes.map(|pipe| {
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut all = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut all);
            }
            let _ = send.send(all);
        });
        receive
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            #[cfg(unix)]
            // SAFETY: the child leads its own group, and has not been reaped yet.
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
            }
            let _ = child.kill();
            child.wait()?;
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(20));
    };
    // A program left running by a hook keeps the pipes open: it is not waited for.
    let wait = Duration::from_secs(1);
    Ok(Some(Output {
        status,
        stdout: out.recv_timeout(wait).unwrap_or_default(),
        stderr: err.recv_timeout(wait).unwrap_or_default(),
    }))
}

/// Whether the remote's branch is at `sha`; `None` when it cannot be asked.
fn holds(root: &Path, url: &str, branch: &str, sha: &str) -> Option<bool> {
    let name = format!("refs/heads/{branch}");
    let mut cmd = write::writer(root);
    cmd.args(["ls-remote", "--", url, &name]);
    let out = bounded(&mut cmd, LOOK_LIMIT).ok()??;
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
    let pushed = bounded(&mut cmd, PUSH_LIMIT).map_err(failed)?;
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
