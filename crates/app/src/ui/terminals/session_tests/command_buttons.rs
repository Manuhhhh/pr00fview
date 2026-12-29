//! Commands added, hidden, pinned and approved.

use super::*;

#[test]
fn a_command_written_in_the_view_is_sent_approved_with_its_category() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        v.terminals.command_form = Some(Kind::Build);
        // Both are needed.
        v.terminals
            .command_name
            .update(cx, |input, cx| input.reset("docs", cx));
        assert!(!v.add_written_command(cx));
        v.terminals
            .command_line
            .update(cx, |input, cx| input.reset(" make docs ", cx));
        host.asked();
        assert!(v.add_written_command(cx));
        assert_eq!(v.terminals.command_form, None);
        assert_eq!(
            host.asked(),
            [Command::Commands(CommandAction::Add {
                folder: "terminals".into(),
                label: "docs".into(),
                command: "make docs".into(),
                kind: Kind::Build,
            })]
        );
    });
}

#[test]
fn a_hidden_extension_command_is_remembered_for_its_project() {
    with_view(|v, cx| {
        let key = "rust-tests\t\tcargo test";
        let root = v.root.clone().unwrap();
        v.toggle_command(key, cx);
        assert!(settings::command_hidden(&root, key));
        assert!(!settings::command_hidden(Path::new("/other"), key));
        v.toggle_command(key, cx);
        assert!(!settings::command_hidden(&root, key));
    });
}

#[test]
fn a_pinned_command_is_remembered_for_its_project_and_apart_from_hidden_ones() {
    with_view(|v, cx| {
        let key = "rust-tests\t\tcargo test";
        let root = v.root.clone().unwrap();
        v.toggle_command_pin(key, cx);
        assert!(settings::command_pinned(&root, key));
        assert!(!settings::command_pinned(Path::new("/other"), key));
        assert!(!settings::command_hidden(&root, key));
        v.toggle_command_pin(key, cx);
        assert!(!settings::command_pinned(&root, key));
    });
}

#[test]
fn a_declared_command_takes_its_button_only_once_the_user_approved_what_is_shown() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let mut entry = CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: Vec::new(),
                id: 1,
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: true,
                kind: Kind::Test,
                approved: false,
                longest: None,
                last: None,
            },
            run: None,
            log: None,
            tabs: None,
        };
        let told = |v: &mut ReviewView, entry: &CommandEntry, cx: &mut Context<ReviewView>| {
            host.answer([Update::Commands(vec![entry.clone()], Limit::default())]);
            v.poll_terminals(cx);
        };
        told(v, &entry, cx);
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        // Yolo takes it as approved, while the service says it is on.
        host.answer([Update::Yolo(true)]);
        v.poll_terminals(cx);
        assert_eq!(v.declared_for(Kind::Test), [&entry]);
        host.answer([Update::Yolo(false)]);
        v.poll_terminals(cx);
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        v.approve_command(&entry.declaration, cx);
        assert_eq!(
            host.asked(),
            [Command::Commands(CommandAction::Approve {
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: true,
                kind: Kind::Test,
            })]
        );
        entry.declaration.approved = true;
        told(v, &entry, cx);
        assert_eq!(v.declared_for(Kind::Test), [&entry]);
        assert_eq!(v.declared_for(Kind::Build), [] as [&CommandEntry; 0]);
        // Another folder's command is not this project's button.
        entry.declaration.folder = "/elsewhere".into();
        told(v, &entry, cx);
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        entry.declaration.folder = "terminals".into();
        told(v, &entry, cx);
        crate::ui::ai::set_stored("commands=off");
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        crate::ui::ai::set_stored("agents=off");
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        crate::ui::ai::set_stored("");
    });
}
