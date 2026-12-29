//! `pr00fview --agents command`: the commands agents declare and run.
use super::{duration, fail, resolved};
use crate::command_wait::{self, Before};
use pr00fview_core::{
    domain::commands::{Kind, Outcome},
    ports::terminal::CommandEntry,
};
use std::{
    fmt::Write,
    io,
    path::{Path, PathBuf},
    time::Duration,
};
use verify_core::terminal::agents::{self, Closed, Error};

/// The folder commands are declared for and run in: where it is called from.
pub(super) fn command_folder() -> io::Result<PathBuf> {
    Ok(plain(std::env::current_dir()?.canonicalize()?))
}

/// Without the `\\?\` prefix Windows gives a resolved path, which `cmd` cannot run in.
pub(super) fn plain(folder: PathBuf) -> PathBuf {
    let Some(rest) = folder.to_str().and_then(|f| f.strip_prefix(r"\\?\")) else {
        return folder;
    };
    match rest.strip_prefix(r"UNC\") {
        Some(share) => format!(r"\\{share}").into(),
        None if rest.get(1..2) == Some(":") => rest.into(),
        None => folder,
    }
}

pub fn command_set(
    label: &str,
    line: &str,
    overrides: bool,
    kind: Option<Kind>,
    allow_args: bool,
) -> i32 {
    if allow_args && !pr00fview_core::domain::commands::accepts_args(line) {
        eprintln!(
            "pr00fview: --allow-args requires a simple executable and fixed words without shell syntax"
        );
        return 2;
    }
    let declare = if allow_args {
        agents::declare_with_args
    } else {
        agents::declare
    };
    let env = std::env::vars_os().collect();
    let done = command_folder()
        .map_err(Error::Io)
        .and_then(|folder| declare(&env, &folder, label, line, overrides, kind));
    match done {
        Ok(id) => {
            println!(
                "Declared command {id}. Unless the user already approved this line for this \
                 repository, it runs only once they approve it in Pr00fview, under Commands; do \
                 not wait for that."
            );
            0
        }
        Err(e) => fail(&e),
    }
}

pub fn command_once(line: &str, wait: bool, verbose: bool) -> i32 {
    let env = std::env::vars_os().collect();
    let queued = command_folder()
        .map_err(Error::Io)
        .and_then(|folder| agents::command_once(&env, &folder, line));
    let id = match queued {
        Ok(id) => id,
        Err(e) => return fail(&e),
    };
    println!(
        "Queued one-off command {id}. Check Commands in Pr00fview for approval or to stop it."
    );
    if wait {
        wait_command(id, &Before::default(), verbose, || {
            agents::once_status(&env, id)
        })
    } else {
        0
    }
}

pub fn command_run(label: &str, wait: bool, verbose: bool, args: &[String]) -> i32 {
    if !pr00fview_core::domain::commands::valid_args(args) {
        eprintln!("pr00fview: at most 128 visible single-line arguments and 1024 characters total");
        return 2;
    }
    let env = std::env::vars_os().collect();
    let done = command_folder().map_err(Error::Io).and_then(|folder| {
        // Looked at first: an earlier outcome is not that of this run.
        let before = match wait {
            true => Before::of(agents::listed(&env)?),
            false => Before::default(),
        };
        let id = if args.is_empty() {
            agents::run_command(&env, &folder, label)?
        } else {
            agents::run_command_with_args(&env, &folder, label, args)?
        };
        Ok((id, before))
    });
    match done {
        Ok((id, before)) if wait => wait_command(id, &before, verbose, || agents::listed(&env)),
        Ok((id, _)) => {
            println!(
                "Queued command {id}. Run pr00fview --agents command list to see how it goes."
            );
            0
        }
        Err(e) => fail(&e),
    }
}

/// How often a waited command is looked at.
pub(super) const LOOK: Duration = Duration::from_millis(500);

pub(super) fn wait_command(
    id: u64,
    before: &Before,
    verbose: bool,
    poll: impl Fn() -> Result<Vec<CommandEntry>, Error>,
) -> i32 {
    let mut warned = false;
    let mut first = true;
    let list = || {
        if !std::mem::take(&mut first) {
            std::thread::sleep(LOOK);
        }
        poll()
    };
    let ended = command_wait::wait(id, before, list, |entry| {
        if !warned && entry.run.is_some_and(|run| run.overdue) {
            warned = true;
            println!(
                "Command {id} takes longer than usual; it goes on. Stop it with pr00fview \
                 --agents command stop {id} only if it is hung."
            );
        }
    });
    match ended {
        Ok(ended) => {
            let (said, code) = command_wait::outcome(id, &ended, verbose);
            print!("{said}");
            code
        }
        Err(e) => fail(&e),
    }
}

pub fn command_stop(id: u64) -> i32 {
    let env = std::env::vars_os().collect();
    match agents::stop_command(&env, id) {
        Ok(()) => {
            println!("Stopping command {id}.");
            0
        }
        Err(e) => fail(&e),
    }
}

pub fn command_list(all: bool) -> i32 {
    let env = std::env::vars_os().collect();
    let done = command_folder().map_err(Error::Io).and_then(|folder| {
        let entries = agents::listed_in(&env, &folder)?;
        Ok((folder, entries))
    });
    match done {
        Ok((folder, entries)) => {
            print!(
                "{}",
                listing_of(entries, (!all).then_some(folder.as_path()))
            );
            0
        }
        Err(e) => fail(&e),
    }
}

/// Only those of `folder`, the ones `command run` can name from there; all of them without.
pub(super) fn listing_of(mut entries: Vec<CommandEntry>, folder: Option<&Path>) -> String {
    let total = entries.len();
    if let Some(folder) = folder {
        let folder = resolved(folder.to_owned());
        entries.retain(|e| resolved(e.declaration.folder.clone()) == folder);
    }
    let elsewhere = total - entries.len();
    let mut out = if entries.is_empty() && elsewhere > 0 {
        "No command is declared for this folder.\n".into()
    } else if folder.is_some() && !entries.is_empty() {
        compact_listing(&entries)
    } else {
        listing(&entries)
    };
    if elsewhere > 0 {
        let _ = writeln!(
            out,
            "Declared in other folders, not shown: {elsewhere}. command list --all shows them."
        );
    }
    out
}

pub(super) fn compact_listing(entries: &[CommandEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        let d = &entry.declaration;
        let approval = if d.approved {
            "approved"
        } else {
            "needs approval"
        };
        let args = if d.allow_args { " --allow-args" } else { "" };
        let state = match entry.run {
            Some(run) if !run.running => "queued".into(),
            Some(run) => {
                let warning = if run.overdue { " overdue" } else { "" };
                format!("running {}{warning}", duration(run.elapsed))
            }
            None => match d.last {
                None => "idle".into(),
                Some(Outcome::Passed(_)) => "passed".into(),
                Some(Outcome::Failed(Some(code), _)) => format!("failed (exit {code})"),
                Some(Outcome::Failed(None, _)) => "failed".into(),
                Some(Outcome::Stopped(_)) => "stopped".into(),
            },
        };
        // Not declared in this folder yet, so it has no number.
        let (number, from) = match d.id {
            0 => ("-".into(), ", inherited"),
            id => (format!("{id}."), ""),
        };
        let _ = writeln!(
            out,
            "{number} {} [{}{args}, {approval}{from}, {state}] {}",
            d.label,
            d.kind.name(),
            crate::commands::summary(&d.command)
        );
    }
    out
}

pub(super) fn listing(entries: &[CommandEntry]) -> String {
    if entries.is_empty() {
        return "No command is declared.\n".into();
    }
    let mut out = String::new();
    for entry in entries {
        let declared = &entry.declaration;
        let number = match declared.id {
            0 => "-".into(),
            id => format!("{id}."),
        };
        let _ = writeln!(
            out,
            "{number} {} in {}: {}",
            declared.label,
            declared.folder.display(),
            declared.command
        );
        if declared.allow_args {
            out.push_str("   accepts arguments after --\n");
            if entry.run.is_some() || declared.last.is_some() {
                let which = if entry.run.is_some() {
                    "current"
                } else {
                    "last"
                };
                let _ = writeln!(out, "   {which} arguments: {:?}", declared.args);
            }
        }
        let approval = match declared.approved {
            true => "approved",
            false => "waits for the user to approve it in Pr00fview",
        };
        let replaces = match declared.overrides {
            true => "; its button replaces the extension's",
            false => "",
        };
        // Said only when its label does not already.
        let listed_under = match declared.kind == Kind::of(&declared.label) {
            true => String::new(),
            false => format!("; listed under {}", declared.kind.name()),
        };
        let from = match declared.id {
            0 => "; inherited from the repository, declared here when it first runs",
            _ => "",
        };
        let _ = writeln!(out, "   {approval}{replaces}{listed_under}{from}");
        match entry.run {
            Some(run) if run.running => {
                let _ = write!(out, "   running for {}", duration(run.elapsed));
                if let Some(cpu) = run.cpu {
                    let _ = write!(out, ", CPU {}", duration(cpu));
                }
                if run.overdue {
                    out.push_str(", past its limit: judge whether it is hung");
                }
                out.push('\n');
            }
            Some(_) => out.push_str("   queued\n"),
            None => {}
        }
        let last = declared.last.map(|last| match last {
            Outcome::Passed(took) => format!("last run passed after {}", duration(took)),
            Outcome::Failed(Some(code), took) => {
                format!("last run failed (exit {code}) after {}", duration(took))
            }
            Outcome::Failed(None, took) => format!("last run failed after {}", duration(took)),
            Outcome::Stopped(took) => format!("last run stopped after {}", duration(took)),
        });
        let longest = declared
            .longest
            .map(|took| format!("longest passing run {}", duration(took)));
        let times: Vec<String> = last.into_iter().chain(longest).collect();
        if !times.is_empty() {
            let _ = writeln!(out, "   {}", times.join("; "));
        }
        if let Some(log) = &entry.log {
            let _ = writeln!(out, "   output: {}", log.display());
        }
    }
    out
}

pub(super) fn farewell(closed: &Closed) -> String {
    if closed.folders.is_empty() {
        return "No worker to close: without a name, one is closed once it reported and its \
                turn is over, or once its terminal ended.\n"
            .into();
    }
    let mut out = String::new();
    for folder in &closed.folders {
        let _ = writeln!(out, "Closed the worker in {}.", folder.display());
    }
    out.push_str("Worktrees and branches are kept, with their commits.\n");
    if closed.unread > 0 {
        out.push_str("Unread reports are kept: run pr00fview --agents wait to read them.\n");
    }
    out
}
