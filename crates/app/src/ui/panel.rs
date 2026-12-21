//! Which panel the right pane offers. Lean and the gathered providers each add a category;
//! with none, only the editor remains.
use super::*;
use proofview_core::{
    application::panel::{Gathered, Layout as PanelLayout, gather},
    domain::panel::Category,
};

/// Categories with something to show: the gathered ones plus Lean's theorems.
pub(super) fn active_categories(lean: bool, gathered: &Gathered) -> Vec<Category> {
    let mut active = gathered.categories();
    if lean {
        active.push(Category::Theorems);
    }
    active
}

impl ReviewView {
    pub(super) fn panel_layout(&self) -> PanelLayout {
        PanelLayout::of(&active_categories(self.has_theorems(), &self.gathered))
    }

    /// Whether the right pane (and the 1/2/3 view choice) is offered at all.
    pub(super) fn panel_offered(&self) -> bool {
        self.panel_layout() != PanelLayout::Editor
    }

    /// Asks the providers about the open file off the GPUI thread. An answer that arrives
    /// after another file, a save or another project began is dropped.
    pub(super) fn load_panel(&mut self, cx: &mut Context<Self>) {
        self.gather_epoch += 1;
        let epoch = self.gather_epoch;
        let ws = self.workspace;
        let providers = self.services.providers.clone();
        let Some(file) = self.editor.as_ref().map(|d| d.path.clone()) else {
            self.gathered = Gathered::default();
            return;
        };
        if providers.is_empty() {
            self.gathered = Gathered::default();
            return;
        }
        let file = match &self.root {
            Some(root) => file.strip_prefix(root).map_or(file.clone(), Path::to_owned),
            None => file,
        };
        let job = cx
            .background_executor()
            .spawn(async move { gather(&providers, &file) });
        cx.spawn(async move |this, cx| {
            let gathered = job.await;
            this.update(cx, |v, cx| {
                if ws != v.workspace || v.gather_epoch != epoch {
                    return;
                }
                v.gathered = gathered;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_active_category_leaves_only_the_editor() {
        let none = Gathered::default();
        assert_eq!(
            PanelLayout::of(&active_categories(false, &none)),
            PanelLayout::Editor
        );
    }

    #[test]
    fn lean_alone_shows_the_theorem_list_directly() {
        let none = Gathered::default();
        assert_eq!(
            PanelLayout::of(&active_categories(true, &none)),
            PanelLayout::List(Category::Theorems)
        );
    }
}
