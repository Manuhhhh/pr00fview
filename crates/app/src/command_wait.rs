//! `command run --wait`: looks at the command list until the queued run ends. It only reads,
//! so ending it ends nothing and approves nothing.
use pr00fview_core::{domain::commands::Outcome, ports::terminal::CommandEntry};
use std::{
    fmt::Write as _,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const TAIL_LINES: usize = 40;
const TAIL_BYTES: u64 = 16 * 1024;

/// What is kept of the command before asking to run it, to tell that run from an earlier one.
#[derive(Default)]
pub struct Before {
    entries: Vec<CommandEntry>,
    written: Vec<(u64, Option<SystemTime>)>,
}

/// A log is written anew when its command starts.
fn written(log: Option<&Path>) -> Option<SystemTime> {
    std::fs::metadata(log?).ok()?.modified().ok()
}

impl Before {
    pub fn of(entries: Vec<CommandEntry>) -> Self {
        let logs = entries.iter().filter(|e| e.log.is_some());
        let written = logs
            .map(|e| (e.declaration.id, written(e.log.as_deref())))
            .collect();
        Self { entries, written }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Ended {
    pub outcome: Option<Outcome>,
    pub log: Option<PathBuf>,
}

/// Waits for the run of `id` to leave the queue. `list` answers what is declared now and
/// `look` is given the run while it goes on.
pub fn wait<E>(
    id: u64,
    before: &Before,
    mut list: impl FnMut() -> Result<Vec<CommandEntry>, E>,
    mut look: impl FnMut(&CommandEntry),
) -> Result<Ended, E> {
    let was = before.entries.iter().find(|e| e.declaration.id == id);
    let was_last = was.and_then(|e| e.declaration.last);
    let was_written = before.written.iter().find(|w| w.0 == id).and_then(|w| w.1);
    let mut started = false;
    loop {
        let entries = list()?;
        let mut mine = entries.iter().filter(|e| e.declaration.id == id);
        // A replaced line is listed twice: the run that goes on comes first.
        if let Some(entry) = mine.clone().find(|e| e.run.is_some()) {
            started |= entry.run.is_some_and(|run| run.running);
            look(entry);
            continue;
        }
        let Some(entry) = mine.next() else {
            return Ok(Ended {
                outcome: None,
                log: None,
            });
        };
        let last = entry.declaration.last;
        // Dropped while it waited, the outcome and the log are still the earlier ones.
        let ran = started || last != was_last || written(entry.log.as_deref()) != was_written;
        return Ok(Ended {
            outcome: last.filter(|_| ran),
            log: entry.log.clone(),
        });
    }
}

/// The last lines of a log, which may be large.
fn tail(log: &Path) -> io::Result<String> {
    let mut file = File::open(log)?;
    let from = file.metadata()?.len().saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let skip = lines.len().saturating_sub(TAIL_LINES);
    Ok(lines[skip..]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect())
}

/// What is printed of an ended run, and the exit code to end with.
pub fn outcome(id: u64, ended: &Ended, verbose: bool) -> (String, i32) {
    let after = |took: Duration| format!("after {} s", took.as_secs());
    let (how, code) = match ended.outcome {
        Some(Outcome::Passed(took)) => (format!("passed {}", after(took)), 0),
        Some(Outcome::Failed(Some(code), took)) => (
            format!("failed with exit code {code} {}", after(took)),
            code,
        ),
        Some(Outcome::Failed(None, took)) => {
            (format!("failed without an exit code {}", after(took)), 1)
        }
        Some(Outcome::Stopped(took)) => (format!("was stopped {}", after(took)), 1),
        None => {
            let said = format!(
                "Command {id} left the queue, but how it ended cannot be told: it was dropped, \
                 changed or removed. Run pr00fview --agents command list.\n"
            );
            return (said, 1);
        }
    };
    let mut said = format!("Command {id} {how}.\n");
    if let Some(log) = &ended.log {
        if !verbose && matches!(ended.outcome, Some(Outcome::Passed(_))) {
            let _ = writeln!(said, "Output: {}", log.display());
            return (said, code);
        }
        match tail(log) {
            Ok(lines) => {
                let _ = write!(said, "Last lines of {}:\n{lines}", log.display());
            }
            Err(e) => {
                let _ = writeln!(said, "Its output in {} cannot be read: {e}", log.display());
            }
        }
    }
    (said, code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::{
        domain::commands::{Declaration, Kind},
        ports::terminal::Progress,
    };

    const TOOK: Duration = Duration::from_secs(3);

    fn entry(last: Option<Outcome>, running: Option<bool>, log: Option<&Path>) -> CommandEntry {
        CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: vec![],
                id: 1,
                folder: "/w".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                kind: Kind::Test,
                approved: true,
                longest: None,
                last,
            },
            run: running.map(|running| Progress {
                running,
                elapsed: TOOK,
                cpu: None,
                overdue: false,
            }),
            log: log.map(Into::into),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("pr00fview-{name}-{}.log", std::process::id()))
    }

    fn waited(before: CommandEntry, then: Vec<CommandEntry>) -> (Ended, usize) {
        let mut then = then.into_iter();
        let mut looked = 0;
        let ended = wait(
            1,
            &Before::of(vec![before]),
            || then.next().map(|e| vec![e]).ok_or("asked again"),
            |_| looked += 1,
        );
        (ended.unwrap(), looked)
    }

    #[test]
    fn it_waits_its_turn_and_until_the_run_ends() {
        let failed = Outcome::Failed(Some(7), TOOK);
        let (ended, looked) = waited(
            entry(None, None, None),
            vec![
                entry(None, Some(false), None),
                entry(None, Some(true), None),
                entry(Some(failed), None, None),
            ],
        );
        assert_eq!((ended.outcome, looked), (Some(failed), 2));
    }

    #[test]
    fn a_run_that_ended_before_the_first_look_is_told_by_its_log() {
        let log = scratch("a_run_that_ended_before_the_first_look_is_told_by_its_log");
        std::fs::write(&log, "old").unwrap();
        let passed = Outcome::Passed(TOOK);
        let before = entry(Some(passed), None, Some(&log));
        let old = File::options().write(true).open(&log).unwrap();
        old.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        let kept = Before::of(vec![before.clone()]);
        std::fs::write(&log, "new").unwrap();
        let ended = wait(1, &kept, || Ok::<_, ()>(vec![before.clone()]), |_| {});
        std::fs::remove_file(&log).unwrap();
        assert_eq!(ended.unwrap().outcome, Some(passed));
    }

    #[test]
    fn a_run_dropped_before_it_started_is_not_given_the_earlier_outcome() {
        let passed = entry(Some(Outcome::Passed(TOOK)), None, None);
        let queued = entry(Some(Outcome::Passed(TOOK)), Some(false), None);
        let (ended, _) = waited(passed.clone(), vec![queued, passed]);
        assert_eq!(ended.outcome, None);
    }

    #[test]
    fn a_command_that_is_gone_has_no_outcome() {
        let ended = wait(1, &Before::default(), || Ok::<_, ()>(Vec::new()), |_| {});
        assert_eq!(ended.unwrap().outcome, None);
    }

    #[test]
    fn a_service_that_stops_answering_ends_the_wait() {
        let ended = wait(1, &Before::default(), || Err("old"), |_| {});
        assert_eq!(ended, Err("old"));
    }

    #[test]
    fn it_exits_with_the_code_of_the_command_and_shows_the_end_of_its_log() {
        let log = scratch("it_exits_with_the_code_of_the_command_and_shows_the_end_of_its_log");
        let lines: String = (1..=50).map(|n| format!("line {n}\n")).collect();
        std::fs::write(&log, lines).unwrap();
        let ended = |outcome| Ended {
            outcome,
            log: Some(log.clone()),
        };
        let (said, code) = outcome(1, &ended(Some(Outcome::Failed(Some(7), TOOK))), false);
        assert_eq!(code, 7);
        assert!(
            said.starts_with("Command 1 failed with exit code 7 after 3 s.\n"),
            "{said}"
        );
        assert!(
            said.contains("line 11\n") && said.ends_with("line 50\n"),
            "{said}"
        );
        assert!(!said.contains("line 10\n"), "{said}");
        let passed = ended(Some(Outcome::Passed(TOOK)));
        let (said, code) = outcome(1, &passed, false);
        assert_eq!(code, 0);
        assert_eq!(
            said,
            format!("Command 1 passed after 3 s.\nOutput: {}\n", log.display())
        );
        assert!(outcome(1, &passed, true).0.ends_with("line 50\n"));
        assert_eq!(
            outcome(1, &ended(Some(Outcome::Failed(None, TOOK))), false).1,
            1
        );
        assert_eq!(outcome(1, &ended(Some(Outcome::Stopped(TOOK))), false).1, 1);
        let (said, code) = outcome(1, &ended(None), false);
        assert_eq!(code, 1);
        assert!(
            said.contains("cannot be told") && !said.contains("line 50"),
            "{said}"
        );
        std::fs::remove_file(&log).unwrap();
    }
}
