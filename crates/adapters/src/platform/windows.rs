//! Pending parts of the port: odd/tasks/windows-support.md.
use std::{
    fs, io,
    ops::{Deref, DerefMut},
    os::windows::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt, symlink_dir, symlink_file},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command},
};

use windows::{
    Win32::{
        Foundation::{HANDLE, HLOCAL, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{
            CreateDirectoryW, FILE_FLAG_OPEN_REPARSE_POINT, MOVE_FILE_FLAGS, MoveFileExW,
        },
        System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
            },
            Threading::{
                CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, OpenProcessToken,
                ResumeThread,
            },
        },
    },
    core::{HSTRING, PWSTR},
};

use super::{Folder, absolute};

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

/// No program of an extension is accepted yet.
pub(crate) fn is_executable(_: &fs::Metadata) -> bool {
    false
}

/// The name of a file says whether it runs.
pub(crate) fn make_executable(_: &Path) -> io::Result<()> {
    Ok(())
}

/// The identifier of the user this program runs as, in its text form.
fn user() -> io::Result<String> {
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
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let read = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        read.map_err(io::Error::other)
    }
}

/// Creates a folder that only the user and the system can enter, with all it will hold. What
/// the folder above lets others do is not inherited.
fn create_private_dir(path: &Path) -> io::Result<()> {
    let user = user()?;
    let rules = HSTRING::from(format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)"));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the text outlives the call, which allocates what is freed below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &rules,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: the path and the attributes outlive the call; the descriptor is freed once.
    let made = unsafe {
        let made = CreateDirectoryW(&HSTRING::from(path.as_os_str()), Some(&attributes));
        LocalFree(Some(HLOCAL(descriptor.0)));
        made
    };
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

pub(super) fn hide_console(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW.0);
}

/// There is no change time to notice a file replaced keeping its date.
pub(crate) fn times(_: &fs::Metadata) -> io::Result<[i64; 4]> {
    unsupported("the change time of a file")
}

/// Its dates, in place of a number: enough to notice another file, not to prove the same.
pub(crate) fn identity(meta: &fs::Metadata) -> (u64, u64) {
    (meta.creation_time(), meta.last_write_time())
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

/// A program and the job that holds it with everything it starts. Closing the job, even because
/// this program ended, kills them all.
pub(crate) struct Leader {
    child: Child,
    job: OwnedHandle,
}

impl Leader {
    /// Creates the program without letting it run, already in its job: nothing it starts can
    /// be left out. Replaces the creation flags of the command.
    pub(crate) fn suspended(command: &mut Command) -> io::Result<Self> {
        // SAFETY: the call gives a new handle, which nobody else closes. It is not inherited:
        // a copy in the program would keep the job open.
        let job = unsafe {
            let job = CreateJobObjectW(None, None).map_err(system_error)?;
            OwnedHandle::from_raw_handle(job.0)
        };
        limit(&job, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
        let mut child = command
            .creation_flags((CREATE_NO_WINDOW | CREATE_SUSPENDED).0)
            .spawn()?;
        // SAFETY: both handles are open, and the program has not run yet.
        let entered = unsafe {
            AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
        };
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
        let _ = limit(&self.job, JOB_OBJECT_LIMIT::default());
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

fn limit(job: &OwnedHandle, flags: JOB_OBJECT_LIMIT) -> io::Result<()> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = flags;
    // SAFETY: the structure is the one this class asks for, and outlives the call.
    unsafe {
        SetInformationJobObject(
            HANDLE(job.as_raw_handle()),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )
    }
    .map_err(system_error)
}

/// Starts a program at the head of a job of its own, so `kill_group` reaches what it starts.
pub(crate) fn spawn_group(command: &mut Command) -> io::Result<Leader> {
    let leader = Leader::suspended(command)?;
    leader.resume()?;
    Ok(leader)
}

/// Kills a program of `spawn_group` with everything it started.
pub(crate) fn kill_group(leader: &Leader) {
    // SAFETY: the job is open while the leader lives. Killing it twice does nothing.
    let _ = unsafe { TerminateJobObject(HANDLE(leader.job.as_raw_handle()), 1) };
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
            let user = format!(";;;{})", user().unwrap());
            assert!(entries.iter().any(|e| e.ends_with(&user)), "{rules}");
            assert!(entries.iter().any(|e| e.ends_with(";;;SY)")), "{rules}");
        }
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
