//! Which panel the right pane offers. C1 plumbing: Lean is the only category, so the
//! layout is `Editor` exactly when no theorem pane is available.
use super::*;
use proofview_core::{application::panel::Layout as PanelLayout, domain::panel::Category};

/// Categories with something to show. Providers are not consulted yet.
pub(super) fn active_categories(lean: bool) -> Vec<Category> {
    if lean {
        vec![Category::Theorems]
    } else {
        Vec::new()
    }
}

impl ReviewView {
    pub(super) fn panel_layout(&self) -> PanelLayout {
        PanelLayout::of(&active_categories(self.has_theorems()))
    }

    /// Whether the right pane (and the 1/2/3 view choice) is offered at all.
    pub(super) fn panel_offered(&self) -> bool {
        self.panel_layout() != PanelLayout::Editor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_active_category_leaves_only_the_editor() {
        assert_eq!(
            PanelLayout::of(&active_categories(false)),
            PanelLayout::Editor
        );
    }

    #[test]
    fn lean_alone_shows_the_theorem_list_directly() {
        assert_eq!(
            PanelLayout::of(&active_categories(true)),
            PanelLayout::List(Category::Theorems)
        );
    }
}
