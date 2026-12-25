//! Unsaved edits outlive the window: they are written down while they change and when it
//! closes, and come back with their workspace.
use super::*;
use pr00fview_core::ports::drafts::{Drafts, Unsaved};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, PoisonError};

/// How often changed drafts are written down.
const KEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

pub(super) type Order = Mutex<HashMap<PathBuf, u64>>;

#[derive(Default)]
pub(super) struct Kept {
    /// The workspace and fingerprint of what was last written down.
    pub(super) last: Option<(PathBuf, u64)>,
    writing: bool,
    /// The last write asked for.
    asked: u64,
    /// The newest write made for each workspace, held while writing: an older one never
    /// lands on it.
    order: Arc<Order>,
    /// Why the drafts did not come back, shown once a file is on screen.
    pub(super) warning: Option<String>,
    /// A workspace whose drafts could not be read: nothing is written over them.
    unread: Option<PathBuf>,
}

/// Runs `save` unless a newer write of the same workspace got there first.
pub(super) fn ordered(
    order: &Order,
    number: u64,
    root: &Path,
    save: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let mut made = order.lock().unwrap_or_else(PoisonError::into_inner);
    if made.get(root).is_some_and(|newest| *newest > number) {
        return Ok(());
    }
    made.insert(root.to_path_buf(), number);
    save()
}

fn write(
    store: &dyn Drafts,
    order: &Order,
    number: u64,
    root: &Path,
    drafts: &[Unsaved],
) -> io::Result<()> {
    ordered(order, number, root, || store.save(root, drafts))
}

fn fingerprint(drafts: &[Unsaved]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for draft in drafts {
        (&draft.path, &draft.baseline, &draft.text).hash(&mut hasher);
    }
    hasher.finish()
}

impl ReviewView {
    pub(super) fn watch_drafts(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(KEEP_EVERY).await;
                if this.update(cx, |v, cx| v.keep_drafts(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn unsaved_drafts(&self, cx: &App) -> Vec<Unsaved> {
        let mut drafts: Vec<Unsaved> = self
            .editor
            .iter()
            .chain(&self.windows.parked)
            .filter_map(|draft| {
                let editor = draft.editor.read(cx);
                editor.modified().then(|| Unsaved {
                    path: draft.path.clone(),
                    baseline: editor.persisted().to_owned(),
                    text: editor.text().to_owned(),
                })
            })
            .collect();
        drafts.sort_by(|a, b| a.path.cmp(&b.path));
        drafts
    }

    /// The drafts to write down, unless they are already there.
    fn drafts_to_keep(&self, cx: &App) -> Option<(PathBuf, Vec<Unsaved>)> {
        let root = self.root.clone()?;
        if self.kept.unread.as_ref() == Some(&root) {
            return None;
        }
        let drafts = self.unsaved_drafts(cx);
        let last = self.kept.last.as_ref().filter(|(kept, _)| *kept == root);
        let there = match last {
            Some((_, written)) => *written == fingerprint(&drafts),
            None => drafts.is_empty(),
        };
        (!there).then_some((root, drafts))
    }

    /// The next place in the order of writes.
    fn next_write(&mut self) -> u64 {
        self.kept.asked += 1;
        self.kept.asked
    }

    pub(super) fn keep_drafts(&mut self, cx: &mut Context<Self>) {
        if self.kept.writing {
            return;
        }
        let Some((root, drafts)) = self.drafts_to_keep(cx) else {
            return;
        };
        self.kept.writing = true;
        let now = (root.clone(), fingerprint(&drafts));
        let number = self.next_write();
        let order = self.kept.order.clone();
        let store = self.services.drafts.clone();
        let job = cx
            .background_executor()
            .spawn(async move { write(&*store, &order, number, &root, &drafts) });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                v.kept.writing = false;
                match done {
                    // Only now is it there: closing before this writes it again.
                    // Unless that workspace was left while it was being written.
                    Ok(()) if v.root.as_ref() == Some(&now.0) => v.kept.last = Some(now),
                    Ok(()) => {}
                    Err(e) => {
                        v.drafts_failed(&e);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The window is closing: written now, on this thread, or not at all.
    pub(super) fn flush_drafts(&mut self, cx: &App) {
        // A write still running may hold older text, so this one is made either way.
        let pending = self
            .kept
            .writing
            .then(|| {
                self.root
                    .clone()
                    .map(|root| (root, self.unsaved_drafts(cx)))
            })
            .flatten();
        let Some((root, drafts)) = pending.or_else(|| self.drafts_to_keep(cx)) else {
            return;
        };
        if self.kept.unread.as_ref() == Some(&root) {
            return;
        }
        let number = self.next_write();
        match write(
            &*self.services.drafts,
            &self.kept.order,
            number,
            &root,
            &drafts,
        ) {
            Ok(()) => self.kept.last = Some((root, fingerprint(&drafts))),
            Err(e) => eprintln!("pr00fview: could not keep the unsaved files: {e}"),
        }
    }

    /// The text a kept, unsaved edit of `path` started from.
    pub(super) fn kept_baseline(&self, path: &Path, cx: &App) -> Option<String> {
        let editor = self.draft_of(path)?.editor.read(cx);
        editor.modified().then(|| editor.persisted().to_owned())
    }

    /// The drafts of `root` were there and could not be read.
    pub(super) fn drafts_unread(&mut self, root: &Path, error: &io::Error) {
        // Damaged ones were moved aside, so writing again loses nothing.
        if error.kind() != io::ErrorKind::InvalidData {
            self.kept.unread = Some(root.to_path_buf());
        }
        self.drafts_failed(error);
        self.kept.warning = self.notice.clone();
    }

    pub(super) fn drafts_failed(&mut self, error: &io::Error) {
        self.notice = Some(localize!(
            "No se pudieron guardar los borradores: {error}",
            "Could not keep the unsaved files: {error}"
        ));
    }

    /// The workspace at `root` was left after its drafts were discarded on request.
    pub(super) fn forget_drafts(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        // What could not be read was never shown, so it was not discarded either.
        if self.kept.unread.as_ref() == Some(&root) {
            return;
        }
        // Written whatever was last recorded: the first write may still be on its way.
        self.kept.last = None;
        let number = self.next_write();
        let order = self.kept.order.clone();
        let store = self.services.drafts.clone();
        cx.background_executor()
            .spawn(async move { write(&*store, &order, number, &root, &[]) })
            .detach();
    }

    /// Each kept draft waits in its window again.
    pub(super) fn restore_drafts(&mut self, drafts: Vec<Unsaved>, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.kept.unread.as_ref() == Some(&root) {
            self.kept.unread = None;
        }
        self.kept.last = Some((root, fingerprint(&drafts)));
        for kept in drafts {
            let draft = self.make_draft(kept.path.clone(), kept.baseline, Some(&kept.text), cx);
            self.windows.parked.push(draft);
            self.restored_window(kept.path);
        }
    }
}
