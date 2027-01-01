//! Messages to workers that ask before they leave.

use super::*;

/// A worker in tab 2, on screen, whose agent keeps what it is typed in `got`.
fn recording_worker(sandbox: &mut Sandbox) -> (Host, Seen, PathBuf) {
    recording(
        sandbox,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h'\ncat >got\n",
    )
}

fn recording(sandbox: &mut Sandbox, worker: &str) -> (Host, Seen, PathBuf) {
    let (host, mut seen, inside) = boss(sandbox, worker);
    let work = sandbox.work();
    // The orchestrator: an agent that waits and keeps what reaches it.
    let boss_agent = work.join("agy");
    fs::write(
        &boss_agent,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h'\n\
         printf '\\033]7501;state=working\\033\\\\'\nsleep 1\n\
         printf '\\033]7501;state=done\\033\\\\'\ncat >\"$0.got\"\n",
    )
    .unwrap();
    fs::set_permissions(&boss_agent, fs::Permissions::from_mode(0o755)).unwrap();
    run(&host, "./agy");
    seen.says(&host, 1, Agent::Antigravity, Some(Activity::Done));
    let folder = work.join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &work.join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.says(&host, 2, Agent::ClaudeCode, None);
    host.send(Command::Show(Some(2)));
    until("the worker's agent", || folder.join("got").exists());
    (host, seen, folder.join("got"))
}

fn asked_to_confirm(seen: &Seen) -> Vec<(u64, Option<String>)> {
    let asked = seen.updates.iter().filter_map(|u| match u {
        Update::Confirm { tab, text } => Some((*tab, text.clone())),
        _ => None,
    });
    asked.collect()
}

#[test]
fn enter_on_a_message_to_a_worker_asks_first_and_can_be_relayed() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, got) = recording_worker(&mut sandbox);
    let read = || fs::read_to_string(&got).unwrap_or_default();
    // Nothing written: Enter is just a key.
    press(&host, "enter", false);
    until("the empty Enter", || read() == "\r");
    assert!(asked_to_confirm(&seen).is_empty());

    typed(&host, "hix");
    press(&host, "backspace", false);
    press(&host, "enter", false);
    seen.until(&host, "the question", |s| !asked_to_confirm(s).is_empty());
    assert_eq!(asked_to_confirm(&seen), [(2, Some("hi".to_owned()))]);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(read(), "\rhix\x7f");

    host.send(Command::Enter { tab: 2 });
    until("the confirmed Enter", || read() == "\rhix\x7f\r");

    typed(&host, "go");
    press(&host, "enter", false);
    seen.until(&host, "asked again", |s| asked_to_confirm(s).len() == 2);
    host.send(Command::Relay {
        tab: 2,
        text: "go".into(),
    });
    seen.until(&host, "relayed", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Relayed(2)))
    });
    let boss_got = sandbox.work().join("agy.got");
    until("the orchestrator", || {
        fs::read_to_string(&boss_got).is_ok_and(|got| {
            got.contains("[Pr00fview]")
                && got.contains("feature")
                && got.contains("sent you this")
                && got.contains("go")
                && !got.contains("relay it")
        })
    });
}

#[test]
fn a_message_queued_while_a_command_runs_moves_it_aside_and_reaches_the_agent() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (_, host) = sandbox.window("c");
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
    let mut seen = Seen::default();
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    let running = |c: &Conversation| {
        c.entries.iter().any(|e| {
            matches!(
                e,
                Entry::Tool {
                    state: ToolState::Running,
                    ..
                }
            )
        })
    };

    // A permission it waits for is left alone, and so is what is queued meanwhile.
    prompt(&host, "allow");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    prompt(&host, "later");
    seen.reaches(&host, "the queue", |c| c.queued == ["later"]);
    let ask = seen.conversation(1).unwrap().asks[0].clone();
    let choice = ask.choices.iter().find(|c| c.allows).unwrap().id.clone();
    agent(
        &host,
        AgentCommand::Answer {
            tab: 1,
            ask: ask.id,
            choice,
        },
    );
    seen.reaches(&host, "what waited", |c| {
        c.phase == Phase::Ready && said(c).contains(&"done: later")
    });

    prompt(&host, "run");
    seen.reaches(&host, "the command", running);
    prompt(&host, "now");
    seen.reaches(&host, "the message read", |c| {
        c.phase == Phase::Ready && said(c).contains(&"read: now") && c.queued.is_empty()
    });
}

#[test]
fn a_choice_to_ask_made_with_no_connection_is_kept() {
    let sandbox = Sandbox::new().with_fake_acp();
    {
        let (host, mut seen) = started(&sandbox);
        host.send(Command::Commands(CommandAction::AcceptEdits(true)));
        seen.until(&host, "edits accepted", |s| {
            s.updates
                .iter()
                .any(|u| matches!(u, Update::AcceptEdits(true)))
        });
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Commands(CommandAction::AcceptEdits(false)));
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    // Answered after everything the connection says first.
    host.send(Command::Show(Some(1)));
    seen.until(&host, "the levels", |s| !s.screen.lines.is_empty());
    assert!(
        !seen
            .updates
            .iter()
            .any(|u| matches!(u, Update::AcceptEdits(true)))
    );
}

#[test]
fn a_confirmed_enter_never_answers_a_question_the_worker_asked_meanwhile() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, got) = recording(
        &mut sandbox,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h'\nexec 3<&0\ncat <&3 >got &\n\
         while [ ! -e ask ]; do sleep 0.02; done\n\
         printf '\\033]7501;state=blocked:kind=permission\\033\\\\'\nwait\n",
    );
    let read = || fs::read_to_string(&got).unwrap_or_default();
    typed(&host, "hi");
    press(&host, "enter", false);
    seen.until(&host, "the question", |s| !asked_to_confirm(s).is_empty());
    fs::write(got.with_file_name("ask"), "").unwrap();
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::AwaitingReply));
    host.send(Command::Enter { tab: 2 });
    seen.until(&host, "why it was not sent", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Failed(Fault::Service(_))))
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(read(), "hi");
}

#[test]
fn a_window_that_cannot_confirm_does_not_lose_its_enter_to_a_worker() {
    let mut sandbox = Sandbox::new();
    let (host, _seen, got) = recording_worker(&mut sandbox);
    let me = fs::read_to_string(sandbox.work().join("me")).unwrap();
    let mut old = old_window(&sandbox, me.split_once(':').unwrap().1);
    drop(host);
    frame(&mut old, r#"{"do":"show","tab":2}"#);
    for key in ["h", "enter"] {
        frame(
            &mut old,
            &format!(
                r#"{{"do":"key","key":"{key}","control":false,"alt":false,"shift":false,"platform":false}}"#
            ),
        );
    }
    until("the Enter", || {
        fs::read_to_string(&got).is_ok_and(|got| got == "h\r")
    });
}

#[test]
fn a_prompt_edited_with_the_mouse_is_not_relayed_from_a_guess() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, _) = recording(
        &mut sandbox,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h\\033[?1000h\\033[?1006hready'\ncat >got\n",
    );
    seen.shows(&host, "ready");
    typed(&host, "hi");
    host.send(Command::Mouse {
        button: MouseButton::Left,
        action: MouseAction::Press,
        at: SelectPoint {
            column: 1,
            row: 0,
            right_half: false,
        },
        alt: false,
        control: false,
    });
    typed(&host, "x");
    press(&host, "enter", false);
    seen.until(&host, "the question", |s| !asked_to_confirm(s).is_empty());
    assert_eq!(asked_to_confirm(&seen), [(2, None)]);
}

#[test]
fn a_relay_leaves_alone_a_draft_that_is_not_the_text_relayed() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, got) = recording_worker(&mut sandbox);
    let read = || fs::read_to_string(&got).unwrap_or_default();
    typed(&host, "hi");
    press(&host, "enter", false);
    seen.until(&host, "the question", |s| !asked_to_confirm(s).is_empty());
    typed(&host, "more");
    host.send(Command::Relay {
        tab: 2,
        text: "hi".into(),
    });
    seen.until(&host, "relayed", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Relayed(2)))
    });
    typed(&host, "!");
    until("what followed", || read().ends_with('!'));
    assert_eq!(read(), "himore!");
}

#[test]
fn a_worker_chat_keeps_its_limit_when_the_service_restarts() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = sandbox.work();
    let folder = work.join("feature");
    fs::create_dir(&folder).unwrap();
    let chat = |tab, cwd: &Path| AgentCommand::StartProfile {
        tab,
        cwd: cwd.into(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: None,
        profile: None,
    };
    let list;
    {
        let (_, host) = sandbox.window("c");
        let mut seen = Seen::default();
        open(&host, &mut seen, 9, &work);
        run(
            &host,
            "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
        );
        seen.shows(&host, "said-2");
        let me = fs::read_to_string(work.join("me")).unwrap();
        list = me.split_once(':').unwrap().1.to_owned();
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("1:{list}").into());
        host.send(Command::Show(Some(1)));
        agent(&host, chat(1, &work));
        seen.reaches(&host, "the orchestrator", |c| c.phase == Phase::Ready);
        agents::spawn(&env, &folder, &work.join("task.md")).unwrap();
        seen.until(&host, "the request", |s| {
            asked_to_list(s, &folder).is_some()
        });
        agent(&host, chat(2, &folder));
        seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
        for pid in sandbox.services() {
            // SAFETY: `kill` has no memory preconditions.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
    // A killed process leaves the list before the system has closed its socket.
    until("the service to leave", || {
        sandbox.services().is_empty() && UnixStream::connect(sandbox.socket()).is_err()
    });

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    host.send(Command::Commands(CommandAction::AcceptEdits(true)));
    let mut seen = Seen::default();
    seen.until(&host, "global edits enabled", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::AcceptEdits(true)))
    });
    host.send(Command::Show(Some(2)));
    // No resume id or worker flag. An old window only knows the tab and folder.
    let mut old = old_window(&sandbox, &list);
    frame(
        &mut old,
        &serde_json::json!({
            "do": "agent", "act": "start-profile", "tab": 2, "cwd": folder,
            "profile": Agent::ClaudeCode.command(),
        })
        .to_string(),
    );
    seen.until(&host, "the worker again", |s| {
        s.conversation(2).is_some_and(|c| c.phase == Phase::Ready)
    });
    assert_eq!(seen.conversation(2).unwrap().options.mode, None);
    worker_follows_yolo(&host, &mut seen);

    // Another chat in the same folder is independent. Closing the worker ends
    // the restriction even if a window later reuses its tab number.
    for tab in [3, 2] {
        if tab == 2 {
            host.send(Command::Close { tab });
        }
        host.send(Command::Show(Some(tab)));
        agent(&host, chat(tab, &folder));
        seen.until(&host, "a regular chat", |s| {
            s.conversation(tab).is_some_and(|c| {
                c.phase == Phase::Ready && c.options.mode.as_deref() == Some("acceptEdits")
            })
        });
    }
}

#[test]
fn a_window_from_before_categories_can_approve_a_command_of_another_one() {
    let mut sandbox = Sandbox::new();
    let (_host, _seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    agents::declare(&me, &work, "compile", "make", false, Some(Kind::Build)).unwrap();
    let name = fs::read_to_string(work.join("me")).unwrap();
    let mut old = old_window(&sandbox, name.split_once(':').unwrap().1);
    let folder = agents::listed(&me).unwrap()[0].declaration.folder.clone();
    let approve = |command: &str, overrides| {
        serde_json::json!({
            "do": "queue", "what": "approve", "folder": folder, "label": "compile",
            "command": command, "overrides": overrides,
        })
        .to_string()
    };
    frame(&mut old, &approve("make other", false));
    frame(&mut old, &approve("make", true));
    let flush = |old: &mut _| {
        frame(old, r#"{"do":"processes","tabs":[]}"#);
        loop {
            let reply = read_reply(old);
            assert!(!reply.is_empty());
            if reply.contains(r#""is":"processes""#) {
                break;
            }
        }
    };
    flush(&mut old);
    assert!(!agents::listed(&me).unwrap()[0].declaration.approved);
    agents::declare_with_args(&me, &work, "compile", "make", false, Some(Kind::Build)).unwrap();
    frame(&mut old, &approve("make", false));
    flush(&mut old);
    assert!(!agents::listed(&me).unwrap()[0].declaration.approved);
    agents::declare(&me, &work, "compile", "make", false, Some(Kind::Build)).unwrap();
    frame(&mut old, &approve("make", false));
    until("the yes", || {
        agents::listed(&me).unwrap()[0].declaration.approved
    });
}
