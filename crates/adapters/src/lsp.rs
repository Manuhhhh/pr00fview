//! A language server client: JSON-RPC over the stdio of a process in its own group. The
//! caller owns permission; a process group is not a sandbox. Everything read from the
//! server is bounded, and its failures become a reported problem.

use std::{
    collections::HashMap,
    ffi::OsString,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        process::CommandExt,
    },
    path::{Component, Path, PathBuf},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use pr00fview_core::domain::completion::Completion;
use pr00fview_core::{
    domain::diagnostic::{Diagnostic, Severity},
    ports::lsp::{LanguageSession, Location, Position, Renamed, SyncError},
};
use serde_json::{Value, json};

const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_HEADER_BYTES: u64 = 4 * 1024;
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
const MAX_DIAGNOSTICS: usize = 1_000;
const MAX_MESSAGE_CHARS: usize = 2_000;
const MAX_COMPLETIONS: usize = 2000;
const MAX_HOVER_CHARS: usize = 4_000;
const STDERR_KEPT: usize = 2 * 1024;
/// Messages waiting to be written: a server that stops reading is not buffered forever.
const OUTBOX: usize = 256;
/// How long a stopping server has to leave by itself.
const GRACE: Duration = Duration::from_millis(100);
const POLL: Duration = Duration::from_millis(10);

/// What to run and how long to wait for it.
pub(crate) struct Launch {
    pub name: String,
    pub language: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub workspace: PathBuf,
    pub handshake: Duration,
    pub request: Duration,
}

struct Document {
    text: String,
    version: i64,
    diagnostics: Vec<Diagnostic>,
}

pub(crate) type Pipes = (Option<ChildStdin>, Option<ChildStdout>, Option<ChildStderr>);

/// The process of one server, until whoever kills it first reaps it.
pub(crate) type Process = Arc<Mutex<Option<Child>>>;

#[derive(Default)]
struct Registry {
    closed: bool,
    processes: Vec<Process>,
}

/// Every server process started with it. It is owned apart from the sessions, so the
/// processes can be killed when nothing can reach or drop a session any more.
#[derive(Clone, Default)]
pub struct ServerProcesses(Arc<Mutex<Registry>>);

impl ServerProcesses {
    /// Kills every server and its process group before returning, and refuses to start
    /// more: the app is closing.
    pub fn kill_all(&self) {
        let mut registry = lock(&self.0);
        registry.closed = true;
        registry.processes.drain(..).for_each(|p| end(&p));
    }

    /// Spawns and registers in one step, so no process is missed by `kill_all`.
    pub(crate) fn spawn(&self, command: &mut Command) -> io::Result<(Pipes, Process)> {
        let mut registry = lock(&self.0);
        if registry.closed {
            return Err(io::Error::other("the app is closing"));
        }
        let mut child = command.spawn()?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        registry.processes.retain(|p| lock(p).is_some());
        let process: Process = Arc::new(Mutex::new(Some(child)));
        registry.processes.push(process.clone());
        Ok((pipes, process))
    }
}

/// Kills and reaps, holding the lock: a concurrent caller returns only once it is done,
/// and nobody signals a reaped, reusable id.
pub(crate) fn end(process: &Process) {
    let mut slot = lock(process);
    if let Some(mut child) = slot.take() {
        kill_group(&child);
        child.wait().ok();
    }
}

#[derive(Default)]
struct State {
    next: u64,
    /// Of the last text sent, across files and reopenings.
    version: i64,
    pending: HashMap<u64, SyncSender<Result<Value, String>>>,
    /// The open files, by absolute path.
    documents: HashMap<PathBuf, Document>,
    problem: Option<String>,
    stopped: bool,
}

struct Shared {
    name: String,
    root: PathBuf,
    state: Mutex<State>,
    /// Kept unreaped until `stop`, so its group id cannot be reused before it is killed.
    child: Process,
    outbox: SyncSender<Vec<u8>>,
    stderr: Mutex<Vec<u8>>,
    /// The server closed its output.
    silent: AtomicBool,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn kill_group(child: &Child) {
    // SAFETY: The child leads its own group and is not reaped yet, so the id is its own.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
}

impl Shared {
    fn send(&self, mut message: Value) -> Result<(), String> {
        message["jsonrpc"] = "2.0".into();
        let body = message.to_string();
        let framed = format!("Content-Length: {}\r\n\r\n{body}", body.len());
        self.outbox
            .try_send(framed.into_bytes())
            .map_err(|_| format!("{}: the server is not reading", self.name))
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(json!({ "method": method, "params": params }))
    }

    /// Records why the server is no longer usable, once, and kills it.
    fn fail(&self, reason: &str) {
        let tail = String::from_utf8_lossy(&lock(&self.stderr))
            .trim()
            .to_owned();
        let mut state = lock(&self.state);
        if state.stopped || state.problem.is_some() {
            return;
        }
        let mut problem = format!("{}: {reason}", self.name);
        if !tail.is_empty() {
            let skip = tail.chars().count().saturating_sub(300);
            problem.push_str(" — ");
            problem.extend(tail.chars().skip(skip));
        }
        state.problem = Some(problem);
        state.pending.clear();
        state
            .documents
            .values_mut()
            .for_each(|d| d.diagnostics.clear());
        drop(state);
        if let Some(child) = lock(&self.child).as_ref() {
            kill_group(child);
        }
    }

    fn usable(&self, state: &State) -> Result<(), String> {
        match &state.problem {
            Some(problem) => Err(problem.clone()),
            None if state.stopped => Err(format!("{} stopped", self.name)),
            None => Ok(()),
        }
    }

    fn request(
        &self,
        method: &str,
        params: Value,
        limit: Duration,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        let (answer, answered) = mpsc::sync_channel(1);
        let id = {
            let mut state = lock(&self.state);
            self.usable(&state)?;
            state.next += 1;
            let id = state.next;
            state.pending.insert(id, answer);
            id
        };
        if let Err(error) = self.send(json!({ "id": id, "method": method, "params": params })) {
            lock(&self.state).pending.remove(&id);
            return Err(error);
        }
        let start = Instant::now();
        let give_up = loop {
            match answered.recv_timeout(POLL) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(self
                        .usable(&lock(&self.state))
                        .err()
                        .unwrap_or_else(|| format!("{} stopped", self.name)));
                }
                Err(RecvTimeoutError::Timeout) if cancel.load(Ordering::Relaxed) => {
                    break "cancelled";
                }
                Err(RecvTimeoutError::Timeout) if start.elapsed() >= limit => break "timed out",
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        lock(&self.state).pending.remove(&id);
        self.notify("$/cancelRequest", json!({ "id": id })).ok();
        Err(format!("{} {give_up}", self.name))
    }

    /// One message from the server.
    fn receive(&self, message: Value) {
        let method = message["method"].as_str();
        match (method, message.get("id")) {
            (Some(method), Some(id)) => self.serve(method, id, &message["params"]),
            (Some("textDocument/publishDiagnostics"), None) => self.publish(&message["params"]),
            (Some(_), None) => {}
            (None, Some(id)) => {
                let Some(waiting) = id
                    .as_u64()
                    .and_then(|id| lock(&self.state).pending.remove(&id))
                else {
                    return;
                };
                let result = match message.get("error").filter(|e| !e.is_null()) {
                    Some(error) => {
                        let why = error["message"].as_str().unwrap_or("request failed");
                        let why: String = why.chars().take(MAX_MESSAGE_CHARS).collect();
                        Err(format!("{}: {why}", self.name))
                    }
                    None => Ok(message["result"].clone()),
                };
                waiting.send(result).ok();
            }
            (None, None) => self.fail("invalid message"),
        }
    }

    /// A request of the server. Every one is answered: an ignored one stalls real servers.
    fn serve(&self, method: &str, id: &Value, params: &Value) {
        let result = match method {
            "workspace/configuration" => {
                let items = params["items"].as_array().map_or(0, Vec::len).min(1_000);
                Some(Value::Array(vec![Value::Null; items]))
            }
            "workspace/workspaceFolders" => Some(self.folders()),
            "workspace/applyEdit" => Some(json!({ "applied": false })),
            "client/registerCapability"
            | "client/unregisterCapability"
            | "window/workDoneProgress/create"
            | "window/showMessageRequest" => Some(Value::Null),
            _ => None,
        };
        let reply = match result {
            Some(result) => json!({ "id": id, "result": result }),
            None => {
                json!({ "id": id, "error": { "code": -32601, "message": "method not found" } })
            }
        };
        self.send(reply).ok();
    }

    fn folders(&self) -> Value {
        let name = self.root.file_name().unwrap_or_default().to_string_lossy();
        json!([{ "uri": uri(&self.root), "name": name }])
    }

    fn publish(&self, params: &Value) {
        let Some(path) = params["uri"].as_str().and_then(path_of) else {
            return;
        };
        let mut state = lock(&self.state);
        // Only about what we opened, and not about a text already replaced.
        let Some(document) = state.documents.get_mut(&path) else {
            return;
        };
        if params["version"]
            .as_i64()
            .is_some_and(|version| version < document.version)
        {
            return;
        }
        match findings(&self.name, &params["diagnostics"]) {
            Some(found) => document.diagnostics = found,
            None => {
                drop(state);
                self.fail("invalid message: malformed diagnostics");
            }
        }
    }

    fn stop(&self) {
        {
            let mut state = lock(&self.state);
            if std::mem::replace(&mut state.stopped, true) {
                return;
            }
            state.next += 1;
            let id = state.next;
            state.pending.clear();
            state.documents.clear();
            drop(state);
            self.send(json!({ "id": id, "method": "shutdown" })).ok();
            self.send(json!({ "method": "exit" })).ok();
        }
        let start = Instant::now();
        while !self.silent.load(Ordering::Acquire) && start.elapsed() < GRACE {
            thread::sleep(POLL);
        }
        end(&self.child);
    }
}

fn findings(source: &str, listed: &Value) -> Option<Vec<Diagnostic>> {
    let mut found = listed
        .as_array()?
        .iter()
        .take(MAX_DIAGNOSTICS)
        .map(|item| {
            let line = item["range"]["start"]["line"].as_u64()?;
            let message = item["message"].as_str()?;
            let at = |end: &str, key: &str| usize::try_from(item["range"][end][key].as_u64()?).ok();
            let columns = at("start", "character").zip(at("end", "character"));
            let ends_here = item["range"]["end"]["line"].as_u64() == Some(line);
            Some(Diagnostic {
                columns: columns.map(|(from, to)| (from, if ends_here { to } else { usize::MAX })),
                line: usize::try_from(line).ok()?.saturating_add(1),
                severity: match item["severity"].as_u64() {
                    Some(2) => Severity::Warning,
                    Some(3 | 4) => Severity::Info,
                    _ => Severity::Error,
                },
                message: message.chars().take(MAX_MESSAGE_CHARS).collect(),
                source: source.to_owned(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    found.sort_by_key(|d| (d.line, d.severity));
    Some(found)
}

/// One framed message; `None` at the end of the output.
fn read_message(output: &mut impl BufRead) -> Result<Option<Value>, &'static str> {
    let mut length = None;
    let mut header = 0;
    loop {
        let mut line = Vec::new();
        let read = output
            .by_ref()
            .take(MAX_HEADER_BYTES)
            .read_until(b'\n', &mut line)
            .map_err(|_| "cannot be read")?;
        if read == 0 && header == 0 {
            return Ok(None);
        }
        header += read as u64;
        if header > MAX_HEADER_BYTES || !line.ends_with(b"\n") {
            return Err("invalid message");
        }
        let line = std::str::from_utf8(&line).map_err(|_| "invalid message")?;
        if line.trim().is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or("invalid message")?;
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.trim().parse().map_err(|_| "invalid message")?);
        }
    }
    let length: usize = length.ok_or("invalid message")?;
    if length > MAX_MESSAGE_BYTES {
        return Err("message too long");
    }
    let mut body = vec![0; length];
    output
        .read_exact(&mut body)
        .map_err(|_| "invalid message")?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|_| "invalid message")
}

fn uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The absolute path a `file:` URI names.
fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let mut bytes = Vec::new();
    let mut input = rest.bytes();
    while let Some(byte) = input.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let digit = |d: Option<u8>| (d? as char).to_digit(16);
        let (high, low) = (digit(input.next())?, digit(input.next())?);
        bytes.push((high * 16 + low) as u8);
    }
    let path = PathBuf::from(OsString::from_vec(bytes));
    path.is_absolute().then_some(path)
}

fn line_of(text: &str, line: usize) -> &str {
    let found = text.split('\n').nth(line).unwrap_or("");
    found.strip_suffix('\r').unwrap_or(found)
}

/// UTF-16 units before byte `column` of `line`, as the protocol counts.
fn units(line: &str, column: usize) -> usize {
    line.char_indices()
        .take_while(|(at, c)| at + c.len_utf8() <= column)
        .map(|(_, c)| c.len_utf16())
        .sum()
}

/// The byte where UTF-16 unit `unit` of `line` starts.
fn byte_column(line: &str, unit: usize) -> usize {
    let mut seen = 0;
    for (at, c) in line.char_indices() {
        seen += c.len_utf16();
        if seen > unit {
            return at;
        }
    }
    line.len()
}

/// `text` with the protocol's `edits` made; `None` when they do not fit it.
fn edited(text: &str, edits: &Value) -> Option<String> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let offset = |place: &Value| {
        let line = usize::try_from(place["line"].as_u64()?).ok()?;
        let unit = usize::try_from(place["character"].as_u64()?).ok()?;
        let start = *starts.get(line)?;
        Some(start + byte_column(line_of(text, line), unit))
    };
    let mut spans = edits
        .as_array()?
        .iter()
        .map(|edit| {
            let start = offset(&edit["range"]["start"])?;
            let end = offset(&edit["range"]["end"])?;
            Some((start, end, edit["newText"].as_str()?))
        })
        .collect::<Option<Vec<_>>>()?;
    spans.sort_by_key(|span| (span.0, span.1));
    let mut out = String::new();
    let mut done = 0;
    for (start, end, new) in spans {
        out.push_str(text.get(done..start)?);
        text.get(start..end)?;
        out.push_str(new);
        done = end;
    }
    out.push_str(&text[done..]);
    Some(out)
}

/// The suggestions of an answer, in the order the server ranks them.
fn completions(answer: &Value) -> Vec<Completion> {
    let listed = answer.as_array().or_else(|| answer["items"].as_array());
    let mut items: Vec<_> = listed
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let label = item["label"].as_str()?;
            let insert = item["textEdit"]["newText"]
                .as_str()
                .or_else(|| item["insertText"].as_str())
                .unwrap_or(label);
            let rank = item["sortText"].as_str().unwrap_or(label);
            Some((
                rank,
                Completion {
                    label: label.to_owned(),
                    insert: insert.to_owned(),
                    detail: item["detail"]
                        .as_str()
                        .map(|d| d.chars().take(80).collect()),
                },
            ))
        })
        .collect();
    items.sort_by(|a, b| a.0.cmp(b.0));
    items
        .into_iter()
        .take(MAX_COMPLETIONS)
        .map(|(_, item)| item)
        .collect()
}

/// The text of the parts of a hover answer.
fn hover_text(contents: &Value) -> String {
    match contents {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .map(hover_text)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        part => part["value"].as_str().unwrap_or_default().to_owned(),
    }
}

pub(crate) struct Session {
    shared: Arc<Shared>,
    language: String,
    request: Duration,
    renames: bool,
}

impl Session {
    pub(crate) fn start(
        launch: Launch,
        processes: &ServerProcesses,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        let name = launch.name.clone();
        if cancel.load(Ordering::Relaxed) {
            return Err(format!("{name} cancelled"));
        }
        let failed = |e: io::Error| format!("{name} could not start: {e}");
        let root = fs::canonicalize(&launch.workspace).map_err(failed)?;
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .current_dir(&root)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (pipes, process) = processes.spawn(&mut command).map_err(failed)?;
        let (outbox, queued) = mpsc::sync_channel::<Vec<u8>>(OUTBOX);
        let shared = Arc::new(Shared {
            name: name.clone(),
            root,
            state: Mutex::default(),
            child: process,
            outbox,
            stderr: Mutex::default(),
            silent: AtomicBool::new(false),
        });
        // From here on dropping the session kills what was started.
        let mut session = Self {
            shared,
            language: launch.language,
            request: launch.request,
            renames: false,
        };
        let (Some(mut input), Some(output), Some(mut errors)) = pipes else {
            return Err(format!("{name} could not start: no pipes"));
        };
        let writer: Weak<Shared> = Arc::downgrade(&session.shared);
        thread::Builder::new()
            .spawn(move || {
                for message in queued {
                    if input
                        .write_all(&message)
                        .and_then(|()| input.flush())
                        .is_err()
                    {
                        if let Some(shared) = writer.upgrade() {
                            shared.fail("the server closed its input");
                        }
                        break;
                    }
                }
            })
            .map_err(failed)?;
        let (drained, stderr_done) = mpsc::sync_channel::<()>(1);
        let kept = session.shared.clone();
        thread::Builder::new()
            .spawn(move || {
                let mut chunk = [0; 1024];
                while let Ok(read @ 1..) = errors.read(&mut chunk) {
                    let mut tail = lock(&kept.stderr);
                    tail.extend_from_slice(&chunk[..read]);
                    let extra = tail.len().saturating_sub(STDERR_KEPT);
                    tail.drain(..extra);
                }
                drained.send(()).ok();
            })
            .map_err(failed)?;
        let reader = session.shared.clone();
        thread::Builder::new()
            .spawn(move || {
                let mut output = BufReader::new(output);
                let why = loop {
                    match read_message(&mut output) {
                        Ok(Some(message)) => reader.receive(message),
                        Ok(None) => break "the server exited",
                        Err(why) => break why,
                    }
                };
                // Its last words explain the exit better than the closed pipe.
                stderr_done.recv_timeout(GRACE).ok();
                reader.fail(why);
                reader.silent.store(true, Ordering::Release);
            })
            .map_err(failed)?;
        let shared = &session.shared;
        let capabilities = json!({
            "general": { "positionEncodings": ["utf-16"] },
            "textDocument": {
                "synchronization": { "didSave": true },
                "publishDiagnostics": { "versionSupport": true },
                "hover": { "contentFormat": ["plaintext", "markdown"] },
                "definition": { "linkSupport": true },
                "completion": { "completionItem": { "snippetSupport": false } },
                "rename": {},
            },
            "workspace": {
                "configuration": true,
                "workspaceFolders": true,
                "workspaceEdit": { "documentChanges": true },
            },
            "window": { "workDoneProgress": true },
        });
        let params = json!({
            "processId": std::process::id(),
            "rootUri": uri(&shared.root),
            "workspaceFolders": shared.folders(),
            "capabilities": capabilities,
        });
        let answer = shared.request("initialize", params, launch.handshake, cancel)?;
        let renames = &answer["capabilities"]["renameProvider"];
        let renames = renames.as_bool().unwrap_or_else(|| renames.is_object());
        shared.notify("initialized", json!({}))?;
        session.renames = renames;
        Ok(session)
    }

    fn absolute(&self, file: &Path) -> PathBuf {
        self.shared.root.join(file)
    }

    /// The protocol's position parameters for a place in an open file.
    fn place(&self, file: &Path, at: Position) -> Result<Value, String> {
        let path = self.absolute(file);
        let state = lock(&self.shared.state);
        self.shared.usable(&state)?;
        let document = state
            .documents
            .get(&path)
            .ok_or_else(|| format!("{}: {} is not open", self.shared.name, file.display()))?;
        let line = at.line.saturating_sub(1);
        let character = units(line_of(&document.text, line), at.column);
        Ok(json!({
            "textDocument": { "uri": uri(&path) },
            "position": { "line": line, "character": character },
        }))
    }

    fn ask(&self, method: &str, file: &Path, at: Position) -> Result<Value, String> {
        let params = self.place(file, at)?;
        self.shared
            .request(method, params, self.request, &AtomicBool::new(false))
    }

    /// The files of a workspace edit, as they would read. A change outside the workspace,
    /// or to which files exist, refuses the whole edit.
    fn renamed(&self, edit: &Value) -> Result<Vec<Renamed>, String> {
        let refused = |why: &str| format!("{}: {why}", self.shared.name);
        let mut files: Vec<(&str, &Value)> = Vec::new();
        if let Some(changes) = edit["documentChanges"].as_array() {
            for change in changes {
                let uri = change["textDocument"]["uri"]
                    .as_str()
                    .ok_or_else(|| refused("the rename would create or move files"))?;
                files.push((uri, &change["edits"]));
            }
        } else if let Some(changes) = edit["changes"].as_object() {
            files.extend(changes.iter().map(|(uri, edits)| (uri.as_str(), edits)));
        }
        files
            .into_iter()
            .map(|(uri, edits)| {
                let named = path_of(uri).ok_or_else(|| refused("invalid rename answer"))?;
                let real = fs::canonicalize(&named).unwrap_or_else(|_| named.clone());
                let path = real
                    .strip_prefix(&self.shared.root)
                    .ok()
                    .filter(|p| p.components().all(|c| matches!(c, Component::Normal(_))))
                    .ok_or_else(|| refused("the rename reaches outside the workspace"))?
                    .to_owned();
                let open = lock(&self.shared.state)
                    .documents
                    .get(&real)
                    .map(|d| d.text.clone());
                let before = open
                    .or_else(|| {
                        let small = fs::metadata(&real)
                            .is_ok_and(|m| m.is_file() && m.len() <= MAX_TEXT_BYTES as u64);
                        small.then(|| fs::read_to_string(&real).ok()).flatten()
                    })
                    .ok_or_else(|| refused("a file to rename in cannot be read"))?;
                let after =
                    edited(&before, edits).ok_or_else(|| refused("invalid rename answer"))?;
                Ok(Renamed {
                    path,
                    before,
                    after,
                })
            })
            .collect()
    }

    /// A target in the protocol's terms. Only files inside the workspace are ever read.
    fn location(&self, target: &Value) -> Option<Location> {
        let (uri, range) = match target["targetUri"].as_str() {
            Some(uri) => (uri, &target["targetSelectionRange"]),
            None => (target["uri"].as_str()?, &target["range"]),
        };
        let line = usize::try_from(range["start"]["line"].as_u64()?).ok()?;
        let unit = usize::try_from(range["start"]["character"].as_u64()?).ok()?;
        let named = path_of(uri)?;
        let real = fs::canonicalize(&named).unwrap_or_else(|_| named.clone());
        let inside = real
            .strip_prefix(&self.shared.root)
            .ok()
            .filter(|p| p.components().all(|c| matches!(c, Component::Normal(_))));
        let at = |column| Position {
            line: line.saturating_add(1),
            column,
        };
        let Some(relative) = inside else {
            return Some(Location {
                path: real,
                at: at(0),
            });
        };
        let open = lock(&self.shared.state)
            .documents
            .get(&real)
            .map(|d| d.text.clone());
        let text = open.or_else(|| {
            let small =
                fs::metadata(&real).is_ok_and(|m| m.is_file() && m.len() <= MAX_TEXT_BYTES as u64);
            small.then(|| fs::read_to_string(&real).ok()).flatten()
        });
        let column = text.map_or(0, |text| byte_column(line_of(&text, line), unit));
        Some(Location {
            path: relative.to_owned(),
            at: at(column),
        })
    }
}

impl LanguageSession for Session {
    fn sync(&self, file: &Path, text: &str) -> Result<(), SyncError> {
        let path = self.absolute(file);
        let mut state = lock(&self.shared.state);
        self.shared.usable(&state).map_err(SyncError::Refused)?;
        if text.len() > MAX_TEXT_BYTES {
            return Err(SyncError::Refused(format!(
                "{}: {} is too long to send",
                self.shared.name,
                file.display()
            )));
        }
        let uri = uri(&path);
        // Never restarts, so a late publish about an earlier opening reads as old.
        let version = state.version + 1;
        // Nothing is recorded unless it was queued for the server.
        let busy = |_| SyncError::Busy;
        match state.documents.get_mut(&path) {
            Some(document) if document.text == text => return Ok(()),
            Some(document) => {
                let params = json!({
                    "textDocument": { "uri": uri, "version": version },
                    "contentChanges": [{ "text": text }],
                });
                self.shared
                    .notify("textDocument/didChange", params)
                    .map_err(busy)?;
                document.version = version;
                document.text = text.to_owned();
            }
            None => {
                let params = json!({ "textDocument": {
                    "uri": uri, "languageId": self.language, "version": version, "text": text,
                } });
                self.shared
                    .notify("textDocument/didOpen", params)
                    .map_err(busy)?;
                let document = Document {
                    text: text.to_owned(),
                    version,
                    diagnostics: Vec::new(),
                };
                state.documents.insert(path, document);
            }
        }
        state.version = version;
        Ok(())
    }

    fn saved(&self, file: &Path) {
        let path = self.absolute(file);
        if lock(&self.shared.state).documents.contains_key(&path) {
            let params = json!({ "textDocument": { "uri": uri(&path) } });
            self.shared.notify("textDocument/didSave", params).ok();
        }
    }

    fn close(&self, file: &Path) {
        let path = self.absolute(file);
        if lock(&self.shared.state).documents.remove(&path).is_some() {
            let params = json!({ "textDocument": { "uri": uri(&path) } });
            self.shared.notify("textDocument/didClose", params).ok();
        }
    }

    fn diagnostics(&self, file: &Path) -> Vec<Diagnostic> {
        lock(&self.shared.state)
            .documents
            .get(&self.absolute(file))
            .map(|d| d.diagnostics.clone())
            .unwrap_or_default()
    }

    fn problem(&self) -> Option<String> {
        lock(&self.shared.state).problem.clone()
    }

    fn hover(&self, file: &Path, at: Position) -> Result<Option<String>, String> {
        let answer = self.ask("textDocument/hover", file, at)?;
        let text: String = hover_text(&answer["contents"])
            .trim()
            .chars()
            .take(MAX_HOVER_CHARS)
            .collect();
        Ok((!text.is_empty()).then_some(text))
    }

    fn definition(&self, file: &Path, at: Position) -> Result<Option<Location>, String> {
        let answer = self.ask("textDocument/definition", file, at)?;
        let target = match &answer {
            Value::Array(targets) => targets.first(),
            Value::Null => None,
            one => Some(one),
        };
        match target {
            None => Ok(None),
            Some(target) => self
                .location(target)
                .map(Some)
                .ok_or_else(|| format!("{}: invalid definition answer", self.shared.name)),
        }
    }

    fn completion(&self, file: &Path, at: Position) -> Result<Vec<Completion>, String> {
        let answer = self.ask("textDocument/completion", file, at)?;
        Ok(completions(&answer))
    }

    fn renames(&self) -> bool {
        self.renames
    }

    fn rename(&self, file: &Path, at: Position, name: &str) -> Result<Vec<Renamed>, String> {
        let mut params = self.place(file, at)?;
        params["newName"] = json!(name);
        let answer = self.shared.request(
            "textDocument/rename",
            params,
            self.request,
            &AtomicBool::new(false),
        )?;
        self.renamed(&answer)
    }

    fn stop(&self) {
        self.shared.stop();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stop();
    }
}
