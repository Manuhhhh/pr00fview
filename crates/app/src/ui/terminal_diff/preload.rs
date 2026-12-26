//! The diffs of the other folders of the session, read before they are asked for. One at a
//! time: those never read first, then the one read longest ago, so an edit, a commit or a
//! staging shows without every folder being read again at once.
use super::*;

/// Folders held besides the one on screen; each holds at most [`MAX_LINES`] lines.
const KEPT_FOLDERS: usize = 8;

impl DiffPanel {
    /// Keeps what `folder` shows, dropping the one read longest ago past the bound.
    pub(super) fn keep(&mut self, folder: PathBuf, mut kept: Kept) {
        self.reads += 1;
        kept.read = self.reads;
        self.kept.insert(folder, kept);
        while self.kept.len() > KEPT_FOLDERS {
            let oldest = self.kept.iter().min_by_key(|(_, k)| k.read);
            let Some(oldest) = oldest.map(|(folder, _)| folder.clone()) else {
                break;
            };
            self.kept.remove(&oldest);
        }
    }

    /// What was read is prepared again when next asked for: its colors are stale.
    pub(in crate::ui) fn forget_colors(&mut self) {
        self.generation += 1;
        self.seen = None;
        for kept in self.kept.values_mut() {
            kept.seen = None;
        }
    }

    /// The folder to read next among `wanted`.
    fn next_of(&self, wanted: &[PathBuf]) -> Option<PathBuf> {
        // A folder never read counts as the oldest of all.
        wanted
            .iter()
            .min_by_key(|folder| self.kept.get(*folder).map_or(0, |k| k.read))
            .cloned()
    }
}

impl ReviewView {
    /// Forgets the diffs of folders no terminal is in any more.
    pub(in crate::ui) fn drop_closed_diffs(&mut self) {
        let open = self.terminals.sessions.all();
        let kept = &mut self.terminals.diff.kept;
        kept.retain(|folder, _| open.iter().any(|s| &s.cwd == folder));
    }

    /// The other folders the top bar leads to.
    fn session_folders(&self) -> Vec<PathBuf> {
        let selected = self.terminals.selected;
        let family = selected.map(|id| self.terminals.sessions.family(id));
        let mut folders: Vec<PathBuf> = Vec::new();
        for id in family.unwrap_or_default() {
            let Some(session) = self.terminals.sessions.get(id) else {
                continue;
            };
            let folder = &session.cwd;
            if self.terminals.diff.folder.as_ref() != Some(folder) && !folders.contains(folder) {
                folders.push(folder.clone());
            }
        }
        // More than can be held would push each other out, to be prepared again each turn.
        folders.truncate(KEPT_FOLDERS);
        folders
    }

    /// Reads one folder of the session in the background; while some were never read, the
    /// next follows at once.
    pub(in crate::ui) fn preload_diffs(&mut self, cx: &mut Context<Self>) {
        self.drop_closed_diffs();
        let shown = self.terminals.shown && self.terminals.window_active;
        if !shown || !self.terminals.diff.open || self.terminals.diff.preloading {
            return;
        }
        let wanted = self.session_folders();
        let Some(folder) = self.terminals.diff.next_of(&wanted) else {
            return;
        };
        let diff = &mut self.terminals.diff;
        diff.preloading = true;
        let generation = diff.generation;
        let seen = diff.kept.get(&folder).and_then(|k| k.seen);
        let git = self.services.navigation.clone();
        let highlight = self.services.highlight.clone();
        let read = folder.clone();
        let job = cx.background_executor().spawn(async move {
            let answer = ask_git(&*git, &read);
            let found = fingerprint(&answer);
            (seen != Some(found)).then(|| (found, Shown::of(prepare(&highlight, answer))))
        });
        cx.spawn(async move |this, cx| {
            let news = job.await;
            this.update(cx, |v, cx| {
                v.terminals.diff.preloading = false;
                if v.terminals.diff.generation != generation {
                    return;
                }
                v.preloaded(folder, news, cx);
                let wanted = v.session_folders();
                if wanted
                    .iter()
                    .any(|f| !v.terminals.diff.kept.contains_key(f))
                {
                    v.preload_diffs(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn preloaded(&mut self, folder: PathBuf, news: Option<(u64, Shown)>, cx: &mut Context<Self>) {
        let diff = &mut self.terminals.diff;
        let old = diff.kept.remove(&folder);
        let Some((found, shown)) = news else {
            if let Some(old) = old {
                diff.keep(folder, old);
            }
            return;
        };
        let paths = |files: &[FileDiff]| files.iter().map(|f| f.path.clone()).collect();
        let before: Option<HashSet<String>> = old.as_ref().map(|k| paths(&k.files));
        let now: HashSet<String> = paths(&shown.files);
        let whole = shown.status.is_ok() && !shown.cut;
        let kept = Kept {
            status: shown.status,
            files: Arc::new(shown.files),
            cut: shown.cut,
            missing: shown.missing,
            seen: Some(found),
            collapsed: old.map(|k| k.collapsed).unwrap_or_default(),
            read: 0,
        };
        diff.keep(folder.clone(), kept);
        // Committed while another folder was on screen: its commit box settles too.
        if let Some(before) = before.filter(|_| whole) {
            self.close_settled_box(&folder, &before, &now, cx);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
impl DiffPanel {
    pub(in crate::ui) fn keeps(&self, folder: &Path) -> bool {
        self.kept.contains_key(folder)
    }
}
