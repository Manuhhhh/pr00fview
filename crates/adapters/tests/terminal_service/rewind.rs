//! Going back in an integrated chat.

use super::*;

/// Two turns of `profile` in tab 1, each with the point before it.
fn two_turns(sandbox: &Sandbox, profile: Agent) -> (Host, Seen) {
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    sandbox.start_profile(&host, 1, profile, None);
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    for (count, text) in ["turn one", "turn two"].into_iter().enumerate() {
        prompt(&host, text);
        seen.reaches(&host, "the reply", |c| {
            c.phase == Phase::Ready
                && said(c).len() == count + 1
                && c.checkpoints.len() == count + 1
        });
    }
    (host, seen)
}

fn rewind(host: &Host, seen: &Seen, prompt: &str) {
    let entries = &seen.conversation(1).unwrap().entries;
    let at = entries
        .iter()
        .position(|e| matches!(e, Entry::Prompt(text) if text == prompt))
        .unwrap();
    agent(host, AgentCommand::Rewind { tab: 1, at });
}

fn check_rewind(profile: Agent) {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = two_turns(&sandbox, profile);
    rewind(&host, &seen, "turn two");
    seen.reaches(&host, "the second turn gone", |c| {
        c.phase == Phase::Ready && said(c) == ["done: turn one"] && c.checkpoints.len() == 1
    });
    prompt(&host, "turn three");
    seen.reaches(&host, "a turn after going back", |c| {
        c.phase == Phase::Ready && said(c) == ["done: turn one", "done: turn three"]
    });
    let log = sandbox.acp_log();
    match profile {
        Agent::Codex => assert!(
            log.iter()
                .any(|l| l["method"] == "thread/revert" && l["params"]["beforeTurnId"].is_string()),
            "{log:?}"
        ),
        Agent::Pi => assert!(
            log.iter()
                .any(|l| l["type"] == "fork" && l["entryId"] == "e-two"),
            "{log:?}"
        ),
        _ => {
            let again = log.iter().rfind(|l| l["argv"].is_array()).unwrap();
            let argv = again["argv"].to_string();
            assert!(
                argv.contains(r#""--resume","s-fake""#)
                    && argv.contains(r#""--resume-session-at","u-one""#),
                "{argv}"
            );
        }
    }
}

#[test]
fn integrated_rewind_codex() {
    check_rewind(Agent::Codex);
}

#[test]
fn integrated_rewind_pi() {
    check_rewind(Agent::Pi);
}

#[test]
fn integrated_rewind_claude() {
    check_rewind(Agent::ClaudeCode);
}

#[test]
fn integrated_rewind_claude_to_the_first_prompt_starts_afresh() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = two_turns(&sandbox, Agent::ClaudeCode);
    rewind(&host, &seen, "turn one");
    seen.reaches(&host, "nothing left", |c| {
        c.phase == Phase::Ready && c.entries.is_empty() && c.session.is_none()
    });
    let log = sandbox.acp_log();
    let again = log.iter().rfind(|l| l["argv"].is_array()).unwrap();
    assert!(!again["argv"].to_string().contains("--resume"), "{again}");
}

#[test]
fn an_integrated_rewind_that_fails_is_told_and_changes_nothing() {
    for profile in [Agent::Codex, Agent::Pi, Agent::ClaudeCode] {
        let sandbox = Sandbox::new().with_fake_acp();
        fs::write(sandbox.root.path().join("bin/refuse"), "").unwrap();
        let (host, mut seen) = two_turns(&sandbox, profile);
        rewind(&host, &seen, "turn two");
        seen.reaches(&host, "why it could not", |c| {
            c.phase == Phase::Ready
                && c.entries.iter().any(
                    |e| matches!(e, Entry::Notice(why) if why.starts_with("Could not go back")),
                )
        });
        let kept = seen.conversation(1).unwrap();
        assert_eq!(
            said(kept),
            ["done: turn one", "done: turn two"],
            "{profile:?}"
        );
        assert_eq!(kept.checkpoints.len(), 2);
        prompt(&host, "turn three");
        seen.reaches(&host, "the chat going on", |c| {
            c.phase == Phase::Ready && said(c).last() == Some(&"done: turn three")
        });
    }
}

#[test]
fn the_prompt_after_a_failed_claude_rewind_can_be_gone_back_to() {
    let sandbox = Sandbox::new().with_fake_acp();
    fs::write(sandbox.root.path().join("bin/refuse"), "").unwrap();
    let work = fs::canonicalize(sandbox.work()).unwrap();
    let project: String = work
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let kept = sandbox.root.path().join("h/.claude/projects").join(project);
    fs::create_dir_all(&kept).unwrap();
    // What Claude Code keeps of the two turns.
    fs::write(
        kept.join("s-fake.jsonl"),
        concat!(
            r#"{"type":"user","uuid":"p","message":{"content":"turn one"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-one","parentUuid":"p","message":{"id":"m","content":[{"type":"text","text":"done: turn one"}]}}"#,
            "\n",
            r#"{"type":"user","uuid":"q","parentUuid":"u-one","message":{"content":"turn two"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-two","parentUuid":"q","message":{"id":"n","content":[{"type":"text","text":"done: turn two"}]}}"#,
        ),
    )
    .unwrap();
    let (host, mut seen) = two_turns(&sandbox, Agent::ClaudeCode);
    rewind(&host, &seen, "turn two");
    seen.reaches(&host, "why it could not", |c| {
        c.phase == Phase::Ready && c.entries.iter().any(|e| matches!(e, Entry::Notice(_)))
    });
    prompt(&host, "turn three");
    seen.reaches(&host, "the reply", |c| {
        c.phase == Phase::Ready && said(c).last() == Some(&"done: turn three")
    });
    let checkpoints = &seen.conversation(1).unwrap().checkpoints;
    assert_eq!(checkpoints.len(), 3, "{checkpoints:?}");
    assert_eq!(checkpoints[2].1, "u-two");
}

#[test]
fn an_acp_chat_offers_nothing_to_go_back_to() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "one");
    seen.reaches(&host, "the reply", |c| {
        c.phase == Phase::Ready && said(c) == ["done: one"]
    });
    assert!(seen.conversation(1).unwrap().checkpoints.is_empty());
}

#[test]
fn an_integrated_rewind_never_answered_ends_the_agent_instead_of_hanging() {
    let mut sandbox = Sandbox::new().with_fake_acp();
    sandbox
        .env
        .insert("PR00FVIEW_REWIND_WAIT_MS".into(), "500".into());
    fs::write(sandbox.root.path().join("bin/mute"), "").unwrap();
    let (host, mut seen) = two_turns(&sandbox, Agent::Codex);
    rewind(&host, &seen, "turn two");
    seen.reaches(&host, "the agent given up", |c| c.phase == Phase::Over);
    // What it may or may not remember is left as shown, with nobody to ask.
    let shown = seen.conversation(1).unwrap();
    assert_eq!(said(shown), ["done: turn one", "done: turn two"]);
}

#[test]
fn a_claude_restart_right_after_a_rewind_still_forgets_what_was_rewound() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = two_turns(&sandbox, Agent::ClaudeCode);
    rewind(&host, &seen, "turn two");
    seen.reaches(&host, "the second turn gone", |c| {
        c.phase == Phase::Ready && c.checkpoints.len() == 1
    });
    agent(
        &host,
        AgentCommand::Restart {
            tab: 1,
            options: pr00fview_core::domain::session::Options::default(),
            resume: Some("s-fake".into()),
        },
    );
    prompt(&host, "turn three");
    seen.reaches(&host, "the reply", |c| {
        c.phase == Phase::Ready && said(c).last() == Some(&"done: turn three")
    });
    let log = sandbox.acp_log();
    let started: Vec<_> = log.iter().filter(|l| l["argv"].is_array()).collect();
    assert_eq!(started.len(), 3, "{started:?}");
    let argv = started[2]["argv"].to_string();
    assert!(argv.contains(r#""--resume-session-at","u-one""#), "{argv}");
}

#[test]
fn a_resumed_claude_chat_can_go_back_to_what_it_said_before() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = fs::canonicalize(sandbox.work()).unwrap();
    let project: String = work
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let kept = sandbox.root.path().join("h/.claude/projects").join(project);
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        kept.join("abc.jsonl"),
        concat!(
            r#"{"type":"user","uuid":"p","message":{"content":"old"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-old","parentUuid":"p","message":{"id":"m","content":[{"type":"text","text":"done: old"}]}}"#,
        ),
    )
    .unwrap();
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
            resume: Some(Resume {
                session: "abc".into(),
                worker: false,
            }),
            profile: None,
        },
    );
    let mut seen = Seen::default();
    seen.reaches(&host, "the history", |c| c.phase == Phase::Ready);
    // The first prompt of the transcript starts afresh.
    assert_eq!(
        seen.conversation(1).unwrap().checkpoints,
        [(0, String::new())]
    );
    prompt(&host, "turn one");
    seen.reaches(&host, "a checkpoint for the new prompt", |c| {
        c.phase == Phase::Ready && c.checkpoints.len() == 2
    });
    assert_eq!(seen.conversation(1).unwrap().checkpoints[1].1, "u-old");
}

#[test]
fn allow_all_that_was_turned_off_stays_off_after_a_restart() {
    let sandbox = Sandbox::new().with_fake_acp();
    let heard = |s: &Seen| {
        s.updates.iter().rev().find_map(|u| match u {
            Update::Yolo(on) => Some(*on),
            _ => None,
        })
    };
    {
        let (host, mut seen) = started(&sandbox);
        host.send(Command::Commands(CommandAction::Yolo(true)));
        seen.until(&host, "allow all", |s| heard(s) == Some(true));
        host.send(Command::Commands(CommandAction::Yolo(false)));
        seen.until(&host, "allow all off", |s| heard(s) == Some(false));
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the level", |s| heard(s).is_some());
    assert_eq!(heard(&seen), Some(false));
}

#[test]
fn a_claude_rewind_outlives_the_service_until_the_next_prompt() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = fs::canonicalize(sandbox.work()).unwrap();
    let project: String = work
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let kept = sandbox.root.path().join("h/.claude/projects").join(project);
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        kept.join("abc.jsonl"),
        concat!(
            r#"{"type":"user","uuid":"p","message":{"content":"old"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-old","parentUuid":"p","message":{"id":"m","content":[{"type":"text","text":"done: old"}]}}"#,
            "\n",
            r#"{"type":"user","uuid":"q","parentUuid":"u-old","message":{"content":"new"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-new","parentUuid":"q","message":{"id":"n","content":[{"type":"text","text":"done: new"}]}}"#,
        ),
    )
    .unwrap();
    let resume = |host: &Host| {
        host.send(Command::Show(Some(1)));
        agent(
            host,
            AgentCommand::StartProfile {
                tab: 1,
                cwd: sandbox.work(),
                agent: Agent::ClaudeCode,
                first: None,
                tuning: Default::default(),
                resume: Some(Resume {
                    session: "abc".into(),
                    worker: false,
                }),
                profile: None,
            },
        );
    };
    {
        let (_, host) = sandbox.window("c");
        resume(&host);
        let mut seen = Seen::default();
        seen.reaches(&host, "both turns", |c| {
            c.phase == Phase::Ready && c.checkpoints.len() == 2
        });
        rewind(&host, &seen, "new");
        seen.reaches(&host, "the second turn gone", |c| {
            c.phase == Phase::Ready && c.checkpoints.len() == 1
        });
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    resume(&host);
    let mut seen = Seen::default();
    seen.reaches(&host, "the history", |c| c.phase == Phase::Ready);
    assert_eq!(said(seen.conversation(1).unwrap()), ["done: old"]);
    let log = sandbox.acp_log();
    let argv = log.iter().rfind(|l| l["argv"].is_array()).unwrap()["argv"].to_string();
    assert!(argv.contains(r#""--resume-session-at","u-old""#), "{argv}");
}
