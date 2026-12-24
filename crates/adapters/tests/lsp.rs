//! Installable language servers through the public adapter API, against a fake server.
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use pr00fview_core::{
    domain::diagnostic::Severity,
    ports::lsp::{LanguageServer, LanguageSession, Location, Position},
};
use serde_json::Value;
use verify_core::external;

/// `é` is 2 bytes and 1 UTF-16 unit, `𝄞` is 4 bytes and 2 units: `x` is at byte 6, unit 3.
const TEXT: &str = "é𝄞x\nbad line\n";

const SERVER: &str = r##"#!/usr/bin/env python3
import json, os, subprocess, sys, time
mode = sys.argv[1]
if mode == "probe":
    sys.exit(0)
log = open("log.jsonl", "a")
open("pid", "w").write(str(os.getpid()))
docs = {}
first = {}

def send(message):
    message["jsonrpc"] = "2.0"
    body = json.dumps(message).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    sys.stdout.buffer.flush()

def receive():
    length = 0
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            sys.exit(0)
        if line == b"\r\n":
            break
        name, value = line.decode().split(":", 1)
        if name.lower() == "content-length":
            length = int(value)
    message = json.loads(sys.stdin.buffer.read(length))
    log.write(json.dumps(message) + "\n")
    log.flush()
    return message

def diagnostics(uri):
    text, version = docs[uri]
    found = [
        {"range": {"start": {"line": n, "character": 0}, "end": {"line": n, "character": 1}},
         "severity": 2, "message": "v%d %s" % (version, line)}
        for n, line in enumerate(text.split("\n")) if "bad" in line
    ]
    send({"method": "textDocument/publishDiagnostics",
          "params": {"uri": "file:///not/opened.demo", "diagnostics": found}})
    send({"method": "textDocument/publishDiagnostics",
          "params": {"uri": uri, "version": version, "diagnostics": found}})

while True:
    message = receive()
    method, ident = message.get("method"), message.get("id")
    params = message.get("params") or {}
    if method == "initialize":
        if mode == "crash":
            sys.stderr.write("boom at start\n")
            sys.exit(3)
        if mode == "garbage":
            sys.stdout.write("hello, this is not the protocol\r\n\r\n")
            sys.stdout.flush()
            time.sleep(60)
        if mode == "oversize":
            sys.stdout.write("Content-Length: 999999999\r\n\r\n")
            sys.stdout.flush()
            time.sleep(60)
        if mode == "silent":
            time.sleep(60)
        # A real server may ask before it answers; a client that ignores it stalls it.
        asked = [("workspace/configuration", {"items": [{}, {}]}),
                 ("client/registerCapability", {"registrations": []}),
                 ("window/workDoneProgress/create", {"token": 1}),
                 ("x/unknown", {})]
        for n, (name, what) in enumerate(asked):
            send({"id": "ask%d" % n, "method": name, "params": what})
        answered = 0
        while answered < len(asked):
            if str(receive().get("id")).startswith("ask"):
                answered += 1
        send({"id": ident, "result": {"capabilities": {}}})
    elif method == "initialized":
        if mode == "child":
            child = subprocess.Popen(["sleep", "60"])
            open("child", "w").write(str(child.pid))
    elif method == "textDocument/didOpen":
        doc = params["textDocument"]
        if mode == "late":
            # A publish about the first opening, delivered after the file was reopened.
            if doc["uri"] in first:
                docs[doc["uri"]] = first[doc["uri"]]
                diagnostics(doc["uri"])
            else:
                first[doc["uri"]] = ("bad old\n", doc["version"])
            continue
        if mode == "stall":
            time.sleep(1)
        docs[doc["uri"]] = (doc["text"], doc["version"])
        diagnostics(doc["uri"])
    elif method == "textDocument/didChange":
        doc = params["textDocument"]
        docs[doc["uri"]] = (params["contentChanges"][0]["text"], doc["version"])
        diagnostics(doc["uri"])
    elif method == "textDocument/hover":
        at = params["position"]
        if mode == "dies":
            sys.exit(1)
        if mode == "mute":
            continue
        value = "x" * 100000 if mode == "long" else "at %d:%d" % (at["line"], at["character"])
        send({"id": ident, "result": {"contents": {"kind": "markdown", "value": value}}})
    elif method == "textDocument/rename":
        uri = params["textDocument"]["uri"]
        other = uri.rsplit("/", 1)[0] + "/other%20file.demo"
        if params["newName"] == "outside":
            other = "file:///outside/lib.demo"
        def edit(line, start, end):
            return {"range": {"start": {"line": line, "character": start},
                              "end": {"line": line, "character": end}},
                    "newText": params["newName"]}
        send({"id": ident, "result": {"changes": {uri: [edit(0, 0, 1)], other: [edit(0, 0, 1)]}}})
    elif method == "textDocument/completion":
        items = [{"label": "beta", "sortText": "2"},
                 {"label": "alpha()", "sortText": "1", "insertText": "alpha", "detail": "fn"}]
        send({"id": ident, "result": {"isIncomplete": False, "items": items}})
    elif method == "textDocument/definition":
        at = params["position"]
        uri = params["textDocument"]["uri"]
        target = "file:///outside/lib.demo" if at["line"] == 1 else uri.rsplit("/", 1)[0] + "/other%20file.demo"
        start = {"line": 0, "character": 3}
        send({"id": ident, "result": [{"targetUri": target,
              "targetRange": {"start": start, "end": start},
              "targetSelectionRange": {"start": start, "end": start}}]})
    elif method == "shutdown":
        send({"id": ident, "result": None})
    elif method == "exit":
        sys.exit(0)
"##;

struct Setup {
    _dir: tempfile::TempDir,
    installed: external::Installed,
    workspace: PathBuf,
    processes: external::ServerProcesses,
}

fn manifest(mode: &str) -> String {
    format!(
        r#"{{"manifest":1,"protocol":1,"id":"demo-lsp","name":"Demo LSP","category":"lsp",
"language":"demo","detect":{{"file_suffixes":[".demo"]}},"command":["server.py","{mode}"]}}"#
    )
}

impl Setup {
    fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (source, providers, workspace) = (
            root.join("source"),
            root.join("installed"),
            root.join("a ws"),
        );
        fs::create_dir(&source).unwrap();
        fs::create_dir(&workspace).unwrap();
        fs::write(workspace.join("other file.demo"), TEXT).unwrap();
        fs::write(source.join("pr00fview-extension.json"), manifest(mode)).unwrap();
        let program = source.join("server.py");
        fs::write(&program, SERVER).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        external::install(&source, &providers).unwrap();
        let installed = external::installed(&providers).0.remove(0);
        runnable(&installed.folder.join("server.py"));
        Self {
            _dir: dir,
            installed,
            workspace,
            processes: Default::default(),
        }
    }

    fn server(&self, grant: Option<&str>) -> Box<dyn LanguageServer> {
        external::bind_server_within(
            &self.installed,
            &self.workspace,
            grant,
            Duration::from_secs(3),
            &self.processes,
        )
        .expect("a server")
    }

    fn start(&self) -> Result<Box<dyn LanguageSession>, String> {
        let grant = external::digest(&self.installed).unwrap();
        self.server(Some(&grant)).start(&AtomicBool::new(false))
    }

    fn pid(&self, name: &str) -> u32 {
        wait(|| {
            fs::read_to_string(self.workspace.join(name))
                .ok()?
                .parse()
                .ok()
        })
    }

    fn received(&self) -> Vec<Value> {
        fs::read_to_string(self.workspace.join("log.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
}

/// Another test may still hold the copy open for writing through a fork, which makes
/// running it fail with "Text file busy". Once it ran, no writer is left.
fn runnable(program: &Path) {
    while std::process::Command::new(program)
        .arg("probe")
        .status()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait<T>(mut ready: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = ready() {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "never happened");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Gone, or a zombie that only waits for its new parent.
fn dead(pid: u32) -> Option<()> {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()?
            .trim()
            .starts_with('Z')
            .then_some(()),
        Err(_) => Some(()),
    }
}

fn at(line: usize, column: usize) -> Position {
    Position { line, column }
}

#[test]
fn a_server_is_neither_a_provider_nor_a_linter_and_starts_only_when_permitted() {
    let setup = Setup::new("normal");
    assert!(external::bind(&setup.installed, &setup.workspace, None, Default::default()).is_none());
    assert!(external::bind_linter(&setup.installed, &setup.workspace, None).is_none());
    let server = setup.server(None);
    assert_eq!((server.id(), server.name()), ("demo-lsp", "Demo LSP"));
    assert!(server.handles(Path::new("src/a.demo")) && !server.handles(Path::new("a.rs")));
    for (grant, why) in [(None, "not allowed"), (Some("another"), "changed since")] {
        let error = setup
            .server(grant)
            .start(&AtomicBool::new(false))
            .err()
            .unwrap();
        assert!(error.contains(why), "{error}");
    }
    assert!(!setup.workspace.join("pid").exists(), "nothing may spawn");
}

#[test]
fn a_manifest_needs_a_language_and_other_categories_are_refused() {
    let setup = Setup::new("normal");
    let folder = &setup.installed.folder;
    for (manifest, why) in [
        (
            manifest("x").replace(r#""language":"demo","#, ""),
            "language is missing",
        ),
        (
            manifest("x").replace(r#""category":"lsp""#, r#""category":"server""#),
            r#""tests", "properties", "linter", "lsp" or "panel""#,
        ),
    ] {
        fs::write(folder.join("pr00fview-extension.json"), manifest).unwrap();
        let (found, problems) = external::installed(folder.parent().unwrap());
        assert!(
            found.is_empty() && problems[0].contains(why),
            "{problems:?}"
        );
    }
}

#[test]
fn a_session_shakes_hands_reports_diagnostics_and_answers_the_server() {
    let setup = Setup::new("normal");
    let session = setup.start().unwrap();
    let file = Path::new("a.demo");
    session.sync(file, TEXT).unwrap();
    let found = wait(|| Some(session.diagnostics(file)).filter(|d| !d.is_empty()));
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].line, found[0].severity, found[0].source.as_str()),
        (2, Severity::Warning, "Demo LSP")
    );
    assert_eq!(found[0].message, "v1 bad line");
    assert!(
        session
            .diagnostics(Path::new("/not/opened.demo"))
            .is_empty()
    );

    session.sync(file, "bad now\n").unwrap();
    let found =
        wait(|| Some(session.diagnostics(file)).filter(|d| d.first().is_some_and(|d| d.line == 1)));
    assert_eq!(found[0].message, "v2 bad now");
    session.saved(file);
    session.close(file);
    assert!(session.diagnostics(file).is_empty());
    assert_eq!(session.problem(), None);

    let received = wait(|| {
        let all = setup.received();
        all.iter()
            .any(|m| m["method"] == "textDocument/didClose")
            .then_some(all)
    });
    let methods: Vec<&str> = received
        .iter()
        .filter_map(|m| m["method"].as_str())
        .collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "initialized",
            "textDocument/didOpen",
            "textDocument/didChange",
            "textDocument/didSave",
            "textDocument/didClose"
        ]
    );
    assert_eq!(
        received[0]["params"]["rootUri"]
            .as_str()
            .map(|u| u.ends_with("/a%20ws")),
        Some(true)
    );
    let reply = |id: &str| received.iter().find(|m| m["id"] == id).unwrap().clone();
    assert_eq!(reply("ask0")["result"], serde_json::json!([null, null]));
    assert!(reply("ask1")["result"].is_null() && reply("ask2")["result"].is_null());
    assert_eq!(reply("ask3")["error"]["code"], -32601);
}

#[test]
fn a_rename_gives_the_new_texts_and_writes_nothing() {
    let setup = Setup::new("normal");
    let session = setup.start().unwrap();
    let file = Path::new("a.demo");
    session.sync(file, TEXT).unwrap();
    let changes = session.rename(file, at(1, 0), "zz").unwrap();
    assert_eq!(changes.len(), 2);
    for change in &changes {
        assert!(change.after.starts_with("zz"), "{change:?}");
        assert!(change.after[2..].chars().eq(change.before.chars().skip(1)));
    }
    assert!(session.rename(file, at(1, 0), "outside").is_err());
}

#[test]
fn completions_come_in_the_rank_of_the_server() {
    let setup = Setup::new("normal");
    let session = setup.start().unwrap();
    let file = Path::new("a.demo");
    session.sync(file, TEXT).unwrap();
    let offered = session.completion(file, at(1, 0)).unwrap();
    let shown: Vec<_> = offered
        .iter()
        .map(|c| (c.label.as_str(), c.insert.as_str()))
        .collect();
    assert_eq!(shown, [("alpha()", "alpha"), ("beta", "beta")]);
}

#[test]
fn hover_and_definition_count_columns_in_utf16_for_the_server() {
    let setup = Setup::new("normal");
    let session = setup.start().unwrap();
    let file = Path::new("a.demo");
    session.sync(file, TEXT).unwrap();
    assert_eq!(
        session.hover(file, at(1, 6)).unwrap().as_deref(),
        Some("at 0:3")
    );
    // Inside the workspace: relative, with the column back in bytes of that file.
    assert_eq!(
        session.definition(file, at(1, 6)).unwrap(),
        Some(Location {
            path: "other file.demo".into(),
            at: at(1, 6)
        })
    );
    // Outside: the absolute path, never read.
    let outside = session.definition(file, at(2, 0)).unwrap().unwrap();
    assert_eq!(outside.path, Path::new("/outside/lib.demo"));
    assert!(session.hover(Path::new("never.demo"), at(1, 0)).is_err());
}

#[test]
fn a_long_hover_is_cut_and_a_mute_or_dead_server_is_reported() {
    let file = Path::new("a.demo");
    let open = |mode: &str| {
        let setup = Setup::new(mode);
        let session = setup.start().unwrap();
        session.sync(file, TEXT).unwrap();
        (setup, session)
    };
    let (_setup, session) = open("long");
    assert!(
        session
            .hover(file, at(1, 0))
            .unwrap()
            .unwrap()
            .chars()
            .count()
            <= 4_000
    );
    let (_setup, session) = open("mute");
    let error = session.hover(file, at(1, 0)).unwrap_err();
    assert!(error.contains("timed out"), "{error}");
    let (_setup, session) = open("dies");
    assert!(session.hover(file, at(1, 0)).is_err());
    let problem = wait(|| session.problem());
    assert!(problem.starts_with("Demo LSP"), "{problem}");
}

#[test]
fn a_broken_server_is_reported_and_left_dead() {
    for (mode, why) in [
        ("crash", "boom at start"),
        ("garbage", "invalid message"),
        ("oversize", "too long"),
        ("silent", "timed out"),
    ] {
        let setup = Setup::new(mode);
        let error = setup.start().err().unwrap();
        assert!(error.contains(why), "{mode}: {error}");
        wait(|| dead(setup.pid("pid")));
    }
}

#[test]
fn dropping_or_stopping_a_session_kills_the_whole_group() {
    for stop in [false, true] {
        let setup = Setup::new("child");
        let session = setup.start().unwrap();
        let (server, child) = (setup.pid("pid"), setup.pid("child"));
        assert!(dead(server).is_none() && dead(child).is_none());
        if stop {
            session.stop();
            session.stop();
            assert!(session.sync(Path::new("a.demo"), "x").is_err());
        } else {
            drop(session);
        }
        wait(|| dead(server));
        wait(|| dead(child));
    }
}

#[test]
fn a_late_publish_about_an_earlier_opening_is_dropped() {
    let setup = Setup::new("late");
    let session = setup.start().unwrap();
    let file = Path::new("a.demo");
    session.sync(file, "one\n").unwrap();
    session.sync(file, "two\n").unwrap();
    session.close(file);
    session.sync(file, "three\n").unwrap();
    // The answer comes after the publish, so the publish was taken in.
    session.hover(file, at(1, 0)).unwrap();
    assert_eq!(session.diagnostics(file), []);
}

#[test]
fn a_text_the_server_was_too_busy_to_get_is_sent_when_given_again() {
    let setup = Setup::new("stall");
    let session = setup.start().unwrap();
    let file = Path::new("a.demo");
    let padding = "x".repeat(4_000);
    let mut n = 0;
    let lost = loop {
        let text = format!("{n} {padding}");
        if session.sync(file, &text).is_err() {
            break text;
        }
        n += 1;
        assert!(n < 5_000, "the outbox never filled");
    };
    wait(|| session.sync(file, &lost).ok());
    wait(|| {
        setup
            .received()
            .iter()
            .any(|m| m["params"]["contentChanges"][0]["text"] == lost.as_str())
            .then_some(())
    });
}

#[test]
fn killing_all_ends_live_sessions_at_once_and_lets_none_start() {
    let setup = Setup::new("child");
    let session = setup.start().unwrap();
    let (server, child) = (setup.pid("pid"), setup.pid("child"));
    setup.processes.kill_all();
    assert!(dead(server).is_some(), "reaped before kill_all returns");
    wait(|| dead(child));
    drop(session);
    fs::remove_file(setup.workspace.join("pid")).unwrap();
    let error = setup.start().err().unwrap();
    assert!(error.contains("closing"), "{error}");
    assert!(!setup.workspace.join("pid").exists());
}

#[test]
fn cancelling_a_start_gives_up_and_kills_the_server() {
    let setup = Setup::new("silent");
    let grant = external::digest(&setup.installed).unwrap();
    let began = Instant::now();
    let error = setup
        .server(Some(&grant))
        .start(&AtomicBool::new(true))
        .err()
        .unwrap();
    assert!(error.contains("cancelled"), "{error}");
    assert!(began.elapsed() < Duration::from_secs(2));
}
