//! Verifies the liquid-sim contracts with the pinned Aeneas/Lean toolchain.
//!
//! This adapter supplies the fixture layout, the filesystem and the Aeneas/Lean runner.
//! Grading, freshness and the use case live in pr00fview-core.
//!
//! A run copies the trusted inputs into memory, stages them in a fresh temporary
//! directory next to a symlink to the trusted `.aeneas` toolchain, and runs
//! `verification/check.sh` there. Earlier runs and the project's `target/`
//! directory are never visible to it.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub use pr00fview_core::domain::verdict::{Diagnostics, Status, Verdict};
use pr00fview_core::{
    application::{
        standing::missing_input,
        verify::{CheckPorts, ContractSpec, check_contracts},
    },
    domain::freshness::{Freshness, Snapshot, toolchain_against},
    ports::{analysis::TheoremScanner, files::FileReader},
};

use crate::{
    cache,
    files::ProjectFiles,
    lean::{LeanEvidence, LeanScanner},
    runner::AeneasRunner,
};

pub const RUST_SOURCE: &str = "src/sim/grid_index.rs";
pub const LEAN_SPEC: &str = "verification/GridBounds.lean";
pub const CHECK_SCRIPT: &str = "verification/check.sh";
pub const EXTRACT_SCRIPT: &str = "verification/extract.sh";

/// What a project needs to be checked: the four inputs and the trusted toolchain.
pub const REQUIRED: [&str; 5] = [
    RUST_SOURCE,
    LEAN_SPEC,
    CHECK_SCRIPT,
    EXTRACT_SCRIPT,
    TOOLCHAIN,
];

/// The folder of the trusted toolchain, or a link to it.
const TOOLCHAIN: &str = ".aeneas";

/// Every file the check reads; changing any of them makes a run stale.
const INPUTS: [&str; 4] = [RUST_SOURCE, LEAN_SPEC, CHECK_SCRIPT, EXTRACT_SCRIPT];

/// The first of [`REQUIRED`] that `project` does not have.
pub fn missing(project: &Path) -> Option<String> {
    missing_input(&REQUIRED, |rel| {
        let path = project.join(rel);
        // A link of Linux to the toolchain cannot be followed from Windows; the check does.
        path.exists() || (cfg!(windows) && rel == TOOLCHAIN && path.is_symlink())
    })
}

/// A finished run. `verdicts` and `diagnostics` are owned public fields, as before the
/// core split; the freshness snapshot is private and stored once.
#[derive(Debug)]
pub struct Run {
    pub verdicts: Vec<Verdict>,
    pub diagnostics: Diagnostics,
    freshness: Freshness,
    /// Fingerprint of the toolchain taken before the check; `None` when it could not be taken.
    toolchain: Option<[u8; 32]>,
    cache: CacheOutcome,
}

/// How a run used the on-disk cache (see [`check_blocking_cached`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheOutcome {
    /// The stored result was returned; `check.sh` did not run.
    Hit,
    /// No usable entry; the check ran and a complete result was stored.
    Miss,
    /// The cache was not used, with the reason: not requested, no toolchain
    /// fingerprint, or an entry that could not be written. The check ran for real.
    Disabled(String),
}

impl Run {
    /// How this run used the cache. [`check`], [`check_with`] and the `check_blocking*`
    /// functions without `_cached` report `Disabled("cache not requested")`.
    pub fn cache_outcome(&self) -> &CacheOutcome {
        &self.cache
    }

    /// Verdicts as observed now. Every verdict becomes `Stale` when any snapshotted
    /// input is missing or differs from `project`, or when the toolchain changed.
    ///
    /// Blocking: it walks the whole toolchain, so call it off the UI thread.
    pub fn verdicts_at(&self, project: &Path) -> Vec<Verdict> {
        let files = ProjectFiles::new(project);
        let judged = self
            .freshness
            .verdicts_against(&self.verdicts, |rel| files.read(Path::new(rel)).ok());
        // Changed inputs already made them stale; the toolchain need not be walked.
        if judged != self.verdicts {
            return judged;
        }
        let observed = cache::toolchain_fingerprint(project).ok();
        toolchain_against(
            judged,
            self.toolchain.as_ref().map(<[u8; 32]>::as_slice),
            observed.as_ref().map(<[u8; 32]>::as_slice),
        )
    }
}

/// Runs the check off the calling thread, so the consumer never blocks.
pub async fn check(project: PathBuf) -> Run {
    check_with(project, None).await
}

/// Like [`check`], but kills the check and its child processes after `timeout`.
/// A timed-out run fails every theorem and reports it in `diagnostics.error`.
/// Dropping the future does not stop a running check; only the timeout does.
pub async fn check_with(project: PathBuf, timeout: Option<Duration>) -> Run {
    smol::unblock(move || check_blocking_with(&project, timeout)).await
}

/// Snapshots `project`, runs `check.sh` in a fresh staging directory, and grades
/// every theorem named in the Lean spec.
pub fn check_blocking(project: &Path) -> Run {
    check_blocking_with(project, None)
}

/// Like [`check_blocking`], with an optional time limit on the check script.
///
/// When the snapshot cannot be taken (an unreadable input or a spec that is not UTF-8),
/// `verdicts` is empty and `diagnostics.error` names the cause. Check the error before
/// reading an empty list as "no theorems".
pub fn check_blocking_with(project: &Path, timeout: Option<Duration>) -> Run {
    run_check(
        &ProjectFiles::new(project),
        project,
        timeout,
        CacheOutcome::Disabled("cache not requested".into()),
        cache::toolchain_fingerprint(project).ok(),
    )
}

fn run_check(
    files: &dyn FileReader,
    project: &Path,
    timeout: Option<Duration>,
    cache: CacheOutcome,
    toolchain: Option<[u8; 32]>,
) -> Run {
    let scanner = LeanScanner;
    let backend = AeneasRunner::new(project).with_timeout(timeout);
    let evidence = LeanEvidence;
    let ports = CheckPorts {
        files,
        scanner: &scanner,
        backend: &backend,
        evidence: &evidence,
    };
    let spec = ContractSpec {
        inputs: &INPUTS,
        lean_spec: LEAN_SPEC,
        // Failure details have always named the bare script, not its path.
        check_script: "check.sh",
    };
    let (verdicts, diagnostics, freshness) = check_contracts(&ports, &spec).into_parts();
    Run {
        verdicts,
        diagnostics,
        freshness,
        toolchain,
        cache,
    }
}

/// Like [`check_with`], but reuses a stored result when nothing it depends on changed.
/// See [`check_blocking_cached`].
pub async fn check_cached(project: PathBuf, timeout: Option<Duration>) -> Run {
    smol::unblock(move || check_blocking_cached(&project, timeout)).await
}

/// Like [`check_blocking_with`], with an opt-in on-disk cache of whole runs.
///
/// An entry lives in `<cache home>/pr00fview/verify/<project>/<key>.v1`, where the cache
/// home is `$XDG_CACHE_HOME` or `~/.cache` (one file per key, written atomically, directory
/// mode 0700), and is reused only when the key matches. The key is
/// SHA-256 over a versioned, length-prefixed encoding of: a trust-policy version, the
/// toolchain fingerprint, and the path and bytes of the four inputs. The fingerprint
/// covers the content of `.aeneas/bin/{aeneas,charon,charon-driver,rust-toolchain}`, and the
/// name, size and times of every other file of `.aeneas`, such as the Lean libraries and
/// mathlib, except its `cache` and `cargo` folders, which runs write to.
/// If the fingerprint cannot be computed the cache is [`CacheOutcome::Disabled`] and
/// nothing is read or written.
///
/// Only complete runs are stored: no `diagnostics.error` and exit code 0. Timeouts,
/// process failures, signals and snapshot failures are never stored, nor are `Stale`
/// verdicts. A hit returns the stored verdicts and diagnostics, and its freshness is
/// judged against the inputs read for this call, so [`Run::verdicts_at`] still reports
/// `Stale` once an input or the toolchain changes. An entry that is truncated, corrupt, of another version,
/// stored under another key, whose verdicts contradict the grading rule, or whose theorem names differ from the spec is a miss and
/// is overwritten. A cache that cannot be read or written never fails the run.
///
/// Nothing is ever read from the project: a checkout could bring a result nobody checked.
/// Clear the cache by deleting `<cache home>/pr00fview/verify`.
///
/// On Windows it is always [`CacheOutcome::Disabled`]: the toolchain is inside Linux, where its
/// files do not tell every change to Windows.
pub fn check_blocking_cached(project: &Path, timeout: Option<Duration>) -> Run {
    let home = if cfg!(windows) {
        Err("not available on Windows".into())
    } else {
        cache::home()
    };
    match home {
        Ok(home) => check_blocking_cached_in(&home, project, timeout),
        Err(reason) => run_check(
            &ProjectFiles::new(project),
            project,
            timeout,
            CacheOutcome::Disabled(reason),
            cache::toolchain_fingerprint(project).ok(),
        ),
    }
}

/// [`check_blocking_cached`] with its entries under `cache_home`.
pub fn check_blocking_cached_in(
    cache_home: &Path,
    project: &Path,
    timeout: Option<Duration>,
) -> Run {
    let files = ProjectFiles::new(project);
    check_cached_with(&files, cache_home, project, timeout)
}

fn check_cached_with(
    files: &dyn FileReader,
    cache_home: &Path,
    project: &Path,
    timeout: Option<Duration>,
) -> Run {
    let fingerprint = match cache::toolchain_fingerprint(project) {
        Ok(f) => f,
        Err(reason) => {
            let disabled = CacheOutcome::Disabled(reason);
            return run_check(files, project, timeout, disabled, None);
        }
    };
    // Every read below goes through `memo`, so the key, the hit and the check itself all
    // see the same bytes even if the files change on disk meanwhile.
    let memo = cache::MemoFiles::new(files);
    let snapshot: Result<Snapshot, _> = INPUTS
        .iter()
        .map(|&rel| memo.read(Path::new(rel)).map(|b| (rel.to_string(), b)))
        .collect();
    let Ok(snapshot) = snapshot else {
        let reason = "inputs unreadable; nothing to key".to_string();
        let disabled = CacheOutcome::Disabled(reason);
        return run_check(&memo, project, timeout, disabled, Some(fingerprint));
    };
    let key = cache::cache_key(&fingerprint, &snapshot);
    let dir = cache::dir(cache_home, project);
    // An absent or unusable entry is a miss; the fresh run below overwrites it.
    // A stored result must grade exactly the theorems the keyed spec declares, in order.
    // Otherwise it is a forged or damaged entry and counts as a miss.
    let declared = declared_theorems(&snapshot);
    if let Ok(Some(stored)) = cache::load(&dir, &key)
        && stored
            .verdicts
            .iter()
            .map(|v| v.theorem())
            .eq(declared.iter().map(String::as_str))
    {
        return Run {
            verdicts: stored.verdicts,
            diagnostics: stored.diagnostics,
            freshness: Freshness::new(snapshot),
            toolchain: Some(fingerprint),
            cache: CacheOutcome::Hit,
        };
    }
    let mut run = run_check(
        &memo,
        project,
        timeout,
        CacheOutcome::Miss,
        Some(fingerprint),
    );
    if let Some(bytes) = cache::encode(&key, &run.verdicts, &run.diagnostics)
        && let Err(reason) = cache::store(&dir, &key, &bytes)
    {
        run.cache = CacheOutcome::Disabled(reason);
    }
    run
}

/// Theorem names of the Lean spec in `snapshot`, as the real check would grade them.
fn declared_theorems(snapshot: &Snapshot) -> Vec<String> {
    snapshot
        .iter()
        .find(|(rel, _)| rel == LEAN_SPEC)
        .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())
        .map(|text| {
            LeanScanner
                .theorems(text)
                .into_iter()
                .map(|t| t.name)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(all(test, unix))]
mod tests {
    use pr00fview_core::domain::verdict::{failed, grade};
    use std::{collections::HashMap, fs, io, sync::Mutex};

    use tempfile::TempDir;

    use super::*;

    /// Serves the real bytes on the first read of a path and altered bytes afterwards.
    struct Flipping {
        inner: ProjectFiles,
        reads: Mutex<HashMap<PathBuf, usize>>,
    }

    impl FileReader for Flipping {
        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            let mut bytes = self.inner.read(path)?;
            let mut reads = self.reads.lock().unwrap();
            let n = reads.entry(path.to_path_buf()).or_insert(0);
            *n += 1;
            if *n > 1 {
                bytes.extend_from_slice(b"\n-- altered by a later read\n");
            }
            Ok(bytes)
        }
    }

    fn put(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn key_check_and_freshness_use_the_bytes_of_one_read() {
        const LEAN: &str = "theorem t.a : True := trivial\n";
        let dir = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        let root = dir.path();
        let staged = out.path().join("staged-spec");
        put(root, RUST_SOURCE, "pub fn f() {}\n");
        put(root, LEAN_SPEC, LEAN);
        put(root, EXTRACT_SCRIPT, "#!/usr/bin/env bash\n");
        put(
            root,
            CHECK_SCRIPT,
            &format!(
                "#!/usr/bin/env bash\ncp verification/GridBounds.lean '{}'\n\
                 echo \"'t.a' does not depend on any axioms\"\n",
                staged.display()
            ),
        );
        for bin in ["aeneas", "charon", "charon-driver", "rust-toolchain"] {
            put(root, &format!(".aeneas/bin/{bin}"), bin);
        }
        let reader = || Flipping {
            inner: ProjectFiles::new(root),
            reads: Mutex::new(HashMap::new()),
        };

        let run = check_cached_with(&reader(), out.path(), root, None);
        assert_eq!(run.cache, CacheOutcome::Miss);
        assert_eq!(run.verdicts[0].status(), Status::Proved);

        // Bytes of the first read: what the key, the staged check and freshness must share.
        let first: Snapshot = INPUTS
            .iter()
            .map(|r| (r.to_string(), fs::read(root.join(r)).unwrap()))
            .collect();
        let staged_spec = fs::read_to_string(&staged).unwrap();
        assert!(staged_spec.starts_with(LEAN), "{staged_spec:?}");
        assert!(!staged_spec.contains("altered"), "{staged_spec:?}");
        let key = cache::cache_key(&cache::toolchain_fingerprint(root).unwrap(), &first);
        assert!(
            cache::dir(out.path(), root)
                .join(format!("{key}.v1"))
                .is_file()
        );
        let current = run.freshness.verdicts_against(&run.verdicts, |rel| {
            first.iter().find(|(p, _)| p == rel).map(|(_, b)| b.clone())
        });
        assert_eq!(current, run.verdicts, "freshness must match the first read");

        // Same first read, so the same key: a hit, whatever later reads would return.
        let again = check_cached_with(&reader(), out.path(), root, None);
        assert_eq!(again.cache, CacheOutcome::Hit);
    }

    /// A project whose single check run appends to a counter outside the checkout.
    fn counted_project(lean: &str) -> (TempDir, TempDir, PathBuf) {
        let out = TempDir::new().unwrap();
        let counter = out.path().join("runs");
        let dir = project_counting_to(lean, &counter);
        (dir, out, counter)
    }

    /// Two projects built with the same `counter` have identical inputs, hence identical keys.
    fn project_counting_to(lean: &str, counter: &Path) -> TempDir {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        put(root, RUST_SOURCE, "pub fn f() {}\n");
        put(root, LEAN_SPEC, lean);
        put(root, EXTRACT_SCRIPT, "#!/usr/bin/env bash\n");
        put(
            root,
            CHECK_SCRIPT,
            &format!(
                "#!/usr/bin/env bash\necho x >> '{}'\n\
                 echo \"'t.a' does not depend on any axioms\"\n",
                counter.display()
            ),
        );
        for bin in ["aeneas", "charon", "charon-driver", "rust-toolchain"] {
            put(root, &format!(".aeneas/bin/{bin}"), bin);
        }
        dir
    }

    fn runs(counter: &Path) -> usize {
        fs::read_to_string(counter).map_or(0, |s| s.lines().count())
    }

    fn verdict(name: &str, status: Status) -> Verdict {
        match status {
            Status::Failed => failed(name, "boom"),
            _ => grade(name, Vec::new()),
        }
    }

    /// Replaces the stored entry with `verdicts`, correctly keyed and checksummed.
    fn forge(home: &Path, root: &Path, verdicts: &[Verdict]) {
        let files = ProjectFiles::new(root);
        let snapshot: Snapshot = INPUTS
            .iter()
            .map(|r| (r.to_string(), files.read(Path::new(r)).unwrap()))
            .collect();
        let key = cache::cache_key(&cache::toolchain_fingerprint(root).unwrap(), &snapshot);
        let diagnostics = Diagnostics {
            exit_code: Some(0),
            ..Diagnostics::default()
        };
        let bytes = cache::encode(&key, verdicts, &diagnostics).unwrap();
        fs::write(cache::dir(home, root).join(format!("{key}.v1")), bytes).unwrap();
    }

    #[test]
    fn entry_with_theorems_the_spec_does_not_declare_is_a_miss() {
        const LEAN: &str = "theorem t.a : True := trivial\n";
        for forged in [
            vec![verdict("zzz", Status::Proved)],
            vec![],
            vec![
                verdict("t.a", Status::Proved),
                verdict("t.a", Status::Failed),
            ],
            vec![
                verdict("t.a", Status::Proved),
                verdict("zzz", Status::Proved),
            ],
        ] {
            let (dir, out, counter) = counted_project(LEAN);
            let home = out.path();
            let root = dir.path();
            assert_eq!(
                check_blocking_cached_in(home, root, None).cache,
                CacheOutcome::Miss
            );
            forge(home, root, &forged);
            let run = check_blocking_cached_in(home, root, None);
            assert_eq!(run.cache, CacheOutcome::Miss, "{forged:?}");
            assert_eq!(runs(&counter), 2, "{forged:?}");
            let names: Vec<_> = run.verdicts.iter().map(|v| v.theorem()).collect();
            assert_eq!(names, ["t.a"]);
            // The forged entry was healed: the next call is a genuine hit.
            assert_eq!(
                check_blocking_cached_in(home, root, None).cache,
                CacheOutcome::Hit
            );
        }
    }

    #[test]
    fn symlinked_cache_directory_is_never_read() {
        const LEAN: &str = "theorem t.a : True := trivial\n";
        let out = TempDir::new().unwrap();
        let (home, counter) = (out.path(), out.path().join("runs"));
        let donor = project_counting_to(LEAN, &counter);
        let run = check_blocking_cached_in(home, donor.path(), None);
        assert_eq!(run.cache, CacheOutcome::Miss);
        let dir = project_counting_to(LEAN, &counter);
        std::os::unix::fs::symlink(cache::dir(home, donor.path()), cache::dir(home, dir.path()))
            .unwrap();
        let run = check_blocking_cached_in(home, dir.path(), None);
        // One run by the donor, one by this project: nothing was served from the donor.
        assert_eq!(runs(&counter), 2, "{:?}", run.cache);
        assert!(
            matches!(run.cache, CacheOutcome::Disabled(_)),
            "{:?}",
            run.cache
        );
    }

    #[test]
    fn a_result_that_came_with_the_project_is_never_read() {
        let (dir, out, counter) = counted_project("theorem t.a : True := trivial\n");
        let (home, root) = (out.path(), dir.path());
        check_blocking_cached_in(home, root, None);
        // The very entry that would be a hit, where entries used to live.
        let kept = cache::dir(home, root);
        let shipped = root.join(".pr00fview/cache");
        fs::create_dir_all(&shipped).unwrap();
        for entry in fs::read_dir(&kept).unwrap() {
            let entry = entry.unwrap();
            fs::rename(entry.path(), shipped.join(entry.file_name())).unwrap();
        }
        let run = check_blocking_cached_in(home, root, None);
        assert_eq!(run.cache, CacheOutcome::Miss);
        assert_eq!(runs(&counter), 2);
    }
}
