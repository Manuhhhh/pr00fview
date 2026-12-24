//! Pending parts of the port: odd/tasks/windows-support.md.
use std::{
    fs, io,
    os::windows::{
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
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
        Storage::FileSystem::CreateDirectoryW,
        System::Threading::{CREATE_NO_WINDOW, GetCurrentProcess, OpenProcessToken},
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

pub(crate) fn symlink(_: impl AsRef<Path>, _: impl AsRef<Path>) -> io::Result<()> {
    unsupported("copying a link")
}

pub(crate) fn open_nofollow(_: &Path) -> io::Result<fs::File> {
    unsupported("copying a file")
}

pub(crate) fn rename_noreplace(_: &Path, _: &Path) -> io::Result<()> {
    unsupported("moving a file")
}

pub(crate) fn is_writable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| !meta.permissions().readonly())
}

/// Without a group, what the program starts would outlive it.
pub(crate) fn spawn_group(_: &mut Command) -> io::Result<Child> {
    unsupported("running a program that stays open")
}

/// `spawn_group` starts nothing yet.
pub(crate) fn kill_group(_: &Child) {}

#[cfg(test)]
mod tests {
    use super::*;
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
