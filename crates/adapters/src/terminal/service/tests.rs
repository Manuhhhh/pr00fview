use super::*;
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

    fn untouched(&mut self) {
        let terminal = self.terminal();
        assert!(terminal.draft.is_none());
        assert_eq!(terminal.message.as_deref(), Some(""));
        assert!(!terminal.escaped && !terminal.backslash && !terminal.doubtful);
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
    assert!(f.terminal().draft == Some(Draft::Unsent));
    assert_eq!(f.terminal().message.as_deref(), Some("a"));
    f.key("b");
    assert_eq!(f.terminal().message.as_deref(), Some("a"));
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
    f.terminal().backslash = true;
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
    assert_eq!(f.terminal().message.as_deref(), Some(""));
    assert!(!f.terminal().doubtful);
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
    assert!(f.terminal().draft == Some(Draft::Unsent));
    assert_eq!(f.terminal().message.as_deref(), Some("a"));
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
