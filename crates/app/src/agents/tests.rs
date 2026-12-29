use super::*;
use pr00fview_core::{
    domain::agent::{Agent, Presence},
    ports::git::{Entry, Group},
};
use verify_core::terminal::agents::Peer;

#[test]
fn command_reuse_hint_is_shown_without_a_connection_error() {
    let hint =
        "Flint command already declared. Use pr00fview --agents command run suite --wait -- <args>";
    let invalid = Error::Io(io::Error::new(io::ErrorKind::InvalidInput, hint));
    assert_eq!(explain(&invalid), hint);

    let offline = Error::Io(io::Error::new(io::ErrorKind::ConnectionRefused, "offline"));
    assert_eq!(
        explain(&offline),
        "cannot reach the terminal service: offline"
    );
}

fn peer(tab: u64, folder: &str, activity: Option<Activity>) -> Peer {
    Peer {
        tab,
        presence: Presence {
            agent: Agent::Codex,
            activity,
        },
        folder: Some(folder.into()),
    }
}

#[test]
fn finished_batches_and_a_long_list_are_left_out_unless_asked_for() {
    let mut list = TaskList::default();
    list.add("old", Some("done"), None);
    list.finish(1);
    for _ in 0..=MAX_TASKS {
        list.add("new", Some("open"), None);
    }
    let shown = |view| task_lines(&list, &HashMap::new(), &view);
    let open = shown(TaskView::Open);
    assert!(!open.contains("old"), "{open}");
    assert!(open.contains("1 more tasks are not shown"), "{open}");
    assert!(
        open.contains("Finished batches not shown: 1, with 1 tasks."),
        "{open}"
    );
    assert!(shown(TaskView::All).contains("- 1 [done] old"));
    let one = shown(TaskView::Batch("done".into()));
    assert!(one.contains("old") && !one.contains("new"), "{one}");
    assert_eq!(
        shown(TaskView::Batch("none".into())),
        "No batch of that name.\n"
    );
    let mut list = TaskList::default();
    list.add("finished", Some("open"), None);
    list.finish(1);
    list.add("new (after 1)", Some("open"), None);
    let open = task_lines(&list, &HashMap::new(), &TaskView::Open);
    assert!(open.contains("Batch open (1 of 2 done)") && !open.contains("[done]"));
    assert!(open.contains("- 2 [pending] new (after 1)"));
    let all = task_lines(&list, &HashMap::new(), &TaskView::All);
    assert!(all.contains("[done] finished"));
    let pending = task_lines(&list, &HashMap::new(), &TaskView::Pending);
    assert!(
        !pending.contains("[done]") && !pending.contains("old"),
        "{pending}"
    );
    assert!(pending.contains("- 2 [pending] new"), "{pending}");
}

#[test]
fn each_agent_is_listed_with_its_state_and_the_changes_of_its_folder() {
    let entry = |group, path: &str, status| Entry {
        group,
        path: path.into(),
        old_path: None,
        status,
        lines: None,
    };
    let found = Agents {
        you: 1,
        others: vec![
            peer(2, "/w/api", Some(Activity::Working)),
            peer(3, "/tmp", None),
            peer(4, "/broken", Some(Activity::Done)),
        ],
    };
    let text = describe(&found, |folder| match folder.to_str() {
        Some("/w/api") => Ok(Status {
            branch: Some("develop".into()),
            entries: vec![
                entry(Group::Staged, "b.rs", 'M'),
                entry(Group::Unstaged, "b.rs", 'M'),
                entry(Group::Untracked, "a.rs", '?'),
            ],
            ..Status::default()
        }),
        Some("/tmp") => Err(io::ErrorKind::Unsupported.into()),
        _ => Err(io::Error::other("no access")),
    });
    assert_eq!(
        text,
        "You are in terminal 1.\n\
             Changes are those of each agent's folder: Git does not tell who made them, and \
             agents in one folder share them.\n\
             \nTerminal 2: Codex, working\n\
             \x20 folder: /w/api\n  branch: develop\n  uncommitted changes: 2\n\
             \x20   ? a.rs\n    M b.rs\n\
             \nTerminal 3: Codex, status not reported\n\
             \x20 folder: /tmp\n  not a Git repository\n\
             \nTerminal 4: Codex, done\n\
             \x20 folder: /broken\n  changes unknown: no access\n"
    );
}

#[test]
fn alone_it_says_so() {
    let found = Agents {
        you: 1,
        others: vec![],
    };
    let text = describe(&found, |_| unreachable!());
    assert_eq!(text, "You are in terminal 1.\nNo other agent is running.\n");
}
