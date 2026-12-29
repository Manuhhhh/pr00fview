//! One-off commands, restored chats and session profiles.

use super::*;

#[test]
fn command_once_is_visible_to_the_window_but_never_listed_or_reusable() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap().join("sub");
    fs::create_dir(&work).unwrap();
    let line = "pwd; exit 7";
    let id = agents::command_once(&me, &work, line).unwrap();
    seen.until(&host, "pending one-off", |s| {
        commands(s).iter().any(|e| e.declaration.id == id)
    });
    let pending = &commands(&seen)[0];
    assert!(!pending.declaration.approved);
    assert!(!pending.run.unwrap().running);
    assert_eq!(pending.declaration.folder, work);
    assert_eq!(pending.declaration.command, line);
    assert!(agents::listed(&me).unwrap().is_empty());
    host.send(Command::Commands(CommandAction::ApproveOnce {
        id,
        folder: work.clone(),
        command: line.into(),
    }));
    seen.until(&host, "one-off gone", |s| commands(s).is_empty());
    let done = &agents::once_status(&me, id).unwrap()[0];
    assert!(matches!(
        done.declaration.last,
        Some(Outcome::Failed(Some(7), _))
    ));
    assert_eq!(
        fs::read_to_string(done.log.as_ref().unwrap())
            .unwrap()
            .trim(),
        work.to_str().unwrap()
    );
    assert!(agents::listed(&me).unwrap().is_empty());
    let next = agents::command_once(&me, &work, line).unwrap();
    assert_ne!(next, id);
    assert!(
        !agents::once_status(&me, next).unwrap()[0]
            .declaration
            .approved
    );
    agents::stop_command(&me, next).unwrap();
    assert!(agents::once_status(&me, next).unwrap().is_empty());
}

#[test]
fn restore_chats_continues_the_announced_session_without_replaying_a_prompt() {
    for profile in [Agent::Codex, Agent::Pi, Agent::OpenCode, Agent::Antigravity] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (_, host) = sandbox.window("original");
        sandbox.start_profile(&host, 1, profile, Some("hello"));
        let mut seen = Seen::default();
        seen.first_reply(&host, 1);
        let session = seen
            .updates
            .iter()
            .find_map(|update| match update {
                Update::Resumable(1, Some(id)) => Some(id.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no session for {profile:?}"));

        let (_, reopened) = sandbox.window("reopened");
        reopened.send(Command::Show(Some(1)));
        agent(
            &reopened,
            AgentCommand::StartProfile {
                tab: 1,
                cwd: sandbox.work(),
                agent: profile,
                first: None,
                tuning: Default::default(),
                resume: Some(Resume {
                    session,
                    worker: false,
                }),
                profile: None,
            },
        );
        let mut restored = Seen::default();
        let chat = restored.first_reply(&reopened, 1);
        assert_eq!(chat.entries[0], Entry::Prompt("hello".into()));
        assert_eq!(said(chat), ["done: hello"]);
        prompt(&reopened, "next");
        restored.reaches(&reopened, "continued conversation", |c| {
            c.phase == Phase::Ready && said(c) == ["done: hello", "done: next"]
        });
    }
}

#[test]
fn a_window_hears_which_of_its_tabs_declared_or_ran_each_command() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let work = sandbox.work().canonicalize().unwrap();
    open(&host, &mut seen, 2, &work);
    let used = |s: &Seen, label: &str| {
        let found = commands(s).iter().find(|e| e.declaration.label == label);
        found.and_then(|e| e.tabs.clone())
    };

    agents::declare(&inside(1), &work, "test", "true", false, None).unwrap();
    seen.until(&host, "the declarer", |s| used(s, "test") == Some(vec![1]));
    approve(&host, &mut seen, 0);
    assert_eq!(used(&seen, "test"), Some(vec![1]), "approving is no use");

    agents::run_command(&inside(2), &work, "test").unwrap();
    seen.until(&host, "the runner", |s| used(s, "test") == Some(vec![1, 2]));

    host.send(Command::Commands(CommandAction::Add {
        folder: work.clone(),
        label: "docs".into(),
        command: "true".into(),
        kind: Kind::Build,
    }));
    seen.until(&host, "added on screen", |s| {
        used(s, "docs") == Some(vec![2])
    });
    host.send(Command::Show(Some(1)));
    host.send(Command::Commands(CommandAction::Run {
        folder: work.clone(),
        label: "docs".into(),
    }));
    seen.until(&host, "run on screen", |s| {
        used(s, "docs") == Some(vec![1, 2])
    });
    // What `command list` answers says nothing of tabs.
    let listed = agents::listed(&inside(1)).unwrap();
    assert!(listed.iter().all(|e| e.tabs.is_none()));
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

/// The profile the window was last told the session in `tab` has.
fn told_profile(seen: &Seen, tab: u64) -> Option<&str> {
    seen.updates.iter().rev().find_map(|u| match u {
        Update::SessionProfile(t, name) if *t == tab => Some(name.as_str()),
        _ => None,
    })
}

/// The name of the list, as a terminal in `tab` is told it.
fn list_name(sandbox: &Sandbox, host: &Host, seen: &mut Seen, tab: u64) -> String {
    let work = sandbox.work();
    open(host, seen, tab, &work);
    run(
        host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(host, "said-2");
    let me = fs::read_to_string(work.join("me")).unwrap();
    me.split_once(':').unwrap().1.to_owned()
}

/// The agent of the chat asked for when the orchestrator in `tab` spawns into `folder`.
fn spawned_by(
    sandbox: &Sandbox,
    host: &Host,
    seen: &mut Seen,
    list: &str,
    tab: u64,
    folder: &str,
) -> Result<Option<Agent>, agents::Error> {
    let work = sandbox.work();
    let folder = work.join(folder);
    fs::create_dir(&folder).unwrap();
    let mut env = sandbox.env.clone();
    env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
    agents::spawn(&env, &folder, &work.join("task.md"))?;
    seen.until(host, "the request", |s| asked_to_list(s, &folder).is_some());
    Ok(asked_to_list(seen, &folder).unwrap())
}

#[test]
fn the_workers_of_each_session_have_its_own_profile() {
    let sandbox = Sandbox::new().with_fake_acp();
    sandbox.choose_default_profile("A");
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    let list = list_name(&sandbox, &host, &mut seen, 9);
    for (tab, profile) in [(1, None), (3, Some("B"))] {
        host.send(Command::Show(Some(tab)));
        agent(&host, orchestrator(&work, tab, profile));
        seen.until(&host, "the orchestrator", |s| {
            s.conversation(tab).is_some_and(|c| c.phase == Phase::Ready)
        });
    }
    assert_eq!(told_profile(&seen, 1), Some("A"));
    assert_eq!(told_profile(&seen, 3), Some("B"));

    // The default is only for what is new.
    sandbox.choose_default_profile("B");
    let spawned = spawned_by(&sandbox, &host, &mut seen, &list, 1, "one");
    assert_eq!(spawned.unwrap(), Some(Agent::Codex));
    let spawned = spawned_by(&sandbox, &host, &mut seen, &list, 3, "two");
    assert_eq!(spawned.unwrap(), Some(Agent::Pi));

    let set = |tab, profile: &str| Command::SessionProfile {
        tab,
        profile: profile.into(),
    };
    host.send(set(1, "Gone"));
    seen.until(&host, "the change", |s| told_profile(s, 1) == Some("Gone"));
    assert!(matches!(
        spawned_by(&sandbox, &host, &mut seen, &list, 1, "three"),
        Err(agents::Error::Spawn(agents::Refused::Profile))
    ));
    // No profile: workers of the same agent.
    host.send(set(1, ""));
    seen.until(&host, "the change", |s| told_profile(s, 1) == Some(""));
    let spawned = spawned_by(&sandbox, &host, &mut seen, &list, 1, "four");
    assert_eq!(spawned.unwrap(), Some(Agent::ClaudeCode));

    host.send(Command::Shutdown);
    seen.until(&host, "the service gone", |s| {
        s.updates.iter().any(|u| matches!(u, Update::ShutDown))
    });
    drop(host);
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "what each session has", |s| {
        told_profile(s, 1) == Some("") && told_profile(s, 3) == Some("B")
    });
    sandbox.choose_default_profile("A");
    host.send(Command::Show(Some(3)));
    agent(&host, orchestrator(&work, 3, None));
    seen.until(&host, "the orchestrator again", |s| {
        s.conversation(3).is_some_and(|c| c.phase == Phase::Ready)
    });
    let spawned = spawned_by(&sandbox, &host, &mut seen, &list, 3, "five");
    assert_eq!(spawned.unwrap(), Some(Agent::Pi));
}

#[test]
fn a_terminal_session_keeps_its_profile_until_it_is_closed() {
    let sandbox = Sandbox::new();
    sandbox.choose_default_profile("A");
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    seen.until(&host, "its profile", |s| told_profile(s, 1) == Some("A"));
    host.send(Command::SessionProfile {
        tab: 2,
        profile: "B".into(),
    });
    open(&host, &mut seen, 2, &work);
    assert_eq!(told_profile(&seen, 2), Some("B"));
    host.send(Command::Close { tab: 2 });
    drop(host);

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the one left", |s| told_profile(s, 1) == Some("A"));
    assert_eq!(told_profile(&seen, 2), None);
}

#[test]
fn the_models_an_agent_announced_are_kept_for_the_next_window() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    seen.reaches(&host, "the catalog", |c| !c.models.is_empty());
    // Opened without naming a profile, it has the default of then: none.
    seen.until(&host, "its profile", |s| told_profile(s, 1) == Some(""));
    let announced = seen.conversation(1).unwrap().models.clone();
    let state = sandbox.state_folder();
    let kept = || verify_core::terminal::agent_models_in(&state, Agent::OpenCode);
    until("the catalog kept", || {
        kept().is_ok_and(|models| !models.is_empty())
    });
    let kept = kept().unwrap();
    let ids = |models: &[Model]| models.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&kept), ids(&announced));
    assert_eq!(kept, announced);
    let none = verify_core::terminal::agent_models_in(&state, Agent::Codex);
    assert!(none.unwrap().is_empty());
}

#[test]
fn a_window_from_before_leaves_its_sessions_following_the_default() {
    let sandbox = Sandbox::new();
    sandbox.choose_default_profile("A");
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    let list = list_name(&sandbox, &host, &mut seen, 9);
    let mut old = old_window(&sandbox, &list);
    frame(
        &mut old,
        &serde_json::json!({"do": "launch", "tab": 1, "cwd": work}).to_string(),
    );
    open(&host, &mut seen, 2, &work);
    until("the old window's shell", || {
        host.send(Command::Connect);
        seen.until(&host, "anything", |_| true);
        seen.state(1) == Some(TabState::Live)
    });
    assert_eq!(told_profile(&seen, 1), None);
    assert_eq!(told_profile(&seen, 2), Some("A"));
}

#[test]
fn choosing_a_session_profile_on_an_old_service_says_it_is_not_applied() {
    let sandbox = Sandbox::new();
    let folder = sandbox.socket().parent().unwrap().to_path_buf();
    fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = UnixListener::bind(sandbox.socket()).unwrap();
    let older = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let read = |stream: &mut UnixStream| {
            let mut head = [0; 4];
            stream.read_exact(&mut head).ok()?;
            let mut body = vec![0; u32::from_le_bytes(head) as usize];
            stream.read_exact(&mut body).ok()?;
            Some(String::from_utf8_lossy(&body).into_owned())
        };
        read(&mut stream).unwrap();
        frame(&mut stream, r#"{"welcome":2}"#);
        std::iter::from_fn(|| read(&mut stream)).collect::<Vec<_>>()
    });
    let (_, host) = sandbox.window("c");
    host.send(Command::SessionProfile {
        tab: 1,
        profile: "no profile has this name".into(),
    });
    let mut seen = Seen::default();
    seen.until(&host, "the refusal", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Failed(Fault::Service(why)) if why.contains("older")))
    });
    drop(host);
    let sent = older.join().unwrap();
    assert!(sent.iter().all(|m| !m.contains("session-profile")));
}
