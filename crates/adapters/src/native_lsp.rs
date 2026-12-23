//! The language servers Pr00fview knows how to run. It ships none of them: it uses the one
//! of the project or of the machine, and installs a missing one with its official tool.
use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, PoisonError, atomic::AtomicBool},
};

use pr00fview_core::ports::lsp::{LanguageServer, LanguageSession};

use crate::external::{DEADLINE, HANDSHAKE_DEADLINE, ServerProcesses};
use crate::{lsp, sha256::Sha256, trust};

pub struct NativeServer {
    /// The id its permission is stored under.
    pub id: &'static str,
    pub name: &'static str,
    pub suffixes: &'static [&'static str],
    language: &'static str,
    program: &'static str,
    args: &'static [&'static str],
    /// The official way to get it; none when it comes with a toolchain installed by hand.
    install: Option<&'static [&'static str]>,
}

/// Stands for Pr00fview's own folder of installed tools in an install command.
const TOOLS: &str = "{tools}";

/// Pr00fview's own folder of installed tools, so nothing global changes.
fn tools_dir(data: &Path) -> PathBuf {
    data.join("pr00fview/tools")
}

fn data_dir() -> Option<PathBuf> {
    let var = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
    };
    var("XDG_DATA_HOME").or_else(|| var("HOME").map(|home| home.join(".local/share")))
}

/// Where servers are looked for: `PATH`, then what Pr00fview installed, then Mason's.
pub fn search_path() -> Option<OsString> {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(data) = data_dir() {
        dirs.push(tools_dir(&data).join("node_modules/.bin"));
        dirs.push(data.join("nvim/mason/bin"));
    }
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".blood/bin"));
    }
    env::join_paths(dirs).ok()
}

/// Where rustup is asked: a folder may name any toolchain, even one of its own, so until it
/// is trusted the user's default one is meant.
fn toolchain_folder(workspace: &Path) -> &Path {
    match trust::answer(workspace) {
        Some(true) => workspace,
        _ => Path::new("/"),
    }
}

/// Device, inode, size, and when its content and the file itself last changed.
type Stamp = (u64, u64, u64, [i64; 4]);

fn stamp(meta: &fs::Metadata) -> Stamp {
    let times = [
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    ];
    (meta.dev(), meta.ino(), meta.len(), times)
}

pub const SERVERS: [NativeServer; 4] = [
    NativeServer {
        id: "rust-lsp",
        name: "rust-analyzer",
        suffixes: &[".rs"],
        language: "rust",
        program: "rust-analyzer",
        args: &[],
        install: Some(&["rustup", "component", "add", "rust-analyzer"]),
    },
    NativeServer {
        id: "typescript-lsp",
        name: "TypeScript Language Server",
        suffixes: &[".ts", ".tsx"],
        language: "typescript",
        program: "typescript-language-server",
        args: &["--stdio"],
        install: Some(&[
            "npm",
            "install",
            "--prefix",
            TOOLS,
            "typescript-language-server",
            "typescript",
        ]),
    },
    NativeServer {
        id: "lean-lsp",
        name: "Lean server",
        suffixes: &[".lean"],
        language: "lean4",
        program: "lake",
        args: &["serve"],
        install: None,
    },
    // Its installer is a script run from the repository's head: left to the user.
    NativeServer {
        id: "blood-lsp",
        name: "Blood server",
        suffixes: &[".blood"],
        language: "blood",
        program: "blood",
        args: &["lsp"],
        install: None,
    },
];

impl NativeServer {
    /// What to type to get it.
    pub fn install_command(&self) -> Option<String> {
        let tools = data_dir().map(|data| tools_dir(&data))?;
        self.install
            .map(|words| words.join(" ").replace(TOOLS, &tools.to_string_lossy()))
    }

    /// The program to launch in `workspace`: the one the project installed, else the one
    /// found in `path`. Nothing of the project is run, and its choice of Rust toolchain
    /// only counts once the folder is trusted.
    pub fn find(&self, workspace: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
        self.find_from(workspace, toolchain_folder(workspace), path)
    }

    /// `asking` is the folder whose toolchain rustup answers about.
    fn find_from(&self, workspace: &Path, asking: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
        let local = workspace.join("node_modules/.bin").join(self.program);
        if self.language == "typescript" && local.is_file() {
            return Some(local);
        }
        let found = env::split_paths(path?)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(self.program))
            .find(|file| file.is_file())?;
        // A rustup proxy exists even when its toolchain lacks the component.
        let proxy = fs::canonicalize(&found)
            .is_ok_and(|real| real.file_name().is_some_and(|name| name == "rustup"));
        if !proxy {
            return Some(found);
        }
        let asked = Command::new(found.with_file_name("rustup"))
            .args(["which", self.program])
            .current_dir(asking)
            // Looking for a program never downloads a toolchain.
            .env("RUSTUP_AUTO_INSTALL", "0")
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        let real = PathBuf::from(String::from_utf8(asked.stdout).ok()?.trim());
        real.is_file().then_some(real)
    }

    /// Identifies what a permission is given to: which file, and what it holds.
    pub fn digest(&self, program: &Path) -> io::Result<String> {
        // Asked each time a file opens, and a server is tens of megabytes: read again only
        // when the file changed. Its change time cannot be set by a program.
        static READ: Mutex<BTreeMap<PathBuf, (Stamp, String)>> = Mutex::new(BTreeMap::new());
        let read = || READ.lock().unwrap_or_else(PoisonError::into_inner);
        let mut file = fs::File::open(program)?;
        let stamp = stamp(&file.metadata()?);
        if let Some((seen, digest)) = read().get(program)
            && *seen == stamp
        {
            return Ok(digest.clone());
        }
        let mut hash = Sha256::new();
        let name = program.as_os_str().as_encoded_bytes();
        hash.update(&(name.len() as u64).to_le_bytes());
        hash.update(name);
        let mut part = vec![0; 64 * 1024];
        loop {
            match file.read(&mut part)? {
                0 => break,
                n => hash.update(&part[..n]),
            }
        }
        let digest = hash.finalize_hex();
        read().insert(program.to_owned(), (stamp, digest.clone()));
        Ok(digest)
    }

    /// Installs it with its official tool. Blocking, and it goes to the network.
    pub fn install(&self, workspace: &Path) -> io::Result<()> {
        let Some([tool, args @ ..]) = self.install else {
            return Err(io::Error::other(format!(
                "{} has no automatic install",
                self.name
            )));
        };
        // Only rustup needs to see the project's toolchain; a project's npm settings must
        // not choose where a global package comes from.
        let folder = if *tool == "rustup" {
            toolchain_folder(workspace).to_owned()
        } else {
            env::temp_dir()
        };
        let tools = tools_dir(&data_dir().ok_or(io::ErrorKind::NotFound)?);
        let args = args.iter().map(|&a| match a {
            TOOLS => tools.clone().into_os_string(),
            _ => a.into(),
        });
        let out = Command::new(tool)
            .args(args)
            .current_dir(folder)
            .stdin(Stdio::null())
            .output()?;
        if out.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&out.stderr);
        let last = said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("");
        Err(io::Error::other(format!("{tool}: {last}")))
    }

    /// The server for one workspace. `grant` is the stored permission, if any.
    pub fn bind(
        &'static self,
        workspace: &Path,
        grant: Option<&str>,
        processes: &ServerProcesses,
    ) -> Box<dyn LanguageServer> {
        Box::new(Bound {
            server: self,
            workspace: workspace.to_owned(),
            grant: grant.map(str::to_owned),
            processes: processes.clone(),
        })
    }
}

struct Bound {
    server: &'static NativeServer,
    workspace: PathBuf,
    grant: Option<String>,
    processes: ServerProcesses,
}

impl LanguageServer for Bound {
    fn id(&self) -> &str {
        self.server.id
    }

    fn name(&self) -> &str {
        self.server.name
    }

    fn handles(&self, file: &Path) -> bool {
        let name = file.as_os_str().as_encoded_bytes();
        self.server
            .suffixes
            .iter()
            .any(|suffix| name.ends_with(suffix.as_bytes()))
    }

    fn start(&self, cancel: &AtomicBool) -> Result<Box<dyn LanguageSession>, String> {
        let name = self.server.name;
        let grant = self
            .grant
            .as_deref()
            .ok_or_else(|| format!("{name} is not allowed to run in this project."))?;
        let path = search_path();
        let program = self
            .server
            .find(&self.workspace, path.as_deref())
            .ok_or_else(|| format!("{name} is not installed."))?;
        if self
            .server
            .digest(&program)
            .map_err(|e| format!("{name}: {e}"))?
            != grant
        {
            return Err(format!(
                "{name} changed since it was allowed. Allow it again in Extensions."
            ));
        }
        let launch = lsp::Launch {
            name: name.into(),
            language: self.server.language.into(),
            program,
            args: self.server.args.iter().map(|&a| a.to_owned()).collect(),
            workspace: self.workspace.clone(),
            handshake: HANDSHAKE_DEADLINE,
            request: DEADLINE,
        };
        Ok(Box::new(lsp::Session::start(
            launch,
            &self.processes,
            cancel,
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn program(dir: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let file = dir.join(name);
        fs::write(&file, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        file
    }

    #[test]
    fn the_server_of_the_project_wins_and_nothing_runs_without_permission() {
        let dir = tempfile::tempdir().unwrap();
        let (workspace, machine) = (dir.path().join("w"), dir.path().join("bin"));
        let typescript = &SERVERS[1];
        let path = Some(machine.as_os_str());
        fs::create_dir_all(&workspace).unwrap();
        assert_eq!(typescript.find(&workspace, path), None);
        let installed = program(&machine, "typescript-language-server");
        assert_eq!(typescript.find(&workspace, path), Some(installed));
        let local = program(
            &workspace.join("node_modules/.bin"),
            "typescript-language-server",
        );
        assert_eq!(typescript.find(&workspace, path), Some(local.clone()));

        let before = typescript.digest(&local).unwrap();
        fs::write(&local, "#!/bin/sh\nexit 1\n").unwrap();
        assert_ne!(typescript.digest(&local).unwrap(), before);

        // The same size and date do not pass for the same program.
        let written = fs::metadata(&local).unwrap().modified().unwrap();
        let allowed = typescript.digest(&local).unwrap();
        fs::write(&local, "#!/bin/sh\nexit 2\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&local)
            .and_then(|file| file.set_modified(written))
            .unwrap();
        assert_ne!(typescript.digest(&local).unwrap(), allowed);

        let server = typescript.bind(&workspace, None, &ServerProcesses::default());
        let refused = server.start(&AtomicBool::new(false)).err().unwrap();
        assert!(refused.contains("not allowed"), "{refused}");
    }

    #[test]
    fn rustup_is_asked_away_from_a_folder_that_is_not_trusted_and_downloads_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (workspace, machine) = (dir.path().join("w"), dir.path().join("bin"));
        fs::create_dir_all(&workspace).unwrap();
        // Never answered about, so not trusted.
        assert_eq!(toolchain_folder(&workspace), Path::new("/"));

        let answer = program(dir.path(), "real");
        let rustup = program(&machine, "rustup");
        let (log, shown) = (dir.path().join("log"), answer.display());
        let script = format!(
            "#!/bin/sh\necho \"$PWD $RUSTUP_AUTO_INSTALL $*\" >> '{}'\necho '{shown}'\n",
            log.display()
        );
        fs::write(&rustup, script).unwrap();
        std::os::unix::fs::symlink(&rustup, machine.join("rust-analyzer")).unwrap();
        let found = SERVERS[0].find(&workspace, Some(machine.as_os_str()));
        assert_eq!(found, Some(answer));
        let asked = fs::read_to_string(&log).unwrap();
        assert_eq!(asked, "/ 0 which rust-analyzer\n");
    }
}
