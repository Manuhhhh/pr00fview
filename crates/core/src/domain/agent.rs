//! Coding agents running inside terminals: recognizing the foreground program, keeping what
//! it explicitly reported and choosing the tab that matters most. Pure rules.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// The supported profiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Codex,
    ClaudeCode,
    OpenCode,
    Antigravity,
    Pi,
}

struct Profile {
    agent: Agent,
    name: &'static str,
    command: &'static str,
    /// Scripts of published packages, as they appear below `node_modules`.
    scripts: &'static [&'static str],
}

const PROFILES: [Profile; 5] = [
    Profile {
        agent: Agent::Codex,
        name: "Codex",
        command: "codex",
        scripts: &["@openai/codex/bin/codex.js"],
    },
    Profile {
        agent: Agent::ClaudeCode,
        name: "Claude Code",
        command: "claude",
        scripts: &["@anthropic-ai/claude-code/cli.js"],
    },
    Profile {
        agent: Agent::OpenCode,
        name: "OpenCode",
        command: "opencode",
        scripts: &[],
    },
    Profile {
        agent: Agent::Antigravity,
        name: "Antigravity",
        command: "agy",
        scripts: &[],
    },
    Profile {
        agent: Agent::Pi,
        name: "Pi",
        command: "pi",
        scripts: &[
            "@mariozechner/pi-coding-agent/dist/cli.js",
            "@earendil-works/pi-coding-agent/dist/cli.js",
        ],
    },
];

impl Agent {
    pub const ALL: [Self; 5] = [
        Self::Codex,
        Self::ClaudeCode,
        Self::OpenCode,
        Self::Antigravity,
        Self::Pi,
    ];

    fn profile(self) -> &'static Profile {
        PROFILES
            .iter()
            .find(|p| p.agent == self)
            .unwrap_or(&PROFILES[0])
    }

    /// The local executable for an integrated session. An adapter is a separate
    /// installation from the terminal agent.
    pub fn acp_program(self) -> &'static str {
        match self {
            Self::OpenCode | Self::Antigravity => self.command(),
            Self::ClaudeCode => "claude-agent-acp",
            Self::Codex => self.command(),
            Self::Pi => "pi-acp",
        }
    }

    pub fn from_command(command: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|agent| agent.command() == command)
    }

    /// The name shown to the user.
    pub fn name(self) -> &'static str {
        self.profile().name
    }

    /// The command that starts it, also its identifier.
    pub fn command(self) -> &'static str {
        self.profile().command
    }
}

/// The longest first prompt: it travels as one argument of the agent.
pub const MAX_PROMPT: usize = 32 * 1024;

/// What is given to an agent as its first prompt for what the user wrote, or `None` when there
/// is nothing to send or it is too long. A leading space keeps a single word from being read as
/// a subcommand, and a leading `-` or `@` as an option or a file.
pub fn first_prompt(written: &str) -> Option<String> {
    let text = written.replace('\0', "");
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_PROMPT {
        return None;
    }
    let guarded = text.starts_with(['-', '@']) || !text.contains(char::is_whitespace);
    let space = if guarded { " " } else { "" };
    Some(format!("{space}{text}"))
}

/// The line that starts `agent` on the prompt kept in `file`, typed in a shell. What the user
/// wrote is never in the line: the shell reads it from the file, and what it reads is not
/// evaluated again. The shells of Windows cannot pass a text whole, so there the agent is told
/// to read the file. `None` for an agent that takes no first prompt this way, or a path that
/// could be read as something else.
pub fn first_prompt_line(agent: Agent, file: &str, windows: bool) -> Option<String> {
    let option = match agent {
        Agent::OpenCode => " --prompt",
        Agent::Codex | Agent::ClaudeCode | Agent::Pi => "",
        Agent::Antigravity => return None,
    };
    let unsafe_in = if windows { "\"$`%!^'" } else { "'\\" };
    if file
        .chars()
        .any(|c| c.is_control() || unsafe_in.contains(c))
    {
        return None;
    }
    let prompt = match windows {
        true => format!("\"Read {file} and do the task it describes.\""),
        false => format!("\"$(cat '{file}')\""),
    };
    Some(format!("{}{option} {prompt}", agent.command()))
}

/// What the system says about a process of a terminal's foreground group. It is
/// looked at and dropped: nothing of it is kept.
#[derive(Clone, Debug, Default)]
pub struct ProcessFacts {
    pub comm: String,
    pub argv: Vec<String>,
    /// Absent when the process denies it.
    pub exe: Option<PathBuf>,
}

/// The arguments in a command line of Windows, where each program splits its own.
fn split_arguments(line: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let (mut argument, mut quoted, mut any) = (String::new(), false, false);
    let mut letters = line.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            // Only before a quote is it more than a letter of a path.
            '\\' if letters.peek() == Some(&'"') => {
                argument.push('"');
                letters.next();
            }
            '"' => {
                quoted = !quoted;
                any = true;
            }
            ' ' | '\t' if !quoted => {
                if any || !argument.is_empty() {
                    arguments.push(std::mem::take(&mut argument));
                    any = false;
                }
            }
            letter => argument.push(letter),
        }
    }
    if any || !argument.is_empty() {
        arguments.push(argument);
    }
    arguments
}

/// The name of a program without its kind, in the lower case that Windows does not tell apart.
fn without_kind(path: &str) -> String {
    let lower = path.to_lowercase();
    [".exe", ".cmd", ".bat", ".ps1"]
        .iter()
        .find_map(|kind| lower.strip_suffix(kind))
        .map_or(lower.clone(), str::to_owned)
}

/// What `cmd` was told to run: `cmd /c ""C:\a folder\x.cmd" arguments"` has quotes around it
/// all, and then its own.
fn batch(line: &str) -> Option<&str> {
    let lower = line.to_ascii_lowercase();
    let at = [" /c ", " /k "]
        .iter()
        .filter_map(|f| lower.find(f))
        .min()?;
    let given = line[at + 4..].trim_start();
    let named = given.trim_start_matches('"');
    let end = if named.len() < given.len() { '"' } else { ' ' };
    named.split(end).next()
}

impl ProcessFacts {
    /// The facts of a process of Windows from its command line and its file, told as those of
    /// the other systems: with `/` and without `.exe` or `.cmd`.
    pub fn of_windows(line: &str, exe: Option<&Path>) -> Self {
        let forward = |text: &str| text.replace('\\', "/");
        let mut argv: Vec<_> = split_arguments(line).iter().map(|a| forward(a)).collect();
        if let Some(program) = argv.first_mut() {
            *program = without_kind(program);
        }
        let shell = argv.first().map(|program| file_name(program));
        let script = match shell {
            Some("cmd") => batch(line).map(forward),
            Some("pwsh" | "powershell") => argv
                .iter()
                .skip_while(|a| !a.eq_ignore_ascii_case("-file"))
                .nth(1)
                .cloned(),
            _ => None,
        };
        if matches!(shell, Some("cmd" | "pwsh" | "powershell")) {
            // Whatever else they were given is not a script.
            argv.truncate(1);
            argv.extend(script.map(|script| without_kind(&script)));
        }
        Self {
            comm: String::new(),
            argv,
            exe: exe.map(|exe| without_kind(&forward(&exe.to_string_lossy())).into()),
        }
    }
}

/// Programs that run a script: only the script says who they are.
const INTERPRETERS: [&str; 11] = [
    "node",
    "nodejs",
    "bun",
    "deno",
    "sh",
    "bash",
    "dash",
    "zsh",
    "cmd",
    "powershell",
    "pwsh",
];

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn by_command(name: &str) -> Option<Agent> {
    PROFILES.iter().find(|p| p.command == name).map(|p| p.agent)
}

/// Options of `node`, `bun` and `deno` that take no separate value.
fn stands_alone(flag: &str) -> bool {
    const FLAGS: [&str; 9] = [
        "-A",
        "--bun",
        "--enable-source-maps",
        "--expose-gc",
        "--preserve-symlinks",
        "--preserve-symlinks-main",
        "--trace-warnings",
        "--unstable",
        "--use-system-ca",
    ];
    const PREFIXES: [&str; 3] = ["--allow-", "--experimental-", "--no-"];
    FLAGS.contains(&flag) || flag.contains('=') || PREFIXES.iter().any(|p| flag.starts_with(p))
}

/// The script an interpreter was given. `None` when the code comes from the command line or
/// standard input, or when an unknown option makes it unclear which argument is the script.
fn entry<'a>(interpreter: &str, arguments: &'a [String]) -> Option<&'a str> {
    let shell = interpreter.ends_with("sh");
    let mut arguments = arguments.iter().map(String::as_str);
    let mut subcommand = matches!(interpreter, "bun" | "deno");
    while let Some(argument) = arguments.next() {
        match argument {
            "--" => return arguments.next(),
            "-" => return None,
            "-o" | "-O" | "+o" | "+O" if shell => {
                arguments.next();
            }
            flags if shell && flags.starts_with(['-', '+']) => {
                // `-c` takes the code and `-s` reads it; both may be grouped, as in `-lc`.
                if !flags.starts_with("--") && flags.contains(['c', 's']) {
                    return None;
                }
            }
            "-r" | "--require" | "--import" | "--loader" | "--experimental-loader" if !shell => {
                arguments.next();
            }
            "run" if subcommand => subcommand = false,
            flag if flag.starts_with('-') => {
                if !stands_alone(flag) {
                    return None;
                }
            }
            script => return Some(script),
        }
    }
    None
}

/// The name a process was called by; a login shell calls itself `-bash`.
fn called(facts: &ProcessFacts) -> &str {
    facts
        .argv
        .first()
        .map(|a| file_name(a).trim_start_matches('-'))
        .unwrap_or_default()
}

/// The path an interpreter is running, for the caller to check that it is not a folder.
pub fn script_of(facts: &ProcessFacts) -> Option<&str> {
    let called = called(facts);
    INTERPRETERS
        .contains(&called)
        .then(|| entry(called, &facts.argv[1..]))
        .flatten()
}

/// The agent a process is. A folder name, a loose argument or printed text never counts.
pub fn recognize(facts: &ProcessFacts) -> Option<Agent> {
    let called = called(facts);
    if INTERPRETERS.contains(&called) {
        let script = script_of(facts)?;
        return by_command(file_name(script)).or_else(|| {
            PROFILES
                .iter()
                .find(|p| {
                    p.scripts
                        .iter()
                        .any(|s| script.ends_with(&format!("/node_modules/{s}")))
                })
                .map(|p| p.agent)
        });
    }
    let exe = facts
        .exe
        .as_ref()
        .and_then(|e| e.file_name()?.to_str())
        .unwrap_or_default();
    by_command(called)
        .or_else(|| by_command(exe))
        .or_else(|| by_command(&facts.comm))
}

/// What an agent said it is doing, when it said something worth showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Working,
    AwaitingReply,
    Done,
    Error,
}

impl Activity {
    pub const ALL: [Self; 4] = [Self::Working, Self::AwaitingReply, Self::Done, Self::Error];

    /// The user has something to do.
    pub fn needs_attention(self) -> bool {
        matches!(self, Self::AwaitingReply | Self::Error)
    }
}

/// The states of the Program Status Protocol (OSC 7501).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportState {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

/// One report of a program. An empty `id` is the program itself; no state clears the record
/// and the ones below it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub id: String,
    pub state: Option<ReportState>,
}

const MAX_RECORDS: usize = 64;

/// What the foreground program has reported and not cleared.
#[derive(Clone, Debug, Default)]
pub struct Records(BTreeMap<String, ReportState>);

impl Records {
    pub fn apply(&mut self, report: Report) {
        let Some(state) = report.state else {
            if report.id.is_empty() {
                self.0.clear();
            } else {
                let below = format!("{}/", report.id);
                self.0
                    .retain(|id, _| *id != report.id && !id.starts_with(&below));
            }
            return;
        };
        if self.0.len() >= MAX_RECORDS && !self.0.contains_key(&report.id) {
            // Any child makes room; the program's own record stays.
            if let Some(child) = self.0.keys().find(|id| !id.is_empty()).cloned() {
                self.0.remove(&child);
            }
        }
        self.0.insert(report.id, state);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The program's own state, unless a part of it is waiting for the user.
    pub fn activity(&self) -> Option<Activity> {
        if self.0.values().any(|s| *s == ReportState::Blocked) {
            return Some(Activity::AwaitingReply);
        }
        match self.0.get("")? {
            ReportState::Working => Some(Activity::Working),
            ReportState::Blocked => Some(Activity::AwaitingReply),
            ReportState::Done => Some(Activity::Done),
            ReportState::Error => Some(Activity::Error),
            ReportState::Idle => None,
        }
    }
}

/// The agent in a tab's foreground and, when it said so, what it is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    pub agent: Agent,
    pub activity: Option<Activity>,
}

impl Presence {
    /// Closing now would lose unfinished work. An agent that said nothing does not count.
    pub fn in_progress(self) -> bool {
        matches!(
            self.activity,
            Some(Activity::Working | Activity::AwaitingReply)
        )
    }
}

/// `text` without control characters, which could act on the program it is pasted in.
pub fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect()
}

/// What reaches an agent when the one in terminal `tab` writes to it: who asks, how to answer
/// and the text without control characters, which could act on the program.
pub fn letter(from: Option<Agent>, tab: u64, folder: Option<&Path>, text: &str) -> String {
    let name = from.map_or("a program", Agent::name);
    // A folder name may hold a line break, which would forge what follows.
    let folder = folder.map_or_else(String::new, |f| {
        format!(", {}", clean(&f.to_string_lossy()).replace('\n', " "))
    });
    format!(
        "[Message from {name} in terminal {tab}{folder}. \
         To reply: pr00fview --agents send {tab} \"<text>\"]\n{}",
        clean(text)
    )
}

fn urgency(presence: Presence) -> u8 {
    match presence.activity {
        None => 0,
        Some(Activity::Working) => 1,
        Some(Activity::Done) => 2,
        Some(Activity::Error) => 3,
        Some(Activity::AwaitingReply) => 4,
    }
}

/// The one that speaks for several tabs; the first of equals.
pub fn most_urgent(all: impl IntoIterator<Item = Presence>) -> Option<Presence> {
    all.into_iter().reduce(|best, next| {
        if urgency(next) > urgency(best) {
            next
        } else {
            best
        }
    })
}

/// How many of several tabs have an agent still working.
pub fn working(all: impl IntoIterator<Item = Presence>) -> usize {
    all.into_iter()
        .filter(|p| p.activity == Some(Activity::Working))
        .count()
}

/// What is worth hearing about an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    Finished,
    Question,
}

impl Chime {
    /// Its name in the stored choice of sounds.
    pub fn name(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Question => "question",
        }
    }

    /// What the choice for `role` is stored under. The plain name is that of the
    /// orchestrators and, until they get their own, of the subagents.
    pub fn key(self, role: Role) -> String {
        match role {
            Role::Orchestrator => self.name().into(),
            Role::Subagent => format!("subagent.{}", self.name()),
        }
    }

    /// The file chosen for it in `stored`, one `key=path` per line. Anything that is not an
    /// absolute path leaves it silent.
    pub fn sound(self, role: Role, stored: &str) -> Option<&std::path::Path> {
        let chosen = |key: &str| {
            let mut lines = stored.lines().rev().filter_map(|l| l.split_once('='));
            lines.find(|line| line.0 == key).map(|line| line.1)
        };
        chosen(&self.key(role))
            .or_else(|| chosen(self.name()))
            .map(std::path::Path::new)
            .filter(|path| path.is_absolute())
    }
}

/// The names, in the user's configuration folder, of the choices and of what the user
/// writes for every worker.
pub const AI_PREFERENCE: &str = "ai";
/// Under which the first-run screen keeps whether it was answered.
pub const WELCOME_PREFERENCE: &str = "welcome";
pub const INSTRUCTIONS_FILE: &str = "worker-instructions.md";
/// Longest instructions for workers: they are read whole by every one of them.
pub const MAX_INSTRUCTIONS: usize = 16 * 1024;

/// Which sounds a terminal has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Also every terminal that is neither.
    Orchestrator,
    /// A terminal another one spawned.
    Subagent,
}

impl Role {
    pub const ALL: [Self; 2] = [Self::Orchestrator, Self::Subagent];
}

/// What agents may do through Pr00fview. Everything is on until the user turns it off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiFeature {
    /// Agents at all: off, none of the rest is on, whatever was chosen for it.
    Agents,
    /// Opening workers.
    Spawn,
    /// Closing the workers it opened.
    Close,
    /// Submitting to an orchestrator the line that tells of a report.
    Notify,
    /// Sending every worker what the user wrote for them.
    Instructions,
    /// Declaring commands and running the approved ones.
    Commands,
}

impl AiFeature {
    pub const ALL: [Self; 6] = [
        Self::Agents,
        Self::Spawn,
        Self::Close,
        Self::Notify,
        Self::Instructions,
        Self::Commands,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Spawn => "spawn",
            Self::Close => "close",
            Self::Notify => "notify",
            Self::Instructions => "instructions",
            Self::Commands => "commands",
        }
    }

    /// Whether it is on in `stored`, one `name=off` per line.
    pub fn enabled(self, stored: &str) -> bool {
        Self::Agents.chosen(stored) && self.chosen(stored)
    }

    /// Its own choice in `stored`, which counts while agents are on.
    pub fn chosen(self, stored: &str) -> bool {
        !stored
            .lines()
            .any(|line| line.trim().split_once('=') == Some((self.name(), "off")))
    }

    /// What is stored for the choices of `on`.
    pub fn stored(on: impl Fn(Self) -> bool) -> String {
        let off = Self::ALL.into_iter().filter(|f| !on(*f));
        off.map(|f| format!("{}=off", f.name()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// How much AI the user wants around the code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Experience {
    #[default]
    CodeAndAi,
    NoAi,
    OnlyAi,
}

impl Experience {
    pub const ALL: [Self; 3] = [Self::CodeAndAi, Self::NoAi, Self::OnlyAi];

    /// Whether its AI features are on.
    pub fn ai(self) -> bool {
        self != Self::NoAi
    }

    /// Whether the window opens on the terminals of the agents, the code one click away.
    pub fn agents_in_front(self) -> bool {
        self == Self::OnlyAi
    }

    /// The one that the stored AI choices and the front of the window amount to.
    pub fn of(stored: &str, agents_in_front: bool) -> Self {
        match (AiFeature::Agents.enabled(stored), agents_in_front) {
            (false, _) => Self::NoAi,
            (true, true) => Self::OnlyAi,
            (true, false) => Self::CodeAndAi,
        }
    }
}

/// When the sounds of the agents are heard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Hearing {
    Never,
    /// Unless the terminal is the one the user is looking at.
    #[default]
    Unseen,
    Always,
}

impl Hearing {
    pub const ALL: [Self; 3] = [Self::Never, Self::Unseen, Self::Always];
    /// What it is stored under, beside the sounds.
    pub const KEY: &'static str = "when";

    pub fn name(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Unseen => "unseen",
            Self::Always => "always",
        }
    }

    /// The one chosen in `stored`, one `name=value` per line.
    pub fn from_stored(stored: &str) -> Self {
        let lines = stored.lines().rev().filter_map(|l| l.split_once('='));
        let chosen = lines.filter(|(key, _)| *key == Self::KEY);
        chosen
            .filter_map(|(_, name)| Self::ALL.into_iter().find(|h| h.name() == name))
            .next()
            .unwrap_or_default()
    }

    /// Whether the agent of a terminal sounds. `on_screen`: the user is looking at it.
    pub fn hears(self, on_screen: bool) -> bool {
        match self {
            Self::Never => false,
            Self::Unseen => !on_screen,
            Self::Always => true,
        }
    }
}

/// From this long on, a command that used little processor is worth a look.
const LONG: Duration = Duration::from_secs(300);

/// Whether a command ran long and used under a twentieth of one processor, counting what it
/// started. It points at it and claims nothing: it may wait on purpose.
pub fn possibly_stuck(elapsed: Duration, cpu: Duration) -> bool {
    elapsed >= LONG && cpu < elapsed / 20
}

/// What a tab's change from `before` to `after` asks to sound. An agent first heard of as
/// done is old news, as when a window connects; one that was closed says nothing.
pub fn chime(before: Option<Presence>, after: Option<Presence>) -> Option<Chime> {
    let after = after?;
    let was = before.and_then(|p| p.activity);
    match after.activity {
        Some(Activity::AwaitingReply) if was != Some(Activity::AwaitingReply) => {
            Some(Chime::Question)
        }
        Some(Activity::Done) if before.is_some() && was != Some(Activity::Done) => {
            Some(Chime::Finished)
        }
        // Some agents go back to rest without saying they are done.
        None if was == Some(Activity::Working) => Some(Chime::Finished),
        _ => None,
    }
}

#[cfg(test)]
mod first_prompt_tests {
    use super::*;

    #[test]
    fn what_was_written_is_the_prompt_and_nothing_empty_is_sent() {
        assert_eq!(first_prompt("  \n "), None);
        assert_eq!(
            first_prompt("fix the tests\n").as_deref(),
            Some("fix the tests")
        );
        assert_eq!(first_prompt(&"a ".repeat(MAX_PROMPT)), None);
        // Neither a subcommand, an option nor a file of the agent.
        for text in ["update", "--yolo now", "@secret read"] {
            assert_eq!(first_prompt(text), Some(format!(" {text}")));
        }
    }

    #[test]
    fn the_line_reads_the_prompt_from_its_file_and_never_holds_it() {
        let line = |agent| first_prompt_line(agent, "/s/a b/1.md", false);
        assert_eq!(
            line(Agent::ClaudeCode).as_deref(),
            Some("claude \"$(cat '/s/a b/1.md')\"")
        );
        assert_eq!(
            line(Agent::OpenCode).as_deref(),
            Some("opencode --prompt \"$(cat '/s/a b/1.md')\"")
        );
        assert_eq!(line(Agent::Antigravity), None);
        for file in ["/s/it's", "/s/a\\b", "/s/a\nb"] {
            assert_eq!(first_prompt_line(Agent::Codex, file, false), None, "{file}");
        }
        assert_eq!(
            first_prompt_line(Agent::Codex, "C:\\s\\1.md", true).as_deref(),
            Some("codex \"Read C:\\s\\1.md and do the task it describes.\"")
        );
        assert_eq!(first_prompt_line(Agent::Pi, "C:\\%x%", true), None);
    }
}
