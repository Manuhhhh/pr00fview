use super::*;
use verify_core::terminal::agents::{Commands, Process, Worker, WorkerStatus};

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn worker(folder: &str, state: WorkerState, commands: Commands) -> WorkerStatus {
    WorkerStatus {
        folder: folder.into(),
        tab: Some(2),
        state,
        since: Some(secs(1500)),
        quiet: Some(secs(200)),
        commands,
    }
}

#[test]
fn status_shows_facts_and_points_out_a_long_command_with_little_cpu() {
    let process = |depth, command: &str, elapsed, cpu| Process {
        depth,
        command: command.into(),
        elapsed: secs(elapsed),
        cpu: secs(cpu),
    };
    let working = WorkerState::Running(Some(Activity::Working));
    let text = report_status(&[
        worker(
            "/w/a",
            working,
            Commands::Running {
                list: vec![
                    process(0, "cargo test", 1440, 300),
                    process(1, "target/deps/it", 1440, 12),
                    process(0, "sleep 1", 40, 0),
                ],
                helpers: 2,
                more: 0,
            },
        ),
        worker(
            "/w/b",
            working,
            Commands::Running {
                list: vec![],
                helpers: 0,
                more: 0,
            },
        ),
        worker("/w/c", working, Commands::Unavailable),
        worker("/w/d", WorkerState::Left, Commands::NoAgent),
    ]);
    assert_eq!(
        text,
        "- /w/a: working for 25 min; its terminal printed nothing for 3 min\n\
             \x20   cargo test (running 24 min, CPU 5 min)\n\
             \x20     target/deps/it (running 24 min, CPU 12 s): possibly stuck, long with little CPU\n\
             \x20   sleep 1 (running 40 s, CPU 0 s)\n\
             \x20   not listed: 2 processes that started with the agent, such as MCP servers\n\
             - /w/b: working for 25 min; its terminal printed nothing for 3 min\n\
             \x20   no command is running below its agent\n\
             - /w/c: working for 25 min; its terminal printed nothing for 3 min\n\
             \x20   the commands it runs cannot be read on this system\n\
             - /w/d: its agent left, its shell is still open; its terminal printed nothing for 3 min\n\
             These are facts, not a verdict: a command may wait on purpose. Nothing was stopped.\n"
    );
    assert_eq!(report_status(&[]), "No worker is open.\n");
}

#[test]
fn a_list_that_was_cut_says_how_many_are_missing() {
    let text = |more| {
        report_status(&[worker(
            "/w/a",
            WorkerState::Running(None),
            Commands::Running {
                list: vec![],
                helpers: 0,
                more,
            },
        )])
    };
    assert!(text(3).contains("    and 3 more processes, not listed\n"));
    assert!(!text(0).contains("more processes"));
    assert!(!text(3).contains("no command is running"));
}

#[test]
fn wait_points_to_status_once_a_worker_has_worked_very_long() {
    let told = |since, activity| {
        tidings(&News {
            workers: vec![Worker {
                folder: "/w/a".into(),
                tab: Some(2),
                state: WorkerState::Running(Some(activity)),
                fresh: false,
                since: secs(since),
            }],
            ..News::default()
        })
    };
    assert_eq!(told(60, Activity::Working), "- /w/a: working\n");
    assert_eq!(told(3600, Activity::Done), "- /w/a: finished its turn\n");
    assert_eq!(
        told(1320, Activity::Working),
        "- /w/a: working for 22 min; see what it runs with pr00fview --agents status\n"
    );
}
