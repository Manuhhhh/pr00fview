//! A named pipe that belongs to the user and that no other computer can reach.

use super::Env;
use crate::{
    platform::{system_error, user, with_rules},
    sha256::sha256_hex,
};
use std::{
    ffi::OsString,
    fs, io,
    net::Shutdown,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY,
            ERROR_PIPE_CONNECTED, HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, HLOCAL, LocalFree,
            SetHandleInformation, WAIT_OBJECT_0,
        },
        Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo,
                SDDL_REVISION_1, SE_KERNEL_OBJECT,
            },
            GetTokenInformation, LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
            PSECURITY_DESCRIPTOR, PSID, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
        },
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile,
            SECURITY_IDENTIFICATION, WriteFile,
        },
        System::{
            Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
            },
            Threading::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CreateEventW, GetCurrentProcess,
                INFINITE, OpenProcessToken, SetEvent, WaitForMultipleObjects,
            },
        },
    },
    core::{HSTRING, PWSTR},
};

const BUFFER: u32 = 64 * 1024;
/// How long a window waits for its turn when many arrive at once.
const TURN: Duration = Duration::from_secs(2);

/// Where the service answers.
pub type Address = HSTRING;

/// Whether this program was started as administrator, whose terminals the others of the same
/// user must not reach.
fn elevated() -> io::Result<bool> {
    let mut token = HANDLE::default();
    let mut found = TOKEN_ELEVATION::default();
    // SAFETY: the own process is always valid; the token is closed once, by its owner; the
    // structure is the one this question fills.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let _token = OwnedHandle::from_raw_handle(token.0);
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut found).cast()),
            size_of_val(&found) as u32,
            &mut 0,
        )?;
    }
    Ok(found.TokenIsElevated != 0)
}

/// The pipe of this user, or one more when the runtime folder says so, as the tests do.
pub fn prepare(env: &Env) -> io::Result<Address> {
    let mut name = format!(r"\\.\pipe\pr00fview-{}", user()?);
    if elevated()? {
        name.push_str("-admin");
    }
    if let Some(folder) = env.get(&OsString::from("XDG_RUNTIME_DIR"))
        && Path::new(folder).is_absolute()
    {
        name.push('-');
        name.push_str(&sha256_hex(folder.as_encoded_bytes())[..16]);
    }
    Ok(name.into())
}

/// Only the user may open it; nor may, as administrator, what the user runs without being one.
fn rules() -> io::Result<String> {
    let user = user()?;
    let label = if elevated()? {
        "S:(ML;;NRNWNX;;;HI)"
    } else {
        ""
    };
    Ok(format!("O:{user}D:P(A;;FA;;;{user}){label}"))
}

struct Event(OwnedHandle);

impl Event {
    fn new() -> io::Result<Self> {
        // SAFETY: the call gives a new handle, which nobody else closes.
        unsafe {
            let event = CreateEventW(None, true, false, None).map_err(system_error)?;
            Ok(Self(OwnedHandle::from_raw_handle(event.0)))
        }
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

/// The two ways of a pipe.
#[derive(Clone, Copy)]
enum Way {
    In,
    Out,
}

struct Pipe {
    handle: OwnedHandle,
    /// Set once nothing else may go each way.
    ended: [Event; 2],
    timeouts: [AtomicU32; 2],
}

/// One end of a connection. Its copies share everything, and the other end sees it closed when
/// the last one is dropped.
pub struct Stream(Arc<Pipe>);

impl Stream {
    fn new(handle: OwnedHandle) -> io::Result<Self> {
        Ok(Self(Arc::new(Pipe {
            handle,
            ended: [Event::new()?, Event::new()?],
            timeouts: [AtomicU32::new(INFINITE), AtomicU32::new(INFINITE)],
        })))
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self(self.0.clone()))
    }

    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        for (event, other) in self.0.ended.iter().zip([Shutdown::Write, Shutdown::Read]) {
            if how != other {
                // SAFETY: the event is open while the pipe lives.
                unsafe { SetEvent(event.handle()) }.map_err(system_error)?;
            }
        }
        Ok(())
    }

    fn set_timeout(&self, way: Way, timeout: Option<Duration>) -> io::Result<()> {
        let limit = timeout.map_or(INFINITE, |t| {
            t.as_millis().min(u128::from(INFINITE - 1)) as u32
        });
        self.0.timeouts[way as usize].store(limit, Ordering::Relaxed);
        Ok(())
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.set_timeout(Way::In, timeout)
    }

    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.set_timeout(Way::Out, timeout)
    }

    /// Does `start` until it ends, the way is shut or its time is over. Both ways can be used
    /// at once, which a pipe opened without `FILE_FLAG_OVERLAPPED` does not allow.
    fn transfer(
        &self,
        way: Way,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> io::Result<usize> {
        let pipe = HANDLE(self.0.handle.as_raw_handle());
        let ended = &self.0.ended[way as usize];
        // SAFETY: the event is open.
        if unsafe { WaitForMultipleObjects(&[ended.handle()], false, 0) } == WAIT_OBJECT_0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let done = Event::new()?;
        let mut asked = OVERLAPPED {
            hEvent: done.handle(),
            ..OVERLAPPED::default()
        };
        match start(pipe, &mut asked) {
            Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => return Err(system_error(e)),
            _ => {}
        }
        let limit = self.0.timeouts[way as usize].load(Ordering::Relaxed);
        let mut moved = 0;
        // SAFETY: the handles are open. The last call only returns once the system no longer
        // uses `asked` nor the buffer, whether it was cancelled or not.
        let (woken, result) = unsafe {
            let woken = WaitForMultipleObjects(&[done.handle(), ended.handle()], false, limit);
            if woken != WAIT_OBJECT_0 {
                let _ = CancelIoEx(pipe, Some(&asked));
            }
            (woken, GetOverlappedResult(pipe, &asked, &mut moved, true))
        };
        match result {
            Ok(()) => Ok(moved as usize),
            Err(e) if woken == WAIT_OBJECT_0 => Err(system_error(e)),
            Err(_) if woken.0 == WAIT_OBJECT_0.0 + 1 => Err(io::ErrorKind::BrokenPipe.into()),
            Err(_) => Err(io::ErrorKind::TimedOut.into()),
        }
    }
}

impl io::Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // SAFETY: `transfer` keeps `buffer` and `asked` until the system is done with them.
        let read = self.transfer(Way::In, |pipe, asked| unsafe {
            ReadFile(pipe, Some(buffer), None, Some(asked))
        });
        match read {
            // The other end is gone, or this one stopped reading.
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(0),
            read => read,
        }
    }
}

impl io::Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // SAFETY: as above.
        self.transfer(Way::Out, |pipe, asked| unsafe {
            WriteFile(pipe, Some(bytes), None, Some(asked))
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Refuses a pipe that someone else created with the name of this user's.
fn check_owner(pipe: &OwnedHandle) -> io::Result<()> {
    let (mut owner, mut descriptor) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: both results are valid until the descriptor is freed, once.
    let owner = unsafe {
        GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()
        .map_err(system_error)?;
        let owner = crate::platform::sid_text(owner);
        LocalFree(Some(HLOCAL(descriptor.0)));
        owner?
    };
    if owner == user()? {
        Ok(())
    } else {
        Err(io::Error::other(
            "The terminals of this user are being served by another one",
        ))
    }
}

/// Refuses, as administrator, a pipe created by a program that is not one: the system only lets
/// those with this level give it.
fn check_label(pipe: &OwnedHandle) -> io::Result<()> {
    let (mut descriptor, mut text) = (PSECURITY_DESCRIPTOR::default(), PWSTR::null());
    // SAFETY: the text is read before it is freed; each is freed once.
    let label = unsafe {
        GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            LABEL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()
        .map_err(system_error)?;
        let written = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            LABEL_SECURITY_INFORMATION,
            &mut text,
            None,
        );
        LocalFree(Some(HLOCAL(descriptor.0)));
        written.map_err(system_error)?;
        let label = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        label.map_err(io::Error::other)?
    };
    if label.contains(";;;HI)") {
        Ok(())
    } else {
        Err(io::Error::other(
            "The terminals of the administrator are being served by a program that is not one",
        ))
    }
}

pub fn connect(address: &Address) -> io::Result<Stream> {
    let open = || {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OVERLAPPED.0)
            // Whoever answers may know who asks, and not act as them.
            .security_qos_flags(SECURITY_IDENTIFICATION.0)
            .open(address.to_os_string())
    };
    let start = Instant::now();
    let opened = loop {
        match open() {
            // Another window took the one that was free.
            Err(e)
                if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) && start.elapsed() < TURN =>
            {
                // SAFETY: the text outlives the call.
                let _ = unsafe { WaitNamedPipeW(address, 50) };
            }
            opened => break opened,
        }
    };
    let pipe = OwnedHandle::from(opened?);
    check_owner(&pipe)?;
    if elevated()? {
        check_label(&pipe)?;
    }
    Stream::new(pipe)
}

pub struct Listener {
    address: Address,
    rules: String,
    /// The one the next window will open: there is always one, or it would find no service.
    next: Option<OwnedHandle>,
}

impl Listener {
    fn create(&self, first: bool) -> io::Result<OwnedHandle> {
        let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        with_rules(&self.rules, |attributes| {
            // SAFETY: the name and the attributes outlive the call, which gives a new handle or
            // an invalid one.
            unsafe {
                let pipe = CreateNamedPipeW(
                    &self.address,
                    mode,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    BUFFER,
                    BUFFER,
                    0,
                    Some(attributes),
                );
                if pipe.is_invalid() {
                    return Err(io::Error::last_os_error());
                }
                Ok(OwnedHandle::from_raw_handle(pipe.0))
            }
        })?
    }

    pub fn accept(&mut self) -> io::Result<Stream> {
        loop {
            let pipe = match self.next.take() {
                Some(pipe) => pipe,
                None => self.create(false)?,
            };
            let stream = Stream::new(pipe)?;
            // SAFETY: `transfer` keeps `asked` until the system is done with it.
            let connected = stream.transfer(Way::In, |pipe, asked| unsafe {
                ConnectNamedPipe(pipe, Some(asked)).or_else(|e| {
                    // It came before being waited for: nothing is left pending.
                    if e.code() == ERROR_PIPE_CONNECTED.to_hresult() {
                        SetEvent((*asked).hEvent)
                    } else {
                        Err(e)
                    }
                })
            });
            self.next = self.create(false).ok();
            match connected {
                Ok(_) => return Ok(stream),
                // It came and left.
                Err(e) if e.raw_os_error() == Some(ERROR_NO_DATA.0 as i32) => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// The right to be the only service: the system gives the first pipe of a name to one program,
/// and takes it back when that program ends, however it does.
pub struct Serving;

impl Serving {
    pub fn finish(self) -> io::Result<()> {
        Ok(())
    }
}

/// Takes the address of this user, or nothing when another service has it.
pub fn listen(env: &Env) -> io::Result<Option<(Listener, Serving)>> {
    let mut listener = Listener {
        address: prepare(env)?,
        rules: rules()?,
        next: None,
    };
    match listener.create(true) {
        Ok(pipe) => listener.next = Some(pipe),
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) => return Ok(None),
        Err(e) => return Err(e),
    }
    Ok(Some((listener, Serving)))
}

/// Starts a program that outlives this one and what this one belongs to.
pub fn spawn_apart(command: &mut Command, env: &Env) -> io::Result<Child> {
    let root = super::super::pty::variable(env, "SystemRoot");
    command.current_dir(root.unwrap_or_else(|| r"C:\".into()));
    // A new program gets every handle that can be inherited, not only the ones it is told to use:
    // whoever reads what this one prints would wait for the end of that other one.
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: it only changes a mark of a handle of this program; without one, it fails.
        unsafe {
            if let Ok(handle) = GetStdHandle(which) {
                let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
            }
        }
    }
    let mut start = |flags| command.creation_flags(flags).spawn();
    match start((CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).0) {
        // Whoever started this program does not let anything leave its job.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => start(CREATE_NO_WINDOW.0),
        started => started,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        process::Stdio,
        thread,
    };

    /// Starts a program apart when the next test runs it again, and does nothing otherwise.
    #[test]
    fn helper_that_starts_one_apart() {
        if std::env::var_os("PR00FVIEW_TEST_APART").is_some() {
            let mut command = Command::new("ping");
            command.args(["-n", "30", "127.0.0.1"]);
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let child = spawn_apart(&mut command, &Env::from_iter(std::env::vars_os())).unwrap();
            println!("apart={}=", child.id());
            // It goes on after this program ends, which is what is being tried.
            std::mem::forget(child);
        }
    }

    #[test]
    fn what_starts_apart_does_not_hold_the_output_of_the_window() {
        let name = "terminal::endpoint::windows::tests::helper_that_starts_one_apart";
        let start = Instant::now();
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("PR00FVIEW_TEST_APART", "1")
            .output()
            .unwrap();
        let took = start.elapsed();
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        let id = out.split('=').nth(1).expect("the helper ran").to_owned();
        let killed = Command::new("taskkill").args(["/F", "/PID", &id]).output();
        assert!(killed.unwrap().status.success(), "it was still running");
        assert!(took < Duration::from_secs(15), "{took:?}");
    }

    #[test]
    fn an_administrator_refuses_the_pipe_of_a_program_that_is_not_one() {
        let folder = tempfile::tempdir().unwrap();
        let listener = |rules| Listener {
            address: prepare(&env(folder.path())).unwrap(),
            rules,
            next: None,
        };
        let plain = format!("O:{0}D:P(A;;FA;;;{0})", user().unwrap());
        let pipe = listener(plain).create(true).unwrap();
        check_owner(&pipe).unwrap();
        assert!(check_label(&pipe).is_err());
        drop(pipe);
        let pipe = listener(rules().unwrap()).create(true).unwrap();
        assert_eq!(check_label(&pipe).is_ok(), elevated().unwrap());
    }

    fn env(folder: &Path) -> Env {
        Env::from([("XDG_RUNTIME_DIR".into(), folder.into())])
    }

    fn pair(folder: &Path) -> (Stream, Stream) {
        let (mut listener, _) = listen(&env(folder)).unwrap().unwrap();
        let address = prepare(&env(folder)).unwrap();
        let there = thread::spawn(move || connect(&address).unwrap());
        (listener.accept().unwrap(), there.join().unwrap())
    }

    #[test]
    fn one_service_has_the_address_and_every_window_finds_it() {
        let folder = tempfile::tempdir().unwrap();
        let env = env(folder.path());
        let address = prepare(&env).unwrap();
        assert!(connect(&address).is_err());
        let (mut listener, serving) = listen(&env).unwrap().unwrap();
        assert!(listen(&env).unwrap().is_none());
        thread::spawn(move || {
            while let Ok(mut stream) = listener.accept() {
                thread::spawn(move || {
                    let mut one = [0];
                    while matches!(stream.read(&mut one), Ok(1)) {
                        stream.write_all(&one).unwrap();
                    }
                });
            }
        });
        let windows: Vec<_> = (0..20u8)
            .map(|n| {
                let address = address.clone();
                thread::spawn(move || {
                    let mut stream = connect(&address).unwrap();
                    stream.write_all(&[n]).unwrap();
                    let mut answer = [0];
                    stream.read_exact(&mut answer).unwrap();
                    assert_eq!(answer, [n]);
                })
            })
            .collect();
        for window in windows {
            window.join().unwrap();
        }
        serving.finish().unwrap();
    }

    #[test]
    fn both_ways_work_at_once_and_what_was_written_is_read_after_the_end() {
        let folder = tempfile::tempdir().unwrap();
        let (mut here, mut there) = pair(folder.path());
        // One copy waits to read while another writes more than what fits.
        let mut waiting = here.try_clone().unwrap();
        let reader = thread::spawn(move || {
            let mut all = Vec::new();
            waiting.read_to_end(&mut all).unwrap();
            all
        });
        let sent = vec![7; 300_000];
        let expected = sent.clone();
        let writer = thread::spawn(move || here.write_all(&sent));
        let mut got = vec![0; 300_000];
        there.read_exact(&mut got).unwrap();
        assert_eq!(got, expected);
        writer.join().unwrap().unwrap();
        there.write_all(b"last").unwrap();
        drop(there);
        assert_eq!(reader.join().unwrap(), b"last");
    }

    #[test]
    fn a_shut_way_ends_whoever_waits_and_a_late_one_gives_up() {
        let folder = tempfile::tempdir().unwrap();
        let (here, mut there) = pair(folder.path());
        let mut waiting = here.try_clone().unwrap();
        let reader = thread::spawn(move || waiting.read(&mut [0; 8]).unwrap());
        thread::sleep(Duration::from_millis(50));
        here.shutdown(Shutdown::Read).unwrap();
        assert_eq!(reader.join().unwrap(), 0);
        // The other way still works.
        here.try_clone().unwrap().write_all(b"x").unwrap();
        there.read_exact(&mut [0]).unwrap();

        there
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let start = Instant::now();
        let late = there.read(&mut [0; 8]).unwrap_err();
        assert_eq!(late.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() >= Duration::from_millis(90));
        there
            .set_write_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let full = there.write_all(&vec![0; 1_000_000]).unwrap_err();
        assert_eq!(full.kind(), io::ErrorKind::TimedOut);
        here.shutdown(Shutdown::Both).unwrap();
        assert!(here.try_clone().unwrap().write_all(b"x").is_err());
    }

    /// The rules leave everyone else out, and a pipe of someone else is not taken for ours.
    #[test]
    fn only_the_user_is_let_in_and_the_owner_is_checked() {
        let user = user().unwrap();
        let written = rules().unwrap();
        assert!(written.starts_with(&format!("O:{user}D:P(A;;FA;;;{user})")));
        assert_eq!(written.matches("(A;").count(), 1);
        // The system keeps this one, and everyone may open it to ask who it belongs to.
        let foreign = fs::OpenOptions::new()
            .access_mode(windows::Win32::Storage::FileSystem::READ_CONTROL.0)
            .open(r"\\.\pipe\lsass")
            .unwrap();
        assert!(check_owner(&foreign.into()).is_err());
    }
}
