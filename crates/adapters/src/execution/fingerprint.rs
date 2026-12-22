//! Bounded, deterministic observation of saved inputs. An incomplete snapshot
//! is an error, not a weaker key that could accidentally be called current.
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use super::{Target, cancelled, resolve};
use crate::sha256::Sha256;

const MAX_ENTRIES: usize = 16_384;
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_DEPTH: usize = 64;

pub(super) fn node_snapshot(
    provider: &str,
    target: &Target,
    launcher: File,
    unpinned: &str,
) -> Result<String, String> {
    // Inspect but never execute a tool for freshness. A shell wrapper can
    // select another runtime even when its own shell path is absolute.
    let mut header = Vec::new();
    BufReader::new(launcher)
        .take(256)
        .read_until(b'\n', &mut header)
        .map_err(|error| error.to_string())?;
    let runtime = std::str::from_utf8(&header)
        .ok()
        .and_then(|line| line.strip_suffix('\n')?.strip_prefix("#!"))
        .filter(|path| !path.bytes().any(|byte| byte.is_ascii_whitespace()))
        .map(Path::new)
        .filter(|path| path.is_absolute() && path.file_name().is_some_and(|name| name == "node"))
        .ok_or(unpinned)?;
    let runtime = resolve(runtime)?;
    if !runtime.starts_with(&target.workspace) {
        return Err(unpinned.into());
    }
    // A script called `node` could itself dispatch through PATH. Only accept
    // a direct native interpreter that is included in the saved inputs.
    let mut interpreter = regular_file(&runtime).map_err(|error| error.to_string())?;
    let mode = interpreter
        .metadata()
        .map_err(|error| error.to_string())?
        .mode();
    let mut magic = [0; 4];
    if mode & 0o111 == 0
        || interpreter.read_exact(&mut magic).is_err()
        || !matches!(
            &magic,
            b"\x7fELF" | b"\xcf\xfa\xed\xfe" | b"\xca\xfe\xba\xbe"
        )
    {
        return Err(unpinned.into());
    }
    observe(provider, target, Some(&runtime), &Inputs::Full)
}

pub(super) fn source_snapshot(provider: &str, target: &Target) -> Result<String, String> {
    observe(provider, target, None, &Inputs::Sources(None))
}

pub(super) fn stage(
    provider: &str,
    target: &Target,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let source = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&target.workspace)
        .map_err(|error| at(&target.workspace, error))?;
    observe(
        provider,
        target,
        None,
        &Inputs::Sources(Some(CopyTo {
            source,
            destination,
            cancel,
        })),
    )
}

// An identifier for copied sources is not a freshness key: the tool and
// its dependency closure still need to be observed separately.
enum Inputs<'a> {
    Full,
    Sources(Option<CopyTo<'a>>),
}

struct CopyTo<'a> {
    source: File,
    destination: &'a Path,
    cancel: &'a AtomicBool,
}

fn observe(
    provider: &str,
    target: &Target,
    runtime: Option<&Path>,
    inputs: &Inputs<'_>,
) -> Result<String, String> {
    let mut snapshot = Snapshot {
        hash: Sha256::new(),
        entries: MAX_ENTRIES,
        bytes: MAX_BYTES,
    };
    for field in [
        "pr00fview-local-execution-v1".as_bytes(),
        provider.as_bytes(),
        target.workspace.as_os_str().as_encoded_bytes(),
        target.package.as_os_str().as_encoded_bytes(),
        target.file.as_os_str().as_encoded_bytes(),
        target.launcher.as_os_str().as_encoded_bytes(),
        target.executable.as_os_str().as_encoded_bytes(),
        runtime.map_or(b"", |path| path.as_os_str().as_encoded_bytes()),
    ] {
        snapshot.field(field);
    }
    if let Some(runtime) = runtime {
        snapshot.file(runtime, regular_file(runtime), None)?;
    }
    snapshot.directory(&target.workspace, &target.workspace, 0, inputs)?;
    Ok(snapshot.hash.finalize_hex())
}

/// Refuse special files (and avoid blocking if a file turns into a pipe while
/// opening it). We only open a resolved runtime or entries in the workspace.
pub(super) fn regular_file(path: &Path) -> io::Result<File> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    Ok(file)
}

struct Snapshot {
    hash: Sha256,
    entries: usize,
    bytes: u64,
}

impl Snapshot {
    fn field(&mut self, bytes: &[u8]) {
        self.hash.update(&(bytes.len() as u64).to_le_bytes());
        self.hash.update(bytes);
    }

    fn directory(
        &mut self,
        workspace: &Path,
        path: &Path,
        depth: usize,
        inputs: &Inputs<'_>,
    ) -> Result<(), String> {
        let (sources_only, copy) = match inputs {
            Inputs::Full => (false, None),
            Inputs::Sources(copy) => (true, copy.as_ref()),
        };
        if depth > MAX_DEPTH {
            return Err(at(path, "workspace is too deeply nested"));
        }
        let mut entries = Vec::new();
        for entry in fs::read_dir(path).map_err(|error| at(path, error))? {
            let entry = entry.map_err(|error| at(path, error))?;
            self.entries = self
                .entries
                .checked_sub(1)
                .ok_or_else(|| at(path, "too many workspace inputs"))?;
            entries.push(entry);
        }
        entries.sort_unstable_by_key(|entry| entry.file_name());
        for entry in entries {
            if copy.is_some_and(|copy| cancelled(copy.cancel)) {
                return Err("workspace copy cancelled".into());
            }
            let name = entry.file_name();
            if name == ".git" {
                continue;
            }
            let entry_path = entry.path();
            if sources_only && name == "node_modules" {
                if let Some(copy) = copy {
                    link_packages(workspace, &entry_path, copy)?;
                }
                continue;
            }
            // Sources are copied without secrets or build output, so the tool
            // cannot read them from the copy. A full observation still refuses.
            if sources_only && (private_input(&entry_path) || build_output(&entry_path)) {
                continue;
            }
            if private_input(&entry_path) {
                return Err(at(&entry_path, "unobserved private input"));
            }
            let kind = entry.file_type().map_err(|error| at(&entry_path, error))?;
            let copy_path = copy.map(|copy| {
                copy.destination
                    .join(entry_path.strip_prefix(workspace).expect("workspace entry"))
            });
            if kind.is_dir() {
                self.field(b"directory");
                self.field(name.as_encoded_bytes());
                if let Some(path) = &copy_path {
                    fs::create_dir(path).map_err(|error| at(path, error))?;
                }
                self.directory(workspace, &entry_path, depth + 1, inputs)?;
            } else if kind.is_file() {
                self.field(b"file");
                self.field(name.as_encoded_bytes());
                let input = match copy {
                    Some(copy) => confined_file(
                        &copy.source,
                        entry_path.strip_prefix(workspace).expect("workspace entry"),
                    ),
                    None => regular_file(&entry_path),
                };
                self.file(&entry_path, input, copy_path.as_deref())?;
            } else if kind.is_symlink() {
                self.field(b"link");
                self.field(name.as_encoded_bytes());
                let resolved = resolve(&entry_path)?;
                let relative = resolved
                    .strip_prefix(workspace)
                    .map_err(|_| at(&entry_path, "dependency outside the workspace"))?;
                if sources_only && omitted(workspace, relative) {
                    self.field(b"omitted input");
                    continue;
                }
                if relative.components().any(|part| part.as_os_str() == ".git")
                    || private_input(&resolved)
                {
                    return Err(at(&entry_path, "unobserved symlink target"));
                }
                self.field(relative.as_os_str().as_encoded_bytes());
                // The real entry supplies the bytes. Rebase even absolute links
                // so project-relative imports never point back to the original.
                if let Some(path) = copy_path {
                    let mut link: PathBuf = std::iter::repeat_n("..", depth).collect();
                    link.push(relative);
                    if link.as_os_str().is_empty() {
                        link.push(".");
                    }
                    symlink(link, &path).map_err(|error| at(&path, error))?;
                }
            } else {
                return Err(at(&entry_path, "unobserved special file"));
            }
        }
        self.field(b"end-directory");
        Ok(())
    }

    fn file(
        &mut self,
        path: &Path,
        input: io::Result<File>,
        copy: Option<&Path>,
    ) -> Result<(), String> {
        let mut file = input.map_err(|error| at(path, error))?;
        let meta = file.metadata().map_err(|error| at(path, error))?;
        if copy.is_some() && (!meta.is_file() || meta.nlink() != 1 || meta.mode() & 0o7000 != 0) {
            return Err(at(path, "cannot copy a special or shared file"));
        }
        let length = meta.len();
        self.bytes = self
            .bytes
            .checked_sub(length)
            .ok_or_else(|| at(path, "workspace snapshot exceeds byte limit"))?;
        let mut output = copy
            .map(File::create_new)
            .transpose()
            .map_err(|error| at(path, error))?;
        self.field(&meta.mode().to_le_bytes());
        self.hash.update(&length.to_le_bytes());
        let mut input = (&mut file).take(length + 1);
        let mut buffer = [0; 16 * 1024];
        let mut read = 0;
        loop {
            let count = input.read(&mut buffer).map_err(|error| at(path, error))?;
            if count == 0 {
                break;
            }
            read += count as u64;
            self.hash.update(&buffer[..count]);
            if let Some(output) = &mut output {
                output
                    .write_all(&buffer[..count])
                    .map_err(|error| at(path, error))?;
            }
        }
        let after = file.metadata().map_err(|error| at(path, error))?;
        if read != length
            || after.modified().ok() != meta.modified().ok()
            || (after.ctime(), after.ctime_nsec()) != (meta.ctime(), meta.ctime_nsec())
        {
            return Err(at(path, "input changed during snapshot"));
        }
        if let Some(output) = output {
            output
                .set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777))
                .map_err(|error| at(path, error))?;
        }
        Ok(())
    }
}

// Resolve every source component beneath the already opened workspace, never
// following a directory replaced by a symlink while it is being copied.
fn confined_file(root: &File, path: &Path) -> io::Result<File> {
    let mut parent = root.try_clone()?;
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        let name = CString::new(part.as_os_str().as_encoded_bytes())?;
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | if parts.peek().is_some() {
                libc::O_DIRECTORY
            } else {
                0
            };
        // SAFETY: both the directory descriptor and NUL-terminated name
        // remain valid for the call; a successful result is uniquely owned.
        let next = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
        if next < 0 {
            return Err(io::Error::last_os_error());
        }
        parent = unsafe { File::from_raw_fd(next) };
    }
    Ok(parent)
}

// Installed packages are used in place: they are too large to copy and the
// copy is not a sandbox. Links that leave the workspace stay out.
fn link_packages(workspace: &Path, path: &Path, copy: &CopyTo<'_>) -> Result<(), String> {
    let inside = resolve(path).is_ok_and(|target| target.starts_with(workspace) && target.is_dir());
    if inside {
        let destination = copy
            .destination
            .join(path.strip_prefix(workspace).expect("workspace entry"));
        symlink(path, &destination).map_err(|error| at(&destination, error))?;
    }
    Ok(())
}

// Links that point at anything the copy leaves out are left out too.
fn omitted(workspace: &Path, relative: &Path) -> bool {
    let mut path = workspace.to_path_buf();
    relative.components().any(|part| {
        path.push(part);
        part.as_os_str() == "node_modules" || private_input(&path) || build_output(&path)
    })
}

// The name alone is not enough: a source directory may be called `target`.
fn build_output(path: &Path) -> bool {
    let manifest = match path.file_name().and_then(|name| name.to_str()) {
        Some("target") => "Cargo.toml",
        Some("dist") => "package.json",
        _ => return false,
    };
    path.is_dir() && path.with_file_name(manifest).is_file()
}

fn private_input(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name == ".env"
                || name.starts_with(".env.")
                || matches!(name, ".npmrc" | ".netrc" | ".ssh" | ".gnupg")
                || matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("pem" | "key" | "p12" | "pfx")
                )
        })
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}
