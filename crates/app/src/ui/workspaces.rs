//! The projects of the side bar and the worktree selector of the top bar.
use std::path::PathBuf;

use super::settings::zpx;
use crate::ui::theme::ink;
use gpui::{
    Context, Div, FocusHandle, KeystrokeEvent, MouseButton, MouseDownEvent, Render, ScrollHandle,
    Stateful, Window, div, prelude::*, rgb,
};
use pr00fview_core::ports::{recent::Recent, worktree::Worktree};

use super::{
    Pending, ReviewView,
    menubar::{MenuKey, menu_key, step_entry},
    style::*,
    worktrees::short,
};
use crate::language::{localize, tr};

/// An entry of the list on its way to another place in it.
#[derive(Clone)]
struct DraggedWorkspace {
    index: usize,
    name: String,
}

impl Render for DraggedWorkspace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(zpx(10.))
            .py(zpx(3.))
            .rounded(zpx(4.))
            .bg(rgb(ink::raised()))
            .border_1()
            .border_color(rgb(ink::surface_edge()))
            .text_size(zpx(12.))
            .text_color(rgb(ink::white()))
            .child(self.name.clone())
    }
}

#[derive(Default)]
pub(super) struct Selector {
    pub(super) open: bool,
    /// The projects of the side bar.
    pub(super) entries: Vec<Recent>,
    /// The worktrees of the open folder; none outside Git.
    pub(super) trees: Vec<Worktree>,
    /// The one the open folder is in.
    pub(super) here: Option<usize>,
    /// Entry chosen with the arrows; `trees.len()` is «Manage worktrees…».
    highlight: Option<usize>,
    /// Who had the keyboard before the list took it.
    pub(super) back: Option<FocusHandle>,
    /// Where the button is: a press there is not a press outside the list.
    button: ScrollHandle,
    list: ScrollHandle,
}

impl ReviewView {
    /// Start-up without a path: the last workspace that still exists, or the folder picker.
    pub(super) fn open_last_workspace(&mut self, cx: &mut Context<Self>) {
        let epoch = self.epoch;
        let recent = self.services.recent.clone();
        let task = cx.background_executor().spawn(async move {
            let first = || recent.list(None).into_iter().next().map(|r| r.root);
            recent.last().or_else(first)
        });
        cx.spawn(async move |this, cx| {
            let last = task.await;
            this.update(cx, |this, cx| {
                // Anything opened meanwhile is newer than the stored list.
                if this.epoch != epoch {
                    return;
                }
                // Without one the window says how to open a folder: nothing is asked unprompted.
                if let Some(last) = last {
                    this.open_workspace(last, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Stores the folder just opened and reads the projects and its worktrees.
    pub(super) fn remember_workspace(&mut self, cx: &mut Context<Self>) {
        self.selector.trees.clear();
        self.selector.here = None;
        let Some(root) = self.root.clone() else {
            return;
        };
        let recent = self.services.recent.clone();
        let task = cx
            .background_executor()
            .spawn(async move { recent.remember(&root) });
        cx.spawn(async move |this, cx| {
            let stored = task.await;
            this.update(cx, |this, cx| {
                if let Err(e) = stored {
                    this.notice = Some(localize!(
                        "No se pudo guardar el workspace reciente: {e}",
                        "Could not save the recent workspace: {e}"
                    ));
                }
                this.load_projects(cx);
                this.load_trees(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn load_projects(&mut self, cx: &mut Context<Self>) {
        let recent = self.services.recent.clone();
        let root = self.root.clone();
        let task = cx
            .background_executor()
            .spawn(async move { recent.list(root.as_deref()) });
        cx.spawn(async move |this, cx| {
            let entries = task.await;
            this.update(cx, |this, cx| {
                this.selector.entries = entries;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn load_trees(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let worktrees = self.services.worktrees.clone();
        let workspace = self.workspace;
        let task = cx.background_executor().spawn(async move {
            let mut trees = worktrees.list(&root).unwrap_or_default();
            trees.retain(|tree| !tree.missing);
            // The open folder may be below one, or reached through a link.
            let real = |folder: &std::path::Path| {
                folder.canonicalize().unwrap_or_else(|_| folder.to_owned())
            };
            let open = real(&root);
            let here = trees
                .iter()
                .map(|tree| real(&tree.folder))
                .enumerate()
                .filter(|(_, folder)| open.starts_with(folder))
                .max_by_key(|(_, folder)| folder.as_os_str().len())
                .map(|(at, _)| at);
            (trees, here)
        });
        cx.spawn(async move |this, cx| {
            let (trees, here) = task.await;
            this.update(cx, |this, cx| {
                if this.workspace != workspace {
                    return;
                }
                // The arrows may already be on «Manage worktrees…», which moves down.
                if this.selector.highlight.is_some() {
                    this.selector.highlight = Some(trees.len());
                }
                this.selector.trees = trees;
                this.selector.here = here;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The branch of a worktree, or else the name of its folder.
    fn tree_name(tree: &Worktree) -> String {
        match &tree.branch {
            Some(branch) => short(branch).to_owned(),
            None => tree
                .folder
                .file_name()
                .unwrap_or(tree.folder.as_os_str())
                .to_string_lossy()
                .into_owned(),
        }
    }

    /// Takes the keyboard like a menu does and reads the list again.
    fn open_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selector.back = self.take_keys(window, cx);
        self.selector.open = true;
        self.selector.highlight = None;
        self.load_trees(cx);
        cx.notify();
    }

    pub(super) fn close_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.selector.open) {
            return;
        }
        if let Some(back) = self.selector.back.take() {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    /// Every key of the open list is the list's: none goes further.
    pub(super) fn selector_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = menu_key(
            event.keystroke.key.as_str(),
            event.keystroke.modifiers.modified(),
        );
        // «Manage worktrees…», after the last one, needs the window.
        if matches!(key, MenuKey::Run) && self.selector.highlight == Some(self.selector.trees.len())
        {
            self.close_selector(window, cx);
            self.open_worktrees(window, cx);
        } else if self.selector_key(key, cx) {
            self.close_selector(window, cx);
        }
    }

    /// What the keyboard does in the open list. True when the list must close.
    pub(super) fn selector_key(&mut self, key: MenuKey, cx: &mut Context<Self>) -> bool {
        match key {
            MenuKey::Close => true,
            MenuKey::Step(step) => {
                let entries = vec![true; self.selector.trees.len() + 1];
                self.selector.highlight = step_entry(&entries, self.selector.highlight, step);
                // «Manage worktrees…» is always in view.
                if let Some(at) = self.selector.highlight
                    && at < self.selector.trees.len()
                {
                    self.selector.list.scroll_to_item(at);
                }
                cx.notify();
                false
            }
            MenuKey::Run => match self.selector.highlight {
                Some(at) => {
                    self.choose_worktree(at, cx);
                    true
                }
                None => false,
            },
            MenuKey::Switch(_) | MenuKey::Swallow => false,
        }
    }

    /// Opens the folder of a worktree of the list.
    pub(super) fn choose_worktree(&mut self, index: usize, cx: &mut Context<Self>) {
        // Reopening this one would only drop what is on screen.
        if self.selector.here == Some(index) {
            return;
        }
        if let Some(tree) = self.selector.trees.get(index) {
            self.request_open_workspace(tree.folder.clone(), cx);
        }
    }

    /// A press on a project; past the last one, «Open folder…».
    pub(super) fn choose_workspace(&mut self, index: usize, cx: &mut Context<Self>) {
        match self.selector.entries.get(index) {
            // Reopening it would only drop what is on screen.
            Some(entry) if entry.current => {}
            Some(entry) => self.request_open_workspace(entry.root.clone(), cx),
            None => self.pick_workspace(cx),
        }
    }

    /// Takes an entry off the recent list; the folder stays where it is. The open one is
    /// closed too, so it asks first.
    pub(super) fn forget_workspace(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.selector.entries.get(index) else {
            return;
        };
        if entry.current {
            let name = entry.name.clone();
            // The list may spell the folder in another way.
            if let Some(root) = self.root.clone() {
                let unsaved = self.unsaved_file(cx).is_some();
                let pending = Pending::CloseWorkspace {
                    root,
                    name,
                    unsaved,
                };
                self.ask(pending, cx);
            }
            return;
        }
        let root = self.selector.entries.remove(index).root;
        self.selector.highlight = None;
        self.forget_recent(root, cx);
        cx.notify();
    }

    pub(super) fn forget_recent(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let recent = self.services.recent.clone();
        let task = cx
            .background_executor()
            .spawn(async move { recent.forget(&root) });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            this.update(cx, |this, cx| {
                if let Err(e) = done {
                    this.notice = Some(localize!(
                        "No se pudo quitar el workspace reciente: {e}",
                        "Could not remove the recent workspace: {e}"
                    ));
                    cx.notify();
                }
                // The open one is still in the panel until the list is read again.
                this.load_projects(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Puts the entry dragged from `from` where the one at `to` is.
    pub(super) fn move_workspace(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let entries = &mut self.selector.entries;
        if from == to || from >= entries.len() || to >= entries.len() {
            return;
        }
        let onto = entries[to].root.clone();
        let entry = entries.remove(from);
        let moved = entry.root.clone();
        entries.insert(to, entry);
        self.selector.highlight = None;
        let recent = self.services.recent.clone();
        let task = cx
            .background_executor()
            .spawn(async move { recent.reorder(&moved, &onto) });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            this.update(cx, |this, cx| {
                if let Err(e) = done {
                    this.notice = Some(localize!(
                        "No se pudo guardar el orden de los workspaces: {e}",
                        "Could not save the order of the workspaces: {e}"
                    ));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The side bar panel: the projects opened before, in the order the user keeps them.
    pub(super) fn projects_panel(&self, cx: &mut Context<Self>) -> Div {
        let count = self.selector.entries.len();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .text_size(zpx(12.))
            .whitespace_nowrap()
            .child(
                div()
                    .id("projects")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .children(
                        self.selector
                            .entries
                            .iter()
                            .enumerate()
                            .map(|(index, entry)| {
                                let mark = if entry.current { "✓ " } else { "" };
                                let current = entry.current;
                                let remove = div()
                                    .id(("workspace-forget", index))
                                    .flex_none()
                                    .px(zpx(6.))
                                    .rounded(zpx(4.))
                                    .text_color(rgb(ink::muted()))
                                    .hover(|s| {
                                        s.bg(rgb(ink::active())).text_color(rgb(ink::white()))
                                    })
                                    .child("×")
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        // The row under it would open the folder.
                                        cx.stop_propagation();
                                        v.forget_workspace(index, cx);
                                    }));
                                row()
                                    .id(("workspace", index))
                                    .flex_none()
                                    .gap(zpx(8.))
                                    .px(zpx(14.))
                                    .py(zpx(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(ink::selected())))
                                    .when(current, |el| el.bg(rgb(ink::selected())))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_color(rgb(ink::white()))
                                                    .child(format!("{mark}{}", entry.name)),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_color(rgb(ink::muted()))
                                                    .child(entry.root.display().to_string()),
                                            ),
                                    )
                                    .on_drag(
                                        DraggedWorkspace {
                                            index,
                                            name: entry.name.clone(),
                                        },
                                        |dragged, _, _, cx| cx.new(|_| dragged.clone()),
                                    )
                                    .drag_over::<DraggedWorkspace>(|s, _, _, _| {
                                        s.bg(rgb(ink::hover_strong()))
                                    })
                                    .on_drop(cx.listener(
                                        move |v, dragged: &DraggedWorkspace, _, cx| {
                                            v.move_workspace(dragged.index, index, cx)
                                        },
                                    ))
                                    .child(remove)
                                    .on_click(cx.listener(move |v, _, window, cx| {
                                        window.focus(&v.focus, cx);
                                        v.choose_workspace(index, cx);
                                    }))
                            }),
                    ),
            )
            .child(
                menu_entry("workspace-open", tr("Abrir carpeta…", "Open folder…"), true)
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(ink::line()))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        window.focus(&v.focus, cx);
                        v.choose_workspace(count, cx);
                    })),
            )
    }

    /// The button of the top bar; while open it carries the list. None outside Git.
    pub(super) fn worktree_selector(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let selector = &self.selector;
        let tree = selector.here.and_then(|at| selector.trees.get(at))?;
        let open = selector.open;
        let anchor = div()
            .id("worktree-anchor")
            .relative()
            .flex_none()
            .track_scroll(&selector.button)
            .child(
                div()
                    .id("worktree-selector")
                    .max_w(zpx(220.))
                    .truncate()
                    .px(zpx(8.))
                    .line_height(zpx(22.))
                    .rounded(zpx(4.))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .text_size(zpx(12.))
                    .text_color(rgb(if open { ink::white() } else { ink::text() }))
                    .when(open, |el| el.bg(rgb(ink::selected())))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, _, window, cx| {
                            // The root would take the keyboard before it is remembered.
                            window.prevent_default();
                            if v.selector.open {
                                v.close_selector(window, cx);
                            } else {
                                v.open_selector(window, cx);
                            }
                        }),
                    )
                    .child(format!("{} ▾", Self::tree_name(tree))),
            )
            .when(open, |el| el.child(dropdown(self.worktree_list(cx))));
        Some(anchor)
    }

    fn worktree_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let highlight = self.selector.highlight;
        let count = self.selector.trees.len();
        menu_panel("worktree-list")
            .min_w(zpx(280.))
            .max_w(zpx(360.))
            // The smallest window still reaches every entry.
            .max_h(zpx(300.))
            .whitespace_nowrap()
            .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, window, cx| {
                // The button opens and closes by itself.
                if !v.selector.button.bounds().contains(&e.position) {
                    v.close_selector(window, cx);
                }
            }))
            .child(
                div()
                    .id("worktree-folders")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.selector.list)
                    .children(self.selector.trees.iter().enumerate().map(|(index, tree)| {
                        let here = self.selector.here == Some(index);
                        let mark = if here { "✓ " } else { "" };
                        div()
                            .id(("worktree", index))
                            .flex_none()
                            .px(zpx(14.))
                            .py(zpx(4.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::selected())))
                            .when(highlight == Some(index), |el| el.bg(rgb(ink::selected())))
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(ink::white()))
                                    .child(format!("{mark}{}", Self::tree_name(tree))),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(ink::muted()))
                                    .child(tree.folder.display().to_string()),
                            )
                            .on_click(cx.listener(move |v, _, window, cx| {
                                v.close_selector(window, cx);
                                v.choose_worktree(index, cx);
                            }))
                    })),
            )
            .child(
                menu_entry(
                    "worktree-manage",
                    tr("Administrar worktrees…", "Manage worktrees…"),
                    true,
                )
                .flex_none()
                .border_t_1()
                .border_color(rgb(ink::line()))
                .when(highlight == Some(count), |el| el.bg(rgb(ink::selected())))
                .on_click(cx.listener(|v, _, window, cx| {
                    v.close_selector(window, cx);
                    v.open_worktrees(window, cx);
                })),
            )
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::ui::editor_regressions::plain_view;
    use gpui::{Bounds, Pixels, canvas};
    use std::{cell::Cell, path::Path, rc::Rc};

    /// A window with nothing but the list, and where the list was laid out.
    struct Sheet(gpui::Entity<ReviewView>, Rc<Cell<Bounds<Pixels>>>);

    impl Render for Sheet {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let list = self
                .0
                .update(cx, |v, cx| v.worktree_list(cx).into_any_element());
            let seen = self.1.clone();
            let measure = canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {});
            div().flex().items_start().child(
                div()
                    .relative()
                    .child(list)
                    .child(measure.absolute().top_0().left_0().size_full()),
            )
        }
    }

    /// The bounds of the whole list and of what scrolls in it, and how far that goes.
    fn laid_out(folders: usize) -> (Bounds<Pixels>, ScrollHandle) {
        let whole = Rc::new(Cell::new(Bounds::default()));
        let handle = Rc::new(std::cell::RefCell::new(None));
        let (seen, kept) = (whole.clone(), handle.clone());
        gpui_platform::headless().run(move |cx| {
            let view = cx.new(|cx| plain_view(Path::new("demo"), "x", cx));
            view.update(cx, |v, _| {
                v.selector.trees = (0..folders)
                    .map(|n| Worktree {
                        folder: format!("/projects/{n}").into(),
                        ..Worktree::default()
                    })
                    .collect();
                *kept.borrow_mut() = Some(v.selector.list.clone());
            });
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| Sheet(view, seen)));
            cx.spawn(async move |cx| {
                open.await.expect("window");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let handle = handle.borrow_mut().take().unwrap();
        (whole.get(), handle)
    }

    #[test]
    fn opening_a_folder_stays_below_the_folders_that_scroll() {
        let (whole, list) = laid_out(30);
        assert!(f32::from(whole.size.height) <= 301., "{whole:?}");
        assert!(f32::from(list.max_offset().y) > 100.);
        // Only the folders scroll: the entry has room of its own under them.
        assert!(list.bounds_for_item(29).is_some() && list.bounds_for_item(30).is_none());
        let room = f32::from(whole.bottom() - list.bounds().bottom());
        assert!(room > 20., "{room}");
    }

    #[test]
    fn a_few_folders_do_not_scroll() {
        let (_, list) = laid_out(2);
        assert!(list.bounds_for_item(1).is_some());
        assert_eq!(f32::from(list.max_offset().y), 0.);
    }
}
