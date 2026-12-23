//! The recent workspaces: the selector of the top bar and the initials of the collapsed bar.
use super::settings::zpx;
use crate::ui::theme::ink;
use gpui::{
    Context, FocusHandle, FontWeight, KeystrokeEvent, MouseButton, MouseDownEvent, Render,
    ScrollHandle, Window, div, prelude::*, rgb,
};
use pr00fview_core::ports::recent::Recent;

use super::{
    ReviewView,
    menubar::{MenuKey, menu_key, step_entry},
    style::*,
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
    pub(super) entries: Vec<Recent>,
    /// The recent ones as the collapsed side bar lists them.
    pub(super) rail: Vec<Recent>,
    /// Entry chosen with the arrows; `entries.len()` is «Open folder…».
    highlight: Option<usize>,
    /// Who had the keyboard before the list took it.
    pub(super) back: Option<FocusHandle>,
    /// The name of the open workspace, once read.
    pub(super) name: Option<String>,
    /// Where the button is: a press there is not a press outside the list.
    button: ScrollHandle,
    list: ScrollHandle,
}

/// The first letter or digit of a name, or `?` when it has neither.
fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".into(), |c| c.to_uppercase().collect())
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
                match last {
                    Some(last) => this.open_workspace(last, cx),
                    None => this.pick_workspace(cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// Stores the folder just opened and reads its name.
    pub(super) fn remember_workspace(&mut self, cx: &mut Context<Self>) {
        self.selector.name = None;
        let Some(root) = self.root.clone() else {
            return;
        };
        let recent = self.services.recent.clone();
        let workspace = self.workspace;
        let task = cx.background_executor().spawn(async move {
            let stored = recent.remember(&root);
            (stored, recent.name(&root), recent.list(Some(&root)))
        });
        cx.spawn(async move |this, cx| {
            let (stored, name, listed) = task.await;
            this.update(cx, |this, cx| {
                if let Err(e) = stored {
                    this.notice = Some(localize!(
                        "No se pudo guardar el workspace reciente: {e}",
                        "Could not save the recent workspace: {e}"
                    ));
                }
                if this.workspace == workspace {
                    this.selector.name = Some(name);
                    this.selector.rail = listed;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The name of the open workspace; the folder name until the manifest is read.
    fn workspace_name(&self) -> String {
        match (&self.selector.name, &self.root) {
            (_, None) => tr("Sin workspace", "No workspace").into(),
            (Some(name), _) => name.clone(),
            (None, Some(root)) => root
                .file_name()
                .unwrap_or(root.as_os_str())
                .to_string_lossy()
                .into_owned(),
        }
    }

    /// Takes the keyboard like a menu does and reads the list again.
    fn open_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selector.back = self.take_keys(window, cx);
        self.selector.open = true;
        self.selector.highlight = None;
        self.selector.entries.clear();
        let recent = self.services.recent.clone();
        let root = self.root.clone();
        let task = cx
            .background_executor()
            .spawn(async move { recent.list(root.as_deref()) });
        cx.spawn(async move |this, cx| {
            let entries = task.await;
            this.update(cx, |this, cx| {
                // The arrows may already be on «Open folder…», which moves down.
                if this.selector.highlight.is_some() {
                    this.selector.highlight = Some(entries.len());
                }
                this.selector.entries = entries;
                cx.notify();
            })
            .ok();
        })
        .detach();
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
        if self.selector_key(key, cx) {
            self.close_selector(window, cx);
        }
    }

    /// What the keyboard does in the open list. True when the list must close.
    pub(super) fn selector_key(&mut self, key: MenuKey, cx: &mut Context<Self>) -> bool {
        match key {
            MenuKey::Close => true,
            MenuKey::Step(step) => {
                let entries = vec![true; self.selector.entries.len() + 1];
                self.selector.highlight = step_entry(&entries, self.selector.highlight, step);
                if let Some(at) = self.selector.highlight {
                    self.selector.list.scroll_to_item(at);
                }
                cx.notify();
                false
            }
            MenuKey::Run => match self.selector.highlight {
                Some(at) => {
                    self.choose_workspace(at, cx);
                    true
                }
                None => false,
            },
            MenuKey::Switch(_) | MenuKey::Swallow => false,
        }
    }

    /// A press on an entry of the list.
    pub(super) fn choose_workspace(&mut self, index: usize, cx: &mut Context<Self>) {
        match self.selector.entries.get(index) {
            // Reopening it would only drop what is on screen.
            Some(entry) if entry.current => {}
            Some(entry) => self.request_open_workspace(entry.root.clone(), cx),
            None => self.pick_workspace(cx),
        }
    }

    /// Takes an entry off the recent list; the folder stays where it is.
    pub(super) fn forget_workspace(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.selector.entries.get(index).is_none_or(|e| e.current) {
            return;
        }
        let root = self.selector.entries.remove(index).root;
        self.selector.rail = self.selector.entries.clone();
        self.selector.highlight = None;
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
            })
            .ok();
        })
        .detach();
        cx.notify();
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
        self.selector.rail = entries.clone();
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

    /// One initial per recent workspace, stacked at the bottom of the collapsed side bar.
    pub(super) fn workspace_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("workspace-rail")
            .flex()
            .flex_col()
            .items_center()
            .gap(zpx(6.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(zpx(6.))
            // Takes the free room, so the list sits at the bottom and still scrolls.
            .child(div().flex_1())
            .children(self.selector.rail.iter().enumerate().map(|(index, entry)| {
                let current = entry.current;
                let root = entry.root.clone();
                // The drag chip is already a floating name: it serves as the tooltip.
                let hint = DraggedWorkspace {
                    index,
                    name: entry.name.clone(),
                };
                row()
                    .id(("workspace-initial", index))
                    .size(zpx(28.))
                    .flex_none()
                    .justify_center()
                    .rounded(zpx(6.))
                    .border_1()
                    .border_color(rgb(if current { ink::white() } else { ink::line() }))
                    .bg(rgb(if current {
                        ink::selected()
                    } else {
                        ink::panel()
                    }))
                    .text_size(zpx(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if current { ink::white() } else { ink::muted() }))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::hover())).text_color(rgb(ink::white())))
                    .tooltip(move |_, cx| cx.new(|_| hint.clone()).into())
                    .on_click(cx.listener(move |v, _, _, cx| {
                        // Reopening the open one would only drop what is on screen.
                        if !current {
                            v.request_open_workspace(root.clone(), cx);
                        }
                    }))
                    .child(initial(&entry.name))
            }))
    }

    /// The button of the top bar; while open it carries the list.
    pub(super) fn workspace_selector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.selector.open;
        div()
            .id("workspace-anchor")
            .relative()
            .flex_none()
            .track_scroll(&self.selector.button)
            .child(
                div()
                    .id("workspace-selector")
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
                    .child(format!("{} ▾", self.workspace_name())),
            )
            .when(open, |el| el.child(dropdown(self.workspace_list(cx))))
    }

    fn workspace_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let highlight = self.selector.highlight;
        let count = self.selector.entries.len();
        menu_panel("workspace-list")
            .min_w(zpx(280.))
            .max_w(zpx(360.))
            // The smallest window still reaches every entry.
            .max_h(zpx(300.))
            .overflow_y_scroll()
            .track_scroll(&self.selector.list)
            .whitespace_nowrap()
            .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, window, cx| {
                // The button opens and closes by itself.
                if !v.selector.button.bounds().contains(&e.position) {
                    v.close_selector(window, cx);
                }
            }))
            .children(
                self.selector
                    .entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        let mark = if entry.current { "✓ " } else { "" };
                        // The open folder stays: reopening it would list it again.
                        let remove = (!entry.current).then(|| {
                            div()
                                .id(("workspace-forget", index))
                                .flex_none()
                                .px(zpx(6.))
                                .rounded(zpx(4.))
                                .text_color(rgb(ink::muted()))
                                .hover(|s| s.bg(rgb(ink::active())).text_color(rgb(ink::white())))
                                .child("×")
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    // The row under it would open the folder.
                                    cx.stop_propagation();
                                    v.forget_workspace(index, cx);
                                }))
                        });
                        row()
                            .id(("workspace", index))
                            .flex_none()
                            .gap(zpx(8.))
                            .px(zpx(14.))
                            .py(zpx(4.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::selected())))
                            .when(highlight == Some(index), |el| el.bg(rgb(ink::selected())))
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
                            .on_drop(cx.listener(move |v, dragged: &DraggedWorkspace, _, cx| {
                                v.move_workspace(dragged.index, index, cx)
                            }))
                            .children(remove)
                            .on_click(cx.listener(move |v, _, window, cx| {
                                v.close_selector(window, cx);
                                v.choose_workspace(index, cx);
                            }))
                    }),
            )
            .child(
                menu_entry("workspace-open", tr("Abrir carpeta…", "Open folder…"), true)
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(ink::line()))
                    .when(highlight == Some(count), |el| el.bg(rgb(ink::selected())))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.close_selector(window, cx);
                        v.choose_workspace(count, cx);
                    })),
            )
    }
}
