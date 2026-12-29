//! Life of an integrated session and services of other versions.

use super::*;

#[test]
fn an_integrated_agent_takes_a_prompt_asks_the_user_and_outlives_its_window() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    assert_eq!(seen.state(1), Some(TabState::Live));
    let log = sandbox.acp_log();
    assert_eq!(log[0]["argv"], serde_json::json!(["acp"]));
    // Nothing is run or read for the agent: no capability says otherwise.
    let capabilities = &log[1]["params"]["clientCapabilities"];
    assert_ne!(capabilities["terminal"], true, "{capabilities}");
    assert_ne!(capabilities["fs"]["readTextFile"], true, "{capabilities}");
    assert_ne!(capabilities["fs"]["writeTextFile"], true, "{capabilities}");

    prompt(&host, "ask");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    seen.says(&host, 1, Agent::OpenCode, Some(Activity::AwaitingReply));
    let ask = seen.conversation(1).unwrap().asks[0].clone();
    // What the protocol cannot read is shown all the same.
    assert!(
        ask.title.contains("unread") && ask.title.ends_with("write\n[{\"path\":\"/w/notes\"}]")
    );
    // An answer that was not offered answers nothing, and nothing answers by itself.
    agent(
        &host,
        AgentCommand::Answer {
            tab: 1,
            ask: ask.id,
            choice: "always".into(),
        },
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(sandbox.acp_log().iter().all(|m| m["id"] != 901));

    // The window goes; the agent stays with its question.
    drop(host);
    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    host.send(Command::Show(Some(1)));
    let mut seen = Seen::default();
    seen.reaches(&host, "the question again", |c| c.asks.len() == 1);
    seen.says(&host, 1, Agent::OpenCode, Some(Activity::AwaitingReply));
    assert_eq!(seen.state(1), Some(TabState::Live));

    agent(
        &host,
        AgentCommand::Answer {
            tab: 1,
            ask: ask.id,
            choice: "no".into(),
        },
    );
    seen.reaches(&host, "the end of the turn", |c| {
        c.phase == Phase::Ready && c.ran
    });
    seen.says(&host, 1, Agent::OpenCode, Some(Activity::Done));
    let conversation = seen.conversation(1).unwrap();
    assert_eq!(said(conversation), ["no"]);
    assert_eq!(conversation.entries[0], Entry::Prompt("ask".into()));
    assert!(conversation.entries.iter().any(|e| matches!(
        e,
        Entry::Tool {
            state: ToolState::Done,
            ..
        }
    )));

    let pid = i32::try_from(sandbox.acp_log()[0]["pid"].as_i64().unwrap()).unwrap();
    host.send(Command::Close { tab: 1 });
    // SAFETY: `kill` with signal 0 only asks whether the process is there.
    until("the agent to end", || unsafe { libc::kill(pid, 0) } != 0);
    drop(host);
    until("the service to leave", || sandbox.services().is_empty());
}

#[test]
fn allowing_everything_answers_an_integrated_agent_until_it_is_taken_back() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "ask");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    // What already waits is allowed too.
    host.send(Command::Commands(CommandAction::Yolo(true)));
    seen.reaches(&host, "the allowed turn", |c| {
        c.phase == Phase::Ready && c.asks.is_empty() && said(c).contains(&"once")
    });
    prompt(&host, "ask");
    seen.reaches(&host, "no question", |c| {
        c.phase == Phase::Ready && said(c).iter().filter(|t| **t == "once").count() == 2
    });
    host.send(Command::Commands(CommandAction::Yolo(false)));
    prompt(&host, "ask");
    seen.reaches(&host, "the permission again", |c| !c.asks.is_empty());
}

#[test]
fn yolo_and_allowing_everything_are_one_setting() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (_, host) = sandbox.window("c");
    host.send(Command::Show(Some(1)));
    let claude = |tab| AgentCommand::StartProfile {
        tab,
        cwd: sandbox.work(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: None,
        profile: None,
    };
    agent(&host, claude(1));
    let mut seen = Seen::default();
    let mode = |c: &Conversation| c.options.mode.clone();
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    host.send(Command::Commands(CommandAction::Yolo(true)));
    seen.reaches(&host, "yolo", |c| mode(c).as_deref() == Some("yolo"));
    // A new agent starts in what is in force.
    agent(&host, claude(2));
    host.send(Command::Show(Some(2)));
    seen.until(&host, "yolo from the start", |s| {
        s.conversation(2)
            .is_some_and(|c| mode(c).as_deref() == Some("yolo"))
    });
    host.send(Command::Show(Some(1)));
    let choose = |to: &str| AgentCommand::Mode {
        tab: 1,
        mode: to.into(),
    };
    agent(&host, choose("acceptEdits"));
    seen.reaches(&host, "another mode", |c| {
        mode(c).as_deref() == Some("acceptEdits")
    });
    let yolo = |s: &Seen| {
        s.updates.iter().rev().find_map(|u| match u {
            Update::Yolo(on) => Some(*on),
            _ => None,
        })
    };
    seen.until(&host, "nothing allowed", |s| yolo(s) == Some(false));
    // Accepting edits is one setting too: the footer hears it and every chat follows.
    let edits = |s: &Seen| {
        s.updates.iter().rev().find_map(|u| match u {
            Update::AcceptEdits(on) => Some(*on),
            _ => None,
        })
    };
    let other = |s: &Seen| s.conversation(2).and_then(mode);
    host.send(Command::Show(Some(2)));
    seen.until(&host, "edits accepted everywhere", |s| {
        edits(s) == Some(true) && other(s).as_deref() == Some("acceptEdits")
    });
    host.send(Command::Commands(CommandAction::AcceptEdits(false)));
    seen.until(&host, "edits asked for again", |s| {
        edits(s) == Some(false) && other(s).is_none()
    });
    host.send(Command::Commands(CommandAction::AcceptEdits(true)));
    seen.until(&host, "edits accepted from the footer", |s| {
        other(s).as_deref() == Some("acceptEdits")
    });
    host.send(Command::Show(Some(1)));
    agent(&host, choose("yolo"));
    seen.until(&host, "everything allowed", |s| yolo(s) == Some(true));
    host.send(Command::Commands(CommandAction::Yolo(false)));
    // What was chosen under it is still chosen.
    seen.reaches(&host, "edits accepted again", |c| {
        mode(c).as_deref() == Some("acceptEdits")
    });
}

#[test]
fn a_window_can_end_the_service_and_all_it_holds() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "orphan");
    let child = || sandbox.acp_log().iter().find_map(|m| m["child"].as_i64());
    until("the child", || child().is_some());
    let child = i32::try_from(child().unwrap()).unwrap();
    let (_, other) = sandbox.window("d");
    let mut others = Seen::default();
    other.send(Command::Connect);
    others.until(&other, "the other window", |s| {
        (s.updates.iter()).any(|u| matches!(u, Update::Link(Link::Connected)))
    });
    host.send(Command::Shutdown);
    seen.until(&host, "the service to say it left", |s| {
        s.updates.iter().any(|u| matches!(u, Update::ShutDown))
    });
    // Its window is still there, and nothing else is.
    until("the child to end", || !alive(child));
    until("the service to leave", || sandbox.services().is_empty());
    // The other window leaves it to the new version to bring the service back.
    std::thread::sleep(Duration::from_secs(2));
    assert!(sandbox.services().is_empty());
}

#[test]
fn stopping_a_turn_cancels_it_and_its_question() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "ask");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    agent(&host, AgentCommand::Cancel { tab: 1 });
    seen.reaches(&host, "the turn to stop", |c| {
        c.phase == Phase::Ready && c.asks.is_empty()
    });
    let conversation = seen.conversation(1).unwrap();
    assert_eq!(said(conversation), ["cancelled"]);
    assert!(matches!(conversation.entries.last(), Some(Entry::Notice(n)) if n == "Stopped"));
    // The session goes on.
    prompt(&host, "again");
    seen.reaches(&host, "another turn", |c| {
        said(c).last() == Some(&"done: again")
    });
}

#[test]
fn an_agent_that_ends_says_why_and_takes_no_more() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "crash");
    seen.until(&host, "its end", |s| {
        s.state(1) == Some(TabState::Ended(Some(3)))
    });
    seen.reaches(&host, "the reason", |c| c.phase == Phase::Over);
    let notices: Vec<_> = seen
        .conversation(1)
        .unwrap()
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Notice(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(notices.concat().contains("boom in the turn"), "{notices:?}");
}

#[test]
fn what_an_agent_started_ends_with_it_or_with_its_tab() {
    for task in ["orphan", "stubborn"] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (host, _seen) = started(&sandbox);
        prompt(&host, task);
        let child = || sandbox.acp_log().iter().find_map(|m| m["child"].as_i64());
        until("the child", || child().is_some());
        let child = i32::try_from(child().unwrap()).unwrap();
        if task == "stubborn" {
            host.send(Command::Close { tab: 1 });
        }
        until("the child to end", || !alive(child));
        // The service leaves only once nothing of the agent is left.
        host.send(Command::Close { tab: 1 });
        drop(host);
        until("the service to leave", || sandbox.services().is_empty());
    }
}

#[test]
fn an_agent_that_floods_or_goes_silent_is_failed_and_ended() {
    for (task, why) in [("flood", "line over"), ("mute", "closed its output")] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (host, mut seen) = started(&sandbox);
        prompt(&host, task);
        seen.reaches(&host, "the failure", |c| c.phase == Phase::Over);
        let last = seen.conversation(1).unwrap().entries.last();
        assert!(
            matches!(last, Some(Entry::Notice(n)) if n.contains(why)),
            "{last:?}"
        );
        let pid = i32::try_from(sandbox.acp_log()[0]["pid"].as_i64().unwrap()).unwrap();
        until("the agent to end", || !alive(pid));
    }
}

#[test]
fn an_agent_naming_too_much_leaves_the_window_connected() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "huge");
    seen.reaches(&host, "the end of the turn", |c| c.ran);
    assert_eq!(seen.conversation(1).unwrap().asks.len(), 0);
    assert!(
        !seen
            .updates
            .iter()
            .any(|u| matches!(u, Update::Link(Link::Reconnecting)))
    );
    // The permissions beyond those shown were refused, so the agent is not left waiting.
    until("the refusals", || {
        let refused = sandbox.acp_log();
        let refused = refused
            .iter()
            .filter(|m| m["result"]["outcome"]["outcome"] == "cancelled");
        refused.count() >= 24
    });
}

#[test]
fn an_agent_that_is_not_installed_is_reported_for_its_tab() {
    let mut sandbox = Sandbox::new();
    // No real `opencode` is reachable.
    sandbox.env.insert("PATH".into(), sandbox.work().into());
    let (_, host) = sandbox.window("c");
    agent(
        &host,
        AgentCommand::Start {
            tab: 1,
            cwd: sandbox.work(),
        },
    );
    let mut seen = Seen::default();
    seen.until(&host, "the reason", |s| {
        s.updates.iter().any(|u| {
            matches!(u, Update::Failed(Fault::AgentNotStarted { tab: 1, why }) if why.contains("opencode"))
        })
    });
}

#[test]
fn an_ended_agent_leaves_its_tab_to_the_shell_or_to_nothing() {
    for shell in [true, false] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (host, mut seen) = started(&sandbox);
        prompt(&host, "crash");
        seen.until(&host, "its end", |s| {
            s.state(1) == Some(TabState::Ended(Some(3)))
        });
        let cwd = sandbox.work();
        if shell {
            host.send(Command::Launch { tab: 1, cwd });
            run(&host, "echo shell-$((1+1))");
            seen.shows(&host, "shell-2");
        } else {
            let cwd = cwd.join("gone");
            agent(&host, AgentCommand::Start { tab: 1, cwd });
            seen.until(&host, "the refusal", |s| {
                s.state(1) == Some(TabState::Interrupted)
            });
        }
        drop(host);
        let (_, host) = sandbox.window("c");
        host.send(Command::Connect);
        let mut seen = Seen::default();
        let records = |s: &Seen| {
            s.updates.iter().find_map(|u| match u {
                Update::Snapshot(records) => Some(records.iter().filter(|r| r.0 == 1).count()),
                _ => None,
            })
        };
        seen.until(&host, "the snapshot", |s| records(s).is_some());
        assert_eq!(records(&seen), Some(usize::from(shell)));
    }
}

#[test]
fn a_service_from_before_integrated_agents_is_asked_for_none() {
    unsupported_agent(
        br#"{"welcome":2}"#,
        AgentCommand::Start {
            tab: 1,
            cwd: "/w".into(),
        },
    );
}

#[test]
fn integrated_profiles_are_never_sent_to_an_opencode_only_service() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::Codex,
            first: Some("private".into()),
            tuning: Default::default(),
            resume: None,
            profile: None,
        },
    );
}

#[test]
fn native_profiles_never_send_a_prompt_to_an_old_adapter_service() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true,"acp_profiles":true}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::Codex,
            first: Some("private".into()),
            tuning: Default::default(),
            resume: None,
            profile: None,
        },
    );
}

#[test]
fn restore_chats_never_sends_a_saved_profile_to_a_claude_only_resume_service() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true,"acp_profiles":true,"agent_resume":true}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::OpenCode,
            first: None,
            tuning: Default::default(),
            resume: Some(Resume {
                session: "saved".into(),
                worker: false,
            }),
            profile: None,
        },
    );
}

#[test]
fn the_model_of_a_profile_is_never_sent_to_a_service_that_would_drop_it() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true,"acp_profiles":true,"native_agents":["codex"]}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::Codex,
            first: None,
            tuning: pr00fview_core::domain::profile::Tuning {
                model: Some("small".into()),
                effort: None,
            },
            resume: None,
            profile: None,
        },
    );
}

fn unsupported_agent(welcome: &'static [u8], action: AgentCommand) {
    let sandbox = Sandbox::new();
    let folder = sandbox.socket().parent().unwrap().to_path_buf();
    fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = UnixListener::bind(sandbox.socket()).unwrap();
    let older = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let read = |stream: &mut std::os::unix::net::UnixStream| {
            let mut head = [0; 4];
            stream.read_exact(&mut head).ok()?;
            let mut body = vec![0; u32::from_le_bytes(head) as usize];
            stream.read_exact(&mut body).ok()?;
            Some(String::from_utf8_lossy(&body).into_owned())
        };
        read(&mut stream).unwrap();
        stream
            .write_all(&(welcome.len() as u32).to_le_bytes())
            .unwrap();
        stream.write_all(welcome).unwrap();
        std::iter::from_fn(|| read(&mut stream)).collect::<Vec<_>>()
    });
    let (_, host) = sandbox.window("c");
    // Refused for what the service would do with it, not for lack of integrated agents.
    let outdated = matches!(
        &action,
        AgentCommand::StartProfile { resume, tuning, profile, .. }
            if resume.is_some() || !tuning.is_default() || profile.is_some()
    );
    agent(&host, action);
    let mut seen = Seen::default();
    seen.until(&host, "the refusal", |s| {
        s.state(1) == Some(TabState::Interrupted)
    });
    assert!(seen.updates.iter().any(|u| if outdated {
        matches!(u, Update::Failed(Fault::Service(why)) if why.contains("older"))
    } else {
        matches!(u, Update::Failed(Fault::NoIntegratedAgents))
    }));
    drop(host);
    assert!(older.join().unwrap().iter().all(|m| !m.contains("agent")));
}

#[test]
fn a_session_profile_is_never_sent_to_a_service_that_would_run_another() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true,"acp_profiles":true,"native_agents":["codex"],"agent_tuning":true}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::Codex,
            first: None,
            tuning: Default::default(),
            resume: None,
            profile: Some("no profile has this name".into()),
        },
    );
}
