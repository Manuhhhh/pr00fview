# The agent workflow

How coding agents work together inside Pr00fview, and what each word means. The commands and their limits are in the README, under [Coding agents](../README.md#coding-agents).

## Words

| Word | Meaning |
| --- | --- |
| **Project** | A repository, known by its main folder. A folder outside Git is a project of its own. |
| **Worktree** | A second working folder of a repository, on its own branch. Agents that write at the same time each need one. |
| **Session** | One row of the terminal lists. It keeps the folder it was created in and holds one or more tabs. The side bar lists them under **Sessions**. |
| **Terminal** | What the Terminals panel and the agent commands call a session or one of its tabs. |
| **Tab** | One screen of a session, with its own shell. Agent commands name a tab by its number: `terminal 3`. |
| **Process** | Anything running in a tab: the shell, an agent, a test run. Closing the tab ends it. |
| **Terminal service** | The background program that owns the processes, so they keep running after the window is closed. |
| **Agent** | A coding program (Claude Code, Codex, OpenCode, Antigravity, Pi) in the foreground of a tab. |
| **Orchestrator** | The agent that spawns others and collects what they report. |
| **Worker** | A session an orchestrator spawned, with its own branch, worktree, tab and agent. |
| **Subagent** | A helper an agent starts inside itself. Pr00fview does not list it; it is not a worker. |
| **Task** | An entry of the project's task list, added with `--agents task add`. |
| **Batch** | A group of tasks. The oldest unfinished one is the current batch. |
| **Declared command** | A line an agent declared for a folder, added with `--agents command set`. It runs only once you approve it. |
| **Label** | The name of a declared command. `build`, `run`, `lint`, `check` and `test` have footer buttons; the others are listed under **Commands**. |
| **Queue** | Where Pr00fview runs approved commands, one at a time, outside every terminal. `run` commands do not wait. |
| **Limit** | The longest successful run of a command plus a margin, with a floor; ten minutes before any successful run. Passing it warns and stops nothing. |

```text
Project
└── Worktree (branch)
    └── Session
        └── Tab ── shell ── agent ── commands it runs
```

## From request to result

1. You ask the orchestrator for something.
2. `pr00fview --agents spawn <branch> "<task>" [--task <number>]` creates the branch and worktree and starts a worker there. You approve each spawn.
3. The worker works and commits on its branch.
4. It runs `pr00fview --agents report "<summary>"`.
5. Pr00fview submits a fixed line in the orchestrator's prompt, and `--agents wait` hands it the report. A worker that ends without running `report` is told too, once, as having finished without one. The line waits while the prompt holds something, during a turn and at a question, and is then submitted by itself.
6. The orchestrator checks the work, integrates it and runs `--agents close` on the workers it no longer needs. Branches and worktrees stay.
7. Once a branch is merged, `--agents worktree remove <branch>` deletes its worktree if it is unused. The branch stays.

Pr00fview merges and pushes nothing, and removes a folder only when asked, as above. **A report is what an agent says, not proof**: only the checks it names, run again, show that something holds.

## States

| State | Meaning |
| --- | --- |
| Working | The agent is in a turn. |
| Waiting for response, error | It needs you. This outranks every other state of the session. |
| Done | Its turn is over. It does not say the work is right. |
| None | No agent, or one that reports no state. |

A declared command is **not approved**, then **approved**; a run of it is **queued**, **running** and at last **passed**, **failed** or **stopped**. When a running one passes its limit, its orchestrator judges whether it is hung and may stop it.

A task is **pending** until a worker is on its branch, then **in progress** or **needs you** as that worker is, **reported** once it reports and **done** when someone marks it.

## Other commands

| Command | Use |
| --- | --- |
| `--agents` | Who is there, in which folder, with which changed files. |
| `--agents send <terminal> "<text>"` | Leaves a message in that agent's prompt. You decide whether it is sent, except from an agent to its own worker: that one is submitted when the worker can take it. |
| `--agents status [<branch or folder>]` | What each worker runs and for how long. It stops nothing. |
| `--agents task list` | Batches, tasks and states. Read it before adding a task. |
| `--agents task done <n>` | Marks a task done. After the last one, lists worktrees that are unused or have uncommitted files. |
| `--agents worktree list\|remove <branch or folder>` | Tells which worktrees are unused and deletes one that is: merged, clean and with no open terminal. |
| `--agents command set\|run\|list\|stop` | Declares, queues (`run --wait` also waits for the result), lists and stops [commands](../README.md#commands-agents-declare). |

**Settings → AI** turns spawning, closing (and removing worktrees), report notices, the instructions for workers and for orchestrators, and declared commands on and off.
