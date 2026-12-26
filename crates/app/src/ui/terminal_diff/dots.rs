//! The dot on the button of a view beside the terminal that changed while another one, or
//! none, was on screen.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

/// The last thing seen of one view, and whether it changed unseen since.
#[derive(Default)]
struct Dot {
    seen: Option<(u64, u64)>,
    on: bool,
}

impl Dot {
    /// `found` is what the view is of (a project, a folder) and what it shows; `None` while
    /// that is not known. Another subject starts over: it is not a change.
    fn look(&mut self, found: Option<(u64, u64)>, visible: bool) {
        if visible {
            self.on = false;
        }
        let Some((subject, shows)) = found else {
            return;
        };
        match self.seen {
            Some((same, before)) if same == subject => self.on |= !visible && before != shows,
            _ => self.on = false,
        }
        self.seen = found;
    }
}

#[derive(Default)]
pub(in crate::ui) struct Dots {
    diff: Dot,
    tasks: Dot,
    commands: Dot,
}

pub(in crate::ui) fn digest(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

impl ReviewView {
    /// Compares each view beside the terminal with what was last seen of it.
    pub(in crate::ui) fn note_beside(&mut self) {
        let open = self.terminals.shown && self.terminals.diff.open;
        let chosen = self.beside_view();
        let visible = |view| open && chosen == view;
        let diff = &self.terminals.diff;
        let diff = diff.folder.as_ref().zip(diff.seen);
        let diff = diff.map(|(folder, seen)| (digest(folder), seen));
        let tasks = self.tasks_digest();
        let commands = self.commands_digest();
        let dots = &mut self.terminals.diff.dots;
        dots.diff.look(diff, visible(BesideView::Diff));
        dots.tasks.look(tasks, visible(BesideView::Tasks));
        dots.commands.look(commands, visible(BesideView::Commands));
    }

    pub(in crate::ui) fn dotted(&self, view: BesideView) -> bool {
        let dots = &self.terminals.diff.dots;
        match view {
            BesideView::Diff => dots.diff.on,
            BesideView::Tasks => dots.tasks.on,
            BesideView::Commands => dots.commands.on,
        }
    }
}
