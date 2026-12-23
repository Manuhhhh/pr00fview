//! Coming back to the code: what a terminal may have changed on disk is read again. A
//! draft is never replaced, and nothing a terminal printed changes a verdict.
use super::*;

/// The linked statements of a review, to tell whether a reload would change them.
fn statements(review: &Review) -> Vec<(&str, &str)> {
    review
        .linked
        .iter()
        .flat_map(|l| &l.contracts)
        .map(|t| (t.name.as_str(), t.statement.as_str()))
        .collect()
}

/// How often the open file is compared with the disk.
const DISK_POLL: std::time::Duration = std::time::Duration::from_secs(1);

impl ReviewView {
    /// Notices what other programs write to the open file while the window stays open.
    pub(super) fn watch_disk(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // The change a kept draft was already told about.
            let mut handled: Option<(PathBuf, String)> = None;
            loop {
                cx.background_executor().timer(DISK_POLL).await;
                let Ok(parked) = this.update(cx, |v, cx| v.clean_parked(cx)) else {
                    return;
                };
                for (path, persisted) in parked {
                    let Ok(text) = this.update(cx, |v, _| v.services.read_disk.clone()) else {
                        return;
                    };
                    let file = path.clone();
                    let read = cx
                        .background_executor()
                        .spawn(async move { text(&file) })
                        .await;
                    let Some(disk) = read.ok().filter(|disk| *disk != persisted) else {
                        continue;
                    };
                    if this
                        .update(cx, |v, cx| v.reload_parked(&path, disk, cx))
                        .is_err()
                    {
                        return;
                    }
                }
                let Ok((open, text)) = this.update(cx, |v, cx| {
                    let open = v.editor.as_ref().map(|draft| {
                        let persisted = draft.editor.read(cx).persisted().to_owned();
                        (draft.path.clone(), persisted)
                    });
                    (open, v.services.read_disk.clone())
                }) else {
                    return;
                };
                let Some((path, persisted)) = open else {
                    continue;
                };
                let file = path.clone();
                // A file that cannot be read is left alone: the save reports it.
                let read = cx
                    .background_executor()
                    .spawn(async move { text(&file) })
                    .await;
                let Some(disk) = read.ok().filter(|disk| *disk != persisted) else {
                    handled = None;
                    continue;
                };
                let looked = this.update(cx, |v, cx| {
                    let same = v.editor.as_ref().is_some_and(|d| d.path == path);
                    let dirty = v.draft_modified(cx);
                    // Reloading now would cancel the file just clicked.
                    let free = same && v.activity == Activity::Idle && !v.open_pending();
                    let now = (path, disk);
                    // A kept draft is told once. A clean file is read again until it shows
                    // the disk, since a reload can be overtaken by an edit.
                    if free && (!dirty || handled.as_ref() != Some(&now)) {
                        handled = dirty.then_some(now);
                        v.recheck_disk(cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// The unedited files waiting in other windows, with the text each was read with.
    fn clean_parked(&self, cx: &App) -> Vec<(PathBuf, String)> {
        self.windows
            .parked
            .iter()
            .filter_map(|draft| {
                let editor = draft.editor.read(cx);
                (!editor.modified()).then(|| (draft.path.clone(), editor.persisted().to_owned()))
            })
            .collect()
    }

    fn reload_parked(&mut self, path: &Path, text: String, cx: &mut Context<Self>) {
        // The reload would cancel a file just clicked: the next look does it.
        if self.activity != Activity::Idle || self.open_pending() {
            return;
        }
        if let Some(draft) = self.windows.parked.iter().find(|d| d.path == path)
            && !draft.editor.read(cx).modified()
        {
            draft
                .editor
                .update(cx, |editor, cx| editor.reload(text, cx));
        }
    }

    pub(super) fn recheck_disk(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.editor else {
            return;
        };
        if self.activity != Activity::Idle {
            return;
        }
        let path = draft.path.clone();
        let persisted = draft.editor.read(cx).persisted().to_owned();
        let index = self.current;
        let load = self.document_loader(index, &path, false);
        let refresh = self.services.refresh.clone();
        let root = self.root.clone();
        let (epoch, verdict_epoch) = (self.epoch, self.verdict_epoch);
        self.invalidate_execution();
        let task = cx.background_executor().spawn(async move {
            let loaded = load();
            (loaded, root.as_deref().and_then(|root| refresh(root)))
        });
        cx.spawn(async move |this, cx| {
            let (loaded, verdicts) = task.await;
            this.update(cx, |this, cx| {
                // Another file was opened or the draft was edited meanwhile.
                if this.epoch != epoch {
                    return;
                }
                if this.verdict_epoch == verdict_epoch
                    && let Some(verdicts) = verdicts
                {
                    this.evidence.refresh(verdicts);
                }
                let dirty = this.draft_modified(cx);
                match loaded {
                    Ok((review, readings)) if review.source == persisted => {
                        if statements(&review) != statements(&this.review) {
                            this.readings = readings;
                            this.show_review(index, review);
                            if !dirty && index.is_some() {
                                this.apply_review_colors(cx);
                            }
                        }
                        this.request_statements(cx);
                    }
                    Ok(_) if dirty => {
                        this.outdate_execution();
                        this.review_outdated = true;
                        this.notice = Some(localize!(
                            "{} cambió en el disco. Tu borrador se conserva.",
                            "{} changed on disk. Your draft is kept.",
                            path.display()
                        ));
                    }
                    // Read again in place: the cursor and the scroll stay where they are.
                    Ok((review, readings)) => {
                        this.outdate_execution();
                        this.readings = readings;
                        this.show_review(index, review);
                        if let Some(draft) = &this.editor {
                            let text = this.review.source.clone();
                            draft
                                .editor
                                .update(cx, |editor, cx| editor.reload(text, cx));
                        }
                        if index.is_some() {
                            this.apply_review_colors(cx);
                        } else {
                            this.schedule_highlight(cx);
                        }
                        this.request_statements(cx);
                        this.load_panel(cx);
                        this.refresh_visible();
                        this.review_outdated = false;
                        this.notice = None;
                        if this.nav.has_lean && !this.nav.catalog.all && this.using_catalog() {
                            this.load_catalog(cx);
                        }
                    }
                    Err(e) => {
                        this.review_outdated = true;
                        this.notice = Some(reload_failed_notice(&path, &e));
                    }
                }
                this.refresh_execution(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
