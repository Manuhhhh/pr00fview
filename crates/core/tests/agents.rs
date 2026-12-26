//! Coding agents in terminals: who is in the foreground, what it reported and which tab
//! matters most. The process facts are samples of our own.

use pr00fview_core::domain::agent::{
    Activity, Agent, AiFeature, Chime, Experience, Presence, ProcessFacts, Records, Report,
    ReportState, Role, chime, most_urgent, possibly_stuck, recognize, working,
};
use std::path::{Path, PathBuf};

fn facts(comm: &str, argv: &[&str], exe: Option<&str>) -> ProcessFacts {
    ProcessFacts {
        comm: comm.into(),
        argv: argv.iter().map(|a| a.to_string()).collect(),
        exe: exe.map(PathBuf::from),
    }
}

#[test]
fn a_command_line_of_windows_names_the_same_agents() {
    let who =
        |line: &str, exe: &str| recognize(&ProcessFacts::of_windows(line, Some(Path::new(exe))));
    let node = r"C:\Program Files\nodejs\node.exe";
    let npm = r"C:\Users\A B\AppData\Roaming\npm";
    for (line, exe, agent) in [
        (
            r#""C:\Users\A B\.local\bin\claude.exe" --resume"#.into(),
            "",
            Some(Agent::ClaudeCode),
        ),
        ("CODEX.EXE".into(), "", Some(Agent::Codex)),
        (
            "renamed".into(),
            r"C:\tools\opencode.exe",
            Some(Agent::OpenCode),
        ),
        (
            format!(r#""{node}"  "{npm}\\node_modules\@openai\codex\bin\codex.js" exec "a b""#),
            node,
            Some(Agent::Codex),
        ),
        (
            format!(r#"C:\WINDOWS\system32\cmd.exe /d /s /c ""{npm}\pi.cmd" one two""#),
            r"C:\WINDOWS\system32\cmd.exe",
            Some(Agent::Pi),
        ),
        ("cmd /c agy.cmd".into(), "", Some(Agent::Antigravity)),
        (
            r#"powershell.exe -NoProfile -File "C:\a b\claude.ps1" -x"#.into(),
            "",
            Some(Agent::ClaudeCode),
        ),
        // Arguments, folders and shells by themselves are nobody.
        ("cmd.exe".into(), r"C:\WINDOWS\system32\cmd.exe", None),
        ("cmd /c echo codex".into(), "", None),
        ("pwsh -NoExit -Command claude".into(), "", None),
        (
            r#"notepad.exe "claude""#.into(),
            r"C:\claude\notepad.exe",
            None,
        ),
        (format!(r#""{node}" -e codex"#), node, None),
        (String::new(), "", None),
    ] {
        assert_eq!(who(&line, exe), agent, "{line}");
    }
    // A quote inside an argument does not end it.
    let facts = ProcessFacts::of_windows(r#"node "say \"hi you\"" "" last"#, None);
    assert_eq!(facts.argv, ["node", "say \"hi you\"", "", "last"]);
}

#[test]
fn each_profile_is_recognized_by_its_program() {
    for (sample, agent) in [
        // Codex denies `exe`.
        (
            facts(
                "codex",
                &["/usr/lib/openai-codex/bin/codex", "-c", "x"],
                None,
            ),
            Agent::Codex,
        ),
        (
            facts("claude", &["claude"], Some("/usr/lib/claude-code/claude")),
            Agent::ClaudeCode,
        ),
        // A versioned install names the file after the version.
        (
            facts(
                "2.1.9",
                &["claude"],
                Some("/home/u/.local/share/claude/versions/2.1.9"),
            ),
            Agent::ClaudeCode,
        ),
        (
            facts("opencode", &["/usr/lib/opencode/opencode"], None),
            Agent::OpenCode,
        ),
        (facts("agy", &["agy", "--resume"], None), Agent::Antigravity),
        (
            facts("pi", &["/usr/lib/pi-coding-agent/pi"], None),
            Agent::Pi,
        ),
        // A runtime that retitled itself.
        (
            facts("MainThread", &["pi"], Some("/usr/bin/node")),
            Agent::Pi,
        ),
    ] {
        assert_eq!(recognize(&sample), Some(agent), "{sample:?}");
    }
}

#[test]
fn an_interpreter_counts_only_by_its_script_entry_point() {
    let node = |argv: &[&str]| recognize(&facts("node", argv, Some("/usr/bin/node")));
    for (argv, agent) in [
        (&["node", "/usr/local/bin/codex"][..], Agent::Codex),
        (
            &["node", "/n/lib/node_modules/@openai/codex/bin/codex.js"][..],
            Agent::Codex,
        ),
        (
            &[
                "node",
                "--no-warnings",
                "--require",
                "/x/hook.js",
                "/n/node_modules/@anthropic-ai/claude-code/cli.js",
            ][..],
            Agent::ClaudeCode,
        ),
        (
            &["/usr/bin/node", "/n/node_modules/opencode-ai/bin/opencode"][..],
            Agent::OpenCode,
        ),
        (
            &[
                "node",
                "/n/node_modules/@mariozechner/pi-coding-agent/dist/cli.js",
            ][..],
            Agent::Pi,
        ),
        (&["bun", "run", "/home/u/.bun/bin/pi"][..], Agent::Pi),
        (&["/bin/sh", "/usr/bin/codex"][..], Agent::Codex),
    ] {
        assert_eq!(node(argv), Some(agent), "{argv:?}");
    }
}

#[test]
fn look_alike_names_and_loose_arguments_are_not_an_agent() {
    for sample in [
        facts("codex-helper", &["codex-helper"], None),
        facts("claudette", &["/usr/bin/claudette"], None),
        facts("pip", &["pip", "install", "pi"], None),
        facts("vim", &["vim", "codex"], Some("/usr/bin/vim")),
        facts("cat", &["cat", "/w/opencode/notes"], None),
        facts("bash", &["-bash"], Some("/usr/bin/bash")),
        facts("sh", &["sh", "-c", "sleep 9", "claude"], None),
        facts("sh", &["sh", "/w/claude/run.sh"], None),
        facts("node", &["node", "server.js", "codex"], None),
        facts("node", &["node", "-e", "codex"], None),
        facts("node", &["node", "--eval", "0", "/usr/bin/pi"], None),
        facts("node", &["node", "--require", "codex", "app.js"], None),
        facts("node", &["node", "/w/pi-coding-agent/dist/cli.js"], None),
        facts("node", &["node"], None),
        facts("", &[], None),
    ] {
        assert_eq!(recognize(&sample), None, "{sample:?}");
    }
}

fn report(id: &str, state: Option<ReportState>) -> Report {
    Report {
        id: id.into(),
        state,
    }
}

#[test]
fn only_explicit_reports_become_an_activity() {
    let mut records = Records::default();
    assert_eq!(records.activity(), None);
    for (state, activity) in [
        (ReportState::Working, Some(Activity::Working)),
        (ReportState::Blocked, Some(Activity::AwaitingReply)),
        (ReportState::Done, Some(Activity::Done)),
        (ReportState::Error, Some(Activity::Error)),
        (ReportState::Idle, None),
    ] {
        records.apply(report("", Some(state)));
        assert_eq!(records.activity(), activity, "{state:?}");
    }
}

#[test]
fn a_blocked_child_asks_for_attention_and_clearing_removes_its_tree() {
    let mut records = Records::default();
    records.apply(report("", Some(ReportState::Working)));
    records.apply(report("job/ask", Some(ReportState::Blocked)));
    records.apply(report("jobs", Some(ReportState::Done)));
    assert_eq!(records.activity(), Some(Activity::AwaitingReply));
    records.apply(report("job", None));
    assert_eq!(records.activity(), Some(Activity::Working));
    records.apply(report("", None));
    assert_eq!(records.activity(), None);
}

#[test]
fn records_are_bounded() {
    let mut records = Records::default();
    records.apply(report("", Some(ReportState::Working)));
    for n in 0..1000 {
        records.apply(report(&format!("c{n}"), Some(ReportState::Idle)));
    }
    assert!(records.len() <= 64);
    assert_eq!(records.activity(), Some(Activity::Working));
}

#[test]
fn the_most_urgent_tab_speaks_for_the_session_and_ties_keep_the_first() {
    let of = |agent, activity| Presence { agent, activity };
    let tabs = [
        of(Agent::Pi, None),
        of(Agent::Codex, Some(Activity::Working)),
        of(Agent::OpenCode, Some(Activity::Done)),
        of(Agent::ClaudeCode, Some(Activity::Error)),
        of(Agent::Antigravity, Some(Activity::AwaitingReply)),
    ];
    for end in 1..=tabs.len() {
        assert_eq!(
            most_urgent(tabs[..end].iter().copied()),
            Some(tabs[end - 1])
        );
    }
    let tie = [of(Agent::Pi, None), of(Agent::Codex, None)];
    assert_eq!(most_urgent(tie), Some(tie[0]));
    assert_eq!(most_urgent([]), None);
    assert!(Activity::AwaitingReply.needs_attention() && Activity::Error.needs_attention());
    assert!(!Activity::Working.needs_attention() && !Activity::Done.needs_attention());
}

#[test]
fn option_values_and_standard_input_are_not_the_entry_point() {
    for argv in [
        &["node", "--title", "pi", "server.js"][..],
        &["node", "--conditions", "codex", "server.js"],
        &["node", "-", "pi"],
        &["sh", "-s", "codex"],
    ] {
        assert_eq!(recognize(&facts("node", argv, None)), None, "{argv:?}");
    }
    let shell = facts("bash", &["bash", "-o", "errexit", "./codex"], None);
    assert_eq!(recognize(&shell), Some(Agent::Codex));
}

#[test]
fn an_agent_chimes_once_when_it_finishes_and_when_it_asks() {
    use Activity::{AwaitingReply, Done, Error, Working};
    let was = |activity| {
        Some(Presence {
            agent: Agent::ClaudeCode,
            activity,
        })
    };
    for (before, after, heard) in [
        (Some(Working), Some(Done), Some(Chime::Finished)),
        (Some(Working), None, Some(Chime::Finished)),
        (Some(AwaitingReply), Some(Done), Some(Chime::Finished)),
        (Some(Working), Some(AwaitingReply), Some(Chime::Question)),
        (None, Some(AwaitingReply), Some(Chime::Question)),
        (Some(Done), Some(Done), None),
        (Some(AwaitingReply), Some(AwaitingReply), None),
        (Some(Done), None, None),
        (Some(Working), Some(Error), None),
        (None, Some(Working), None),
    ] {
        assert_eq!(
            chime(was(before), was(after)),
            heard,
            "{before:?} {after:?}"
        );
    }
    // What a window learns when it connects is old news, and a closed agent says nothing.
    assert_eq!(chime(None, was(Some(Done))), None);
    assert_eq!(chime(was(Some(Working)), None), None);
}

#[test]
fn a_workspace_counts_the_agents_still_working_while_another_state_speaks() {
    let tab = |activity| Presence {
        agent: Agent::ClaudeCode,
        activity,
    };
    let tabs = [
        tab(Some(Activity::Working)),
        tab(Some(Activity::Done)),
        tab(Some(Activity::Working)),
        tab(Some(Activity::AwaitingReply)),
        tab(None),
    ];
    assert_eq!(working(tabs), 2);
    assert_eq!(
        most_urgent(tabs).and_then(|p| p.activity),
        Some(Activity::AwaitingReply)
    );
}

#[test]
fn sounds_are_heard_never_from_unseen_terminals_or_always() {
    use pr00fview_core::domain::agent::Hearing;
    for (stored, seen, unseen) in [
        ("when=never", false, false),
        ("question=/a.wav", false, true),
        ("when=unseen", false, true),
        ("when=always\nquestion=/a.wav", true, true),
        ("when=sometimes", false, true),
    ] {
        let hearing = Hearing::from_stored(stored);
        assert_eq!(hearing.hears(true), seen, "{stored}");
        assert_eq!(hearing.hears(false), unseen, "{stored}");
    }
}

#[test]
fn every_ai_feature_is_on_until_the_user_turns_it_off() {
    for feature in AiFeature::ALL {
        assert!(feature.enabled(""));
        assert!(feature.enabled("other=off\n"));
    }
    let stored = AiFeature::stored(|f| f != AiFeature::Close);
    for feature in AiFeature::ALL {
        assert_eq!(feature.enabled(&stored), feature != AiFeature::Close);
    }
}

#[test]
fn a_sound_chosen_before_there_were_two_roles_is_that_of_both() {
    let file = std::path::absolute("/s/old.oga").unwrap();
    let other = std::path::absolute("/s/new.oga").unwrap();
    let old = format!("finished={}\n", file.display());
    for role in Role::ALL {
        assert_eq!(Chime::Finished.sound(role, &old), Some(file.as_path()));
        assert_eq!(Chime::Question.sound(role, &old), None);
    }
    let both = format!("{old}subagent.finished={}\n", other.display());
    assert_eq!(
        Chime::Finished.sound(Role::Orchestrator, &both),
        Some(file.as_path())
    );
    assert_eq!(
        Chime::Finished.sound(Role::Subagent, &both),
        Some(other.as_path())
    );
    // Silent for subagents alone.
    let quiet = format!("{old}subagent.finished=\n");
    assert_eq!(Chime::Finished.sound(Role::Subagent, &quiet), None);
    assert_eq!(
        Chime::Finished.sound(Role::Orchestrator, &quiet),
        Some(file.as_path())
    );
}

#[test]
fn only_a_long_command_that_used_little_cpu_may_be_stuck() {
    let secs = std::time::Duration::from_secs;
    assert!(possibly_stuck(secs(1440), secs(12)));
    assert!(possibly_stuck(secs(300), secs(0)));
    assert!(!possibly_stuck(secs(299), secs(0)));
    assert!(!possibly_stuck(secs(1440), secs(72)));
}

#[test]
fn switching_agents_off_switches_every_feature_off_and_keeps_each_choice() {
    let stored = AiFeature::stored(|f| !matches!(f, AiFeature::Agents | AiFeature::Close));
    for feature in AiFeature::ALL {
        assert!(!feature.enabled(&stored), "{feature:?}");
        let chosen = !matches!(feature, AiFeature::Agents | AiFeature::Close);
        assert_eq!(feature.chosen(&stored), chosen, "{feature:?}");
    }
}

#[test]
fn each_level_of_ai_is_read_back_from_what_it_sets() {
    for level in Experience::ALL {
        let stored = AiFeature::stored(|_| level.ai());
        assert_eq!(Experience::of(&stored, level.agents_in_front()), level);
        for feature in AiFeature::ALL {
            assert_eq!(feature.enabled(&stored), level != Experience::NoAi);
        }
    }
    assert!(Experience::OnlyAi.agents_in_front());
    // Without a stored choice, the recommended one.
    assert_eq!(Experience::of("", false), Experience::CodeAndAi);
}
