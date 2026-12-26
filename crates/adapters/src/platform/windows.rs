//! Pending parts of the port: odd/tasks/windows-support.md.
use std::{
    collections::BTreeMap,
    env, fs, io,
    ops::{Deref, DerefMut},
    os::windows::{
        fs::{FileTypeExt, OpenOptionsExt, symlink_dir, symlink_file},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command},
};

use windows::{
    Win32::{
        Foundation::{HANDLE, HLOCAL, LocalFree},
        Media::Audio::{PlaySoundW, SND_FILENAME, SND_NODEFAULT, SND_SYNC},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            GetTokenInformation, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, FILE_BASIC_INFO,
            FILE_FLAG_OPEN_REPARSE_POINT, FileBasicInfo, GetFileInformationByHandle,
            GetFileInformationByHandleEx, MOVE_FILE_FLAGS, MoveFileExW,
        },
        System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT,
                JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList,
                JobObjectExtendedLimitInformation, QueryInformationJobObject,
                SetInformationJobObject, TerminateJobObject,
            },
            Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW},
            Threading::{
                CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, OpenProcessToken,
                ResumeThread,
            },
        },
    },
    core::{HSTRING, PWSTR},
};

use tempfile::NamedTempFile;

use super::{Folder, Stamp, absolute};

pub(super) const HOME: &str = "USERPROFILE";

/// What another computer of the user may share goes with the configuration; the rest stays here.
pub(super) fn usual_folder(which: Folder) -> Option<PathBuf> {
    absolute(match which {
        Folder::Config => "APPDATA",
        Folder::State | Folder::Cache | Folder::Data => "LOCALAPPDATA",
    })
}

/// A relative path as stored in a file that other systems may read.
pub(crate) fn portable(path: &Path) -> Option<String> {
    path.to_str().map(|text| text.replace('\\', "/"))
}

fn unsupported<T>(what: &str) -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{what} is not available on Windows yet"),
    ))
}

/// The error with its kind, which the one of `windows` does not carry.
pub(crate) fn system_error(error: windows::core::Error) -> io::Error {
    // `HRESULT_FROM_WIN32` keeps the code of the system in the low half.
    match error.code().0 as u32 {
        code if code >> 16 == 0x8007 => io::Error::from_raw_os_error((code & 0xffff) as i32),
        _ => error.into(),
    }
}

/// What Git needs to be told on this system: by default it refuses paths over 260 letters.
pub(crate) const GIT_OPTIONS: [&str; 2] = ["-c", "core.longpaths=true"];

/// A path as Git or a server wrote it: in UTF-8.
pub(crate) fn path_of(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// Files have no mode here.
pub(crate) fn mode(_: &fs::Metadata) -> u32 {
    0
}

/// The kinds of file that run by themselves, in the order they are looked for.
const RUNS: [&str; 2] = ["exe", "cmd"];

/// The program called `name` in `dir`, whose file also says its kind.
pub(crate) fn program_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let files = RUNS.map(|kind| dir.join(format!("{name}.{kind}")));
    files.into_iter().find(|file| file.is_file())
}

/// Puts each new file in the place of another, or leaves all of them as they were. A program
/// that is running cannot be deleted nor written, but it can be renamed.
pub(crate) fn replace(files: Vec<(NamedTempFile, PathBuf)>) -> io::Result<()> {
    let mut done = Vec::new();
    for (new, target) in files {
        let placed = set_aside(&target).and_then(|aside| {
            done.push((aside, target.clone()));
            new.persist(&target).map_err(|e| e.error)
        });
        if let Err(error) = placed {
            let mut stuck = String::new();
            for (aside, target) in done.iter().rev() {
                if let Err(why) = fs::rename(aside, target) {
                    let (aside, target) = (aside.display(), target.display());
                    stuck.push_str(&format!("; rename {aside} to {target}: {why}"));
                }
            }
            return Err(match stuck.is_empty() {
                true => error,
                false => io::Error::other(format!("{error}{stuck}")),
            });
        }
    }
    for (aside, _) in done {
        // One that is still running stays until the next start.
        fs::remove_file(aside).ok();
    }
    Ok(())
}

/// What a program that was replaced is called: `name.old` and a number.
fn aside(target: &Path, number: usize) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(format!(".old{number}"));
    name.into()
}

const ASIDE: std::ops::Range<usize> = 0..100;

fn set_aside(target: &Path) -> io::Result<PathBuf> {
    let free = ASIDE.map(|n| aside(target, n)).find(|file| !file.exists());
    let free = free.ok_or_else(|| io::Error::other("too many replaced programs still run"))?;
    fs::rename(target, &free)?;
    Ok(free)
}

/// Deletes what earlier updates of `program` left because it was running.
pub(crate) fn forget_replaced(program: &Path) {
    for target in ["exe", "com"].map(|kind| program.with_extension(kind)) {
        for old in ASIDE.map(|n| aside(&target, n)).filter(|f| f.is_file()) {
            fs::remove_file(old).ok();
        }
    }
}

/// Where `ci/installer.iss` makes Windows list the program, with the end Inno Setup adds.
const LISTED: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Pr00fview_is1";

/// Has Windows list `version` for a `program` that was installed. One that was only copied is
/// not listed, and the update is already done if this fails.
pub(crate) fn list_version(program: &Path, version: &str) {
    list_version_in(LISTED, program, version);
}

fn list_version_in(key: &str, program: &Path, version: &str) {
    let real = |path: &Path| super::real_path(path).ok();
    let folder = registered(key, "InstallLocation").and_then(|text| real(Path::new(&text)));
    if folder.is_none() || folder != program.parent().and_then(real) {
        return;
    }
    let text: Vec<u16> = version.encode_utf16().chain([0]).collect();
    // SAFETY: the system reads as many bytes as the text has.
    let _ = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from("DisplayVersion"),
            REG_SZ.0,
            Some(text.as_ptr().cast()),
            size_of_val(&text[..]) as u32,
        )
    };
}

/// A text the registry keeps for this user.
fn registered(key: &str, name: &str) -> Option<String> {
    let mut text = vec![0u16; 1 << 15];
    let mut size = size_of_val(&text[..]) as u32;
    // SAFETY: `size` says how many bytes `text` holds, and then how many were written.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    read.ok().ok()?;
    let end = text.iter().position(|unit| *unit == 0)?;
    String::from_utf16(&text[..end]).ok()
}

/// The name of a file that was found already says that it runs.
pub(crate) fn runs(_: &Path) -> bool {
    true
}

/// Whether the folder holds a program called `name`.
pub(crate) fn has_program(dir: &Path, name: &str) -> bool {
    program_in(dir, name).is_some()
}

/// The program called `name` in one of the folders of `PATH`: the system alone only looks for
/// `.exe` files, and `npm` is not one.
pub(crate) fn on_path(name: &str) -> PathBuf {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| program_in(&dir, name))
        .unwrap_or_else(|| name.into())
}

/// The file of a folder that runs when its manifest names `command`: that one, or, when it is
/// a script of another system, the one with its name that runs here.
pub(crate) fn launcher(files: &BTreeMap<String, fs::Metadata>, command: &str) -> Option<String> {
    files.get(command)?;
    let kind = |name: &str| Path::new(name).extension()?.to_str().map(str::to_lowercase);
    if kind(command).is_some_and(|kind| RUNS.contains(&kind.as_str())) {
        return Some(command.to_owned());
    }
    let stem = Path::new(command).file_stem()?.to_str()?;
    let named = RUNS.map(|kind| format!("{stem}.{kind}"));
    named.into_iter().find(|name| files.contains_key(name))
}

/// Whether `program` is another name of rustup, which runs what its toolchain has. Its copies
/// are not links that tell where they lead.
pub(crate) fn is_rustup(program: &Path) -> bool {
    let size = |path: &Path| fs::metadata(path).ok().map(|meta| meta.len());
    let rustup = size(&program.with_file_name("rustup.exe"));
    rustup.is_some() && size(program) == rustup
}

/// A path as a `file:` URI has it, after the host: `/C:/folder`.
pub(crate) fn uri_path(path: &Path) -> Vec<u8> {
    let text = path.to_string_lossy().replace('\\', "/");
    format!("/{text}").into_bytes()
}

/// The path that [`uri_path`] gives, however the server wrote its drive.
pub(crate) fn path_of_uri(bytes: &[u8]) -> PathBuf {
    let text = String::from_utf8_lossy(bytes).replace('/', "\\");
    let mut text = text.strip_prefix('\\').unwrap_or(&text).to_owned();
    if let Some(drive) = text.get_mut(..1) {
        drive.make_ascii_uppercase();
    }
    text.into()
}

/// The name of a file says whether it runs.
pub(crate) fn make_executable(_: &Path) -> io::Result<()> {
    Ok(())
}

/// The text form of the identifier of a user or a group.
///
/// # Safety
/// `sid` must point to one.
pub(crate) unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller answers for `sid`; the text is read before it is freed, once.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text)?;
        let read = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        read.map_err(io::Error::other)
    }
}

/// The identifier of the user this program runs as, in its text form.
pub(crate) fn user() -> io::Result<String> {
    let mut token = HANDLE::default();
    // SAFETY: the handle of the own process is always valid and `token` is written once.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)? };
    // SAFETY: the call above gave this handle, which nobody else closes.
    let token = unsafe { OwnedHandle::from_raw_handle(token.0) };
    let token = HANDLE(token.as_raw_handle());
    // Aligned for the structure at its start; the identifier follows it.
    let mut held = [0u64; 32];
    let mut length = 0;
    // SAFETY: the buffer is writable for the length given, which holds the longest identifier.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(held.as_mut_ptr().cast()),
            size_of_val(&held) as u32,
            &mut length,
        )?;
        let user = &*held.as_ptr().cast::<TOKEN_USER>();
        sid_text(user.User.Sid)
    }
}

/// Runs `create` with the permissions that `rules` describes, for something not inherited.
pub(crate) fn with_rules<T>(
    rules: &str,
    create: impl FnOnce(&SECURITY_ATTRIBUTES) -> T,
) -> io::Result<T> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the text outlives the call, which allocates what is freed below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(rules),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
    }
    let made = create(&SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    });
    // SAFETY: the descriptor is freed once, after its only use.
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    Ok(made)
}

/// Creates a folder that only the user and the system can enter, with all it will hold. What
/// the folder above lets others do is not inherited.
fn create_private_dir(path: &Path) -> io::Result<()> {
    let user = user()?;
    let rules = format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)");
    // SAFETY: the path and the attributes outlive the call.
    let made = with_rules(&rules, |attributes| unsafe {
        CreateDirectoryW(&HSTRING::from(path.as_os_str()), Some(attributes))
    })?;
    Ok(made?)
}

/// Creates a folder, and those missing above it, that only the user can enter.
pub(crate) fn create_private_dirs(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        create_private_dirs(parent)?;
    }
    match create_private_dir(path) {
        // Another one made it meanwhile.
        Err(_) if path.is_dir() => Ok(()),
        made => made,
    }
}

/// Creates a folder of the user's configuration, whose files take its permissions.
pub(crate) fn create_user_dirs(path: &Path) -> io::Result<()> {
    create_private_dirs(path)
}

pub(super) fn quiet_and_safe(command: &mut Command) {
    command
        .creation_flags(CREATE_NO_WINDOW.0)
        .env("NoDefaultCurrentDirectoryInExePath", "1");
}

/// There is no change time to notice a file replaced keeping its date.
pub(crate) fn times(_: &fs::Metadata) -> io::Result<[i64; 4]> {
    unsupported("the change time of a file")
}

/// The change time moves with any change of the file or its dates. A program that sets it on
/// purpose already runs as the user.
pub(crate) fn stamp(file: &fs::File) -> io::Result<Stamp> {
    let handle = HANDLE(file.as_raw_handle());
    let (mut known, mut dates) = (
        BY_HANDLE_FILE_INFORMATION::default(),
        FILE_BASIC_INFO::default(),
    );
    // SAFETY: the file is open, and both structures are those each call fills.
    unsafe {
        GetFileInformationByHandle(handle, &mut known).map_err(system_error)?;
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            (&raw mut dates).cast(),
            size_of_val(&dates) as u32,
        )
        .map_err(system_error)?;
    }
    let number = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
    Ok((
        known.dwVolumeSerialNumber.into(),
        number(known.nFileIndexHigh, known.nFileIndexLow),
        number(known.nFileSizeHigh, known.nFileSizeLow),
        [dates.LastWriteTime, dates.ChangeTime, dates.CreationTime, 0],
    ))
}

/// Makes at `to` the same link that is at `from`; a junction becomes a link to its folder.
/// Windows lets only some users make links: the others get its error.
pub(crate) fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    let target = fs::read_link(from)?;
    if fs::symlink_metadata(from)?.file_type().is_symlink_dir() {
        symlink_dir(target, to)
    } else {
        symlink_file(target, to)
    }
}

/// Opens a file without following a link in its last part.
pub(crate) fn open_nofollow(path: &Path) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    // Asked to what was opened, so nothing can take its place in between.
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::other("not a file"))
    }
}

/// A rename that fails when the destination exists, in one step. Only the capitals of a name
/// may change: that is the same entry.
pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (
        HSTRING::from(from.as_os_str()),
        HSTRING::from(to.as_os_str()),
    );
    // SAFETY: both texts outlive the call. No flag: neither replacing nor copying is allowed.
    unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) }.map_err(system_error)
}

/// Whether the user may add and remove entries of a folder. The read-only mark of a folder
/// does not say it, and the Recycle Bin moves in one step: nothing is left half way.
pub(crate) fn is_writable(_: &Path) -> bool {
    true
}

/// Where the Recycle Bin keeps an entry, and the file that describes it, from the path it
/// gives it: `$I<name>` describes `$R<name>`, beside it.
pub(crate) fn trashed(ticket: &Path) -> Option<(PathBuf, PathBuf)> {
    let name = ticket.file_name()?.to_str()?.strip_prefix("$R")?;
    Some((ticket.into(), ticket.with_file_name(format!("$I{name}"))))
}

/// Holds programs with everything they start.
pub(crate) struct Job(OwnedHandle);

impl Job {
    /// One that takes all it holds with it when it is closed, even because this program ended.
    fn new(others: JOB_OBJECT_LIMIT) -> io::Result<Self> {
        // SAFETY: the call gives a new handle, which nobody else closes. It is not inherited:
        // a copy in a program would keep the job open.
        let job = unsafe {
            let job = CreateJobObjectW(None, None).map_err(system_error)?;
            Self(OwnedHandle::from_raw_handle(job.0))
        };
        job.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | others)?;
        Ok(job)
    }

    /// The one of a terminal, which a program may leave on purpose, as with `setsid`.
    pub(crate) fn terminal() -> io::Result<Self> {
        Self::new(JOB_OBJECT_LIMIT_BREAKAWAY_OK)
    }

    pub(crate) fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }

    fn limit(&self, flags: JOB_OBJECT_LIMIT) -> io::Result<()> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = flags;
        // SAFETY: the structure is the one this class asks for, and outlives the call.
        unsafe {
            SetInformationJobObject(
                self.handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        }
        .map_err(system_error)
    }

    /// Lets what it still holds go on after it is closed.
    pub(crate) fn release(&self) {
        let _ = self.limit(JOB_OBJECT_LIMIT::default());
    }

    /// Doing it twice does nothing.
    pub(crate) fn kill(&self) {
        // SAFETY: the job is open.
        let _ = unsafe { TerminateJobObject(self.handle(), 1) };
    }

    /// The processes it holds now; of too many, only some.
    pub(crate) fn members(&self) -> Vec<u32> {
        // Two counts of 32 bits, and then a number for each one.
        let mut held = [0usize; 1024];
        // SAFETY: the buffer is writable for the length given.
        let _ = unsafe {
            QueryInformationJobObject(
                Some(self.handle()),
                JobObjectBasicProcessIdList,
                held.as_mut_ptr().cast(),
                size_of_val(&held) as u32,
                None,
            )
        };
        let listed = (held[0] as u64 >> 32) as usize;
        held[1..]
            .iter()
            .take(listed)
            .map(|pid| *pid as u32)
            .collect()
    }
}

/// Plays a WAV file to its end. The one that was playing in this program stops.
pub(crate) fn play(path: &Path) -> io::Result<()> {
    let how = SND_FILENAME | SND_NODEFAULT | SND_SYNC;
    // SAFETY: the text outlives the call, which waits for the end.
    if unsafe { PlaySoundW(&HSTRING::from(path.as_os_str()), None, how) }.as_bool() {
        return Ok(());
    }
    Err(io::Error::other(
        "Windows could not play it: it must be a WAV file, and there must be a sound device",
    ))
}

/// A program and the job that holds it with everything it starts.
pub(crate) struct Leader {
    child: Child,
    job: Job,
}

impl Leader {
    /// Creates the program without letting it run, already in its job: nothing it starts can
    /// be left out. Replaces the creation flags of the command.
    pub(crate) fn suspended(command: &mut Command) -> io::Result<Self> {
        let job = Job::new(JOB_OBJECT_LIMIT::default())?;
        let mut child = command
            .creation_flags((CREATE_NO_WINDOW | CREATE_SUSPENDED).0)
            .spawn()?;
        // SAFETY: both handles are open, and the program has not run yet.
        let entered =
            unsafe { AssignProcessToJobObject(job.handle(), HANDLE(child.as_raw_handle())) };
        if let Err(e) = entered {
            child.kill()?;
            child.wait()?;
            return Err(system_error(e));
        }
        Ok(Self { child, job })
    }

    pub(crate) fn resume(&self) -> io::Result<()> {
        // SAFETY: the handle of the thread lives as long as the child.
        match unsafe { ResumeThread(HANDLE(self.child.main_thread_handle().as_raw_handle())) } {
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    /// Lets what the program left running go on without it.
    pub(crate) fn release(self) {
        self.job.release();
    }
}

impl Deref for Leader {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.child
    }
}

impl DerefMut for Leader {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.child
    }
}

/// Starts a program at the head of a job of its own, so `kill_group` reaches what it starts.
pub(crate) fn spawn_group(command: &mut Command) -> io::Result<Leader> {
    let leader = Leader::suspended(command)?;
    leader.resume()?;
    Ok(leader)
}

/// Kills a program of `spawn_group` with everything it started.
pub(crate) fn kill_group(leader: &Leader) {
    leader.job.kill();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        thread,
        time::{Duration, Instant},
    };
    use windows::Win32::Security::{
        Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
            SE_FILE_OBJECT,
        },
        DACL_SECURITY_INFORMATION,
    };

    /// Who may do what with a file, in the text form of the system.
    fn rules(path: &Path) -> String {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let mut text = PWSTR::null();
        // SAFETY: every pointer is valid for its call, and both results are freed once.
        unsafe {
            GetNamedSecurityInfoW(
                &HSTRING::from(path.as_os_str()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                &mut descriptor,
            )
            .ok()
            .unwrap();
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                None,
            )
            .unwrap();
            let read = text.to_string().unwrap();
            LocalFree(Some(HLOCAL(text.0.cast())));
            LocalFree(Some(HLOCAL(descriptor.0)));
            read
        }
    }

    /// Writes `ran` in `dir`, by a program started by one that ends at once.
    fn grandchild(dir: &Path) -> Command {
        let mut command = Command::new(r"C:\Windows\System32\cmd.exe");
        command.current_dir(dir).raw_arg(
            "/d /c start /b cmd /d /c \"echo x> begun& ping -n 3 127.0.0.1 >nul& echo x> ran\"",
        );
        command
    }

    fn wait_for(path: &Path) {
        let start = Instant::now();
        while !path.exists() {
            assert!(start.elapsed() < Duration::from_secs(10), "{path:?}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_group_dies_with_its_leader_unless_it_is_released() {
        let dir = tempfile::tempdir().unwrap();
        let [killed, dropped, released] = ["killed", "dropped", "released"].map(|name| {
            let dir = dir.path().join(name);
            fs::create_dir(&dir).unwrap();
            let mut leader = spawn_group(&mut grandchild(&dir)).unwrap();
            wait_for(&dir.join("begun"));
            // The one between them is gone, and its group is not.
            assert!(leader.wait().unwrap().success());
            (dir, leader)
        });
        kill_group(&killed.1);
        drop(dropped.1);
        released.1.release();
        wait_for(&released.0.join("ran"));
        thread::sleep(Duration::from_millis(500));
        assert!(!killed.0.join("ran").exists() && !dropped.0.join("ran").exists());
    }

    #[test]
    fn a_program_that_is_not_resumed_never_runs() {
        let dir = tempfile::tempdir().unwrap();
        let mut leader = Leader::suspended(&mut grandchild(dir.path())).unwrap();
        thread::sleep(Duration::from_millis(500));
        assert!(leader.try_wait().unwrap().is_none());
        drop(leader);
        thread::sleep(Duration::from_millis(500));
        assert!(!dir.path().join("begun").exists());
    }

    #[test]
    fn a_program_is_found_by_its_kind_and_rustup_by_its_copies() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let path = dir.path().join(name);
            fs::write(&path, text).unwrap();
            path
        };
        // What npm leaves for other systems is not run.
        file("server", "#!/bin/sh");
        assert_eq!(program_in(dir.path(), "server"), None);
        let cmd = file("server.cmd", "@echo x");
        assert_eq!(program_in(dir.path(), "server"), Some(cmd));
        let exe = file("server.exe", "MZ");
        assert_eq!(program_in(dir.path(), "server"), Some(exe.clone()));

        assert!(!is_rustup(&exe));
        file("rustup.exe", "proxy");
        assert!(!is_rustup(&exe));
        assert!(is_rustup(&file("rust-analyzer.exe", "proxy")));
    }

    #[test]
    fn a_path_goes_to_an_address_and_back() {
        let path = Path::new(r"C:\a folder\ñ.rs");
        assert_eq!(uri_path(path), "/C:/a folder/ñ.rs".as_bytes());
        for text in ["/C:/a folder/ñ.rs", "/c:/a folder/ñ.rs"] {
            assert_eq!(path_of_uri(text.as_bytes()).as_os_str(), path.as_os_str());
        }
    }

    #[test]
    fn a_file_written_again_with_its_size_and_date_has_another_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tool");
        fs::write(&path, "one").unwrap();
        let open = || {
            fs::File::options()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap()
        };
        let before = stamp(&open()).unwrap();
        assert_eq!(stamp(&open()).unwrap(), before);
        let written = fs::metadata(&path).unwrap().modified().unwrap();
        thread::sleep(Duration::from_millis(20));
        fs::write(&path, "two").unwrap();
        open().set_modified(written).unwrap();
        assert_ne!(stamp(&open()).unwrap(), before);
    }

    #[test]
    fn a_private_folder_and_its_files_are_only_for_the_user_and_the_system() {
        let above = tempfile::tempdir().unwrap();
        let folder = above.path().join("a/b");
        create_private_dirs(&folder).unwrap();
        create_private_dirs(&folder).unwrap();
        let file = tempfile::NamedTempFile::new_in(&folder).unwrap();
        let file = file.into_temp_path().keep().unwrap();
        for path in [above.path().join("a"), folder, file] {
            let rules = rules(&path);
            let entries: Vec<_> = rules.split('(').skip(1).collect();
            assert_eq!(entries.len(), 2, "{rules}");
            // Windows writes the first administrator of a computer, whose number is 500, as LA.
            let user = match user().unwrap() {
                user if user.ends_with("-500") => ";;;LA)".to_owned(),
                user => format!(";;;{user})"),
            };
            assert!(entries.iter().any(|e| e.ends_with(&user)), "{rules}");
            assert!(entries.iter().any(|e| e.ends_with(";;;SY)")), "{rules}");
        }
    }

    #[test]
    fn only_the_installed_program_changes_the_version_windows_lists() {
        let folder = tempfile::tempdir().unwrap();
        let key = format!(r"Software\pr00fview-test-{}", std::process::id());
        let reg = |args: &[&str]| {
            let full = format!(r"HKCU\{key}");
            let mut command = Command::new("reg");
            let done = command.arg(args[0]).arg(full).args(&args[1..]).output();
            assert!(done.unwrap().status.success());
        };
        let program = folder.path().join("pr00fview.exe");
        list_version_in(&key, &program, "2.0.0");
        assert_eq!(registered(&key, "DisplayVersion"), None);
        // Inno Setup writes the folder with a bar at its end.
        let place = format!(r"{}\\", folder.path().display());
        reg(&["add", "/v", "InstallLocation", "/d", &place]);
        reg(&["add", "/v", "DisplayVersion", "/d", "1.0.0"]);
        let elsewhere = env::temp_dir().join("pr00fview.exe");
        list_version_in(&key, &elsewhere, "2.0.0");
        let other = registered(&key, "DisplayVersion");
        list_version_in(&key, &program, "2.0.0");
        let own = registered(&key, "DisplayVersion");
        reg(&["delete", "/f"]);
        assert_eq!(other.as_deref(), Some("1.0.0"));
        assert_eq!(own.as_deref(), Some("2.0.0"));
    }

    #[test]
    fn a_folder_has_one_name_however_it_is_written() {
        let above = tempfile::tempdir().unwrap();
        let folder = super::super::real_path(above.path())
            .unwrap()
            .join("Año Uno");
        fs::create_dir(&folder).unwrap();
        let text = folder.to_str().unwrap();
        for spelling in [
            text.to_owned(),
            text.to_lowercase(),
            text.replace('\\', "/"),
            format!(r"\\?\{text}"),
            format!(r"{text}\..\AÑO UNO\"),
        ] {
            let real = super::super::real_path(Path::new(&spelling)).unwrap();
            assert_eq!(real.as_os_str(), folder.as_os_str(), "{spelling}");
        }
    }
}
