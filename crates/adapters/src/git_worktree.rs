//! Worktrees: adding one with its branch, and removing one without losing work.
use super::write::{WRITING, unfinished, writer};
use super::*;
use crate::navigation::refuse_writing_filters;
use pr00fview_core::{
    domain::worktree::folder_beside,
    ports::worktree::{CreateError, Left, Loss, Plan, RemoveError, Worktree, Worktrees},
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Component,
    sync::PoisonError,
};

/// The events of what is done here that can start a program.
const EVENTS: [&str; 3] = [
    "post-checkout",
    "reference-transaction",
    "post-index-change",
];
/// The keys that tie a configured hook to an event.
const HOOKS: &str = r"^hook\..*\.event$";
/// Commits named one by one.
const NAMED: &str = "--max-count=100";
/// Folders at the top of a worktree where tools keep what they can make again.
const TOOL_FOLDERS: [&str; 2] = [".atl/", ".codegraph/"];
/// The link to a shared toolchain. A real folder of this name is not a leftover.
const TOOL_LINK: &str = ".flint-local";

/// Every entry Git lists, and whether it is a bare repository, which has no files.
fn entries(root: &Path) -> io::Result<Vec<(Worktree, bool)>> {
    ensure_repository(root)?;
    let out = raw(git(root).args(["worktree", "list", "--porcelain", "-z"]))?;
    let mut all: Vec<(Worktree, bool)> = Vec::new();
    for field in records(&out) {
        let (key, value) = match field.iter().position(|b| *b == b' ') {
            Some(at) => (&field[..at], &field[at + 1..]),
            None => (field, &[][..]),
        };
        if key == b"worktree" {
            let folder = path_of(value);
            let found = Worktree {
                missing: !folder.is_dir(),
                folder,
                main: all.is_empty(),
                ..Worktree::default()
            };
            all.push((found, false));
            continue;
        }
        let Some((last, bare)) = all.last_mut() else {
            continue;
        };
        let text = || String::from_utf8_lossy(value).into_owned();
        match key {
            b"HEAD" => last.head = Some(text()).filter(|id| id.bytes().any(|b| b != b'0')),
            b"branch" => {
                let full = text();
                let short = full.strip_prefix("refs/heads/").unwrap_or(&full);
                last.branch = Some(short.to_owned());
            }
            b"locked" => last.locked = true,
            b"bare" => *bare = true,
            _ => {}
        }
    }
    if let Some((main, false)) = all.first_mut()
        && let Some(files) = files_beside_git(root, &main.folder)
    {
        main.folder = files;
    }
    Ok(all)
}

/// Where the files are when Git gives, as the main folder, the one it keeps its own data in:
/// that is what it does in a submodule.
fn files_beside_git(root: &Path, main: &Path) -> Option<PathBuf> {
    let common = output(git(root).args(["rev-parse", "--git-common-dir"])).ok()?;
    let common = root.join(common.trim_end_matches(['\n', '\r']));
    if real(&common) != real(main) {
        return None;
    }
    let mut asked = git(root);
    asked.args(["config", "--file"]).arg(common.join("config"));
    let there = output(asked.args(["--get", "core.worktree"])).ok()?;
    write::top(&common.join(there.trim_end_matches(['\n', '\r']))).ok()
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// A command that writes. Unless `hooks`, no hook runs: neither a file nor a configured one.
fn quiet(root: &Path, hooks: bool) -> Command {
    let mut cmd = writer(root);
    if !hooks {
        // Fetching what a partial clone lacks can run a program too.
        cmd.env("GIT_NO_LAZY_FETCH", "1");
        cmd.args(["-c", "core.hooksPath=/dev/null"]);
        // By event and by name: not every version of Git knows the first.
        let named = output(git(root).args(["config", "--name-only", "--get-regexp", HOOKS]));
        let named = named.unwrap_or_default();
        let named = named.lines().filter_map(|key| {
            let name = key.strip_prefix("hook.")?;
            name.rsplit_once('.').map(|(name, _)| name)
        });
        for hook in EVENTS.into_iter().chain(named) {
            cmd.args(["-c", &format!("hook.{hook}.enabled=false")]);
        }
    }
    cmd
}

fn commit_of(root: &Path, name: &str) -> Option<String> {
    let name = format!("{name}^{{commit}}");
    let out = output(git(root).args(["rev-parse", "-q", "--verify", "--end-of-options", &name]));
    Some(out.ok()?.trim().to_owned()).filter(|id| !id.is_empty())
}

fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

/// Whether a worktree that starts at the commit `start` would have a `post-checkout` hook.
fn has_hook(root: &Path, start: &str) -> bool {
    // Not with `git`, which looks for hooks nowhere.
    let set = output(writer(root).args(["config", "--type=path", "--get", "core.hooksPath"]));
    let set = PathBuf::from(set.unwrap_or_default().trim_end_matches(['\n', '\r']));
    if !set.as_os_str().is_empty() && set.is_relative() {
        // Looked for in each worktree: the new one has the files of its start.
        let mut names = Vec::new();
        for part in set.components() {
            match part {
                Component::CurDir => {}
                Component::Normal(name) => names.push(name.to_string_lossy()),
                // Out of the worktree: it cannot be told from here.
                _ => return true,
            }
        }
        names.push("post-checkout".into());
        let file = format!("{start}:{}", names.join("/"));
        if output(git(root).args(["cat-file", "-e", &file])).is_ok() {
            return true;
        }
        return configured_hook(root);
    }
    let file = output(writer(root).args(["rev-parse", "--git-path", "hooks/post-checkout"]));
    if file.is_ok_and(|p| root.join(p.trim_end_matches(['\n', '\r'])).exists()) {
        return true;
    }
    configured_hook(root)
}

fn configured_hook(root: &Path) -> bool {
    let asked = output(git(root).args(["config", "--get-regexp", HOOKS]));
    asked.is_ok_and(|all| all.lines().any(|line| line.ends_with(" post-checkout")))
}

/// Stands for the files under `folder`: their names, sizes and times.
fn files_of(folder: &Path) -> io::Result<u64> {
    let mut hasher = DefaultHasher::new();
    walk(folder, &mut hasher, &mut Vec::new())?;
    Ok(hasher.finish())
}

/// Adds to `hasher` what is in `folder`, and to `repositories` those found on the way.
fn walk(
    folder: &Path,
    hasher: &mut DefaultHasher,
    repositories: &mut Vec<PathBuf>,
) -> io::Result<()> {
    // A bare repository has no `.git` to tell it by.
    let head = folder.join("HEAD").symlink_metadata().is_ok();
    if head && folder.join("objects").is_dir() && !folder.ends_with(".git") {
        repositories.push(folder.to_owned());
    }
    let mut entries = std::fs::read_dir(folder)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        entry.file_name().hash(hasher);
        if entry.file_name() == ".git" {
            repositories.push(folder.to_owned());
        }
        stamp(&entry.path(), hasher, repositories)?;
    }
    Ok(())
}

/// One entry, with all that is in it when it is a folder.
fn stamp(
    path: &Path,
    hasher: &mut DefaultHasher,
    repositories: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.is_dir() {
        walk(path, hasher, repositories)?;
        ")".hash(hasher);
    } else {
        (meta.len(), meta.modified()?).hash(hasher);
    }
    Ok(())
}

/// The error of an attempt that failed at `reason`, with what is still there of it.
fn halfway(root: &Path, plan: &Plan, reason: String) -> CreateError {
    let made = commit_of(root, &branch_ref(&plan.branch)).is_some_and(|id| id == plan.start);
    let folder = plan.folder.exists().then(|| plan.folder.clone());
    if !made && folder.is_none() {
        return CreateError::Git(reason);
    }
    let files = folder.as_deref().map_or(Ok(0), files_of).unwrap_or(0);
    CreateError::Halfway {
        reason,
        left: Left {
            folder,
            branch: made.then(|| plan.branch.clone()),
            start: plan.start.clone(),
            files,
        },
    }
}

/// Writes the files of a worktree that has none yet.
fn fill(plan: &Plan, hooks: bool) -> Result<(), String> {
    let folder = plan.folder.as_path();
    let text = |e: io::Error| e.to_string();
    // Again from here: the configuration can change with the folder and the branch.
    refuse_writing_filters(folder).map_err(text)?;
    let mut cmd = quiet(folder, hooks);
    output(cmd.args(["reset", "--hard", "--quiet", "--no-recurse-submodules"])).map_err(text)?;
    Ok(())
}

/// Runs the hook of a worktree that has its files. Gives what it said when it failed.
fn run_hook(plan: &Plan) -> Option<String> {
    let none = "0".repeat(plan.start.len());
    let mut cmd = quiet(&plan.folder, true);
    cmd.args(["hook", "run", "--ignore-missing", "post-checkout", "--"]);
    let said = match cmd.args([&none, &plan.start, "1"]).output() {
        Ok(out) if out.status.success() => return None,
        Ok(out) => String::from_utf8_lossy(&[out.stderr, out.stdout].concat()).into_owned(),
        Err(e) => e.to_string(),
    };
    Some(format!("post-checkout: {}", said.trim()))
}

/// Changed and ignored files of a worktree, each sorted, and the changed ones Git tracks.
fn contents(folder: &Path) -> io::Result<[Vec<PathBuf>; 3]> {
    let out = raw(git(folder).args([
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        "--untracked-files=normal",
        "--ignored=matching",
        "--ignore-submodules=dirty",
    ]))?;
    let (mut changed, mut ignored) = (Vec::new(), Vec::new());
    let mut tracked = Vec::new();
    for record in records(&out).filter(|r| r.len() > 3) {
        let path = path_of(&record[3..]);
        if !matches!(&record[..2], b"??" | b"!!") {
            tracked.push(path.clone());
        }
        match &record[..2] {
            b"!!" => ignored.push(path),
            _ => changed.push(path),
        }
    }
    // Git would not refuse them: they are lost like the ignored ones.
    ignored.extend(unwatched(folder)?);
    // Git does not look into the folder of a submodule that was not fetched, and takes it away
    // with whatever was written there. One that was fetched it refuses to remove by itself.
    let listed = raw(git(folder).args(["ls-files", "--stage", "-z"]))?;
    for record in records(&listed).filter(|r| r.starts_with(b"160000 ")) {
        let Some(tab) = record.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let link = path_of(&record[tab + 1..]);
        let there = folder.join(&link);
        if there.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            for entry in std::fs::read_dir(there)? {
                changed.push(link.join(entry?.file_name()));
            }
        }
    }
    changed.sort();
    changed.dedup();
    ignored.sort();
    Ok([changed, ignored, tracked])
}

/// Files Git was told to take as unchanged, whatever they hold, that are there.
fn unwatched(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let listed = raw(git(folder).args(["ls-files", "-v", "-z"]))?;
    let told = |r: &&[u8]| r.len() > 2 && (r[0].is_ascii_lowercase() || r[0] == b'S');
    Ok(records(&listed)
        .filter(told)
        .map(|record| path_of(&record[2..]))
        .filter(|path| folder.join(path).symlink_metadata().is_ok())
        .collect())
}

/// Whether the untracked `entry`, as Git lists it, is only what a tool leaves behind: nothing
/// else, and no repository of its own, whose work may be nowhere else.
fn leftover(folder: &Path, entry: &Path) -> io::Result<bool> {
    let name = entry.as_os_str();
    let path = folder.join(entry);
    if name == TOOL_LINK {
        return Ok(path.symlink_metadata()?.is_symlink());
    }
    // Git ends a folder with `/`: a file or a link of that name is listed without it.
    if !TOOL_FOLDERS.iter().any(|tool| name == *tool) {
        return Ok(false);
    }
    let mut repositories = Vec::new();
    walk(&path, &mut DefaultHasher::new(), &mut repositories)?;
    Ok(repositories.is_empty())
}

/// Deletes a leftover itself: a link is never followed.
fn discard(path: &Path) -> io::Result<()> {
    if path.symlink_metadata()?.is_symlink() {
        std::fs::remove_file(path)
    } else {
        std::fs::remove_dir_all(path)
    }
}

/// The entry of `folder`, when it is one that may be removed from `root`.
fn removable(root: &Path, folder: &Path) -> Result<Worktree, RemoveError> {
    let all = entries(root).map_err(|e| RemoveError::Git(e.to_string()))?;
    let wanted = real(folder);
    let inside = |w: &Worktree| {
        let at = real(&w.folder);
        !w.missing && at != wanted && at.starts_with(&wanted)
    };
    let held = all.iter().map(|(w, _)| w).find(|w| inside(w));
    let held = held.map(|w| w.folder.clone());
    let found = all
        .into_iter()
        .map(|(found, _)| found)
        .find(|w| real(&w.folder) == wanted)
        .ok_or(RemoveError::Unknown)?;
    match () {
        () if found.main => Err(RemoveError::Main),
        () if found.locked => Err(RemoveError::Locked),
        () if real(root).starts_with(&wanted) => Err(RemoveError::Open),
        () if found.missing => Err(RemoveError::Missing),
        () => held.map_or(Ok(found), |other| Err(RemoveError::Holds(other))),
    }
}

fn look(root: &Path, folder: &Path) -> Result<Loss, RemoveError> {
    let failed = |e: io::Error| RemoveError::Git(e.to_string());
    let found = removable(root, folder)?;
    refuse_filters(folder).map_err(failed)?;
    if unfinished(folder).map_err(failed)? {
        return Err(RemoveError::Unfinished);
    }
    let [listed, ignored, tracked] = contents(folder).map_err(failed)?;
    let (mut changed, mut leftovers) = (Vec::new(), Vec::new());
    for path in listed {
        // What Git tracks or has staged is never one.
        match !tracked.contains(&path) && leftover(folder, &path).map_err(failed)? {
            true => leftovers.push(path),
            false => changed.push(path),
        }
    }
    let mut hasher = DefaultHasher::new();
    let mut repositories = Vec::new();
    for path in &ignored {
        stamp(&folder.join(path), &mut hasher, &mut repositories).map_err(failed)?;
    }
    let within = |path: PathBuf| {
        path.strip_prefix(folder)
            .map(Path::to_owned)
            .unwrap_or(path)
    };
    let commits = match &found.head {
        None => String::new(),
        Some(head) => {
            let mut cmd = git(folder);
            cmd.args(["rev-list", "--no-commit-header", "--format=%h %s", NAMED]);
            cmd.args([head, "--not"]);
            if let Some(branch) = &found.branch {
                // As a pattern, where only these letters mean something else.
                let mut own = String::from("--exclude=");
                for letter in branch.chars() {
                    if matches!(letter, '*' | '?' | '[' | '\\') {
                        own.push('\\');
                    }
                    own.push(letter);
                }
                cmd.arg(own);
            }
            output(cmd.args(["--branches", "--remotes", "--tags"])).map_err(failed)?
        }
    };
    Ok(Loss {
        branch: found.branch,
        head: found.head,
        changed,
        leftovers,
        ignored,
        repositories: repositories.into_iter().map(within).collect(),
        contents: hasher.finish(),
        commits: commits.lines().map(str::to_owned).collect(),
    })
}

impl Worktrees for Project {
    fn list(&self, root: &Path) -> io::Result<Vec<Worktree>> {
        let all = entries(root)?.into_iter();
        Ok(all.filter(|(_, bare)| !bare).map(|(w, _)| w).collect())
    }

    fn starts(&self, root: &Path) -> io::Result<Vec<String>> {
        ensure_repository(root)?;
        let listed = output(git(root).args([
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname) %(symref)",
            "refs/heads",
            "refs/remotes",
        ]))?;
        // A remote's HEAD only points to another one of the list.
        let named = listed.lines().filter_map(|line| line.strip_suffix(' '));
        Ok(named.map(str::to_owned).collect())
    }

    fn plan(&self, root: &Path, branch: &str, start: Option<&str>) -> Result<Plan, CreateError> {
        let failed = |e: io::Error| CreateError::Git(e.to_string());
        let all = entries(root).map_err(failed)?;
        publish::branch_name(root, branch).map_err(|e| match e {
            WriteError::Git(said) => CreateError::Git(said),
            other => CreateError::Git(format!("{other:?}")),
        })?;
        refuse_writing_filters(root).map_err(failed)?;
        let start = commit_of(root, start.unwrap_or("HEAD")).ok_or(CreateError::NoStart)?;
        let mut taken = git(root);
        taken.args(["show-ref", "--verify", "--quiet", &branch_ref(branch)]);
        if taken.output().map_err(failed)?.status.success() {
            return Err(CreateError::BranchTaken(branch.to_owned()));
        }
        let main = all.first().map(|(main, _)| main.folder.as_path());
        let folder = main
            .and_then(|main| folder_beside(main, branch))
            .ok_or_else(|| CreateError::Git("no folder beside the repository".into()))?;
        // One whose folder is gone keeps its place until Git forgets it.
        let listed = all.iter().any(|(w, _)| w.folder == folder);
        if listed || folder.symlink_metadata().is_ok() {
            return Err(CreateError::FolderTaken(folder));
        }
        Ok(Plan {
            branch: branch.to_owned(),
            folder,
            hook: has_hook(root, &start),
            start,
        })
    }

    fn create(&self, root: &Path, plan: &Plan, hooks: bool) -> Result<Option<String>, CreateError> {
        let one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.plan(root, &plan.branch, Some(&plan.start))?;
        if now.folder != plan.folder {
            return Err(CreateError::Git("the repository was moved".into()));
        }
        let mut cmd = quiet(root, hooks);
        // Without its files: what they could run is looked at first, from the new folder.
        cmd.args(["worktree", "add", "--quiet", "--no-checkout", "-b"]);
        cmd.args([&plan.branch, "--"]);
        output(cmd.arg(&plan.folder).arg(&plan.start))
            .map_err(|e| halfway(root, plan, e.to_string()))?;
        fill(plan, hooks).map_err(|reason| halfway(root, plan, reason))?;
        // A hook can take as long as it likes: nothing else waits for it.
        drop(one);
        Ok(if hooks { run_hook(plan) } else { None })
    }

    fn undo(&self, root: &Path, left: &Left) -> Result<(), RemoveError> {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let failed = |e: io::Error| RemoveError::Git(e.to_string());
        if let Some(branch) = &left.branch {
            let now = commit_of(root, &branch_ref(branch));
            if now.as_ref() != Some(&left.start) {
                return Err(RemoveError::Changed);
            }
        }
        // Already gone counts as removed: the branch may be all that is left.
        let there = |folder: &&PathBuf| folder.symlink_metadata().is_ok();
        if let Some(folder) = left.folder.as_ref().filter(there) {
            if files_of(folder).map_err(failed)? != left.files {
                return Err(RemoveError::Changed);
            }
            match removable(root, folder) {
                Ok(_) => {
                    let mut cmd = quiet(root, false);
                    // Its files are the ones this attempt wrote: nobody touched them since.
                    cmd.args(["worktree", "remove", "--force", "--"])
                        .arg(folder);
                    output(&mut cmd).map_err(failed)?;
                }
                // Git does not know it: only an empty folder is taken.
                Err(RemoveError::Unknown) => std::fs::remove_dir(folder).map_err(failed)?,
                Err(other) => return Err(other),
            }
        }
        if let Some(branch) = &left.branch {
            let mut cmd = quiet(root, false);
            cmd.args(["update-ref", "-d", &branch_ref(branch), &left.start]);
            output(&mut cmd).map_err(failed)?;
        }
        Ok(())
    }

    fn loss(&self, root: &Path, folder: &Path) -> Result<Loss, RemoveError> {
        look(root, folder)
    }

    fn remove(&self, root: &Path, folder: &Path, seen: &Loss) -> Result<(), RemoveError> {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let now = look(root, folder)?;
        if !now.changed.is_empty() {
            return Err(RemoveError::Modified(now.changed));
        }
        if now != *seen {
            return Err(RemoveError::Changed);
        }
        if now.branch.is_none() && !now.commits.is_empty() {
            return Err(RemoveError::Unreachable(now.commits));
        }
        for (done, entry) in now.leftovers.iter().enumerate() {
            // Without the `/` of a folder, which would follow a link put there meanwhile.
            let path: PathBuf = folder.join(entry).components().collect();
            discard(&path).map_err(|e| {
                let (name, gone) = (entry.display(), &now.leftovers[..done]);
                RemoveError::Git(format!("{name}: {e}; already discarded: {gone:?}"))
            })?;
        }
        let mut cmd = quiet(root, false);
        // Git looks once more, and it would take the user's word to hide untracked files.
        cmd.args(["-c", "status.showUntrackedFiles=normal"]);
        cmd.args(["worktree", "remove", "--"]).arg(folder);
        output(&mut cmd)
            .map(drop)
            .map_err(|e| RemoveError::Git(e.to_string()))
    }

    fn merged(&self, root: &Path, commit: &str) -> io::Result<bool> {
        let mut cmd = git(root);
        cmd.args([
            "merge-base",
            "--is-ancestor",
            "--end-of-options",
            commit,
            "HEAD",
        ]);
        let out = cmd.output()?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(io::Error::other(
                String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            )),
        }
    }

    fn unwatched(&self, folder: &Path) -> io::Result<Vec<PathBuf>> {
        unwatched(folder)
    }

    fn private_files(&self, root: &Path) -> io::Result<Vec<PathBuf>> {
        ensure_repository(root)?;
        let top = write::top(root)?;
        let listed = raw(git(&top).args([
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ]))?;
        let mut files: Vec<PathBuf> = records(&listed)
            .filter(|path| !path.ends_with(b"/"))
            .map(path_of)
            .filter(|path| top.join(path).symlink_metadata().is_ok_and(|m| m.is_file()))
            .collect();
        files.sort();
        Ok(files)
    }

    fn copy(&self, root: &Path, folder: &Path, file: &Path) -> io::Result<()> {
        crate::explorer::copy_between(&write::top(root)?, folder, file)
    }
}
