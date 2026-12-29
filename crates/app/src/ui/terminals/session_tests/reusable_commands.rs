//! Reusable commands and their marks.

use super::*;

#[test]
fn reusable_commands_require_explicit_opt_in_and_a_simple_base() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        v.terminals.command_form = Some(Kind::Test);
        v.terminals.allow_args = true;
        v.terminals
            .command_name
            .update(cx, |input, cx| input.reset("test", cx));
        v.terminals
            .command_line
            .update(cx, |input, cx| input.reset("make test | cat", cx));
        assert!(!v.add_written_command(cx));
        v.terminals
            .command_line
            .update(cx, |input, cx| input.reset("make test", cx));
        assert!(v.add_written_command(cx));
        assert_eq!(
            host.asked(),
            [Command::Commands(CommandAction::AddWithArgs {
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                kind: Kind::Test,
            })]
        );
    });
}

#[test]
fn reusable_approval_and_plain_run_never_include_previous_arguments() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let mut entry = idle_command(1, "test", None);
        entry.declaration.allow_args = true;
        entry.declaration.approved = false;
        entry.declaration.args = vec!["old".into()];
        v.approve_command(&entry.declaration, cx);
        assert_eq!(
            host.asked(),
            [Command::Commands(CommandAction::ApproveWithArgs {
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                kind: Kind::Test,
            })]
        );
        entry.declaration.approved = true;
        hear(v, &host, std::slice::from_ref(&entry), cx);
        v.terminals.args_for = Some(entry.declaration.clone());
        v.terminals
            .command_args
            .update(cx, |input, cx| input.reset("--filter 'two words'", cx));
        assert!(v.submit_args(cx));
        assert!(v.terminals.args_for.is_none());
        v.run_declared("terminals".into(), "test".into(), cx);
        assert_eq!(
            host.asked(),
            [
                Command::Commands(CommandAction::RunWithArgs {
                    folder: "terminals".into(),
                    label: "test".into(),
                    command: "make test".into(),
                    args: vec!["--filter".into(), "two words".into()],
                }),
                Command::Commands(CommandAction::Run {
                    folder: "terminals".into(),
                    label: "test".into()
                }),
            ]
        );
        v.terminals.args_for = Some(entry.declaration.clone());
        entry.declaration.command = "other".into();
        hear(v, &host, &[entry], cx);
        assert!(v.terminals.args_for.is_none());
        assert!(!v.submit_args(cx));
        assert!(host.asked().is_empty());
    });
}

#[test]
fn a_run_command_is_marked_without_turning() {
    use crate::ui::commands::Mark;
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let running = Some(Progress {
            running: true,
            elapsed: Default::default(),
            overdue: false,
            cpu: None,
        });
        let mut server = idle_command(1, "run", None);
        server.run = running;
        hear(v, &host, std::slice::from_ref(&server), cx);
        assert_eq!(v.footer_mark(Kind::Run), Some(Mark::Serving));
        assert_eq!(v.commands_mark(), Some(Mark::Serving));
        // Work that ends still turns, also beside a server.
        let mut test = idle_command(2, "test", None);
        test.run = running;
        hear(v, &host, &[server, test], cx);
        assert_eq!(v.commands_mark(), Some(Mark::Running));
    });
}

#[test]
fn a_command_first_seen_already_failed_is_marked() {
    use crate::ui::commands::Mark;
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let failed = Some(Outcome::Failed(None, Default::default()));
        // What had already failed when the window connected is not news.
        let old = idle_command(1, "check", failed);
        hear(v, &host, std::slice::from_ref(&old), cx);
        assert_eq!(v.footer_mark(Kind::Check), None);
        // One that never started is heard of only once it ended.
        let build = idle_command(2, "build", None);
        hear(v, &host, &[old.clone(), build], cx);
        let build = idle_command(2, "build", failed);
        let test = idle_command(3, "test", failed);
        hear(v, &host, &[old, build, test], cx);
        assert_eq!(v.footer_mark(Kind::Build), Some(Mark::Failed));
        assert_eq!(v.footer_mark(Kind::Test), Some(Mark::Failed));
        assert_eq!(v.footer_mark(Kind::Check), None);
    });
}
