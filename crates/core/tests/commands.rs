//! The command queue: nothing runs unapproved, and a limit only warns.
use pr00fview_core::domain::commands::{Declaration, Kind, Limit, Outcome, Place, Queue, Rejected};
use std::{path::Path, time::Duration};

/// Absolute on the system the tests run on: a declaration takes no other folder.
const W: &str = if cfg!(windows) { r"C:\w" } else { "/w" };
const X: &str = if cfg!(windows) { r"C:\x" } else { "/x" };

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A queue with `label` declared in `/w` and approved.
fn approved(queue: &mut Queue, label: &str, command: &str) -> u64 {
    let folder = Path::new(W);
    let id = queue.declare(folder, label, command, false).unwrap();
    assert!(queue.approve(folder, label, command, false, Kind::of(label)));
    id
}

#[test]
fn a_command_runs_only_once_the_user_approved_that_text_in_that_folder() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = queue.declare(w, "test", "make test", false).unwrap();
    assert_eq!(queue.request(w, "test", None), Err(Rejected::Unapproved));
    // What was shown is no longer what is declared, or it is another folder.
    assert!(!queue.approve(w, "test", "make tests", false, Kind::Test));
    assert!(!queue.approve(w, "test", "make test", true, Kind::Test));
    assert!(!queue.approve(Path::new(X), "test", "make test", false, Kind::Test));
    assert!(queue.approve(w, "test", "make test", false, Kind::Test));
    assert_eq!(
        queue.request(Path::new(X), "test", None),
        Err(Rejected::Unknown)
    );
    assert_eq!(queue.request(w, "test", None), Ok(id));
}

#[test]
fn a_changed_declaration_is_approved_again_and_loses_its_times_and_queued_run() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = approved(&mut queue, "test", "make test");
    queue.request(w, "test", None).unwrap();
    queue.start();
    queue.finish(id, Outcome::Passed(secs(100)));
    // The same again changes nothing.
    queue.declare(w, "test", "make test", false).unwrap();
    assert!(queue.declarations()[0].approved);
    queue.request(w, "test", None).unwrap();
    for (command, overrides) in [("make all", false), ("make all", true)] {
        assert_eq!(queue.declare(w, "test", command, overrides), Ok(id));
        let now = &queue.declarations()[0];
        assert!(!now.approved && now.longest.is_none() && now.last.is_none());
        assert_eq!(queue.run(id), None);
        queue.approve(w, "test", command, overrides, Kind::Test);
    }
}

#[test]
fn what_hides_or_splits_a_line_is_not_declared() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let long = "x".repeat(301);
    for command in ["", "  ", "a\nrm b", "a\u{1b}[2K", "a \u{202e}b", &long] {
        let declared = queue.declare(w, "test", command, false);
        assert_eq!(declared, Err(Rejected::Invalid), "{command:?}");
    }
    let label = "y".repeat(41);
    assert_eq!(
        queue.declare(w, &label, "ls", false),
        Err(Rejected::Invalid)
    );
    assert_eq!(
        queue.declare(Path::new("w"), "test", "ls", false),
        Err(Rejected::Invalid)
    );
    for n in 0..64 {
        queue.declare(w, &format!("c{n}"), "ls", false).unwrap();
    }
    assert_eq!(queue.declare(w, "more", "ls", false), Err(Rejected::Full));
}

#[test]
fn the_built_in_labels_are_told_apart_from_the_others() {
    let kinds = ["Build", "run", "LINT", "check", "test", "deploy"].map(Kind::of);
    use Kind::*;
    assert_eq!(kinds, [Build, Run, Lint, Check, Test, Custom]);
}

#[test]
fn commands_wait_their_turn_except_run_and_one_is_not_queued_twice() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let build = approved(&mut queue, "build", "b");
    let test = approved(&mut queue, "test", "t");
    let run = approved(&mut queue, "run", "r");
    queue.request(w, "build", None).unwrap();
    assert_eq!(queue.request(w, "Build", None), Err(Rejected::Busy));
    queue.request(w, "test", None).unwrap();
    queue.request(w, "run", None).unwrap();
    assert_eq!(queue.start(), [build, run]);
    assert!(queue.start().is_empty());
    assert!(!queue.run(test).unwrap().running);
    queue.finish(build, Outcome::Failed(Some(2), secs(3)));
    assert_eq!(queue.start(), [test]);
    // A queued one is just dropped; a running one is for the caller to end.
    queue.finish(test, Outcome::Stopped(secs(1)));
    queue.request(w, "build", None).unwrap();
    queue.request(w, "test", None).unwrap();
    queue.start();
    assert!(!queue.cancel(test));
    assert_eq!(queue.run(test), None);
    assert!(queue.cancel(build));
}

#[test]
fn the_limit_is_the_longest_passing_run_and_a_margin_with_a_floor() {
    let limit = Limit::default();
    assert_eq!((limit.margin, limit.floor), (20, secs(30)));
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = approved(&mut queue, "test", "t");
    let ran = |queue: &mut Queue, outcome| {
        queue.request(w, "test", None).unwrap();
        queue.start();
        queue.finish(id, outcome);
    };
    // With no passing run to measure by, ten minutes, or the floor when it is longer.
    assert_eq!(queue.limit(id, limit), Some(secs(600)));
    ran(&mut queue, Outcome::Failed(Some(1), secs(500)));
    assert_eq!(queue.limit(id, limit), Some(secs(600)));
    let long = Limit {
        margin: 20,
        floor: secs(900),
    };
    assert_eq!(queue.limit(id, long), Some(secs(900)));
    ran(&mut queue, Outcome::Passed(secs(10)));
    assert_eq!(queue.limit(id, limit), Some(secs(30)));
    ran(&mut queue, Outcome::Passed(secs(100)));
    ran(&mut queue, Outcome::Passed(secs(50)));
    assert_eq!(queue.limit(id, limit), Some(secs(120)));
    let wider = Limit {
        margin: 50,
        floor: secs(200),
    };
    assert_eq!(queue.limit(id, wider), Some(secs(200)));

    // Told once per run, and it stays running.
    queue.request(w, "test", None).unwrap();
    queue.start();
    assert!(!queue.overdue(id, secs(120), limit));
    assert!(queue.overdue(id, secs(121), limit));
    assert!(!queue.overdue(id, secs(500), limit));
    assert!(queue.run(id).unwrap().running && queue.run(id).unwrap().overdue);
}

#[test]
fn a_run_command_has_no_limit() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = approved(&mut queue, "run", "r");
    queue.request(w, "run", None).unwrap();
    queue.start();
    queue.finish(id, Outcome::Passed(secs(100)));
    assert_eq!(queue.limit(id, Limit::default()), None);
}

#[test]
fn the_limit_is_stored_as_written_and_nonsense_keeps_the_default() {
    let limit = Limit {
        margin: 40,
        floor: secs(90),
    };
    assert_eq!(Limit::from_stored(&limit.stored()), limit);
    assert_eq!(Limit::from_stored("margin=x\nfloor=\n"), Limit::default());
    let huge = Limit::from_stored("margin=999999\nfloor=999999");
    assert_eq!((huge.margin, huge.floor), (1000, secs(3600)));
}

#[test]
fn a_run_of_the_old_text_measures_nothing_for_the_new_one_even_once_approved() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = approved(&mut queue, "test", "make test");
    queue.request(w, "test", None).unwrap();
    queue.start();
    queue.declare(w, "test", "make all", false).unwrap();
    assert!(queue.approve(w, "test", "make all", false, Kind::Test));
    queue.finish(id, Outcome::Passed(secs(100)));
    let now = queue.declaration(id).unwrap();
    assert_eq!((now.longest, now.last), (None, None));
}

/// Format and default-ignorable characters: none of them can be seen in the list.
const UNSEEN: [char; 21] = [
    '\u{ad}',
    '\u{34f}',
    '\u{600}',
    '\u{61c}',
    '\u{115f}',
    '\u{1160}',
    '\u{17b4}',
    '\u{180e}',
    '\u{200b}',
    '\u{2066}',
    '\u{206a}',
    '\u{3164}',
    '\u{fe0f}',
    '\u{feff}',
    '\u{ffa0}',
    '\u{fff9}',
    '\u{1d173}',
    '\u{e0000}',
    '\u{e0041}',
    '\u{e007f}',
    '\u{e0fff}',
];

#[test]
fn text_that_cannot_be_seen_is_not_declared() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    for unseen in UNSEEN {
        let text = format!("ls{unseen}x");
        let folder = format!("/{text}");
        for (folder, label, command) in [
            (w, "test", text.as_str()),
            (w, text.as_str(), "ls"),
            (Path::new(&folder), "test", "ls"),
        ] {
            let declared = queue.declare(folder, label, command, false);
            assert_eq!(declared, Err(Rejected::Invalid), "{unseen:?}");
        }
    }
    assert!(queue.declarations().is_empty());
}

#[test]
fn a_stored_line_passes_the_same_check_as_a_declared_one() {
    let mut queue = Queue::default();
    let id = approved(&mut queue, "test", "make test");
    let good = queue.declaration(id).unwrap().clone();
    let bad = |change: fn(&mut Declaration)| {
        let mut declared = good.clone();
        change(&mut declared);
        declared
    };
    let stored = Queue::stored(vec![
        bad(|d| d.command = "make\u{e0041}".into()),
        bad(|d| d.label = "te\u{ad}st".into()),
        bad(|d| d.folder = "/w\u{3164}".into()),
        bad(|d| d.folder = "w".into()),
        good.clone(),
    ]);
    assert_eq!(stored.declarations(), [good]);
}

#[test]
fn a_running_line_and_its_limit_stay_with_the_run_while_the_new_one_waits() {
    let limit = Limit::default();
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = approved(&mut queue, "test", "sleep 5");
    queue.request(w, "test", None).unwrap();
    queue.start();
    queue.finish(id, Outcome::Passed(secs(100)));
    queue.request(w, "test", None).unwrap();
    queue.start();
    assert_eq!(queue.replaced(id), None);
    queue.declare(w, "test", "echo NEW", true).unwrap();
    queue.declare(w, "test", "echo NEWER", true).unwrap();
    let runs = queue.replaced(id).unwrap();
    assert_eq!((runs.command.as_str(), runs.overrides), ("sleep 5", false));
    assert!(runs.approved);
    let next = queue.declaration(id).unwrap();
    assert_eq!(next.command, "echo NEWER");
    assert!(!next.approved);
    assert_eq!(queue.limit(id, limit), Some(secs(120)));
    assert!(queue.overdue(id, secs(121), limit));
    queue.finish(id, Outcome::Passed(secs(200)));
    assert_eq!(queue.replaced(id), None);
    // The new line never passed: what the old one measured says nothing about it.
    assert_eq!(queue.limit(id, limit), Some(secs(600)));
}

/// A file edited by hand must not make one line run under another's approval.
#[test]
fn a_stored_list_keeps_one_declaration_per_number_and_label_and_no_more_than_allowed() {
    let stored = |id, label: &str, command: &str, approved| Declaration {
        allow_args: false,
        args: vec![],
        id,
        folder: W.into(),
        label: label.into(),
        command: command.into(),
        overrides: false,
        kind: Kind::of(label),
        approved,
        longest: None,
        last: None,
    };
    let mut all = vec![
        stored(1, "Test", "first", false),
        stored(1, "lint", "same number", true),
        stored(2, "test", "same label", true),
    ];
    all.extend((3..80).map(|n| stored(n, &format!("c{n}"), "ls", false)));
    let mut queue = Queue::stored(all);
    let kept = queue.declarations();
    assert_eq!(kept.len(), 64);
    assert_eq!(
        (kept[0].label.as_str(), kept[0].command.as_str()),
        ("test", "first")
    );
    assert_eq!(kept[1].id, 3);
    assert_eq!(
        queue.request(Path::new(W), "test", None),
        Err(Rejected::Unapproved)
    );
}

fn place() -> Place {
    Place {
        repository: "/repo/.git".into(),
        within: "".into(),
    }
}

/// A queue with `make test` approved in `/w`, for the repository too.
fn granted(queue: &mut Queue) -> u64 {
    let id = approved(queue, "test", "make test");
    queue.grant(id, &place());
    id
}

#[test]
fn a_yes_covers_the_same_line_in_the_same_place_of_a_repository_only() {
    let mut queue = Queue::default();
    let x = Path::new(X);
    granted(&mut queue);
    let elsewhere = Place {
        within: "sub".into(),
        ..place()
    };
    assert!(!queue.cover(x, "test", &elsewhere));
    assert!(!queue.cover(x, "lint", &place()));
    assert_eq!(queue.request(x, "test", None), Err(Rejected::Unknown));
    // Never declared there: the approved line is taken along.
    assert!(queue.cover(x, "Test", &place()));
    let id = queue.request(x, "test", None).unwrap();
    assert_eq!(queue.declaration(id).unwrap().command, "make test");

    // A changed line or choice of button is asked again, and takes nothing from the others.
    let y = Path::new(if cfg!(windows) { r"C:\y" } else { "/y" });
    for (command, overrides) in [("make all", false), ("make test", true)] {
        queue.declare(y, "test", command, overrides).unwrap();
        assert!(!queue.cover(y, "test", &place()));
        assert_eq!(queue.request(y, "test", None), Err(Rejected::Unapproved));
    }
    queue.declare(y, "test", "make test", false).unwrap();
    assert!(queue.cover(y, "test", &place()));
}

#[test]
fn a_folder_inherits_only_what_it_has_not_declared_and_could_run() {
    let mut queue = Queue::default();
    let (w, x) = (Path::new(W), Path::new(X));
    for (label, command, allow_args) in
        [("test", "./flint test", true), ("lint", "make lint", false)]
    {
        let id = queue
            .declare_mode(w, label, command, false, Kind::of(label), allow_args)
            .unwrap();
        assert!(queue.approve_mode(w, label, command, false, Kind::of(label), allow_args));
        queue.grant(id, &place());
    }
    let labels = |queue: &Queue, folder: &Path, place: &Place| -> Vec<String> {
        let found = queue.inherited(folder, place);
        assert!(found.iter().all(|d| d.approved && d.id == 0));
        found.into_iter().map(|d| d.label).collect()
    };
    assert_eq!(labels(&queue, x, &place()), ["test", "lint"]);
    assert!(labels(&queue, w, &place()).is_empty());
    let elsewhere = Place {
        within: "sub".into(),
        ..place()
    };
    assert!(labels(&queue, x, &elsewhere).is_empty());
    // Its own declaration wins, and its own Flint base is what runs that program there.
    queue
        .declare_mode(x, "tests", "./flint test", false, Kind::Test, true)
        .unwrap();
    queue.declare(x, "lint", "make other", false).unwrap();
    assert!(labels(&queue, x, &place()).is_empty());
}

#[test]
fn removing_a_command_takes_the_yes_of_its_repository_back() {
    let mut queue = Queue::default();
    let id = granted(&mut queue);
    assert!(queue.remove(id));
    queue.revoke(&place(), "test", "make test", false);
    assert!(!queue.cover(Path::new(X), "test", &place()));
    assert!(queue.grants().is_empty());
}

#[test]
fn yolo_runs_what_was_not_approved_only_while_it_is_on() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let build = queue.declare(w, "build", "b", false).unwrap();
    let test = queue.declare(w, "test", "t", false).unwrap();
    assert!(!queue.yolo());
    queue.set_yolo(true);
    queue.request(w, "build", None).unwrap();
    queue.request(w, "test", None).unwrap();
    assert_eq!(queue.start(), [build]);
    queue.set_yolo(false);
    // What waited is dropped, what runs goes on and is measured, and nothing was approved.
    assert_eq!(queue.run(test), None);
    queue.finish(build, Outcome::Passed(secs(3)));
    let ran = queue.declaration(build).unwrap();
    assert_eq!(ran.last, Some(Outcome::Passed(secs(3))));
    assert!(!ran.approved);
    assert_eq!(queue.request(w, "build", None), Err(Rejected::Unapproved));
}

#[test]
fn a_full_list_forgets_only_what_was_never_approved_in_gone_folders() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let granted_here = granted(&mut queue);
    // Approved where no repository was told: the same line granted by an unrelated one
    // looks like its own.
    let elsewhere = queue
        .declare(Path::new(X), "test", "make test", false)
        .unwrap();
    queue.approve(Path::new(X), "test", "make test", false, Kind::of("test"));
    let unapproved = queue.declare(w, "lint", "never approved", false).unwrap();
    for n in 0..61 {
        queue
            .declare(Path::new(X), &format!("c{n}"), "ls", false)
            .unwrap();
    }
    queue.make_room(|_| false);
    assert!(queue.declaration(unapproved).is_some());
    queue.make_room(|_| true);
    assert!(queue.declaration(granted_here).is_some());
    assert!(queue.declaration(elsewhere).is_some());
    assert_eq!(queue.declaration(unapproved), None);
    assert_eq!(queue.declarations().len(), 2);
    assert!(queue.declare(w, "new", "ls", false).is_ok());
}

#[test]
fn a_removed_folder_loses_its_commands_and_no_others_or_the_repository_yes() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = granted(&mut queue);
    let under = queue.declare(&w.join("sub"), "lint", "l", false).unwrap();
    let elsewhere = queue.declare(Path::new(X), "lint", "l", false).unwrap();
    let beside = Path::new(W).with_file_name("w-beside");
    let beside = queue.declare(&beside, "lint", "l", false).unwrap();
    assert_eq!(queue.forget_under(w), (vec![id, under], 0));
    assert!(queue.declaration(elsewhere).is_some());
    assert!(queue.declaration(beside).is_some());
    assert!(queue.cover(Path::new(X), "test", &place()));
}

#[test]
fn a_queued_or_running_command_of_a_removed_folder_is_kept_and_counted() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let running = approved(&mut queue, "build", "b");
    let waiting = approved(&mut queue, "test", "t");
    let idle = approved(&mut queue, "lint", "l");
    queue.request(w, "build", None).unwrap();
    queue.start();
    queue.request(w, "test", None).unwrap();
    assert_eq!(queue.forget_under(w), (vec![idle], 2));
    assert!(queue.run(running).is_some() && queue.run(waiting).is_some());
    assert!(queue.declaration(running).is_some() && queue.declaration(waiting).is_some());
}

#[test]
fn a_folder_that_is_not_absolute_forgets_nothing() {
    let mut queue = Queue::default();
    let id = queue.declare(Path::new(W), "lint", "l", false).unwrap();
    for folder in ["", "w", "."] {
        assert_eq!(queue.forget_under(Path::new(folder)), (vec![], 0));
    }
    assert!(queue.declaration(id).is_some());
}

#[test]
fn a_gone_folder_loses_only_what_was_never_approved() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let granted_here = granted(&mut queue);
    let unapproved = queue.declare(w, "lint", "l", false).unwrap();
    let only_here = approved(&mut queue, "build", "b");
    let elsewhere = queue.declare(Path::new(X), "lint", "l", false).unwrap();
    // The repository of a gone folder cannot be told: the same line granted by an
    // unrelated one looks like its own, so no approved declaration is forgotten.
    assert_eq!(queue.forget_gone(|folder| folder == w), vec![unapproved]);
    assert!(queue.declaration(granted_here).is_some());
    assert!(queue.declaration(only_here).is_some());
    assert!(queue.declaration(elsewhere).is_some());
}

#[test]
fn a_category_is_independent_of_the_label_and_several_commands_share_one() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    queue
        .declare_as(w, "unit", "make unit", false, Kind::Test)
        .unwrap();
    queue
        .declare_as(w, "e2e", "make e2e", false, Kind::Test)
        .unwrap();
    // Without one, the label says it.
    queue.declare(w, "Build", "make", false).unwrap();
    queue.declare(w, "deploy", "make deploy", false).unwrap();
    let kinds: Vec<_> = queue.declarations().iter().map(|d| d.kind).collect();
    assert_eq!(kinds, [Kind::Test, Kind::Test, Kind::Build, Kind::Custom]);
}

#[test]
fn a_changed_category_is_approved_again_and_a_grant_keeps_it() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = queue
        .declare_as(w, "dev", "make dev", false, Kind::Run)
        .unwrap();
    assert!(!queue.approve(w, "dev", "make dev", false, Kind::Custom));
    assert!(queue.approve(w, "dev", "make dev", false, Kind::Run));
    let place = Place {
        repository: W.into(),
        within: "".into(),
    };
    queue.grant(id, &place);
    queue
        .declare_as(w, "dev", "make dev", false, Kind::Build)
        .unwrap();
    assert!(!queue.declarations()[0].approved);
    // The yes was to another category.
    assert!(!queue.cover(w, "dev", &place));
    // Another worktree gets it with the category it was given.
    assert!(queue.cover(Path::new(X), "dev", &place));
    assert_eq!(queue.declarations()[1].kind, Kind::Run);
}

#[test]
fn the_category_decides_who_waits_and_who_has_a_limit() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let build = approved(&mut queue, "build", "b");
    let dev = queue.declare_as(w, "dev", "d", false, Kind::Run).unwrap();
    assert!(queue.approve(w, "dev", "d", false, Kind::Run));
    queue.request(w, "build", None).unwrap();
    queue.request(w, "dev", None).unwrap();
    assert_eq!(queue.start(), [build, dev]);
    assert_eq!(queue.limit(dev, Limit::default()), None);
}

#[test]
fn what_the_user_writes_needs_no_further_approval() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = queue.add(w, "docs", "make docs", Kind::Build).unwrap();
    let added = &queue.declarations()[0];
    assert!(added.approved && added.kind == Kind::Build && !added.overrides);
    assert_eq!(queue.request(w, "docs", None), Ok(id));
    assert_eq!(
        queue.add(w, "docs", "a\nb", Kind::Build),
        Err(Rejected::Invalid)
    );
}

#[test]
fn debug_is_a_category_of_its_own() {
    assert_eq!(Kind::of("Debug"), Kind::Debug);
    assert_eq!(Kind::Debug.name(), "debug");
}

#[test]
fn install_is_a_category_of_its_own() {
    assert_eq!(Kind::of("Install"), Kind::Install);
    assert_eq!(Kind::Install.name(), "install");
}

#[test]
fn reusable_commands_require_their_own_approval_and_keep_the_last_arguments() {
    let mut queue = Queue::default();
    let w = Path::new(W);
    let id = approved(&mut queue, "test", "make test");
    queue.grant(id, &place());
    queue
        .declare_mode(w, "test", "make test", false, Kind::Test, true)
        .unwrap();
    assert!(!queue.cover(w, "test", &place()));
    assert!(!queue.approve(w, "test", "make test", false, Kind::Test));
    assert_eq!(queue.request(w, "test", None), Err(Rejected::Unapproved));
    assert!(queue.approve_mode(w, "test", "make test", false, Kind::Test, true));
    queue.grant(id, &place());
    assert!(queue.cover(Path::new(X), "test", &place()));
    assert!(queue.declarations()[1].allow_args);
    let args = vec!["a b".into(), "".into()];
    queue
        .request_args(w, "test", None, Some("make test"), args.clone())
        .unwrap();
    queue.start();
    queue.finish(id, Outcome::Passed(secs(2)));
    queue.request(w, "test", None).unwrap();
    assert!(queue.run(id).unwrap().args.is_empty());
    queue.cancel(id);
    assert_eq!(queue.declaration(id).unwrap().args, args);
    assert_eq!(
        queue.request_args(w, "test", None, Some("changed"), args.clone()),
        Err(Rejected::Invalid)
    );
    queue.declare(w, "test", "make test", false).unwrap();
    assert!(!queue.cover(w, "test", &place()));
    queue.set_yolo(true);
    assert_eq!(
        queue.request_args(w, "test", None, None, args),
        Err(Rejected::Invalid)
    );
}

#[test]
fn reusable_bases_are_simple_and_arguments_are_literal_and_bounded() {
    use pr00fview_core::domain::commands::{accepts_args, valid_args};
    assert!(accepts_args("./flint test --locked -p verify-core"));
    for bad in [
        "",
        "echo; true",
        "x | y",
        "a $HOME",
        "x 'y'",
        "x *.rs",
        "A=b cmd",
        "a\nb",
    ] {
        assert!(!accepts_args(bad), "{bad}");
    }
    assert!(valid_args(&["".into(), "  ".into(), "$(echo hi)".into()]));
    assert!(valid_args(&["é".repeat(1024)]));
    assert!(!valid_args(&["a".repeat(1024), "b".into()]));
    assert!(!valid_args(&vec![String::new(); 129]));
    assert!(!valid_args(&["\u{202e}".into()]));
}

#[test]
fn reusable_flint_bases_reject_variants_only_in_their_folder() {
    let w = Path::new(W);
    for action in ["test", "build", "check", "clippy", "lint"] {
        let mut queue = Queue::default();
        let base = format!("./flint {action}");
        let declare = |q: &mut Queue| q.declare_mode(w, "base", &base, false, Kind::Test, true);
        let id = declare(&mut queue).unwrap();
        assert_eq!(declare(&mut queue), Ok(id));
        let variant = format!("{base} --locked -p core");
        assert_eq!(
            queue.declare(w, "other", &base, false),
            Err(Rejected::Reuse(id))
        );
        assert_eq!(
            queue.declare(w, "other", &variant, false),
            Err(Rejected::Reuse(id))
        );
        assert_eq!(
            queue.declare(w, "base", &variant, false),
            Err(Rejected::Reuse(id))
        );
        assert_eq!(queue.declarations().len(), 1);
        assert_eq!(queue.declaration(id).unwrap().command, base);
        queue
            .declare(Path::new(X), "other", &variant, false)
            .unwrap();
        for line in [
            "./flint run",
            "/other/flint test",
            "make test",
            "./flint test && echo ok",
        ] {
            queue.declare(w, "other", line, false).unwrap();
        }
    }
}

#[test]
fn command_once_requires_a_fresh_yes_and_shares_the_queue() {
    use pr00fview_core::domain::commands::Asker;
    let mut queue = Queue::default();
    let folder = Path::new(W);
    let by = Asker {
        list: "window".into(),
        tab: 1,
    };
    let once = |q: &mut Queue, line| q.request_once(folder, line, by.clone());
    assert_eq!(once(&mut queue, "echo\nhidden"), Err(Rejected::Invalid));
    let id = once(&mut queue, "echo ok").unwrap();
    assert!(queue.declarations().is_empty());
    assert!(!queue.approve_once(id, folder, "echo other"));
    assert!(!queue.approve_once(id, Path::new(X), "echo ok"));
    assert!(queue.start().is_empty());
    let saved = approved(&mut queue, "test", "echo ok");
    queue.request(folder, "test", None).unwrap();
    assert_eq!(queue.start(), [saved]);
    assert!(queue.approve_once(id, folder, "echo ok"));
    assert!(queue.start().is_empty());
    queue.finish(saved, Outcome::Passed(secs(1)));
    assert_eq!(queue.start(), [id]);
    queue.finish(id, Outcome::Failed(Some(7), secs(1)));
    assert!(queue.one_offs().is_empty());
    assert_eq!(queue.declarations().len(), 1);
    let next = once(&mut queue, "echo ok").unwrap();
    assert_ne!(id, next);
    assert!(!queue.approve_once(id, folder, "echo ok"));
    assert!(queue.start().is_empty());
    assert!(!queue.cancel(next));
    assert!(queue.one_offs().is_empty());
    queue.set_yolo(true);
    let allowed = once(&mut queue, "echo ok").unwrap();
    assert_eq!(queue.start(), [allowed]);
    queue.set_yolo(false);
    assert!(queue.cancel(allowed));
}
