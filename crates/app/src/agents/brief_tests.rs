use super::*;
use pr00fview_core::{domain::commands::Declaration, ports::terminal::Progress};

#[test]
fn a_worker_gets_the_users_instructions_after_the_built_in_ones() {
    let plain = brief("Add x", "feat/x", None);
    assert!(!plain.contains("From the user"));
    assert_eq!(
        brief("Add x", "feat/x", Some("Skip reviews.")),
        format!("{plain}\n## From the user, for every worker\n\nSkip reviews.\n")
    );
}

#[test]
fn an_orchestrator_gets_the_users_instructions_once() {
    let told = for_orchestrator(false, 0, Some("Ask first.")).unwrap();
    assert_eq!(told, "## From the user, for the orchestrator\n\nAsk first.");
    // Planning carried them, or an earlier spawn printed them.
    assert_eq!(for_orchestrator(true, 0, Some("Ask first.")), None);
    assert_eq!(for_orchestrator(false, 1, Some("Ask first.")), None);
    assert_eq!(for_orchestrator(false, 0, None), None);
}

fn entry(approved: bool, run: Option<Progress>) -> CommandEntry {
    CommandEntry {
        declaration: Declaration {
            allow_args: false,
            args: vec![],
            id: 3,
            folder: "/w/a".into(),
            label: "test".into(),
            command: "make test".into(),
            overrides: true,
            kind: Kind::Test,
            approved,
            longest: Some(Duration::from_secs(180)),
            last: Some(Outcome::Failed(Some(2), Duration::from_secs(12))),
        },
        run,
        log: Some("/s/3.log".into()),
        tabs: None,
    }
}

#[test]
fn command_list_defaults_to_one_line_and_all_keeps_details() {
    let mut reusable = entry(false, None);
    reusable.declaration.allow_args = true;
    reusable.declaration.args = vec!["unit".into()];
    let folder = reusable.declaration.folder.clone();
    assert_eq!(
        listing_of(vec![reusable.clone()], Some(&folder)),
        "3. test [test --allow-args, needs approval, failed (exit 2)] make test\n"
    );
    let all = listing_of(vec![reusable], None);
    assert!(all.contains("last arguments: [\"unit\"]") && all.contains("3.log"));
}

#[test]
fn compact_commands_hide_fixed_and_per_run_arguments() {
    let mut item = entry(true, None);
    item.declaration.command = "./flint test --locked -p private".into();
    item.declaration.allow_args = true;
    item.declaration.args = vec!["filter".into()];
    let entries = [item];
    let full = listing(&entries);
    assert!(full.contains("./flint test --locked -p private"));
    assert!(full.contains(r#"last arguments: ["filter"]"#));
    let compact = compact_listing(&entries);
    assert!(compact.contains("--allow-args"));
    assert!(compact.ends_with("] ./flint test\n"), "{compact}");
    assert!(!compact.contains("filter"));
}

#[test]
fn a_command_is_listed_with_its_state_its_times_and_its_log() {
    assert_eq!(listing(&[]), "No command is declared.\n");
    let mut inherited = entry(true, None);
    inherited.declaration.id = 0;
    let full = listing(std::slice::from_ref(&inherited));
    assert!(full.starts_with("- "), "{full}");
    assert!(full.contains("; inherited from the repository"), "{full}");
    let compact = compact_listing(&[inherited]);
    assert!(compact.starts_with("- "), "{compact}");
    assert!(compact.contains("approved, inherited, "), "{compact}");
    assert_eq!(
        listing(&[entry(false, None)]),
        "3. test in /w/a: make test\n   waits for the user to approve it in Pr00fview; \
             its button replaces the extension's\n   last run failed (exit 2) after 12 s; \
             longest passing run 3 min\n   output: /s/3.log\n"
    );
    let run = Progress {
        running: true,
        elapsed: Duration::from_secs(250),
        cpu: Some(Duration::from_secs(12)),
        overdue: true,
    };
    assert!(
        listing(&[entry(true, Some(run))])
            .contains("   running for 4 min, CPU 12 s, past its limit: judge whether it is hung\n")
    );
    let queued = Progress {
        running: false,
        ..run
    };
    assert!(listing(&[entry(true, Some(queued))]).contains("   queued\n"));
    let compact = compact_listing(&[entry(true, Some(run)), entry(true, Some(queued))]);
    assert!(compact.contains("approved, running 4 min overdue"));
    assert!(compact.contains("approved, queued"));
    let told = tidings(&News {
        overdue: vec![entry(true, Some(run))],
        ..News::default()
    });
    assert!(
        told.contains("Passed its limit and still running"),
        "{told}"
    );
    assert!(told.contains("--agents command stop 3"), "{told}");
    let mut other = entry(true, None);
    other.declaration.label = "unit".into();
    assert!(listing(&[other]).contains("; listed under test\n"));
}
