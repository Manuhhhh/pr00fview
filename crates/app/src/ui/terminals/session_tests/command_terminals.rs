//! The terminals that commands open.

use super::*;

#[test]
fn every_command_of_a_project_opens_in_one_workspace() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        host.answer([Update::Link(Link::Connected)]);
        v.poll_terminals(cx);
        v.root = Some("/work/app".into());
        // One of the user's own in the same folder is left alone.
        let own = v.add_terminal_in(Path::new("/work/app"), cx);
        host.asked();

        let mut tab =
            |folder: &str, line: &str| v.command_tab(Path::new(folder), line, cx).map(|t| t.0);
        let run = tab("/work/app/lib", "cargo run");
        let test = tab("/work/app", "cargo test");
        assert_eq!(v.terminals.sessions.len(), 2);
        assert_eq!(v.terminals.sessions.get(own).unwrap().tabs.len(), 1);
        let shared = v.terminals.sessions.get(v.terminals.selected.unwrap());
        let shared = shared.unwrap().clone();
        assert_eq!(shared.name, "app · run");
        assert_eq!(shared.tab_name(run.unwrap()), Some("cargo run"));
        assert_eq!(shared.tab_name(test.unwrap()), Some("cargo test"));
        assert_eq!(v.terminals.dock_tab, test);
        // Each runs in its own folder, whatever the workspace's is.
        let folders: Vec<_> = host
            .asked()
            .into_iter()
            .filter_map(|asked| match asked {
                Command::Launch { tab, cwd } => Some((Some(tab), cwd)),
                _ => None,
            })
            .collect();
        assert_eq!(
            folders,
            [(run, "/work/app/lib".into()), (test, "/work/app".into())]
        );

        v.root = Some("/work/other".into());
        v.command_tab(Path::new("/work/other"), "cargo run", cx);
        assert_eq!(v.terminals.sessions.len(), 3);
    });
}

#[test]
fn a_command_opens_a_terminal_only_when_those_of_the_project_are_in_use() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        host.answer([Update::Link(Link::Connected)]);
        v.poll_terminals(cx);
        v.root = Some("/work/app".into());
        // One of the user's own is not taken, though it waits.
        let own = v.add_terminal_in(Path::new("/work/app"), cx);
        let own = v.terminals.sessions.get(own).unwrap().active_tab().id;
        let waits = |tab, folder: Option<&str>| Update::Free(tab, folder.map(Into::into));
        host.answer([
            Update::State(own, TabState::Live),
            waits(own, Some("/work/app")),
        ]);
        v.poll_terminals(cx);

        let app = Path::new("/work/app");
        let (first, typed) = v.command_tab(app, "cargo run", cx).unwrap();
        assert!(first != own && !typed.reused);
        host.answer([Update::State(first, TabState::Live)]);
        v.poll_terminals(cx);
        // It is still running.
        let (second, typed) = v.command_tab(app, "cargo check", cx).unwrap();
        assert!(second != first && !typed.reused);
        host.answer([
            Update::State(second, TabState::Live),
            waits(first, Some("/work/app")),
            waits(second, Some("/work/app")),
        ]);
        v.poll_terminals(cx);
        host.asked();

        // The one that ran it before.
        let (tab, typed) = v.command_tab(app, "cargo check", cx).unwrap();
        assert_eq!((tab, typed.reused), (second, true));
        assert_eq!(typed.line, "cargo check");
        v.type_line(typed);
        let asked = host.asked();
        assert!(!asked.iter().any(|c| matches!(c, Command::Launch { .. })));
        let typed: Vec<_> = asked
            .iter()
            .filter_map(|c| match c {
                Command::Key(press) => Some(press.key.as_str()),
                Command::Paste(line) => Some(line.as_str()),
                _ => None,
            })
            .collect();
        #[cfg(not(windows))]
        assert_eq!(typed, ["e", "u", "cargo check", "enter"]);
        #[cfg(windows)]
        assert_eq!(typed, ["escape", "cargo check", "enter"]);
        assert_eq!(v.terminals.dock_tab, Some(second));

        // A folder that would be typed as a command is never gone to.
        let broken = Path::new("/work/app/a\nrm b");
        assert!(!v.command_tab(broken, "cargo test", cx).unwrap().1.reused);

        // Pressed again before the service says anything, it takes the other one.
        let lib = Path::new("/work/app/a b");
        let (tab, typed) = v.command_tab(lib, "cargo test", cx).unwrap();
        #[cfg(not(windows))]
        {
            assert_eq!(tab, first);
            assert_eq!(typed.line, "cd '/work/app/a b' && cargo test");
            let session = v.terminals.sessions.get(v.terminals.selected.unwrap());
            assert_eq!(session.unwrap().tab_name(first), Some("cargo test"));
        }
        #[cfg(windows)]
        assert!(tab != first && !typed.reused);
        assert!(!v.command_tab(app, "cargo run", cx).unwrap().1.reused || cfg!(windows));

        // With no service to say so, nothing is known to wait.
        host.answer([waits(second, Some("/work/app"))]);
        v.poll_terminals(cx);
        host.answer([Update::Link(Link::Reconnecting)]);
        v.poll_terminals(cx);
        assert!(v.terminals.free.is_empty());
    });
}
