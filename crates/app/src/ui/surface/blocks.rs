//! How the places of a panel and their blocks are drawn.
use super::*;

/// How a select is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Boxed,
    /// Boxed, as wide as its place.
    Wide,
    /// A line of settings.
    Line,
}

pub(super) fn drawn(glyph: Glyph) -> Icon {
    match glyph {
        Glyph::Add => Icon::Plus,
        Glyph::Close => Icon::Close,
        Glyph::Refresh => Icon::Refresh,
        Glyph::Search => Icon::Search,
        Glyph::Edit => Icon::Edit,
        Glyph::Trash => Icon::Trash,
        Glyph::Power => Icon::Power,
        Glyph::Play => Icon::Play,
        Glyph::History => Icon::History,
        Glyph::Previous => Icon::Left,
        Glyph::Next => Icon::Right,
        Glyph::File => Icon::File,
        Glyph::Folder => Icon::Folder,
        Glyph::Server => Icon::Server,
        Glyph::Database => Icon::Database,
        Glyph::Table => Icon::Table,
        Glyph::View => Icon::Eye,
        Glyph::Key => Icon::Key,
        Glyph::Console => Icon::Terminal,
        Glyph::Check => Icon::Check,
    }
}

/// The color of a drawing in a list: what is of one kind shares it. None is that of a state.
pub(super) fn tint(glyph: Glyph) -> u32 {
    let [blue, _, purple, teal, yellow, ..] = ink::variables();
    match glyph {
        Glyph::Table => blue,
        Glyph::View => purple,
        Glyph::Server | Glyph::Database => teal,
        Glyph::Key => yellow,
        Glyph::Console => blue,
        Glyph::Check => purple,
        _ => ink::muted(),
    }
}

/// The tooltip of something named by an extension.
pub(super) struct Named(SharedString);

impl Render for Named {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(zpx(8.))
            .py(zpx(4.))
            .bg(rgb(ink::selected()))
            .text_color(rgb(ink::white()))
            .text_size(zpx(12.))
            .rounded(zpx(4.))
            .child(self.0.clone())
    }
}

impl ReviewView {
    pub(in crate::ui) fn surface_button(
        &self,
        at: usize,
        info: &PanelInfo,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let panel = Panel::Extension(at);
        let active = self.nav.shows(panel);
        let name = SharedString::from(info.name.clone());
        row()
            .id(("extension-panel", at))
            .h(zpx(44.))
            .flex_none()
            .justify_center()
            .border_l_2()
            .border_color(rgb(if active { ink::white() } else { ink::panel() }))
            .when(active, |el| el.bg(rgb(ink::selected())))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::hover())))
            .tooltip(move |_, cx| cx.new(|_| Named(name.clone())).into())
            .on_click(cx.listener(move |v, _, window, cx| v.toggle_panel(panel, window, cx)))
            .child(drawing(
                info.icon.clone(),
                if active { ink::white() } else { ink::muted() },
            ))
    }

    /// The name of the open panel, or the title it gave itself.
    pub(in crate::ui) fn surface_title(&self, at: usize) -> SharedString {
        let Some(info) = self.panel_info(at) else {
            return SharedString::default();
        };
        let surface = self.surfaces.open.get(&info.id);
        let title = surface.and_then(|s| s.side.as_ref()).map(|s| &s.view.title);
        let title = title.filter(|t| !t.is_empty()).unwrap_or(&info.name);
        SharedString::from(title.clone())
    }

    /// Starts an installed panel again, as after changing its files.
    pub(in crate::ui) fn surface_restart(
        &self,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let info = self.panel_info(at).filter(|p| !p.built_in)?.clone();
        Some(
            div()
                .id("restart-panel")
                .p(zpx(4.))
                .rounded(zpx(4.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .tooltip(|_, cx| cx.new(|_| Hint(tr("Reiniciar", "Restart"))).into())
                .child(icon(Icon::Refresh, ink::muted()))
                .on_click(cx.listener(move |v, _, _, cx| v.start_surface(&info, cx))),
        )
    }

    /// The side place.
    pub(in crate::ui) fn surface_panel(&self, at: usize, cx: &mut Context<Self>) -> Div {
        let body = div().flex().flex_col().flex_1().min_h_0();
        let Some(info) = self.panel_info(at) else {
            return body;
        };
        let note = |text: String, color| {
            div()
                .px(zpx(12.))
                .py(zpx(6.))
                .text_size(zpx(12.))
                .text_color(rgb(color))
                .child(text)
        };
        let surface = self.surfaces.open.get(&info.id);
        let wait = |text: &str| note(text.to_owned(), ink::muted());
        match surface.map(|s| &s.state) {
            None | Some(State::Starting) => body.child(wait(tr("Abriendo…", "Opening…"))),
            Some(State::NoProject) => body.child(wait(tr(
                "Abrí un proyecto para usar esta extensión",
                "Open a project to use this extension",
            ))),
            Some(State::Denied) => body.child(div().px(zpx(12.)).child(self.permission_line(
                &info.id,
                false,
                Runs::Panel,
                cx,
            ))),
            Some(State::Stopped(why)) => {
                let info = info.clone();
                body.child(note(why.clone(), ink::red())).child(
                    row().px(zpx(12.)).child(
                        small_button("panel-again", tr("Reintentar", "Try again").into(), true)
                            .on_click(cx.listener(move |v, _, _, cx| v.start_surface(&info, cx))),
                    ),
                )
            }
            Some(State::Running(_)) => match surface.filter(|s| s.side.is_some()) {
                Some(surface) => {
                    let spot = Spot {
                        panel: at,
                        place: Place::Side,
                    };
                    body.child(self.surface_blocks(surface, spot, cx))
                }
                None => body.child(wait(tr("Abriendo…", "Opening…"))),
            },
        }
    }

    /// The main place, over the code.
    pub(in crate::ui) fn surface_view(&self, cx: &mut Context<Self>) -> Div {
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(rgb(ink::panel()));
        if let Some(viewer) = &self.surfaces.viewer {
            return self.viewer_view(body, viewer, cx);
        }
        let shown = self.surface().and_then(|s| Some((s, s.main.as_ref()?)));
        let (Some((surface, shown)), Some(spot)) = (shown, self.spot(Place::Main)) else {
            return body;
        };
        let bar = row()
            .flex_none()
            .h(zpx(36.))
            .px(zpx(12.))
            .gap(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(shown.view.title.clone()),
            )
            .children(self.surface_actions(spot, cx))
            .child(
                tool_button(
                    "surface-close",
                    Icon::Close,
                    tr("Cerrar · Esc", "Close · Esc"),
                    ink::white(),
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.close_surface(cx))),
            );
        body.child(bar)
            .child(self.surface_blocks(surface, spot, cx))
    }

    pub(super) fn surface_blocks(
        &self,
        surface: &Surface,
        spot: Spot,
        cx: &mut Context<Self>,
    ) -> Div {
        let room = div().relative().flex().flex_col().flex_1().min_h_0();
        let Some(shown) = surface.shown(spot.place) else {
            return room;
        };
        let name = match spot.place {
            Place::Side => "surface-side",
            Place::Main => "surface-main",
            Place::Bottom => "surface-bottom",
            Place::Header => "surface-header",
        };
        let blocks = shown.view.blocks.iter().enumerate();
        let blocks: Vec<AnyElement> = blocks
            .map(|(at, block)| self.surface_block(surface, shown, spot, (at, 0), block, cx))
            .collect();
        room.child(
            div()
                .id(name)
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(zpx(8.))
                .px(zpx(12.))
                .pb(zpx(12.))
                .when(spot.place == Place::Main, |el| el.pt(zpx(12.)))
                .overflow_y_scroll()
                .track_scroll(&shown.scroll)
                .children(blocks),
        )
        .child(scrollbar(
            SharedString::from(format!("{name}-bar")),
            Scrolled::Area(shown.scroll.clone()),
        ))
    }

    pub(super) fn surface_block(
        &self,
        surface: &Surface,
        shown: &Shown,
        spot: Spot,
        at: (usize, usize),
        block: &Block,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match block {
            // Closer to what it names than to what is above.
            Block::Heading(text) => div()
                .flex_none()
                .pt(zpx(if at.0 > 0 { 10. } else { 4. }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(ink::white()))
                .child(text.clone())
                .into_any_element(),
            Block::Text { text, tone, code } => {
                let color = match tone {
                    Tone::Normal => ink::text(),
                    Tone::Muted => ink::muted(),
                    Tone::Good => ink::green(),
                    Tone::Warning => ink::amber(),
                    Tone::Bad => ink::red(),
                };
                let color =
                    crate::ui::theme::legible(color, crate::ui::theme::surface(ink::panel()));
                match code {
                    true => self.surface_code(spot, at, text, color, cx),
                    false => div()
                        .flex_none()
                        .min_w_0()
                        .text_size(zpx(12.))
                        .when(at.1 > 0, |el| el.line_height(zpx(28.)))
                        .text_color(rgb(color))
                        .child(text.clone())
                        .into_any_element(),
                }
            }
            Block::Input(input) => self.surface_input(surface, spot, input, at.1 > 0, cx),
            Block::Toggle { id, label, .. } => row()
                .flex_none()
                .gap(zpx(8.))
                .when(at.1 > 0, |el| el.h(zpx(28.)))
                .text_size(zpx(12.))
                .child(self.surface_switch(surface, spot, id, cx))
                .child(label.clone())
                .into_any_element(),
            Block::Select {
                id, label, options, ..
            } => {
                // In the column of a form it is as wide as the fields, and at the side as all of it.
                let wide = at.0 >= 1_000 || (spot.place == Place::Side && at.1 == 0);
                let shape = if wide { Shape::Wide } else { Shape::Boxed };
                self.surface_select(surface, spot, (id, label), options, shape, cx)
            }
            // As tall as the fields it is beside.
            Block::Button(button) if button.compact && at.1 > 0 => row()
                .h(zpx(28.))
                .child(self.surface_press(surface, spot, button, None, cx))
                .into_any_element(),
            Block::Button(button) => self.surface_press(surface, spot, button, None, cx),
            Block::Group(layout, inside) => {
                let inside = inside.iter().enumerate().map(|(i, block)| match block {
                    Block::Button(button) => {
                        self.surface_press(surface, spot, button, Some(*layout), cx)
                    }
                    Block::Select {
                        id, label, options, ..
                    } if *layout == Layout::Fields => {
                        let named = (id.as_str(), label.as_str());
                        self.surface_select(surface, spot, named, options, Shape::Line, cx)
                    }
                    Block::Toggle { id, label, .. } if *layout == Layout::Fields => {
                        settings_line(label.clone())
                            .child(div().flex_1())
                            .child(self.surface_switch(surface, spot, id, cx))
                            .into_any_element()
                    }
                    block => div()
                        // As far from its neighbors as the text of a button without a box.
                        .when(*layout == Layout::Quiet, |el| el.px(zpx(6.)))
                        .child(self.surface_block(surface, shown, spot, (at.0, i + 1), block, cx))
                        .into_any_element(),
                });
                let inside: Vec<AnyElement> = inside.collect();
                let group = div().flex().flex_none().min_w_0();
                match layout {
                    Layout::Fill => group.gap(zpx(6.)),
                    // What has no box lines up by its text.
                    Layout::Quiet => group.flex_wrap().items_center().gap(zpx(2.)).mx(zpx(-6.)),
                    Layout::Fields => group.flex_col().mx(zpx(-6.)),
                }
                .children(inside)
                .into_any_element()
            }
            Block::Row(inside) => {
                let inside = inside.iter().enumerate();
                let inside: Vec<AnyElement> = inside
                    .map(|(i, block)| {
                        self.surface_block(surface, shown, spot, (at.0, i + 1), block, cx)
                    })
                    .collect();
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_end()
                    .gap(zpx(6.))
                    .children(inside)
                    .into_any_element()
            }
            Block::Center(inside) => {
                // A form reads from its left; a message, from the middle.
                let form = inside
                    .iter()
                    .any(|b| matches!(b, Block::Input(_) | Block::Row(_) | Block::Group(..)));
                let inside = inside.iter().enumerate().map(|(i, block)| {
                    // Apart from the numbers of the blocks outside.
                    let at = ((at.0 + 1) * 1_000 + i, 0);
                    let drawn = self.surface_block(surface, shown, spot, at, block, cx);
                    match block {
                        Block::Button(_) => row().flex_none().justify_center().child(drawn),
                        Block::Text { code: false, .. } if !form => {
                            div().flex_none().text_center().child(drawn)
                        }
                        _ => div().flex().flex_col().flex_none().child(drawn),
                    }
                });
                let inside: Vec<Div> = inside.collect();
                div()
                    .flex()
                    .flex_col()
                    .flex_grow_1()
                    .flex_shrink_0()
                    .justify_center()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(zpx(10.))
                            .w_full()
                            .max_w(zpx(400.))
                            .children(inside),
                    )
                    .into_any_element()
            }
            Block::List { id, .. } => self.surface_list(surface, shown, spot, id, cx),
            // The header draws its menus by itself, among those of the bar.
            Block::Menu { .. } => div().into_any_element(),
            Block::Table(table) => self.surface_table(shown, spot, &table.id, cx),
        }
    }

    pub(super) fn surface_switch(
        &self,
        surface: &Surface,
        spot: Spot,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let on = matches!(
            surface.fields.get(&(spot.place, id.to_owned())),
            Some(Field::On(_, true))
        );
        let id = id.to_owned();
        switch(SharedString::from(format!("{spot:?}-{id}")), on).on_click(cx.listener(
            move |v, _, _, cx| {
                if let Some(surface) = v.surface_at(spot.panel)
                    && let Some(Field::On(_, now)) =
                        surface.fields.get_mut(&(spot.place, id.clone()))
                {
                    *now = !on;
                    v.surface_act(spot, &id, Action::Turn(!on), cx);
                }
            },
        ))
    }

    /// Text to be read as it is, with a button to copy it.
    pub(super) fn surface_code(
        &self,
        spot: Spot,
        at: (usize, usize),
        text: &str,
        color: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // All of the room is its own there, and the bar has the button to copy it.
        if spot.place == Place::Bottom {
            let (hidden, lines) = tail(text);
            let earlier = (hidden > 0).then(|| {
                let text = tr(
                    "líneas antes; Copiar las lleva todas",
                    "lines before; Copy takes them all",
                );
                let text = format!("… {hidden} {text}");
                div().text_color(rgb(ink::muted())).child(text)
            });
            return div()
                .flex_none()
                .min_w_0()
                .font_family(self.mono)
                .text_size(zpx(12.))
                .text_color(rgb(color))
                .children(earlier)
                .children(lines.into_iter().map(|line| match line {
                    "" => div().child(" "),
                    line => div().child(line.to_owned()),
                }))
                .into_any_element();
        }
        let copied = text.to_owned();
        let name = format!("{spot:?}-code-{}-{}", at.0, at.1);
        div()
            .flex_none()
            .min_w_0()
            .relative()
            .rounded(zpx(4.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::page()))
            .child(
                div()
                    .id(SharedString::from(name.clone()))
                    .max_h(zpx(260.))
                    .overflow_y_scroll()
                    .p(zpx(8.))
                    .pr(zpx(64.))
                    .font_family(self.mono)
                    .text_size(zpx(12.))
                    .text_color(rgb(color))
                    .children(text.lines().map(|line| match line {
                        "" => div().child(" "),
                        line => div().child(line.to_owned()),
                    })),
            )
            .child(
                div().absolute().top(zpx(6.)).right(zpx(6.)).child(
                    small_button(
                        SharedString::from(format!("{name}-copy")),
                        tr("Copiar", "Copy").into(),
                        true,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                    })),
                ),
            )
            .into_any_element()
    }

    pub(super) fn surface_input(
        &self,
        surface: &Surface,
        spot: Spot,
        input: &Input,
        in_row: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(Field::Text(_, editor)) = surface.fields.get(&(spot.place, input.id.clone()))
        else {
            return div().into_any_element();
        };
        let several = several_lines(input);
        let filters = !input.filters.is_empty();
        let empty = editor.read(cx).text().is_empty();
        let focus = editor.focus_handle(cx);
        let height = match several {
            true => input.lines.max(3) as f32 * 20. + 10.,
            false => 28.,
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(zpx(3.))
            .min_w(zpx(120.))
            // In a row it takes what the others leave.
            .when(in_row, |el| el.flex_grow_1())
            .when(!input.label.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(input.label.clone()),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("{spot:?}-{}", input.id)))
                    .relative()
                    .flex()
                    .h(zpx(height))
                    .px(zpx(7.))
                    .py(zpx(3.))
                    .border_1()
                    .border_color(rgb(ink::border()))
                    .rounded(zpx(4.))
                    .bg(rgb(ink::page()))
                    .overflow_hidden()
                    .cursor_text()
                    .text_size(zpx(12.))
                    .when(several, |el| el.font_family(self.mono))
                    .line_height(zpx(20.))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                    .when(filters, |el| {
                        let mark = icon(Icon::Search, ink::muted());
                        el.child(row().flex_none().mr(zpx(6.)).child(mark))
                    })
                    .when(empty, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(zpx(if filters { 29. } else { 7. }))
                                .right_0()
                                .truncate()
                                .text_color(rgb(ink::muted()))
                                .child(input.placeholder.clone()),
                        )
                    })
                    .child(div().min_w_0().flex_1().child(editor.clone())),
            )
            .into_any_element()
    }

    pub(super) fn surface_select(
        &self,
        surface: &Surface,
        spot: Spot,
        (id, label): (&str, &str),
        options: &[(String, String)],
        shape: Shape,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (spot.place, id.to_owned());
        let Some(Field::Choice(_, value, handle)) = surface.fields.get(&key) else {
            return div().into_any_element();
        };
        let chosen = options.iter().find(|(v, _)| v == value);
        let chosen = chosen.map_or(value, |(_, label)| label).clone();
        let choices = (surface.picking.as_ref() == Some(&key)).then(|| {
            let each = options.iter().map(|(option, label)| {
                let (key, picked) = (key.clone(), option.clone());
                let pick = cx.listener(move |v, _: &gpui::ClickEvent, _, cx| {
                    if let Some(surface) = v.surface_at(spot.panel)
                        && let Some(Field::Choice(_, now, _)) = surface.fields.get_mut(&key)
                    {
                        now.clone_from(&picked);
                        v.surface_act(spot, &key.1, Action::Choose(picked.clone()), cx);
                    }
                });
                (label.clone(), option == value, Box::new(pick) as Press)
            });
            each.collect()
        });
        let toggle = cx.listener(move |v, _: &gpui::ClickEvent, _, cx| {
            if let Some(surface) = v.surface_at(spot.panel) {
                surface.picking = match surface.picking.as_ref() == Some(&key) {
                    true => None,
                    false => Some(key.clone()),
                };
                cx.notify();
            }
        });
        let me = cx.entity().downgrade();
        let dismiss: Dismiss = Box::new(move |_, cx| {
            me.update(cx, |v, cx| {
                if let Some(surface) = v.surface_at(spot.panel) {
                    surface.picking = None;
                }
                cx.notify();
            })
            .ok();
        });
        let name = SharedString::from(format!("{spot:?}-{id}"));
        if shape == Shape::Line {
            let label = label.to_owned();
            let toggle = Box::new(toggle);
            return select_line(name, label, chosen, handle, choices, toggle, dismiss)
                .into_any_element();
        }
        div()
            .id(name)
            .flex()
            .flex_col()
            .flex_none()
            .max_w_full()
            .gap(zpx(3.))
            .text_size(zpx(12.))
            .when(!label.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(label.to_owned()),
                )
            })
            .child(
                select_box(
                    "surface-select",
                    chosen,
                    handle,
                    choices,
                    Box::new(toggle),
                    dismiss,
                )
                .when(shape == Shape::Wide, |el| el.w_full())
                // A bar has no room to spare.
                .when(spot.place == Place::Header, |el| el.w(zpx(112.)))
                .max_w_full(),
            )
            .into_any_element()
    }

    pub(super) fn surface_press(
        &self,
        surface: &Surface,
        spot: Spot,
        button: &Button,
        layout: Option<Layout>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fill = layout == Some(Layout::Fill);
        let quiet = layout == Some(Layout::Quiet);
        if button.compact && button.icon.is_some() {
            return self.surface_tool(surface, spot, button, cx);
        }
        let key = (spot.place, button.id.clone());
        let press = |name: &str, label: String, strong: bool| {
            // The two answers to the button's question.
            let reply = match name {
                "sure" => Some(Reply::Accept),
                "no" => Some(Reply::Cancel),
                _ => None,
            }
            .filter(|_| button.enabled)
            .map(Reply::color);
            let color = match (button.enabled, button.on || strong) {
                (false, _) => ink::disabled(),
                (_, true) => ink::white(),
                _ if quiet && spot.place != Place::Header => ink::muted(),
                _ => ink::text(),
            };
            let color = reply.unwrap_or(color);
            let edge = if let Some(color) = reply {
                color
            } else if button.enabled && strong {
                ink::white()
            } else {
                ink::line()
            };
            let mark = button.icon.filter(|_| name != "no");
            // The main actions have the colors of those of the footer.
            let mark_color = match mark {
                Some(Glyph::Play) if (fill || spot.place == Place::Header) && button.enabled => {
                    ink::green()
                }
                _ => color,
            };
            row()
                .id(SharedString::from(format!("{spot:?}-{}-{name}", button.id)))
                .flex_none()
                .when(!quiet, |el| el.self_start())
                .h(zpx(28.))
                .px(zpx(8.))
                .gap(zpx(6.))
                .rounded(zpx(4.))
                .when(fill, |el| el.flex_1().min_w_0().justify_center())
                .when(quiet && !strong, |el| el.h(zpx(24.)).px(zpx(6.)))
                .when(!quiet || strong || reply.is_some(), |el| {
                    el.border_1().border_color(rgb(edge))
                })
                .when(strong || button.on, |el| el.bg(rgb(ink::selected())))
                .text_size(zpx(12.))
                .text_color(rgb(color))
                .when(button.enabled, |el| {
                    el.cursor_pointer().hover(|s| s.bg(rgb(ink::active())))
                })
                .children(mark.map(|mark| sized_icon(drawn(mark), mark_color, 0.85)))
                .child(label)
        };
        let send = cx.listener({
            let id = button.id.clone();
            move |v, _: &gpui::ClickEvent, _, cx| v.surface_act(spot, &id, Action::Press, cx)
        });
        let question = button.confirm.as_ref().filter(|_| button.enabled);
        let Some(question) = question else {
            return press("press", button.label.clone(), button.primary)
                .when(button.enabled, |el| el.on_click(send))
                .into_any_element();
        };
        if surface.confirming.as_ref() != Some(&key) {
            return press("ask", button.label.clone(), button.primary)
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(surface) = v.surface_at(spot.panel) {
                        surface.confirming = Some(key.clone());
                        cx.notify();
                    }
                }))
                .into_any_element();
        }
        row()
            .flex_wrap()
            .gap(zpx(8.))
            .text_size(zpx(12.))
            .child(div().text_color(rgb(ink::amber())).child(question.clone()))
            .child(press("sure", button.label.clone(), true).on_click(send))
            .child(
                press("no", tr("Cancelar", "Cancel").into(), false).on_click(cx.listener(
                    move |v, _, _, cx| {
                        if let Some(surface) = v.surface_at(spot.panel) {
                            surface.confirming = None;
                            cx.notify();
                        }
                    },
                )),
            )
            .into_any_element()
    }

    /// A button that is only an icon. One that asks first turns into its question's answer.
    pub(super) fn surface_tool(
        &self,
        surface: &Surface,
        spot: Spot,
        button: &Button,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (spot.place, button.id.clone());
        let asking = surface.confirming.as_ref() == Some(&key);
        let hint = SharedString::from(match &button.confirm {
            Some(question) if asking => question.clone(),
            _ => button.label.clone(),
        });
        let color = match (button.enabled, button.on) {
            (false, _) => ink::disabled(),
            (_, true) => ink::white(),
            _ => ink::muted(),
        };
        let asks = button.confirm.is_some() && !asking;
        let id = button.id.clone();
        row()
            .id(SharedString::from(format!("{spot:?}-{id}-tool")))
            .flex_none()
            .justify_center()
            .h(zpx(22.))
            .min_w(zpx(22.))
            .rounded(zpx(4.))
            .tooltip(move |_, cx| cx.new(|_| Named(hint.clone())).into())
            .when(button.on, |el| el.bg(rgb(ink::selected())))
            .map(|el| match (asking, button.icon) {
                (false, Some(mark)) => el.child(sized_icon(drawn(mark), color, 0.9)),
                _ => el
                    .px(zpx(6.))
                    .border_1()
                    .border_color(rgb(ink::amber()))
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::amber()))
                    .child(format!("{}?", button.label)),
            })
            .when(button.enabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::active())))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        // What it stands on is not pressed too.
                        cx.stop_propagation();
                        match v.surface_at(spot.panel) {
                            Some(surface) if asks => {
                                surface.confirming = Some((spot.place, id.clone()));
                                cx.notify();
                            }
                            _ => v.surface_act(spot, &id, Action::Press, cx),
                        }
                    }))
            })
            .when(asking, |el| {
                el.on_hover(cx.listener(move |v, inside: &bool, _, cx| {
                    if !inside && let Some(surface) = v.surface_at(spot.panel) {
                        surface.confirming = None;
                        cx.notify();
                    }
                }))
            })
            .into_any_element()
    }

    /// The buttons beside the title of a place.
    pub(in crate::ui) fn surface_actions(
        &self,
        spot: Spot,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shown = self.surface_of(spot.panel);
        let shown = shown.and_then(|s| Some((s, s.shown(spot.place)?)));
        let Some((surface, shown)) = shown else {
            return Vec::new();
        };
        let actions = shown.view.actions.iter();
        actions
            .map(|button| self.surface_tool(surface, spot, button, cx))
            .collect()
    }
}
