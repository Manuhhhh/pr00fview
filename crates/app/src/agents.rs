//! `pr00fview --agents`: what an agent in a terminal learns about the others, and how it
//! writes to them. Its readers are programs, so it speaks English only.
use pr00fview_core::{
    domain::agent::Activity,
    ports::git::{GitRead, Status},
};
use std::{fmt::Write, io, path::Path};
use verify_core::terminal::agents::{self, Agents, Error, Refusal};

/// Changed files listed for each agent.
const MAX_FILES: usize = 30;

pub fn list() -> i32 {
    let env = std::env::vars_os().collect();
    match agents::list(&env) {
        Ok(found) => {
            let git = verify_core::navigation::Project;
            print!("{}", describe(&found, |folder| git.status(folder)));
            0
        }
        Err(e) => fail(&e),
    }
}

pub fn tell(to: u64, text: &str) -> i32 {
    let env = std::env::vars_os().collect();
    match agents::tell(&env, to, text) {
        Ok(()) => {
            println!(
                "Left in the prompt of terminal {to}. The user decides whether to send it; \
                 do not wait for an answer."
            );
            0
        }
        Err(e) => fail(&e),
    }
}

fn fail(error: &Error) -> i32 {
    eprintln!("pr00fview: {}", explain(error));
    1
}

fn explain(error: &Error) -> String {
    match error {
        Error::Outside => {
            "this is not a Pr00fview terminal, or it was opened by an earlier version".into()
        }
        Error::Unsupported => {
            "the running terminal service is from another version; it is replaced once every \
             terminal and window is closed"
                .into()
        }
        Error::Io(e) => format!("cannot reach the terminal service: {e}"),
        Error::Refused(why) => match why {
            Refusal::Yourself => "that is your own terminal",
            Refusal::TooLong => "the message is longer than 16 KiB",
            Refusal::UnknownSender => "your terminal is no longer running",
            Refusal::NoAgent => "no agent is running in that terminal",
            Refusal::AwaitingReply => "that agent is waiting for the user; try again later",
            Refusal::NotReady => "that agent cannot take a message now",
        }
        .into(),
    }
}

fn describe(found: &Agents, status: impl Fn(&Path) -> io::Result<Status>) -> String {
    let mut out = format!("You are in terminal {}.\n", found.you);
    if found.others.is_empty() {
        out.push_str("No other agent is running.\n");
        return out;
    }
    out.push_str(
        "Changes are those of each agent's folder: Git does not tell who made them, and \
         agents in one folder share them.\n",
    );
    for peer in &found.others {
        let activity = match peer.presence.activity {
            Some(Activity::Working) => "working",
            Some(Activity::AwaitingReply) => "waiting for the user",
            Some(Activity::Done) => "done",
            Some(Activity::Error) => "error",
            None => "status not reported",
        };
        let name = peer.presence.agent.name();
        let _ = write!(out, "\nTerminal {}: {name}, {activity}\n", peer.tab);
        let Some(folder) = &peer.folder else {
            out.push_str("  folder unknown\n");
            continue;
        };
        let _ = writeln!(out, "  folder: {}", folder.display());
        match status(folder) {
            Ok(status) => files(&mut out, &status),
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                out.push_str("  not a Git repository\n");
            }
            Err(e) => {
                let _ = writeln!(out, "  changes unknown: {e}");
            }
        }
    }
    out
}

fn files(out: &mut String, status: &Status) {
    if let Some(branch) = &status.branch {
        let _ = writeln!(out, "  branch: {branch}");
    }
    // A partly staged file has two entries.
    let mut changed: Vec<_> = status.entries.iter().map(|e| (&e.path, e.status)).collect();
    changed.sort();
    changed.dedup_by_key(|c| c.0);
    if changed.is_empty() {
        out.push_str("  no uncommitted changes\n");
        return;
    }
    let _ = writeln!(out, "  uncommitted changes: {}", changed.len());
    for (path, letter) in changed.iter().take(MAX_FILES) {
        let _ = writeln!(out, "    {letter} {}", path.display());
    }
    if let Some(rest) = changed.len().checked_sub(MAX_FILES).filter(|n| *n > 0) {
        let _ = writeln!(out, "    and {rest} more");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::{
        domain::agent::{Agent, Presence},
        ports::git::{Entry, Group},
    };
    use verify_core::terminal::agents::Peer;

    fn peer(tab: u64, folder: &str, activity: Option<Activity>) -> Peer {
        Peer {
            tab,
            presence: Presence {
                agent: Agent::Codex,
                activity,
            },
            folder: Some(folder.into()),
        }
    }

    #[test]
    fn each_agent_is_listed_with_its_state_and_the_changes_of_its_folder() {
        let entry = |group, path: &str, status| Entry {
            group,
            path: path.into(),
            old_path: None,
            status,
            lines: None,
        };
        let found = Agents {
            you: 1,
            others: vec![
                peer(2, "/w/api", Some(Activity::Working)),
                peer(3, "/tmp", None),
                peer(4, "/broken", Some(Activity::Done)),
            ],
        };
        let text = describe(&found, |folder| match folder.to_str() {
            Some("/w/api") => Ok(Status {
                branch: Some("develop".into()),
                entries: vec![
                    entry(Group::Staged, "b.rs", 'M'),
                    entry(Group::Unstaged, "b.rs", 'M'),
                    entry(Group::Untracked, "a.rs", '?'),
                ],
                ..Status::default()
            }),
            Some("/tmp") => Err(io::ErrorKind::Unsupported.into()),
            _ => Err(io::Error::other("no access")),
        });
        assert_eq!(
            text,
            "You are in terminal 1.\n\
             Changes are those of each agent's folder: Git does not tell who made them, and \
             agents in one folder share them.\n\
             \nTerminal 2: Codex, working\n\
             \x20 folder: /w/api\n  branch: develop\n  uncommitted changes: 2\n\
             \x20   ? a.rs\n    M b.rs\n\
             \nTerminal 3: Codex, status not reported\n\
             \x20 folder: /tmp\n  not a Git repository\n\
             \nTerminal 4: Codex, done\n\
             \x20 folder: /broken\n  changes unknown: no access\n"
        );
    }

    #[test]
    fn alone_it_says_so() {
        let found = Agents {
            you: 1,
            others: vec![],
        };
        let text = describe(&found, |_| unreachable!());
        assert_eq!(text, "You are in terminal 1.\nNo other agent is running.\n");
    }
}
