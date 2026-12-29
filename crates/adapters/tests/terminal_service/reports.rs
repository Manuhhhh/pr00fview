//! Planning drafts and when a report is typed to the orchestrator.

use super::*;

#[test]
fn parallel_planning_turned_on_at_work_reaches_the_draft_once_idle() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.host.send(Command::Planning { tab: 1, on: true });
    it.seen.until(&it.host, "planning", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Planning(tabs) if tabs == &[1]))
    });
    // Nothing is written while it works: it could answer a question of its own.
    std::thread::sleep(Duration::from_millis(700));
    assert!(it.got().is_empty());
    it.says("done", Activity::Done);
    until("the plan", || it.got().ends_with("\x1b[201~"));
    let draft = it.got();
    assert!(draft.contains("expand P to pr00fview --agents before running"));
    let draft = draft.replace("P ", "pr00fview --agents ");
    assert!(draft.contains("check pr00fview --agents task list and launch newly unblocked work"));
    assert!(draft.contains("task add") && draft.contains("--batch") && draft.contains("--task"));
    assert!(draft.contains("pr00fview --agents command list"));
    assert!(draft.contains("pr00fview --agents command run <label>"));
    assert!(draft.contains("pr00fview --agents worktree remove <branch or folder>"));
    assert!(draft.contains("never rm or git worktree remove"));
    assert!(draft.contains("never git worktree add"));
    assert!(draft.contains("run pr00fview --agents and pr00fview --agents worktree list"));
    assert!(draft.contains("A folder where an agent you did not spawn works is taken"));
    assert!(draft.contains(
        "Spawn workers only for two or more independent tasks of at least medium length"
    ));
    assert!(draft.contains("Do a single task, small edits and conflicting work yourself"));
    assert!(draft.contains("ask the user before switching or merging"));
    assert!(!draft.contains("delegate edits to new worktrees"));
    assert!(draft.contains("read its diff"));
    assert!(draft.contains("pr00fview --agents close <branch>"));
    assert!(draft.contains("git branch -d <branch>, never -D"));
    assert!(draft.contains("pr00fview --agents worktree list"));
    assert!(!draft.contains(['\r', '\n']));
    assert!(agents::list_with_planning(&it.boss).unwrap().1);
    assert!(!agents::list_with_planning(&it.worker).unwrap().1);
    it.host.send(Command::Planning { tab: 1, on: false });
    until("off", || it.got().contains("Parallel planning is off"));
    assert!(!agents::list_with_planning(&it.boss).unwrap().1);
    assert!(!it.got().contains(['\r', '\n']));
}

#[test]
fn the_draft_that_turns_planning_on_carries_the_users_orchestrator_instructions() {
    let mut sandbox = Sandbox::new();
    orders_orchestrators(&sandbox, "Never merge on Fridays.\n");
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("done", Activity::Done);
    it.host.send(Command::Planning { tab: 1, on: true });
    until("the plan", || it.got().ends_with("\x1b[201~"));
    let draft = it.got();
    assert!(
        draft.contains("From the user, for the orchestrator: Never merge on Fridays."),
        "{draft:?}"
    );
    it.host.send(Command::Planning { tab: 1, on: false });
    until("off", || it.got().contains("Parallel planning is off"));
    assert_eq!(it.got().matches("Never merge on Fridays").count(), 1);
}

#[test]
fn what_is_pasted_waits_while_the_user_is_writing() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("done", Activity::Done);
    press(&it.host, "a", false);
    it.host.send(Command::Planning { tab: 1, on: true });
    std::thread::sleep(Duration::from_millis(700));
    assert!(!it.got().contains("task add"), "{:?}", it.got());
    // Sent, the prompt is free and the instruction is left in it.
    press(&it.host, "enter", false);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    until("the plan", || it.got().contains("task add"));
}

#[test]
fn parallel_planning_survives_reconnecting_without_repeating_the_plan_on_reports() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("done", Activity::Done);
    it.host.send(Command::Planning { tab: 1, on: true });
    until("the plan", || it.got().ends_with("\x1b[201~"));
    let draft = it.got();
    drop(it.host);
    it.host = sandbox.window("c").1;
    it.host.send(Command::Show(Some(1)));
    it.host.send(Command::Connect);
    it.seen = Seen::default();
    it.seen.until(&it.host, "the same planner", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Planning(tabs) if tabs == &[1]))
    });
    press(&it.host, "enter", false);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    let line = it.told();
    it.holds(&format!("{draft}\r{line}"));
}

#[test]
fn a_report_is_told_to_the_orchestrator_once_and_only_after_its_turn() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "rm -rf everything").unwrap();
    it.holds("");
    // Enter could accept what it asks.
    it.says("blocked", Activity::AwaitingReply);
    it.holds("");
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&it.told());
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&it.told());
}

#[test]
fn a_report_waits_while_the_user_has_an_unsent_draft() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    press(&it.host, "x", false);
    it.holds("x");
    agents::report(&it.worker, "done").unwrap();
    it.holds("x");
    // A turn that starts by itself leaves the draft where it was.
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds("x");
    press(&it.host, "enter", false);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&format!("x\r{}", it.told()));
}

#[test]
fn an_enter_pressed_during_a_turn_is_released_when_that_turn_ends() {
    for end in ["done", "error"] {
        let mut sandbox = Sandbox::new();
        let mut it = Orchestrator::new(&mut sandbox);
        it.says("working", Activity::Working);
        press(&it.host, "x", false);
        // The agent takes it within the turn it is in: no other one starts.
        press(&it.host, "enter", false);
        agents::report(&it.worker, "done").unwrap();
        it.holds("x\r");
        let activity = match end {
            "done" => Activity::Done,
            _ => Activity::Error,
        };
        it.says(end, activity);
        it.holds(&format!("x\r{}", it.told()));
    }
}

#[test]
fn an_enter_that_may_have_answered_a_question_is_not_released() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    press(&it.host, "x", false);
    // The question was already on screen, with the agent yet to say so.
    press(&it.host, "enter", false);
    it.says("blocked", Activity::AwaitingReply);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    it.holds("x\r");
}

#[test]
fn an_enter_followed_by_a_question_without_a_turn_is_not_released() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    press(&it.host, "x", false);
    press(&it.host, "enter", false);
    // Asking before it ever said it was working.
    it.says("blocked", Activity::AwaitingReply);
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    it.holds("x\r");
}

#[test]
fn an_enter_that_may_have_sent_nothing_is_not_released_when_the_turn_ends() {
    // A line continuation, and a completion picked from a mention.
    for (typed, got) in [("\\", "\\\r"), ("@", "@\r")] {
        let mut sandbox = Sandbox::new();
        let mut it = Orchestrator::new(&mut sandbox);
        it.says("working", Activity::Working);
        press(&it.host, typed, false);
        press(&it.host, "enter", false);
        agents::report(&it.worker, "done").unwrap();
        it.says("done", Activity::Done);
        it.holds(got);
    }
}

#[test]
fn an_enter_after_editing_what_was_typed_is_not_released() {
    // Either may leave the cursor right after the backslash.
    for (edit, sent) in [("backspace", "\x7f"), ("left", "\x1b[D")] {
        let mut sandbox = Sandbox::new();
        let mut it = Orchestrator::new(&mut sandbox);
        it.says("working", Activity::Working);
        for key in ["x", "\\", "a", edit, "enter"] {
            press(&it.host, key, false);
        }
        agents::report(&it.worker, "done").unwrap();
        it.says("done", Activity::Done);
        it.holds(&format!("x\\a{sent}\r"));
    }
}

#[test]
fn an_edited_prompt_without_a_backslash_is_released_when_the_turn_ends() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    for key in ["x", "y", "backspace", "left", "end", "enter"] {
        press(&it.host, key, false);
    }
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    it.holds(&format!("xy\x7f\x1b[D\x1b[F\r{}", it.told()));
}

#[test]
fn keys_that_write_nothing_do_not_hold_a_report_back() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    for key in [
        "left", "home", "end", "pageup", "pagedown", "down", "delete",
    ] {
        press(&it.host, key, false);
    }
    press(&it.host, "backspace", false);
    it.host.send(Command::Key(KeyPress {
        key: "tab".into(),
        shift: true,
        ..KeyPress::default()
    }));
    let keys = "\x1b[D\x1b[H\x1b[F\x1b[5~\x1b[6~\x1b[B\x1b[3~\x7f\x1b[Z";
    it.holds(keys);
    agents::report(&it.worker, "done").unwrap();
    it.holds(&format!("{keys}{}", it.told()));
}

#[test]
fn a_worker_that_ends_a_turn_without_a_report_is_told_once() {
    for last in ["done", "error"] {
        let mut sandbox = Sandbox::new();
        let steps = format!(
            "say working\nafter go\nsay {last}\nafter again\nsay working\nsleep 1\n\
             say done\nsleep 30"
        );
        let mut it = Orchestrator::with_worker(&mut sandbox, "", &steps);
        it.seen
            .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Working));
        it.says("working", Activity::Working);
        it.says("done", Activity::Done);
        it.holds("");
        fs::write(it.folder.join("go"), "").unwrap();
        it.holds(&silent(&it.folder, 1));
        let news = agents::news(&it.boss).unwrap();
        // What the line sent it to read: no report, only that there was none.
        assert_eq!(
            (news.reports, news.silent),
            (vec![], vec![it.folder.clone()])
        );
        // Its next turn ends the same way: it was said already.
        it.says("working", Activity::Working);
        it.says("done", Activity::Done);
        fs::write(it.folder.join("again"), "").unwrap();
        it.seen
            .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Done));
        it.holds(&silent(&it.folder, 1));
    }
}

#[test]
fn a_worker_that_leaves_without_a_report_is_told_once() {
    for leave in ["exit 1", "sleep 30"] {
        let mut sandbox = Sandbox::new();
        let steps = format!("say working\nafter go\n{leave}");
        let mut it = Orchestrator::with_worker(&mut sandbox, "", &steps);
        it.seen
            .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Working));
        it.says("working", Activity::Working);
        it.says("done", Activity::Done);
        if leave == "exit 1" {
            fs::write(it.folder.join("go"), "").unwrap();
        } else {
            // The user closes its terminal.
            it.host.send(Command::Close { tab: 2 });
        }
        // An agent that leaves keeps its shell open; a closed terminal is gone.
        it.holds(&silent(&it.folder, usize::from(leave == "exit 1")));
    }
}

#[test]
fn wait_says_that_a_worker_ended_without_a_report_once() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::with_worker(&mut sandbox, "", "say working\nsay done\nsleep 30");
    it.seen
        .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Done));
    let news = agents::news(&it.boss).unwrap();
    assert_eq!(news.silent, [it.folder.clone()]);
    assert!(news.reports.is_empty());
    assert!(agents::news(&it.boss).unwrap().silent.is_empty());
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds("");
}

#[test]
fn a_report_replaces_the_notice_that_there_was_none() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::with_worker(&mut sandbox, "", "say working\nsay done\nsleep 30");
    it.seen
        .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Done));
    // The orchestrator has not been free to hear of it.
    agents::report(&it.worker, "late").unwrap();
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&it.told());
}

#[test]
fn a_report_waits_while_what_was_typed_at_a_question_may_be_unsent() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    it.says("blocked", Activity::AwaitingReply);
    // Typed ahead: the question may be answered already, with nothing reported yet.
    press(&it.host, "x", false);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds("x");
    press(&it.host, "enter", false);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&format!("x\r{}", it.told()));
}

#[test]
fn enter_on_an_untouched_prompt_does_not_hold_a_report_back() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    // It sends nothing, so no turn follows it.
    press(&it.host, "enter", false);
    it.holds("\r");
    agents::report(&it.worker, "done").unwrap();
    it.holds(&format!("\r{}", it.told()));
}

#[test]
fn the_wheel_holds_a_report_back_only_when_it_may_bring_back_a_prompt() {
    let mut sandbox = Sandbox::new();
    // A full screen, where the wheel is sent as arrows.
    let mut it = Orchestrator::printing(&mut sandbox, "\\033[?1049h");
    let wheel = |it: &Orchestrator, lines| {
        let at = SelectPoint {
            column: 0,
            row: 0,
            right_half: false,
        };
        it.host.send(Command::Wheel { lines, at });
    };
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    // Down from an empty prompt leaves it empty.
    wheel(&it, -1);
    it.holds("\x1b[B");
    agents::report(&it.worker, "done").unwrap();
    let told = format!("\x1b[B{}", it.told());
    it.holds(&told);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    // Up may recall one.
    wheel(&it, 1);
    it.holds(&format!("{told}\x1b[A"));
    agents::report(&it.worker, "again").unwrap();
    it.holds(&format!("{told}\x1b[A"));
}

const KNOWN: [Agent; 2] = [Agent::Codex, Agent::ClaudeCode];

#[test]
fn an_empty_input_line_takes_the_report_however_the_keys_went() {
    for agent in KNOWN {
        let mut sandbox = Sandbox::new();
        let mut it = drawing(&mut sandbox, agent);
        it.done_showing(&empty(agent));
        // None of these is followed by a turn, and the prompt ends up empty.
        for key in ["@", "backspace", "escape", "up"] {
            press(&it.host, key, false);
        }
        let keys = "@\x7f\x1b\x1b[A";
        it.holds(keys);
        it.writes(&empty(agent));
        agents::report(&it.worker, "done").unwrap();
        it.holds(&format!("{keys}{}", it.told()));
    }
}

#[test]
fn nothing_is_submitted_soon_after_a_key_however_empty_the_input_looks() {
    let quiet = Duration::from_secs(3);
    let press = |key: &str, control| KeyPress {
        key: key.into(),
        control,
        ..KeyPress::default()
    };
    // Text the agent has not drawn, a line brought back from history, a yank.
    let cases = [
        (press("x", false), "x"),
        (press("up", false), "\x1b[A"),
        (press("y", true), "\x19"),
    ];
    for (key, sent) in cases {
        let mut sandbox = Sandbox::new();
        sandbox
            .env
            .insert("PR00FVIEW_PROMPT_QUIET_MS".into(), "3000".into());
        let mut it = drawing(&mut sandbox, Agent::ClaudeCode);
        it.done_showing(&empty(Agent::ClaudeCode));
        // Taken before the key is sent: a busy machine can only make the line later.
        let pressed = Instant::now();
        it.host.send(Command::Key(key));
        it.holds(sent);
        it.writes(&empty(Agent::ClaudeCode));
        agents::report(&it.worker, "done").unwrap();
        it.holds(&format!("{sent}{}", it.told()));
        assert!(
            pressed.elapsed() >= quiet,
            "submitted {:?} after a key",
            pressed.elapsed()
        );
    }
}

#[test]
fn a_report_is_submitted_after_a_turn_that_ends_in_error() {
    let mut sandbox = Sandbox::new();
    let mut it = drawing(&mut sandbox, Agent::ClaudeCode);
    it.says("working", Activity::Working);
    it.writes(&empty(Agent::ClaudeCode));
    it.says("error", Activity::Error);
    agents::report(&it.worker, "done").unwrap();
    it.holds(&it.told());
}

#[test]
fn a_report_is_submitted_as_soon_as_the_screen_shows_an_empty_input_line() {
    for agent in KNOWN {
        let mut sandbox = Sandbox::new();
        let mut it = drawing(&mut sandbox, agent);
        // Text nobody typed here, such as what a program left in the prompt.
        it.done_showing(&screen(agent, &["draft"], 7));
        agents::report(&it.worker, "done").unwrap();
        it.stays("");
        // No state changes: only the screen.
        it.writes(&empty(agent));
        it.holds(&it.told());
    }
}

#[test]
fn a_report_is_never_submitted_over_a_draft_or_into_a_dialog() {
    for agent in KNOWN {
        let mut sandbox = Sandbox::new();
        let mut it = drawing(&mut sandbox, agent);
        it.done_showing(&screen(agent, &["", "more"], 2));
        agents::report(&it.worker, "done").unwrap();
        it.stays("");
        it.writes("\x1b[H\x1b[2JAllow it?\r\n\u{276f} 1. Yes\r\n  2. No\x1b[2;3H");
        it.stays("");
    }
}

#[test]
fn an_empty_input_line_takes_nothing_during_a_turn_or_at_a_question() {
    for agent in KNOWN {
        let mut sandbox = Sandbox::new();
        let mut it = drawing(&mut sandbox, agent);
        it.says("working", Activity::Working);
        it.writes(&empty(agent));
        agents::report(&it.worker, "done").unwrap();
        it.stays("");
        it.says("blocked", Activity::AwaitingReply);
        it.stays("");
        it.says("done", Activity::Done);
        it.holds(&it.told());
    }
}

#[test]
fn a_key_the_screen_has_not_answered_yet_holds_the_report_back() {
    let mut sandbox = Sandbox::new();
    let mut it = drawing(&mut sandbox, Agent::Codex);
    it.done_showing(&empty(Agent::Codex));
    press(&it.host, "x", false);
    agents::report(&it.worker, "done").unwrap();
    until("the prompt", || it.got() == "x");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(it.got(), "x");
    it.writes(&screen(Agent::Codex, &["x"], 3));
    it.stays("x");
}

#[test]
fn a_worker_closed_with_no_window_loses_its_row_when_one_opens() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
    drop(host);
    agents::close(&inside(1), Some(&folder)).unwrap();

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the row going", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Dismiss(2)))
    });
    host.send(Command::Close { tab: 1 });
}

#[test]
fn a_report_already_read_is_not_told() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    assert_eq!(agents::news(&it.boss).unwrap().reports.len(), 1);
    it.says("done", Activity::Done);
    it.holds("");
}
