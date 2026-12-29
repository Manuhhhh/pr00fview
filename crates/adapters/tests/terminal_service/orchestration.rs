//! Spawning workers, their state and the orchestrator.

use super::*;

#[test]
fn an_agent_spawns_a_worker_hears_its_report_and_learns_that_it_left() {
    let mut sandbox = Sandbox::new();
    let work = sandbox.work();
    let bin = sandbox.root.path().join("bin");
    let folder = work.join("feature");
    for new in [&bin, &folder] {
        fs::create_dir(new).unwrap();
    }
    prompted_agent(&bin, "claude");
    sandbox.env.insert(
        "PATH".into(),
        format!("{}:/usr/bin:/bin", bin.display()).into(),
    );
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let me = fs::read_to_string(work.join("me")).unwrap();
    let (_, list) = me.split_once(':').unwrap();
    let inside = |tab: u64| {
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    let boss = inside(1);
    let task = work.join("task.md");

    agents::ready(&boss, &task).unwrap();
    // Said before anything is created for it.
    assert!(matches!(
        agents::ready(&boss, &work.join("it's.md")),
        Err(agents::Error::Spawn(agents::Refused::UnsafePath))
    ));
    // It would be read by the shell.
    assert!(matches!(
        agents::spawn(&boss, &folder, &work.join("$(x).md")),
        Err(agents::Error::Spawn(agents::Refused::UnsafePath))
    ));
    agents::spawn(&boss, &folder, &task).unwrap();
    seen.until(&host, "the request for a terminal", |s| {
        s.updates.iter().any(|u| {
            matches!(u, Update::Spawn { folder: f, name, spawner: Some(1), agent: None }
                    if *f == folder && name == "feature")
        })
    });
    assert_eq!(agents::news(&boss).unwrap().workers[0].tab, None);
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    let prompt = format!("Read {} and do the task it describes.", task.display());
    until("the prompt", || {
        fs::read_to_string(folder.join("got")).is_ok_and(|got| got == prompt)
    });

    assert!(matches!(
        agents::report(&boss, "mine"),
        Err(agents::Error::Spawn(agents::Refused::NotSpawned))
    ));
    agents::report(&inside(2), "done\x1b[2J").unwrap();
    let news = agents::news(&boss).unwrap();
    assert_eq!(news.reports, [(folder.clone(), "done[2J".to_owned())]);
    assert_eq!(news.workers[0].tab, Some(2));
    // Told once.
    assert!(agents::news(&boss).unwrap().reports.is_empty());

    host.send(Command::Close { tab: 2 });
    until("the worker leaving", || {
        let news = agents::news(&boss).unwrap();
        news.workers
            .iter()
            .any(|w| w.state == agents::WorkerState::Gone && w.fresh)
    });
    assert!(agents::news(&boss).unwrap().workers.is_empty());

    drop(host);
    until("no window", || {
        matches!(
            agents::ready(&boss, &task),
            Err(agents::Error::Spawn(agents::Refused::NoWindow))
        )
    });
}

#[test]
fn a_worker_whose_shell_never_started_is_gone_and_nothing_is_typed_later() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\n>got\nsleep 30\n");
    let folder = sandbox.work().join("late");
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.until(&host, "the failure", |s| {
        s.state(2) == Some(TabState::Interrupted)
    });
    let news = agents::news(&inside(1)).unwrap();
    assert_eq!(news.workers[0].state, agents::WorkerState::Gone);
    assert!(news.workers[0].fresh);

    fs::create_dir(&folder).unwrap();
    open(&host, &mut seen, 3, &folder);
    run(&host, "echo mine-$((1+1))");
    seen.shows(&host, "mine-2");
    assert!(!folder.join("got").exists());
    for tab in [1, 3] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn a_turn_that_ends_after_its_report_says_nothing_new() {
    let mut sandbox = Sandbox::new();
    let (host, _, inside) = boss(
        &mut sandbox,
        "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
         say working\nwhile [ ! -e go ]; do sleep 0.05; done\nsay done\nsleep 30\n",
    );
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    let state = |activity| agents::WorkerState::Running(Some(activity));
    let worker = || agents::news(&inside(1)).unwrap().workers[0].clone();
    until("it working", || worker().state == state(Activity::Working));
    agents::report(&inside(2), "done").unwrap();
    assert_eq!(agents::news(&inside(1)).unwrap().reports.len(), 1);
    fs::write(folder.join("go"), "").unwrap();
    let mut last = worker();
    until("its turn ending", || {
        last = worker();
        last.state == state(Activity::Done)
    });
    assert!(!last.fresh);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn the_turn_after_a_report_is_news_even_if_nobody_saw_the_first_one_end() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(
        &mut sandbox,
        "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
         after() { while [ ! -e \"$1\" ]; do sleep 0.05; done; }\n\
         say working\nafter end\nsay done\nafter again\nsay working\nsleep 1\nsay done\n\
         sleep 30\n",
    );
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    // Only the window watches: the orchestrator does not ask while the turns end.
    let ends = |seen: &Seen| {
        seen.updates
            .iter()
            .filter(
                |u| matches!(u, Update::Agent(2, Some(p)) if p.activity == Some(Activity::Done)),
            )
            .count()
    };
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    agents::report(&inside(2), "done").unwrap();
    assert_eq!(agents::news(&inside(1)).unwrap().reports.len(), 1);
    fs::write(folder.join("end"), "").unwrap();
    seen.until(&host, "the reported turn ending", |s| ends(s) == 1);
    fs::write(folder.join("again"), "").unwrap();
    seen.until(&host, "the next turn ending", |s| ends(s) == 2);
    assert!(agents::news(&inside(1)).unwrap().workers[0].fresh);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

/// A worker that keeps its process id, works until `go` is written in its folder and then ends
/// its turn. With `die`, its shell is killed instead.
const WORKER: &str = "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
    echo $$ >pid\nsay working\n\
    while [ ! -e go ]; do [ -e die ] && kill -KILL $PPID; sleep 0.05; done\n\
    say done\nsleep 30\n";

#[test]
fn an_orchestrator_closes_only_its_own_workers_and_never_a_busy_one() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, WORKER);
    let work = sandbox.work();
    let boss = inside(1);
    let folders = ["reported", "silent", "ended"].map(|name| work.join(name));
    for (tab, folder) in (2..).zip(&folders) {
        fs::create_dir(folder).unwrap();
        agents::spawn(&boss, folder, &work.join("task.md")).unwrap();
        host.send(Command::Launch {
            tab,
            cwd: folder.clone(),
        });
    }
    let [reported, silent, ended] = &folders;
    let state = |folder: &Path| {
        let news = agents::news(&boss).unwrap();
        let worker = news.workers.iter().find(|w| w.folder == folder);
        worker.map(|w| w.state)
    };
    let running = |activity| Some(agents::WorkerState::Running(Some(activity)));
    until("them working", || {
        [reported, silent]
            .iter()
            .all(|f| state(f) == running(Activity::Working))
    });
    let refused = |env: &Env, folder: &Path, why| {
        let closed = agents::close(env, Some(folder));
        assert!(
            matches!(closed, Err(agents::Error::Spawn(r)) if r == why),
            "{closed:?}"
        );
    };

    agents::report(&inside(2), "the result").unwrap();
    // Its turn is not over.
    assert!(agents::close(&boss, None).unwrap().folders.is_empty());
    refused(&boss, reported, agents::Refused::Working);
    // Neither another terminal nor a worker may close it.
    refused(&inside(3), reported, agents::Refused::NotWorker);
    assert!(agents::close(&inside(3), None).unwrap().folders.is_empty());

    fs::write(reported.join("go"), "").unwrap();
    fs::write(ended.join("die"), "").unwrap();
    until("the shell ending", || {
        seen.updates.extend(host.poll());
        matches!(seen.state(4), Some(TabState::Ended(_)))
    });
    // Listed once, and it can still be closed.
    until("the turn ending", || {
        state(reported) == running(Activity::Done)
    });
    let news = agents::news(&boss).unwrap();
    assert_eq!(news.closable, 2);
    assert!(news.workers.iter().all(|w| w.folder != *ended));

    // The report that nobody read yet stays.
    agents::report(&inside(2), "the last one").unwrap();
    let pid = fs::read_to_string(reported.join("pid")).unwrap();
    let closed = agents::close(&boss, None).unwrap();
    assert_eq!(closed.folders, [reported.clone(), ended.clone()]);
    assert_eq!(closed.unread, 1);
    seen.until(&host, "the rows going", |s| {
        [2, 4].iter().all(|tab| {
            s.updates
                .iter()
                .any(|u| matches!(u, Update::Dismiss(t) if t == tab))
        })
    });
    until("its process ending", || {
        !Path::new("/proc").join(pid.trim()).exists()
    });
    assert!(reported.is_dir());
    let news = agents::news(&boss).unwrap();
    assert_eq!(
        news.reports,
        [(reported.clone(), "the last one".to_owned())]
    );
    assert_eq!(news.closable, 0);
    assert_eq!(news.workers.len(), 1);

    // One that did not report is closed only when it is named and its turn is over.
    fs::write(silent.join("go"), "").unwrap();
    until("its turn ending", || {
        state(silent) == running(Activity::Done)
    });
    assert!(agents::close(&boss, None).unwrap().folders.is_empty());
    assert_eq!(
        agents::close(&boss, Some(silent)).unwrap().folders,
        std::slice::from_ref(silent)
    );
    refused(&boss, silent, agents::Refused::NotWorker);
    assert!(agents::news(&boss).unwrap().workers.is_empty());
    host.send(Command::Close { tab: 1 });
}

#[test]
fn a_worker_that_waits_for_the_user_or_never_started_is_told_apart() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(
        &mut sandbox,
        "#!/bin/sh\nprintf '\\033]7501;state=blocked\\033\\\\'\nsleep 30\n",
    );
    let work = sandbox.work();
    let boss = inside(1);
    let folder = work.join("asks");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&boss, &folder, &work.join("task.md")).unwrap();
    let close = || agents::close(&boss, Some(&folder));
    assert!(matches!(
        close(),
        Err(agents::Error::Spawn(agents::Refused::Starting))
    ));
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    // Asked about, not closed: before it says anything, naming it would close it.
    until("its question", || {
        agents::news(&boss).unwrap().workers[0].state
            == agents::WorkerState::Running(Some(Activity::AwaitingReply))
    });
    assert!(matches!(
        close(),
        Err(agents::Error::Spawn(agents::Refused::Awaiting))
    ));

    // Its folder does not exist: the row the window keeps for it is closed too.
    let late = work.join("late");
    agents::spawn(&boss, &late, &work.join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 3,
        cwd: late.clone(),
    });
    seen.until(&host, "the failure", |s| {
        s.state(3) == Some(TabState::Interrupted)
    });
    assert_eq!(agents::close(&boss, None).unwrap().folders, [late]);
    seen.until(&host, "the row going", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Dismiss(3)))
    });
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}
