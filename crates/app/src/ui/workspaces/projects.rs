//! Project list interactions. The worktree picker has its own cursor and scroll position.
use super::*;

#[derive(Default)]
pub(super) struct Projects {
    focus: Option<FocusHandle>,
    blur: Option<gpui::Subscription>,
    scroll: ScrollHandle,
    cursor: usize,
    menu: Option<usize>,
    undo: Option<(Recent, usize)>,
    writing: bool,
    pub(super) generation: u64,
}

impl Projects {
    pub(super) fn next_read(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }
}

pub(in crate::ui) struct ProjectPath(pub String);

impl Render for ProjectPath {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(zpx(440.))
            .p(zpx(8.))
            .rounded(zpx(5.))
            .bg(rgb(ink::raised()))
            .text_color(rgb(ink::white()))
            .text_size(zpx(12.))
            .whitespace_normal()
            .child(wrappable(&self.0))
    }
}

pub(in crate::ui) fn wrappable(path: &str) -> String {
    path.replace(
        std::path::MAIN_SEPARATOR,
        &format!("{}\u{200b}", std::path::MAIN_SEPARATOR),
    )
}

pub(in crate::ui) fn project_name(path: &Path, name: &str) -> String {
    match path.parent().and_then(Path::file_name) {
        Some(parent) => format!("{name} · {}", parent.to_string_lossy()),
        None => name.to_owned(),
    }
}

// Up, down and remove, in the same order for pointer and keyboard navigation.
fn project_actions(index: usize, count: usize) -> [bool; 3] {
    [index > 0, index + 1 < count, true]
}

enum Change {
    Remove(PathBuf),
    Restore(Recent, usize),
    Move(PathBuf, PathBuf),
}

impl ReviewView {
    pub(super) fn set_projects(&mut self, entries: Vec<Recent>) {
        let selector = &mut self.selector;
        let p = &mut selector.projects;
        if let Some(old) = selector.entries.get(p.cursor) {
            p.cursor = entries
                .iter()
                .position(|e| e.root == old.root)
                .unwrap_or(p.cursor.min(entries.len().saturating_sub(1)));
        } else if selector.entries.is_empty() {
            p.cursor = entries.iter().position(|e| e.current).unwrap_or(0);
        }
        if p.undo
            .as_ref()
            .is_some_and(|(removed, _)| entries.iter().any(|e| e.root == removed.root))
        {
            p.undo = None;
        }
        selector.entries = entries;
        if p.focus.is_some() {
            p.scroll.scroll_to_item(p.cursor);
        }
    }

    pub(in crate::ui) fn forget_workspace(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.selector.entries.get(index) else {
            return;
        };
        if self.selector.projects.writing {
            return;
        }
        if entry.current {
            if let Some(root) = self.root.clone() {
                self.ask(
                    Pending::CloseWorkspace {
                        root,
                        name: format!("{} ({})", entry.name, entry.root.display()),
                        unsaved: self.unsaved_file(cx).is_some(),
                    },
                    cx,
                );
            }
            return;
        }
        let entry = self.selector.entries.remove(index);
        let root = entry.root.clone();
        self.selector.projects.undo = Some((entry, index));
        self.selector.projects.cursor = index.min(self.selector.entries.len());
        self.forget_recent(root, cx);
    }

    pub(in crate::ui) fn forget_recent(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.change_projects(Change::Remove(root), cx);
    }

    fn undo_removal(&mut self, cx: &mut Context<Self>) {
        if !self.selector.projects.writing
            && let Some((entry, at)) = self.selector.projects.undo.take()
        {
            self.change_projects(Change::Restore(entry, at), cx);
        }
    }

    pub(in crate::ui) fn move_workspace(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let entries = &mut self.selector.entries;
        if self.selector.projects.writing
            || from == to
            || from >= entries.len()
            || to >= entries.len()
        {
            return;
        }
        let onto = entries[to].root.clone();
        let entry = entries.remove(from);
        let moved = entry.root.clone();
        entries.insert(to, entry);
        self.select_project(to);
        self.change_projects(Change::Move(moved, onto), cx);
    }

    fn change_projects(&mut self, change: Change, cx: &mut Context<Self>) {
        let p = &mut self.selector.projects;
        p.writing = true;
        p.next_read();
        p.menu = None;
        cx.notify();
        let recent = self.services.recent.clone();
        let task = cx.background_executor().spawn(async move {
            let result = match &change {
                Change::Move(moved, onto) => recent.reorder(moved, onto),
                Change::Remove(root) => recent.forget(root),
                Change::Restore(entry, at) => recent.restore(&entry.root, *at),
            };
            (change, result)
        });
        cx.spawn(async move |this, cx| {
            let (change, result) = task.await;
            this.update(cx, |v, cx| {
                let p = &mut v.selector.projects;
                p.writing = false;
                if let Err(e) = result {
                    v.notice = Some(match change {
                        Change::Move(..) => localize!(
                            "No se pudo guardar el orden de los proyectos: {e}",
                            "Could not save project order: {e}"
                        ),
                        Change::Remove(root) => {
                            if p.undo.as_ref().is_some_and(|(entry, _)| entry.root == root) {
                                p.undo = None;
                            }
                            localize!(
                                "No se pudo quitar el proyecto: {e}",
                                "Could not remove project: {e}"
                            )
                        }
                        Change::Restore(entry, at) => {
                            p.undo = Some((entry, at));
                            localize!(
                                "No se pudo restaurar el proyecto: {e}",
                                "Could not restore project: {e}"
                            )
                        }
                    });
                }
                v.load_projects(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::ui) fn focus_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.take_project_focus(window, cx);
        self.load_projects(cx);
    }

    fn take_project_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.selector.projects;
        if p.focus.is_none() {
            let focus = cx.focus_handle();
            p.blur = Some(cx.on_blur(&focus, window, |v, _, cx| {
                v.selector.projects.focus = None;
                v.selector.projects.menu = None;
                cx.notify();
            }));
            p.focus = Some(focus);
        }
        window.focus(p.focus.as_ref().unwrap(), cx);
    }

    fn select_project(&mut self, at: usize) {
        let p = &mut self.selector.projects;
        p.cursor = at;
        p.menu = None;
        if at < self.selector.entries.len() {
            p.scroll.scroll_to_item(at);
        }
    }

    fn project_action(&mut self, index: usize, action: usize, cx: &mut Context<Self>) {
        self.select_project(index);
        match action {
            0 => self.move_workspace(index, index.saturating_sub(1), cx),
            1 => self.move_workspace(index, index + 1, cx),
            _ => self.forget_workspace(index, cx),
        }
        cx.notify();
    }

    pub(in crate::ui) fn project_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .selector
            .projects
            .focus
            .as_ref()
            .is_some_and(|f| f.is_focused(window))
        {
            return false;
        }
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        let p = &mut self.selector.projects;
        let count = self.selector.entries.len();
        let index = p.cursor;
        let n = count + 1 + usize::from(p.undo.is_some());
        let step = match key {
            "up" => -1,
            "tab" if stroke.modifiers.shift => -1,
            "down" | "tab" => 1,
            _ => 0,
        };
        if stroke.modifiers.modified() && key != "tab" {
            return false;
        }
        let enabled = project_actions(index, count);
        if let Some(action) = p.menu {
            match key {
                "escape" | "left" => p.menu = None,
                "enter" | "space" => self.project_action(index, action, cx),
                _ if step != 0 => p.menu = step_entry(&enabled, Some(action), step),
                _ => return false,
            }
        } else {
            match key {
                "escape" => window.focus(&self.focus, cx),
                "right" | "space" if index < count => p.menu = step_entry(&enabled, None, 1),
                "enter" if index == count && p.undo.is_some() => self.undo_removal(cx),
                "enter" if self.selector.entries.get(index).is_some_and(|e| e.current) => {
                    p.menu = step_entry(&enabled, None, 1)
                }
                "enter" => self.choose_workspace(index, cx),
                _ if step != 0 => {
                    self.select_project((index as isize + step).rem_euclid(n as isize) as usize)
                }
                _ => return false,
            }
        }
        if self.selector.projects.menu.is_some() {
            self.selector.projects.scroll.scroll_to_item(index);
        }
        cx.notify();
        true
    }

    fn project_row(&self, index: usize, entry: &Recent, cx: &mut Context<Self>) -> Div {
        let p = &self.selector.projects;
        let focused = p.focus.is_some() && p.cursor == index;
        let menu = p.menu.filter(|_| focused);
        let path = entry.root.display().to_string();
        let hint = path.clone();
        let name = project_name(&entry.root, &entry.name);
        let more = div()
            .id(("workspace-menu", index))
            .flex_none()
            .px(zpx(7.))
            .child("⋯")
            .cursor_pointer()
            .rounded(zpx(4.))
            .hover(|s| s.bg(rgb(ink::active())))
            .tooltip(|_, cx| cx.new(|_| Hint(tr("Acciones (→)", "Actions (→)"))).into())
            .on_click(cx.listener(move |v, _, window, cx| {
                cx.stop_propagation();
                v.take_project_focus(window, cx);
                v.select_project(index);
                if menu.is_none() {
                    v.selector.projects.menu =
                        step_entry(&project_actions(index, v.selector.entries.len()), None, 1);
                }
                cx.notify();
            }));
        let item = row()
            .id(("workspace", index))
            .gap(zpx(4.))
            .px(zpx(10.))
            .py(zpx(4.))
            .when(entry.current, |el| el.bg(rgb(ink::selected())))
            .when(!entry.current, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::hover())))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        window.focus(&v.focus, cx);
                        v.choose_workspace(index, cx);
                    }))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(entry.current, |el| {
                        el.child(
                            div()
                                .text_color(rgb(ink::white()))
                                .child(tr("✓ Abierto", "✓ Open")),
                        )
                    })
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(ink::white()))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(ink::muted()))
                            .when(focused, |el| el.whitespace_normal().child(wrappable(&path)))
                            .when(!focused, |el| el.truncate().child(path)),
                    ),
            )
            .child(more)
            .tooltip(move |_, cx| cx.new(|_| ProjectPath(hint.clone())).into())
            .on_drag(DraggedWorkspace { index, name }, |dragged, _, _, cx| {
                cx.new(|_| dragged.clone())
            })
            .drag_over::<DraggedWorkspace>(|s, _, _, _| s.bg(rgb(ink::hover_strong())))
            .on_drop(
                cx.listener(move |v, dragged: &DraggedWorkspace, window, cx| {
                    v.take_project_focus(window, cx);
                    v.move_workspace(dragged.index, index, cx);
                }),
            );
        let remove = if entry.current {
            tr("Cerrar y quitar…", "Close and remove…")
        } else {
            tr("Quitar de recientes", "Remove from recents")
        };
        let actions = [tr("Subir", "Move up"), tr("Bajar", "Move down"), remove];
        let enabled = project_actions(index, self.selector.entries.len());
        div()
            .flex_none()
            .border_l_2()
            .when(focused, |el| el.border_color(rgb(ink::blue())))
            .child(item)
            .when_some(menu, |el, selected| {
                el.children(actions.into_iter().enumerate().map(|(at, label)| {
                    let enabled = enabled[at] && !p.writing;
                    menu_entry(("project-action", at), label, enabled)
                        .whitespace_normal()
                        .when(selected == at, |el| {
                            el.bg(rgb(ink::selected()))
                                .border_l_2()
                                .border_color(rgb(ink::white()))
                        })
                        .when(enabled, |el| {
                            el.on_click(
                                cx.listener(move |v, _, _, cx| v.project_action(index, at, cx)),
                            )
                        })
                }))
            })
    }

    pub(in crate::ui) fn projects_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.selector.projects;
        let count = self.selector.entries.len();
        let focused = |at| p.focus.is_some() && p.cursor == at;
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .text_size(zpx(12.))
            .when_some(p.focus.as_ref(), |el, focus| el.track_focus(focus))
            .child(
                div()
                    .id("projects")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&p.scroll)
                    .children(
                        self.selector
                            .entries
                            .iter()
                            .enumerate()
                            .map(|(index, entry)| self.project_row(index, entry, cx)),
                    ),
            )
            .when_some(p.undo.as_ref(), |el, (entry, _)| {
                let name = project_name(&entry.root, &entry.name);
                el.child(
                    menu_entry("project-undo", tr("Deshacer", "Undo"), !p.writing)
                        .flex_none()
                        .when(focused(count), |el| {
                            el.border_l_2().border_color(rgb(ink::blue()))
                        })
                        .child(div().truncate().text_color(rgb(ink::muted())).child(name))
                        .on_click(cx.listener(|v, _, _, cx| v.undo_removal(cx))),
                )
            })
            .child(
                menu_entry("workspace-open", tr("Abrir carpeta…", "Open folder…"), true)
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(ink::line()))
                    .when(focused(count + usize::from(p.undo.is_some())), |el| {
                        el.border_l_2().border_color(rgb(ink::blue()))
                    })
                    .on_click(cx.listener(move |v, _, window, cx| {
                        window.focus(&v.focus, cx);
                        v.pick_workspace(cx);
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::Language;

    #[test]
    fn workspace_clones_and_close_actions_are_distinct_in_both_languages() {
        let before = Language::current();
        for (language, label) in [
            (Language::Spanish, "Cerrar y quitar"),
            (Language::English, "Close and remove"),
        ] {
            language.select();
            let a = project_name(Path::new("/a/demo"), "demo");
            let b = project_name(Path::new("/b/demo"), "demo");
            assert_ne!(a, b);
            let close = Pending::CloseWorkspace {
                root: "/a/demo".into(),
                name: a,
                unsaved: true,
            };
            assert_eq!(close.confirm_label(), label);
            assert!(close.body("file.rs").contains("file.rs"));
        }
        before.select();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod layout {
    use super::*;
    use crate::{
        language::Language,
        ui::{editor_regressions::plain_view, settings, theme},
    };
    use gpui::px;

    struct Narrow(gpui::Entity<ReviewView>);
    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .flex_col()
                .w(px(215.))
                .h(px(300.))
                .child(self.0.update(cx, |v, cx| v.projects_panel(cx)))
        }
    }

    #[test]
    fn workspace_open_folder_has_room_below_a_narrow_zoomed_list() {
        for language in [Language::English, Language::Spanish] {
            let before = (
                Language::current(),
                settings::zoom(),
                settings::reduced_motion(),
                theme::high_contrast(),
            );
            language.select();
            settings::set_zoom(150);
            settings::set_reduced_motion(true);
            theme::set_high_contrast(true);
            let scroll = ScrollHandle::new();
            let kept = scroll.clone();
            gpui_platform::headless().run(move |cx| {
                let view = cx.new(|cx| plain_view(Path::new("demo"), "x", cx));
                view.update(cx, |v, cx| {
                    v.selector.entries = (0..10)
                        .map(|at| Recent {
                            root: format!("/long/folder/{at}/demo").into(),
                            name: "demo".into(),
                            current: at == 0,
                        })
                        .collect();
                    v.selector.projects.scroll = kept;
                    v.selector.projects.focus = Some(cx.focus_handle());
                    v.selector.projects.menu = Some(1);
                    v.selector.projects.undo = Some((v.selector.entries.pop().unwrap(), 9));
                });
                let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| Narrow(view)));
                cx.spawn(async move |cx| {
                    open.await.expect("window");
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
            before.0.select();
            settings::set_zoom(before.1);
            settings::set_reduced_motion(before.2);
            theme::set_high_contrast(before.3);
            assert!(scroll.max_offset().y > px(0.));
            assert!(scroll.bounds().size.height > px(0.));
            assert!(scroll.bounds().bottom() < px(250.));
            assert!(scroll.bounds_for_item(8).is_some() && scroll.bounds_for_item(9).is_none());
        }
    }
}
