//! Declared commands and their approval.

use super::*;

#[test]
fn a_declared_folder_is_resolved_and_a_log_that_grows_without_end_is_emptied() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    let link = work.join("link");
    std::os::unix::fs::symlink(".", &link).unwrap();
    let line = "head -c 40000000 /dev/zero; touch printed; sleep 30";

    let id = agents::declare(&me, &link.join("."), "test", line, false, None).unwrap();
    seen.until(&host, "the declaration", |s| commands(s).len() == 1);
    assert_eq!(commands(&seen)[0].declaration.folder, work);

    approve(&host, &mut seen, 0);
    assert_eq!(agents::run_command(&me, &link, "test").unwrap(), id);
    until("the output", || work.join("printed").exists());
    let log = agents::listed(&me).unwrap()[0].log.clone().unwrap();
    until("the log to be emptied", || {
        let text = fs::read(&log).unwrap();
        text.len() <= 16 << 20 && text.windows(11).any(|w| w == b"was emptied")
    });
    agents::stop_command(&me, id).unwrap();
}

#[test]
fn a_command_added_in_a_window_is_listed_approved() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, _) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    host.send(Command::Commands(CommandAction::Add {
        folder: sandbox.work(),
        label: "docs".into(),
        command: "true".into(),
        kind: pr00fview_core::domain::commands::Kind::Build,
    }));
    seen.until(&host, "the command", |s| {
        commands(s).iter().any(|e| e.declaration.approved)
    });
}

#[test]
fn redundant_flint_command_points_to_the_existing_label() {
    let mut sandbox = Sandbox::new();
    let (_host, _seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    agents::declare_with_args(&me, &work, "suite", "/tools/flint test", false, None).unwrap();
    let err =
        agents::declare(&me, &work, "one", "/tools/flint test --locked", false, None).unwrap_err();
    assert!(format!("{err:?}").contains("command run suite --wait --"));
    let entries = agents::listed(&me).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(!entries[0].declaration.approved);
}

#[test]
fn reusable_command_runs_literal_arguments_and_can_run_without_them() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    let base = "echo fixed";
    agents::declare_with_args(&me, &work, "test", base, false, None).unwrap();
    seen.until(&host, "the base", |s| {
        commands(s)
            .first()
            .is_some_and(|e| e.declaration.allow_args)
    });
    let told = |s: &Seen| {
        let lists = s.updates.iter();
        lists.filter(|u| matches!(u, Update::Commands(..))).count()
    };
    let before = told(&seen);
    send_approval(&host, &commands(&seen)[0]);
    seen.until(&host, "the answer", |s| told(s) > before);
    refused(
        agents::run_command(&me, &work, "test"),
        agents::Refused::NotApproved,
    );
    host.send(Command::Commands(CommandAction::ApproveWithArgs {
        folder: work.clone(),
        label: "test".into(),
        command: base.into(),
        overrides: false,
        kind: Kind::Test,
    }));
    seen.until(&host, "approval with arguments", |s| {
        commands(s)[0].declaration.approved
    });
    let args = vec!["a b".into(), "".into(), "$(touch ran)".into()];
    agents::run_command_with_args(&me, &work, "test", &args).unwrap();
    seen.until(&host, "literal arguments", |s| {
        commands(s)[0].declaration.last.is_some()
    });
    let entry = &agents::listed(&me).unwrap()[0];
    assert_eq!(entry.declaration.args, args);
    let log = entry.log.as_ref().unwrap();
    assert_eq!(
        fs::read_to_string(log).unwrap(),
        "fixed a b  $(touch ran)\n"
    );
    assert!(!work.join("ran").exists());
    agents::run_command(&me, &work, "test").unwrap();
    seen.until(&host, "no arguments", |s| {
        let entry = &commands(s)[0];
        entry.run.is_none() && entry.declaration.args.is_empty() && entry.declaration.last.is_some()
    });
    assert_eq!(fs::read_to_string(log).unwrap(), "fixed\n");
}

#[test]
fn a_declared_command_runs_only_as_the_user_approved_it() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    let ran = work.join("ran");
    let line = "echo said-$((2+3)); touch ran";

    let id = agents::declare(&me, &work, "test", line, false, None).unwrap();
    refused(
        agents::run_command(&me, &work, "test"),
        agents::Refused::NotApproved,
    );
    seen.until(&host, "the declaration", |s| commands(s).len() == 1);
    assert!(!commands(&seen)[0].declaration.approved);
    assert!(!ran.exists());

    approve(&host, &mut seen, 0);
    // Approving runs nothing.
    assert!(!ran.exists());
    assert_eq!(agents::run_command(&me, &work, "test").unwrap(), id);
    seen.until(&host, "its end", |s| {
        matches!(commands(s)[0].declaration.last, Some(Outcome::Passed(_)))
    });
    assert!(ran.exists());
    let listed = agents::listed(&me).unwrap();
    let log = listed[0].log.clone().unwrap();
    assert!(log.starts_with(sandbox.root.path()));
    assert_eq!(fs::read_to_string(log).unwrap(), "said-5\n");
    assert!(listed[0].declaration.longest.is_some());

    // Changed: asked again, and the old yes does not cover it.
    agents::declare(&me, &work, "test", "touch other", false, None).unwrap();
    refused(
        agents::run_command(&me, &work, "test"),
        agents::Refused::NotApproved,
    );
    refused(
        agents::declare(&me, &work, "test", "a\nb", false, None),
        agents::Refused::InvalidCommand,
    );
    assert!(!work.join("other").exists());

    // Turned off: nothing is declared or run.
    switched_off(&sandbox, "commands=off\n");
    refused(
        agents::declare(&me, &work, "lint", "true", false, None),
        agents::Refused::CommandsOff,
    );
    refused(
        agents::run_command(&me, &work, "test"),
        agents::Refused::CommandsOff,
    );
    switched_off(&sandbox, "");

    // Kept for the next service: the declaration and whether it was approved.
    host.send(Command::Close { tab: 1 });
    drop(host);
    until("the service to leave", || sandbox.services().is_empty());
    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "what was stored", |s| {
        commands(s)
            .first()
            .is_some_and(|e| e.declaration.command == "touch other" && !e.declaration.approved)
    });
}

#[test]
fn past_its_limit_the_orchestrator_is_told_and_nothing_stops_until_it_says() {
    let mut sandbox = Sandbox::new();
    let config = sandbox.root.path().join("h/.config/pr00fview");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("command-limit"), "margin=20\nfloor=1\n").unwrap();
    let mut it = Orchestrator::new(&mut sandbox);
    let folder = it.folder.canonicalize().unwrap();
    // As long as the file says: quick to be measured, then hung.
    fs::write(folder.join("how-long"), "0").unwrap();
    let id = agents::declare(
        &it.worker,
        &folder,
        "test",
        "sleep $(cat how-long)",
        false,
        None,
    )
    .unwrap();
    it.seen
        .until(&it.host, "the declaration", |s| !commands(s).is_empty());
    approve(&it.host, &mut it.seen, 0);
    agents::run_command(&it.worker, &folder, "test").unwrap();
    it.seen.until(&it.host, "a passing run", |s| {
        commands(s)[0].declaration.longest.is_some()
    });

    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    fs::write(folder.join("how-long"), "60").unwrap();
    agents::run_command(&it.worker, &folder, "test").unwrap();
    refused(
        agents::run_command(&it.worker, &folder, "test"),
        agents::Refused::BusyCommand,
    );
    until("the line", || {
        it.got().contains("pr00fview --agents command")
    });
    assert!(it.got().contains(&format!("Command {id} ")), "{}", it.got());
    // Its text is not typed to anyone: an agent wrote it.
    assert!(!it.got().contains("how-long"));
    let news = agents::news(&it.boss).unwrap();
    assert_eq!(news.overdue.len(), 1);
    let run = news.overdue[0].run.as_ref().unwrap();
    assert!(run.running && run.overdue && run.elapsed >= Duration::from_secs(1));
    assert!(run.cpu.is_some());
    // Told once, and still running.
    assert!(agents::news(&it.boss).unwrap().overdue.is_empty());
    assert!(agents::listed(&it.boss).unwrap()[0].run.is_some());

    agents::stop_command(&it.boss, id).unwrap();
    it.seen.until(&it.host, "the stop", |s| {
        matches!(commands(s)[0].declaration.last, Some(Outcome::Stopped(_)))
    });
}

#[test]
fn a_change_while_it_runs_leaves_the_running_line_shown_as_running() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    let id = agents::declare(&me, &work, "test", "sleep 5", false, None).unwrap();
    seen.until(&host, "the declaration", |s| commands(s).len() == 1);
    approve(&host, &mut seen, 0);
    agents::run_command(&me, &work, "test").unwrap();
    seen.until(&host, "it running", |s| commands(s)[0].run.is_some());

    agents::declare(&me, &work, "test", "echo NEW", false, None).unwrap();
    let listed = agents::listed(&me).unwrap();
    let shown: Vec<_> = listed
        .iter()
        .map(|e| {
            let declared = &e.declaration;
            let running = e.run.is_some_and(|r| r.running);
            (declared.command.as_str(), declared.approved, running)
        })
        .collect();
    assert_eq!(shown, [("sleep 5", true, true), ("echo NEW", false, false)]);
    assert_eq!(listed[1].log, None);

    agents::stop_command(&me, id).unwrap();
    seen.until(&host, "its end", |s| {
        commands(s).len() == 1 && commands(s)[0].run.is_none()
    });
    assert_eq!(commands(&seen)[0].declaration.command, "echo NEW");
}

#[test]
fn only_who_asked_and_its_orchestrator_stop_a_command_and_the_user_always() {
    let mut sandbox = Sandbox::new();
    let it = &mut Orchestrator::new(&mut sandbox);
    let folder = it.folder.canonicalize().unwrap();
    let id = agents::declare(&it.boss, &folder, "watch", "sleep 60", false, None).unwrap();
    it.seen
        .until(&it.host, "the declaration", |s| !commands(s).is_empty());
    approve(&it.host, &mut it.seen, 0);
    agents::run_command(&it.boss, &folder, "watch").unwrap();
    // The worker neither asked nor spawned who did.
    refused(
        agents::stop_command(&it.worker, id),
        agents::Refused::NotYourCommand,
    );
    it.seen
        .until(&it.host, "it running", |s| commands(s)[0].run.is_some());
    it.host.send(Command::Commands(CommandAction::Stop(id)));
    it.seen.until(&it.host, "the stop", |s| {
        matches!(commands(s)[0].declaration.last, Some(Outcome::Stopped(_)))
    });

    // The footer button asks the same way, with nobody to have stopped it but the user.
    it.host.send(Command::Commands(CommandAction::Run {
        folder: folder.clone(),
        label: "watch".into(),
    }));
    it.seen
        .until(&it.host, "it running", |s| commands(s)[0].run.is_some());
    refused(
        agents::stop_command(&it.boss, id),
        agents::Refused::NotYourCommand,
    );
    // With the window's list, the service must not wait for it to leave.
    it.host.send(Command::Commands(CommandAction::Stop(id)));
    it.seen
        .until(&it.host, "its end", |s| commands(s)[0].run.is_none());
    it.host.send(Command::Commands(CommandAction::Remove(id)));
    it.seen
        .until(&it.host, "it gone", |s| commands(s).is_empty());
}
