use super::*;
use pr00fview_core::domain::panel::Mode;
use pr00fview_core::ports::files::FileReader;
use std::sync::atomic::{AtomicU32, Ordering};
use verify_core::project_prefs::ProviderPrefs;

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A project folder that holds only its own `flint` launcher, removed on drop.
pub(crate) struct LocalFlint {
    base: PathBuf,
}

impl LocalFlint {
    pub(crate) fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("pr00fview-flint-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("flint"), "").unwrap();
        Self { base }
    }

    pub(crate) fn root(&self) -> PathBuf {
        self.base.clone()
    }
}

impl Drop for LocalFlint {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// A copy of the T0 sample project and a configuration directory, both in a fresh temp
/// directory that is removed on drop.
pub(crate) struct Example {
    base: PathBuf,
}

impl Example {
    pub(crate) fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!(
            "pr00fview-t2-acceptance-{}-{n}",
            std::process::id()
        ));
        let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../adapters/tests/fixtures/typescript-t0/project");
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut folder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(&base).unwrap();
        copy_tree(&sample, &base.join("project"));
        std::fs::create_dir_all(base.join("config")).unwrap();
        Self { base }
    }

    pub(crate) fn root(&self) -> PathBuf {
        self.base.join("project")
    }

    fn config(&self) -> PathBuf {
        self.base.join("config")
    }

    /// Every file of the copy, relative to its root (walked here, not listed by `git`).
    pub(crate) fn files(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        walk(&self.root(), Path::new(""), &mut found);
        found.sort();
        found
    }

    pub(crate) fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root().join(rel)).unwrap()
    }

    pub(crate) fn append(&self, rel: &str, text: &str) {
        let mut all = self.read(rel);
        all.push_str(text);
        std::fs::write(self.root().join(rel), all).unwrap();
    }

    /// Exercise both real adapters without Node or a package installation.
    pub(crate) fn install_replay_tools(&self, services: &mut ui::Services) {
        let bin = self.root().join("node_modules/.bin");
        std::fs::create_dir_all(&bin).unwrap();
        let vitest = include_str!("../../../adapters/tests/fixtures/typescript-t0/captured/vitest-run-partial-one-file.json")
            .replace("<project>", self.root().canonicalize().unwrap().to_str().unwrap());
        let tla = include_str!(
            "../../../adapters/tests/fixtures/typescript-t0/captured/tla-invariant-violated.txt"
        )
        .replace("<project>/", "");
        for (name, output, destination, code) in [
            ("vitest", vitest, r#"> "${3#--outputFile=}""#, 0),
            ("tla", tla, "", 12),
        ] {
            let tool = bin.join(name);
            let output = output.trim_end_matches('\n');
            let script = format!(
                "#!/bin/sh\necho run >> \"$0.calls\"\n/bin/cat {destination} <<'REPORT'\n{output}\nREPORT\nexit {code}\n"
            );
            std::fs::write(tool.with_extension("calls"), "").unwrap();
            std::fs::write(&tool, script).unwrap();
            #[cfg(unix)]
            {
                let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
                std::fs::set_permissions(tool, mode).unwrap();
            }
        }
        services.execution = Some(Arc::new(verify_core::execution::LocalExecution));
    }

    pub(crate) fn launches(&self) -> (usize, usize) {
        let count = |name| {
            self.read(&format!("node_modules/.bin/{name}.calls"))
                .lines()
                .count()
        };
        (count("vitest"), count("tla"))
    }

    /// `base` with the real providers, preference store, tool check, file reader and
    /// navigation (reading only: its `files` would run `git`, so it is never asked).
    pub(crate) fn services(&self, base: ui::Services) -> ui::Services {
        let (load_from, save_to) = (self.config(), self.config());
        ui::Services {
            providers: Arc::new(vec![
                Box::new(verify_core::vitest::Vitest),
                Box::new(verify_core::tla::TlaTs),
            ]),
            activation: None,
            updates: None,
            load_prefs: Arc::new(move |root| {
                let stored = project_prefs::load_in(&load_from, root);
                let prefs: ui::Prefs = stored
                    .settings
                    .into_iter()
                    .map(|(id, p)| (id, (p.mode, p.manual_files)))
                    .collect();
                (prefs, stored.problems)
            }),
            save_prefs: Arc::new(move |root, provider, mode, manual| {
                project_prefs::save_in(
                    &save_to,
                    root,
                    provider,
                    &ProviderPrefs {
                        mode,
                        manual_files: manual.to_vec(),
                    },
                )
            }),
            tool_status: Arc::new(tool_status),
            read_text: Arc::new(|root, rel| ProjectFiles::new(root).read(rel)),
            navigation: Arc::new(verify_core::navigation::Project),
            git: Arc::new(verify_core::navigation::Project),
            git_write: Arc::new(verify_core::navigation::Project),
            worktrees: Arc::new(verify_core::navigation::Project),
            ..base
        }
    }

    /// What the temporary configuration directory holds for `provider`.
    pub(crate) fn stored(&self, provider: &str) -> (Mode, Vec<PathBuf>) {
        let p = project_prefs::load_in(&self.config(), &self.root()).get(provider);
        (p.mode, p.manual_files)
    }
}

impl Drop for Example {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(root.join(dir)).unwrap() {
        let entry = entry.unwrap();
        let rel = dir.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            walk(root, &rel, out);
        } else {
            out.push(rel);
        }
    }
}
