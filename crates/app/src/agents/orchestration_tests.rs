#[cfg(unix)]
use super::workers::recovery;
use super::*;
use verify_core::terminal::agents::Worker;

// Shell functions stand in for Git and Pr00fview and print each word it is given.
#[cfg(unix)]
#[test]
fn the_recovery_command_gives_the_shell_each_name_as_one_word() {
    let folder = "/w/it's a; $(false) folder";
    let branch = "a&b$HOME'c";
    let script = format!(
        "git() {{ printf '%s\\n' \"$@\"; }}\npr00fview() {{ shift; git \"$@\"; }}\n{}",
        recovery(folder, branch)
    );
    let out = std::process::Command::new("sh")
        .args(["-c", &script])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("worktree\nremove\n{folder}\nbranch\n-d\n{branch}\n")
    );
}

#[test]
fn a_worker_is_told_to_report_however_it_ends() {
    let told = brief("Do it.", "feat/x", None);
    assert!(told.contains("Always finish by reporting, also when you failed"));
    assert!(told.contains("pr00fview --agents report"));
    assert!(told.contains("pr00fview --agents command set"));
    assert!(told.contains("Before adding a task, read the list"));
    assert!(told.contains("pr00fview --agents task add"));
    assert!(told.contains("shows them in Commands"));
    assert!(told.contains("--allow-args"));
    assert!(told.contains("--wait -- <args...>"));
    assert!(told.contains("heavy or over about 30 s go through the command queue"));
    assert!(told.contains("command run <label> --wait"));
    assert!(told.contains("--kind build|run|lint|check|test"));
}

#[test]
fn what_wait_says_of_a_worker_without_a_report_claims_nothing() {
    let told = tidings(&News {
        reports: vec![],
        silent: vec!["/w/a".into()],
        workers: vec![],
        closable: 0,
        overdue: vec![],
    });
    assert_eq!(
        told,
        "The worker in /w/a finished without a report: nothing says how it went.\n\n\
             No worker is open.\n"
    );
}

#[test]
fn what_wait_prints_marks_a_report_as_a_claim_and_names_each_state() {
    let worker = |folder: &str, state| Worker {
        folder: folder.into(),
        tab: Some(2),
        state,
        fresh: true,
        since: Duration::ZERO,
    };
    let told = tidings(&News {
        reports: vec![("/w/a".into(), "done".into())],
        silent: vec![],
        workers: vec![
            worker("/w/a", WorkerState::Running(Some(Activity::AwaitingReply))),
            worker("/w/b", WorkerState::Gone),
            worker("/w/c", WorkerState::Left),
        ],
        closable: 0,
        overdue: vec![],
    });
    assert_eq!(
        told,
        "Report of the worker in /w/a (its claim, not proof: check it):\ndone\n\n\
             - /w/a: waiting for the user: ask them to answer in its terminal\n\
             - /w/b: its terminal ended\n\
             - /w/c: its agent left, its shell is still open\n"
    );
    assert_eq!(tidings(&News::default()), "No worker is open.\n");
    assert_eq!(
        tidings(&News {
            closable: 2,
            ..News::default()
        }),
        "No worker is open.\nWorkers that can be closed: 2. Run pr00fview --agents close \
             once you have what you need from them.\n"
    );
    assert_eq!(
        farewell(&Closed {
            folders: vec!["/w/a".into()],
            unread: 1,
        }),
        "Closed the worker in /w/a.\nWorktrees and branches are kept, with their \
             commits.\nUnread reports are kept: run pr00fview --agents wait to read them.\n"
    );
}
