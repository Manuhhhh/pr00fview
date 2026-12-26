//! A pseudoconsole and a job that holds the shell with everything it starts.
//!
//! `alacritty_terminal` has one too, which does not fit a service: it ends the program when the
//! system refuses, takes a `conpty.dll` from any folder of `PATH` and has no job.

use super::super::{
    agents::{Commands, TERMINAL_VARIABLE},
    endpoint::{Env, shell_env},
    osc::Osc,
};
use crate::{
    lsp,
    platform::{Job, program_in, system_error},
};
use pr00fview_core::domain::agent::{Agent, ProcessFacts, recognize, script_of};
use std::{
    collections::{BTreeMap, HashMap},
    env,
    ffi::{OsStr, OsString, c_void},
    fs::File,
    io::{self, Read},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread,
};
use windows::{
    Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
    Win32::{
        Foundation::{HANDLE, UNICODE_STRING},
        System::{
            Console::{
                COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
                SetConsoleCtrlHandler,
            },
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
                EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE,
                InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess,
                PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW, STARTF_USESTDHANDLES, STARTUPINFOEXW,
                UpdateProcThreadAttribute, WaitForSingleObject,
            },
        },
    },
    core::{HSTRING, PWSTR},
};

/// Longer than any folder.
const MAX_FOLDER: usize = 32 * 1024;

/// A variable by its name, whose case Windows does not tell apart.
pub fn variable(env: &Env, name: &str) -> Option<OsString> {
    env.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// Closing it ends the programs that use it, and waits for them: never from whoever reads what
/// they write.
struct Console(Mutex<Option<HPCON>>);

impl Console {
    fn close(&self) {
        let open = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(console) = open {
            // SAFETY: taken from its place, so nobody else uses it nor closes it again.
            unsafe { ClosePseudoConsole(console) };
        }
    }
}

struct Held {
    console: Console,
    job: Job,
    /// The process of the shell.
    shell: u32,
}

/// Everything a terminal started.
#[derive(Clone)]
pub struct Leader(Arc<Held>);

/// The service's side of a terminal.
pub struct Master {
    held: Arc<Held>,
    output: File,
    input: File,
    /// Where the shell last said it was: the system only knows where it began.
    folder: Arc<Mutex<PathBuf>>,
}

/// The program whose end is the end of the terminal.
pub struct Shell {
    process: OwnedHandle,
    held: Arc<Held>,
}

/// The process of the agent in front.
pub type Front = u32;

pub struct Pty {
    pub master: Master,
    pub child: Shell,
}

pub fn leader(shell: &Shell) -> Leader {
    Leader(shell.held.clone())
}

/// Waits for the shell and gives its exit code. What it left in its terminal ends with it, and
/// the rest goes on.
pub fn wait(shell: Shell) -> Option<i32> {
    let process = HANDLE(shell.process.as_raw_handle());
    let mut code = 0;
    // SAFETY: the process is open and `code` is written once.
    let known = unsafe {
        WaitForSingleObject(process, INFINITE);
        GetExitCodeProcess(process, &mut code)
    };
    shell.held.job.release();
    shell.held.console.close();
    known.ok().map(|()| code as i32)
}

type Parse = fn(&str) -> Option<PathBuf>;

/// Reads what the programs write, noting where the shell says it is.
pub struct Reader {
    output: File,
    folder: Arc<Mutex<PathBuf>>,
    scanners: [(Osc, Parse); 2],
}

/// `9;9;C:\folder`, as Windows Terminal and ConEmu read it.
fn plain_folder(text: &str) -> Option<PathBuf> {
    local(Path::new(text.trim_matches('"')))
}

/// `7;file:///C:/folder`, as the others do.
fn folder_of_uri(text: &str) -> Option<PathBuf> {
    local(&lsp::path_of(text)?)
}

/// A folder of a drive. Any program can write one, and looking at one of the network would
/// say to another computer who the user is.
fn local(path: &Path) -> Option<PathBuf> {
    let text = path.to_str()?.as_bytes();
    (matches!(text, [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
        && !path.to_str()?.contains(char::is_control))
    .then(|| path.into())
}

impl Reader {
    fn new(output: File, folder: Arc<Mutex<PathBuf>>) -> Self {
        Self {
            output,
            folder,
            scanners: [
                (Osc::new(b"\x1b]9;9;", MAX_FOLDER), plain_folder),
                (Osc::new(b"\x1b]7;", MAX_FOLDER), folder_of_uri),
            ],
        }
    }
}

impl Read for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.output.read(buffer)?;
        for (scanner, parse) in &mut self.scanners {
            for (_, body) in scanner.scan(&buffer[..read]) {
                if let Some(folder) = std::str::from_utf8(&body).ok().and_then(*parse) {
                    *self.folder.lock().unwrap_or_else(PoisonError::into_inner) = folder;
                }
            }
        }
        Ok(read)
    }
}

/// What the programs write. It ends once the console is closed.
pub fn reader(master: &Master) -> io::Result<Reader> {
    let output = master.output.try_clone()?;
    Ok(Reader::new(output, master.folder.clone()))
}

/// What the user types.
pub fn writer(master: &Master) -> io::Result<File> {
    master.input.try_clone()
}

fn size(columns: u16, rows: u16) -> COORD {
    let side = |cells: u16| cells.clamp(1, i16::MAX as u16) as i16;
    COORD {
        X: side(columns),
        Y: side(rows),
    }
}

/// Tells the programs the size.
pub fn resize(master: &Master, columns: u16, rows: u16) {
    let console = &master.held.console.0;
    if let Some(console) = *console.lock().unwrap_or_else(PoisonError::into_inner) {
        // SAFETY: it is not closed while its place is locked.
        let _ = unsafe { ResizePseudoConsole(console, size(columns, rows)) };
    }
}

/// Asks the programs to end, as closing a console window does.
pub fn hang_up(leader: &Leader) {
    let held = leader.0.clone();
    thread::spawn(move || held.console.close());
}

/// Ends what is left.
pub fn kill(leader: &Leader) {
    leader.0.job.kill();
}

/// Whether the shell runs nothing. Windows does not tell who has the terminal, so what it
/// left in the background counts as running.
pub fn at_prompt(_: &Master, shell: &Leader) -> bool {
    shell.0.job.members().len() == 1
}

/// The shell only tells its folder through what it prints, which [`cwd`] reads.
pub fn shell_cwd(_: &Leader) -> Option<PathBuf> {
    None
}

pub fn cwd(master: &Master) -> Option<PathBuf> {
    let folder = &master.folder;
    Some(
        folder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
    )
}

/// One process, looked at to name the agent and dropped: arguments are never kept or written.
fn facts(pid: u32) -> Option<ProcessFacts> {
    // SAFETY: the handle is closed once, by its owner. Each call is told how much its buffer
    // holds, and the text it gives is inside of it.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let _process = OwnedHandle::from_raw_handle(process.0);
        let mut name = vec![0; MAX_FOLDER];
        let mut length = name.len() as u32;
        let named = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut length,
        );
        let exe = named
            .ok()
            .map(|()| PathBuf::from(String::from_utf16_lossy(&name[..length as usize])));
        // The longest command line and the structure before it, which needs its alignment.
        let mut held = vec![0u64; 64 * 1024 / 8 + 8];
        NtQueryInformationProcess(
            process,
            ProcessCommandLineInformation,
            held.as_mut_ptr().cast(),
            (held.len() * 8) as u32,
            &mut 0,
        )
        .ok()
        .ok()?;
        let line = &*held.as_ptr().cast::<UNICODE_STRING>();
        let line = if line.Buffer.is_null() {
            String::new()
        } else {
            let letters = usize::from(line.Length) / 2;
            String::from_utf16_lossy(std::slice::from_raw_parts(line.Buffer.0, letters))
        };
        Some(ProcessFacts::of_windows(&line, exe.as_deref()))
    }
}

fn agent_of(pid: u32, folder: &Path) -> Option<Agent> {
    let facts = facts(pid)?;
    // A folder run by an interpreter is not the agent of the same name.
    if script_of(&facts).is_some_and(|script| folder.join(script).is_dir()) {
        return None;
    }
    recognize(&facts)
}

/// Every process of the system with the one that started it and its file.
fn processes() -> Vec<(u32, u32, String)> {
    let mut found = Vec::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    // SAFETY: the snapshot is closed once, by its owner, and `entry` says its size.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let _snapshot = OwnedHandle::from_raw_handle(snapshot.0);
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more.is_ok() {
            let file = entry.szExeFile.split(|c| *c == 0).next().unwrap_or(&[]);
            found.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                String::from_utf16_lossy(file),
            ));
            more = Process32NextW(snapshot, &mut entry);
        }
    }
    found
}

/// The only agent the shell started, by itself or through others. Windows does not tell who has
/// the terminal: with two of them, nobody knows. What an agent starts is not looked at, nor
/// what has a console of its own.
pub fn front(master: &Master, leader: &Leader) -> Option<Front> {
    let members = leader.0.job.members();
    if members.len() < 2 {
        return None;
    }
    let folder = cwd(master)?;
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut apart = Vec::new();
    for (pid, parent, file) in processes() {
        if file.eq_ignore_ascii_case("conhost.exe") {
            apart.push(parent);
        } else if members.contains(&pid) {
            children.entry(parent).or_default().push(pid);
        }
    }
    let mut left = children.remove(&leader.0.shell).unwrap_or_default();
    let mut agent = None;
    while let Some(pid) = left.pop() {
        if apart.contains(&pid) {
            continue;
        }
        if agent_of(pid, &folder).is_some() {
            if agent.replace(pid).is_some() {
                return None;
            }
        } else {
            // Taken out: a number used again could close a circle.
            left.extend(children.remove(&pid).unwrap_or_default());
        }
    }
    agent
}

/// The agent running in front, and its process: here the front is the agent itself.
pub fn agent(master: &Master, _: &Leader, front: Front) -> Option<(Front, Agent)> {
    Some((front, agent_of(front, &cwd(master)?)?))
}

/// The shells to try, in order: the current PowerShell, the one Windows brings and `cmd`.
fn shells(env: &Env) -> Vec<PathBuf> {
    let path = variable(env, "PATH").unwrap_or_default();
    let current = env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            // The one of the Store is a name that only starting it follows.
            let store = dir.join("pwsh.exe");
            program_in(&dir, "pwsh").or_else(|| store.symlink_metadata().is_ok().then_some(store))
        });
    let system = variable(env, "SystemRoot")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("System32");
    let brought = [r"WindowsPowerShell\v1.0\powershell.exe", "cmd.exe"];
    current
        .into_iter()
        .chain(brought.map(|program| system.join(program)))
        .collect()
}

/// What makes PowerShell say where it is, after its own prompt so that this one still sees how
/// the last command ended. Its folder is not that of its process.
const REPORT: &str = "$global:__pr00fview=$function:prompt;function global:prompt{\
    $text=& $global:__pr00fview;$e=[char]27;\
    if($PWD.Provider.Name -eq 'FileSystem'){\
    $Host.UI.Write($e+']9;9;'+$PWD.ProviderPath+$e+'\\')};$text}";

fn command_line(shell: &Path) -> String {
    let program = shell.display();
    if shell
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("cmd.exe"))
    {
        format!("\"{program}\"")
    } else {
        format!("\"{program}\" -NoExit -Command \"{REPORT}\"")
    }
}

/// The variables of a shell, as Windows takes them: in order, and each name once.
fn block(env: &Env, terminal: &str) -> Vec<u16> {
    let prompt = variable(env, "PROMPT").unwrap_or_else(|| "$P$G".into());
    let mut reports = OsString::from(r"$e]9;9;$P$e\");
    reports.push(prompt);
    let own: [(&str, &OsStr); 4] = [
        ("TERM", "xterm-256color".as_ref()),
        ("COLORTERM", "truecolor".as_ref()),
        ("PROMPT", &reports),
        (TERMINAL_VARIABLE, terminal.as_ref()),
    ];
    let all: BTreeMap<OsString, (OsString, OsString)> = shell_env(env)
        .into_iter()
        .chain(own.map(|(name, value)| (name.into(), value.into())))
        .map(|(name, value)| (name.to_ascii_uppercase(), (name, value)))
        .collect();
    let mut block = Vec::new();
    for (name, value) in all.values() {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

/// What a new process is given besides the usual. Each value stays where it is until the end.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(console: HPCON, job: &HANDLE) -> io::Result<Self> {
        let mut length = 0;
        // SAFETY: the first call only says how much the list takes, which the second fills.
        // The handle of the console is the value itself, and that of the job is read from its
        // place, which outlives the list.
        unsafe {
            let _ = InitializeProcThreadAttributeList(None, 2, None, &mut length);
            let mut held = Self(vec![0; length.div_ceil(size_of::<usize>())]);
            InitializeProcThreadAttributeList(Some(held.list()), 2, None, &mut length)
                .map_err(system_error)?;
            let values: [(u32, *const c_void, usize); 2] = [
                (
                    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                    console.0 as *const c_void,
                    size_of::<HPCON>(),
                ),
                (
                    PROC_THREAD_ATTRIBUTE_JOB_LIST,
                    std::ptr::from_ref(job).cast(),
                    size_of::<HANDLE>(),
                ),
            ];
            for (which, value, size) in values {
                UpdateProcThreadAttribute(
                    held.list(),
                    0,
                    which as usize,
                    Some(value),
                    size,
                    None,
                    None,
                )
                .map_err(system_error)?;
            }
            Ok(held)
        }
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.0.as_mut_ptr().cast())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was made in this memory, which is still there.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

/// Starts `shell` in the console, already in its job.
fn start(
    shell: &Path,
    console: HPCON,
    job: &Job,
    block: &[u16],
    cwd: &Path,
) -> io::Result<(OwnedHandle, u32)> {
    let job = job.handle();
    let mut attributes = Attributes::new(console, &job)?;
    let mut startup = STARTUPINFOEXW {
        lpAttributeList: attributes.list(),
        ..STARTUPINFOEXW::default()
    };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // With no handles: the ones of this program would be used instead of the console.
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    let mut line: Vec<u16> = command_line(shell).encode_utf16().chain([0]).collect();
    let mut started = PROCESS_INFORMATION::default();
    // SAFETY: every pointer outlives the call, the line can be written and the block ends as it
    // should. The new handles are closed once, by their owners.
    unsafe {
        CreateProcessW(
            &HSTRING::from(shell.as_os_str()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            Some(block.as_ptr().cast()),
            &HSTRING::from(cwd.as_os_str()),
            &startup.StartupInfo,
            &mut started,
        )
        .map_err(system_error)?;
        drop(OwnedHandle::from_raw_handle(started.hThread.0));
        Ok((
            OwnedHandle::from_raw_handle(started.hProcess.0),
            started.dwProcessId,
        ))
    }
}

/// What runs below the agent is not read on Windows yet.
pub fn cpu_time(_: u32) -> Option<std::time::Duration> {
    None
}

/// Nothing to share between terminals: their processes are not read here.
#[derive(Default)]
pub struct Table {}

pub fn commands(_: &Table, _: &Master, _: &Leader, _: Front) -> Commands {
    Commands::Unavailable
}

/// Starts a shell in `cwd`. `terminal` tells its programs which terminal they are in.
pub fn spawn(env: &Env, terminal: &str, cwd: &Path, columns: u16, rows: u16) -> io::Result<Pty> {
    let (typed, input) = io::pipe()?;
    let (output, printed) = io::pipe()?;
    let ends = [
        HANDLE(typed.as_raw_handle()),
        HANDLE(printed.as_raw_handle()),
    ];
    // SAFETY: both ends are open, and the console keeps its own copies.
    let console = unsafe { CreatePseudoConsole(size(columns, rows), ends[0], ends[1], 0) }
        .map_err(system_error)?;
    let held = Console(Mutex::new(Some(console)));
    // The shells would start deaf to Ctrl+C if this program was.
    // SAFETY: it only changes what this process passes on.
    let _ = unsafe { SetConsoleCtrlHandler(None, false) };
    let job = Job::terminal()?;
    let block = block(env, terminal);
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    let mut started = None;
    for shell in shells(env) {
        match start(&shell, console, &job, &block, cwd) {
            Ok(process) => {
                started = Some(process);
                break;
            }
            Err(e) => last = e,
        }
    }
    // From here on the output ends when the console does.
    drop((typed, printed));
    let Some((process, shell)) = started else {
        held.close();
        return Err(last);
    };
    let held = Arc::new(Held {
        console: held,
        job,
        shell,
    });
    Ok(Pty {
        master: Master {
            held: held.clone(),
            output: File::from(OwnedHandle::from(output)),
            input: File::from(OwnedHandle::from(input)),
            folder: Arc::new(Mutex::new(cwd.into())),
        },
        child: Shell { process, held },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_folder_is_read_however_it_is_said_and_never_one_of_the_network() {
        for (text, folder) in [
            ("C:\\a b\\ñ", Some("C:\\a b\\ñ")),
            ("\"C:\\a b\"", Some("C:\\a b")),
            (r"\\server\share", None),
            (r"\\?\C:\a", None),
            ("C:a", None),
            ("relative", None),
            ("", None),
            ("C:\\a\nb", None),
        ] {
            assert_eq!(plain_folder(text), folder.map(PathBuf::from), "{text}");
        }
        let uri = |text| folder_of_uri(text);
        assert_eq!(uri("file:///C:/a%20b"), Some(r"C:\a b".into()));
        assert_eq!(uri("file://server/share"), None);
        assert_eq!(uri("file:////server/share"), None);
    }

    #[test]
    fn the_current_powershell_goes_first_and_cmd_last() {
        let dir = tempfile::tempdir().unwrap();
        let env = |path: &Path| {
            Env::from([
                ("Path".into(), path.into()),
                ("SYSTEMROOT".into(), r"C:\Windows".into()),
            ])
        };
        let names = |env: &Env| -> Vec<_> {
            let shells = shells(env);
            let names = shells.iter().map(|s| s.file_name().unwrap().to_owned());
            names.collect()
        };
        assert_eq!(names(&env(dir.path())), ["powershell.exe", "cmd.exe"]);
        fs::write(dir.path().join("pwsh.exe"), "").unwrap();
        let found = names(&env(dir.path()));
        assert_eq!(found, ["pwsh.exe", "powershell.exe", "cmd.exe"]);
    }

    #[test]
    fn each_variable_goes_once_in_order_and_ours_win() {
        let env = Env::from([
            ("Term".into(), "dumb".into()),
            ("b".into(), "2".into()),
            ("A".into(), "1".into()),
            ("HERDR_PANE".into(), "x".into()),
        ]);
        let block = String::from_utf16(&block(&env, "3:list")).unwrap();
        let names: Vec<_> = block
            .split('\0')
            .filter_map(|pair| Some(pair.split_once('=')?.0))
            .collect();
        assert_eq!(
            names,
            ["A", "b", "COLORTERM", TERMINAL_VARIABLE, "PROMPT", "TERM"]
        );
        assert!(block.contains("TERM=xterm-256color\0") && block.ends_with("\0\0"));
    }

    /// A shell this program did not find does not leave a console behind, nor waits for one.
    #[test]
    fn the_last_words_of_a_shell_are_read_before_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let env: Env = env::vars_os().collect();
        let Pty { master, child } = spawn(&env, "1:x", dir.path(), 80, 24).unwrap();
        let mut output = reader(&master).unwrap();
        let read = thread::spawn(move || {
            let mut all = Vec::new();
            output.read_to_end(&mut all).unwrap();
            String::from_utf8_lossy(&all).into_owned()
        });
        io::Write::write_all(
            &mut writer(&master).unwrap(),
            b"echo ('last'+'-words'); exit 5\r",
        )
        .unwrap();
        assert_eq!(wait(child), Some(5));
        assert!(read.join().unwrap().contains("last-words"));
        assert!(spawn(&env, "1:x", &dir.path().join("none"), 80, 24).is_err());
    }
}
