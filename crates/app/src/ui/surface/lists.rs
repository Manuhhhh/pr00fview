//! Lists and tables, drawn by rows.
use super::*;

impl ReviewView {
    /// Something of `count` rows and `above` more: as tall as it is, or what room is left.
    pub(super) fn surface_rows(count: usize, height: f32, above: f32) -> Div {
        let whole = count as f32 * height + above;
        let least = whole.min(LEAST_ROWS * height + above);
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h(zpx(least))
            .max_h(zpx(whole))
    }

    pub(super) fn surface_list(
        &self,
        surface: &Surface,
        shown: &Shown,
        spot: Spot,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(items), Some(scroll)) = (shown.items.get(id), shown.rows.get(id)) else {
            return div().into_any_element();
        };
        let filter = shown.view.each().find_map(|block| match block {
            Block::Input(input) if input.filters == id => {
                match surface.fields.get(&(spot.place, input.id.clone()))? {
                    Field::Text(_, editor) => Some(editor.read(cx).text().trim().to_owned()),
                    _ => None,
                }
            }
            _ => None,
        });
        let items = match filter.filter(|text| !text.is_empty()) {
            Some(text) => Rc::new(matching(items, &text)),
            None => items.clone(),
        };
        if items.is_empty() {
            return div()
                .flex_none()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(tr("Nada coincide", "Nothing matches"))
                .into_any_element();
        }
        let (rows, list) = (items.clone(), id.to_owned());
        // Those that hold nothing line up with those that do.
        let folds = items.iter().any(|item| item.open.is_some());
        let draw = cx.processor(move |v: &mut Self, range: Range<usize>, _, cx| {
            range
                .map(|at| v.surface_item(spot, &list, &rows[at], (at, folds), cx))
                .collect()
        });
        let name = SharedString::from(format!("{spot:?}-{id}"));
        Self::surface_rows(items.len(), ITEM, 0.)
            // The mark of the chosen one goes almost to the edges.
            .mx(zpx(-6.))
            .child(
                uniform_list(name.clone(), items.len(), draw)
                    .with_sizing_behavior(ListSizingBehavior::Auto)
                    .flex_1()
                    .min_h_0()
                    .track_scroll(scroll),
            )
            .child(scrollbar(
                SharedString::from(format!("{name}-bar")),
                Scrolled::Area(scroll.0.borrow().base_handle.clone()),
            ))
            .into_any_element()
    }

    pub(super) fn surface_item(
        &self,
        spot: Spot,
        list: &str,
        item: &Item,
        (at, folds): (usize, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const STEP: f32 = 14.;
        const EDGE: f32 = 6.;
        let group = SharedString::from(format!("{spot:?}-{list}-{at}"));
        let color = match (item.dim, item.selected) {
            (true, _) => ink::muted(),
            (_, true) => ink::white(),
            _ => ink::text(),
        };
        let surface = self.surface_of(spot.panel);
        let asking = surface.and_then(|s| s.confirming.as_ref());
        let asking =
            asking.is_some_and(|c| c.0 == spot.place && item.actions.iter().any(|a| a.id == c.1));
        let actions: Vec<AnyElement> = surface.map_or_else(Vec::new, |surface| {
            let each = item.actions.iter();
            each.map(|button| self.surface_tool(surface, spot, button, cx))
                .collect()
        });
        let guides = (0..item.depth).map(|depth| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(zpx(EDGE + 7. + depth as f32 * STEP))
                .w(px(1.))
                .bg(rgb(ink::line()))
        });
        let fold = item.open.map(|open| {
            let mark = if open { Icon::Down } else { Icon::Right };
            sized_icon(mark, ink::muted(), 0.85)
        });
        let (list, id) = (list.to_owned(), item.id.clone());
        let menu = item.menu.is_some().then(|| (list.clone(), id.clone()));
        row()
            .id(at)
            .group(group.clone())
            .relative()
            .h(zpx(ITEM))
            .w_full()
            .pl(zpx(EDGE + item.depth as f32 * STEP))
            .pr(zpx(12.))
            .gap(zpx(6.))
            .rounded(zpx(4.))
            .cursor_pointer()
            .text_color(rgb(color))
            .when(item.selected, |el| el.bg(rgb(ink::selected())))
            .hover(|s| s.bg(rgb(ink::hover())))
            .children(guides)
            .when(folds, |el| {
                el.child(row().flex_none().w(zpx(14.)).children(fold))
            })
            .children(item.icon.map(|glyph| {
                let tint = match item.tone {
                    _ if item.dim => ink::muted(),
                    Tone::Bad => ink::red(),
                    Tone::Warning => ink::amber(),
                    Tone::Good => ink::green(),
                    Tone::Muted => ink::muted(),
                    Tone::Normal => tint(glyph),
                };
                sized_icon(drawn(glyph), tint, 0.9)
            }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .when(item.strong, |el| {
                        el.font_weight(FontWeight::BOLD)
                            .text_color(rgb(ink::white()))
                    })
                    .child(item.label.clone()),
            )
            .when(!item.detail.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(item.detail.clone()),
                )
            })
            .when(!actions.is_empty(), |el| {
                el.child(
                    row()
                        .absolute()
                        .right(zpx(8.))
                        .h_full()
                        .pl(zpx(6.))
                        .gap(zpx(2.))
                        .bg(rgb(ink::hover()))
                        .when(!asking, |el| {
                            el.invisible().group_hover(group, |s| s.visible())
                        })
                        .children(actions),
                )
            })
            .when_some(menu, |el, (list, id)| {
                el.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |v, e: &MouseDownEvent, window, cx| {
                        let item = Some(id.clone());
                        v.open_added_menu(spot, list.clone(), item, e.position, window, cx);
                        cx.stop_propagation();
                    }),
                )
            })
            .on_click(cx.listener(move |v, _, _, cx| {
                v.surface_act(spot, &list, Action::Item(id.clone()), cx);
            }))
            .into_any_element()
    }

    /// Only the rows in view are drawn; it scrolls sideways when its columns do not fit.
    pub(super) fn surface_table(
        &self,
        shown: &Shown,
        spot: Spot,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(grid), Some(scroll), Some(across)) = (
            shown.tables.get(id),
            shown.rows.get(id),
            shown.across.get(id),
        ) else {
            return div().into_any_element();
        };
        let width: f32 = grid.widths.iter().sum();
        let cell = |width: f32| {
            div()
                .flex_none()
                .w(zpx(width))
                .h_full()
                .px(zpx(8.))
                .line_height(zpx(ROW))
                .truncate()
                .border_r_1()
                .border_color(rgb(ink::line()))
        };
        let titles = grid.table.columns.iter().zip(&grid.widths).enumerate();
        let titles = titles.map(|(at, (title, width))| {
            let table = id.to_owned();
            cell(*width)
                .id(("title", at))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(title.clone())
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.surface_act(spot, &table, Action::Column(at), cx);
                }))
        });
        let head = div()
            .flex()
            .flex_none()
            .h(zpx(ROW + 1.))
            .border_b_1()
            .border_color(rgb(ink::border()))
            .text_color(rgb(ink::white()))
            .children(titles.collect::<Vec<_>>());
        let (rows, table) = (grid.clone(), id.to_owned());
        let draw = cx.processor(move |_, range: Range<usize>, _, cx| {
            range
                .map(|at| {
                    let values = &rows.table.rows[at];
                    let copied = rows.clone();
                    let cells = values.iter().zip(&rows.widths).enumerate();
                    let cells = cells.map(|(column, (value, width))| {
                        let table = table.clone();
                        let line = value.as_deref().map(|v| v.lines().next().unwrap_or(""));
                        cell(*width)
                            .id(("cell", column))
                            .when(line.is_none(), |el| {
                                el.italic().text_color(rgb(ink::disabled()))
                            })
                            .child(line.unwrap_or("NULL").to_owned())
                            .on_click(cx.listener(move |v, _, _, cx| {
                                let cell = Action::Cell { row: at, column };
                                v.surface_act(spot, &table, cell, cx);
                            }))
                    });
                    let cells: Vec<_> = cells.collect();
                    div()
                        .id(at)
                        .flex()
                        .h(zpx(ROW))
                        .cursor_pointer()
                        .border_b_1()
                        .border_color(rgb(ink::line()))
                        .when(rows.table.selected == Some(at), |el| {
                            el.bg(rgb(ink::selected()))
                        })
                        .hover(|s| s.bg(rgb(ink::hover())))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |v, _: &MouseDownEvent, _, cx| {
                                let text = row_text(&copied.table.rows[at]);
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                v.notice = Some(tr("Fila copiada", "Row copied").into());
                                cx.notify();
                            }),
                        )
                        .children(cells)
                })
                .collect()
        });
        let name = SharedString::from(format!("{spot:?}-{id}"));
        let pan = Rc::new(Cell::new(Pan {
            offset: -f32::from(across.offset().x),
            max: across.max_offset().x.into(),
            view: across.bounds().size.width.into(),
        }));
        let me = cx.entity().downgrade();
        let handle = across.clone();
        let jump = Rc::new(move |to: usize, cx: &mut App| {
            handle.set_offset(point(px(-(to as f32)), handle.offset().y));
            me.update(cx, |_, cx| cx.notify()).ok();
        });
        // Room for the bar at the bottom.
        let extra = ROW + 1. + crate::ui::scrollbar::WIDTH;
        Self::surface_rows(grid.table.rows.len(), ROW, extra)
            .font_family(self.mono)
            .text_size(zpx(12.))
            .child(
                div()
                    .id(SharedString::from(format!("{name}-across")))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(across)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .w(px(zf(width)))
                            .child(head)
                            .child(
                                uniform_list(name.clone(), grid.table.rows.len(), draw)
                                    .flex_1()
                                    .min_h_0()
                                    .track_scroll(scroll),
                            )
                            .child(div().flex_none().h(zpx(crate::ui::scrollbar::WIDTH))),
                    ),
            )
            .child(scrollbar(
                SharedString::from(format!("{name}-bar")),
                Scrolled::Area(scroll.0.borrow().base_handle.clone()),
            ))
            .child(sideways(
                SharedString::from(format!("{name}-pan")),
                Scrolled::Pan(pan, jump),
            ))
            .into_any_element()
    }
}
