//! Model, effort and planning of integrated chats.

use super::*;

fn offered_model<'a>(chat: &'a Conversation, name: &str) -> &'a Model {
    chat.models
        .iter()
        .find(|m| m.name.contains(name))
        .unwrap_or_else(|| panic!("missing {name} in {:?}", chat.models))
}

fn offers_high(model: &Model) {
    assert!(model.efforts.iter().any(|e| e == "high"), "{model:?}");
}

fn check_controls(profile: Agent, other: Agent) {
    let sandbox = Sandbox::new().with_fake_acp();
    // Pi and ACP advertise /inspect. Codex takes a plain prompt.
    let inspect = if profile == Agent::Codex {
        "inspect"
    } else {
        "/inspect"
    };
    let chosen = {
        let (_, host) = sandbox.window("c");
        let mut seen = Seen::default();
        sandbox.start_profile(&host, 1, profile, Some("inspect"));
        let chat = seen.first_reply(&host, 1);
        let model = offered_model(chat, "Atlas");
        // ACP reports the efforts of the active model only.
        if matches!(profile, Agent::OpenCode | Agent::Antigravity) {
            offers_high(offered_model(chat, "Swift"));
        } else {
            offers_high(model);
        }
        if profile != Agent::Codex {
            assert!(
                chat.commands
                    .iter()
                    .any(|cmd| cmd.name == "inspect" && cmd.about == "Show active settings"),
                "{:?}",
                chat.commands
            );
        }
        // The service owns the encoding of provider and model in the picker.
        let chosen = model.id.clone();
        agent(
            &host,
            AgentCommand::Tune {
                tab: 1,
                model: Some(chosen.clone()),
                effort: Some("high".into()),
            },
        );
        prompt(&host, inspect);
        seen.reaches(&host, "the tuned reply", |c| {
            c.phase == Phase::Ready && said(c).len() == 2
        });
        let chat = seen.conversation(1).unwrap();
        assert_eq!(said(chat), ["swift low", "atlas high"]);
        offers_high(offered_model(chat, "Atlas"));
        assert_eq!(chat.options.model.as_ref(), Some(&chosen));
        assert_eq!(chat.options.effort.as_deref(), Some("high"));
        let log = sandbox.acp_log();
        assert_eq!(log.iter().filter(|m| m["pid"].is_number()).count(), 1);
        host.send(Command::Close { tab: 1 });
        chosen
    };
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    sandbox.start_profile(&host, 2, other, Some("inspect"));
    let other = seen.first_reply(&host, 2);
    assert_eq!(said(other), ["swift low"]);
    assert_ne!(other.options.model.as_ref(), Some(&chosen));
    assert_ne!(other.options.effort.as_deref(), Some("high"));

    // The first prompt of a new chat must already use the saved settings, also when
    // an ACP agent tells its commands after they were asked for.
    fs::write(sandbox.root.path().join("bin/commands-late"), "").unwrap();
    sandbox.start_profile(&host, 3, profile, Some(inspect));
    let chat = seen.first_reply(&host, 3);
    assert_eq!(said(chat), ["atlas high"]);
    assert_eq!(chat.options.model.as_ref(), Some(&chosen));
    assert_eq!(chat.options.effort.as_deref(), Some("high"));
}

#[test]
fn integrated_controls_codex() {
    check_controls(Agent::Codex, Agent::Pi);
}

#[test]
fn integrated_controls_pi() {
    check_controls(Agent::Pi, Agent::Codex);
}

#[test]
fn integrated_controls_opencode() {
    check_controls(Agent::OpenCode, Agent::Antigravity);
}

#[test]
fn integrated_controls_antigravity() {
    check_controls(Agent::Antigravity, Agent::OpenCode);
}

#[test]
fn a_new_chat_starts_with_the_model_effort_and_planning_chosen_before() {
    let sandbox = Sandbox::new().with_fake_acp();
    let planning = |seen: &Seen, tab| {
        seen.updates
            .iter()
            .rev()
            .find_map(|u| match u {
                Update::Planning(tabs) => Some(tabs.contains(&tab)),
                _ => None,
            })
            .unwrap_or(false)
    };
    {
        let (_, host) = sandbox.window("c");
        let mut seen = Seen::default();
        sandbox.start_profile(&host, 1, Agent::ClaudeCode, None);
        seen.reaches(&host, "ready", |c| c.phase == Phase::Ready);
        agent(
            &host,
            AgentCommand::Tune {
                tab: 1,
                model: Some("haiku".into()),
                effort: Some("low".into()),
            },
        );
        host.send(Command::Planning { tab: 1, on: true });
        seen.until(&host, "both chosen", |s| {
            planning(s, 1)
                && s.conversation(1)
                    .is_some_and(|c| c.options.model.is_some() && c.options.effort.is_some())
        });
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    let launches = || {
        let log = sandbox.acp_log();
        let argv = log.iter().filter(|line| line["argv"].is_array());
        argv.map(|line| (line["program"].clone(), line["argv"].to_string()))
            .collect::<Vec<_>>()
    };
    sandbox.start_profile(&host, 2, Agent::ClaudeCode, Some("hello"));
    seen.until(&host, "the first turn", |s| {
        planning(s, 2)
            && s.conversation(2).is_some_and(|c| {
                c.phase == Phase::Ready
                    && c.options.model.as_deref() == Some("haiku")
                    && c.options.effort.as_deref() == Some("low")
                    && !said(c).is_empty()
            })
    });
    let (_, argv) = launches().pop().unwrap();
    assert!(argv.contains(r#""--model","haiku""#), "{argv}");
    assert!(argv.contains(r#""--effort","low""#), "{argv}");
    let reply = said(seen.conversation(2).unwrap()).join("\n");
    assert!(reply.contains("For each user goal until"), "{reply}");

    // Each agent has its own model and effort.
    sandbox.start_profile(&host, 3, Agent::Codex, None);
    seen.until(&host, "codex", |s| {
        s.conversation(3).is_some_and(|c| c.phase == Phase::Ready)
    });
    assert_eq!(seen.conversation(3).unwrap().options.model, None);

    // Off is remembered too.
    host.send(Command::Show(Some(3)));
    host.send(Command::Planning { tab: 3, on: false });
    seen.until(&host, "planning off", |s| !planning(s, 3));
    sandbox.start_profile(&host, 4, Agent::ClaudeCode, None);
    seen.until(&host, "another chat", |s| {
        s.conversation(4).is_some_and(|c| c.phase == Phase::Ready)
    });
    assert!(!planning(&seen, 4));
}

#[test]
fn a_worker_of_an_integrated_chat_is_an_integrated_chat_that_yolo_covers() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = sandbox.work();
    let folder = work.join("feature");
    fs::create_dir(&folder).unwrap();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    // A terminal tells the name of the list.
    open(&host, &mut seen, 9, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let me = fs::read_to_string(work.join("me")).unwrap();
    let list = me.split_once(':').unwrap().1.to_owned();
    let inside = |tab: u64| {
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    let chat = |tab, cwd: &Path| AgentCommand::StartProfile {
        tab,
        cwd: cwd.into(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: None,
        profile: None,
    };
    host.send(Command::Show(Some(1)));
    agent(&host, chat(1, &work));
    seen.reaches(&host, "the orchestrator", |c| c.phase == Phase::Ready);
    host.send(Command::Commands(CommandAction::Yolo(true)));

    let task = work.join("task.md");
    agents::spawn(&inside(1), &folder, &task).unwrap();
    seen.until(&host, "the request", |s| {
        asked_to_list(s, &folder).is_some()
    });
    assert_eq!(asked_to_list(&seen, &folder), Some(Some(Agent::ClaudeCode)));

    host.send(Command::Show(Some(2)));
    agent(&host, chat(2, &folder));
    let task_said = format!(
        "done: Read {} and do the task it describes.",
        task.display()
    );
    seen.until(&host, "the task done", |s| {
        s.conversation(2)
            .is_some_and(|c| said(c).contains(&task_said.as_str()))
    });
    let held = seen.conversation(2).unwrap();
    assert_eq!(held.options.mode.as_deref(), Some("yolo"));
    agent(
        &host,
        AgentCommand::Prompt {
            tab: 2,
            text: "allow".into(),
        },
    );
    // The fake agent goes on only once it is allowed.
    seen.until(&host, "its permission answered", |s| {
        s.conversation(2).is_some_and(|c| {
            let ran = c.entries.iter().any(|e| {
                matches!(
                    e,
                    Entry::Tool {
                        state: ToolState::Done,
                        ..
                    }
                )
            });
            ran && c.asks.is_empty() && c.phase == Phase::Ready
        })
    });
    host.send(Command::Commands(CommandAction::Yolo(false)));
    seen.until(&host, "yolo over", |s| {
        s.conversation(2).is_some_and(|c| c.options.mode.is_none())
    });
    agent(
        &host,
        AgentCommand::Prompt {
            tab: 2,
            text: "ask".into(),
        },
    );
    seen.until(&host, "its permission", |s| {
        s.conversation(2).is_some_and(|c| !c.asks.is_empty())
    });
    std::thread::sleep(Duration::from_millis(500));
    seen.until(&host, "nothing", |_| true);
    assert!(!seen.conversation(2).unwrap().asks.is_empty());

    let status = agents::status(&inside(1), Some(&folder)).unwrap();
    assert_eq!(status[0].tab, Some(2));
    assert_eq!(
        status[0].state,
        agents::WorkerState::Running(Some(Activity::AwaitingReply))
    );
    assert!(matches!(
        agents::close(&inside(1), Some(&folder)),
        Err(agents::Error::Spawn(agents::Refused::Awaiting))
    ));
    agent(&host, AgentCommand::Cancel { tab: 2 });
    seen.until(&host, "the turn over", |s| {
        s.conversation(2)
            .is_some_and(|c| c.asks.is_empty() && c.phase == Phase::Ready)
    });

    agents::report(&inside(2), "done").unwrap();
    let news = agents::news(&inside(1)).unwrap();
    assert_eq!(news.reports, [(folder.clone(), "done".to_owned())]);
    assert_eq!(news.workers[0].tab, Some(2));
    assert!(agents::tell(&inside(1), 2, "more").is_ok());
    seen.until(&host, "what was sent", |s| {
        s.conversation(2)
            .is_some_and(|c| said(c).iter().any(|t| t.contains("more")))
    });
    let closed = agents::close(&inside(1), Some(&folder)).unwrap();
    assert_eq!(closed.folders, std::slice::from_ref(&folder));
    seen.until(&host, "the row dropped", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Dismiss(2)))
    });
}
