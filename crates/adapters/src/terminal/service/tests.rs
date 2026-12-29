use super::*;
use pr00fview_core::domain::terminal::prompt_state::Draft;
use std::sync::mpsc::Receiver;

struct Fixture {
    service: Service,
    window: Stream,
    typed: Receiver<Vec<u8>>,
    name: Name,
    _folder: tempfile::TempDir,
}

/// A service with one window and one terminal, whose input holds a single write.
fn fixture() -> Fixture {
    let folder = tempfile::tempdir().unwrap();
    let mut env: Env = std::env::vars_os().collect();
    env.insert("SHELL".into(), "/bin/sh".into());
    env.insert("HOME".into(), folder.path().into());
    let (work, received) = sync_channel(PENDING_WORK);
    // What the shell prints is not handled here, but its readers must not fail.
    thread::spawn(move || received.into_iter().for_each(drop));
    let mut service = Service {
        quiet: QUIET,
        rewind_wait: integrated::REWIND_WAIT,
        env,
        work,
        clients: HashMap::new(),
        terminals: HashMap::new(),
        agents: HashMap::new(),
        processes: HashMap::new(),
        hung_up: HashMap::new(),
        agent_processes: Vec::new(),
        awaited: Vec::new(),
        serial: 0,
        idle_since: Instant::now(),
        probed: Instant::now(),
        spawned: Vec::new(),
        reports: Vec::new(),
        messages: Vec::new(),
        dismissed: Vec::new(),
        commands: commands::Commands::empty(),
        quitting: false,
        accept_edits: false,
    };
    let (ours, window) = Stream::pair().unwrap();
    window
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    service.connected(1, ours);
    let client = service.clients.get_mut(&1).unwrap();
    client.list = "l".into();
    client.greeted = true;
    client.shown = Some(1);
    let name: Name = ("l".into(), 1);
    let mut terminal = service.start(&name, folder.path(), (80, 24)).unwrap();
    let (input, typed) = sync_channel(1);
    terminal.input = input;
    service.terminals.insert(name.clone(), terminal);
    Fixture {
        service,
        window,
        typed,
        name,
        _folder: folder,
    }
}

impl Fixture {
    fn fill(&mut self) {
        let terminal = &self.service.terminals[&self.name];
        terminal.input.try_send(Vec::new()).unwrap();
    }

    fn terminal(&mut self) -> &mut Terminal {
        self.service.terminals.get_mut(&self.name).unwrap()
    }

    fn key(&mut self, text: &str) {
        let press = KeyPress {
            key: text.into(),
            text: Some(text.into()),
            ..KeyPress::default()
        };
        self.service.key(Some(self.name.clone()), &press);
    }

    /// The failures the window was told of since the last call.
    fn failures(&mut self) -> Vec<String> {
        self.service.send(1, &Update::ShutDown);
        let end = wire::encode_update(&Update::ShutDown).unwrap();
        let mut failures = Vec::new();
        loop {
            let event = wire::read_frame(&mut self.window).unwrap();
            if event == end {
                return failures;
            }
            if event["is"] == "failed" {
                failures.push(event.to_string());
            }
        }
    }

    /// Whether the window was told the closed tab is gone, since the last call.
    fn told_closed(&mut self) -> bool {
        self.service.send(1, &Update::ShutDown);
        let end = wire::encode_update(&Update::ShutDown).unwrap();
        let closed = wire::encode_update(&Update::Closed(1)).unwrap();
        let mut told = false;
        loop {
            let event = wire::read_frame(&mut self.window).unwrap();
            if event == end {
                return told;
            }
            told |= event == closed;
        }
    }

    fn close_tab(&mut self) {
        let close = wire::encode_command(&Command::Close { tab: 1 }).unwrap();
        self.service.request(1, &close);
    }

    fn untouched(&mut self) {
        let terminal = self.terminal();
        assert!(terminal.prompt.draft().is_none());
        assert_eq!(terminal.prompt.message(), Some(""));
        assert!(
            !terminal.prompt.escaped()
                && !terminal.prompt.backslash()
                && !terminal.prompt.doubtful()
        );
    }
}

#[test]
fn a_dropped_key_changes_nothing_and_is_told_once_per_stall() {
    let mut f = fixture();
    f.fill();
    f.key("@");
    f.key("\\");
    f.untouched();
    let told = f.failures();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("input was dropped"), "{told:?}");

    f.typed.recv().unwrap();
    f.key("a");
    assert!(f.terminal().prompt.draft() == Some(Draft::Unsent));
    assert_eq!(f.terminal().prompt.message(), Some("a"));
    f.key("b");
    assert_eq!(f.terminal().prompt.message(), Some("a"));
    assert_eq!(f.failures().len(), 1);
}

#[test]
fn a_dropped_paste_changes_nothing() {
    let mut f = fixture();
    f.fill();
    f.service.paste(1, Some(f.name.clone()), "@x\\");
    f.untouched();
    assert_eq!(f.failures().len(), 1);
}

#[test]
fn a_dropped_wheel_arrow_changes_nothing() {
    let mut f = fixture();
    f.terminal().emulator.feed(b"\x1b[?1049h");
    f.fill();
    let at = point();
    f.service.wheel(Some(f.name.clone()), 1, at);
    f.untouched();
    assert_eq!(f.failures().len(), 1);
}

#[test]
fn a_dropped_mouse_report_changes_nothing() {
    let mut f = fixture();
    f.terminal().emulator.feed(b"\x1b[?1000h\x1b[?1006h");
    f.terminal().prompt.typed_text("\\");
    f.fill();
    let click = Command::Mouse {
        button: pr00fview_core::ports::terminal::MouseButton::Left,
        action: MouseAction::Press,
        at: point(),
        alt: false,
        control: false,
    };
    let message = wire::encode_command(&click).unwrap();
    f.service.request(1, &message);
    assert_eq!(f.terminal().prompt.message(), Some(""));
    assert!(!f.terminal().prompt.doubtful());
    assert_eq!(f.failures().len(), 1);
}

#[test]
fn a_dropped_answer_to_a_program_is_told() {
    let mut f = fixture();
    f.fill();
    let serial = f.terminal().serial;
    f.service.output(serial, b"\x1b[6n");
    assert_eq!(f.failures().len(), 1);
}

#[test]
fn a_draft_that_could_not_be_erased_is_kept() {
    let mut f = fixture();
    f.key("a");
    let name = f.name.clone();
    f.service.clear_draft(&name, "a");
    assert!(f.terminal().prompt.draft() == Some(Draft::Unsent));
    assert_eq!(f.terminal().prompt.message(), Some("a"));
}

#[test]
fn a_held_message_that_is_dropped_is_told() {
    let mut f = fixture();
    let serial = f.terminal().serial;
    f.service
        .messages
        .push(orchestration::Message::new(f.name.clone(), serial, 1, "hi"));
    f.service.submit_messages();
    assert!(f.service.messages.is_empty());
    let told = f.failures();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("not delivered"), "{told:?}");
}

fn point() -> SelectPoint {
    SelectPoint {
        column: 0,
        row: 0,
        right_half: false,
    }
}

#[test]
fn dropping_a_stuck_window_ends_the_thread_that_writes_to_it() {
    let mut f = fixture();
    // Far more than a socket holds, for a window that never reads.
    let text = "x".repeat(64 * 1024);
    let mail = f.service.clients[&1].mail.clone();
    while f.service.clients.contains_key(&1) {
        f.service.send(1, &Update::Copied(text.clone()));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    // The writer holds the other copy of the mailbox until it returns.
    while Arc::strong_count(&mail) > 1 {
        assert!(
            Instant::now() < deadline,
            "the writer thread is still blocked"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_closed_terminal_is_told_gone_only_once_its_processes_were_killed() {
    let mut fixture = fixture();
    fixture.close_tab();
    fixture.service.tick();
    assert!(!fixture.told_closed());

    thread::sleep(HANG_UP);
    fixture.service.tick();
    assert!(fixture.told_closed());
    fixture.service.tick();
    assert!(!fixture.told_closed());
}

#[test]
fn closing_again_a_terminal_whose_processes_still_run_waits_for_them() {
    let mut fixture = fixture();
    fixture.service.close(&fixture.name.clone());
    fixture.close_tab();
    assert!(!fixture.told_closed());

    thread::sleep(HANG_UP);
    fixture.service.tick();
    assert!(fixture.told_closed());
}

#[test]
fn closing_a_tab_that_holds_nothing_is_told_at_once() {
    let mut fixture = fixture();
    fixture.service.close(&fixture.name.clone());
    thread::sleep(HANG_UP);
    fixture.service.tick();
    fixture.close_tab();
    assert!(fixture.told_closed());
}

#[test]
fn a_closed_agent_is_told_gone_only_once_its_processes_were_ended() {
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = fixture();
    fixture.service.close(&fixture.name.clone());
    let folder = fixture._folder.path().to_owned();
    let program = folder.join(Agent::ClaudeCode.command());
    std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", folder.display());
    fixture.service.env.insert("PATH".into(), path.into());
    let agent = fixture
        .service
        .spawn_agent(&fixture.name.clone(), Agent::ClaudeCode, &folder, &[], None)
        .unwrap();

    // Closing drops the session, as closing its tab does.
    drop(agent);
    fixture.close_tab();
    assert!(!fixture.told_closed());

    let end = Instant::now() + Duration::from_secs(10);
    while !fixture.told_closed() {
        assert!(Instant::now() < end, "never told");
        thread::sleep(Duration::from_millis(100));
        fixture.service.tick();
    }
}
