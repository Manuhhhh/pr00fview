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

impl ReviewView {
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
                        this.review_outdated = true;
                        this.notice = Some(localize!(
                            "{} cambió en el disco. Tu borrador se conserva.",
                            "{} changed on disk. Your draft is kept.",
                            path.display()
                        ));
                    }
                    Ok(_) => this.open_document(index, path, None, cx),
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
