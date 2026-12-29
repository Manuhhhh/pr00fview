//! `pr00fview --agents`: what an agent in a terminal learns about the others, how it
//! writes to them, and how it opens, hears, checks and closes its workers. Its readers are
//! programs, so it speaks English only. It also keeps the task list of a project. A check shows facts and stops nothing.
use commands::{command_folder, farewell, listing, plain};
use pr00fview_core::domain::agent::AiFeature;
use status::duration;
use std::io;
use tasks::{numbers, unusable_list};
use verify_core::terminal::agents::{self, Error, Refusal, Refused};
use workers::{here, trees, worker_folder};
use worktrees::{resolved, warn_leftover_worktrees};

// What only the test modules below reach through `super::*`.
#[cfg(test)]
use {
    crate::cli::TaskView,
    commands::{compact_listing, listing_of},
    pr00fview_core::{
        domain::{
            agent::Activity,
            commands::{Kind, Outcome},
            task_list::TaskList,
        },
        ports::{git::Status, terminal::CommandEntry},
    },
    status::{describe, report_status, tidings},
    std::{collections::HashMap, path::PathBuf, time::Duration},
    tasks::{MAX_TASKS, task_lines},
    verify_core::terminal::agents::{Agents, Closed, News, WorkerState},
    workers::{brief, for_orchestrator, recovery},
};

mod commands;
mod status;
mod tasks;
mod workers;
mod worktrees;

pub use commands::{command_list, command_once, command_run, command_set, command_stop};
pub use status::{close, list, status, tell, wait};
pub use tasks::{task_add, task_done, task_list};
pub use workers::{report, spawn};
pub use worktrees::{worktree_list, worktree_remove};

/// The refusal of `feature` when the user turned it off, or why that cannot be known.
fn switched_off(feature: AiFeature, refused: Refused) -> Option<Error> {
    match agents::enabled(feature) {
        Ok(true) => None,
        Ok(false) => Some(Error::Spawn(refused)),
        Err(e) => Some(Error::Io(e)),
    }
}

/// The exit code of an `--agents` command while AI is switched off; nothing is done then.
pub fn refused_without_ai() -> Option<i32> {
    match agents::enabled(AiFeature::Agents) {
        Ok(true) => None,
        Ok(false) => {
            eprintln!("pr00fview: AI is switched off (Settings > AI)");
            Some(1)
        }
        Err(e) => Some(fail(&Error::Io(e))),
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
        Error::Io(e) if e.kind() == io::ErrorKind::InvalidInput => e.to_string(),
        Error::Io(e) => format!("cannot reach the terminal service: {e}"),
        Error::Spawn(why) => match why {
            Refused::NoWindow => "open a Pr00fview window: it lists the terminals",
            Refused::UnknownSender => "your terminal is no longer running",
            Refused::UnsafePath => "the path of the task cannot be typed in a shell",
            Refused::Profile => {
                "the selected agent profile cannot be read: ask the user to fix profiles.json or \
                 choose No profile in the footer"
            }
            Refused::NotSpawned => "no agent spawned this terminal, so nobody awaits a report",
            Refused::TooLong => "the report is longer than 16 KiB",
            Refused::NotWorker => "no worker of yours is there",
            Refused::Working => "that worker is working; close it once its turn is over",
            Refused::Awaiting => {
                "that worker is waiting for the user: ask them to answer in its terminal"
            }
            Refused::Starting => "that worker is still starting; try again later",
            Refused::SpawnOff => {
                "the user turned off opening workers, in Pr00fview's Settings > AI"
            }
            Refused::CloseOff => {
                "the user turned off closing workers and removing worktrees, in Pr00fview's \
                 Settings > AI"
            }
            Refused::CommandsOff => {
                "the user turned off declared commands, in Pr00fview's Settings > AI"
            }
            Refused::InvalidCommand => {
                "a label is up to 40 characters and a command up to 300, each on one line with \
                 nothing hidden in it. Extra arguments require --allow-args"
            }
            Refused::TooManyCommands => {
                "no more commands can be declared; the user removes them in Pr00fview"
            }
            Refused::UnknownCommand => "no command of that label is declared for this folder",
            Refused::NotApproved => {
                "the user has not approved that command; they do it in Pr00fview, under Commands"
            }
            Refused::BusyCommand => "it is already queued or running",
            Refused::NotYourCommand => "no run of yours, or of a worker of yours, has that number",
        }
        .into(),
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

#[cfg(test)]
mod brief_tests;
#[cfg(test)]
mod folder_tests;
#[cfg(test)]
mod orchestration_tests;
#[cfg(test)]
mod status_tests;
#[cfg(test)]
mod tests;
