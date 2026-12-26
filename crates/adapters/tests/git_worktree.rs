//! Worktrees, against disposable repositories.
use pr00fview_core::{
    domain::files::plain,
    ports::worktree::{CreateError, Plan, RemoveError, Worktrees},
};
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
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// The folder as Git and people write it: the temporary one may be behind a link, and Git takes
/// no `\\?\` path of Windows.
fn resolved(folder: &Path) -> PathBuf {
    plain(folder.canonicalize().unwrap())
}

/// A repository in a folder whose name has a space and a letter outside ASCII, with room of
/// its own beside it.
fn repository() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = resolved(dir.path()).join("mi código");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "--quiet", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.org"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(&root, &["config", key, value]);
    }
    // A relative one would be looked for in each worktree.
    let hooks = root.join(".git/hooks");
    git(
        &root,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    fs::write(root.join("a.txt"), "one\n").unwrap();
    fs::write(root.join(".gitignore"), ".env\n/target/\n").unwrap();
    commit(&root, "first");
    (dir, root)
}

fn commit(root: &Path, message: &str) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", message]);
}

fn create(root: &Path, branch: &str) -> Plan {
    let plan = Project.plan(root, branch, None).unwrap();
    assert_eq!(Project.create(root, &plan, false), Ok(None));
    plan
}

fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize().unwrap() == b.canonicalize().unwrap()
}

fn branches(root: &Path) -> String {
    git(root, &["branch", "--format=%(refname:short)"])
}

#[test]
fn a_new_worktree_has_its_branch_and_files_beside_the_repository() {
    let (dir, root) = repository();
    let first = git(&root, &["rev-parse", "HEAD"]);
    git(&root, &["branch", "old"]);
    fs::write(root.join("a.txt"), "two\n").unwrap();
    commit(&root, "second");

    let plan = Project.plan(&root, "feature/ñu", None).unwrap();
    let beside = resolved(dir.path());
    let expected = beside.join("mi código-worktrees").join("feature-ñu");
    assert_eq!(plan.folder, expected);
    assert_eq!(plan.start, git(&root, &["rev-parse", "HEAD"]));
    // Looking creates nothing.
    assert!(!beside.join("mi código-worktrees").exists());
    assert_eq!(branches(&root), "main\nold");

    assert_eq!(Project.create(&root, &plan, false), Ok(None));
    assert_eq!(fs::read_to_string(expected.join("a.txt")).unwrap(), "two\n");
    assert_eq!(git(&expected, &["branch", "--show-current"]), "feature/ñu");
    assert_eq!(git(&expected, &["status", "--porcelain"]), "");
    // The open folder stays as it was.
    assert_eq!(git(&root, &["branch", "--show-current"]), "main");

    let from_old = Project.plan(&root, "fix", Some("refs/heads/old")).unwrap();
    assert_eq!(from_old.start, first);
    // Asked for in a worktree, it goes beside the repository too.
    let nested = Project.plan(&expected, "fix", None).unwrap();
    assert_eq!(nested.folder, from_old.folder);
    assert_eq!(Project.create(&expected, &from_old, false), Ok(None));
    let text = fs::read_to_string(from_old.folder.join("a.txt")).unwrap();
    assert_eq!(text, "one\n");
}

#[test]
fn what_is_taken_or_is_no_name_is_refused_and_nothing_is_created() {
    let (dir, root) = repository();
    git(&root, &["branch", "taken"]);
    let group = dir.path().join("mi código-worktrees");
    fs::create_dir_all(group.join("full")).unwrap();
    fs::write(group.join("full/mine.txt"), "mine").unwrap();
    let plan = |name: &str, start| Project.plan(&root, name, start);

    assert_eq!(
        plan("taken", None),
        Err(CreateError::BranchTaken("taken".into()))
    );
    assert!(matches!(plan("full", None), Err(CreateError::FolderTaken(f)) if f.ends_with("full")));
    for wrong in ["", "-x", "a b", "a..b", "@{-1}", "x.lock"] {
        assert!(
            matches!(plan(wrong, None), Err(CreateError::Git(_))),
            "{wrong}"
        );
    }
    assert_eq!(
        plan("new", Some("refs/heads/none")),
        Err(CreateError::NoStart)
    );
    assert_eq!(plan("new", Some("--all")), Err(CreateError::NoStart));

    // Taken after it was shown.
    let late = plan("late", None).unwrap();
    fs::create_dir(&late.folder).unwrap();
    assert!(matches!(
        Project.create(&root, &late, false),
        Err(CreateError::FolderTaken(_))
    ));
    assert_eq!(branches(&root), "main\ntaken");
    assert_eq!(
        fs::read_to_string(group.join("full/mine.txt")).unwrap(),
        "mine"
    );
}

#[test]
fn a_repository_without_commits_has_nothing_to_start_from() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        Project.list(dir.path()).unwrap_err().kind(),
        std::io::ErrorKind::Unsupported
    );
    git(dir.path(), &["init", "--quiet", "-b", "main"]);
    assert_eq!(
        Project.plan(dir.path(), "x", None),
        Err(CreateError::NoStart)
    );
}

#[test]
fn every_worktree_is_listed_with_its_branch_also_the_ones_made_by_hand() {
    let (dir, root) = repository();
    let plan = create(&root, "agent");
    let hand = resolved(dir.path()).join("by hand");
    let hand_text = hand.to_str().unwrap();
    git(&root, &["worktree", "add", "-q", "--detach", hand_text]);
    git(&root, &["worktree", "lock", hand_text]);
    let gone = create(&root, "gone");
    fs::remove_dir_all(&gone.folder).unwrap();

    let all = Project.list(&plan.folder).unwrap();
    assert_eq!(all.len(), 4);
    assert!(all[0].main && same(&all[0].folder, &root));
    assert_eq!(all[0].branch.as_deref(), Some("main"));
    let of = |folder: &Path| all.iter().find(|w| w.folder == folder).unwrap();
    let agent = of(&plan.folder);
    assert_eq!(agent.branch.as_deref(), Some("agent"));
    assert_eq!(agent.head.as_deref(), Some(plan.start.as_str()));
    assert!(!agent.main && !agent.locked && !agent.missing);
    assert!(of(&hand).locked && of(&hand).branch.is_none());
    assert!(of(&gone.folder).missing);

    let bare = dir.path().join("bare.git");
    git(
        &root,
        &["clone", "-q", "--bare", ".", bare.to_str().unwrap()],
    );
    // It has no files of its own to show.
    assert_eq!(Project.list(&bare).unwrap(), []);
}

#[test]
fn one_can_start_from_local_and_remote_branches() {
    let (dir, root) = repository();
    let copy = dir.path().join("copy");
    git(&root, &["branch", "topic"]);
    git(&root, &["clone", "-q", ".", copy.to_str().unwrap()]);
    let mut starts = Project.starts(&copy).unwrap();
    starts.sort();
    assert_eq!(
        starts,
        [
            "refs/heads/main",
            "refs/remotes/origin/main",
            "refs/remotes/origin/topic"
        ]
    );
    let plan = Project
        .plan(&copy, "mine", Some("refs/remotes/origin/topic"))
        .unwrap();
    Project.create(&copy, &plan, false).unwrap();
    // It is a branch of its own: it does not publish to the one it started from.
    assert_eq!(
        git(
            &copy,
            &["for-each-ref", "--format=%(upstream)", "refs/heads/mine"]
        ),
        ""
    );
}

#[cfg(unix)]
fn hook(root: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = root.join(".git/hooks").join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_hook_runs_only_when_it_may() {
    let (dir, root) = repository();
    let marker = dir.path().join("ran");
    let ran = || fs::read_to_string(&marker).ok();
    let write = format!("echo \"$PWD $3\" >> '{}'", marker.display());
    for name in [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ] {
        hook(&root, name, &write);
    }
    // Git also takes hooks from its configuration.
    git(&root, &["config", "hook.sly.command", &write]);
    for event in [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ] {
        git(&root, &["config", "--add", "hook.sly.event", event]);
    }
    let _ = fs::remove_file(&marker);

    let plan = Project.plan(&root, "quiet", None).unwrap();
    assert!(plan.hook);
    assert_eq!(Project.create(&root, &plan, false), Ok(None));
    assert_eq!(ran(), None);
    let seen = Project.loss(&root, &plan.folder).unwrap();
    assert_eq!(Project.remove(&root, &plan.folder, &seen), Ok(()));
    assert_eq!(ran(), None);

    for event in [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ] {
        fs::remove_file(root.join(".git/hooks").join(event)).unwrap();
    }
    git(&root, &["config", "--remove-section", "hook.sly"]);
    assert!(!Project.plan(&root, "loud", None).unwrap().hook);
    hook(
        &root,
        "post-checkout",
        &format!("{write}; echo no >&2; exit 3"),
    );
    let plan = Project.plan(&root, "loud", None).unwrap();
    let said = Project.create(&root, &plan, true).unwrap().unwrap();
    assert!(said.contains("no"), "{said}");
    assert_eq!(ran().unwrap(), format!("{} 1\n", plan.folder.display()));
    assert!(plan.folder.join("a.txt").exists());
}

#[cfg(unix)]
#[test]
fn a_filter_of_the_repository_never_runs_and_what_was_left_can_be_undone() {
    let (dir, root) = repository();
    let marker = dir.path().join("ran");
    fs::write(root.join(".gitattributes"), "a.txt filter=sly\n").unwrap();
    commit(&root, "attributes");
    let smudge = format!("sh -c 'touch \"{}\"; cat'", marker.display());
    git(&root, &["config", "filter.sly.smudge", &smudge]);
    assert!(matches!(
        Project.plan(&root, "x", None),
        Err(CreateError::Git(_))
    ));
    git(&root, &["config", "--unset", "filter.sly.smudge"]);

    // One that is there only for the new branch.
    let hidden = root.join(".git/hidden");
    fs::write(
        &hidden,
        format!(
            "[filter \"sly\"]\nsmudge = {}\n",
            smudge.replace('"', "\\\"")
        ),
    )
    .unwrap();
    git(
        &root,
        &[
            "config",
            "includeIf.onbranch:x.path",
            hidden.to_str().unwrap(),
        ],
    );
    let plan = Project.plan(&root, "x", None).unwrap();
    let Err(CreateError::Halfway { left, .. }) = Project.create(&root, &plan, true) else {
        panic!("it was created");
    };
    assert!(!marker.exists());
    assert_eq!(left.folder.as_deref(), Some(plan.folder.as_path()));
    assert_eq!(left.branch.as_deref(), Some("x"));

    // Something was put there since: it stays.
    fs::write(plan.folder.join("mine.txt"), "mine").unwrap();
    assert_eq!(Project.undo(&root, &left), Err(RemoveError::Changed));
    assert!(plan.folder.join("mine.txt").exists());
    fs::remove_file(plan.folder.join("mine.txt")).unwrap();
    assert_eq!(Project.undo(&root, &left), Ok(()));
    assert!(!plan.folder.exists());
    assert_eq!(branches(&root), "main");
    assert!(!marker.exists());

    // With the folder already gone, the branch still goes.
    let Err(CreateError::Halfway { left, .. }) = Project.create(&root, &plan, true) else {
        panic!("it was created");
    };
    git(
        &root,
        &[
            "worktree",
            "remove",
            "--force",
            plan.folder.to_str().unwrap(),
        ],
    );
    assert_eq!(Project.undo(&root, &left), Ok(()));
    assert_eq!(branches(&root), "main");
}

#[test]
fn a_worktree_with_work_in_it_is_not_removed() {
    let (_dir, root) = repository();
    let plan = create(&root, "agent");
    let at = |name: &str| plan.folder.join(name);
    let clean = Project.loss(&root, &plan.folder).unwrap();

    // Even when the user hides the untracked files.
    git(&root, &["config", "status.showUntrackedFiles", "no"]);
    fs::write(at("new file.txt"), "mine").unwrap();
    let seen = Project.loss(&root, &plan.folder).unwrap();
    assert_eq!(seen.changed, [PathBuf::from("new file.txt")]);
    let refused = Err(RemoveError::Modified(seen.changed.clone()));
    assert_eq!(Project.remove(&root, &plan.folder, &seen), refused);
    // It appeared after the question.
    assert_eq!(Project.remove(&root, &plan.folder, &clean), refused);
    assert_eq!(fs::read_to_string(at("new file.txt")).unwrap(), "mine");

    fs::remove_file(at("new file.txt")).unwrap();
    fs::write(at("a.txt"), "changed\n").unwrap();
    assert!(matches!(
        Project.remove(&root, &plan.folder, &clean),
        Err(RemoveError::Modified(_))
    ));
    assert_eq!(fs::read_to_string(at("a.txt")).unwrap(), "changed\n");
}

#[test]
fn ignored_files_and_commits_of_its_own_are_named_and_the_branch_stays() {
    let (_dir, root) = repository();
    let plan = create(&root, "agent");
    let at = |name: &str| plan.folder.join(name);
    fs::write(at("b.txt"), "b\n").unwrap();
    commit(&plan.folder, "only here");
    let only = git(&plan.folder, &["rev-parse", "HEAD"]);
    fs::write(at(".env"), "KEY=1").unwrap();
    fs::create_dir(at("target")).unwrap();
    fs::write(at("target/out"), "x").unwrap();
    // Git was told not to look at this one, so it calls it clean.
    git(
        &plan.folder,
        &["update-index", "--assume-unchanged", "a.txt"],
    );
    fs::write(at("a.txt"), "unseen\n").unwrap();

    let seen = Project.loss(&root, &plan.folder).unwrap();
    assert_eq!(seen.branch.as_deref(), Some("agent"));
    assert_eq!(seen.changed, [] as [PathBuf; 0]);
    assert_eq!(
        seen.ignored,
        [".env", "a.txt", "target/"].map(PathBuf::from)
    );
    assert_eq!(seen.commits.len(), 1);
    assert!(seen.commits[0].ends_with(" only here"));

    // One more ignored file than was shown.
    fs::create_dir(at("sub")).unwrap();
    fs::write(at("sub/.env"), "KEY=2").unwrap();
    assert_eq!(
        Project.remove(&root, &plan.folder, &seen),
        Err(RemoveError::Changed)
    );
    assert!(at(".env").exists());
    let seen = Project.loss(&root, &plan.folder).unwrap();
    assert_eq!(Project.remove(&root, &plan.folder, &seen), Ok(()));
    assert!(!plan.folder.exists());
    assert_eq!(git(&root, &["rev-parse", "agent"]), only);
}

#[test]
fn new_text_in_an_ignored_file_that_was_shown_stops_the_removal() {
    let (_dir, root) = repository();
    let plan = create(&root, "agent");
    fs::create_dir(plan.folder.join("target")).unwrap();
    fs::write(plan.folder.join("target/out"), "x").unwrap();
    fs::write(plan.folder.join(".env"), "KEY=1").unwrap();
    for (file, text) in [(".env", "KEY=another"), ("target/more", "y")] {
        let seen = Project.loss(&root, &plan.folder).unwrap();
        fs::write(plan.folder.join(file), text).unwrap();
        let refused = Project.remove(&root, &plan.folder, &seen);
        assert_eq!(refused, Err(RemoveError::Changed), "{file}");
        assert!(plan.folder.join(file).exists());
    }
}

#[test]
fn a_paused_cherry_pick_and_a_folder_that_is_gone_are_told() {
    let (_dir, root) = repository();
    let plan = create(&root, "agent");
    fs::write(root.join("a.txt"), "main\n").unwrap();
    commit(&root, "main");
    fs::write(plan.folder.join("a.txt"), "agent\n").unwrap();
    commit(&plan.folder, "agent");
    let pick = Command::new("git")
        .current_dir(&plan.folder)
        .args(["cherry-pick", "main"])
        .output()
        .unwrap();
    assert!(!pick.status.success());
    git(&plan.folder, &["checkout", "-q", "--ours", "a.txt"]);
    git(&plan.folder, &["add", "a.txt"]);
    let loss = || Project.loss(&root, &plan.folder);
    assert_eq!(loss(), Err(RemoveError::Unfinished));
    fs::remove_dir_all(&plan.folder).unwrap();
    assert_eq!(loss(), Err(RemoveError::Missing));

    // Git still holds its place, so another branch of that name does not take it.
    git(&root, &["branch", "-m", "agent", "other"]);
    let again = Project.plan(&root, "agent", None);
    assert_eq!(again, Err(CreateError::FolderTaken(plan.folder.clone())));
}

#[test]
fn commits_without_a_branch_are_not_left_behind() {
    let (_dir, root) = repository();
    let plan = create(&root, "agent");
    git(&plan.folder, &["checkout", "-q", "--detach"]);
    fs::write(plan.folder.join("b.txt"), "b\n").unwrap();
    commit(&plan.folder, "floating");
    let seen = Project.loss(&root, &plan.folder).unwrap();
    assert!(matches!(
        Project.remove(&root, &plan.folder, &seen),
        Err(RemoveError::Unreachable(commits)) if commits.len() == 1
    ));
    git(&plan.folder, &["branch", "kept"]);
    let seen = Project.loss(&root, &plan.folder).unwrap();
    assert_eq!(Project.remove(&root, &plan.folder, &seen), Ok(()));
}

#[test]
fn the_main_the_locked_and_the_open_one_stay() {
    let (dir, root) = repository();
    let plan = create(&root, "agent");
    let loss = |from: &Path, folder: &Path| Project.loss(from, folder).unwrap_err();
    assert_eq!(loss(&plan.folder, &root), RemoveError::Main);
    fs::create_dir(plan.folder.join("sub")).unwrap();
    assert_eq!(loss(&plan.folder, &plan.folder), RemoveError::Open);
    assert_eq!(
        loss(&plan.folder.join("sub"), &plan.folder),
        RemoveError::Open
    );
    assert_eq!(loss(&root, dir.path()), RemoveError::Unknown);
    let seen = Project.loss(&root, &plan.folder).unwrap();
    git(&root, &["worktree", "lock", plan.folder.to_str().unwrap()]);
    assert_eq!(
        Project.remove(&root, &plan.folder, &seen),
        Err(RemoveError::Locked)
    );
    assert!(plan.folder.join("a.txt").exists());
}

#[test]
fn chosen_private_files_are_copied_and_never_over_another() {
    let (_dir, root) = repository();
    fs::create_dir_all(root.join("web")).unwrap();
    fs::write(root.join("web/index"), "x").unwrap();
    commit(&root, "web");
    fs::write(root.join(".env"), "KEY=1").unwrap();
    fs::write(root.join("web/.env"), "KEY=2").unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("target/.env"), "no").unwrap();
    let files = Project.private_files(&root).unwrap();
    assert_eq!(files, [".env", "web/.env"].map(PathBuf::from));

    let plan = create(&root, "agent");
    assert!(!plan.folder.join(".env").exists());
    Project
        .copy(&root, &plan.folder, Path::new("web/.env"))
        .unwrap();
    let copied = || fs::read_to_string(plan.folder.join("web/.env")).unwrap();
    assert_eq!(copied(), "KEY=2");
    fs::write(root.join("web/.env"), "KEY=3").unwrap();
    assert!(
        Project
            .copy(&root, &plan.folder, Path::new("web/.env"))
            .is_err()
    );
    assert_eq!(copied(), "KEY=2");
    for outside in ["../x", "/etc/hostname", ""] {
        assert!(
            Project
                .copy(&root, &plan.folder, Path::new(outside))
                .is_err()
        );
    }
}

#[cfg(unix)]
#[test]
fn a_copy_never_goes_through_a_link() {
    use std::os::unix::fs::symlink;
    let (dir, root) = repository();
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret"), "secret").unwrap();
    // The branch holds a link where the open folder has a real folder.
    symlink(&outside, root.join("web")).unwrap();
    commit(&root, "link");
    let plan = create(&root, "agent");
    fs::remove_file(root.join("web")).unwrap();
    fs::create_dir(root.join("web")).unwrap();
    fs::write(root.join("web/.env"), "KEY").unwrap();
    assert!(
        Project
            .copy(&root, &plan.folder, Path::new("web/.env"))
            .is_err()
    );
    assert!(!outside.join(".env").exists());

    symlink(outside.join("secret"), root.join(".env")).unwrap();
    assert!(
        !Project
            .private_files(&root)
            .unwrap()
            .contains(&".env".into())
    );
    assert!(
        Project
            .copy(&root, &plan.folder, Path::new(".env"))
            .is_err()
    );
    assert!(!plan.folder.join(".env").exists());

    // What only its owner reads stays so, and nothing half written is left.
    use std::os::unix::fs::PermissionsExt;
    fs::remove_file(root.join(".env")).unwrap();
    fs::write(root.join(".env"), "KEY").unwrap();
    let only_mine = fs::Permissions::from_mode(0o600);
    fs::set_permissions(root.join(".env"), only_mine).unwrap();
    Project
        .copy(&root, &plan.folder, Path::new(".env"))
        .unwrap();
    let copied = fs::metadata(plan.folder.join(".env")).unwrap();
    assert_eq!(copied.permissions().mode() & 0o777, 0o600);
}

fn not_removed(root: &Path, folder: &Path) -> RemoveError {
    match Project.loss(root, folder) {
        Ok(seen) => Project.remove(root, folder, &seen).unwrap_err(),
        Err(why) => why,
    }
}

#[test]
fn a_file_in_the_folder_of_a_submodule_that_was_not_fetched_is_not_lost() {
    let (_dir, root) = repository();
    let head = git(&root, &["rev-parse", "HEAD"]);
    let link = format!("160000,{head},vendor/lib");
    git(&root, &["update-index", "--add", "--cacheinfo", &link]);
    git(&root, &["commit", "-qm", "link"]);
    // The empty folder itself is no work.
    let empty = create(&root, "empty");
    let seen = Project.loss(&root, &empty.folder).unwrap();
    assert_eq!(Project.remove(&root, &empty.folder, &seen), Ok(()));

    let plan = create(&root, "agent");
    let file = plan.folder.join("vendor/lib/notes.txt");
    fs::write(&file, "mine").unwrap();
    // Git says nothing about it.
    assert_eq!(git(&plan.folder, &["status", "--porcelain"]), "");
    assert_eq!(
        not_removed(&root, &plan.folder),
        RemoveError::Modified(vec!["vendor/lib/notes.txt".into()])
    );
    assert!(file.exists());
}

#[test]
fn a_worktree_inside_another_is_not_removed_with_it() {
    let (_dir, root) = repository();
    let plan = create(&root, "agent");
    let inner = plan.folder.join("target/inner");
    let at = inner.to_str().unwrap();
    git(&root, &["worktree", "add", "-q", "-b", "inner", at]);
    fs::write(inner.join("mine.txt"), "mine").unwrap();
    let RemoveError::Holds(held) = not_removed(&root, &plan.folder) else {
        panic!("another reason");
    };
    assert!(same(&held, &inner) && inner.join("mine.txt").exists());
}

#[test]
fn a_repository_of_its_own_in_an_ignored_folder_is_named() {
    let (_dir, root) = repository();
    let plan = create(&root, "agent");
    let clone = plan.folder.join("target/deep/clone");
    fs::create_dir_all(&clone).unwrap();
    git(&clone, &["init", "--quiet"]);
    let seen = Project.loss(&root, &plan.folder).unwrap();
    assert_eq!(seen.ignored, [PathBuf::from("target/")]);
    assert_eq!(seen.repositories, [Path::new("target/deep/clone")]);
}

#[test]
fn a_hook_that_only_the_start_has_is_announced() {
    let (_dir, root) = repository();
    git(&root, &["config", "core.hooksPath", "./tools/hooks"]);
    git(&root, &["switch", "-qc", "hooked"]);
    fs::create_dir_all(root.join("tools/hooks")).unwrap();
    fs::write(root.join("tools/hooks/post-checkout"), "#!/bin/sh\n").unwrap();
    commit(&root, "hook");
    git(&root, &["switch", "-q", "main"]);
    let hook = |start| Project.plan(&root, "new", Some(start)).unwrap().hook;
    assert!(hook("hooked"));
    assert!(!hook("main"));
}

#[test]
fn in_a_submodule_the_folder_is_beside_it_and_not_among_the_files_of_git() {
    let (dir, root) = repository();
    let outer = resolved(dir.path()).join("outer");
    fs::create_dir(&outer).unwrap();
    git(&outer, &["init", "--quiet"]);
    git(
        &outer,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            root.to_str().unwrap(),
            "lib",
        ],
    );
    let inside = outer.join("lib");
    let plan = Project.plan(&inside, "agent", None).unwrap();
    assert!(same(
        plan.folder.parent().unwrap().parent().unwrap(),
        &outer
    ));
    assert_eq!(plan.folder.file_name().unwrap(), "agent");
    let made = create(&inside, "agent");
    // Also when asked from the new one.
    for from in [&inside, &made.folder] {
        assert!(same(&Project.list(from).unwrap()[0].folder, &inside));
    }
}

#[cfg(unix)]
#[test]
fn only_what_is_whole_and_untracked_is_discarded() {
    use std::{os::unix::fs::PermissionsExt, os::unix::fs::symlink};
    let (_dir, root) = repository();
    symlink("a", root.join(".flint-local")).unwrap();
    commit(&root, "link");
    let tree = create(&root, "w").folder;
    let link = tree.join(".flint-local");
    fs::remove_file(&link).unwrap();
    symlink("b", &link).unwrap();
    assert!(matches!(
        not_removed(&root, &tree),
        RemoveError::Modified(_)
    ));
    // Staged as deleted and still there: Git lists it as tracked and as untracked.
    git(&tree, &["rm", "-q", "--cached", ".flint-local"]);
    assert!(matches!(
        not_removed(&root, &tree),
        RemoveError::Modified(_)
    ));
    assert!(link.is_symlink());
    git(&tree, &["reset", "-q", "--hard"]);

    fs::create_dir_all(tree.join(".atl/bare/objects")).unwrap();
    fs::write(tree.join(".atl/bare/HEAD"), "x").unwrap();
    assert!(matches!(
        not_removed(&root, &tree),
        RemoveError::Modified(_)
    ));
    assert!(tree.join(".atl/bare/HEAD").exists());
    fs::remove_dir_all(tree.join(".atl/bare/objects")).unwrap();

    let stuck = tree.join(".codegraph/stuck");
    fs::create_dir_all(&stuck).unwrap();
    fs::write(stuck.join("x"), "x").unwrap();
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o500)).unwrap();
    let said = format!("{:?}", not_removed(&root, &tree));
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        said.contains("already discarded") && said.contains(".atl/"),
        "{said}"
    );
}
