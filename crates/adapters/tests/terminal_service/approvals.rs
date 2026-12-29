//! Approvals across worktrees and remembered permissions.

use super::*;

/// A repository at `work` with a second worktree of it.
fn two_worktrees(sandbox: &Sandbox) -> (PathBuf, PathBuf) {
    let work = sandbox.work().canonicalize().unwrap();
    let other = work.parent().unwrap().join("other-worktree");
    let git = |arguments: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(&work)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "core.hooksPath=/nowhere"])
            .args(arguments)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&[
        "worktree",
        "add",
        "-q",
        other.to_str().unwrap(),
        "-b",
        "other",
    ]);
    (work, other)
}

#[test]
fn one_approval_covers_every_worktree_until_the_line_changes_or_it_is_removed() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let (work, other) = two_worktrees(&sandbox);

    let id = agents::declare(&me, &work, "test", "touch ran", false, None).unwrap();
    seen.until(&host, "the declaration", |s| commands(s).len() == 1);
    approve(&host, &mut seen, 0);
    // Never declared in the other worktree: it runs there, in its own folder.
    let there = agents::run_command(&me, &other, "test").unwrap();
    assert_ne!(there, id);
    until("the run", || other.join("ran").exists());
    assert!(!work.join("ran").exists());

    for (line, overrides) in [("touch changed", false), ("touch ran", true)] {
        agents::declare(&me, &other, "test", line, overrides, None).unwrap();
        refused(
            agents::run_command(&me, &other, "test"),
            agents::Refused::NotApproved,
        );
    }
    agents::declare(&me, &other, "test", "touch ran", false, None).unwrap();
    until("the run to be over", || {
        agents::listed(&me).unwrap().iter().all(|e| e.run.is_none())
    });
    agents::run_command(&me, &other, "test").unwrap();
    until("it to end", || {
        agents::listed(&me).unwrap().iter().all(|e| e.run.is_none())
    });

    host.send(Command::Commands(CommandAction::Remove(id)));
    seen.until(&host, "the removal", |s| {
        commands(s).len() == 1 && !commands(s)[0].declaration.approved
    });
    refused(
        agents::run_command(&me, &other, "test"),
        agents::Refused::NotApproved,
    );
}

#[test]
fn a_worktree_lists_what_it_inherits_from_its_repository() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let (work, other) = two_worktrees(&sandbox);
    let elsewhere = work.parent().unwrap().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();

    agents::declare_with_args(&me, &work, "test", "touch ran", false, None).unwrap();
    agents::declare(&me, &work, "lint", "true", false, None).unwrap();
    seen.until(&host, "the declarations", |s| commands(s).len() == 2);
    let base = commands(&seen)[0].declaration.clone();
    host.send(Command::Commands(CommandAction::ApproveWithArgs {
        folder: base.folder,
        label: base.label,
        command: base.command,
        overrides: base.overrides,
        kind: base.kind,
    }));
    seen.until(&host, "the approval", |s| {
        commands(s)[0].declaration.approved
    });

    let inherited = |folder: &Path| -> Vec<CommandEntry> {
        let listed = agents::listed_in(&me, folder).unwrap();
        listed
            .into_iter()
            .filter(|e| e.declaration.id == 0)
            .collect()
    };
    // Only what was approved, exactly as it was.
    let there = inherited(&other);
    assert_eq!(there.len(), 1, "{there:?}");
    let declared = &there[0].declaration;
    assert_eq!(declared.folder, other);
    assert_eq!(declared.label, "test");
    assert_eq!(declared.command, "touch ran");
    assert!(declared.allow_args && declared.approved);
    // Looking declares nothing, and a folder of no repository inherits nothing.
    assert_eq!(agents::listed(&me).unwrap().len(), 2);
    assert!(inherited(&elsewhere).is_empty());
    assert!(inherited(&work).is_empty());

    // Its own declaration takes precedence.
    agents::declare(&me, &other, "test", "true", false, None).unwrap();
    assert!(inherited(&other).is_empty());
}

#[test]
fn removing_takes_the_approval_back_when_a_covered_worktree_is_gone() {
    // The entry removed is the one of the deleted worktree, then the one that stayed.
    for remove_gone in [true, false] {
        let mut sandbox = Sandbox::new();
        let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
        let me = inside(1);
        let (work, other) = two_worktrees(&sandbox);
        let id = agents::declare(&me, &work, "test", "touch ran", false, None).unwrap();
        seen.until(&host, "the declaration", |s| commands(s).len() == 1);
        approve(&host, &mut seen, 0);
        let there = agents::run_command(&me, &other, "test").unwrap();
        until("it to end", || {
            agents::listed(&me).unwrap().iter().all(|e| e.run.is_none())
        });

        fs::remove_dir_all(&other).unwrap();
        let removed = if remove_gone { there } else { id };
        host.send(Command::Commands(CommandAction::Remove(removed)));
        seen.until(&host, "the removal", |s| commands(s).len() == 1);
        fs::create_dir_all(&other).unwrap();
        refused(
            agents::run_command(&me, if remove_gone { &work } else { &other }, "test"),
            agents::Refused::NotApproved,
        );
    }
}

#[test]
fn a_removed_worktree_loses_its_commands_and_leaves_the_others_the_approval() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let (work, other) = two_worktrees(&sandbox);
    agents::declare(&me, &work, "lint", "true", false, None).unwrap();
    agents::declare(&me, &other, "test", "true", false, None).unwrap();
    seen.until(&host, "the declarations", |s| commands(s).len() == 2);
    approve(&host, &mut seen, 1);

    // A folder that is not absolute names nothing: every path starts with the empty one.
    for folder in ["", "gone"] {
        assert!(agents::forget_commands(&me, Path::new(folder)).is_err());
    }
    assert_eq!(agents::listed(&me).unwrap().len(), 3);
    // Nothing is pruned of a folder that is there.
    assert_eq!(agents::forget_commands(&me, &other).unwrap(), (0, 0));
    fs::remove_dir_all(&other).unwrap();
    assert_eq!(agents::forget_commands(&me, &other).unwrap(), (1, 0));
    // The approval had spread to the other worktree that declares commands: that one stays.
    let left = agents::listed(&me).unwrap();
    assert!(
        left.iter().all(|e| e.declaration.folder == work),
        "{left:?}"
    );
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left[1].declaration.approved);
}

#[test]
fn yolo_is_turned_on_by_a_window_alone_and_ends_with_it() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    agents::declare(&me, &work, "test", "touch ran", false, None).unwrap();
    host.send(Command::Commands(CommandAction::Yolo(true)));
    seen.until(&host, "yolo", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Yolo(true)))
    });
    agents::run_command(&me, &work, "test").unwrap();
    until("the run", || work.join("ran").exists());
    assert!(!agents::listed(&me).unwrap()[0].declaration.approved);

    drop(host);
    until("yolo to end with its window", || {
        matches!(
            agents::run_command(&me, &work, "test"),
            Err(agents::Error::Spawn(agents::Refused::NotApproved))
        )
    });
}

#[test]
fn accepting_edits_and_allowing_all_are_remembered_after_a_restart() {
    let sandbox = Sandbox::new().with_fake_acp();
    let restored = |seen: &mut Seen, host: &Host| {
        seen.until(host, "the levels", |s| {
            s.updates
                .iter()
                .any(|u| matches!(u, Update::AcceptEdits(_)))
        });
        (
            seen.updates
                .iter()
                .any(|u| matches!(u, Update::AcceptEdits(true))),
            seen.updates.iter().any(|u| matches!(u, Update::Yolo(true))),
        )
    };
    {
        let (host, mut seen) = started(&sandbox);
        host.send(Command::Commands(CommandAction::AcceptEdits(true)));
        host.send(Command::Commands(CommandAction::Yolo(true)));
        seen.until(&host, "allow all", |s| {
            s.updates.iter().any(|u| matches!(u, Update::Yolo(true)))
        });
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    assert_eq!(restored(&mut seen, &host), (true, true));
    host.send(Command::Show(Some(1)));
    agent(
        &host,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: sandbox.work(),
            agent: Agent::ClaudeCode,
            first: None,
            tuning: Default::default(),
            resume: None,
            profile: None,
        },
    );
    seen.reaches(&host, "everything allowed", |c| {
        c.options.mode.as_deref() == Some("yolo")
    });
    // What was chosen under it is still chosen.
    host.send(Command::Commands(CommandAction::Yolo(false)));
    seen.reaches(&host, "edits accepted", |c| {
        c.options.mode.as_deref() == Some("acceptEdits")
    });
}
