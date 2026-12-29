//! The foreground program, the mouse and the first snapshot.

use super::*;

/// A script that stands for an agent: each line it reads is the next status it reports.
fn fake_agent(folder: &Path, name: &str) -> PathBuf {
    let path = folder.join(name);
    fs::write(
        &path,
        "#!/bin/sh\nprintf 'up-%s\\n' $$\n\
         while read -r state; do\n\
         [ \"$state\" = quit ] && exit 0\n\
         printf '\\033]7501;state=%s\\033\\\\' \"$state\"\n\
         done\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn the_foreground_agent_and_what_it_reports_follow_it_in_and_out() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    for name in ["codex", "claude", "opencode", "agy", "pi", "codex-helper"] {
        fake_agent(&work, name);
    }
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);

    // Look-alikes, arguments and printed text are nobody.
    run(&host, "./codex-helper");
    seen.shows(&host, "up-");
    run(&host, "quit");
    run(&host, "sh -c 'echo decoy-$((1+1)); sleep 2' codex");
    seen.shows(&host, "decoy-2");
    run(
        &host,
        "printf '\\033]7501;state=working\\033\\\\'; echo codex claude text-$((1+1))",
    );
    seen.shows(&host, "text-2");
    assert!(
        !seen
            .updates
            .iter()
            .any(|u| matches!(u, Update::Agent(_, Some(_))))
    );

    for (name, agent) in [
        ("codex", Agent::Codex),
        ("claude", Agent::ClaudeCode),
        ("opencode", Agent::OpenCode),
        ("agy", Agent::Antigravity),
        ("pi", Agent::Pi),
    ] {
        run(&host, &format!("./{name}"));
        seen.says(&host, 1, agent, None);
        for (word, activity) in [
            ("working", Some(Activity::Working)),
            ("blocked", Some(Activity::AwaitingReply)),
            ("done", Some(Activity::Done)),
            ("error", Some(Activity::Error)),
            ("idle", None),
            ("working", Some(Activity::Working)),
        ] {
            run(&host, word);
            seen.says(&host, 1, agent, activity);
        }
        // Back in the shell, nothing is left of it, and the next one starts clean.
        run(&host, "quit");
        seen.until(&host, "the shell again", |s| s.agent(1).is_none());
    }

    // A tab off screen still reports, and a new window hears of it at once.
    run(&host, "./pi");
    seen.says(&host, 1, Agent::Pi, None);
    run(&host, "blocked");
    host.send(Command::Show(None));
    seen.says(&host, 1, Agent::Pi, Some(Activity::AwaitingReply));
    drop(host);
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    host.send(Command::Connect);
    seen.says(&host, 1, Agent::Pi, Some(Activity::AwaitingReply));
    host.send(Command::Close { tab: 1 });
}

#[test]
fn a_status_question_is_answered_to_the_program() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    run(
        &host,
        "stty raw -echo min 0 time 10; printf '\\033]7501;?\\033\\\\'; \
         x=$(dd bs=200 count=1 2>/dev/null); stty sane; \
         case $x in *'7501;?:states='*) echo yes-$((1+1));; esac",
    );
    seen.shows(&host, "yes-2");
    host.send(Command::Close { tab: 1 });
}

#[test]
fn closing_ends_a_foreground_program_that_ignores_the_hang_up() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    run(
        &host,
        "/bin/sh -c \"trap '' HUP; printf 'job=%s;\\n' \\$\\$; exec sleep 120\"",
    );
    let job = seen.number(&host, "job=");
    host.send(Command::Close { tab: 1 });
    until("the program to end", || !alive(job));
}

#[test]
fn a_piped_agent_is_recognized_and_a_folder_named_like_one_is_not() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    fake_agent(&work, "claude");
    fs::create_dir_all(work.join("pi")).unwrap();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);

    // A folder run by an interpreter is not the agent of the same name. `yes` stands in for
    // `node`: it stays alive with the folder as its first argument.
    run(&host, "bash -c 'exec -a node yes ./pi' >/dev/null");
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline {
        for update in host.poll() {
            assert!(!matches!(update, Update::Agent(_, Some(_))), "{update:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    press(&host, "c", true);

    run(&host, "sleep 20 | ./claude");
    until("the piped agent", || {
        host.poll()
            .iter()
            .any(|u| matches!(u, Update::Agent(_, Some(p)) if p.agent == Agent::ClaudeCode))
    });
}

#[test]
fn the_wheel_reaches_a_program_that_captures_the_mouse_and_scrolls_history_otherwise() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    let wheel = |lines| Command::Wheel {
        lines,
        at: SelectPoint {
            column: 4,
            row: 2,
            right_half: false,
        },
    };

    // The echo of the command does not hold the end of its output: more lines would move it.
    run(&host, "seq 200; printf end-$((1+1))");
    seen.shows(&host, "end-2");
    host.send(wheel(5));
    seen.until(&host, "history", |s| s.screen.scrolled == 5);

    run(
        &host,
        "printf '\\033[?1000h\\033[?1006h'; echo ready-$((1+1)); cat -v",
    );
    seen.shows(&host, "ready-2");
    host.send(wheel(1));
    host.send(wheel(-1));
    press(&host, "enter", false);
    seen.shows(&host, "^[[<64;5;3M^[[<65;5;3M");
}

#[test]
fn clicks_and_drags_reach_a_program_that_captures_the_mouse() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    let mouse = |button, action, column| Command::Mouse {
        button,
        action,
        at: SelectPoint {
            column,
            row: 2,
            right_half: false,
        },
        alt: false,
        control: false,
    };

    assert!(!seen.screen.mouse);
    run(
        &host,
        "printf '\\033[?1002h\\033[?1006h'; echo ready-$((1+1)); cat -v",
    );
    seen.shows(&host, "ready-2");
    assert!(seen.screen.mouse);
    let work = sandbox.work().canonicalize().unwrap();
    assert_eq!(seen.screen.cwd, Some(work));
    host.send(mouse(MouseButton::Left, MouseAction::Press, 4));
    host.send(mouse(MouseButton::Left, MouseAction::Drag, 6));
    host.send(mouse(MouseButton::Left, MouseAction::Release, 6));
    host.send(mouse(MouseButton::Right, MouseAction::Press, 4));
    press(&host, "enter", false);
    seen.shows(&host, "^[[<0;5;3M^[[<32;7;3M^[[<0;7;3m^[[<2;5;3M");
}

#[test]
fn hovering_reaches_only_a_program_that_asked_for_motion() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    let hover = |column| Command::Mouse {
        button: MouseButton::Left,
        action: MouseAction::Move,
        at: SelectPoint {
            column,
            row: 2,
            right_half: false,
        },
        alt: false,
        control: false,
    };

    // Drags alone, then any motion once the first line is read.
    run(
        &host,
        "printf '\\033[?1002h\\033[?1006h'; echo ready-$((1+1)); head -n1 | cat -v; \
         printf '\\033[?1003h'; echo again-$((1+2)); cat -v",
    );
    seen.shows(&host, "ready-2");
    host.send(hover(4));
    press(&host, "enter", false);
    seen.shows(&host, "again-3");
    host.send(hover(6));
    host.send(hover(7));
    press(&host, "enter", false);
    seen.shows(&host, "^[[<35;7;3M^[[<35;8;3M");
    assert!(!seen.screen.text().contains("<35;5;3"));
}

#[test]
fn a_shell_asked_for_before_connecting_is_in_the_snapshot_that_follows() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    // As the window does on «new terminal»: launching is what connects.
    host.send(Command::Launch {
        tab: 1,
        cwd: sandbox.work(),
    });
    seen.until(&host, "a live shell", |s| {
        s.state(1) == Some(TabState::Live)
    });
    let snapshots: Vec<_> = seen
        .updates
        .iter()
        .filter_map(|u| match u {
            Update::Snapshot(records) => Some(records.clone()),
            _ => None,
        })
        .collect();
    // A snapshot without the tab reads as «the process is gone», and the window closes it.
    assert!(!snapshots.is_empty());
    for records in snapshots {
        assert!(records.iter().any(|r| r.0 == 1), "{records:?}");
    }
}
