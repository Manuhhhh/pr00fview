//! What a panel puts out of its own room: menus and tools in the bar at the top, a strip
//! under the code, and the menus of its items.
use gpui::{
    AnyElement, ClipboardItem, Context, CursorStyle, Div, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, SharedString, Window, div, prelude::*, px, rgb,
};
use pr00fview_core::domain::surface::{Action, Block, Layout, Menu, Place};

use super::{ReviewView, Spot, State, is_output};
use crate::{
    language::tr,
    ui::{
        menubar::{MenuKey, Title, menu_key, step_entry},
        settings::{zf, zpx},
        style::*,
        theme::ink,
    },
};

const HEIGHT: f32 = 220.;
const LEAST: f32 = 90.;
/// Let go below it, the strip closes.
const CLOSES_BELOW: f32 = 60.;

/// The code keeps some room above the strip.
fn tallest(window: &Window) -> f32 {
    (f32::from(window.viewport_size().height) - zf(200.)).max(zf(LEAST))
}

#[derive(Default)]
pub(super) struct Around {
    /// The extension whose strip is under the code.
    below: Option<String>,
    height: Option<f32>,
    /// Where the edge was taken, and how tall the strip was then.
    grab: Option<(f32, f32)>,
    menu: Option<Opened>,
}

impl Around {
    pub(super) fn leave(&mut self, id: &str) {
        self.below = self.below.take().filter(|below| below != id);
    }
}

/// The menu on screen.
struct Opened {
    spot: Spot,
    /// The list it is of, or its own block in the header.
    block: String,
    item: Option<String>,
    at: Point<Pixels>,
    /// The entry whose question is on screen.
    asking: Option<String>,
    highlight: Option<usize>,
}

impl ReviewView {
    pub(in crate::ui) fn starts_with_project(&self, id: &str) -> bool {
        let mut panels = self.services.external.panels.iter();
        panels.any(|p| p.id == id && p.header)
    }

    /// The strip that is under the code, unless a terminal is there.
    pub(super) fn spot_below(&self) -> Option<Spot> {
        let id = self.surfaces.around.below.as_ref()?;
        if self.terminals.docked || self.terminals.shown || self.settings_shown() {
            return None;
        }
        self.surfaces.open.get(id)?.bottom.as_ref()?;
        Some(Spot {
            panel: self.panel_at(id)?,
            place: Place::Bottom,
        })
    }

    /// The strip of `id` takes the room under the code. Only what was asked for takes it
    /// from a terminal or from another strip.
    pub(super) fn show_below(&mut self, id: &str, asked: bool, cx: &mut Context<Self>) {
        let around = &mut self.surfaces.around;
        if asked || around.below.is_none() {
            around.below = Some(id.to_owned());
        }
        if asked {
            self.refocus |= std::mem::take(&mut self.terminals.docked);
        }
        cx.notify();
    }

    /// A terminal was asked for: what was done before in a panel no longer takes its room.
    pub(in crate::ui) fn terminal_asked(&mut self) {
        for surface in self.surfaces.open.values_mut() {
            surface.asked_below = false;
        }
    }

    /// A menu whose item or program left does not come back with them.
    pub(super) fn forget_lost_menu(&mut self) {
        if self.opened().is_none() {
            self.surfaces.around.menu = None;
        }
    }

    pub(in crate::ui) fn surface_below(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let spot = self.spot_below()?;
        let surface = self.surface_of(spot.panel)?;
        let shown = surface.shown(Place::Bottom)?;
        // Those that say their name choose what is seen; the small ones act on it.
        let (tools, tabs): (Vec<_>, Vec<_>) = shown.view.actions.iter().partition(|b| b.compact);
        let tabs = tabs.into_iter();
        let tabs = tabs.map(|b| self.surface_press(surface, spot, b, Some(Layout::Quiet), cx));
        let tabs: Vec<AnyElement> = tabs.collect();
        let tools = tools.into_iter();
        let tools: Vec<AnyElement> = tools
            .map(|button| self.surface_tool(surface, spot, button, cx))
            .collect();
        let output = is_output(&shown.view).then(|| {
            let label = tr("Copiar", "Copy").into();
            small_button("below-copy", label, true).on_click(cx.listener(move |v, _, _, cx| {
                let surface = v.surface_of(spot.panel);
                let shown = surface.and_then(|s| s.shown(Place::Bottom));
                let texts = shown.into_iter().flat_map(|s| s.view.each());
                let texts = texts.filter_map(|block| match block {
                    Block::Text {
                        text, code: true, ..
                    } => Some(text.as_str()),
                    _ => None,
                });
                let text = texts.collect::<Vec<_>>().join("\n");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }))
        });
        let bar = row()
            .flex_none()
            .h(zpx(32.))
            .px(zpx(8.))
            .gap(zpx(4.))
            .children(tabs)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .px(zpx(6.))
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(shown.view.title.clone()),
            )
            .children(tools)
            .children(output)
            .child(
                tool_button(
                    "below-close",
                    Icon::Close,
                    tr("Cerrar", "Close"),
                    ink::muted(),
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.close_below(cx))),
            );
        let grip = div()
            .id("below-grip")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(zpx(6.))
            .cursor(CursorStyle::ResizeUpDown)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &MouseDownEvent, _, cx| {
                    let height = v.surfaces.around.height.unwrap_or(zf(HEIGHT));
                    v.surfaces.around.grab = Some((f32::from(e.position.y), height));
                    cx.stop_propagation();
                }),
            );
        // The window may be smaller than when it was dragged.
        let height = self.surfaces.around.height.unwrap_or(zf(HEIGHT));
        let height = height.min(tallest(window));
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_none()
                .h(px(height))
                .min_w_0()
                .bg(rgb(ink::panel()))
                .border_t_1()
                .border_color(rgb(ink::line()))
                .child(bar)
                .child(self.surface_blocks(surface, spot, cx))
                .child(grip),
        )
    }

    pub(in crate::ui) fn drag_below(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((from, start)) = self.surfaces.around.grab else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.surfaces.around.grab = None;
            return;
        }
        let height = start + from - f32::from(event.position.y);
        if height < zf(CLOSES_BELOW) {
            self.surfaces.around.grab = None;
            self.close_below(cx);
            return;
        }
        self.surfaces.around.height = Some(height.clamp(zf(LEAST), tallest(window)));
        cx.notify();
    }

    pub(in crate::ui) fn release_below(&mut self) {
        self.surfaces.around.grab = None;
    }

    pub(super) fn close_below(&mut self, cx: &mut Context<Self>) {
        if let Some(spot) = self.spot_below() {
            self.surface_act(spot, "", Action::Close, cx);
        }
        self.surfaces.around.below = None;
        self.refocus = true;
        cx.notify();
    }

    /// Every panel with something in the header, and where it is.
    fn header_spots(&self) -> Vec<Spot> {
        let rail = self.surface_rail().into_iter();
        let mine = rail.filter(|(_, info)| {
            let surface = self.surfaces.open.get(&info.id);
            surface.is_some_and(|s| matches!(s.state, State::Running(_)) && s.header.is_some())
        });
        mine.map(|(panel, _)| Spot {
            panel,
            place: Place::Header,
        })
        .collect()
    }

    /// The menus extensions add to the bar: each with its block and its title.
    pub(in crate::ui) fn added_menus(&self) -> Vec<(Spot, String, String)> {
        let spots = self.header_spots().into_iter();
        let each = spots.flat_map(|spot| {
            let shown = self.surface_of(spot.panel).and_then(|s| s.header.as_ref());
            let blocks = shown.into_iter().flat_map(|s| s.view.each());
            blocks.filter_map(move |block| match block {
                Block::Menu { id, label, .. } => Some((spot, id.clone(), label.clone())),
                _ => None,
            })
        });
        each.collect()
    }

    /// The rest of what they put there: selects, buttons and texts.
    pub(in crate::ui) fn header_tools(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for spot in self.header_spots() {
            let Some(surface) = self.surface_of(spot.panel) else {
                continue;
            };
            let Some(shown) = &surface.header else {
                continue;
            };
            let tools = shown.view.blocks.iter().enumerate();
            let tools = tools.filter(|(_, block)| !matches!(block, Block::Menu { .. }));
            let tools: Vec<AnyElement> = tools
                .map(|(at, block)| match block {
                    Block::Button(button) => {
                        self.surface_press(surface, spot, button, Some(Layout::Quiet), cx)
                    }
                    block => self.surface_block(surface, shown, spot, (at, 1), block, cx),
                })
                .collect();
            if !tools.is_empty() {
                let id = SharedString::from(format!("header-{}", spot.panel));
                out.push(
                    row()
                        .id(id)
                        .flex_none()
                        .gap(zpx(6.))
                        .children(tools)
                        .into_any_element(),
                );
            }
        }
        out
    }

    pub(in crate::ui) fn open_added_menu(
        &mut self,
        spot: Spot,
        block: String,
        item: Option<String>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(window, cx);
        self.close_file_menu();
        self.close_explorer_menu();
        self.close_window_menu();
        self.surfaces.around.menu = Some(Opened {
            spot,
            block,
            item,
            at,
            asking: None,
            highlight: None,
        });
        cx.notify();
    }

    pub(in crate::ui) fn close_added_menu(&mut self) -> bool {
        self.surfaces.around.menu.take().is_some()
    }

    pub(in crate::ui) fn added_menu_open(&self) -> bool {
        self.opened().is_some()
    }

    /// The open one among those of the bar.
    pub(in crate::ui) fn added_title_open(&self) -> Option<(Spot, &str)> {
        let (opened, _) = self.opened()?;
        (opened.item.is_none()).then_some((opened.spot, opened.block.as_str()))
    }

    /// The open menu and what it has now: it closes by itself when its item leaves.
    fn opened(&self) -> Option<(&Opened, &Menu)> {
        let opened = self.surfaces.around.menu.as_ref()?;
        let surface = self.surface_of(opened.spot.panel)?;
        let shown = surface.shown(opened.spot.place)?;
        let menu = shown.view.each().find_map(|block| match block {
            Block::Menu { id, menu, .. } if *id == opened.block => Some(menu),
            Block::List { id, menus, .. } if *id == opened.block => {
                let wanted = opened.item.as_ref()?;
                let item = shown
                    .items
                    .get(id)?
                    .iter()
                    .find(|item| item.id == *wanted)?;
                menus.get(item.menu.as_ref()?)
            }
            _ => None,
        });
        Some((opened, menu?))
    }

    /// The menu of an item, where it was asked for.
    pub(in crate::ui) fn item_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (opened, _) = self.opened()?;
        opened.item.as_ref()?;
        let panel = self.added_menu(cx)?;
        Some(context_menu(opened.at, panel).into_any_element())
    }

    pub(in crate::ui) fn added_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (opened, menu) = self.opened()?;
        let bar = opened.item.is_none();
        let mut panel = menu_panel("added-menu")
            .min_w(zpx(220.))
            .whitespace_nowrap()
            .on_mouse_down_out(cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                // A title opens, closes or switches by itself.
                if !(bar && v.on_menu_titles(e.position)) {
                    v.close_added_menu();
                    cx.notify();
                }
            }));
        let mut at = 0;
        for (group, entries) in menu.iter().filter(|g| !g.is_empty()).enumerate() {
            if group > 0 {
                panel = panel.child(div().my(zpx(4.)).h(zpx(1.)).bg(rgb(ink::line())));
            }
            for entry in entries {
                let index = at;
                at += 1;
                let asking = opened.asking.as_ref() == Some(&entry.id);
                let label = match &entry.confirm {
                    Some(question) if asking => question,
                    _ => &entry.label,
                };
                let id = SharedString::from(format!("added-{}", entry.id));
                panel = panel.child(
                    menu_entry(id, label.clone(), entry.enabled)
                        .when(asking, |el| el.text_color(rgb(ink::amber())))
                        .when(opened.highlight == Some(index), |el| {
                            el.bg(rgb(ink::selected()))
                        })
                        .when(entry.enabled, |el| {
                            el.on_click(cx.listener(move |v, _, _, cx| v.choose_added(index, cx)))
                        }),
                );
            }
        }
        Some(panel.into_any_element())
    }

    /// The entry number `index` of the open menu. One with a question asks it first.
    pub(super) fn choose_added(&mut self, index: usize, cx: &mut Context<Self>) {
        let chosen = self.opened().and_then(|(opened, menu)| {
            let entry = menu.iter().flatten().nth(index).filter(|e| e.enabled)?;
            let asks = entry.confirm.is_some() && opened.asking.as_ref() != Some(&entry.id);
            Some((entry.id.clone(), asks))
        });
        let Some((entry, asks)) = chosen else {
            return;
        };
        cx.notify();
        if asks {
            if let Some(menu) = &mut self.surfaces.around.menu {
                menu.asking = Some(entry);
            }
            return;
        }
        if let Some(menu) = self.surfaces.around.menu.take() {
            let item = menu.item;
            let action = Action::Menu { item, entry };
            self.surface_act(menu.spot, &menu.block, action, cx);
        }
    }

    /// Every key is of the menu while it is open.
    pub(in crate::ui) fn added_menu_key(
        &mut self,
        key: &str,
        modified: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((opened, menu)) = self.opened() else {
            return;
        };
        let enabled: Vec<bool> = menu.iter().flatten().map(|e| e.enabled).collect();
        let highlight = opened.highlight;
        let title =
            (opened.item.is_none()).then(|| Title::Added(opened.spot, opened.block.clone()));
        match menu_key(key, modified) {
            MenuKey::Close => {
                self.close_added_menu();
            }
            MenuKey::Step(step) => {
                if let Some(menu) = &mut self.surfaces.around.menu {
                    menu.asking = None;
                    menu.highlight = step_entry(&enabled, highlight, step);
                }
            }
            MenuKey::Run => {
                if let Some(index) = highlight {
                    self.choose_added(index, cx);
                }
            }
            MenuKey::Switch(step) => {
                if let Some(title) = title {
                    self.step_title(&title, step, window, cx);
                }
            }
            MenuKey::Swallow => {}
        }
        cx.notify();
    }
}
