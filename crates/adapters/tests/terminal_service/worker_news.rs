//! What is told about workers, and what the user turned off.

use super::*;

#[test]
fn an_agent_that_leaves_its_shell_open_is_news_once() {
    for last in ["working", "error", "done", "idle"] {
        let mut sandbox = Sandbox::new();
        let steps = format!("say working\nafter go\nsay {last}\nsleep 1\nexit 1");
        let (host, mut seen, inside, folder) = worker(&mut sandbox, &steps);
        let news = || agents::news(&inside(1)).unwrap().workers[0].clone();
        seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
        assert!(!news().fresh, "{last}");
        fs::write(folder.join("go"), "").unwrap();
        seen.until(&host, "the agent leaving", |s| s.agent(2).is_none());
        let worker = news();
        assert!(worker.fresh, "{last}");
        assert_eq!(worker.state, agents::WorkerState::Left, "{last}");
        assert!(!news().fresh, "{last}");
        for tab in [1, 2] {
            host.send(Command::Close { tab });
        }
    }
}

#[test]
fn an_agent_that_goes_idle_keeps_the_news_not_yet_heard() {
    let mut sandbox = Sandbox::new();
    let steps = "say working\nafter go\nsay done\nsleep 1\nsay idle\nsleep 30";
    let (host, mut seen, inside, folder) = worker(&mut sandbox, steps);
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    fs::write(folder.join("go"), "").unwrap();
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Done));
    seen.says(&host, 2, Agent::ClaudeCode, None);
    assert!(agents::news(&inside(1)).unwrap().workers[0].fresh);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn a_reported_turn_that_ends_in_error_does_not_silence_the_next_one() {
    let mut sandbox = Sandbox::new();
    let steps = "say working\nafter end\nsay error\nafter again\nsay working\nsleep 1\n\
                 say done\nsleep 30";
    let (host, mut seen, inside, folder) = worker(&mut sandbox, steps);
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    agents::report(&inside(2), "done").unwrap();
    fs::write(folder.join("end"), "").unwrap();
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Error));
    assert!(agents::news(&inside(1)).unwrap().workers[0].fresh);
    fs::write(folder.join("again"), "").unwrap();
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Done));
    assert!(agents::news(&inside(1)).unwrap().workers[0].fresh);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn an_orchestrator_is_refused_what_the_user_turned_off() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    let task = sandbox.work().join("task.md");
    switched_off(&sandbox, "spawn=off\n");
    for refused in [
        agents::ready(&inside(1), &task),
        agents::spawn(&inside(1), &folder, &task).map(drop),
    ] {
        assert!(
            matches!(
                refused,
                Err(agents::Error::Spawn(agents::Refused::SpawnOff))
            ),
            "{refused:?}"
        );
    }
    // Read at each request: nothing has to restart.
    switched_off(&sandbox, "close=off\n");
    agents::spawn(&inside(1), &folder, &task).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
    for target in [None, Some(folder.as_path())] {
        let closed = agents::close(&inside(1), target);
        assert!(
            matches!(closed, Err(agents::Error::Spawn(agents::Refused::CloseOff))),
            "{closed:?}"
        );
    }
    assert_eq!(agents::news(&inside(1)).unwrap().closable, 0);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn with_notifications_off_nothing_is_typed_to_the_orchestrator() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    switched_off(&sandbox, "notify=off\n");
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    it.holds("");
    // The report was not lost.
    switched_off(&sandbox, "");
    it.holds(&it.told());
}

#[test]
fn a_subagent_has_its_own_sound_when_there_is_no_window() {
    let mut sandbox = Sandbox::new();
    let root = sandbox.root.path().to_owned();
    let played = root.join("played");
    let [main, worker] = ["main.oga", "worker.oga"].map(|name| root.join(name));
    for sound in [&main, &worker] {
        fs::write(sound, b"ding").unwrap();
    }
    fs::create_dir_all(root.join("h/.config/pr00fview")).unwrap();
    fs::write(
        root.join("h/.config/pr00fview/sounds"),
        format!(
            "finished={}\nsubagent.finished={}\n",
            main.display(),
            worker.display()
        ),
    )
    .unwrap();
    let player = root.join("pw-play");
    fs::write(
        &player,
        format!("#!/bin/sh\necho \"$1\" >>{}\n", played.display()),
    )
    .unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
    // `boss` puts its own folder first in PATH.
    let bin = root.join("players");
    fs::create_dir(&bin).unwrap();
    fs::rename(player, bin.join("pw-play")).unwrap();
    let path = format!(
        "{}:{}:/usr/bin:/bin",
        root.join("bin").display(),
        bin.display()
    );
    let (host, mut seen, inside) = boss_with_path(
        &mut sandbox,
        "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
         say working\nwhile [ ! -e go ]; do sleep 0.05; done\nsay done\nsleep 30\n",
        &path,
    );
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    drop(host);
    until("no window", || agents::ready(&inside(1), &folder).is_err());
    fs::write(folder.join("go"), "").unwrap();
    until("the sound", || {
        fs::read_to_string(&played).is_ok_and(|p| p == format!("{}\n", worker.display()))
    });
    let (_, host) = sandbox.window("c");
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn status_tells_what_a_worker_runs_without_its_helpers_and_takes_no_news() {
    let mut sandbox = Sandbox::new();
    // Helpers start with the agent, one of them running a command much later. Commands come
    // well after it, one with a name the system cuts in the middle of a letter: a copy of the
    // shell, since a copy of a multicall `sleep` refuses to run under another name.
    let steps = "say working\nsleep 31 &\nsh -c 'sleep 8; sleep 43; :' &\nsleep 7\n\
                 sh -c 'sleep 42; :' &\ncp /bin/sh abcdefghijklmnñ\nmkfifo never\n\
                 ./abcdefghijklmnñ -c 'read x' <>never &\nwait";
    let (host, mut seen, inside, folder) = worker(&mut sandbox, steps);
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    agents::report(&inside(2), "half way").unwrap();
    let status = || agents::status(&inside(1), None).unwrap().remove(0);
    let commands = || match status().commands {
        agents::Commands::Running { list, helpers, .. } => (list, helpers),
        other => panic!("{other:?}"),
    };
    until("the commands", || {
        let list = commands().0;
        ["sleep 42", "sleep 43", "./abcdefghijklmnñ -c read x"]
            .iter()
            .all(|wanted| list.iter().any(|p| p.command == *wanted))
    });
    let (list, helpers) = commands();
    let seen_commands: Vec<_> = list.iter().map(|p| (p.depth, p.command.as_str())).collect();
    assert_eq!(
        seen_commands,
        [
            (0, "sleep 43"),
            (0, "sh -c sleep 42; :"),
            (1, "sleep 42"),
            (0, "./abcdefghijklmnñ -c read x"),
        ]
    );
    assert_eq!(helpers, 2);
    assert!(list.iter().all(|p| p.elapsed < Duration::from_secs(20)));
    assert!(list.iter().all(|p| p.cpu < Duration::from_secs(2)));
    let worker = status();
    assert_eq!(worker.folder, folder);
    assert_eq!(worker.tab, Some(2));
    assert_eq!(
        worker.state,
        agents::WorkerState::Running(Some(Activity::Working))
    );
    let since = worker.since.unwrap();
    assert!((5..60).contains(&since.as_secs()), "{since:?}");
    assert!(worker.quiet.unwrap() >= Duration::from_secs(5));
    assert_eq!(agents::status(&inside(1), Some(&folder)).unwrap().len(), 1);
    // Only the caller's workers.
    assert!(agents::status(&inside(2), None).unwrap().is_empty());
    assert!(matches!(
        agents::status(&inside(2), Some(&folder)),
        Err(agents::Error::Spawn(agents::Refused::NotWorker))
    ));
    let news = agents::news(&inside(1)).unwrap();
    assert_eq!(news.reports.len(), 1);
    assert!(news.workers[0].since >= Duration::from_secs(5));
    // A window is told the same of the tabs it asks about; one without a terminal is left out.
    host.send(Command::Processes(vec![2, 99]));
    let told = |seen: &Seen| {
        seen.updates.iter().find_map(|u| match u {
            Update::Processes(found) => Some(found.clone()),
            _ => None,
        })
    };
    seen.until(&host, "the processes", |s| told(s).is_some());
    let found = told(&seen).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, 2);
    assert!(matches!(
        &found[0].1,
        agents::Commands::Running { list, .. } if list.iter().any(|p| p.command == "sleep 43")
    ));
    // Command lines may hold secrets: a client that is not a window is told nothing of them.
    let terminal = inside(1)[OsStr::new(TERMINAL_VARIABLE)].clone();
    let list = terminal
        .to_str()
        .unwrap()
        .split_once(':')
        .unwrap()
        .1
        .to_owned();
    let ask = r#"{"do":"processes","tabs":[2]}"#;
    let mut client = UnixStream::connect(sandbox.socket()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    frame(&mut client, &format!(r#"{{"hello":2,"list":"{list}"}}"#));
    assert!(read_reply(&mut client).contains("welcome"));
    frame(&mut client, ask);
    let answered = |client: &mut UnixStream| {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let reply = read_reply(client);
            if reply.is_empty() || reply.contains("\"processes\"") {
                return reply;
            }
        }
        String::new()
    };
    assert_eq!(answered(&mut client), "");
    // The same question, once it is a window, is answered: the message was a good one.
    frame(&mut client, r#"{"do":"list"}"#);
    frame(&mut client, ask);
    let reply = answered(&mut client);
    assert!(reply.contains("sleep 43"), "{reply}");
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn a_dismissal_reaches_only_its_list_and_ends_when_the_tab_is_asked_for_again() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
    agents::close(&inside(1), Some(&folder)).unwrap();
    drop(host);
    let dismissed = |s: &Seen| s.updates.iter().any(|u| matches!(u, Update::Dismiss(_)));
    let launch = |tab| Command::Launch {
        tab,
        cwd: folder.clone(),
    };

    let (_, other) = sandbox.window("zz");
    other.send(Command::Connect);
    other.send(launch(9));
    let mut others = Seen::default();
    other.send(Command::Connect);
    others.until(&other, "the other list", |s| {
        s.state(9) == Some(TabState::Live)
    });
    assert!(!dismissed(&others));

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the dismissal", dismissed);
    host.send(launch(2));
    seen.until(&host, "tab 2 again", |s| s.state(2) == Some(TabState::Live));
    drop(host);

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    host.send(launch(3));
    let mut seen = Seen::default();
    seen.until(&host, "the new window", |s| {
        s.state(3) == Some(TabState::Live)
    });
    assert!(!dismissed(&seen));
    for tab in [1, 2, 3] {
        host.send(Command::Close { tab });
    }
    other.send(Command::Close { tab: 9 });
}
