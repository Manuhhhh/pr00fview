//! Bounded, deterministic observation of saved inputs. An incomplete snapshot
//! is an error, not a weaker key that could accidentally be called current.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

use super::{Target, resolve};
use crate::sha256::Sha256;

const MAX_ENTRIES: usize = 16_384;
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_DEPTH: usize = 64;

pub(super) fn snapshot(provider: &str, target: &Target, runtime: &Path) -> Result<String, String> {
    let mut snapshot = Snapshot {
        hash: Sha256::new(),
        entries: MAX_ENTRIES,
        bytes: MAX_BYTES,
    };
    for field in [
        "proofview-local-execution-v1".as_bytes(),
        provider.as_bytes(),
        target.workspace.as_os_str().as_encoded_bytes(),
        target.package.as_os_str().as_encoded_bytes(),
        target.file.as_os_str().as_encoded_bytes(),
        target.launcher.as_os_str().as_encoded_bytes(),
        target.executable.as_os_str().as_encoded_bytes(),
        runtime.as_os_str().as_encoded_bytes(),
    ] {
        snapshot.field(field);
    }
    snapshot.file(runtime)?;
    snapshot.directory(&target.workspace, &target.workspace, 0)?;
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

    fn directory(&mut self, workspace: &Path, path: &Path, depth: usize) -> Result<(), String> {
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
            let name = entry.file_name();
            if name == ".git" {
                continue;
            }
            let entry_path = entry.path();
            if private_input(&entry_path) {
                return Err(at(&entry_path, "unobserved private input"));
            }
            let kind = entry.file_type().map_err(|error| at(&entry_path, error))?;
            if kind.is_dir() {
                self.field(b"directory");
                self.field(name.as_encoded_bytes());
                self.directory(workspace, &entry_path, depth + 1)?;
            } else if kind.is_file() {
                self.field(b"file");
                self.field(name.as_encoded_bytes());
                self.file(&entry_path)?;
            } else if kind.is_symlink() {
                self.field(b"link");
                self.field(name.as_encoded_bytes());
                let resolved = resolve(&entry_path)?;
                let relative = resolved
                    .strip_prefix(workspace)
                    .map_err(|_| at(&entry_path, "dependency outside the workspace"))?;
                if relative.components().any(|part| part.as_os_str() == ".git")
                    || private_input(&resolved)
                {
                    return Err(at(&entry_path, "unobserved symlink target"));
                }
                self.field(relative.as_os_str().as_encoded_bytes());
                // That target's bytes are observed via its real directory entry.
            } else {
                return Err(at(&entry_path, "unobserved special file"));
            }
        }
        self.field(b"end-directory");
        Ok(())
    }

    fn file(&mut self, path: &Path) -> Result<(), String> {
        let mut file = regular_file(path).map_err(|error| at(path, error))?;
        let meta = file.metadata().map_err(|error| at(path, error))?;
        let length = meta.len();
        self.bytes = self
            .bytes
            .checked_sub(length)
            .ok_or_else(|| at(path, "workspace snapshot exceeds byte limit"))?;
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
        }
        let after = file.metadata().map_err(|error| at(path, error))?;
        if read != length
            || after.modified().ok() != meta.modified().ok()
            || (after.ctime(), after.ctime_nsec()) != (meta.ctime(), meta.ctime_nsec())
        {
            return Err(at(path, "input changed during snapshot"));
        }
        Ok(())
    }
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
