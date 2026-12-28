//! The opt-in whole-run cache, through `check_blocking_cached` / `check_cached`.
//! Every check script appends to a counter file outside the checkout, so a test can
//! tell whether `check.sh` really ran.
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use tempfile::TempDir;
use verify_core::{
    sha256::sha256_hex,
    verify::{self, CacheOutcome, Status},
};

const RUST: &str = "pub fn cell_index(x: i32, y: i32, cols: i32) -> i32 {\n    y * cols + x\n}\n";
const LEAN: &str =
    "import GridIndex\n\ntheorem grid_index.cell_index_bounds (x : I32) : True := by\n  trivial\n";
const NAME: &str = "grid_index.cell_index_bounds";
const STANDARD: &str = "[propext, Classical.choice, Quot.sound]";
const BINS: [&str; 4] = ["aeneas", "charon", "charon-driver", "rust-toolchain"];

fn put(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

struct Fixture {
    dir: TempDir,
    counter: PathBuf,
    /// Outside the project: the counter, and the cache directory of the user.
    outside: TempDir,
}

impl Fixture {
    /// `body` runs after the counter line is appended.
    fn with(body: &str) -> Self {
        let counter_dir = TempDir::new().unwrap();
        let counter = counter_dir.path().join("runs");
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        put(root, verify::RUST_SOURCE, RUST);
        put(root, verify::LEAN_SPEC, LEAN);
        put(
            root,
            verify::EXTRACT_SCRIPT,
            "#!/usr/bin/env bash\nexit 0\n",
        );
        put(
            root,
            verify::CHECK_SCRIPT,
            &format!(
                "#!/usr/bin/env bash\necho x >> '{}'\n{body}",
                counter.display()
            ),
        );
        for bin in BINS {
            put(root, &format!(".aeneas/bin/{bin}"), &format!("{bin} v1"));
        }
        Self {
            dir,
            counter,
            outside: counter_dir,
        }
    }

    fn passing() -> Self {
        Self::with(&format!(
            "echo \"'{NAME}' depends on axioms: {STANDARD}\"\nexit 0\n"
        ))
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn home(&self) -> PathBuf {
        self.outside.path().join("cache")
    }

    fn cached_within(&self, timeout: Option<Duration>) -> verify::Run {
        verify::check_blocking_cached_in(&self.home(), self.root(), timeout)
    }

    fn runs(&self) -> usize {
        fs::read_to_string(&self.counter).map_or(0, |s| s.lines().count())
    }

    fn cache_dir(&self) -> PathBuf {
        let project = fs::canonicalize(self.root()).unwrap();
        self.home()
            .join("pr00fview/verify")
            .join(sha256_hex(project.to_str().unwrap().as_bytes()))
    }

    fn cache_files(&self) -> Vec<PathBuf> {
        let Ok(rd) = fs::read_dir(self.cache_dir()) else {
            return Vec::new();
        };
        let mut v: Vec<_> = rd.map(|e| e.unwrap().path()).collect();
        v.sort();
        v
    }

    fn append(&self, rel: &str, extra: &str) {
        let path = self.root().join(rel);
        let mut s = fs::read_to_string(&path).unwrap();
        s.push_str(extra);
        fs::write(path, s).unwrap();
    }

    fn cached(&self) -> verify::Run {
        self.cached_within(None)
    }
}

#[test]
fn second_run_is_a_hit_and_does_not_run_check_sh() {
    let fx = Fixture::passing();
    let first = fx.cached();
    assert_eq!(*first.cache_outcome(), CacheOutcome::Miss);
    assert_eq!(fx.runs(), 1);
    assert_eq!(first.verdicts[0].status(), Status::Proved);
    let files = fx.cache_files();
    assert_eq!(files.len(), 1);
    let name = files[0].file_name().unwrap().to_str().unwrap();
    assert!(name.ends_with(".v1") && name.len() == 64 + 3, "{name}");

    let second = fx.cached();
    assert_eq!(*second.cache_outcome(), CacheOutcome::Hit);
    assert_eq!(fx.runs(), 1, "a hit must not run check.sh");
    assert_eq!(second.verdicts, first.verdicts);
    assert_eq!(second.diagnostics, first.diagnostics);
    assert_eq!(fx.cache_files(), files);
}

#[test]
fn a_hit_is_judged_against_the_current_inputs() {
    let fx = Fixture::passing();
    fx.cached();
    let hit = fx.cached();
    assert_eq!(*hit.cache_outcome(), CacheOutcome::Hit);
    assert_eq!(hit.verdicts_at(fx.root())[0].status(), Status::Proved);
    fx.append(verify::LEAN_SPEC, "-- edited\n");
    let now = hit.verdicts_at(fx.root());
    assert_eq!(now[0].status(), Status::Stale);
    assert!(now[0].detail().contains(verify::LEAN_SPEC), "{:?}", now[0]);
    assert_eq!(hit.verdicts[0].status(), Status::Proved);
}

#[test]
fn changing_any_one_input_is_a_miss() {
    for input in [
        verify::RUST_SOURCE,
        verify::LEAN_SPEC,
        verify::CHECK_SCRIPT,
        verify::EXTRACT_SCRIPT,
    ] {
        let fx = Fixture::passing();
        fx.cached();
        fx.append(input, "\n# changed\n");
        let run = fx.cached();
        assert_eq!(*run.cache_outcome(), CacheOutcome::Miss, "{input}");
        assert_eq!(fx.runs(), 2, "{input}");
        assert_eq!(fx.cache_files().len(), 2, "{input}");
        assert_eq!(*fx.cached().cache_outcome(), CacheOutcome::Hit, "{input}");
        assert_eq!(fx.runs(), 2, "{input}");
    }
}

#[test]
fn changing_the_toolchain_is_a_miss() {
    for bin in BINS {
        let fx = Fixture::passing();
        fx.cached();
        put(fx.root(), &format!(".aeneas/bin/{bin}"), "v2");
        assert_eq!(*fx.cached().cache_outcome(), CacheOutcome::Miss, "{bin}");
        assert_eq!(fx.runs(), 2, "{bin}");
    }
    let fx = Fixture::passing();
    fx.cached();
    fs::create_dir(fx.root().join(".aeneas/lean")).unwrap();
    assert_eq!(*fx.cached().cache_outcome(), CacheOutcome::Miss);
    assert_eq!(fx.runs(), 2);
}

#[test]
fn a_missing_toolchain_file_disables_the_cache_without_failing_the_run() {
    for bin in BINS {
        let fx = Fixture::passing();
        fs::remove_file(fx.root().join(".aeneas/bin").join(bin)).unwrap();
        for n in 1..=2 {
            let run = fx.cached();
            assert!(
                matches!(run.cache_outcome(), CacheOutcome::Disabled(r) if !r.is_empty()),
                "{bin}: {:?}",
                run.cache_outcome()
            );
            assert_eq!(run.diagnostics.error, None, "{bin}");
            assert_eq!(run.verdicts[0].status(), Status::Proved, "{bin}");
            assert_eq!(fx.runs(), n, "{bin}: check.sh runs every time");
        }
        assert!(!fx.home().exists(), "{bin}: no write");
    }
}

fn assert_nothing_stored(fx: &Fixture, run: &verify::Run) {
    assert!(fx.cache_files().is_empty(), "{:?}", fx.cache_files());
    assert_ne!(*run.cache_outcome(), CacheOutcome::Hit);
}

#[test]
fn timeout_nonzero_exit_signal_and_snapshot_failure_are_never_stored() {
    let fx = Fixture::with("sleep 60\n");
    let run = fx.cached_within(Some(Duration::from_millis(300)));
    assert!(run.diagnostics.error.is_some());
    assert_nothing_stored(&fx, &run);

    let fx = Fixture::with("echo boom >&2\nexit 1\n");
    let run = fx.cached();
    assert_eq!(run.diagnostics.exit_code, Some(1));
    assert_nothing_stored(&fx, &run);
    fx.cached();
    assert_eq!(fx.runs(), 2, "a failure is never reused");

    let fx = Fixture::with("kill -9 $$\n");
    let run = fx.cached();
    assert_eq!(run.diagnostics.exit_code, None);
    assert_nothing_stored(&fx, &run);

    let fx = Fixture::passing();
    fs::remove_file(fx.root().join(verify::EXTRACT_SCRIPT)).unwrap();
    let run = fx.cached();
    assert!(run.verdicts.is_empty() && run.diagnostics.error.is_some());
    assert_nothing_stored(&fx, &run);
    assert_eq!(fx.runs(), 0);
}

#[test]
fn non_proved_complete_runs_are_cached_with_their_original_verdicts() {
    let fx = Fixture::with(&format!(
        "echo \"'{NAME}' depends on axioms: [propext, sorryAx]\"\n"
    ));
    let first = fx.cached();
    assert_eq!(first.verdicts[0].status(), Status::HasSorry);
    let second = fx.cached();
    assert_eq!(*second.cache_outcome(), CacheOutcome::Hit);
    assert_eq!(second.verdicts, first.verdicts);
    assert_eq!(fx.runs(), 1);

    let fx = Fixture::with("echo no evidence\n");
    let first = fx.cached();
    let second = fx.cached();
    assert_eq!(*second.cache_outcome(), CacheOutcome::Hit);
    assert_eq!(second.verdicts, first.verdicts);
    assert_eq!(second.verdicts[0].status(), Status::Failed);
}

#[test]
fn damaged_cache_files_are_a_miss_and_are_healed() {
    type Damage = fn(Vec<u8>) -> Vec<u8>;
    let damage: [(&str, Damage); 6] = [
        ("empty", |_| Vec::new()),
        ("garbage", |_| b"not a cache file".to_vec()),
        ("truncated", |b| b[..b.len() - 10].to_vec()),
        ("trailing", |mut b| {
            b.extend_from_slice(b"x");
            b
        }),
        ("flipped", |mut b| {
            let i = b.len() - 80;
            b[i] ^= 1;
            b
        }),
        ("foreign version", |b| {
            String::from_utf8_lossy(&b)
                .replacen("v1", "v9", 1)
                .into_bytes()
        }),
    ];
    for (label, f) in damage {
        let fx = Fixture::passing();
        fx.cached();
        let file = fx.cache_files().remove(0);
        let good = fs::read(&file).unwrap();
        fs::write(&file, f(good.clone())).unwrap();
        let run = fx.cached();
        assert_eq!(*run.cache_outcome(), CacheOutcome::Miss, "{label}");
        assert_eq!(run.verdicts[0].status(), Status::Proved, "{label}");
        assert_eq!(fx.runs(), 2, "{label}");
        assert_eq!(
            fs::read(&file).unwrap().len(),
            good.len(),
            "{label}: healed"
        );
        assert_eq!(*fx.cached().cache_outcome(), CacheOutcome::Hit, "{label}");
        assert_eq!(fx.runs(), 2, "{label}");
    }
}

#[test]
fn a_valid_file_stored_under_another_key_is_a_miss() {
    let fx = Fixture::passing();
    fx.cached();
    let first = fx.cache_files().remove(0);
    let foreign = fs::read(&first).unwrap();
    fx.append(verify::RUST_SOURCE, "\n// v2\n");
    fx.cached();
    let second: PathBuf = fx.cache_files().into_iter().find(|p| *p != first).unwrap();
    fs::write(&second, foreign).unwrap();
    assert_eq!(*fx.cached().cache_outcome(), CacheOutcome::Miss);
    assert_eq!(fx.runs(), 3);
}

#[test]
fn an_unwritable_cache_never_fails_the_run() {
    let fx = Fixture::passing();
    fs::write(fx.home(), "a file, not a directory").unwrap();
    for n in 1..=2 {
        let run = fx.cached();
        assert!(matches!(run.cache_outcome(), CacheOutcome::Disabled(r) if !r.is_empty()));
        assert_eq!(run.diagnostics.error, None);
        assert_eq!(run.verdicts[0].status(), Status::Proved);
        assert_eq!(fx.runs(), n);
    }

    let fx = Fixture::passing();
    fx.cached();
    let dir = fx.cache_dir();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
    let enforced = fs::write(dir.join("probe"), "x").is_err();
    fx.append(verify::RUST_SOURCE, "\n// v2\n");
    let run = fx.cached();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(run.diagnostics.error, None);
    assert_eq!(run.verdicts[0].status(), Status::Proved);
    if enforced {
        assert!(matches!(run.cache_outcome(), CacheOutcome::Disabled(_)));
        assert_eq!(fx.cache_files().len(), 1);
    }
}

#[test]
fn a_symlinked_cache_directory_is_not_followed() {
    let fx = Fixture::passing();
    let elsewhere = TempDir::new().unwrap();
    let dir = fx.cache_dir();
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), &dir).unwrap();
    let run = fx.cached();
    assert!(matches!(run.cache_outcome(), CacheOutcome::Disabled(_)));
    assert_eq!(run.verdicts[0].status(), Status::Proved);
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

#[test]
fn the_cache_directory_is_private() {
    let fx = Fixture::passing();
    fx.cached();
    for dir in [fx.home().join("pr00fview"), fx.cache_dir()] {
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{}", dir.display());
    }
}

#[test]
fn concurrent_runs_never_produce_a_torn_file() {
    let fx = Fixture::passing();
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..8).map(|_| s.spawn(|| fx.cached())).collect();
        for h in handles {
            let run = h.join().unwrap();
            assert_eq!(run.diagnostics.error, None, "{:?}", run.diagnostics);
            assert_eq!(run.verdicts[0].status(), Status::Proved);
            assert!(
                !matches!(run.cache_outcome(), CacheOutcome::Disabled(_)),
                "{:?}",
                run.cache_outcome()
            );
        }
    });
    assert_eq!(fx.cache_files().len(), 1, "{:?}", fx.cache_files());
    let before = fx.runs();
    assert_eq!(*fx.cached().cache_outcome(), CacheOutcome::Hit);
    assert_eq!(fx.runs(), before);
}

#[test]
fn uncached_check_is_unaffected_and_never_touches_the_cache() {
    let fx = Fixture::passing();
    fx.cached();
    let uncached = verify::check_blocking(fx.root());
    assert_eq!(fx.runs(), 2, "uncached check always runs check.sh");
    assert_eq!(
        *uncached.cache_outcome(),
        CacheOutcome::Disabled("cache not requested".into())
    );
    assert_eq!(uncached.diagnostics.error, None);
    assert_eq!(uncached.diagnostics.exit_code, Some(0));
    assert_eq!(
        uncached.diagnostics.stdout,
        format!("'{NAME}' depends on axioms: {STANDARD}\n")
    );
    assert_eq!(uncached.diagnostics.stderr, "");
    assert_eq!(uncached.verdicts.len(), 1);
    assert_eq!(uncached.verdicts[0].theorem(), NAME);
    assert_eq!(uncached.verdicts[0].status(), Status::Proved);
    assert_eq!(uncached.verdicts[0].detail(), "");
    assert_eq!(
        uncached.verdicts[0].axioms(),
        ["propext", "Classical.choice", "Quot.sound"]
    );

    let fresh = Fixture::passing();
    verify::check_blocking(fresh.root());
    verify::check_blocking_with(fresh.root(), None);
    assert!(!fresh.home().exists());
}

#[test]
fn async_cached_check_matches_the_blocking_one_in_the_users_cache() {
    // The variable cannot be changed for this process, so another runs.
    let Some(home) = std::env::var_os("PR00FVIEW_CACHE_TEST").map(PathBuf::from) else {
        let home = TempDir::new().unwrap();
        let name = "async_cached_check_matches_the_blocking_one_in_the_users_cache";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env("PR00FVIEW_CACHE_TEST", home.path())
            .env("XDG_CACHE_HOME", home.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        return;
    };
    let fx = Fixture::passing();
    let first = smol::block_on(verify::check_cached(fx.root().to_path_buf(), None));
    assert_eq!(*first.cache_outcome(), CacheOutcome::Miss);
    assert!(home.join("pr00fview/verify").is_dir());
    let second = smol::block_on(verify::check_cached(fx.root().to_path_buf(), None));
    assert_eq!(*second.cache_outcome(), CacheOutcome::Hit);
    assert_eq!(second.verdicts, first.verdicts);
    let blocking = verify::check_blocking_cached(fx.root(), None);
    assert_eq!(*blocking.cache_outcome(), CacheOutcome::Hit);
    assert_eq!(fx.runs(), 1);
    assert!(!fx.root().join(".pr00fview").exists());
}

#[test]
fn a_changed_toolchain_makes_every_run_stale() {
    const TOOL: &str = ".aeneas/bin/aeneas";
    let fx = Fixture::passing();
    let ran = fx.cached();
    let hit = fx.cached();
    let uncached = verify::check_blocking(fx.root());
    assert_eq!(*hit.cache_outcome(), CacheOutcome::Hit);
    for run in [&ran, &hit, &uncached] {
        assert_eq!(run.verdicts_at(fx.root()), run.verdicts);
    }

    fx.append(TOOL, "upgraded");
    for run in [&ran, &hit, &uncached] {
        let now = run.verdicts_at(fx.root());
        assert_eq!(now[0].status(), Status::Stale);
        assert!(now[0].detail().contains("toolchain"), "{:?}", now[0]);
        assert_eq!(run.verdicts[0].status(), Status::Proved);
    }
}

#[test]
fn a_toolchain_that_can_no_longer_be_observed_makes_a_run_stale() {
    let fx = Fixture::passing();
    let run = fx.cached();
    fs::remove_dir_all(fx.root().join(".aeneas")).unwrap();
    assert_eq!(run.verdicts_at(fx.root())[0].status(), Status::Stale);
}
