//! The language servers and linters Pr00fview knows how to run. It ships none of them: it uses
//! the one of the project or of the machine, and installs a missing one the official way.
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

use pr00fview_core::{
    domain::{
        diagnostic::{Diagnostic, Severity},
        files::{DOCKERFILE, claims},
    },
    ports::{
        files::FileReader,
        lint::Linter,
        lsp::{LanguageServer, LanguageSession},
    },
};
use serde_json::Value;

use crate::external::{
    DEADLINE, HANDSHAKE_DEADLINE, LINT_DEADLINE, MAX_DIAGNOSTICS, MAX_MESSAGE_CHARS,
    MAX_SENT_BYTES, ServerProcesses,
};
use crate::{
    lsp,
    sha256::Sha256,
    supervisor::{self, Termination},
    trust, update,
};

pub struct NativeTool {
    /// The id its permission is stored under.
    pub id: &'static str,
    pub name: &'static str,
    pub suffixes: &'static [&'static str],
    /// What a server calls the language of its files; a linter has no use for it.
    language: &'static str,
    program: &'static str,
    args: &'static [&'static str],
    /// The official way to get it; none when it comes with a toolchain installed by hand.
    install: Option<Source>,
}

#[derive(Clone, Copy)]
enum Source {
    /// A command of its official tool.
    Command(&'static [&'static str]),
    /// The program itself, for this machine, with its SHA-256.
    Download {
        url: &'static str,
        sum: &'static str,
    },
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
        dirs.push(tools_dir(&data).join("bin"));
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

pub const SERVERS: [NativeTool; 5] = [
    NativeTool {
        id: "rust-lsp",
        name: "rust-analyzer",
        suffixes: &[".rs"],
        language: "rust",
        program: "rust-analyzer",
        args: &[],
        install: Some(Source::Command(&[
            "rustup",
            "component",
            "add",
            "rust-analyzer",
        ])),
    },
    NativeTool {
        id: "typescript-lsp",
        name: "TypeScript Language Server",
        suffixes: &[".ts", ".tsx"],
        language: "typescript",
        program: "typescript-language-server",
        args: &["--stdio"],
        install: Some(Source::Command(&[
            "npm",
            "install",
            "--prefix",
            TOOLS,
            "typescript-language-server",
            "typescript",
        ])),
    },
    NativeTool {
        id: "lean-lsp",
        name: "Lean server",
        suffixes: &[".lean"],
        language: "lean4",
        program: "lake",
        args: &["serve"],
        install: None,
    },
    // Its installer is a script run from the repository's head: left to the user.
    NativeTool {
        id: "blood-lsp",
        name: "Blood server",
        suffixes: &[".blood"],
        language: "blood",
        program: "blood",
        args: &["lsp"],
        install: None,
    },
    NativeTool {
        id: "docker-lsp",
        name: "Dockerfile Language Server",
        suffixes: &[DOCKERFILE],
        language: "dockerfile",
        program: "docker-langserver",
        args: &["--stdio"],
        install: Some(Source::Command(&[
            "npm",
            "install",
            "--prefix",
            TOOLS,
            "dockerfile-language-server-nodejs",
        ])),
    },
];

pub const LINTERS: [NativeTool; 1] = [NativeTool {
    id: "docker-lint",
    name: "hadolint",
    suffixes: &[DOCKERFILE],
    language: "dockerfile",
    program: "hadolint",
    // The text goes through its input: what it found is no failure.
    args: &["--no-fail", "--format", "json", "-"],
    install: HADOLINT,
}];

macro_rules! hadolint {
    ($file:literal, $sum:literal) => {
        Some(Source::Download {
            url: concat!(
                "https://github.com/hadolint/hadolint/releases/download/v2.17.0/",
                $file
            ),
            sum: $sum,
        })
    };
}

/// Its release for this machine. The sums are those of its `checksums.sha256`.
const HADOLINT: Option<Source> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    hadolint!(
        "hadolint-linux-x86_64",
        "f6b18723466c74b16396a3d9a7018a7822592978a7246ddb6f4e2de1357706b3"
    )
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    hadolint!(
        "hadolint-linux-arm64",
        "10253e832d05a2a0abeae267260d2b046517b7e6249340f55672b6eb300f6ecf"
    )
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    hadolint!(
        "hadolint-macos-x86_64",
        "e72f0589bdc81a19cc83e4f5ca2f8c74be812fc6c158aacc04a3b56cfe944dc4"
    )
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    hadolint!(
        "hadolint-macos-arm64",
        "bb33421eb8104943f62039656aeb8396a2fbc129a3f83f658217c54ca10c04f2"
    )
} else {
    None
};

impl NativeTool {
    /// What to type to get it.
    pub fn install_command(&self) -> Option<String> {
        let tools = data_dir().map(|data| tools_dir(&data))?;
        Some(match self.install? {
            Source::Command(words) => words.join(" ").replace(TOOLS, &tools.to_string_lossy()),
            Source::Download { url, .. } => {
                let target = tools.join("bin").join(self.program);
                format!("curl -fL {url} -o {}", target.display())
            }
        })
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
        let tools = tools_dir(&data_dir().ok_or(io::ErrorKind::NotFound)?);
        let (tool, args) = match self.install {
            Some(Source::Command([tool, args @ ..])) => (tool, args),
            Some(Source::Download { url, sum }) => {
                let folder = tools.join("bin");
                fs::create_dir_all(&folder)?;
                return update::download(url, sum, &folder.join(self.program))
                    .map_err(|e| io::Error::other(format!("{}: {e}", self.name)));
            }
            _ => {
                return Err(io::Error::other(format!(
                    "{} has no automatic install",
                    self.name
                )));
            }
        };
        // Only rustup needs to see the project's toolchain; a project's npm settings must
        // not choose where a global package comes from.
        let folder = if *tool == "rustup" {
            toolchain_folder(workspace).to_owned()
        } else {
            env::temp_dir()
        };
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

    /// The linter for one workspace. `grant` is the stored permission, if any.
    pub fn bind_linter(&'static self, workspace: &Path, grant: Option<&str>) -> Box<dyn Linter> {
        Box::new(BoundLinter(self.bound(workspace, grant)))
    }

    fn bound(&'static self, workspace: &Path, grant: Option<&str>) -> Bound {
        Bound {
            tool: self,
            workspace: workspace.to_owned(),
            grant: grant.map(str::to_owned),
        }
    }

    /// The server for one workspace. `grant` is the stored permission, if any.
    pub fn bind(
        &'static self,
        workspace: &Path,
        grant: Option<&str>,
        processes: &ServerProcesses,
    ) -> Box<dyn LanguageServer> {
        Box::new(BoundServer(self.bound(workspace, grant), processes.clone()))
    }
}

/// A tool in one workspace, with the permission it has there.
struct Bound {
    tool: &'static NativeTool,
    workspace: PathBuf,
    grant: Option<String>,
}

impl Bound {
    fn handles(&self, file: &Path) -> bool {
        self.tool.suffixes.iter().any(|s| claims(s, file))
    }

    /// The program to run, unless it is not the one permission was given to.
    fn permitted(&self) -> Result<PathBuf, String> {
        let name = self.tool.name;
        let grant = self.grant.as_deref().ok_or_else(|| {
            format!("{name} is not allowed to run in this project. Allow it in Extensions.")
        })?;
        let program = self
            .tool
            .find(&self.workspace, search_path().as_deref())
            .ok_or_else(|| format!("{name} is not installed."))?;
        let digest = self.tool.digest(&program);
        if digest.map_err(|e| format!("{name}: {e}"))? != grant {
            return Err(format!(
                "{name} changed since it was allowed. Allow it again in Extensions."
            ));
        }
        Ok(program)
    }
}

struct BoundServer(Bound, ServerProcesses);

impl LanguageServer for BoundServer {
    fn id(&self) -> &str {
        self.0.tool.id
    }

    fn name(&self) -> &str {
        self.0.tool.name
    }

    fn handles(&self, file: &Path) -> bool {
        self.0.handles(file)
    }

    fn start(&self, cancel: &AtomicBool) -> Result<Box<dyn LanguageSession>, String> {
        let Self(bound, processes) = self;
        let launch = lsp::Launch {
            name: bound.tool.name.into(),
            language: bound.tool.language.into(),
            program: bound.permitted()?,
            args: bound.tool.args.iter().map(|&a| a.to_owned()).collect(),
            workspace: bound.workspace.clone(),
            handshake: HANDSHAKE_DEADLINE,
            request: DEADLINE,
        };
        Ok(Box::new(lsp::Session::start(launch, processes, cancel)?))
    }
}

struct BoundLinter(Bound);

impl Linter for BoundLinter {
    fn name(&self) -> &str {
        self.0.tool.name
    }

    fn handles(&self, file: &Path) -> bool {
        self.0.handles(file)
    }

    fn lint(
        &self,
        file: &Path,
        reader: &dyn FileReader,
        cancel: &AtomicBool,
    ) -> Result<Vec<Diagnostic>, String> {
        let name = self.name();
        let program = self.0.permitted()?;
        let text = reader
            .read(file)
            .ok()
            .filter(|bytes| bytes.len() <= MAX_SENT_BYTES)
            .ok_or_else(|| format!("{name}: {} cannot be sent", file.display()))?;
        let mut command = Command::new(program);
        // Its settings are those of the project (`.hadolint.yaml`).
        command
            .args(self.0.tool.args)
            .current_dir(&self.0.workspace);
        let output = supervisor::run(command, &text, cancel, LINT_DEADLINE)
            .map_err(|e| format!("{name} could not start: {e}"))?;
        match output.termination {
            Termination::Cancelled => return Err(format!("{name} cancelled")),
            Termination::TimedOut => return Err(format!("{name} timed out")),
            Termination::Exited => {}
        }
        if !output.status.is_some_and(|status| status.success()) {
            let said = String::from_utf8_lossy(&output.stderr.bytes);
            let first: String = said.trim().chars().take(200).collect();
            return Err(format!("{name} failed: {first}"));
        }
        if output.stdout.truncated {
            return Err(format!("{name}: invalid answer, output too long"));
        }
        hadolint_findings(name, &output.stdout.bytes)
            .ok_or_else(|| format!("{name}: invalid answer"))
    }
}

/// What hadolint printed as JSON; one malformed entry rejects all of it.
fn hadolint_findings(source: &str, bytes: &[u8]) -> Option<Vec<Diagnostic>> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let listed = value.as_array().filter(|l| l.len() <= MAX_DIAGNOSTICS)?;
    let mut found = listed
        .iter()
        .map(|item| {
            let severity = match item["level"].as_str()? {
                "error" => Severity::Error,
                "warning" => Severity::Warning,
                "info" | "style" => Severity::Info,
                _ => return None,
            };
            let text = format!("{}: {}", item["code"].as_str()?, item["message"].as_str()?);
            Some(Diagnostic {
                line: item["line"].as_u64().filter(|line| *line > 0)? as usize,
                // It names the first column whatever it is about.
                columns: None,
                severity,
                message: text.chars().take(MAX_MESSAGE_CHARS).collect(),
                source: source.to_owned(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    found.sort_by_key(|d| (d.line, d.severity));
    Some(found)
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

    struct Text(&'static str);

    impl FileReader for Text {
        fn read(&self, _: &Path) -> io::Result<Vec<u8>> {
            Ok(self.0.into())
        }
    }

    #[test]
    fn hadolint_gets_the_text_and_its_findings_are_read_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let tool: &'static NativeTool = Box::leak(Box::new(NativeTool {
            // An absolute path wins over the folders it is looked for in.
            program: Box::leak(
                program(dir.path(), "hadolint")
                    .to_str()
                    .unwrap()
                    .to_owned()
                    .into_boxed_str(),
            ),
            ..LINTERS[0]
        }));
        let file = Path::new("Dockerfile.dev");
        let run = |grant: Option<&str>| {
            let linter = tool.bind_linter(dir.path(), grant);
            assert!(linter.handles(file) && !linter.handles(Path::new("a.rs")));
            linter.lint(file, &Text("FROM a\n"), &AtomicBool::new(false))
        };
        let answers = |script: &str| {
            fs::write(tool.program, format!("#!/bin/sh\n{script}\n")).unwrap();
            run(Some(&tool.digest(Path::new(tool.program)).unwrap()))
        };
        assert!(run(None).unwrap_err().contains("not allowed"));
        assert!(run(Some("other")).unwrap_err().contains("changed"));

        let found = answers(
            r#"[ "$*" = "--no-fail --format json -" ] && [ "$(cat)" = "FROM a" ] || exit 3
echo '[{"code":"DL2","column":1,"file":"-","level":"style","line":2,"message":"b"},
{"code":"DL1","column":1,"file":"-","level":"error","line":1,"message":"a"}]'"#,
        )
        .unwrap();
        let read: Vec<_> = found
            .iter()
            .map(|d| (d.line, d.severity, d.message.as_str(), d.source.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                (1, Severity::Error, "DL1: a", "hadolint"),
                (2, Severity::Info, "DL2: b", "hadolint"),
            ]
        );
        assert_eq!(answers("cat >/dev/null; echo '[]'"), Ok(vec![]));
        for (script, why) in [
            ("cat >/dev/null; echo no", "invalid answer"),
            (
                r#"cat >/dev/null; echo '[{"code":"DL1","level":"error","line":0,"message":"a"}]'"#,
                "invalid answer",
            ),
            ("cat >/dev/null; echo bad >&2; exit 1", "failed: bad"),
        ] {
            assert!(answers(script).unwrap_err().contains(why), "{script}");
        }
    }

    #[test]
    fn a_missing_docker_tool_says_how_it_would_be_installed() {
        let server = SERVERS.iter().find(|s| s.id == "docker-lsp").unwrap();
        let command = server.install_command().unwrap();
        assert!(command.starts_with("npm install --prefix /"), "{command}");
        assert!(command.ends_with("/pr00fview/tools dockerfile-language-server-nodejs"));
        let command = LINTERS[0].install_command().unwrap();
        assert!(command.starts_with("curl -fL https://github.com/hadolint/hadolint/"));
        assert!(command.ends_with("/pr00fview/tools/bin/hadolint"));
    }
}
