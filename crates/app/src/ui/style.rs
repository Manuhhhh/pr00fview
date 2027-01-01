//! Shared drawing primitives for the review window.
use super::settings::zpx;
use super::tr;
use crate::ui::theme::ink;
use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    sync::{Arc, PoisonError, RwLock, RwLockReadGuard},
    time::{Duration, Instant},
};

use gpui::{
    Anchor, Animation, AnimationExt as _, AnyElement, Context, Div, ElementId, FontStyle,
    FontWeight, HighlightStyle, Image, ImageFormat, PathBuilder, Pixels, Point, SharedString,
    Stateful, Window, anchored, canvas, deferred, div, ease_in_out, img, point, prelude::*,
    relative, rgb, rgba, svg,
};
use pr00fview_core::domain::{
    agent::Agent,
    highlight::LineSpans,
    icons::{Art, IconKind, IconSet, Icons},
    standing::{FunctionState, Standing},
    statement::StatementState,
};

/// Color of a theorem state. Exhaustive: a new state must pick a color.
pub fn standing_color(standing: Standing) -> u32 {
    match standing {
        Standing::Proved => ink::green(),
        Standing::HasSorry => ink::amber(),
        Standing::Failed => ink::red(),
        Standing::Stale => ink::blue(),
        Standing::Unverified => ink::slate(),
    }
}

pub fn function_state_color(state: FunctionState) -> u32 {
    match state {
        FunctionState::NoContract => ink::muted(),
        FunctionState::Contracts(standing) => standing_color(standing),
    }
}

/// Accepted statements are green; every other state is grey (told apart by glyph and label).
pub fn statement_color(state: StatementState) -> u32 {
    match state {
        StatementState::Unchanged => ink::green(),
        StatementState::NoBaseline
        | StatementState::Changed
        | StatementState::New
        | StatementState::Ambiguous => ink::muted(),
    }
}

pub fn row() -> Div {
    div().flex().items_center()
}

pub fn separator() -> Div {
    div()
        .w(zpx(1.))
        .h(zpx(16.))
        .bg(rgb(ink::line()))
        .flex_none()
}

/// Text glyph of a theorem state. Shape, not color, tells the states apart.
pub fn glyph_text(standing: Standing) -> &'static str {
    match standing {
        Standing::Proved => "✓",
        Standing::HasSorry => "!",
        Standing::Failed => "✕",
        Standing::Stale => "~",
        Standing::Unverified => "?",
    }
}

pub fn standing_label(standing: Standing) -> &'static str {
    match standing {
        Standing::Proved => tr("Probada", "Proved"),
        Standing::HasSorry => tr("Con sorry", "With sorry"),
        Standing::Failed => tr("Fallida", "Failed"),
        Standing::Stale => tr("Desactualizada", "Stale"),
        Standing::Unverified => tr("Sin verificar", "Unverified"),
    }
}

/// Glyph of a statement state; none equals a `glyph_text` one. Shape, not color.
pub fn statement_glyph(state: StatementState) -> &'static str {
    match state {
        StatementState::NoBaseline => "∅",
        StatementState::Unchanged => "=",
        StatementState::Changed => "≠",
        StatementState::New => "+",
        StatementState::Ambiguous => "≈",
    }
}

pub fn statement_label(state: StatementState) -> &'static str {
    match state {
        StatementState::NoBaseline => tr("Sin base", "No baseline"),
        StatementState::Unchanged => tr("Sin cambios", "Unchanged"),
        StatementState::Changed => tr("Cambió", "Changed"),
        StatementState::New => tr("Nuevo", "New"),
        StatementState::Ambiguous => tr("Ambiguo", "Ambiguous"),
    }
}

/// Badge next to a theorem name: what the accepted statements say, apart from its verdict.
pub fn statement_badge(state: StatementState) -> Div {
    row()
        .flex_none()
        .gap(zpx(6.))
        .text_size(zpx(12.))
        .child(
            row()
                .flex_none()
                .justify_center()
                .w(zpx(12.))
                .text_color(rgb(statement_color(state)))
                .font_weight(FontWeight::BOLD)
                .child(statement_glyph(state)),
        )
        .child(
            div()
                .text_color(rgb(statement_color(state)))
                .child(statement_label(state)),
        )
}

/// A small bordered button; the caller adds the click handler when `enabled`.
/// The text of a tooltip.
pub struct Hint(pub &'static str);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(zpx(320.))
            .px(zpx(8.))
            .py(zpx(4.))
            .bg(rgb(ink::selected()))
            .text_color(rgb(ink::white()))
            .text_size(zpx(12.))
            .rounded(zpx(4.))
            .child(self.0)
    }
}

/// The «i» beside Parallel planning, which says on hover what the switch does.
pub fn planning_info(id: &'static str) -> Stateful<Div> {
    let hint = tr(
        "Inyecta instrucciones al orquestador para que paralelice tareas con las funciones de Pr00fview. Activalo con dos o más tareas independientes, que no toquen los mismos archivos y con las decisiones ya tomadas.",
        "Injects instructions into the orchestrator so it parallelizes tasks with Pr00fview's features. Turn it on for two or more independent tasks that do not touch the same files and have their decisions already made.",
    );
    div()
        .id(id)
        .flex_none()
        .size(zpx(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(rgb(ink::muted()))
        .text_size(zpx(10.))
        .text_color(rgb(ink::muted()))
        .tooltip(move |_, cx| cx.new(|_| Hint(hint)).into())
        .child("i")
}

/// The «+» that opens something: a square large enough to read and to hit.
pub fn plus_button(id: &'static str, hint: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(zpx(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(zpx(4.))
        .text_size(zpx(20.))
        .text_color(rgb(ink::white()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::hover_strong())))
        .active(|s| s.bg(rgb(ink::active())))
        .tooltip(move |_, cx| cx.new(|_| Hint(hint)).into())
        .child("+")
}

fn modal_button(id: &'static str, label: &'static str, strong: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(zpx(13.))
        .line_height(zpx(30.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(if strong { ink::white() } else { ink::line() }))
        .when(strong, |el| el.bg(rgb(ink::selected())))
        .text_size(zpx(12.))
        .text_color(rgb(ink::white()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::active())))
        .active(|s| s.bg(rgb(ink::hover_strong())))
        .child(label)
}

/// A dialog button told apart from the others by its color. Confirm and cancel
/// buttons use [`reply_button`].
pub fn colored_button(
    id: &'static str,
    label: &'static str,
    color: u32,
    strong: bool,
) -> Stateful<Div> {
    modal_button(id, label, strong)
        .text_color(rgb(color))
        .border_color(rgb(if strong { ink::white() } else { color }))
}

/// What a button of a confirmation answers: blue goes ahead, red backs out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Accept,
    Cancel,
}

impl Reply {
    pub fn color(self) -> u32 {
        match self {
            Self::Accept => ink::blue(),
            Self::Cancel => ink::red(),
        }
    }
}

/// The button of a dialog that answers it; `strong` marks the one the keyboard is on.
pub fn reply_button(
    id: &'static str,
    label: &'static str,
    reply: Reply,
    strong: bool,
) -> Stateful<Div> {
    colored_button(id, label, reply.color(), strong)
}

/// The [`small_button`] of a confirm and cancel pair.
pub fn small_reply_button(
    id: impl Into<ElementId>,
    label: String,
    reply: Reply,
    enabled: bool,
) -> Stateful<Div> {
    small_button(id, label, enabled).when(enabled, |el| {
        el.text_color(rgb(reply.color()))
            .border_color(rgb(reply.color()))
    })
}

/// The box of a right-click menu. Its owner closes it on a press outside.
pub fn menu_panel(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .py(zpx(4.))
        .min_w(zpx(180.))
        .bg(rgb(ink::panel()))
        .border_1()
        .border_color(rgb(ink::line()))
        .rounded(zpx(6.))
        .text_size(zpx(12.))
        .occlude()
}

/// One entry of a right-click menu; a disabled one is only dimmed text.
pub fn menu_entry(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(zpx(14.))
        .py(zpx(5.))
        .text_color(rgb(if on { ink::white() } else { ink::muted() }))
        .when(on, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .active(|s| s.bg(rgb(ink::hover_strong())))
        })
        .child(label.into())
}

/// Puts a menu where the pointer was, moved as needed to stay inside the window.
pub fn context_menu(at: Point<Pixels>, panel: impl IntoElement) -> impl IntoElement {
    deferred(anchored().position(at).snap_to_window().child(panel))
}

/// A menu that drops below the title it is a sibling of, kept inside the window.
pub fn dropdown(panel: impl IntoElement) -> impl IntoElement {
    popup(Anchor::TopLeft, panel)
}

/// A panel that floats beside the control it is a sibling of, kept inside the window.
/// `corner` is the corner of the panel held to the control: the top ones drop it below, the
/// bottom ones raise it above, and the left or right one lines up that side.
pub fn popup(corner: Anchor, panel: impl IntoElement) -> Div {
    let holder = div().absolute();
    let holder = match corner {
        Anchor::TopRight => holder.top(relative(1.)).right_0(),
        Anchor::BottomLeft => holder.bottom(relative(1.)).left_0(),
        Anchor::BottomRight => holder.top_0().right_0(),
        _ => holder.top(relative(1.)).left_0(),
    };
    holder.child(deferred(
        anchored().anchor(corner).snap_to_window().child(panel),
    ))
}

/// A question over the whole window, which nothing behind it can be clicked through.
/// How long the knob of a switch takes to cross.
const FLICK: Duration = Duration::from_millis(160);

/// Where a knob was and is, how often it has moved and when it last did.
type Knob = (f32, f32, u32, Instant);

thread_local! {
    static KNOBS: RefCell<HashMap<SharedString, Knob>> = RefCell::default();
}

/// Where the knob of `id` comes from and which move is still being shown, if it has just
/// moved to `to`.
fn glided(id: &SharedString, to: f32) -> Option<(f32, u32)> {
    KNOBS.with_borrow_mut(|knobs| {
        let now = Instant::now();
        let seen = knobs.entry(id.clone()).or_insert((to, to, 0, now));
        if seen.1 != to {
            *seen = (seen.1, to, seen.2 + 1, now);
        }
        (seen.2 > 0 && now - seen.3 < FLICK * 2).then_some((seen.0, seen.2))
    })
}

/// The knob of a switch `to` pixels along its track, sliding there when it has just moved.
/// `place` puts it at a distance from the start.
pub fn knob(id: &SharedString, to: f32, place: fn(Div, Pixels) -> Div) -> AnyElement {
    let knob = div().size(zpx(14.)).rounded_full().bg(rgb(ink::white()));
    match glided(id, to).filter(|_| !crate::ui::settings::reduced_motion()) {
        Some((from, change)) => knob
            .with_animation(
                SharedString::from(format!("{id}-{change}")),
                Animation::new(FLICK).with_easing(ease_in_out),
                move |knob, done| place(knob, zpx(from + (to - from) * done)),
            )
            .into_any_element(),
        None => place(knob, zpx(to)).into_any_element(),
    }
}

/// A switch; `on` puts its knob to the right, sliding there when it has just changed.
pub fn switch(id: SharedString, on: bool) -> Stateful<Div> {
    let knob = knob(&id, if on { 14. } else { 0. }, |knob, at| knob.ml(at));
    div()
        .id(id)
        .flex_none()
        .flex()
        .w(zpx(32.))
        .h(zpx(18.))
        .p(zpx(2.))
        .rounded_full()
        .bg(rgb(if on { ink::green() } else { ink::switch_off() }))
        .cursor_pointer()
        .child(knob)
}

/// What a click or a press outside does.
pub type Press = Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App)>;

/// What closes a list when a press lands outside it.
pub type Dismiss = Box<dyn Fn(&mut gpui::Window, &mut gpui::App)>;

/// A select: the chosen name and, while `choices` are given, the list to pick from. Each
/// choice says whether it is the chosen one. `handle` is where the select is, so that a
/// press there is not taken for one outside the list.
pub fn select_box(
    id: &'static str,
    label: String,
    handle: &gpui::ScrollHandle,
    choices: Option<Vec<(String, bool, Press)>>,
    toggle: Press,
    dismiss: Dismiss,
) -> Stateful<Div> {
    let button = row()
        .id(id)
        .h(zpx(28.))
        .px(zpx(10.))
        .gap(zpx(8.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(ink::border()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::selected())))
        .active(|s| s.bg(rgb(ink::hover_strong())))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(icon(Icon::Down, ink::muted()))
        .on_click(toggle);
    let list = choices.map(|choices| dropdown(select_choices(handle, choices, dismiss)));
    select_frame(id, handle)
        .w(zpx(260.))
        .child(button)
        .children(list)
}

/// A select as a line of settings: its name at the left and what is chosen at the right, with
/// no box until the pointer is on it.
pub fn select_line(
    id: SharedString,
    name: String,
    chosen: String,
    handle: &gpui::ScrollHandle,
    choices: Option<Vec<(String, bool, Press)>>,
    toggle: Press,
    dismiss: Dismiss,
) -> Stateful<Div> {
    let button = settings_line(name)
        .id(id)
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::hover())))
        .active(|s| s.bg(rgb(ink::hover_strong())))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_right()
                .text_color(rgb(ink::white()))
                .child(chosen),
        )
        .child(sized_icon(Icon::Down, ink::muted(), 0.85))
        .on_click(toggle);
    let list =
        choices.map(|choices| popup(Anchor::TopRight, select_choices(handle, choices, dismiss)));
    select_frame("select-line", handle)
        .w_full()
        .child(button)
        .children(list)
}

/// A line of settings with its `name`; what it holds goes after.
pub fn settings_line(name: String) -> Div {
    row()
        .h(zpx(28.))
        .w_full()
        .px(zpx(6.))
        .gap(zpx(8.))
        .rounded(zpx(4.))
        .text_size(zpx(12.))
        .child(
            div()
                .flex_none()
                .max_w(relative(0.6))
                .truncate()
                .text_color(rgb(ink::muted()))
                .child(name),
        )
}

fn select_frame(id: &'static str, handle: &gpui::ScrollHandle) -> Stateful<Div> {
    div().id((id, 1usize)).relative().track_scroll(handle)
}

fn select_choices(
    handle: &gpui::ScrollHandle,
    choices: Vec<(String, bool, Press)>,
    dismiss: Dismiss,
) -> Stateful<Div> {
    let at = handle.clone();
    let mut panel = menu_panel("select-choices")
        .max_h(zpx(300.))
        .overflow_y_scroll()
        .on_mouse_down_out(move |e: &gpui::MouseDownEvent, window, cx| {
            // The select opens and closes by itself.
            if !at.bounds().contains(&e.position) {
                dismiss(window, cx);
            }
        });
    for (i, (name, chosen, pick)) in choices.into_iter().enumerate() {
        let mark = if chosen { "✓ " } else { "" };
        panel = panel.child(
            div()
                .id(("select-choice", i))
                .flex_none()
                .px(zpx(14.))
                .py(zpx(5.))
                .text_color(rgb(ink::white()))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .active(|s| s.bg(rgb(ink::hover_strong())))
                .child(format!("{mark}{name}"))
                .on_click(pick),
        );
    }
    panel
}

pub fn modal_box(
    id: &'static str,
    title: &'static str,
    body: String,
    buttons: impl IntoIterator<Item = Stateful<Div>>,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(ink::scrim()))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(zpx(14.))
                .w(zpx(440.))
                .max_w_full()
                .p(zpx(22.))
                .rounded(zpx(8.))
                .border_1()
                .border_color(rgb(ink::line()))
                .bg(rgb(ink::panel()))
                .child(
                    div()
                        .text_size(zpx(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ink::white()))
                        .child(title),
                )
                .child(div().text_color(rgb(ink::text())).child(body))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(zpx(10.))
                        .children(buttons),
                ),
        )
}

/// A small button told apart by its drawing; an empty label leaves the drawing alone.
pub fn tool_button(
    id: impl Into<ElementId>,
    drawing: Icon,
    label: &str,
    color: u32,
    enabled: bool,
) -> Stateful<Div> {
    let color = if enabled { color } else { ink::disabled() };
    tool_frame(id, drawing, label, color).when(enabled, |el| {
        el.cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .active(|s| s.bg(rgb(ink::hover_strong())))
    })
}

/// A `tool_button` that says itself how it answers the pointer: GPUI takes one hover style.
pub fn tool_frame(
    id: impl Into<ElementId>,
    drawing: Icon,
    label: &str,
    color: u32,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(zpx(5.))
        .h(zpx(22.))
        .px(zpx(6.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(ink::line()))
        .text_size(zpx(11.))
        .text_color(rgb(color))
        .child(icon(drawing, color))
        .when(!label.is_empty(), |el| el.child(label.to_string()))
}

/// A button that is only its icon; `hint` says what it does.
pub fn icon_button(
    id: impl Into<ElementId>,
    mark: Icon,
    color: u32,
    hint: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(zpx(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(zpx(4.))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::hover_strong())))
        .active(|s| s.bg(rgb(ink::active())))
        .tooltip(move |_, cx| cx.new(|_| Hint(hint)).into())
        .child(icon(mark, color))
}

pub fn small_button(id: impl Into<ElementId>, label: String, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(zpx(8.))
        .line_height(zpx(20.))
        .rounded(zpx(4.))
        .border_1()
        .border_color(rgb(ink::line()))
        .text_size(zpx(11.))
        .text_color(rgb(if enabled {
            ink::white()
        } else {
            ink::disabled()
        }))
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .active(|s| s.bg(rgb(ink::hover_strong())))
        })
        .child(label)
}

pub fn function_label(state: FunctionState) -> &'static str {
    match state {
        FunctionState::NoContract => tr("Sin contrato", "No contract"),
        FunctionState::Contracts(standing) => standing_label(standing),
    }
}

pub fn standing_marker(standing: Standing) -> Div {
    row()
        .flex_none()
        .justify_center()
        .w(zpx(12.))
        .text_color(rgb(standing_color(standing)))
        .font_weight(FontWeight::BOLD)
        .child(glyph_text(standing))
}

/// Margin and list marker: a hollow ring when nothing is linked, a glyph otherwise.
pub fn marker(state: FunctionState) -> Div {
    match state {
        FunctionState::NoContract => row().flex_none().justify_center().w(zpx(12.)).child(
            div()
                .flex_none()
                .size(zpx(8.))
                .rounded_full()
                .border_1()
                .border_color(rgb(ink::muted())),
        ),
        FunctionState::Contracts(standing) => standing_marker(standing),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Settings,
    Logo,
    Theorem,
    Projects,
    Files,
    File,
    Folder,
    Closed,
    Search,
    Git,
    Close,
    Pin,
    Previous,
    Next,
    Up,
    Down,
    Left,
    Right,
    Refresh,
    Split,
    Unified,
    History,
    Plus,
    Minus,
    Extensions,
    Play,
    Pause,
    Expand,
    Bug,
    Flask,
    Install,
    Check,
    Terminal,
    Dock,
    Eye,
    EyeOff,
    Lock,
    Table,
    Database,
    Server,
    Key,
    Edit,
    Trash,
    Power,
    AgentCodex,
    AgentClaudeCode,
    AgentOpenCode,
    AgentAntigravity,
    AgentPi,
}

pub fn agent_icon(agent: Agent) -> Icon {
    match agent {
        Agent::Codex => Icon::AgentCodex,
        Agent::ClaudeCode => Icon::AgentClaudeCode,
        Agent::OpenCode => Icon::AgentOpenCode,
        Agent::Antigravity => Icon::AgentAntigravity,
        Agent::Pi => Icon::AgentPi,
    }
}

pub fn icon(icon: Icon, color: u32) -> impl IntoElement {
    sized_icon(icon, color, 1.)
}

/// `scale` times the usual 16 px.
pub fn sized_icon(icon: Icon, color: u32, scale: f32) -> AnyElement {
    if let Some(mark) = vendor_mark(icon) {
        // A mark fills its square: smaller than the 16 px grid, to weigh as the strokes do.
        return svg()
            .data(mark)
            .size(zpx(14. * scale))
            .flex_none()
            .text_color(rgb(color))
            .into_any_element();
    }
    // Each stroke uses a 16 px grid. The logo pairs two facing pages.
    let lines: &'static [&'static [(i8, i8)]] = match icon {
        Icon::Settings => &[
            &[
                (6, 1),
                (10, 1),
                (10, 3),
                (12, 4),
                (14, 3),
                (16, 6),
                (14, 8),
                (16, 10),
                (14, 13),
                (12, 12),
                (10, 13),
                (10, 15),
                (6, 15),
                (6, 13),
                (4, 12),
                (2, 13),
                (0, 10),
                (2, 8),
                (0, 6),
                (2, 3),
                (4, 4),
                (6, 3),
                (6, 1),
            ],
            &[
                (6, 7),
                (7, 6),
                (9, 6),
                (10, 7),
                (10, 9),
                (9, 10),
                (7, 10),
                (6, 9),
                (6, 7),
            ],
        ],
        Icon::Extensions => &[
            &[(1, 4), (7, 4), (7, 15), (1, 15), (1, 4)],
            &[(1, 9), (13, 9), (13, 15), (7, 15)],
            &[(12, 0), (16, 4), (12, 8), (8, 4), (12, 0)],
        ],
        Icon::Pin => &[
            &[(5, 2), (11, 2)],
            &[(6, 2), (6, 7), (4, 10), (12, 10), (10, 7), (10, 2)],
            &[(8, 10), (8, 15)],
        ],
        Icon::Up => &[&[(3, 10), (8, 5), (13, 10)]],
        Icon::Down => &[&[(3, 6), (8, 11), (13, 6)]],
        Icon::Left => &[&[(10, 4), (6, 8), (10, 12)]],
        Icon::Right => &[&[(6, 4), (10, 8), (6, 12)]],
        Icon::Logo => &[
            &[(1, 2), (6, 2), (6, 14), (1, 14), (1, 2)],
            &[(10, 2), (15, 2), (15, 10), (10, 10), (10, 2)],
        ],
        Icon::Theorem => &[&[(3, 1), (3, 15)], &[(3, 8), (14, 8)]],
        Icon::Projects => &[
            &[(8, 1), (15, 5), (8, 9), (1, 5), (8, 1)],
            &[(1, 8), (8, 12), (15, 8)],
            &[(1, 11), (8, 15), (15, 11)],
        ],
        Icon::Files => &[
            &[(6, 5), (14, 5), (14, 15), (6, 15), (6, 5)],
            &[(3, 11), (2, 11), (2, 1), (10, 1), (10, 3)],
        ],
        Icon::File => &[
            &[(3, 1), (9, 1), (13, 5), (13, 15), (3, 15), (3, 1)],
            &[(9, 1), (9, 5), (13, 5)],
        ],
        Icon::Folder => &[&[(1, 3), (6, 3), (8, 5), (15, 5), (15, 14), (1, 14), (1, 3)]],
        Icon::Closed => &[&[(6, 4), (10, 8), (6, 12)]],
        Icon::Search => &[
            &[
                (6, 1),
                (9, 2),
                (11, 5),
                (11, 8),
                (9, 10),
                (6, 11),
                (3, 10),
                (1, 7),
                (1, 5),
                (3, 2),
                (6, 1),
            ],
            &[(10, 10), (15, 15)],
        ],
        Icon::Git => &[
            &[(2, 1), (5, 1), (5, 4), (2, 4), (2, 1)],
            &[(2, 12), (5, 12), (5, 15), (2, 15), (2, 12)],
            &[(11, 2), (14, 2), (14, 5), (11, 5), (11, 2)],
            &[(4, 4), (4, 12)],
            &[(4, 11), (6, 9), (10, 9), (12, 7), (12, 5)],
        ],
        Icon::Close => &[&[(3, 3), (13, 13)], &[(13, 3), (3, 13)]],
        Icon::Previous => &[&[(4, 10), (8, 6), (12, 10)]],
        Icon::Next => &[&[(4, 6), (8, 10), (12, 6)]],
        Icon::Split => &[
            &[(1, 2), (15, 2), (15, 14), (1, 14), (1, 2)],
            &[(8, 2), (8, 14)],
        ],
        Icon::Unified => &[
            &[(1, 2), (15, 2), (15, 14), (1, 14), (1, 2)],
            &[(4, 6), (12, 6)],
            &[(4, 10), (12, 10)],
        ],
        Icon::History => &[
            &[
                (6, 2),
                (10, 2),
                (13, 4),
                (15, 8),
                (13, 12),
                (10, 14),
                (6, 14),
                (3, 12),
                (1, 8),
                (3, 4),
                (6, 2),
            ],
            &[(8, 5), (8, 8), (11, 10)],
        ],
        Icon::Plus => &[&[(8, 3), (8, 13)], &[(3, 8), (13, 8)]],
        Icon::Minus => &[&[(3, 8), (13, 8)]],
        Icon::Play => &[&[(5, 3), (13, 8), (5, 13), (5, 3)]],
        Icon::Pause => &[&[(5, 3), (5, 13)], &[(11, 3), (11, 13)]],
        Icon::Expand => &[
            &[(2, 6), (2, 2), (6, 2)],
            &[(10, 2), (14, 2), (14, 6)],
            &[(14, 10), (14, 14), (10, 14)],
            &[(6, 14), (2, 14), (2, 10)],
        ],
        Icon::Bug => &[
            &[(5, 6), (11, 6), (11, 12), (8, 14), (5, 12), (5, 6)],
            &[(6, 6), (6, 4), (8, 2), (10, 4), (10, 6)],
            &[(2, 5), (5, 8)],
            &[(14, 5), (11, 8)],
            &[(2, 10), (5, 10)],
            &[(11, 10), (14, 10)],
            &[(2, 14), (5, 12)],
            &[(14, 14), (11, 12)],
        ],
        Icon::Flask => &[
            &[(5, 2), (11, 2)],
            &[(6, 2), (6, 7), (3, 13), (13, 13), (10, 7), (10, 2)],
            &[(5, 10), (11, 10)],
        ],
        Icon::Install => &[
            &[(8, 2), (8, 10)],
            &[(5, 7), (8, 10), (11, 7)],
            &[(2, 10), (2, 14), (14, 14), (14, 10)],
        ],
        Icon::Check => &[&[(3, 9), (6, 12), (13, 4)]],
        Icon::Lock => &[
            &[(3, 7), (13, 7), (13, 15), (3, 15), (3, 7)],
            &[(5, 7), (5, 3), (7, 1), (9, 1), (11, 3), (11, 7)],
            &[(8, 10), (8, 12)],
        ],
        Icon::EyeOff => &[
            &[
                (1, 8),
                (4, 4),
                (8, 3),
                (12, 4),
                (15, 8),
                (12, 12),
                (8, 13),
                (4, 12),
                (1, 8),
            ],
            &[(2, 14), (14, 2)],
        ],
        Icon::Eye => &[
            &[
                (1, 8),
                (4, 5),
                (8, 3),
                (12, 5),
                (15, 8),
                (12, 11),
                (8, 13),
                (4, 11),
                (1, 8),
            ],
            &[(8, 6), (10, 8), (8, 10), (6, 8), (8, 6)],
        ],
        Icon::Dock => &[
            &[(2, 3), (14, 3), (14, 13), (2, 13), (2, 3)],
            &[(2, 9), (14, 9)],
            &[(4, 11), (12, 11)],
        ],
        Icon::Table => &[
            &[(2, 3), (14, 3), (14, 13), (2, 13), (2, 3)],
            &[(2, 6), (14, 6)],
            &[(7, 6), (7, 13)],
            &[(2, 10), (14, 10)],
        ],
        Icon::Database => &[
            &[
                (3, 4),
                (5, 2),
                (8, 2),
                (11, 2),
                (13, 4),
                (11, 6),
                (8, 6),
                (5, 6),
                (3, 4),
            ],
            &[(3, 4), (3, 12), (5, 14), (11, 14), (13, 12), (13, 4)],
            &[(3, 8), (5, 10), (11, 10), (13, 8)],
        ],
        Icon::Server => &[
            &[(2, 2), (14, 2), (14, 7), (2, 7), (2, 2)],
            &[(2, 9), (14, 9), (14, 14), (2, 14), (2, 9)],
            &[(4, 4), (5, 5)],
            &[(4, 11), (5, 12)],
        ],
        Icon::Key => &[
            &[(5, 5), (8, 8), (5, 11), (2, 8), (5, 5)],
            &[(8, 8), (14, 8), (14, 11)],
            &[(11, 8), (11, 10)],
        ],
        Icon::Edit => &[
            &[(3, 13), (4, 9), (11, 2), (14, 5), (7, 12), (3, 13)],
            &[(9, 4), (12, 7)],
        ],
        Icon::Trash => &[
            &[(2, 4), (14, 4)],
            &[(6, 4), (6, 2), (10, 2), (10, 4)],
            &[(4, 4), (5, 14), (11, 14), (12, 4)],
            &[(7, 7), (7, 11)],
            &[(9, 7), (9, 11)],
        ],
        Icon::Power => &[
            &[(8, 1), (8, 7)],
            &[
                (5, 3),
                (3, 5),
                (2, 8),
                (3, 11),
                (5, 13),
                (8, 14),
                (11, 13),
                (13, 11),
                (14, 8),
                (13, 5),
                (11, 3),
            ],
        ],
        Icon::AgentCodex
        | Icon::AgentClaudeCode
        | Icon::AgentOpenCode
        | Icon::AgentAntigravity
        | Icon::AgentPi => &[],
        Icon::Terminal => &[
            &[(2, 3), (14, 3), (14, 13), (2, 13), (2, 3)],
            &[(4, 6), (6, 8), (4, 10)],
            &[(8, 10), (11, 10)],
        ],
        Icon::Refresh => &[
            &[
                (13, 6),
                (11, 3),
                (8, 2),
                (5, 3),
                (3, 5),
                (2, 8),
                (3, 11),
                (5, 13),
                (8, 14),
                (11, 13),
                (13, 11),
            ],
            &[(13, 2), (13, 6), (9, 6)],
        ],
    };
    let filled = matches!(icon, Icon::Logo);
    strokes(lines, filled, color, scale).into_any_element()
}

/// The vendor's own mark that `icon` stands for, as the SVG in `assets/agents`.
fn vendor_mark(icon: Icon) -> Option<&'static [u8]> {
    macro_rules! mark {
        ($file:literal) => {
            include_bytes!(concat!("../../../../assets/agents/", $file, ".svg"))
        };
    }
    match icon {
        Icon::AgentCodex => Some(mark!("codex")),
        Icon::AgentClaudeCode => Some(mark!("claude-code")),
        Icon::AgentOpenCode => Some(mark!("opencode")),
        Icon::AgentAntigravity => Some(mark!("antigravity")),
        Icon::AgentPi => Some(mark!("pi")),
        _ => None,
    }
}

/// The icon an extension draws for its panel.
pub fn drawing(lines: pr00fview_core::domain::surface::Strokes, color: u32) -> impl IntoElement {
    strokes(lines, false, color, 1.)
}

fn strokes<L: AsRef<[(i8, i8)]> + 'static>(
    lines: impl AsRef<[L]> + 'static,
    filled: bool,
    color: u32,
    scale: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = if filled {
                PathBuilder::fill()
            } else {
                PathBuilder::stroke(zpx(1.5))
            };
            let at = |(x, y): (i8, i8)| {
                bounds.origin + point(zpx(f32::from(x) * scale), zpx(f32::from(y) * scale))
            };
            for line in lines.as_ref() {
                let line = line.as_ref();
                path.move_to(at(line[0]));
                for &p in &line[1..] {
                    path.line_to(at(p));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size(zpx(16. * scale))
    .flex_none()
}

/// What an icon declaration turns into once, ready to draw.
#[derive(Clone)]
enum Mark {
    Image(Arc<Image>),
    Label(SharedString, u32, u32),
}

struct Shown {
    files: Icons<Mark>,
    folders: Icons<Mark>,
    logo: Option<Mark>,
    logos: HashMap<String, Mark>,
    logo_of: Option<String>,
}

/// Icons of the installed extensions and of each built-in one, set before the window opens
/// and again when the installed ones change. None is written here: without a declaration a
/// file or folder gets the plain glyph.
static ICONS: RwLock<Option<Registry>> = RwLock::new(None);

fn icons() -> RwLockReadGuard<'static, Option<Registry>> {
    ICONS.read().unwrap_or_else(PoisonError::into_inner)
}

struct Registry {
    installed: Shown,
    built_in: Vec<(&'static str, Shown)>,
}

impl Registry {
    fn logo(&self, id: &str) -> Option<&Mark> {
        let set = |id: &str| self.built_in.iter().find(|(owner, _)| *owner == id);
        // A language's stack and server go by the name of the language.
        let name = id.strip_prefix("stack-").unwrap_or(id);
        let name = name.strip_suffix("-lsp").unwrap_or(name);
        // An installed one never takes the place of a built-in one.
        match set(name) {
            Some((_, found)) => match &found.logo {
                Some(logo) => Some(logo),
                None => set(found.logo_of.as_deref()?)?.1.logo.as_ref(),
            },
            None => self.installed.logos.get(id),
        }
    }
}

fn mark(art: &Art) -> Mark {
    match art {
        Art::Image(image) => {
            let format = match image.kind {
                IconKind::Svg => ImageFormat::Svg,
                IconKind::Png => ImageFormat::Png,
            };
            Mark::Image(Arc::new(Image::from_bytes(format, image.bytes.clone())))
        }
        Art::Label {
            text,
            background,
            color,
        } => Mark::Label(text.clone().into(), *background, *color),
    }
}

fn shown(set: IconSet) -> Shown {
    Shown {
        files: set.files.map(|art| mark(&art)),
        folders: set.folders.map(|art| mark(&art)),
        logo: set.logo.map(|art| mark(&art)),
        logos: set
            .logos
            .iter()
            .map(|(id, art)| (id.clone(), mark(art)))
            .collect(),
        logo_of: set.logo_of,
    }
}

pub fn set_file_icons(installed: IconSet, built_in: Vec<(&'static str, IconSet)>) {
    let built_in = built_in.into_iter().map(|(id, set)| (id, shown(set)));
    let registry = Registry {
        installed: shown(installed),
        built_in: built_in.collect(),
    };
    *ICONS.write().unwrap_or_else(PoisonError::into_inner) = Some(registry);
}

/// Replaces the icons of the installed extensions; the built-in ones stay.
pub(super) fn set_installed_icons(installed: IconSet) {
    let installed = shown(installed);
    if let Some(registry) = &mut *ICONS.write().unwrap_or_else(PoisonError::into_inner) {
        registry.installed = installed;
    }
}

/// The first declaration among the installed extensions, then the built-in ones that are on.
fn declared(find: impl Fn(&Shown) -> Option<&Mark>) -> Option<Mark> {
    let icons = icons();
    let icons = icons.as_ref()?;
    let found = find(&icons.installed).or_else(|| {
        icons
            .built_in
            .iter()
            .filter(|(id, _)| super::settings::coloring_on(id) != Some(false))
            .find_map(|(_, set)| find(set))
    });
    found.cloned()
}

/// `mark` in a square of `size`, or `fallback` where its image cannot be drawn.
fn drawn(mark: &Mark, size: f32, fallback: impl Fn() -> AnyElement + 'static) -> Div {
    let square = row().size(zpx(size)).flex_none().justify_center();
    match mark {
        Mark::Image(image) => {
            square.child(img(image.clone()).size(zpx(size)).with_fallback(fallback))
        }
        Mark::Label(text, background, color) => {
            // Three letters are about twice as wide as they are high, and stay in the square.
            let text_size = match (size > 16., text.chars().count()) {
                (true, _) if size > 32. => size * 0.35,
                (true, _) => 12.,
                (false, 1) => 12.,
                (false, 2) => 10.,
                (false, _) => 7.5,
            };
            square
                .rounded(zpx(size / 8.))
                .bg(rgb(*background))
                .text_color(rgb(*color))
                .font_weight(FontWeight::BOLD)
                .text_size(zpx(text_size))
                .line_height(zpx(size))
                .child(text.clone())
        }
    }
}

fn plain(glyph: Icon) -> Div {
    row()
        .size(zpx(16.))
        .flex_none()
        .justify_center()
        .child(icon(glyph, ink::muted()))
}

pub fn folder_icon(path: &std::path::Path) -> Div {
    let name = path.file_name().and_then(|name| name.to_str());
    match name.and_then(|name| declared(|set| set.folders.named(name))) {
        Some(mark) => drawn(&mark, 16., || plain(Icon::Folder).into_any_element()),
        None => plain(Icon::Folder),
    }
}

/// The same mark in the tree, quick open, results and file headings.
pub fn file_icon(path: &std::path::Path) -> Div {
    match declared(|set| set.files.find(path)) {
        Some(mark) => drawn(&mark, 16., || plain(Icon::File).into_any_element()),
        None => plain(Icon::File),
    }
}

/// A logo that is not of an installed extension, ready to draw.
pub struct Logo(Mark);

impl Logo {
    pub fn new(art: &Art) -> Self {
        Self(mark(art))
    }
}

/// `logo` in a square of `size`, or the drawing of the extensions.
pub fn logo_square(logo: Option<&Logo>, size: f32) -> Div {
    let glyph = move || sized_icon(Icon::Extensions, ink::text(), size / 16.);
    match logo {
        Some(Logo(mark)) => drawn(mark, size, move || glyph().into_any_element()),
        None => row()
            .size(zpx(size))
            .flex_none()
            .justify_center()
            .child(glyph()),
    }
}

/// The logo of an extension, at the size of the list's icons. It shows whether the
/// extension is on or off. See `extensions/native/NOTICE.md`.
pub fn brand_mark(id: &str) -> Option<Div> {
    let icons = icons();
    let logo = icons.as_ref()?.logo(id)?;
    let size = match logo {
        Mark::Image(_) => 32.,
        Mark::Label(..) => 28.,
    };
    let fallback = || sized_icon(Icon::Extensions, ink::text(), 2.).into_any_element();
    Some(
        row()
            .size(zpx(32.))
            .justify_center()
            .child(drawn(logo, size, fallback)),
    )
}

/// GPUI highlights for one line. Only color, bold and italic are used.
pub type Highlights = Vec<(Range<usize>, HighlightStyle)>;

pub fn variable_highlights(
    spans: &[(Range<usize>, usize)],
    fragment: &Range<usize>,
) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
    let start = spans.partition_point(|(r, _)| r.start < fragment.start);
    let end = spans.partition_point(|(r, _)| r.end <= fragment.end);
    let offset = fragment.start;
    spans[start..end].iter().map(move |(range, id)| {
        (
            range.start - offset..range.end - offset,
            HighlightStyle {
                color: Some(rgb(ink::variables()[id % ink::variables().len()]).into()),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            },
        )
    })
}

pub fn line_highlights(spans: &LineSpans) -> Highlights {
    spans
        .iter()
        .map(|s| {
            let style = HighlightStyle {
                color: s.color.map(|c| rgb(c).into()),
                font_weight: s.bold.then_some(FontWeight::BOLD),
                font_style: s.italic.then_some(FontStyle::Italic),
                ..Default::default()
            };
            (s.start..s.end, style)
        })
        .collect()
}

/// GPUI highlights for a multi-line `text`, with offsets into the whole text.
pub fn text_highlights(text: &str, lines: &[LineSpans]) -> Highlights {
    let mut at = 0;
    let mut out = Vec::new();
    for (piece, spans) in text.split_inclusive('\n').zip(lines) {
        out.extend(
            line_highlights(spans)
                .into_iter()
                .map(|(r, style)| (r.start + at..r.end + at, style)),
        );
        at += piece.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::domain::highlight::Span;

    #[test]
    fn accept_is_blue_and_cancel_is_red() {
        for (reply, color) in [(Reply::Accept, ink::blue()), (Reply::Cancel, ink::red())] {
            let color = Some(gpui::Hsla::from(rgb(color)));
            for strong in [false, true] {
                let mut button = reply_button("reply", "Reply", reply, strong);
                assert_eq!(button.style().text.color, color);
            }
            let mut small = small_reply_button("reply", "Reply".into(), reply, true);
            assert_eq!(small.style().text.color, color);
            assert_eq!(small.style().border_color, color);
            let mut off = small_reply_button("reply", "Reply".into(), reply, false);
            let disabled = Some(gpui::Hsla::from(rgb(ink::disabled())));
            assert_eq!(off.style().text.color, disabled);
        }
    }

    #[test]
    fn each_agent_is_drawn_with_a_mark_of_its_own_and_a_shell_is_not() {
        let renderer = gpui::SvgRenderer::new(Arc::new(()));
        let mut seen = Vec::new();
        for icon in [
            Icon::AgentCodex,
            Icon::AgentClaudeCode,
            Icon::AgentOpenCode,
            Icon::AgentAntigravity,
            Icon::AgentPi,
        ] {
            let mark = vendor_mark(icon).unwrap_or_else(|| panic!("{icon:?} has no mark"));
            assert!(renderer.parse_svg(mark).is_ok(), "{icon:?}");
            assert!(!seen.contains(&mark), "{icon:?}");
            seen.push(mark);
        }
        assert!(vendor_mark(Icon::Terminal).is_none());
    }

    fn span(start: usize, end: usize, color: Option<u32>, bold: bool, italic: bool) -> Span {
        Span {
            start,
            end,
            color,
            bold,
            italic,
        }
    }

    #[test]
    fn spans_become_color_bold_and_italic_only() {
        let got = line_highlights(&vec![
            span(0, 2, Some(0xff0000), true, false),
            span(3, 5, None, false, true),
        ]);
        assert_eq!(got[0].0, 0..2);
        assert_eq!(got[0].1.color, Some(rgb(0xff0000).into()));
        assert_eq!(got[0].1.font_weight, Some(FontWeight::BOLD));
        assert_eq!(got[0].1.font_style, None);
        assert_eq!(got[0].1.background_color, None);
        assert_eq!(got[1].0, 3..5);
        assert_eq!(got[1].1.color, None);
        assert_eq!(got[1].1.font_weight, None);
        assert_eq!(got[1].1.font_style, Some(FontStyle::Italic));
    }

    #[test]
    fn multi_line_offsets_count_the_terminators() {
        let text = "ab\r\ncd\n\nef";
        let lines = vec![
            vec![span(0, 2, Some(1), false, false)],
            vec![span(1, 2, Some(2), false, false)],
            vec![],
            vec![span(0, 1, Some(3), false, false)],
        ];
        let ranges: Vec<_> = text_highlights(text, &lines)
            .into_iter()
            .map(|h| h.0)
            .collect();
        assert_eq!(ranges, vec![0..2, 5..6, 8..9]);
        assert_eq!(&text[5..6], "d");
        assert_eq!(&text[8..9], "e");
    }

    #[test]
    fn no_spans_means_no_highlights() {
        assert!(line_highlights(&Vec::new()).is_empty());
        assert!(text_highlights("a\nb", &[]).is_empty());
    }

    const STATES: [StatementState; 5] = [
        StatementState::NoBaseline,
        StatementState::Unchanged,
        StatementState::Changed,
        StatementState::New,
        StatementState::Ambiguous,
    ];

    #[test]
    fn statement_badges_have_the_agreed_labels() {
        let labels: Vec<_> = STATES.iter().map(|s| statement_label(*s)).collect();
        assert_eq!(
            labels,
            ["Sin base", "Sin cambios", "Cambió", "Nuevo", "Ambiguo"]
        );
    }

    #[test]
    fn statement_glyphs_are_distinct_from_each_other_and_from_standing_glyphs() {
        let mut glyphs: Vec<_> = STATES.iter().map(|s| statement_glyph(*s)).collect();
        glyphs.extend(
            [
                Standing::Proved,
                Standing::HasSorry,
                Standing::Failed,
                Standing::Stale,
                Standing::Unverified,
            ]
            .map(glyph_text),
        );
        let mut unique = glyphs.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), glyphs.len(), "{glyphs:?}");
        assert!(glyphs.iter().all(|g| !g.is_empty()));
    }

    const STANDINGS: [Standing; 5] = [
        Standing::Proved,
        Standing::HasSorry,
        Standing::Failed,
        Standing::Stale,
        Standing::Unverified,
    ];

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let c = ((color >> shift) & 0xff) as f64 / 255.;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn variable_colors_are_distinct_and_readable_on_the_theorem_background() {
        for (i, color) in ink::variables().iter().enumerate() {
            assert!(!ink::variables()[..i].contains(color));
            assert!(contrast(*color, 0x0d0d0d) >= 4.5);
        }
    }

    #[test]
    fn every_state_color_is_readable_on_page_and_panel() {
        let mut colors: Vec<u32> = STANDINGS.map(standing_color).to_vec();
        colors.push(function_state_color(FunctionState::NoContract));
        colors.extend(STATES.map(statement_color));
        for color in colors {
            for background in [ink::page(), ink::panel()] {
                let ratio = contrast(color, background);
                assert!(ratio >= 4.5, "{color:06x} on {background:06x}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn standing_colors_follow_the_agreed_palette() {
        assert_eq!(standing_color(Standing::Proved), ink::green());
        assert_eq!(standing_color(Standing::HasSorry), ink::amber());
        assert_eq!(standing_color(Standing::Failed), ink::red());
        assert_eq!(standing_color(Standing::Stale), ink::blue());
        assert_eq!(standing_color(Standing::Unverified), ink::slate());
        assert_eq!(
            function_state_color(FunctionState::NoContract),
            ink::muted()
        );
        for s in STANDINGS {
            assert_eq!(
                function_state_color(FunctionState::Contracts(s)),
                standing_color(s)
            );
        }
        let mut distinct: Vec<_> = STANDINGS.map(standing_color).to_vec();
        distinct.push(ink::muted());
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 6);
    }

    #[test]
    fn only_accepted_statements_are_green_and_the_rest_are_grey() {
        assert_eq!(statement_color(StatementState::Unchanged), ink::green());
        assert_eq!(
            statement_color(StatementState::Unchanged),
            standing_color(Standing::Proved)
        );
        for s in [
            StatementState::NoBaseline,
            StatementState::Changed,
            StatementState::New,
            StatementState::Ambiguous,
        ] {
            assert_eq!(statement_color(s), ink::muted(), "{s:?}");
        }
    }

    #[test]
    fn every_state_keeps_its_glyph_and_label() {
        let glyphs: Vec<_> = STANDINGS.map(glyph_text).to_vec();
        assert_eq!(glyphs, ["✓", "!", "✕", "~", "?"]);
        let labels: Vec<_> = STANDINGS.map(standing_label).to_vec();
        assert_eq!(
            labels,
            [
                "Probada",
                "Con sorry",
                "Fallida",
                "Desactualizada",
                "Sin verificar"
            ]
        );
        let glyphs: Vec<_> = STATES.map(statement_glyph).to_vec();
        assert_eq!(glyphs, ["∅", "=", "≠", "+", "≈"]);
    }

    #[test]
    fn an_installed_extension_has_its_logo_and_never_that_of_a_built_in_one() {
        let label = |text: &str| {
            Some(Arc::new(Art::Label {
                text: text.into(),
                background: 0,
                color: 0,
            }))
        };
        let built_in = |logo, logo_of: Option<&str>| {
            shown(IconSet {
                logo,
                logo_of: logo_of.map(String::from),
                ..IconSet::default()
            })
        };
        let logos = ["rust", "csharp", "csharp-lsp"];
        let registry = Registry {
            installed: shown(IconSet {
                logos: logos
                    .map(|id| (id.to_owned(), label(id).unwrap()))
                    .into_iter()
                    .collect(),
                ..IconSet::default()
            }),
            built_in: vec![
                ("rust", built_in(label("Rs"), None)),
                ("cargo", built_in(None, Some("rust"))),
            ],
        };
        for (id, expected) in [
            ("rust", Some("Rs")),
            ("stack-rust", Some("Rs")),
            ("rust-lsp", Some("Rs")),
            ("cargo", Some("Rs")),
            ("csharp", Some("csharp")),
            ("csharp-lsp", Some("csharp-lsp")),
            ("none", None),
        ] {
            let found = registry.logo(id).map(|mark| match mark {
                Mark::Label(text, ..) => text.to_string(),
                Mark::Image(_) => panic!("{id}: an image"),
            });
            assert_eq!(found.as_deref(), expected, "{id}");
        }
    }
}
