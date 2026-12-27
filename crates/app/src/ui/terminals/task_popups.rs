//! Reading a task: the right-click menu of its card, its details, and the searchable history
//! of the project's tasks.
use std::path::{Path, PathBuf};

use gpui::{App, FontWeight, MouseButton, Pixels, Point, Window, div, prelude::*, rgb, rgba};
use pr00fview_core::domain::task_list::Task;

use super::overview::{processes, task_state};
use crate::language::{localize, tr};
use crate::ui::settings::zpx;
use crate::ui::style::{context_menu, menu_entry, menu_panel, row, small_button};
use crate::ui::theme::ink;
use crate::ui::{Context, ReviewView, navigation::Field};

#[derive(Default)]
pub(in crate::ui) struct TaskPopups {
    /// Where the right-click menu of a task is, and whose it is.
    menu: Option<(Point<Pixels>, PathBuf, u64)>,
    /// The task being read, over the history when opened from it.
    details: Option<(PathBuf, u64)>,
    /// The project whose history is open.
    history: Option<PathBuf>,
    /// Move focus to the topmost panel on the next frame.
    focus: bool,
}

impl ReviewView {
    pub(in crate::ui) fn open_task_menu(
        &mut self,
        project: PathBuf,
        id: u64,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.close_window_menu();
        self.task_popups.menu = Some((at, project, id));
        cx.notify();
    }

    pub(in crate::ui) fn open_task_details(
        &mut self,
        project: PathBuf,
        id: u64,
        cx: &mut Context<Self>,
    ) {
        self.task_popups.menu = None;
        self.task_popups.details = Some((project, id));
        self.task_popups.focus = true;
        cx.notify();
    }

    pub(in crate::ui) fn open_task_history(&mut self, project: PathBuf, cx: &mut Context<Self>) {
        self.nav.clear(Field::TaskHistory, cx);
        self.task_popups = TaskPopups {
            history: Some(project),
            focus: true,
            ..Default::default()
        };
        cx.notify();
    }

    pub(in crate::ui) fn task_popup_open(&self) -> bool {
        let popups = &self.task_popups;
        popups.menu.is_some() || popups.details.is_some() || popups.history.is_some()
    }

    /// Closes what is on top: the menu, else the details, else the history.
    pub(in crate::ui) fn close_task_popup(&mut self, cx: &mut Context<Self>) {
        let popups = &mut self.task_popups;
        if popups.menu.take().is_none() {
            if popups.details.take().is_none() {
                popups.history = None;
            }
            popups.focus = true;
        }
        cx.notify();
    }

    /// Whether a key is for the popups alone. Escape closes the one on top; the history
    /// keeps the others for its search box.
    pub(in crate::ui) fn task_popup_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.task_popup_open() {
            return false;
        }
        if key == "escape" {
            self.close_task_popup(cx);
            return true;
        }
        self.task_popups.menu.is_some() || self.task_popups.details.is_some()
    }

    fn task_of(&self, project: &Path, id: u64) -> Option<&Task> {
        let list = self.tasks_of(project)?;
        list.tasks.iter().find(|task| task.id == id)
    }

    pub(in crate::ui) fn detailed_task(&self) -> Option<&Task> {
        let (project, id) = self.task_popups.details.as_ref()?;
        self.task_of(project, *id)
    }

    /// The rows of the open history, the latest task first.
    pub(in crate::ui) fn history_tasks(&self, cx: &App) -> Vec<&Task> {
        let project = self.task_popups.history.as_deref();
        let Some(list) = project.and_then(|project| self.tasks_of(project)) else {
            return Vec::new();
        };
        list.history(self.nav.field(Field::TaskHistory).read(cx).text())
    }

    pub(in crate::ui) fn task_popups(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        // A refresh can remove the task while its details are open.
        if self.task_popups.details.is_some() && self.detailed_task().is_none() {
            self.close_task_popup(cx);
        }
        if std::mem::take(&mut self.task_popups.focus) {
            if self.task_popups.details.is_some() {
                window.focus(&self.focus, cx);
            } else if self.task_popups.history.is_some() {
                let field = self.nav.field(Field::TaskHistory);
                window.focus(&gpui::Focusable::focus_handle(field, cx), cx);
            } else if self.terminals.shown {
                window.focus(&self.terminals.focus, cx);
            } else {
                window.focus(&self.focus, cx);
            }
        }
        let mut shown = Vec::new();
        if let Some(history) = self.task_history(cx) {
            shown.push(history);
        }
        if let Some(details) = self.task_details(cx) {
            shown.push(details);
        }
        if let Some((at, project, id)) = self.task_popups.menu.clone() {
            let open = menu_entry("task-details", tr("Abrir detalles", "Open details"), true)
                .on_click(
                    cx.listener(move |v, _, _, cx| v.open_task_details(project.clone(), id, cx)),
                );
            let panel = menu_panel("task-menu")
                .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                    v.task_popups.menu = None;
                    cx.notify();
                }))
                .child(open);
            shown.push(context_menu(at, panel).into_any_element());
        }
        shown
    }

    /// A panel over the window; a press outside it closes it.
    fn task_modal(
        &self,
        id: &'static str,
        title: String,
        body: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let close = small_button((id, 0usize), tr("Cerrar", "Close").into(), true)
            .on_click(cx.listener(|v, _, _, cx| v.close_task_popup(cx)));
        let panel = div()
            .flex()
            .flex_col()
            .gap(zpx(10.))
            .w(zpx(560.))
            .max_w_full()
            .max_h(self.nav.look.window.height * 0.8)
            .p(zpx(18.))
            .rounded(zpx(8.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::panel()))
            .text_size(zpx(12.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .gap(zpx(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(zpx(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(close),
            )
            .child(body);
        div()
            .id(id)
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(ink::scrim()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| v.close_task_popup(cx)),
            )
            .child(panel)
            .into_any_element()
    }

    fn task_details(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (project, _) = self.task_popups.details.as_ref()?;
        let task = self.detailed_task()?;
        let state = self.task_status(project, task);
        let (said, color) = task_state(state);
        let branch = task.branch.as_deref();
        let running = branch
            .filter(|_| !task.done)
            .and_then(|branch| self.branch_running(project, branch));
        let fact = |name: &'static str, value: String| {
            row()
                .gap(zpx(8.))
                .child(
                    div()
                        .flex_none()
                        .w(zpx(70.))
                        .text_color(rgb(ink::muted()))
                        .child(name),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let body = div()
            .id("task-details-body")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .gap(zpx(6.))
            .child(div().text_size(zpx(13.)).child(task.title.clone()))
            .child(fact(tr("Estado", "State"), said.into()).text_color(rgb(color)))
            .child(fact(tr("Tanda", "Batch"), task.batch.clone()))
            .child(fact(
                tr("Rama", "Branch"),
                branch.map_or_else(|| "—".into(), str::to_owned),
            ))
            .children(running.map(|running| processes(state, Some(running))));
        Some(self.task_modal(
            "task-details-modal",
            localize!("Tarea #{}", "Task #{}", task.id),
            body,
            cx,
        ))
    }

    fn task_history(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let project = self.task_popups.history.clone()?;
        let tasks = self.history_tasks(cx);
        let empty = tasks.is_empty();
        let rows = tasks.into_iter().map(|task| {
            let (said, color) = task_state(self.task_status(&project, task));
            let id = task.id;
            let project = project.clone();
            div()
                .id(("history-task", id as usize))
                .flex_none()
                .px(zpx(8.))
                .py(zpx(4.))
                .border_l_2()
                .border_color(rgb(color))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::hover())))
                .on_click(
                    cx.listener(move |v, _, _, cx| v.open_task_details(project.clone(), id, cx)),
                )
                .child(div().truncate().child(task.title.clone()))
                .child(
                    row()
                        .gap(zpx(6.))
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(format!("#{id}"))
                        .child(localize!("Tanda {}", "Batch {}", task.batch))
                        .child(div().text_color(rgb(color)).child(said)),
                )
        });
        let list = div()
            .id("task-history-rows")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .gap(zpx(2.))
            .children(rows)
            .when(empty, |el| {
                el.child(
                    div()
                        .text_color(rgb(ink::muted()))
                        .child(tr("Sin resultados", "No matches")),
                )
            });
        let body = div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap(zpx(8.))
            .child(row().flex_none().child(self.search_box(
                Field::TaskHistory,
                tr("Buscar tareas", "Search tasks"),
                cx,
            )))
            .child(list);
        Some(self.task_modal(
            "task-history-modal",
            tr("Historial de tareas", "Task history").into(),
            body,
            cx,
        ))
    }
}
