//! The three lists of the side panel (disabled, project, global), moving an extension
//! between them by dragging or clicking, and the switch of its card.
use std::time::Instant;

use gpui::{
    Context, Div, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render,
    SharedString, Stateful, Window, div, prelude::*, rgb,
};
use pr00fview_core::domain::{
    activation::{Scope, data_id},
    panel::Mode,
};

use super::{DOTENV, FLINT, Kind, Listed, MARKDOWN, NATIVE_CONTRACTS};
use crate::language::tr;
use crate::ui::{ReviewView, glide::next_frame, settings::zpx, style::*, theme::ink};

/// In the order shown: what is off goes last.
const SCOPES: [Scope; 3] = [Scope::Global, Scope::Project, Scope::Off];

fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::Off => tr("Desactivadas", "Disabled"),
        Scope::Project => tr("Proyecto", "Project"),
        Scope::Global => tr("Global", "Global"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Move(Scope),
    Hide,
    Configure,
}

pub(super) struct ScopeMenu {
    id: String,
    at: Point<Pixels>,
    focused: Option<Choice>,
}

impl super::Extensions {
    pub(in crate::ui) fn scope_menu_open(&self) -> bool {
        self.menu.is_some()
    }
}

/// A switch of scope held down: the extension it moves and where the knob has snapped to.
#[derive(Clone)]
pub(super) struct Sliding {
    id: String,
    ids: Vec<String>,
    at: Scope,
    /// Where the pointer went down and the stop it pressed.
    from: (Pixels, usize),
}

/// The stop `moved` stops away from `from`. Without a project its stop is passed over.
fn stop_after(from: usize, moved: f32, project: bool) -> Scope {
    let to = (from as f32 + moved).clamp(0., 2.);
    match SCOPES[to.round() as usize] {
        Scope::Project if !project => SCOPES[if to < 1. { 0 } else { 2 }],
        scope => scope,
    }
}

/// The height of each of the three stops of a switch.
const STOP: f32 = 18.;

/// How tall a list stays while another one is expanded: its title and an entry in sight,
/// so extensions can still be dragged out of it and into it.
const REDUCED: f32 = 108.;

#[cfg(all(test, target_os = "linux"))]
impl super::Extensions {
    pub(in crate::ui) fn expanded(&self) -> Option<Scope> {
        self.expanded
    }
}

/// The most room the dragged chip takes, and how tall it is.
const CHIP: (f32, f32) = (220., 40.);

/// An extension on its way to another list.
#[derive(Clone)]
struct Dragged {
    id: String,
    ids: Vec<String>,
    name: SharedString,
    /// Where in the entry it was taken hold of.
    at: Point<Pixels>,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mark = match brand_mark(&self.id) {
            Some(mark) => mark.into_any_element(),
            None => icon(Icon::Extensions, ink::text()).into_any_element(),
        };
        let chip = row()
            .max_w(zpx(CHIP.0))
            .gap(zpx(8.))
            .px(zpx(10.))
            .py(zpx(4.))
            .rounded(zpx(6.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::selected()))
            .shadow_lg()
            .text_color(rgb(ink::white()))
            .child(div().flex_none().child(mark))
            .child(div().min_w_0().truncate().child(self.name.clone()));
        // The preview starts where the entry did: move its middle under the pointer.
        div()
            .relative()
            .left(self.at.x - zpx(CHIP.0 / 2.))
            .top(self.at.y - zpx(CHIP.1 / 2.))
            .w(zpx(CHIP.0))
            .h(zpx(CHIP.1))
            .flex()
            .items_center()
            .justify_center()
            .child(chip)
    }
}

/// What ships with Pr00fview and is always on: palettes are chosen in Settings, and neither
/// the file icons, `.env` files nor the Markdown reader can be turned off.
const FIXED: [&str; 5] = ["themes", "monochrome", "file-icons", DOTENV, MARKDOWN];

impl Listed {
    /// Whether it cannot be turned off.
    pub(in crate::ui) fn fixed(&self) -> bool {
        matches!(self.kind, Kind::Native) && FIXED.contains(&self.id.as_str())
    }
}

/// The padlock of an extension that cannot be turned off.
pub(super) fn padlock(id: &str) -> Stateful<Div> {
    row()
        .id(SharedString::from(format!("ext-lock-{id}")))
        .size(zpx(22.))
        .flex_none()
        .justify_center()
        .tooltip(|_, cx| {
            let hint = tr(
                "Siempre activa: no se puede desactivar",
                "Always on: it cannot be turned off",
            );
            cx.new(|_| Hint(hint)).into()
        })
        .child(icon(Icon::Lock, ink::muted()))
}

impl ReviewView {
    /// The ids an entry switches on and off; `None` for one that is always there.
    pub(in crate::ui) fn scoped_ids(&self, entry: &Listed) -> Option<Vec<String>> {
        self.services.activation.as_ref()?;
        match &entry.kind {
            Kind::Appearance => Some(vec![data_id(&entry.id)]),
            Kind::Stack(parts) => Some(parts.iter().map(|p| p.id.clone()).collect()),
            _ => (!entry.fixed()).then(|| vec![entry.id.clone()]),
        }
    }

    /// The list an entry is in: the widest scope of its parts.
    pub(in crate::ui) fn bucket(&self, entry: &Listed) -> Scope {
        let Some(ids) = self.scoped_ids(entry) else {
            return Scope::Global;
        };
        let of = |scope| ids.iter().any(|id| self.ext.activation.scope(id) == scope);
        if of(Scope::Global) {
            Scope::Global
        } else if of(Scope::Project) {
            Scope::Project
        } else {
            Scope::Off
        }
    }

    /// Moves extensions to a list. One that is turned on is not left switched off.
    pub(crate) fn place(&mut self, ids: Vec<String>, scope: Scope, cx: &mut Context<Self>) {
        if scope == Scope::Project && self.root.is_none() {
            return;
        }
        self.set_activation(ids.clone(), scope, cx);
        if scope == Scope::Off {
            return;
        }
        for id in ids {
            if id == "aeneas-lean" {
                if !self.native_contracts_enabled() {
                    self.set_native_enabled(&id, true, cx);
                }
            } else if ![NATIVE_CONTRACTS, FLINT, "cargo"].contains(&id.as_str())
                && self.ext.settings.get(&id).is_some_and(|s| s.0 == Mode::Off)
            {
                self.set_extension_mode(&id, Mode::Auto, cx);
            }
        }
    }

    /// Whether the switch of an entry is on; `None` when it has none.
    fn switched(&self, entry: &Listed) -> Option<bool> {
        let off = |id: &str| self.extension_mode(id) == Mode::Off;
        match (self.scoped_ids(entry), &entry.kind) {
            (Some(ids), _) => {
                let single = ids.len() == 1;
                let off = single
                    && match ids[0].as_str() {
                        "aeneas-lean" => off(NATIVE_CONTRACTS),
                        "cargo" | FLINT => false,
                        id => off(id),
                    };
                Some(self.bucket(entry) != Scope::Off && !off)
            }
            (None, Kind::Row(row)) => Some(row.mode != Mode::Off),
            _ => None,
        }
    }

    /// The scope an entry's switch stands at.
    fn standing(&self, entry: &Listed) -> Scope {
        match self.switched(entry) {
            Some(false) => Scope::Off,
            _ => self.bucket(entry),
        }
    }

    /// The switch at the top of a card: global above, the project in the middle and off
    /// below. Where there is no activation it only turns on and off.
    /// One that is always on has a padlock in its place.
    pub(super) fn entry_switch(&self, entry: &Listed, cx: &mut Context<Self>) -> Option<Div> {
        if entry.fixed() {
            let lock = padlock(&entry.id);
            return Some(row().w(zpx(56.)).justify_center().child(lock));
        }
        let on = self.switched(entry)?;
        let id = entry.id.clone();
        let name = SharedString::from(format!("ext-switch-{id}"));
        let Some(ids) = self.scoped_ids(entry) else {
            let toggle = switch(name, on).on_click(cx.listener(move |v, _, _, cx| {
                let next = if on { Mode::Off } else { Mode::Auto };
                v.set_extension_mode(&id, next, cx)
            }));
            return Some(row().child(toggle));
        };
        let held = self.ext.sliding.as_ref().filter(|s| s.id == id);
        let at = held.map_or_else(|| self.standing(entry), |s| s.at);
        let stop = SCOPES.iter().position(|s| *s == at).unwrap_or(0);
        let (color, label) = match at {
            Scope::Global => (ink::green(), tr("Global", "Global")),
            Scope::Project => (ink::blue(), tr("Proyecto", "Project")),
            Scope::Off => (ink::switch_off(), tr("Apagada", "Off")),
        };
        let zones = SCOPES.into_iter().enumerate().map(|(i, scope)| {
            let offered = scope != Scope::Project || self.root.is_some();
            let (id, ids) = (id.clone(), ids.clone());
            div()
                .id(SharedString::from(format!("{name}-stop-{i}")))
                .absolute()
                .left_0()
                .top(zpx(STOP * i as f32))
                .size(zpx(STOP))
                .when(offered, |el| {
                    el.cursor_pointer().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                            v.ext.sliding = Some(Sliding {
                                id: id.clone(),
                                ids: ids.clone(),
                                at: scope,
                                from: (e.position.y, i),
                            });
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                })
        });
        let track = div()
            .relative()
            .w(zpx(STOP))
            .h(zpx(STOP * 3.))
            .rounded_full()
            .bg(rgb(color))
            .child(div().absolute().left(zpx(2.)).top(zpx(2.)).child(knob(
                &name,
                STOP * stop as f32,
                |knob, at| knob.mt(at),
            )))
            .children(zones);
        Some(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(zpx(4.))
                .w(zpx(56.))
                .child(track)
                .child(
                    div()
                        .text_size(zpx(10.))
                        .text_color(rgb(ink::muted()))
                        .child(label),
                ),
        )
    }

    /// Follows the pointer anywhere in the window while a switch is held down, snapping
    /// its knob to the nearest stop.
    pub(crate) fn slide_switch(
        &mut self,
        e: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.root.is_some();
        let Some(held) = &mut self.ext.sliding else {
            return;
        };
        // Let go where no release was seen, as outside the window.
        if e.pressed_button != Some(MouseButton::Left) {
            return self.settle_switch(cx);
        }
        let (y, from) = held.from;
        let at = stop_after(
            from,
            f32::from(e.position.y - y) / f32::from(zpx(STOP)),
            project,
        );
        if held.at != at {
            held.at = at;
            cx.notify();
        }
    }

    /// The switch was let go: the extension moves to where its knob stands.
    pub(crate) fn settle_switch(&mut self, cx: &mut Context<Self>) {
        let Some(held) = self.ext.sliding.take() else {
            return;
        };
        let entries = self.listed_extensions("");
        let now = entries.iter().find(|e| e.id == held.id);
        if now.is_some_and(|e| self.standing(e) != held.at) {
            self.place(held.ids, held.at, cx);
        }
        cx.notify();
    }

    /// What a card offers about an entry, besides its switch.
    pub(super) fn card_choices(&self, id: &str, kind: Kind, cx: &mut Context<Self>) -> Option<Div> {
        match kind {
            // The switch says it all.
            Kind::Native if id == "aeneas-lean" && self.services.activation.is_some() => None,
            kind => Some(self.entry_choices(id, kind, cx)),
        }
    }

    /// The entries in the list of their scope, each draggable to another.
    pub(super) fn scope_lists(&self, entries: Vec<Listed>, cx: &mut Context<Self>) -> Div {
        let mut buckets: [Vec<Listed>; 3] = Default::default();
        for entry in entries {
            let at = SCOPES.iter().position(|s| *s == self.bucket(&entry));
            buckets[at.unwrap_or(0)].push(entry);
        }
        let now = Instant::now();
        let shrunk = self.ext.shrunk.now(now);
        let lists = SCOPES.into_iter().zip(buckets).zip(shrunk);
        let lists = lists.map(|((scope, entries), shrunk)| {
            let count = entries.len().to_string();
            let expanded = self.ext.expanded == Some(scope);
            let (sign, tip) = match expanded {
                true => (Icon::Minus, tr("Repartir el espacio", "Share the space")),
                false => (Icon::Plus, tr("Expandir esta lista", "Expand this list")),
            };
            let entries: Vec<Stateful<Div>> = entries
                .into_iter()
                .map(|entry| self.movable_entry(entry, cx))
                .collect();
            div()
                .id(SharedString::from(format!("scope-list-{}", scope as usize)))
                // It gives way in a short window, down to its title.
                .flex_grow(1. - shrunk)
                .flex_shrink_1()
                .flex_basis(zpx(REDUCED * shrunk))
                .min_h(zpx(26. * shrunk))
                .overflow_hidden()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(rgb(ink::line()))
                .drag_over::<Dragged>(|s, _, _, _| s.bg(rgb(ink::hover_strong())))
                .on_drop(cx.listener(move |v, dragged: &Dragged, _, cx| {
                    v.place(dragged.ids.clone(), scope, cx)
                }))
                .child(
                    row()
                        .flex_none()
                        .h(zpx(26.))
                        .px(zpx(10.))
                        .gap(zpx(6.))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(scope_label(scope)),
                        )
                        .child(div().text_color(rgb(ink::muted())).child(count))
                        .child(
                            row()
                                .id(SharedString::from(format!(
                                    "scope-expand-{}",
                                    scope as usize
                                )))
                                .flex_none()
                                .size(zpx(20.))
                                .justify_center()
                                .rounded(zpx(4.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(ink::selected())))
                                .active(|s| s.bg(rgb(ink::hover_strong())))
                                .tooltip(move |_, cx| cx.new(|_| Hint(tip)).into())
                                .on_click(
                                    cx.listener(move |v, _, _, cx| v.toggle_expanded(scope, cx)),
                                )
                                .child(icon(sign, ink::muted())),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "scope-scroll-{}",
                            scope as usize
                        )))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(entries),
                )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(zpx(10.))
                    .pb(zpx(6.))
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(tr(
                        "Clic para ver opciones · Arrastrá para mover",
                        "Click for options · Drag to move",
                    )),
            )
            .children(lists)
            .when(self.ext.shrunk.moving(now), |el| el.child(next_frame()))
            .children(self.scope_menu(cx))
    }

    /// Gives a list the room of the others, or shares it again.
    pub(in crate::ui) fn toggle_expanded(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.ext.expanded = (self.ext.expanded != Some(scope)).then_some(scope);
        let expanded = self.ext.expanded;
        let shrunk = SCOPES.map(|s| f32::from(u8::from(expanded.is_some_and(|e| e != s))));
        self.ext.shrunk.go(shrunk, Instant::now());
        cx.notify();
    }

    /// Enter in the search field opens the first match in the same order as the lists.
    pub(in crate::ui) fn first_extension(&mut self, cx: &mut Context<Self>) {
        if self.services.activation.is_none() {
            return;
        }
        let first = self
            .filtered_extensions(cx)
            .into_iter()
            .min_by_key(|entry| {
                let scope = self.bucket(entry);
                SCOPES.iter().position(|s| *s == scope)
            });
        if let Some(entry) = first {
            self.select_extension(entry.id, self.ext.select.bounds().bottom_left(), cx);
        }
    }

    pub(in crate::ui) fn select_extension(
        &mut self,
        id: String,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.ext.menu = Some(ScopeMenu {
            id,
            at,
            focused: None,
        });
        cx.notify();
    }

    fn movable_entry(&self, entry: Listed, cx: &mut Context<Self>) -> Stateful<Div> {
        let ids = self.scoped_ids(&entry);
        let (id, name) = (entry.id.clone(), SharedString::from(entry.name.clone()));
        let pressed = id.clone();
        let clicked = id.clone();
        let selected = self.ext.menu.as_ref().is_some_and(|m| m.id == id);
        let hint = if ids.is_some() {
            tr(
                "Clic para elegir dónde activarla. También podés arrastrarla a otra lista.",
                "Click to choose where to enable it or drag to another list",
            )
        } else {
            tr(
                "Siempre activa. Clic para ver opciones",
                "Always on. Click for options",
            )
        };
        div()
            .id(SharedString::from(format!("movable-{id}")))
            .flex_none()
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .aria_description(hint)
            .aria_expanded(selected)
            .cursor_pointer()
            .border_l_2()
            .border_color(gpui::transparent_black())
            .when(selected, |el| {
                el.bg(rgb(ink::selected())).border_color(rgb(ink::blue()))
            })
            .when(!selected, |el| el.hover(|s| s.bg(rgb(ink::hover()))))
            .active(|s| s.bg(rgb(ink::active())))
            .tooltip(move |_, cx| cx.new(|_| Hint(hint)).into())
            .on_click(cx.listener(move |v, e: &gpui::ClickEvent, _, cx| {
                v.select_extension(clicked.clone(), e.position(), cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                    v.select_extension(pressed.clone(), e.position, cx);
                }),
            )
            .when_some(ids, |el, ids| {
                let dragged = Dragged {
                    id: id.clone(),
                    ids,
                    name,
                    at: Point::default(),
                };
                el.on_drag(dragged, |dragged, at, _, cx| {
                    let dragged = Dragged {
                        at,
                        ..dragged.clone()
                    };
                    cx.new(|_| dragged)
                })
            })
            .child(self.listed_entry(entry, false, cx))
    }

    fn menu_extension(&self) -> Option<Listed> {
        let menu = self.ext.menu.as_ref()?;
        self.listed_extensions("")
            .into_iter()
            .find(|e| e.id == menu.id)
    }

    fn scope_choices(&self, entry: &Listed) -> Vec<(Choice, &'static str, &'static str, bool)> {
        let mut items = Vec::new();
        if self.scoped_ids(entry).is_some() {
            let current = self.standing(entry);
            let labels = [
                ("scope-global", tr("Activar en todos", "Enable everywhere")),
                (
                    "scope-project",
                    tr("Activar en el proyecto", "Enable for project"),
                ),
                ("scope-off", tr("Desactivar", "Disable")),
            ];
            for (scope, (name, label)) in SCOPES.into_iter().zip(labels) {
                if scope != Scope::Project || self.root.is_some() {
                    items.push((Choice::Move(scope), name, label, scope == current));
                }
            }
        }
        items.push((Choice::Hide, "scope-hide", tr("Ocultar", "Hide"), false));
        items.push((
            Choice::Configure,
            "scope-configure",
            tr("Configurar…", "Configure…"),
            false,
        ));
        items
    }

    fn choose_extension(
        &mut self,
        entry: &Listed,
        choice: Choice,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ext.menu = None;
        match choice {
            Choice::Move(scope) => {
                if let Some(ids) = self.scoped_ids(entry) {
                    self.place(ids, scope, cx);
                }
            }
            Choice::Hide => self.toggle_unlisted(&entry.id, cx),
            Choice::Configure => self.configure_extension(entry.id.clone(), w, cx),
        }
        cx.notify();
    }

    pub(in crate::ui) fn scope_menu_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.menu_extension() else {
            self.ext.menu = None;
            cx.notify();
            return;
        };
        let choices = self.scope_choices(&entry);
        let mut enabled = choices
            .into_iter()
            .filter_map(|(choice, _, _, current)| (!current).then_some(choice));
        let Some(menu) = &mut self.ext.menu else {
            return;
        };
        match key {
            "escape" => self.ext.menu = None,
            "up" | "down" => {
                let mut order: Vec<_> = enabled.collect();
                if key == "up" {
                    order.reverse();
                }
                let next = order
                    .iter()
                    .position(|c| Some(*c) == menu.focused)
                    .map_or(0, |i| i + 1);
                menu.focused = order.get(next).or(order.first()).copied();
            }
            "enter" => {
                if let Some(choice) = menu.focused.filter(|c| enabled.any(|a| a == *c)) {
                    self.choose_extension(&entry, choice, w, cx);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn scope_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.ext.menu.as_ref()?;
        let entry = self.menu_extension()?;
        let logo = match brand_mark(&entry.id) {
            Some(mark) => mark.into_any_element(),
            None => sized_icon(Icon::Extensions, ink::muted(), 1.25),
        };
        let header = row()
            .px(zpx(12.))
            .py(zpx(10.))
            .gap(zpx(9.))
            .rounded_t(zpx(5.))
            .bg(rgb(ink::raised()))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(div().flex_none().child(logo))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(zpx(14.))
                    .text_color(rgb(ink::white()))
                    .font_weight(FontWeight::BOLD)
                    .child(entry.name.clone()),
            );
        let mut panel = menu_panel("scope-menu")
            .pt_0()
            .w(zpx(248.))
            .role(gpui::Role::Menu)
            .aria_label(entry.name.clone())
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.ext.menu = None;
                cx.notify();
            }))
            .child(header);
        let choices = self.scope_choices(&entry);
        let has_scopes = choices.iter().any(|item| matches!(item.0, Choice::Move(_)));
        if has_scopes {
            panel = panel.child(
                div()
                    .px(zpx(14.))
                    .pt(zpx(10.))
                    .pb(zpx(4.))
                    .text_size(zpx(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(ink::muted()))
                    .child(tr("ACTIVACIÓN", "ACTIVATION")),
            );
        } else {
            panel = panel.child(
                row()
                    .px(zpx(14.))
                    .py(zpx(8.))
                    .gap(zpx(8.))
                    .text_color(rgb(ink::muted()))
                    .child(icon(Icon::Lock, ink::muted()))
                    .child(tr("Siempre activa", "Always on")),
            );
        }
        for (choice, name, label, current) in choices {
            if choice == Choice::Hide {
                panel = panel.child(
                    div()
                        .my(zpx(4.))
                        .mx(zpx(12.))
                        .h(zpx(1.))
                        .bg(rgb(ink::line())),
                );
            }
            let item = row()
                .id(name)
                .mx(zpx(5.))
                .px(zpx(9.))
                .py(zpx(6.))
                .gap(zpx(8.))
                .rounded(zpx(4.))
                .text_color(rgb(ink::white()))
                .aria_label(label);
            let item = match choice {
                Choice::Move(_) => item
                    .role(gpui::Role::MenuItemRadio)
                    .aria_toggled(if current {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .child(div().flex_1().child(label))
                    .when(current, |el| {
                        el.bg(rgb(ink::selected()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icon(Icon::Check, ink::blue()))
                    }),
                Choice::Hide | Choice::Configure => {
                    let mark = if choice == Choice::Hide {
                        Icon::EyeOff
                    } else {
                        Icon::Settings
                    };
                    item.role(gpui::Role::MenuItem)
                        .child(icon(mark, ink::muted()))
                        .child(label)
                }
            };
            panel = panel.child(
                item.when(menu.focused == Some(choice), |el| el.bg(rgb(ink::active())))
                    .when(!current, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::active())))
                            .active(|s| s.bg(rgb(ink::hover_strong())))
                            .on_click(cx.listener(move |v, _, w, cx| {
                                if let Some(entry) = v.menu_extension() {
                                    v.choose_extension(&entry, choice, w, cx);
                                }
                            }))
                    }),
            );
        }
        Some(context_menu(menu.at, panel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_knob_snaps_to_the_nearest_stop_however_far_the_pointer_goes() {
        assert_eq!(stop_after(0, 0.4, true), Scope::Global);
        assert_eq!(stop_after(0, 0.6, true), Scope::Project);
        assert_eq!(stop_after(0, 40., true), Scope::Off);
        assert_eq!(stop_after(2, -40., true), Scope::Global);
        assert_eq!(stop_after(0, 0.8, false), Scope::Global);
        assert_eq!(stop_after(0, 1.2, false), Scope::Off);
    }
}
