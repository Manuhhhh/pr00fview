//! Sounds, messages between agents and notes.

use super::*;

#[test]
fn with_no_window_the_service_plays_the_chosen_sound_and_with_one_it_leaves_it_alone() {
    let mut sandbox = Sandbox::new();
    let home = sandbox.root.path().join("h");
    let bin = sandbox.root.path().join("bin");
    let played = sandbox.root.path().join("played");
    let sound = sandbox.root.path().join("ding.oga");
    fs::write(&sound, b"ding").unwrap();
    fs::create_dir_all(home.join(".config/pr00fview")).unwrap();
    fs::write(
        home.join(".config/pr00fview/sounds"),
        format!("finished={}\n", sound.display()),
    )
    .unwrap();
    fs::create_dir(&bin).unwrap();
    let player = bin.join("pw-play");
    fs::write(
        &player,
        format!("#!/bin/sh\necho \"$1\" >>{}\n", played.display()),
    )
    .unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
    sandbox.env.insert(
        "PATH".into(),
        format!("{}:/usr/bin:/bin", bin.display()).into(),
    );

    let work = sandbox.work();
    let agent = work.join("codex");
    fs::write(
        &agent,
        "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
         say working; sleep 1; say done; sleep 1; say working; sleep 3; say done; sleep 30\n",
    )
    .unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();

    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(&host, "./codex");
    seen.says(&host, 1, Agent::Codex, Some(Activity::Done));
    seen.says(&host, 1, Agent::Codex, Some(Activity::Working));
    // The window was there for the first "done": playing it is the window's business.
    assert!(!played.exists());
    drop(host);
    until("the sound", || {
        fs::read_to_string(&played).is_ok_and(|p| p == format!("{}\n", sound.display()))
    });
    let (_, host) = sandbox.window("c");
    host.send(Command::Close { tab: 1 });
}

/// Stands for an agent that takes pastes: what reaches it is written to `<script>.got`.
fn listening_agent(folder: &Path, name: &str) {
    let path = folder.join(name);
    fs::write(
        &path,
        "#!/bin/sh\nstty raw -echo\n\
         [ \"$2\" = plain ] || printf '\\033[?2004h'\n\
         printf '\\033]7501;state=%s\\033\\\\' \"$1\"\n\
         cat >\"$0.got\"\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn an_agent_sees_the_others_and_sends_them_a_message() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    for name in ["claude", "codex", "opencode", "pi"] {
        listening_agent(&work, name);
    }
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let mut env = sandbox.env.clone();
    let me = fs::read_to_string(work.join("me")).unwrap();
    env.insert(TERMINAL_VARIABLE.into(), me.into());

    run(&host, "./claude working");
    seen.says(&host, 1, Agent::ClaudeCode, Some(Activity::Working));
    for (tab, line, agent, activity) in [
        (2, "./codex done", Agent::Codex, Activity::Done),
        (
            3,
            "./opencode blocked",
            Agent::OpenCode,
            Activity::AwaitingReply,
        ),
        (4, "./pi done plain", Agent::Pi, Activity::Done),
    ] {
        open(&host, &mut seen, tab, &work);
        run(&host, line);
        seen.says(&host, tab, agent, Some(activity));
    }
    open(&host, &mut seen, 5, &work);

    // A shell is not an agent.
    let found = agents::list(&env).unwrap();
    assert_eq!(found.you, 1);
    let listed: Vec<_> = found
        .others
        .iter()
        .map(|p| {
            (
                p.tab,
                p.presence.agent,
                p.presence.activity,
                p.folder.clone(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (2, Agent::Codex, Some(Activity::Done), Some(work.clone())),
            (
                3,
                Agent::OpenCode,
                Some(Activity::AwaitingReply),
                Some(work.clone())
            ),
            (4, Agent::Pi, Some(Activity::Done), Some(work.clone())),
        ]
    );

    let refused = |tab, text: &str| match agents::tell(&env, tab, text) {
        Err(agents::Error::Refused(why)) => why,
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(1, "me"), Refusal::Yourself);
    // It may be asking for a permission: the message waits.
    assert_eq!(agents::tell(&env, 3, "yes").unwrap(), agents::Told::Held);
    // Every line would be sent by itself.
    assert_eq!(refused(4, "a\nb"), Refusal::NotReady);
    assert_eq!(refused(5, "rm x"), Refusal::NoAgent);
    assert_eq!(refused(9, "hi"), Refusal::NoAgent);
    assert_eq!(refused(2, &"x".repeat(16 * 1024 + 1)), Refusal::TooLong);

    // Its screen shows no empty prompt: the message waits.
    let told = agents::tell(&env, 2, "are you editing a.rs?").unwrap();
    assert_eq!(told, agents::Told::Held);
    for quiet in ["codex", "opencode", "pi"] {
        assert_eq!(fs::read(work.join(format!("{quiet}.got"))).unwrap(), b"");
    }

    // Outside a terminal of the service there is nobody to speak for.
    assert!(matches!(
        agents::list(&sandbox.env),
        Err(agents::Error::Outside)
    ));
    for tab in 1..=5 {
        host.send(Command::Close { tab });
    }
}

#[test]
fn the_window_leaves_notes_to_an_agent_that_is_not_on_screen_or_says_why_not() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    for name in ["codex", "opencode", "pi"] {
        listening_agent(&work, name);
    }
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    for (tab, line, agent, activity) in [
        (1, "./codex done", Agent::Codex, Activity::Done),
        (
            2,
            "./opencode blocked",
            Agent::OpenCode,
            Activity::AwaitingReply,
        ),
        (3, "./pi done plain", Agent::Pi, Activity::Done),
    ] {
        open(&host, &mut seen, tab, &work);
        run(&host, line);
        seen.says(&host, tab, agent, Some(activity));
    }
    open(&host, &mut seen, 4, &work);

    let mut asked = 0;
    let mut leave = |tab, text: &str| {
        asked += 1;
        host.send(Command::Notes {
            id: asked,
            tab,
            text: text.into(),
        });
        let mut answer = None;
        until("the answer", || {
            for update in host.poll() {
                if let Update::Notes(id, told) = update {
                    assert_eq!(id, asked);
                    answer = Some(told);
                }
            }
            answer.is_some()
        });
        answer.unwrap()
    };
    let refused = |why| Err(Undelivered::Refused(why));
    assert_eq!(leave(2, "yes"), refused(Refusal::AwaitingReply));
    assert_eq!(leave(3, "a\nb"), refused(Refusal::NotReady));
    assert_eq!(leave(4, "rm x"), refused(Refusal::NoAgent));
    let long = "x".repeat(16 * 1024 + 1);
    assert_eq!(leave(1, &long), refused(Refusal::TooLong));
    assert_eq!(leave(1, "one\ntwo\x1b[201~\r\x03"), Ok(()));

    // One paste, and no Enter after it.
    let expected = "\x1b[200~one\ntwo[201~\x1b[201~";
    let got = work.join("codex.got");
    until("the notes", || {
        fs::read_to_string(&got).is_ok_and(|t| t.len() >= expected.len())
    });
    assert_eq!(fs::read_to_string(&got).unwrap(), expected);
    for quiet in ["opencode", "pi"] {
        assert_eq!(fs::read(work.join(format!("{quiet}.got"))).unwrap(), b"");
    }
    for tab in 1..=4 {
        host.send(Command::Close { tab });
    }
}

#[test]
fn notes_without_a_service_are_not_left_and_none_is_started_for_them() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    host.send(Command::Notes {
        id: 7,
        tab: 1,
        text: "hi".into(),
    });
    let mut answers = Vec::new();
    until("the answer", || {
        answers.extend(host.poll());
        !answers.is_empty()
    });
    assert!(
        matches!(
            answers[..],
            [Update::Notes(7, Err(Undelivered::Disconnected))]
        ),
        "{answers:?}"
    );
}

/// Stands for an agent that keeps the prompt it was started with in `<folder>/got`.
#[test]
fn a_held_message_is_not_given_to_the_next_agent_of_the_same_kind() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let path = work.join("opencode");
    // Working, it stays until told to leave; done, it takes what is typed.
    fs::write(
        &path,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h'\n\
         printf '\\033]7501;state=%s\\033\\\\' \"$1\"\n\
         [ \"$1\" = done ] && cat >got\n\
         while [ ! -e quit ]; do sleep 0.02; done\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let mut env = sandbox.env.clone();
    let me = fs::read_to_string(work.join("me")).unwrap();
    env.insert(TERMINAL_VARIABLE.into(), me.into());
    open(&host, &mut seen, 2, &work);
    run(&host, "./opencode working; ./opencode done");
    seen.says(&host, 2, Agent::OpenCode, Some(Activity::Working));

    let told = agents::tell(&env, 2, "for the first one").unwrap();
    assert_eq!(told, agents::Told::Held);
    fs::write(work.join("quit"), "").unwrap();
    seen.says(&host, 2, Agent::OpenCode, Some(Activity::Done));
    // Longer than a prompt has to be quiet before anything is submitted to it.
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(fs::read_to_string(work.join("got")).unwrap(), "");
    for tab in 1..=2 {
        host.send(Command::Close { tab });
    }
}
