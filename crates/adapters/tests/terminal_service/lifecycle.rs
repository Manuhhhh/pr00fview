//! Starting, reconnecting, closing and versions of the service.

use super::*;

#[test]
fn a_shell_is_told_to_wait_only_while_nothing_runs_in_it() {
    let mut sandbox = Sandbox::new();
    // One that edits its line, and takes its time to be ready for the first.
    sandbox.env.insert("SHELL".into(), "/bin/bash".into());
    fs::write(
        sandbox.root.path().join("h/.bashrc"),
        "sleep 1.5\necho ready\n",
    )
    .unwrap();
    let work = sandbox.work().canonicalize().unwrap();
    let (mut list, host) = sandbox.window("c");
    let id = list.sessions.create(&work);
    let tab = list.sessions.get(id).unwrap().active_tab().id;
    let mut seen = Seen::default();
    let free = |s: &Seen| {
        s.updates.iter().rev().find_map(|u| match u {
            Update::Free(t, folder) if *t == tab => Some(folder.clone()),
            _ => None,
        })
    };
    open(&host, &mut seen, tab, &work);
    seen.until(&host, "a prompt", |s| free(s).is_some());
    assert!(
        seen.screen.text().contains("ready"),
        "told before its prompt"
    );
    assert_eq!(free(&seen), Some(Some(work.clone())));

    // The shell itself is what waits here, but not for a command.
    run(&host, "read answer");
    seen.until(&host, "a question", |s| free(s) == Some(None));
    let since = seen.updates.len();
    std::thread::sleep(Duration::from_millis(1200));
    seen.until(&host, "nothing", |_| true);
    let told = &seen.updates[since..];
    assert!(
        !told.iter().any(|u| matches!(u, Update::Free(..))),
        "{told:?}"
    );
    press(&host, "enter", false);
    seen.until(&host, "the prompt after it", |s| {
        free(s) == Some(Some(work.clone()))
    });

    run(&host, "sleep 60");
    seen.until(&host, "a command", |s| free(s) == Some(None));
    let since = seen.updates.len();
    std::thread::sleep(Duration::from_millis(1200));
    seen.until(&host, "nothing", |_| true);
    let told = &seen.updates[since..];
    assert!(
        !told.iter().any(|u| matches!(u, Update::Free(..))),
        "{told:?}"
    );
    press(&host, "c", true);
    seen.until(&host, "the prompt again", |s| {
        free(s) == Some(Some(work.clone()))
    });

    // Over before anybody looks, and in another folder.
    fs::create_dir(work.join("in")).unwrap();
    run(&host, "cd in");
    seen.until(&host, "the new folder", |s| {
        free(s) == Some(Some(work.join("in")))
    });
    // Another window of the same list is told too.
    drop(host);
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    host.send(Command::Connect);
    seen.until(&host, "what waits", |s| {
        free(s) == Some(Some(work.join("in")))
    });
    host.send(Command::Close { tab });
}

#[test]
fn a_shell_survives_the_window_and_the_service_exits_once_idle() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let (mut list, host) = sandbox.window("c");
    let id = list.sessions.create(&work);
    let tab = list.sessions.get(id).unwrap().active_tab().id;
    let mut seen = Seen::default();
    open(&host, &mut seen, tab, &work);

    run(&host, "printf 'pid=%s;\\n' \"$$\"");
    let shell = seen.number(&host, "pid=");
    run(
        &host,
        "printf '\\033[31mred ñ 漢\\033[0m\\n'; pwd; stty size; echo \"herdr=[$HERDR_PANE]\"",
    );
    seen.shows(&host, "herdr=[]");
    seen.shows(&host, "30 100");
    seen.shows(&host, work.to_str().unwrap());
    seen.shows(&host, "red ñ 漢");

    host.send(Command::Resize {
        columns: 90,
        rows: 20,
    });
    run(&host, "stty size");
    seen.shows(&host, "20 90");

    // A flood does not stall the terminal or the window.
    run(
        &host,
        "yes 0123456789012345678901234567890123456789 | head -n 100000; echo flood-$((1+1))",
    );
    seen.shows(&host, "flood-2");

    // The program that is interrupted prints it, so it already has the terminal by then.
    run(
        &host,
        "sh -c \"printf '\\033[?1049h\\033[H%s\\n' alt-$((1+2)); exec sleep 30\"",
    );
    seen.shows(&host, "alt-3");
    press(&host, "c", true);
    run(&host, "printf '\\033[?1049l'; echo back-$((2+2))");
    seen.shows(&host, "back-4");

    // The service runs in a session of its own, apart from this process.
    let services = sandbox.services();
    assert_eq!(services.len(), 1);
    // SAFETY: `getsid` has no memory preconditions.
    let session = |pid| unsafe { libc::getsid(pid) };
    assert_eq!(session(services[0]), services[0]);
    assert_ne!(session(services[0]), session(0));

    // Closing the window disconnects; a new one finds the same process and its screen.
    host.send(Command::Save(list.clone()));
    drop(host);
    let (read, host) = sandbox.window("c");
    assert_eq!(read, list);
    let mut seen = Seen::default();
    host.send(Command::Show(Some(tab)));
    host.send(Command::Connect);
    seen.until(&host, "the same shell", |s| {
        s.state(tab) == Some(TabState::Live)
    });
    seen.shows(&host, "back-4");
    run(&host, "clear; printf 'again=%s;\\n' \"$$\"");
    assert_eq!(seen.number(&host, "again="), shell);

    run(&host, "exit 7");
    seen.until(&host, "the exit code", |s| {
        s.state(tab) == Some(TabState::Ended(Some(7)))
    });
    assert!(!alive(shell));
    assert!(!seen.updates.iter().any(|u| matches!(u, Update::Failed(_))));

    // No window and nothing running: the service leaves and takes its socket.
    drop(host);
    until("the idle service to exit", || sandbox.services().is_empty());
    assert!(!sandbox.socket().exists());
}

/// Run with `-- --ignored --nocapture`: from a key press to the screen that shows it.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_keystroke_to_echo() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    run(&host, "cat >/dev/null");
    std::thread::sleep(Duration::from_millis(200));
    host.poll();

    let mut taken = Vec::new();
    let mut typed = String::new();
    for index in 0..60 {
        // Slower than a frame, as typing is.
        std::thread::sleep(Duration::from_millis(40));
        host.poll();
        let letter = char::from(b'a' + index % 26).to_string();
        typed.push_str(&letter);
        let start = Instant::now();
        host.send(Command::Key(KeyPress {
            key: letter.clone(),
            text: Some(letter),
            ..KeyPress::default()
        }));
        'echo: loop {
            assert!(start.elapsed() < Duration::from_secs(2), "no echo");
            for update in host.poll() {
                if let Update::Screen(_, screen) = update
                    && screen.text().contains(&typed)
                {
                    break 'echo;
                }
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        taken.push(start.elapsed());
        if typed.len() == 20 {
            press(&host, "enter", false);
            typed.clear();
        }
    }
    taken.sort();
    println!(
        "keystroke to echo: median {:?}, 90th {:?}, max {:?}",
        taken[taken.len() / 2],
        taken[taken.len() * 9 / 10],
        taken[taken.len() - 1]
    );
}

/// Run with `-- --ignored --nocapture`: from asking for a terminal to its first prompt.
/// `PR00FVIEW_TEST_BINARY` names a built `pr00fview` to time its own start too.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_opening_a_terminal() {
    let prompt = |host: &Host, tab: u64, launch: bool, cwd: &Path| {
        let start = Instant::now();
        host.send(Command::Show(Some(tab)));
        if launch {
            host.send(Command::Launch {
                tab,
                cwd: cwd.into(),
            });
        }
        loop {
            assert!(start.elapsed() < Duration::from_secs(20), "no prompt");
            for update in host.poll() {
                if let Update::Screen(at, screen) = update
                    && at == tab
                    && screen.text().contains('$')
                {
                    return start.elapsed();
                }
            }
            std::thread::sleep(Duration::from_micros(100));
        }
    };
    let [mut cold, mut tab, mut switch] = [Vec::new(), Vec::new(), Vec::new()];
    for _ in 0..7 {
        let sandbox = Sandbox::new();
        let work = sandbox.work();
        let mut config = sandbox.config("c");
        if let Some(binary) = std::env::var_os("PR00FVIEW_TEST_BINARY") {
            config.service = vec![binary, "--terminal-service".into()];
        }
        let (_, host) = start(config);
        cold.push(prompt(&host, 1, true, &work));
        tab.push(prompt(&host, 2, true, &work));
        switch.push(prompt(&host, 1, false, &work));
    }
    let median = |mut all: Vec<Duration>| {
        all.sort();
        all[all.len() / 2]
    };
    println!(
        "open: first terminal {:?}, new tab {:?}, switch {:?}",
        median(cold),
        median(tab),
        median(switch)
    );
}

#[test]
fn closing_a_terminal_ends_its_process_group_even_if_it_ignores_the_hang_up() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "sleep 60 & printf 'job=%s;\\n' \"$!\"; printf 'pid=%s;\\n' \"$$\"",
    );
    let job = seen.number(&host, "job=");
    let shell = seen.number(&host, "pid=");
    open(&host, &mut seen, 2, &work);
    run(&host, "trap '' HUP; printf 'pid=%s;\\n' \"$$\"");
    let stubborn = seen.number(&host, "pid=");

    host.send(Command::Close { tab: 1 });
    until("the shell and its job to end", || {
        !alive(shell) && !alive(job)
    });
    assert!(alive(stubborn));
    host.send(Command::Close { tab: 2 });
    until("the stubborn shell to be killed", || !alive(stubborn));
}

#[test]
fn two_windows_starting_at_once_share_one_service_and_see_only_their_list() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let (_, first) = sandbox.window("c1");
    let (_, second) = sandbox.window("c2");
    first.send(Command::Connect);
    second.send(Command::Connect);
    let connected = |s: &Seen| s.updates.iter().any(|u| matches!(u, Update::Snapshot(_)));
    let (mut one, mut two) = (Seen::default(), Seen::default());
    one.until(&first, "the first window", connected);
    two.until(&second, "the second window", connected);
    until("one service", || sandbox.services().len() == 1);

    open(&first, &mut one, 1, &work);
    // Another list cannot see, type into or close a terminal that is not its own.
    second.send(Command::Show(Some(1)));
    second.send(Command::Paste("exit\n".into()));
    second.send(Command::Close { tab: 1 });
    std::thread::sleep(Duration::from_millis(300));
    run(&first, "echo still-$((3+3))");
    one.shows(&first, "still-6");
    two.until(&second, "nothing else", |_| true);
    assert!(two.screen.lines.is_empty());
    assert!(!two.updates.iter().any(|u| matches!(u, Update::State(..))));
}

#[test]
fn losing_the_service_reconnects_and_reports_the_process_gone_without_rerunning() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    for pid in sandbox.services() {
        // SAFETY: `kill` has no memory preconditions.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }

    seen.until(&host, "a new service with nothing running", |s| {
        let reconnecting = s
            .updates
            .iter()
            .position(|u| matches!(u, Update::Link(Link::Reconnecting)));
        reconnecting.is_some_and(|at| {
            s.updates[at..]
                .iter()
                .any(|u| matches!(u, Update::Snapshot(r) if r.is_empty()))
        })
    });
}

#[test]
fn a_service_of_another_version_is_reported_and_left_alone() {
    let sandbox = Sandbox::new();
    let folder = sandbox.socket().parent().unwrap().to_path_buf();
    fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = UnixListener::bind(sandbox.socket()).unwrap();
    let older = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = [0; 4];
        stream.read_exact(&mut head).unwrap();
        let mut hello = vec![0; u32::from_le_bytes(head) as usize];
        stream.read_exact(&mut hello).unwrap();
        let welcome = br#"{"welcome":999}"#;
        stream
            .write_all(&(welcome.len() as u32).to_le_bytes())
            .unwrap();
        stream.write_all(welcome).unwrap();
        // Nothing else may be asked of it.
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
        rest
    });
    let (_, host) = sandbox.window("c");
    host.send(Command::Launch {
        tab: 1,
        cwd: sandbox.work(),
    });

    let mut seen = Seen::default();
    seen.until(&host, "the version", |s| {
        s.state(1) == Some(TabState::Interrupted)
    });
    assert!(seen.updates.iter().any(|u| matches!(
        u,
        Update::Link(Link::Unavailable(Unavailable::Incompatible(999)))
    )));
    assert!(older.join().unwrap().is_empty());
    assert!(sandbox.services().is_empty());
}

/// A service from before closed tabs were told still ends them, so the window waits for it.
#[test]
fn a_service_that_tells_no_closed_tabs_is_given_the_time_to_end_them() {
    let sandbox = Sandbox::new();
    let folder = sandbox.socket().parent().unwrap().to_path_buf();
    fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = UnixListener::bind(sandbox.socket()).unwrap();
    let older = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_reply(&mut stream);
        frame(&mut stream, r#"{"welcome":2}"#);
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
    });
    let (_, host) = sandbox.window("c");
    // Not sent to anyone: nothing may say it ended.
    host.send(Command::Close { tab: 9 });
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the connection", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Link(Link::Connected)))
    });
    let asked = Instant::now();
    host.send(Command::Close { tab: 1 });
    seen.until(&host, "the closed tab", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Closed(1)))
    });
    // Longer than the service takes to kill what ignores the hang-up, agents included.
    assert!(asked.elapsed() > Duration::from_secs(4));
    assert!(!seen.updates.iter().any(|u| matches!(u, Update::Closed(9))));
    drop(host);
    older.join().unwrap();
}
