//! The `--agents` modes: each one ends the process.
use crate::{agents, cli};
use std::process;

/// Runs the `--agents` command `mode` asks for and exits; returns for any other mode.
pub(super) fn agent_modes(mode: &cli::Mode) {
    // No wildcard: a new mode must say whether AI off refuses it.
    let asks_agents = match *mode {
        cli::Mode::Agents
        | cli::Mode::Tell(..)
        | cli::Mode::Spawn(..)
        | cli::Mode::Report(_)
        | cli::Mode::Wait
        | cli::Mode::Status(_)
        | cli::Mode::Close(_)
        | cli::Mode::TaskAdd { .. }
        | cli::Mode::TaskList(_)
        | cli::Mode::TaskDone(_)
        | cli::Mode::Command(_)
        | cli::Mode::Worktrees
        | cli::Mode::RemoveWorktree(_) => true,
        cli::Mode::Help
        | cli::Mode::Version
        | cli::Mode::Workspace(_)
        | cli::Mode::Files(_)
        | cli::Mode::Open(_)
        | cli::Mode::Install(_) => false,
    };
    if asks_agents && let Some(code) = agents::refused_without_ai() {
        process::exit(code);
    }
    match mode {
        cli::Mode::Agents => process::exit(agents::list()),
        cli::Mode::Tell(to, text) => process::exit(agents::tell(*to, text)),
        cli::Mode::Spawn(branch, task, id) => process::exit(agents::spawn(branch, task, *id)),
        cli::Mode::Report(text) => process::exit(agents::report(text)),
        cli::Mode::Wait => process::exit(agents::wait()),
        cli::Mode::Status(target) => process::exit(agents::status(target.as_deref())),
        cli::Mode::Worktrees => process::exit(agents::worktree_list()),
        cli::Mode::RemoveWorktree(target) => process::exit(agents::worktree_remove(target)),
        cli::Mode::Close(target) => process::exit(agents::close(target.as_deref())),
        cli::Mode::TaskAdd {
            title,
            batch,
            branch,
            after,
        } => process::exit(agents::task_add(
            title,
            batch.as_deref(),
            branch.as_deref(),
            after,
        )),
        cli::Mode::TaskList(view) => process::exit(agents::task_list(view)),
        cli::Mode::TaskDone(id) => process::exit(agents::task_done(*id)),
        cli::Mode::Command(command) => process::exit(match command {
            cli::CommandMode::Set {
                label,
                command,
                overrides,
                kind,
                allow_args,
            } => agents::command_set(label, command, *overrides, *kind, *allow_args),
            cli::CommandMode::Run {
                label,
                wait,
                verbose,
                args,
            } => agents::command_run(label, *wait, *verbose, args),
            cli::CommandMode::Once {
                line,
                wait,
                verbose,
            } => agents::command_once(line, *wait, *verbose),
            cli::CommandMode::Stop(id) => agents::command_stop(*id),
            cli::CommandMode::List { all } => agents::command_list(*all),
        }),
        _ => {}
    }
}
