use super::*;
use std::{fs, os::unix::fs::PermissionsExt, time::Duration};
use verify_core::external;

/// Starts a child and never answers past what its argument says.
const SERVER: &str = r#"#!/usr/bin/env python3
import json, os, subprocess, sys, time
if sys.argv[1] == "probe":
    sys.exit(0)
open("pid", "w").write(str(os.getpid()))
child = subprocess.Popen(["sleep", "60"])
open("child", "w").write(str(child.pid))
while sys.argv[1] == "hover":
    length = 0
    while True:
        line = sys.stdin.buffer.readline()
        if line == b"\r\n":
            break
        length = int(line.split(b":")[1])
    message = json.loads(sys.stdin.buffer.read(length))
    if message.get("method") == "initialize":
        body = json.dumps({"jsonrpc": "2.0", "id": message["id"], "result": {}}).encode()
        sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
        sys.stdout.buffer.flush()
    if message.get("method") == "textDocument/hover":
        open("asked", "w").write("1")
        break
time.sleep(60)
"#;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Closing {
    DuringHandshake,
    WithARequestInFlight,
    RightAfterRevoking,
}

fn gone(pid: &str) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim().starts_with('Z')),
        Err(_) => true,
    }
}

/// Another test may still hold the copy open for writing through a fork, which makes
/// running it fail with "Text file busy". Once it ran, no writer is left.
fn runnable(program: &std::path::Path) {
    while std::process::Command::new(program)
        .arg("probe")
        .status()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Looks at the processes as soon as the app is over.
fn close(closing: Closing) {
    let dir =
        std::env::temp_dir().join(format!("pr00fview-lsp-{}-{closing:?}", std::process::id()));
    let (source, providers, root) = (dir.join("source"), dir.join("installed"), dir.join("ws"));
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&root).unwrap();
    let mode = match closing {
        Closing::DuringHandshake => "handshake",
        _ => "hover",
    };
    let manifest = format!(
        r#"{{"manifest":1,"protocol":1,"id":"real","name":"Real","category":"lsp",
"language":"demo","detect":{{"file_suffixes":[".demo"]}},"command":["run.py","{mode}"]}}"#
    );
    fs::write(source.join(external::MANIFEST), manifest).unwrap();
    fs::write(source.join("run.py"), SERVER).unwrap();
    fs::set_permissions(source.join("run.py"), fs::Permissions::from_mode(0o755)).unwrap();
    external::install(&source, &providers).unwrap();
    let installed = external::installed(&providers).0.remove(0);
    runnable(&installed.folder.join("run.py"));
    let grant = external::digest(&installed).unwrap();
    let processes = external::ServerProcesses::default();
    let killing = processes.clone();
    let services = ui::External {
        servers: vec![ui::ServerInfo {
            id: "real".into(),
            name: "Real".into(),
            suffixes: vec![".demo".into()],
        }],
        serve: Arc::new(move |root| {
            external::bind_server(&installed, root, Some(&grant), &processes)
                .into_iter()
                .collect()
        }),
        allowed: Arc::new(|_| ["real".to_owned()].into_iter().collect()),
        kill_servers: Arc::new(move || killing.kill_all()),
        ..Default::default()
    };
    ui::close_window(
        services,
        root.clone(),
        closing == Closing::RightAfterRevoking,
    );
    let pid = |name: &str| fs::read_to_string(root.join(name)).unwrap();
    assert_eq!(
        root.join("asked").exists(),
        closing != Closing::DuringHandshake
    );
    assert!(
        gone(&pid("pid")),
        "{closing:?}: the server outlived the app"
    );
    let child = pid("child");
    for _ in 0..500 {
        if gone(&child) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        gone(&child),
        "{closing:?}: its child {child:?} outlived the app: {:?}; server {:?}",
        fs::read_to_string(format!("/proc/{child}/stat")),
        fs::read_to_string(format!("/proc/{}/stat", pid("pid"))),
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn closing_the_window_during_the_handshake_kills_the_server() {
    close(Closing::DuringHandshake);
}

#[test]
fn closing_the_window_with_a_request_in_flight_kills_the_server() {
    close(Closing::WithARequestInFlight);
}

#[test]
fn closing_the_window_right_after_revoking_kills_the_server() {
    close(Closing::RightAfterRevoking);
}
