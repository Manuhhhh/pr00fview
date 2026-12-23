//! The language servers Pr00fview knows how to run. It ships none of them: it uses the one
//! of the project or of the machine, and installs a missing one with its official tool.
use std::{
    env,
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
    time::UNIX_EPOCH,
};

use pr00fview_core::ports::lsp::{LanguageServer, LanguageSession};

use crate::external::{DEADLINE, HANDSHAKE_DEADLINE, ServerProcesses};
use crate::{lsp, sha256::Sha256};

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
    /// found in `path`. Nothing of the project is run.
    pub fn find(&self, workspace: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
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
            .current_dir(workspace)
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        let real = PathBuf::from(String::from_utf8(asked.stdout).ok()?.trim());
        real.is_file().then_some(real)
    }

    /// Identifies what a permission is given to: which file, as it was written.
    pub fn digest(&self, program: &Path) -> io::Result<String> {
        let meta = fs::metadata(program)?;
        let written = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let mut hash = Sha256::new();
        for field in [
            program.as_os_str().as_encoded_bytes(),
            &meta.len().to_le_bytes(),
            &written.to_le_bytes(),
        ] {
            hash.update(&(field.len() as u64).to_le_bytes());
            hash.update(field);
        }
        Ok(hash.finalize_hex())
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
            workspace.to_owned()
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

        let server = typescript.bind(&workspace, None, &ServerProcesses::default());
        let refused = server.start(&AtomicBool::new(false)).err().unwrap();
        assert!(refused.contains("not allowed"), "{refused}");
    }
}
