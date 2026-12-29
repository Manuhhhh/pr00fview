//! Delivery of what arrives while an integrated agent works.

use super::*;

#[test]
fn integrated_profiles_launch_their_own_program_and_send_the_first_prompt_once() {
    for (profile, program, args) in [
        (
            Agent::ClaudeCode,
            "claude",
            vec![
                "--print",
                "--verbose",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--include-partial-messages",
                "--permission-mode",
                "default",
                "--permission-prompt-tool",
                "stdio",
            ],
        ),
        (Agent::Codex, "codex", vec!["app-server"]),
        (Agent::Antigravity, "agy", vec!["acp"]),
        (Agent::Pi, "pi", vec!["--mode", "rpc"]),
        (Agent::OpenCode, "opencode", vec!["acp"]),
    ] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (_, host) = sandbox.window("c");
        sandbox.start_profile(&host, 1, profile, Some("hello"));
        let mut seen = Seen::default();
        seen.first_reply(&host, 1);
        seen.says(&host, 1, profile, Some(Activity::Done));
        let log = sandbox.acp_log();
        assert_eq!(log[0]["program"], program);
        let mut args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        if profile == Agent::ClaudeCode {
            // Where the sandbox keeps pasted images, which it may read.
            let given = log[0]["argv"].as_array().unwrap();
            let folder = given.last().unwrap().as_str().unwrap();
            assert!(folder.ends_with("pr00fview/attachments"), "{folder}");
            args.extend(["--add-dir".into(), folder.to_owned()]);
        }
        assert_eq!(log[0]["argv"], serde_json::json!(args));
        assert_eq!(log[0]["cwd"], sandbox.work().to_str().unwrap());
        // It is named as a terminal is, so it can coordinate workers.
        assert!(
            log[0]["terminal"]
                .as_str()
                .is_some_and(|t| t.starts_with("1:"))
        );
        prompt(&host, "ask");
        seen.reaches(&host, "permission", |c| !c.asks.is_empty());
        seen.says(&host, 1, profile, Some(Activity::AwaitingReply));
        assert_eq!(said(seen.conversation(1).unwrap()), ["done: hello"]);
        agent(&host, AgentCommand::Cancel { tab: 1 });
        seen.reaches(&host, "cancel", |c| c.phase == Phase::Ready);
    }
}

#[test]
fn an_integrated_agent_plans_in_parallel_spawns_a_worker_and_hears_its_report() {
    let sandbox = Sandbox::new().with_fake_acp();
    orders_orchestrators(&sandbox, "Never merge on Fridays.\nSay why.");
    let (host, mut seen) = started(&sandbox);
    let terminal = sandbox.acp_log()[0]["terminal"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, list) = terminal.split_once(':').unwrap();
    let inside = |tab: u64| {
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    let prompts = || -> Vec<String> {
        let log = sandbox.acp_log();
        log.iter()
            .filter(|m| m["method"] == "session/prompt")
            .filter_map(|m| m["params"]["prompt"][0]["text"].as_str())
            .map(str::to_owned)
            .collect()
    };

    host.send(Command::Planning { tab: 1, on: true });
    seen.until(&host, "planning on", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Planning(tabs) if tabs == &[1]))
    });
    prompt(&host, "go");
    until("the instruction with the prompt", || prompts().len() == 1);
    assert!(
        prompts()[0].starts_with("go\n\n[Pr00fview]"),
        "{}",
        prompts()[0]
    );
    assert!(
        prompts()[0]
            .contains("From the user, for the orchestrator: Never merge on Fridays. Say why."),
        "{}",
        prompts()[0]
    );
    // What the user wrote is what the conversation shows.
    seen.reaches(&host, "the answer", |c| {
        c.phase == Phase::Ready && !said(c).is_empty()
    });
    assert!(
        seen.conversation(1)
            .unwrap()
            .entries
            .contains(&Entry::Prompt("go".into()))
    );

    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    let task = sandbox.work().join("task.md");
    agents::ready(&inside(1), &task).unwrap();
    agents::spawn(&inside(1), &folder, &task).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    until("the worker's terminal", || {
        agents::news(&inside(1)).is_ok_and(|n| n.workers.first().is_some_and(|w| w.tab == Some(2)))
    });
    agents::report(&inside(2), "done").unwrap();
    until("the report submitted as a prompt", || prompts().len() == 2);
    assert!(prompts()[1].contains("pr00fview"), "{}", prompts()[1]);
    assert_eq!(
        agents::news(&inside(1)).unwrap().reports,
        [(folder, "done".to_owned())]
    );
}

/// The two possible inputs to a turn, and what the agent should actually read.
#[derive(Clone, Copy)]
enum Delivery {
    User,
    Report,
}

fn delivery_worker(sandbox: &Sandbox, host: &Host) -> (Env, Env, PathBuf) {
    let log = sandbox.acp_log();
    let terminal = log[0]["terminal"].as_str().unwrap();
    let (_, list) = terminal.split_once(':').unwrap();
    let inside = |tab: u64| {
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    let parent = inside(1);
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&parent, &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    until("the reporting worker", || {
        agents::news(&parent).is_ok_and(|n| n.workers.iter().any(|w| w.tab == Some(2)))
    });
    (parent, inside(2), folder)
}

/// Include both ordinary prompts and steers so a replay in a new turn is visible.
fn delivery_inputs(log: &[serde_json::Value]) -> Vec<(&str, &str)> {
    log.iter()
        .filter_map(|frame| {
            let kind = frame["method"]
                .as_str()
                .or_else(|| frame["type"].as_str())?;
            let text = match kind {
                "turn/start" | "turn/steer" => &frame["params"]["input"][0]["text"],
                "session/prompt" | "_session/steering" => &frame["params"]["prompt"][0]["text"],
                "prompt" | "steer" => &frame["message"],
                "user" => &frame["message"]["content"],
                _ => return None,
            };
            Some((kind, text.as_str().unwrap()))
        })
        .collect()
}

fn check_delivery(profile: Agent, task: &str, source: Delivery) {
    let sandbox = Sandbox::new().with_fake_acp();
    let bin = sandbox.root.path().join("bin");
    if task != "hold" {
        fs::write(bin.join("steering"), "").unwrap();
    }
    let user = matches!(source, Delivery::User);
    // A report is written into the turn at once; what the user queued waits for a tool.
    if task == "allow" && !user {
        fs::write(bin.join("late"), "").unwrap();
    }
    let queues = profile == Agent::ClaudeCode && task == "deliver" && user;
    if queues {
        fs::write(bin.join("second"), "").unwrap();
    }
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    sandbox.start_profile(&host, 1, profile, None);
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    let worker = matches!(source, Delivery::Report).then(|| delivery_worker(&sandbox, &host));

    prompt(&host, task);
    seen.reaches(&host, "the active turn", |c| {
        c.phase == Phase::Working
            && match task {
                "allow" => !c.asks.is_empty(),
                _ if profile == Agent::ClaudeCode => c.entries.iter().any(|e| {
                    matches!(
                        e,
                        Entry::Tool {
                            state: ToolState::Running,
                            ..
                        }
                    )
                }),
                _ => !said(c).is_empty(),
            }
    });
    let expected = if let Some((_, reporter, _)) = &worker {
        agents::report(reporter, "private report text").unwrap();
        "pr00fview --agents wait"
    } else {
        prompt(&host, "new direction");
        "new direction"
    };
    if task == "hold" || task == "allow" || queues {
        if matches!(source, Delivery::User) {
            seen.reaches(&host, "the queued message", |c| c.queued == [expected]);
        }
        if task == "hold" || queues {
            fs::write(bin.join("finish"), "").unwrap();
        } else {
            // The fake insists the very next frame answers this permission.
            let ask = &seen.conversation(1).unwrap().asks[0];
            let choice = ask.choices.iter().find(|c| c.allows).unwrap().id.clone();
            agent(
                &host,
                AgentCommand::Answer {
                    tab: 1,
                    ask: ask.id,
                    choice,
                },
            );
        }
    }
    let fallback = matches!(task, "reject" | "silent" | "hold" | "allow");
    seen.reaches(&host, "delivery and an empty queue", |c| {
        c.phase == Phase::Ready
            && c.queued.is_empty()
            && (!fallback || said(c).iter().any(|s| s.contains(expected)))
    });
    // Let a further turn finish before counting. A second copy must not have
    // followed the acknowledgement, even if the report is still unread.
    prompt(&host, "after");
    seen.reaches(&host, "the next reply", |c| {
        c.phase == Phase::Ready && said(c).contains(&"done: after")
    });

    let log = sandbox.acp_log();
    let inputs = delivery_inputs(&log);
    let (start, steer) = match profile {
        Agent::Codex => ("turn/start", "turn/steer"),
        Agent::Pi => ("prompt", "steer"),
        Agent::ClaudeCode => ("user", "user"),
        Agent::OpenCode | Agent::Antigravity => ("session/prompt", "_session/steering"),
    };
    let text = inputs[1].1;
    if let Some((parent, _, folder)) = worker {
        assert!(text.contains(expected), "{inputs:?}");
        assert!(!text.contains("private report text"), "{inputs:?}");
        assert_eq!(
            agents::news(&parent).unwrap().reports,
            [(folder, "private report text".to_owned())]
        );
        assert!(agents::news(&parent).unwrap().reports.is_empty());
    } else {
        assert_eq!(text, expected);
    }
    let mut wanted = vec![(start, task)];
    if !fallback || task == "reject" || task == "silent" {
        wanted.push((steer, text));
    }
    if fallback {
        wanted.push((start, text));
    }
    wanted.push((start, "after"));
    assert_eq!(inputs, wanted);
    assert_eq!(
        log.iter()
            .filter(|m| m["request"]["subtype"] == "background_tasks")
            .count(),
        usize::from(task == "run")
    );
}

#[test]
fn integrated_delivery_codex() {
    check_delivery(Agent::Codex, "deliver", Delivery::User);
    check_delivery(Agent::Codex, "deliver", Delivery::Report);
}

#[test]
fn integrated_delivery_does_not_wait_forever_for_an_unanswered_steer() {
    for source in [Delivery::User, Delivery::Report] {
        check_delivery(Agent::Codex, "silent", source);
    }
}

#[test]
fn integrated_delivery_pi() {
    check_delivery(Agent::Pi, "deliver", Delivery::User);
    check_delivery(Agent::Pi, "deliver", Delivery::Report);
}

#[test]
fn integrated_delivery_opencode() {
    check_delivery(Agent::OpenCode, "deliver", Delivery::User);
    check_delivery(Agent::OpenCode, "deliver", Delivery::Report);
}

#[test]
fn integrated_delivery_antigravity() {
    check_delivery(Agent::Antigravity, "deliver", Delivery::User);
    check_delivery(Agent::Antigravity, "deliver", Delivery::Report);
}

#[test]
fn integrated_delivery_claude_only_backgrounds_bash() {
    for source in [Delivery::User, Delivery::Report] {
        check_delivery(Agent::ClaudeCode, "run", source);
        check_delivery(Agent::ClaudeCode, "deliver", source);
    }
}

#[test]
fn integrated_delivery_waits_for_permission() {
    for source in [Delivery::User, Delivery::Report] {
        check_delivery(Agent::ClaudeCode, "allow", source);
    }
}

#[test]
fn integrated_delivery_without_acp_steering_waits_for_the_next_turn() {
    for source in [Delivery::User, Delivery::Report] {
        check_delivery(Agent::OpenCode, "hold", source);
    }
}

#[test]
fn integrated_delivery_rejection_retries_once_as_a_prompt() {
    for profile in [Agent::Codex, Agent::Pi, Agent::Antigravity] {
        for source in [Delivery::User, Delivery::Report] {
            check_delivery(profile, "reject", source);
        }
    }
}

#[test]
fn an_integrated_agent_keeps_what_comes_while_it_works_and_drops_planning_when_it_ends() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    let terminal = sandbox.acp_log()[0]["terminal"].clone();
    let (_, list) = terminal.as_str().unwrap().split_once(':').unwrap();
    let mut env = sandbox.env.clone();
    env.insert(TERMINAL_VARIABLE.into(), format!("7:{list}").into());
    let work = sandbox.work();
    open(&host, &mut seen, 7, &work);
    host.send(Command::Show(Some(1)));

    prompt(&host, "ask");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    let ask = seen.conversation(1).unwrap().asks[0].id;
    // Another agent sees it and writes to it; the user's window is a moment behind.
    let peers = agents::list(&env).unwrap().others;
    assert!(peers.iter().any(|peer| peer.tab == 1), "{peers:?}");
    agents::tell(&env, 1, "from a peer").unwrap();
    prompt(&host, "later");
    agent(
        &host,
        AgentCommand::Answer {
            tab: 1,
            ask,
            choice: "once".into(),
        },
    );
    seen.reaches(&host, "both sent", |c| {
        c.phase == Phase::Ready
            // What waited together went as one prompt.
            && said(c).iter().any(|text| {
                text.starts_with("done:") && text.contains("from a peer") && text.contains("later")
            })
    });

    host.send(Command::Planning { tab: 1, on: true });
    seen.until(&host, "planning on", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Planning(tabs) if tabs == &[1]))
    });
    // The first prompt takes the instruction with it.
    prompt(&host, "told");
    seen.reaches(&host, "it told", |c| {
        c.phase == Phase::Ready && said(c).iter().any(|text| text.starts_with("done: told"))
    });
    prompt(&host, "crash");
    seen.until(&host, "planning off with the agent", |s| {
        let last = s.updates.iter().rev().find_map(|u| match u {
            Update::Planning(tabs) => Some(tabs.clone()),
            _ => None,
        });
        last == Some(Vec::new())
    });
}
