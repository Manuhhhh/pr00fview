//! Installable providers, linters, language servers and panels: a folder with a manifest and a
//! program. Providers and linters speak a versioned line of JSON over stdin and stdout; language
//! servers speak LSP and panels exchange lines of JSON while they are open. Installing, compatibility and permission to run are
//! separate: installing only copies, the manifest decides compatibility and detection, and
//! the program starts only with a per-project grant, which lasts until the user takes it back.
//!
//! The program runs with the user's permissions. This is not a sandbox.
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use pr00fview_core::{
    domain::{
        diagnostic::{Diagnostic, Severity},
        execution::{Outcome, RunReport, RunRequest, Status, attribute_rows},
        panel::{Category, Declaration, Identity, Relation},
        surface::{Creation, Strokes},
    },
    ports::{
        execution::Execution,
        extension::{Detection, Discovery, Inventory, Provider, ProviderError},
        files::FileReader,
        lint::Linter,
        lsp::{LanguageServer, LanguageSession},
        surface::{PanelProgram, PanelSession, Woken},
    },
};
use serde_json::{Value, json};

pub use crate::lsp::ServerProcesses;
use crate::{
    execution::{cancelled, relative, report},
    lsp, panels, platform, preferences,
    sha256::{Sha256, sha256_hex},
    supervisor::{self, Termination},
};

/// File that marks a folder as an installable provider.
pub const MANIFEST: &str = "pr00fview-extension.json";
const VERSION: u64 = 1;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES: usize = 64;
pub(crate) const MAX_SENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_DECLARATIONS: usize = 10_000;
pub(crate) const DEADLINE: Duration = Duration::from_secs(10);
/// A linter runs on request and may build the project first.
pub(crate) const LINT_DEADLINE: Duration = Duration::from_secs(60);
pub(crate) const MAX_DIAGNOSTICS: usize = 1_000;
pub(crate) const MAX_MESSAGE_CHARS: usize = 2_000;
/// Running tests may build the project first.
const RUN_DEADLINE: Duration = Duration::from_secs(10 * 60);
/// A server may index the project before it answers the handshake.
pub(crate) const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(30);
const RESERVED: [&str; 22] = [
    "media",
    "react",
    "angular",
    "sql",
    "docker",
    "dotenv",
    "markdown",
    "themes",
    "vitest",
    "file-icons",
    "tla-ts",
    "lean",
    "rust-tests",
    "cargo",
    "flint",
    "blood",
    "blood-contracts",
    "blood-refinements",
    "blood-tests",
    "bun",
    "typescript",
    "lean-coloring",
];

/// An installed provider, as read from its manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    /// The panel a provider feeds; `None` is a linter, a language server, a viewer or a panel.
    pub category: Option<Category>,
    /// The LSP language id of a language server; `None` for everything else.
    pub language: Option<String>,
    /// The drawing of an extension that has a panel of its own; `None` for everything else.
    pub panel: Option<Strokes>,
    /// A file viewer starts for a single matching project file.
    pub viewer: bool,
    /// The kinds of file a panel offers to create in the explorer.
    pub creates: Vec<Creation>,
    /// Whether a panel fills part of the header, for which it starts with the project.
    pub header: bool,
    pub folder: PathBuf,
    /// Whether it also runs the tests it lists.
    pub runs: bool,
    suffixes: Vec<String>,
    command: Vec<String>,
}

impl Installed {
    /// The file name endings it works on.
    pub fn suffixes(&self) -> &[String] {
        &self.suffixes
    }

    pub fn is_linter(&self) -> bool {
        !self.viewer && self.category.is_none() && self.language.is_none() && self.panel.is_none()
    }
}

/// Where providers are installed, under the user configuration.
pub fn directory() -> io::Result<PathBuf> {
    Ok(preferences::config_dir()?.join("pr00fview/providers"))
}

fn refuse(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// The regular files of a provider folder, by name. Anything else is refused.
fn files(folder: &Path) -> io::Result<BTreeMap<String, fs::Metadata>> {
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| refuse(format!("{name:?} is not a text file name")))?;
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
            return Err(refuse(format!(
                "{name} must be a regular file of at most {MAX_FILE_BYTES} bytes"
            )));
        }
        out.insert(name, meta);
        if out.len() > MAX_FILES {
            return Err(refuse(format!("more than {MAX_FILES} files")));
        }
    }
    Ok(out)
}

fn text(value: &Value) -> Option<String> {
    value.as_str().filter(|t| !t.is_empty()).map(str::to_owned)
}

fn list(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()
        .filter(|items| !items.is_empty())
        .and_then(|items| items.iter().map(text).collect())
}

/// What every manifest declares first: versions this build reads, and a well-formed id.
fn header(value: &Value) -> io::Result<String> {
    for field in ["manifest", "protocol"] {
        if value[field].as_u64() != Some(VERSION) {
            return Err(refuse(format!(
                "unsupported {field} version; this Pr00fview supports {VERSION}"
            )));
        }
    }
    text(&value["id"])
        .filter(|id| {
            id.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        .ok_or_else(|| refuse("id must use a-z, 0-9 and -"))
}

/// An integration compiled into Pr00fview, declared like an installed extension. It has no
/// command: the declaration names it and runs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Native {
    pub id: String,
    pub name: String,
    pub category: String,
    pub suffixes: Vec<String>,
    /// The drawing of one with a panel of its own.
    pub panel: Option<Strokes>,
}

macro_rules! native {
    ($($id:literal),+) => {[$(include_str!(concat!(
        "../../../extensions/native/", $id, "/pr00fview-extension.json"
    ))),+]};
}

/// The built-in integrations, in the order they are listed.
pub fn natives() -> Vec<Native> {
    native!(
        "vitest",
        "tla-ts",
        "lean",
        "aeneas-lean",
        "rust",
        "rust-tests",
        "cargo",
        "flint",
        "blood",
        "blood-contracts",
        "blood-refinements",
        "blood-tests",
        "bun",
        "typescript",
        "react",
        "angular",
        "lean-coloring",
        "dotenv",
        "docker",
        "markdown",
        "media",
        "sql",
        "file-icons",
        "monochrome",
        "themes"
    )
    .into_iter()
    .filter_map(|manifest| {
        let value: Value = serde_json::from_str(manifest).ok()?;
        Some(Native {
            id: header(&value).ok()?,
            name: text(&value["name"])?,
            category: text(&value["category"])?,
            suffixes: list(&value["detect"]["file_suffixes"]).unwrap_or_default(),
            panel: drawing(&value).ok()?,
        })
    })
    .collect()
}

/// The drawing of a `panel`; `None` for the other categories.
fn drawing(value: &Value) -> io::Result<Option<Strokes>> {
    if value["category"].as_str() != Some("panel") {
        return Ok(None);
    }
    let drawn = panels::strokes(&value["icon"]);
    drawn.map(Some).ok_or_else(|| {
        refuse("icon must be lines of at least two [x, y] points, each from 0 to 16")
    })
}

pub(crate) fn manifest(folder: &Path) -> io::Result<Installed> {
    let entries = files(folder)?;
    if !entries.contains_key(MANIFEST) {
        return Err(refuse(format!("no {MANIFEST}")));
    }
    let value: Value = serde_json::from_slice(&fs::read(folder.join(MANIFEST))?)
        .map_err(|error| refuse(format!("invalid {MANIFEST}: {error}")))?;
    let id = header(&value)?;
    if RESERVED.contains(&id.as_str()) {
        return Err(refuse(format!("id {id} is built in")));
    }
    let category = match value["category"].as_str() {
        Some("tests") => Some(Category::Tests),
        Some("properties") => Some(Category::Properties),
        Some("linter" | "lsp" | "panel" | "viewer") => None,
        _ => {
            return Err(refuse(
                "category must be \"tests\", \"properties\", \"linter\", \"lsp\", \"panel\" or \"viewer\"",
            ));
        }
    };
    let language = match value["category"].as_str() {
        Some("lsp") => Some(text(&value["language"]).ok_or_else(|| refuse("language is missing"))?),
        _ => None,
    };
    let mut command = list(&value["command"]).ok_or_else(|| refuse("command is missing"))?;
    if !entries.contains_key(&command[0]) {
        return Err(refuse("command must name a file of the folder"));
    }
    command[0] = platform::launcher(&entries, &command[0]).ok_or_else(|| {
        let hint = match cfg!(windows) {
            true => " here: on Windows its folder needs a .exe or .cmd with its name",
            false => "",
        };
        refuse(format!("{} is not executable{hint}", command[0]))
    })?;
    let runs = match &value["runs"] {
        Value::Null | Value::Bool(false) => false,
        Value::Bool(true) if category == Some(Category::Tests) => true,
        _ => {
            return Err(refuse(
                "runs is true or false, and only for category \"tests\"",
            ));
        }
    };
    let panel = drawing(&value)?;
    let creates = panels::creations(&value["creates"])
        .filter(|creates| creates.is_empty() || panel.is_some())
        .ok_or_else(|| {
            refuse(format!(
                "creates is for category \"panel\": at most {}, each with an id of its own, a \
                 label and, if wanted, label_es and beside, of up to {} characters",
                panels::MAX_CREATIONS,
                panels::MAX_LABEL
            ))
        })?;
    let header = match &value["header"] {
        Value::Null | Value::Bool(false) => false,
        Value::Bool(true) if panel.is_some() => true,
        _ => {
            return Err(refuse(
                "header is true or false, and only for category \"panel\"",
            ));
        }
    };
    // A panel is opened by the user, not by a file.
    let suffixes = match (list(&value["detect"]["file_suffixes"]), &panel) {
        (Some(suffixes), _) => suffixes,
        (None, Some(_)) => Vec::new(),
        (None, None) => return Err(refuse("detect.file_suffixes is missing")),
    };
    Ok(Installed {
        viewer: value["category"] == "viewer",
        name: text(&value["name"]).ok_or_else(|| refuse("name is missing"))?,
        suffixes,
        panel,
        creates,
        header,
        folder: folder.to_owned(),
        id,
        category,
        language,
        runs,
        command,
    })
}

/// Copies a provider folder to `providers/<id>`. Runs nothing from it.
pub fn install(source: &Path, providers: &Path) -> io::Result<PathBuf> {
    let found = manifest(source)?;
    let names = files(source)?;
    fs::create_dir_all(providers)?;
    let destination = providers.join(&found.id);
    fs::create_dir(&destination).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => refuse(format!("{} already exists", destination.display())),
        _ => error,
    })?;
    let copied = names
        .keys()
        .try_for_each(|name| fs::copy(source.join(name), destination.join(name)).map(drop));
    if let Err(error) = copied {
        // The folder was created by this call, so it holds nothing else.
        fs::remove_dir_all(&destination).ok();
        return Err(error);
    }
    Ok(destination)
}

/// Every installed provider by id, and why any folder was left out.
pub fn installed(providers: &Path) -> (Vec<Installed>, Vec<String>) {
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    let entries = match fs::read_dir(providers) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                problems.push(format!("{}: {error}", providers.display()));
            }
            return (found, problems);
        }
    };
    for entry in entries.flatten() {
        let folder = entry.path();
        match manifest(&folder) {
            Ok(one) if folder.file_name().is_some_and(|n| n == one.id.as_str()) => found.push(one),
            Ok(one) => problems.push(format!(
                "{}: folder does not match id {}",
                folder.display(),
                one.id
            )),
            Err(error) => problems.push(format!("{}: {error}", folder.display())),
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    (found, problems)
}

/// What is stored for an extension the user allowed: updating it does not ask again. Never what
/// allows a tool found in the project, which stores the digest of its program.
pub const ALLOWED: &str = "installed";

/// Whether the stored permission `grant` lets `installed` run.
pub fn permits(installed: &Installed, grant: Option<&str>) -> io::Result<bool> {
    match grant {
        None => Ok(false),
        Some(ALLOWED) => Ok(true),
        // Up to 0.7.0 it was given to exact files, and is worth no more than that.
        Some(files) => Ok(digest(installed)? == files),
    }
}

/// Identifies the installed bytes. It does not cover what the program loads from elsewhere.
pub fn digest(installed: &Installed) -> io::Result<String> {
    let mut hash = Sha256::new();
    for (name, meta) in files(&installed.folder)? {
        let bytes = fs::read(installed.folder.join(&name))?;
        for field in [
            name.as_bytes(),
            &platform::mode(&meta).to_le_bytes(),
            &bytes,
        ] {
            hash.update(&(field.len() as u64).to_le_bytes());
            hash.update(field);
        }
    }
    Ok(hash.finalize_hex())
}

fn grant_path(config: &Path, root: &Path) -> PathBuf {
    let root = platform::known_path(root);
    let key = sha256_hex(root.as_os_str().as_encoded_bytes());
    config.join("pr00fview/grants").join(format!("{key}.txt"))
}

/// Provider ids allowed to run in `root`, each with what [`permits`] or a native tool compares.
pub fn grants_in(config: &Path, root: &Path) -> HashMap<String, String> {
    parse_grants(&fs::read_to_string(grant_path(config, root)).unwrap_or_default())
}

fn parse_grants(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(id, digest)| (id.to_owned(), digest.to_owned()))
        .collect()
}

/// Gives (`Some`) or takes back (`None`) the permission of `id` in `root`.
pub fn set_grant_in(config: &Path, root: &Path, id: &str, digest: Option<&str>) -> io::Result<()> {
    let path = grant_path(config, root);
    // What cannot be read is not replaced, and what is not text is kept aside.
    let stored = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            preferences::set_aside(&path)?;
            String::new()
        }
        Err(e) => return Err(e),
    };
    let mut grants: BTreeMap<_, _> = parse_grants(&stored).into_iter().collect();
    match digest {
        Some(digest) => grants.insert(id.to_owned(), digest.to_owned()),
        None => grants.remove(id),
    };
    let text: String = grants
        .iter()
        .map(|(id, digest)| format!("{id} {digest}\n"))
        .collect();
    preferences::write_private(&path, text.as_bytes())
}

/// [`grants_in`] the user configuration.
pub fn grants(root: &Path) -> HashMap<String, String> {
    preferences::config_dir()
        .map(|config| grants_in(&config, root))
        .unwrap_or_default()
}

/// [`set_grant_in`] the user configuration.
pub fn set_grant(root: &Path, id: &str, digest: Option<&str>) -> io::Result<()> {
    set_grant_in(&preferences::config_dir()?, root, id, digest)
}

/// The provider for one workspace; `None` for a linter or a language server. `grant` is the stored permission,
/// if any, and `cancel` stops a read whose answer is no longer wanted.
pub fn bind(
    installed: &Installed,
    workspace: &Path,
    grant: Option<&str>,
    cancel: Arc<AtomicBool>,
) -> Option<Box<dyn Provider>> {
    let category = installed.category?;
    Some(Box::new(External {
        category,
        program: Program::new(installed, workspace, grant),
        cancel,
    }))
}

/// The permissions stored for a workspace, by provider id.
type Grants = fn(&Path) -> HashMap<String, String>;

/// Runs the tests of the installed providers that can, and leaves the rest to `others`.
pub struct Runs {
    installed: Arc<Vec<Installed>>,
    others: Arc<dyn Execution>,
    grants: Grants,
}

impl Runs {
    pub fn new(installed: Arc<Vec<Installed>>, others: Arc<dyn Execution>) -> Self {
        Self::with_grants(installed, others, grants)
    }

    /// [`Runs::new`] with other permissions than those of the user configuration.
    pub fn with_grants(
        installed: Arc<Vec<Installed>>,
        others: Arc<dyn Execution>,
        grants: Grants,
    ) -> Self {
        Self {
            installed,
            others,
            grants,
        }
    }

    fn of(&self, provider: &str) -> Option<&Installed> {
        self.installed.iter().find(|i| i.runs && i.id == provider)
    }
}

impl Execution for Runs {
    fn run(&self, request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
        let Some(installed) = self.of(&request.file.provider) else {
            return self.others.run(request, cancel);
        };
        let grants = (self.grants)(&request.workspace);
        let grant = grants.get(&installed.id).map(String::as_str);
        run_tests(
            &Program::new(installed, &request.workspace, grant),
            request,
            cancel,
        )
    }

    fn fingerprint(&self, request: &RunRequest) -> Result<String, String> {
        match self.of(&request.file.provider) {
            // Nobody knows what it reads, nor which tools it calls.
            Some(installed) => Err(format!("{}: its inputs are not known", installed.name)),
            None => self.others.fingerprint(request),
        }
    }
}

fn run_tests(
    program: &Program,
    request: &RunRequest,
    cancel: &AtomicBool,
) -> Result<RunReport, String> {
    let (name, file) = (&program.installed.name, &request.file);
    if !request.workspace.is_absolute() || !relative(&file.root) || !relative(&file.path) {
        return Err("expected an absolute workspace and relative package/file paths".into());
    }
    let (Some(root), Some(path)) = (
        platform::portable(&file.root),
        platform::portable(&file.path),
    ) else {
        return Err(format!("{name}: {} cannot be sent", file.path.display()));
    };
    if cancelled(cancel) {
        return Ok(report(&format!("{name} cancelled"), Vec::new()));
    }
    program.permitted()?;
    let of_file =
        |row: &&Declaration| row.identity.root == file.root && row.identity.path == file.path;
    let rows = request.rows.iter().filter(of_file).count();
    // What is listed twice under one name could not be told apart in the answer.
    let mut times: BTreeMap<&str, usize> = BTreeMap::new();
    for row in request.rows.iter().filter(of_file) {
        *times.entry(&row.identity.key).or_default() += 1;
    }
    let asked: Vec<&str> = request
        .rows
        .iter()
        .filter(of_file)
        .map(|row| row.identity.key.as_str())
        .filter(|key| times[key] == 1)
        .collect();
    if asked.is_empty() {
        return Err("no tests with a name of their own are listed for this file".into());
    }
    let question = json!({
        "protocol": VERSION,
        "method": "run",
        "root": root,
        "file": path,
        "tests": asked,
    });
    let stdout = program.ask(&question, cancel, RUN_DEADLINE)?;
    let (cases, broken, mut diagnostics) =
        results(&asked, &stdout).map_err(|problem| format!("{name}: {problem}"))?;
    let failed = broken || cases.iter().any(|(_, o)| o.status == Status::Failed);
    let rows_told = attribute_rows(request, cases);
    let silent = rows - rows_told.len();
    if silent > 0 {
        diagnostics.push(format!("{silent} listed tests without a result"));
    }
    let ran = rows_told
        .iter()
        .any(|r| matches!(r.outcome.status, Status::Passed | Status::Failed));
    let summary = match () {
        () if failed => format!("{name} failed"),
        () if !ran => format!("{name} ran none of this file's tests"),
        () if silent > 0 => format!("{name} did not say how every test ended"),
        () => format!("{name} passed"),
    };
    Ok(RunReport {
        summary,
        diagnostics,
        rows: rows_told,
        fingerprint: None,
    })
}

/// The outcome of each key, whether something else of the file failed, and the warnings.
type Told = (Vec<(String, Outcome)>, bool, Vec<String>);

/// How each test ended, and what else it had to say. One malformed, unknown or repeated
/// result rejects the whole answer: the others would be no more reliable.
fn results(asked: &[&str], bytes: &[u8]) -> Result<Told, String> {
    let value = answered(bytes)?;
    let listed = value["results"]
        .as_array()
        .ok_or("invalid answer: results is missing")?;
    let mut found: BTreeMap<&str, Outcome> = BTreeMap::new();
    for item in listed {
        let key = item["key"]
            .as_str()
            .ok_or("invalid answer: key is missing")?;
        if !asked.contains(&key) {
            return Err(format!("invalid answer: {key} was not asked for"));
        }
        let status = match item["status"].as_str() {
            Some("passed") => Status::Passed,
            Some("failed") => Status::Failed,
            Some("skipped") => Status::Skipped,
            Some("pending") => Status::Pending,
            _ => {
                return Err(
                    "invalid answer: status must be passed, failed, skipped or pending".into(),
                );
            }
        };
        let detail = match &item["detail"] {
            Value::Null => String::new(),
            Value::String(detail) => detail.clone(),
            _ => return Err("invalid answer: detail must be text".into()),
        };
        let outcome = Outcome {
            status,
            detail,
            trace: Vec::new(),
        };
        if found.insert(key, outcome).is_some() {
            return Err(format!("invalid answer: {key} has two results"));
        }
    }
    let told = found.into_iter().map(|(key, o)| (key.to_owned(), o));
    let broken = match &value["failed"] {
        Value::Null => false,
        Value::Bool(broken) => *broken,
        _ => return Err("invalid answer: failed must be true or false".into()),
    };
    Ok((told.collect(), broken, warnings(&value)))
}

/// The linter for one workspace; `None` for anything else.
pub fn bind_linter(
    installed: &Installed,
    workspace: &Path,
    grant: Option<&str>,
) -> Option<Box<dyn Linter>> {
    installed.is_linter().then(|| {
        Box::new(ExternalLinter(Program::new(installed, workspace, grant))) as Box<dyn Linter>
    })
}

/// The language server for one workspace; `None` for anything else. Its process is
/// registered in `processes`.
pub fn bind_server(
    installed: &Installed,
    workspace: &Path,
    grant: Option<&str>,
    processes: &ServerProcesses,
) -> Option<Box<dyn LanguageServer>> {
    let limits = (HANDSHAKE_DEADLINE, DEADLINE);
    server(installed, workspace, grant, limits, processes)
}

/// [`bind_server`] with one time limit for the handshake and for each request.
pub fn bind_server_within(
    installed: &Installed,
    workspace: &Path,
    grant: Option<&str>,
    limit: Duration,
    processes: &ServerProcesses,
) -> Option<Box<dyn LanguageServer>> {
    server(installed, workspace, grant, (limit, limit), processes)
}

fn server(
    installed: &Installed,
    workspace: &Path,
    grant: Option<&str>,
    (handshake, request): (Duration, Duration),
    processes: &ServerProcesses,
) -> Option<Box<dyn LanguageServer>> {
    let language = installed.language.clone()?;
    Some(Box::new(ExternalServer {
        program: Program::new(installed, workspace, grant),
        language,
        handshake,
        request,
        processes: processes.clone(),
    }))
}

struct ExternalServer {
    program: Program,
    language: String,
    handshake: Duration,
    request: Duration,
    processes: ServerProcesses,
}

impl LanguageServer for ExternalServer {
    fn id(&self) -> &str {
        &self.program.installed.id
    }

    fn name(&self) -> &str {
        &self.program.installed.name
    }

    fn handles(&self, file: &Path) -> bool {
        self.program.handles(file)
    }

    fn start(&self, cancel: &AtomicBool) -> Result<Box<dyn LanguageSession>, String> {
        self.program.permitted()?;
        let installed = &self.program.installed;
        let launch = lsp::Launch {
            name: installed.name.clone(),
            language: self.language.clone(),
            program: installed.folder.join(&installed.command[0]),
            args: installed.command[1..].to_vec(),
            workspace: self.program.workspace.clone(),
            handshake: self.handshake,
            request: self.request,
        };
        let session = lsp::Session::start(launch, &self.processes, cancel)?;
        Ok(Box::new(session))
    }
}

/// The program of a panel in one workspace; `None` for anything else. Its process is
/// registered in `processes`.
pub fn bind_panel(
    installed: &Installed,
    workspace: &Path,
    grant: Option<&str>,
    processes: &ServerProcesses,
) -> Option<Box<dyn PanelProgram>> {
    installed.panel.is_some().then(|| {
        Box::new(ExternalPanel {
            file: None,
            program: Program::new(installed, workspace, grant),
            processes: processes.clone(),
        }) as Box<dyn PanelProgram>
    })
}

/// Binds one viewer to one matching workspace-relative path. Checks permission and
/// the actual file on the worker when starting it.
pub fn bind_viewer(
    installed: &Installed,
    workspace: &Path,
    file: &Path,
    grant: Option<&str>,
    processes: &ServerProcesses,
) -> Option<Box<dyn PanelProgram>> {
    let program = Program::new(installed, workspace, grant);
    if !installed.viewer
        || !program.handles(file)
        || !pr00fview_core::domain::explorer::is_inside(file)
    {
        return None;
    }
    Some(Box::new(ExternalPanel {
        file: Some(file.to_owned()),
        program,
        processes: processes.clone(),
    }))
}

struct ExternalPanel {
    file: Option<PathBuf>,
    program: Program,
    processes: ServerProcesses,
}

impl PanelProgram for ExternalPanel {
    fn id(&self) -> &str {
        &self.program.installed.id
    }

    fn start(&self, language: &str, woken: Woken) -> Result<Box<dyn PanelSession>, String> {
        self.program.permitted()?;
        let installed = &self.program.installed;
        let file = self
            .file
            .as_deref()
            .map(|file| {
                let root = &self.program.workspace;
                let full = crate::navigation::checked(root, file).map_err(|e| e.to_string())?;
                if !full.is_file() {
                    return Err("expected a file inside the project".to_owned());
                }
                let path = file.to_str().ok_or("expected a UTF-8 file name")?;
                Ok(path.replace(std::path::MAIN_SEPARATOR, "/"))
            })
            .transpose()?;
        let launch = panels::Launch {
            file,
            name: installed.name.clone(),
            program: installed.folder.join(&installed.command[0]),
            args: installed.command[1..].to_vec(),
            workspace: self.program.workspace.clone(),
            language: language.to_owned(),
        };
        let session = panels::Session::start(launch, &self.processes, woken)?;
        Ok(Box::new(session))
    }
}

/// An installed program in one workspace, with the permission it has there.
struct Program {
    installed: Installed,
    workspace: PathBuf,
    grant: Option<String>,
}

impl Program {
    fn new(installed: &Installed, workspace: &Path, grant: Option<&str>) -> Self {
        Self {
            installed: installed.clone(),
            workspace: workspace.to_owned(),
            grant: grant.map(str::to_owned),
        }
    }

    fn handles(&self, path: &Path) -> bool {
        self.installed
            .suffixes
            .iter()
            .any(|s| pr00fview_core::domain::files::claims(s, path))
    }

    fn permitted(&self) -> Result<(), String> {
        let name = &self.installed.name;
        let grant = self.grant.as_deref();
        if grant.is_none() {
            return Err(format!(
                "{name} is not allowed to run in this project. Allow it in Settings → Extensions."
            ));
        }
        if !permits(&self.installed, grant).map_err(|e| format!("{name}: {e}"))? {
            return Err(format!(
                "{name} changed since it was allowed. Allow it again in Settings → Extensions."
            ));
        }
        Ok(())
    }

    /// Sends one line of JSON and returns what a successful run printed.
    fn ask(
        &self,
        request: &Value,
        cancel: &AtomicBool,
        deadline: Duration,
    ) -> Result<Vec<u8>, String> {
        let name = &self.installed.name;
        let mut request = serde_json::to_vec(request).map_err(|e| format!("{name}: {e}"))?;
        request.push(b'\n');
        let mut command = platform::program(self.installed.folder.join(&self.installed.command[0]));
        command
            .args(&self.installed.command[1..])
            .current_dir(&self.workspace);
        let output = supervisor::run(command, &request, cancel, deadline)
            .map_err(|e| format!("{name} could not start: {e}"))?;
        match output.termination {
            Termination::Cancelled => return Err(format!("{name} cancelled")),
            Termination::TimedOut => return Err(format!("{name} timed out")),
            Termination::Exited => {}
        }
        if !output.status.is_some_and(|status| status.success()) {
            let stderr = String::from_utf8_lossy(&output.stderr.bytes);
            let first: String = stderr.trim().chars().take(200).collect();
            return Err(format!("{name} failed: {first}"));
        }
        if output.stdout.truncated {
            return Err(format!("{name}: invalid answer, output too long"));
        }
        Ok(output.stdout.bytes)
    }
}

struct ExternalLinter(Program);

impl Linter for ExternalLinter {
    fn name(&self) -> &str {
        &self.0.installed.name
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
        self.0.permitted()?;
        let text = reader
            .read(file)
            .ok()
            .filter(|bytes| bytes.len() <= MAX_SENT_BYTES)
            .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok());
        let (Some(path), Some(text)) = (platform::portable(file), text) else {
            return Err(format!("{name}: {} cannot be sent", file.display()));
        };
        let request = json!({
            "protocol": VERSION,
            "method": "lint",
            "file": path,
            "text": text,
        });
        let answer = self.0.ask(&request, cancel, LINT_DEADLINE)?;
        findings(name, &answer).map_err(|problem| format!("{name}: {problem}"))
    }
}

struct External {
    category: Category,
    program: Program,
    cancel: Arc<AtomicBool>,
}

impl Provider for External {
    fn id(&self) -> &str {
        &self.program.installed.id
    }

    fn category(&self) -> Category {
        self.category
    }

    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        let files: Vec<PathBuf> = inventory
            .files
            .iter()
            .filter(|path| self.program.handles(path))
            .cloned()
            .collect();
        Ok(if files.is_empty() {
            Vec::new()
        } else {
            vec![Detection {
                root: PathBuf::new(),
                reason: format!(
                    "files ending in {}",
                    self.program.installed.suffixes.join(", ")
                ),
                files,
            }]
        })
    }

    fn discover(
        &self,
        detection: &Detection,
        file: &Path,
        reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        self.request(detection, file, reader).map_err(ProviderError)
    }
}

impl External {
    fn request(
        &self,
        detection: &Detection,
        file: &Path,
        reader: &dyn FileReader,
    ) -> Result<Discovery, String> {
        let name = &self.program.installed.name;
        self.program.permitted()?;
        let mut warnings = Vec::new();
        let mut sent = Vec::new();
        let mut size = 0;
        for path in &detection.files {
            let relative = detection.root.join(path);
            let text = reader
                .read(&relative)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok());
            let (Some(text_path), Some(text)) = (platform::portable(path), text) else {
                warnings.push(format!("{}: not read", relative.display()));
                continue;
            };
            size += text.len();
            if size > MAX_SENT_BYTES {
                warnings.push("some files were not sent: size limit".into());
                break;
            }
            sent.push(json!({ "path": text_path, "text": text }));
        }
        let request = json!({
            "protocol": VERSION,
            "method": "discover",
            "root": platform::portable(&detection.root),
            "file": platform::portable(file),
            "files": sent,
        });
        let stdout = self.program.ask(&request, &self.cancel, DEADLINE)?;
        let known: Vec<&str> = sent.iter().filter_map(|f| f["path"].as_str()).collect();
        let mut discovery = answer(&self.program.installed.id, &detection.root, &known, &stdout)
            .map_err(|problem| format!("{name}: {problem}"))?;
        discovery.warnings.extend(warnings);
        Ok(discovery)
    }
}

/// The answer's JSON, once it speaks our protocol and reports no error of its own.
fn answered(bytes: &[u8]) -> Result<Value, String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| format!("invalid answer: {error}"))?;
    if value["protocol"].as_u64() != Some(VERSION) {
        return Err(format!(
            "answered with another protocol, expected {VERSION}"
        ));
    }
    match value.get("error") {
        Some(Value::String(error)) => Err(error.clone()),
        Some(_) => Err("invalid answer: error must be a string".into()),
        None => Ok(value),
    }
}

/// One malformed entry rejects the whole answer, as with declarations.
fn findings(source: &str, bytes: &[u8]) -> Result<Vec<Diagnostic>, String> {
    let value = answered(bytes)?;
    let listed = value["diagnostics"]
        .as_array()
        .filter(|list| list.len() <= MAX_DIAGNOSTICS)
        .ok_or("invalid answer: diagnostics missing or too many")?;
    let mut found = Vec::new();
    for item in listed {
        let line = item["line"]
            .as_u64()
            .filter(|line| *line > 0)
            .ok_or("invalid answer: line must be 1 or more")?;
        let severity = match item["severity"].as_str() {
            Some("error") => Severity::Error,
            Some("warning") => Severity::Warning,
            Some("info") => Severity::Info,
            _ => return Err("invalid answer: severity must be error, warning or info".into()),
        };
        let message = item["message"]
            .as_str()
            .filter(|m| !m.is_empty())
            .ok_or("invalid answer: message is missing")?;
        found.push(Diagnostic {
            columns: None,
            line: line as usize,
            severity,
            message: message.chars().take(MAX_MESSAGE_CHARS).collect(),
            source: source.to_owned(),
        });
    }
    found.sort_by_key(|d| (d.line, d.severity));
    Ok(found)
}

/// One malformed entry rejects the whole answer: a partial list would read as complete.
fn answer(id: &str, root: &Path, known: &[&str], bytes: &[u8]) -> Result<Discovery, String> {
    let value = answered(bytes)?;
    let listed = value["declarations"]
        .as_array()
        .filter(|list| list.len() <= MAX_DECLARATIONS)
        .ok_or("invalid answer: declarations missing or too many")?;
    let mut declarations = Vec::new();
    for item in listed {
        let text = |field: &str| {
            item[field]
                .as_str()
                .filter(|t| !t.is_empty())
                .ok_or_else(|| format!("invalid answer: {field} is missing"))
        };
        let path = text("path")?;
        if !known.contains(&path) {
            return Err(format!("invalid answer: {path} was not sent"));
        }
        let line = item["line"]
            .as_u64()
            .filter(|line| *line > 0)
            .ok_or("invalid answer: line must be 1 or more")?;
        let links = item["links"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .filter(|p| p.components().all(|c| matches!(c, Component::Normal(_))))
            .collect();
        declarations.push(Declaration {
            identity: Identity {
                provider: id.to_owned(),
                root: root.to_owned(),
                path: path.into(),
                key: text("key")?.to_owned(),
            },
            label: text("label")?.to_owned(),
            line: line as usize,
            relation: Relation::Unlinked,
            links,
        });
    }
    Ok(Discovery {
        declarations,
        warnings: warnings(&value),
    })
}

fn warnings(value: &Value) -> Vec<String> {
    let listed = value["warnings"].as_array().into_iter().flatten();
    let texts = listed.filter_map(Value::as_str);
    texts.map(str::to_owned).collect()
}
