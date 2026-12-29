//! Integrated agents and their chats.

use super::*;

#[test]
fn a_resumed_chat_tells_its_history_and_says_when_the_transcript_is_gone() {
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
        r#"{"type":"user","message":{"role":"user","content":"before the reboot"}}"#,
    )
    .unwrap();
    for (tab, id) in [(1, "abc"), (2, "gone")] {
        let (_, host) = sandbox.window(id);
        host.send(Command::Show(Some(tab)));
        agent(
            &host,
            AgentCommand::StartProfile {
                tab,
                cwd: work.clone(),
                agent: Agent::ClaudeCode,
                first: None,
                tuning: Default::default(),
                resume: Some(Resume {
                    session: id.into(),
                    worker: false,
                }),
                profile: None,
            },
        );
        let mut seen = Seen::default();
        seen.until(&host, "the resumed chat", |s| {
            s.conversation(tab)
                .is_some_and(|c| c.phase == Phase::Ready && !c.entries.is_empty())
        });
        let entries = &seen.conversation(tab).unwrap().entries;
        match id {
            "abc" => assert_eq!(entries[0], Entry::Prompt("before the reboot".into())),
            _ => assert!(matches!(&entries[0], Entry::Notice(why) if why.contains("transcript"))),
        }
        assert!(
            seen.updates
                .iter()
                .any(|u| matches!(u, Update::Resumable(t, Some(s)) if *t == tab && s == id))
        );
        let log = sandbox.acp_log();
        let started = log
            .iter()
            .rev()
            .find(|entry| entry["program"] == "claude")
            .unwrap();
        let argv = started["argv"].as_array().unwrap();
        let at = argv.iter().position(|a| a == "--resume").unwrap();
        assert_eq!(argv[at + 1], id);
        agent(&host, AgentCommand::Cancel { tab });
    }
}

#[test]
fn a_restored_worker_does_not_get_what_was_allowed_every_chat() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    let restored = |tab, worker| AgentCommand::StartProfile {
        tab,
        cwd: sandbox.work(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: Some(Resume {
            session: "abc".into(),
            worker,
        }),
        profile: None,
    };
    let mode_of = |s: &Seen, tab| {
        let ready = s.conversation(tab).filter(|c| c.phase == Phase::Ready)?;
        Some(ready.options.mode.clone())
    };
    host.send(Command::Show(Some(1)));
    agent(&host, restored(1, false));
    seen.until(&host, "the chat", |s| mode_of(s, 1).is_some());
    host.send(Command::Commands(CommandAction::AcceptEdits(true)));
    let edits = Some(Some("acceptEdits".to_owned()));
    seen.until(&host, "edits accepted", |s| mode_of(s, 1) == edits);
    for (tab, worker, mode) in [(2, true, Some(None)), (3, false, edits)] {
        host.send(Command::Show(Some(tab)));
        agent(&host, restored(tab, worker));
        seen.until(&host, "the restored chat", |s| mode_of(s, tab) == mode);
    }
    host.send(Command::Show(Some(2)));
    worker_follows_yolo(&host, &mut seen);
}
