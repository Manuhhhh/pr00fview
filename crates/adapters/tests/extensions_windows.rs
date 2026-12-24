#![cfg(windows)]
//! Extensions made from scratch with what every Windows has: a `.cmd` that starts PowerShell.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};

use pr00fview_core::{
    domain::{
        execution::{RunRequest, Status},
        panel::{Declaration, Identity, Relation},
        surface::{Place, Update},
    },
    ports::{execution::Execution, extension::Inventory, lsp::Position},
};
use verify_core::{external, files::ProjectFiles};

const START: &str = "@powershell -NoProfile -ExecutionPolicy Bypass -File \"%~dp0run.ps1\" %*\r\n";

struct Setup {
    _dir: tempfile::TempDir,
    source: PathBuf,
    providers: PathBuf,
    workspace: PathBuf,
}

impl Setup {
    fn new(kind: &str, command: &str, script: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let [source, providers, workspace] =
            ["source", "installed", "a workspace ñ"].map(|name| dir.path().join(name));
        fs::create_dir(&source).unwrap();
        fs::create_dir_all(workspace.join("src")).unwrap();
        fs::write(workspace.join("src/a.demo"), "one\ntwo\n").unwrap();
        let manifest = format!(
            r#"{{"manifest":1,"protocol":1,"id":"demo","name":"Demo","category":{kind},
            "detect":{{"file_suffixes":[".demo"]}},"command":{command}}}"#
        );
        fs::write(source.join("pr00fview-extension.json"), manifest).unwrap();
        fs::write(source.join("run.cmd"), START).unwrap();
        fs::write(source.join("run.ps1"), script).unwrap();
        Self {
            _dir: dir,
            source,
            providers,
            workspace,
        }
    }

    fn installed(&self) -> (external::Installed, String) {
        external::install(&self.source, &self.providers).unwrap();
        let installed = external::installed(&self.providers).0.remove(0);
        let digest = external::digest(&installed).unwrap();
        (installed, digest)
    }

    fn discover(&self) -> Result<Vec<(PathBuf, usize)>, String> {
        let (installed, digest) = self.installed();
        let provider =
            external::bind(&installed, &self.workspace, Some(&digest), Arc::default()).unwrap();
        let files = vec![PathBuf::from(r"src\a.demo")];
        let inventory = Inventory {
            root: &self.workspace,
            files: &files,
        };
        let detection = provider.detect(&inventory).unwrap().remove(0);
        let reader = ProjectFiles::new(&self.workspace);
        let found = provider.discover(&detection, &files[0], &reader);
        let found = found.map_err(|e| e.0)?;
        let listed = found.declarations.into_iter();
        Ok(listed.map(|d| (d.identity.path, d.line)).collect())
    }
}

fn wait<T>(mut ready: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = ready() {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "timed out");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Answers with what it was sent, so the paths are the ones of the protocol.
const PROVIDER: &str = r#"
$request = [Console]::In.ReadToEnd() | ConvertFrom-Json
$file = $request.files[0]
if ($file.path -ne 'src/a.demo' -or $request.file -ne 'src/a.demo') { [Console]::Error.Write($file.path); exit 3 }
Set-Content -Path "$PWD\arguments.txt" -Value ($args -join '|')
'{"protocol":1,"declarations":[{"path":"src/a.demo","key":"k","label":"k","line":2}],"warnings":[]}'
"#;

#[test]
fn a_provider_runs_from_the_script_or_the_program_its_manifest_names() {
    // As an extension for both systems says it, and as one only for Windows does.
    for command in [r#"["run.cmd"]"#, r#"["run.ps1"]"#] {
        let setup = Setup::new(r#""tests""#, command, PROVIDER);
        let found = setup.discover().unwrap();
        assert_eq!(found, [(PathBuf::from(r"src\a.demo"), 2)]);
    }
}

#[test]
fn a_folder_with_nothing_that_runs_here_is_refused_with_what_it_needs() {
    let setup = Setup::new(r#""tests""#, r#"["run.ps1"]"#, PROVIDER);
    fs::remove_file(setup.source.join("run.cmd")).unwrap();
    let why = external::install(&setup.source, &setup.providers).unwrap_err();
    assert!(why.to_string().contains(".exe or .cmd"), "{why}");
}

#[test]
fn an_argument_reaches_the_program_and_never_the_shell() {
    let command = r#"["run.cmd","a & echo x> pwned.txt","%PATH%","\"& echo x> pwned.txt"]"#;
    let setup = Setup::new(r#""tests""#, command, PROVIDER);
    setup.discover().unwrap();
    assert!(!setup.workspace.join("pwned.txt").exists());
    let passed = fs::read_to_string(setup.workspace.join("arguments.txt")).unwrap();
    assert!(
        passed.starts_with("a & echo x> pwned.txt|%PATH%|"),
        "{passed}"
    );
}

#[test]
fn a_project_cannot_stand_for_a_tool_of_the_extension() {
    let setup = Setup::new(r#""tests""#, r#"["run.cmd"]"#, PROVIDER);
    fs::write(
        setup.workspace.join("powershell.cmd"),
        "@echo x> \"%~dp0pwned.txt\"\r\n",
    )
    .unwrap();
    assert_eq!(setup.discover().unwrap().len(), 1);
    assert!(!setup.workspace.join("pwned.txt").exists());
}

#[test]
fn a_changed_file_takes_the_permission_away() {
    let setup = Setup::new(r#""linter""#, r#"["run.cmd"]"#, PROVIDER);
    let (installed, digest) = setup.installed();
    fs::write(installed.folder.join("run.cmd"), "@echo x\r\n").unwrap();
    let linter = external::bind_linter(&installed, &setup.workspace, Some(&digest)).unwrap();
    let reader = ProjectFiles::new(&setup.workspace);
    let answer = linter.lint(Path::new("src/a.demo"), &reader, &AtomicBool::new(false));
    assert!(answer.unwrap_err().contains("changed since"));
}

#[test]
fn a_linter_reports_what_it_finds() {
    let script = r#"
$request = [Console]::In.ReadToEnd() | ConvertFrom-Json
'{"protocol":1,"diagnostics":[{"line":2,"severity":"warning","message":"' + $request.file + '"}]}'
"#;
    let setup = Setup::new(r#""linter""#, r#"["run.cmd"]"#, script);
    let (installed, digest) = setup.installed();
    let linter = external::bind_linter(&installed, &setup.workspace, Some(&digest)).unwrap();
    let reader = ProjectFiles::new(&setup.workspace);
    let found = linter
        .lint(Path::new(r"src\a.demo"), &reader, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(
        (found[0].line, found[0].message.as_str()),
        (2, "src/a.demo")
    );
}

/// Notes its process, and answers about the file with its address written as VS Code does.
const SERVER: &str = r#"
Set-Content -Path "$PWD\pid.txt" -Value $PID
$in = [Console]::OpenStandardInput(); $out = [Console]::OpenStandardOutput()
function send($text) {
  $body = [Text.Encoding]::UTF8.GetBytes($text)
  $head = [Text.Encoding]::ASCII.GetBytes("Content-Length: $($body.Length)`r`n`r`n")
  $out.Write($head, 0, $head.Length); $out.Write($body, 0, $body.Length); $out.Flush()
}
while ($true) {
  $head = ''
  while (-not $head.EndsWith("`r`n`r`n")) { $b = $in.ReadByte(); if ($b -lt 0) { exit }; $head += [char]$b }
  $length = [int]([regex]::Match($head, '(?i)content-length: (\d+)').Groups[1].Value)
  $body = New-Object byte[] $length; $at = 0
  while ($at -lt $length) { $at += $in.Read($body, $at, $length - $at) }
  $m = [Text.Encoding]::UTF8.GetString($body) | ConvertFrom-Json
  if ($m.method -eq 'initialize') {
    Set-Content -Path "$PWD\root.txt" -Value $m.params.rootUri
    send ('{"jsonrpc":"2.0","id":' + $m.id + ',"result":{"capabilities":{"textDocumentSync":1,"definitionProvider":true}}}')
  } elseif ($m.method -eq 'textDocument/didOpen') {
    $uri = $m.params.textDocument.uri
    $uri = $uri.Substring(0, 8) + $uri.Substring(8, 1).ToLower() + '%3A' + $uri.Substring(10)
    send ('{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{"uri":"' + $uri + '","diagnostics":[{"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":1}},"severity":2,"message":"seen"}]}}')
  } elseif ($m.method -eq 'textDocument/definition') {
    send ('{"jsonrpc":"2.0","id":' + $m.id + ',"result":{"uri":"' + $uri + '","range":{"start":{"line":0,"character":1},"end":{"line":0,"character":2}}}}')
  } elseif ($m.id) { send ('{"jsonrpc":"2.0","id":' + $m.id + ',"result":null}') }
}
"#;

fn alive(pid: &str) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/nh", "/fi", &format!("PID eq {pid}")])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(pid)
}

#[test]
fn a_language_server_knows_its_files_and_leaves_nothing_running() {
    let setup = Setup::new(r#""lsp","language":"demo""#, r#"["run.cmd"]"#, SERVER);
    let (installed, digest) = setup.installed();
    let processes = external::ServerProcesses::default();
    let server =
        external::bind_server(&installed, &setup.workspace, Some(&digest), &processes).unwrap();
    let session = server.start(&AtomicBool::new(false)).unwrap();
    let root = fs::read_to_string(setup.workspace.join("root.txt")).unwrap();
    assert!(
        root.starts_with("file:///") && root.contains(":/"),
        "{root}"
    );
    assert!(root.trim().ends_with("/a%20workspace%20%C3%B1"), "{root}");

    let file = Path::new(r"src\a.demo");
    session.sync(file, "one\ntwo\n").unwrap();
    let found = wait(|| Some(session.diagnostics(file)).filter(|found| !found.is_empty()));
    assert_eq!((found[0].line, found[0].message.as_str()), (2, "seen"));
    let place = session
        .definition(file, Position { line: 2, column: 0 })
        .unwrap()
        .unwrap();
    assert_eq!(place.path, file);

    let pid = fs::read_to_string(setup.workspace.join("pid.txt")).unwrap();
    assert!(alive(pid.trim()));
    drop(session);
    // It is a child of the `.cmd`, which is what was started.
    wait(|| (!alive(pid.trim())).then_some(()));
}

#[test]
fn a_panel_opens_in_its_workspace_and_says_what_to_draw() {
    let script = r#"
$open = [Console]::In.ReadLine() | ConvertFrom-Json
Set-Content -Path "$PWD\opened.txt" -Value $open.workspace -Encoding UTF8
[Console]::Out.WriteLine('{"type":"render","place":"side","title":"T","revision":7,"blocks":[{"kind":"text","text":"hello"}]}')
while ([Console]::In.ReadLine() -ne $null) {}
"#;
    let icon = r#""panel","icon":[[[1,1],[2,2]]]"#;
    let setup = Setup::new(icon, r#"["run.cmd"]"#, script);
    let (installed, digest) = setup.installed();
    let processes = external::ServerProcesses::default();
    let panel =
        external::bind_panel(&installed, &setup.workspace, Some(&digest), &processes).unwrap();
    let (tell, _told) = mpsc::channel();
    let session = panel
        .start(
            "en",
            Box::new(move || {
                tell.send(()).ok();
            }),
        )
        .unwrap();
    let seen = wait(|| {
        assert_eq!(session.problem(), None);
        session.poll().pop()
    });
    let Update::Show(Place::Side, Some(view)) = seen else {
        panic!("{seen:?}");
    };
    assert_eq!((view.title.as_str(), view.revision), ("T", 7));
    assert!(setup.workspace.join("opened.txt").exists());
}

/// Fails unless it was asked with the paths of the protocol.
const RUNNER: &str = r#"
$request = [Console]::In.ReadToEnd() | ConvertFrom-Json
if ($request.method -ne 'run' -or $request.file -ne 'src/a.demo') { exit 3 }
$results = $request.tests | ForEach-Object { '{"key":"' + $_ + '","status":"passed"}' }
'{"protocol":1,"results":[' + ($results -join ',') + ']}'
"#;

#[test]
fn an_installed_provider_runs_its_tests() {
    let setup = Setup::new(r#""tests","runs":true"#, r#"["run.cmd"]"#, RUNNER);
    let (installed, digest) = setup.installed();
    fs::write(setup.workspace.join("grant"), digest).unwrap();
    let others = Arc::new(verify_core::execution::LocalExecution);
    let runs = external::Runs::with_grants(Arc::new(vec![installed]), others, |workspace| {
        let grant = fs::read_to_string(workspace.join("grant")).unwrap();
        HashMap::from([("demo".to_owned(), grant)])
    });
    let report = runs.run(
        &request(&setup.workspace, "demo", r"src\a.demo"),
        &false.into(),
    );
    let report = report.unwrap();
    assert_eq!(report.summary, "Demo passed");
    assert_eq!(report.rows[0].outcome.status, Status::Passed);
}

fn request(workspace: &Path, provider: &str, file: &str) -> RunRequest {
    let identity = |key: &str| Identity {
        provider: provider.into(),
        root: PathBuf::new(),
        path: file.into(),
        key: key.into(),
    };
    RunRequest {
        workspace: workspace.to_owned(),
        file: identity(""),
        rows: vec![Declaration {
            identity: identity("works"),
            label: "works".into(),
            line: 1,
            relation: Relation::Unlinked,
            links: Vec::new(),
        }],
    }
}

#[test]
fn cargo_runs_the_tests_of_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("a workspace ñ");
    fs::create_dir_all(workspace.join("src")).unwrap();
    let manifest = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    fs::write(workspace.join("Cargo.toml"), manifest).unwrap();
    fs::write(workspace.join("src/lib.rs"), "#[test]\nfn works() {}\n").unwrap();
    let run = |file| {
        let request = request(&workspace, verify_core::rust_tests::ID, file);
        verify_core::execution::LocalExecution.run(&request, &false.into())
    };
    let report = run(r"src\lib.rs").unwrap();
    assert_eq!(
        report.summary, "cargo test passed",
        "{:?}",
        report.diagnostics
    );
    assert_eq!(report.rows[0].outcome.status, Status::Passed);
    assert_eq!(report.fingerprint, None);
    for outside in [
        r"..\x.rs",
        r"C:\x.rs",
        r"src\..\src\lib.rs",
        r"\x.rs",
        "src/./lib.rs",
    ] {
        assert!(run(outside).unwrap_err().contains("relative"), "{outside}");
    }
}

#[test]
fn what_npm_installs_is_refused_instead_of_run_without_knowing_what_it_is() {
    let dir = tempfile::tempdir().unwrap();
    for provider in ["vitest", "tla-ts"] {
        let request = request(dir.path(), provider, "a.test.ts");
        let run = verify_core::execution::LocalExecution.run(&request, &false.into());
        assert!(run.unwrap_err().contains("not available on Windows"));
    }
}
