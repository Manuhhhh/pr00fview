//! Draws the emulator's grid and turns the pointer into cells.
use super::links::existing;
use super::*;
use crate::ui::theme::ink;
use crate::ui::theme::{self, Face};
use gpui::{
    BorderStyle, Bounds, Corners, Edges, Font, FontStyle, MouseButton, Pixels, Point, ScrollEvent,
    TextAlign, TextRun, canvas, fill, font, point, quad,
};
use pr00fview_core::{
    domain::{
        pointed::{Pointed, pointed},
        screen::{Color, Run, Style},
    },
    ports::terminal::{MouseAction, MouseButton as Button, SelectPoint, Selecting},
};
use std::{cell::Cell, ops::Range, rc::Rc};

const PADDING: f32 = 8.;

/// The chosen font size and line height of the terminal, in designed pixels.
fn font_size() -> f32 {
    f32::from(theme::terminal_face().size)
}

fn line_height() -> f32 {
    f32::from(theme::terminal_face().line())
}

/// Where the grid was last drawn, to size it and to locate the pointer.
#[derive(Clone, Copy, Default)]
struct Geometry {
    origin: (f32, f32),
    cell_width: f32,
    size: (u16, u16),
}

#[derive(Default)]
pub(super) struct Surface {
    geometry: Rc<Cell<Geometry>>,
    selecting: bool,
    /// The button a program was told is down, and the last cell it heard of.
    pressed: Option<(Button, SelectPoint)>,
    /// The tab and cell the program was last told the pointer passed over.
    hovered: Option<(u64, u16, u16)>,
    /// Wheel movement not yet worth a line.
    wheel: f32,
}

/// Columns and rows that fit in a pane.
fn grid_size(width: f32, height: f32, cell_width: f32) -> (u16, u16) {
    let fit = |space: f32, cell: f32, least: f32, most: f32| {
        (space / cell).floor().clamp(least, most) as u16
    };
    (
        fit(width, cell_width.max(1.), 2., 500.),
        fit(height, zf(line_height()), 1., 300.),
    )
}

/// The cell under a point relative to the grid's top left corner.
fn cell_at(x: f32, y: f32, cell_width: f32) -> SelectPoint {
    let column = (x / cell_width.max(1.)).max(0.);
    SelectPoint {
        column: column as u16,
        row: (y / zf(line_height())).max(0.) as u16,
        right_half: column.fract() >= 0.5,
    }
}

fn indexed(index: u8) -> u32 {
    match index {
        0..16 => theme::terminal().ansi[usize::from(index)],
        16..232 => {
            let n = u32::from(index - 16);
            let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6)
        }
        232.. => (8 + u32::from(index - 232) * 10) * 0x010101,
    }
}

fn hex(color: Color, fallback: u32) -> u32 {
    match color {
        Color::Default => fallback,
        Color::Indexed(index) => indexed(index),
        Color::Rgb(r, g, b) => u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b),
    }
}

/// Foreground and background of a style; `None` leaves the pane's own background.
fn colors(style: Style) -> (u32, Option<u32>) {
    let theme = theme::terminal();
    let mut fg = hex(style.fg, theme.text);
    let mut bg = (style.bg != Color::Default).then(|| hex(style.bg, theme.background));
    if style.inverse {
        (fg, bg) = (bg.unwrap_or(theme.background), Some(fg));
    }
    if style.dim {
        // Half of each channel.
        fg = (fg >> 1) & 0x7f7f7f;
    }
    if style.selected {
        bg = Some(theme.selection);
    } else if style.cursor
        && let Some(cursor) = theme.cursor()
    {
        (fg, bg) = (theme.background, Some(cursor));
    }
    (fg, bg)
}

/// The color of the text of a link; `None` where the cell's own background or the cursor
/// decides what can be read.
fn link_color(style: Style) -> Option<u32> {
    let theme = theme::terminal();
    let cursor = style.cursor && theme.cursor().is_some();
    if style.inverse || style.bg != Color::Default || cursor {
        return None;
    }
    let blue = theme.ansi[12];
    Some(if style.dim {
        (blue >> 1) & 0x7f7f7f
    } else {
        blue
    })
}

/// The text of a run at `column` over `cells`, split in byte lengths that are inside a
/// link or outside.
fn pieces(text: &str, column: u16, cells: u16, linked: &[Range<usize>]) -> Vec<(usize, bool)> {
    // Two for a wide character, which is a run of its own.
    let width = (usize::from(cells) / text.chars().count().max(1)).max(1);
    let mut pieces: Vec<(usize, bool)> = Vec::new();
    for (index, c) in text.chars().enumerate() {
        let cell = usize::from(column) + index * width;
        let inside = linked.iter().any(|link| link.contains(&cell));
        match pieces.last_mut() {
            Some((length, last)) if *last == inside => *length += c.len_utf8(),
            _ => pieces.push((c.len_utf8(), inside)),
        }
    }
    pieces
}

/// Paints the grid cell by cell, so no font metric can open a seam or shift a row.
struct Painter {
    origin: (f32, f32),
    cell_width: f32,
    scale: f32,
}

impl Painter {
    fn x(&self, column: f32) -> f32 {
        grid::edge(self.origin.0, column, self.cell_width, self.scale)
    }

    fn y(&self, row: f32) -> f32 {
        grid::edge(self.origin.1, row, zf(line_height()), self.scale)
    }

    fn area(left: f32, top: f32, right: f32, bottom: f32) -> Bounds<Pixels> {
        Bounds::from_corners(point(px(left), px(top)), point(px(right), px(bottom)))
    }

    fn block(&self, at: (f32, f32), c: char, color: u32, window: &mut Window) {
        let Some((rectangles, opacity)) = grid::block(c) else {
            return;
        };
        let color = rgba(color << 8 | (opacity * 255.) as u32);
        let eighth = |v: u8| f32::from(v) / 8.;
        for [left, top, right, bottom] in rectangles {
            let area = Self::area(
                self.x(at.0 + eighth(*left)),
                self.y(at.1 + eighth(*top)),
                self.x(at.0 + eighth(*right)),
                self.y(at.1 + eighth(*bottom)),
            );
            window.paint_quad(fill(area, color));
        }
    }

    fn lines(&self, at: (f32, f32), c: char, arms: [u8; 4], color: u32, window: &mut Window) {
        let light = self.scale.round().max(1.) / self.scale;
        let (left, top) = (self.x(at.0), self.y(at.1));
        let (right, bottom) = (self.x(at.0 + 1.), self.y(at.1 + 1.));
        let (mid_x, mid_y) = (self.x(at.0 + 0.5), self.y(at.1 + 0.5));
        if grid::rounded(c) {
            // Two sides of a box whose corner is at the middle of the cell.
            let [to_left, to_right, to_top, _] = arms.map(|a| a > 0);
            let area = Self::area(
                if to_right { mid_x } else { left },
                if to_top { top } else { mid_y },
                if to_left { mid_x + light } else { right },
                if to_top { mid_y + light } else { bottom },
            );
            let radius = px(self.cell_width / 2.);
            let zero = px(0.);
            let corners = Corners {
                top_left: if to_right && !to_top { radius } else { zero },
                top_right: if to_left && !to_top { radius } else { zero },
                bottom_left: if to_right && to_top { radius } else { zero },
                bottom_right: if to_left && to_top { radius } else { zero },
            };
            let side = |on: bool| if on { px(light) } else { zero };
            let widths = Edges {
                top: side(!to_top),
                bottom: side(to_top),
                left: side(to_right),
                right: side(to_left),
            };
            window.paint_quad(quad(
                area,
                corners,
                rgba(0),
                widths,
                rgb(color),
                BorderStyle::Solid,
            ));
            return;
        }
        for (side, weight) in arms.into_iter().enumerate() {
            let (thickness, offsets): (f32, &[f32]) = match weight {
                1 => (light, &[0.]),
                2 => (light * 2., &[0.]),
                3 => (light, &[-2., 2.]),
                _ => continue,
            };
            for offset in offsets {
                let shift = offset * light;
                let (x, y) = (mid_x + shift, mid_y + shift);
                let reach = if weight == 3 { 2. * light } else { 0. };
                let area = match side {
                    0 => Self::area(left, y, mid_x + thickness + reach, y + thickness),
                    1 => Self::area(mid_x - reach, y, right, y + thickness),
                    2 => Self::area(x, top, x + thickness, mid_y + thickness + reach),
                    _ => Self::area(x, mid_y - reach, x + thickness, bottom),
                };
                window.paint_quad(fill(area, rgb(color)));
            }
        }
    }

    /// Underlines the cells of `link` that `run` draws, in its color.
    fn link(&self, link: &Range<usize>, run: &Run, row: f32, window: &mut Window) {
        let start = link.start.max(usize::from(run.column));
        let end = link.end.min(usize::from(run.column + run.cells));
        if start < end {
            let top = self.y(row + 1.) - 2.;
            let area = Self::area(self.x(start as f32), top, self.x(end as f32), top + 1.);
            let color = link_color(run.style).unwrap_or_else(|| colors(run.style).0);
            window.paint_quad(fill(area, rgb(color)));
        }
    }

    fn run(
        &self,
        run: &Run,
        linked: &[Range<usize>],
        row: f32,
        mono: &Font,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (fg, bg) = colors(run.style);
        let column = f32::from(run.column);
        let end = column + f32::from(run.cells);
        let (left, right) = (self.x(column), self.x(end));
        let (top, bottom) = (self.y(row), self.y(row + 1.));
        if let Some(bg) = bg {
            window.paint_quad(fill(Self::area(left, top, right, bottom), rgb(bg)));
        }
        let mut text = String::with_capacity(run.text.len());
        for (index, c) in run.text.chars().enumerate() {
            let at = (column + index as f32, row);
            if grid::block(c).is_some() {
                self.block(at, c, fg, window);
                text.push(' ');
            } else if let Some(arms) = grid::arms(c) {
                self.lines(at, c, arms, fg, window);
                text.push(' ');
            } else {
                text.push(c);
            }
        }
        let thickness = 1.;
        for (shown, at) in [
            (run.style.underline, bottom - 2.),
            (run.style.strike, (top + bottom) / 2.),
        ] {
            if shown {
                let area = Self::area(left, at, right, at + thickness);
                window.paint_quad(fill(area, rgb(fg)));
            }
        }
        if text.trim().is_empty() {
            return;
        }
        let mut font = mono.clone();
        if run.style.bold {
            font.weight = FontWeight::BOLD;
        }
        if run.style.italic {
            font.style = FontStyle::Italic;
        }
        let single_width = text.chars().count() == usize::from(run.cells);
        let link = link_color(run.style).unwrap_or(fg);
        let styles: Vec<TextRun> = pieces(&text, run.column, run.cells, linked)
            .into_iter()
            .map(|(len, inside)| TextRun {
                len,
                font: font.clone(),
                color: rgb(if inside { link } else { fg }).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            })
            .collect();
        let line = window.text_system().shape_line(
            text.into(),
            zpx(font_size()),
            &styles,
            single_width.then(|| px(self.cell_width)),
        );
        // A glyph that cannot be drawn leaves its cell empty; the rest stays in place.
        let _ = line.paint(
            point(px(left), px(top)),
            zpx(line_height()),
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

/// The buttons a program can be told about.
fn reported(button: MouseButton) -> Option<Button> {
    match button {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Middle => Some(Button::Middle),
        MouseButton::Right => Some(Button::Right),
        _ => None,
    }
}

impl ReviewView {
    fn pointed_cell(&self, position: Point<Pixels>) -> SelectPoint {
        let geometry = self.terminals.surface.geometry.get();
        cell_at(
            f32::from(position.x) - geometry.origin.0,
            f32::from(position.y) - geometry.origin.1,
            geometry.cell_width,
        )
    }

    /// Shows the history from line `position`, counted from its oldest line.
    fn scroll_terminal_to(&mut self, position: usize) {
        let Some((_, screen)) = self.terminals.screen.as_mut() else {
            return;
        };
        let back = screen.history.saturating_sub(position);
        let lines = back as i64 - screen.scrolled as i64;
        if lines != 0 {
            // Counted as scrolled at once: more moves arrive before the service answers.
            Arc::make_mut(screen).scrolled = back;
            self.terminals.command(Command::Scroll(lines as i32));
        }
    }

    /// A button goes to a program that captures the mouse, and Shift keeps it here, where
    /// the left one selects text.
    fn press_terminal(&mut self, event: &gpui::MouseDownEvent, cx: &mut Context<Self>) {
        let at = self.pointed_cell(event.position);
        if event.button == MouseButton::Left && self.follow_link(at, event.modifiers, cx) {
            return;
        }
        self.terminals.diff.clear_selection();
        let captured =
            !event.modifiers.shift && self.terminals.screen.as_ref().is_some_and(|s| s.1.mouse);
        if captured && let Some(button) = reported(event.button) {
            self.terminals.surface.pressed = Some((button, at));
            self.report_mouse(button, MouseAction::Press, at, event.modifiers);
        } else if event.button == MouseButton::Left {
            self.terminals.surface.selecting = true;
            self.terminals
                .command(Command::Select(Selecting::Start(at, event.click_count)));
        }
    }

    /// Ctrl+click opens the URL or path under the pointer and Alt+click shows where a
    /// path is. True when there was one; any other click goes on as usual.
    fn follow_link(
        &mut self,
        at: SelectPoint,
        modifiers: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        let open = modifiers.control || modifiers.platform;
        if !open && !modifiers.alt {
            return false;
        }
        let Some((_, screen)) = self.terminals.screen.as_ref() else {
            return false;
        };
        let cells = screen.row_cells(usize::from(at.row));
        let Some(found) = pointed(&cells, usize::from(at.column)) else {
            return false;
        };
        let folder = self.printed_from();
        self.follow_pointed(found, folder.as_deref(), open, cx)
    }

    /// Opens what was pointed at, or with `open` off shows where a path is. False when there
    /// is nothing to do, such as for a path that is not there.
    pub(super) fn follow_pointed(
        &mut self,
        found: Pointed,
        folder: Option<&std::path::Path>,
        open: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        match found {
            Pointed::Url(url) if open => cx.open_url(&url),
            Pointed::Path { path, line } => {
                let Some(path) = existing(&path, folder) else {
                    return false;
                };
                if !open {
                    cx.reveal_path(&path);
                } else if path.is_dir() {
                    cx.open_with_system(&path);
                } else {
                    self.open_linked(path, line, cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub(in crate::ui) fn drag_terminal(&mut self, event: &gpui::MouseMoveEvent) {
        let at = self.pointed_cell(event.position);
        if let Some((button, last)) = self.terminals.surface.pressed {
            // One report per cell, as terminals do.
            if event.pressed_button.and_then(reported) == Some(button)
                && (at.column, at.row) != (last.column, last.row)
            {
                self.terminals.surface.pressed = Some((button, at));
                self.report_mouse(button, MouseAction::Drag, at, event.modifiers);
            }
        } else if self.terminals.surface.selecting
            && event.pressed_button == Some(MouseButton::Left)
        {
            self.terminals
                .command(Command::Select(Selecting::Extend(at)));
        } else if event.pressed_button.is_none() {
            self.hover_terminal(at, event.modifiers);
        }
    }

    /// Tells a program that captures the mouse where the pointer is, once per cell; the
    /// service passes it on only to one that asked for motion. Shift keeps it here.
    fn hover_terminal(&mut self, at: SelectPoint, modifiers: gpui::Modifiers) {
        let captured = self
            .terminals
            .screen
            .as_ref()
            .filter(|(_, screen)| screen.mouse && screen.scrolled == 0 && !modifiers.shift);
        let Some((tab, screen)) = captured else {
            self.terminals.surface.hovered = None;
            return;
        };
        let at = SelectPoint {
            column: at.column.min(screen.columns.saturating_sub(1)),
            row: at.row.min(screen.rows.saturating_sub(1)),
            ..at
        };
        let cell = Some((*tab, at.column, at.row));
        if std::mem::replace(&mut self.terminals.surface.hovered, cell) != cell {
            self.report_mouse(Button::Left, MouseAction::Move, at, modifiers);
        }
    }

    fn release_terminal(&mut self, event: &gpui::MouseUpEvent) {
        if event.button == MouseButton::Left
            && std::mem::replace(&mut self.terminals.surface.selecting, false)
            && super::super::settings::copy_on_select()
        {
            // Nothing comes back when nothing was selected, as after a plain click.
            self.terminals.command(Command::Copy);
        }
        if let Some((button, _)) = self.terminals.surface.pressed
            && reported(event.button) == Some(button)
        {
            self.terminals.surface.pressed = None;
            let at = self.pointed_cell(event.position);
            self.report_mouse(button, MouseAction::Release, at, event.modifiers);
        }
    }

    fn report_mouse(
        &mut self,
        button: Button,
        action: MouseAction,
        at: SelectPoint,
        modifiers: gpui::Modifiers,
    ) {
        self.terminals.command(Command::Mouse {
            button,
            action,
            at,
            alt: modifiers.alt,
            control: modifiers.control,
        });
    }

    fn wheel_terminal(&mut self, event: &ScrollEvent) {
        let at = self.pointed_cell(event.position);
        let surface = &mut self.terminals.surface;
        surface.wheel += f32::from(event.delta.pixel_delta(zpx(line_height())).y);
        let lines = (surface.wheel / zf(line_height())).trunc();
        if lines != 0. {
            surface.wheel -= lines * zf(line_height());
            let lines = lines as i32;
            // Shift keeps the wheel on the history even when a program captures the mouse.
            self.terminals.command(if event.modifiers.shift {
                Command::Scroll(lines)
            } else {
                Command::Wheel { lines, at }
            });
        }
    }

    pub(super) fn terminal_screen(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        if let Some(tab) = self.integrated_tab() {
            return self.agent_view(tab, window, cx);
        }
        let family = theme::family(Face::Terminal, self.mono);
        let text = window.text_system();
        let cell_width = text
            .advance(
                text.resolve_font(&font(family.clone())),
                zpx(font_size()),
                'm',
            )
            .map_or(zf(font_size() * 0.6), |a| f32::from(a.width));
        let focus = self.terminals.focus.clone();
        let geometry = self.terminals.surface.geometry.clone();
        let view = cx.entity().downgrade();
        let sliding = self.terminals.diff.sliding || self.side.sliding;
        let screen = self.terminals.screen.as_ref().map(|s| s.1.clone());
        let link = self.terminals.links.hovered();
        // Looked for in the background when the screen arrived; drawing only reads them.
        let rows = screen.as_ref().map_or(0, |screen| screen.lines.len());
        let linked: Vec<_> = (0..rows)
            .map(|row| self.terminals.links.marked(row))
            .collect();
        let mono = font(family.clone());
        let grid = canvas(
            move |bounds, _, cx| {
                // Mid-slide widths are passing ones; a pane not laid out yet must not shrink
                // the program to nothing.
                if sliding
                    || f32::from(bounds.size.height) < zf(line_height())
                    || f32::from(bounds.size.width) < cell_width * 2.
                {
                    return;
                }
                let size = grid_size(
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                    cell_width,
                );
                let changed = geometry.get().size != size;
                geometry.set(Geometry {
                    origin: (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
                    cell_width,
                    size,
                });
                if changed {
                    let view = view.clone();
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |v, _| {
                            v.terminals.command(Command::Resize {
                                columns: size.0,
                                rows: size.1,
                            });
                        });
                    });
                }
            },
            move |bounds, _, window, cx| {
                let Some(screen) = &screen else {
                    return;
                };
                let painter = Painter {
                    origin: (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
                    cell_width,
                    scale: window.scale_factor(),
                };
                for (row, line) in screen.lines.iter().enumerate() {
                    // Rows below the pane are not shaped.
                    if row as f32 * zf(line_height()) >= f32::from(bounds.size.height) {
                        break;
                    }
                    for run in line {
                        let linked = linked.get(row).map_or(&[][..], Vec::as_slice);
                        painter.run(run, linked, row as f32, &mono, window, cx);
                        if let Some((_, link)) = link.as_ref().filter(|link| link.0 == row) {
                            painter.link(link, run, row as f32, window);
                        }
                    }
                }
            },
        )
        .absolute()
        .size_full();
        // Nothing to drag without history, which the alternate screen has none of.
        let bar = self.terminals.screen.as_ref().map(|(_, screen)| {
            let view = cx.entity();
            let max = screen.history;
            scrollbar::scrollbar(
                "terminal-bar",
                scrollbar::Scrolled::Lines {
                    position: max.saturating_sub(screen.scrolled),
                    max,
                    visible: usize::from(screen.rows),
                    jump: Rc::new(move |position, cx| {
                        view.update(cx, |v, _| v.scroll_terminal_to(position));
                    }),
                },
            )
        });
        div()
            .id("terminal-screen")
            .relative()
            .track_focus(&self.terminals.focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .p(zpx(PADDING))
            // The default background is the window's own, which already shows through.
            .when(theme::terminal().background != ink::page(), |el| {
                el.bg(rgb(theme::terminal().background))
            })
            .font_family(family)
            .text_size(zpx(font_size()))
            .line_height(zpx(line_height()))
            .cursor_text()
            .map(|mut el| {
                for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
                    let focus = focus.clone();
                    el = el
                        .on_mouse_down(
                            button,
                            cx.listener(move |v, e: &gpui::MouseDownEvent, w, cx| {
                                w.focus(&focus, cx);
                                v.press_terminal(e, cx);
                            }),
                        )
                        .on_mouse_up(
                            button,
                            cx.listener(|v, e: &gpui::MouseUpEvent, _, _| v.release_terminal(e)),
                        )
                        .on_mouse_up_out(
                            button,
                            cx.listener(|v, e: &gpui::MouseUpEvent, _, _| v.release_terminal(e)),
                        );
                }
                el
            })
            .on_mouse_move(cx.listener(|v, e: &gpui::MouseMoveEvent, _, cx| {
                let at = v.pointed_cell(e.position);
                let cell = (usize::from(at.row), usize::from(at.column));
                if v.terminals.links.point(Some(cell)) {
                    cx.notify();
                }
                v.drag_terminal(e);
            }))
            .on_hover(cx.listener(|v, over: &bool, _, cx| {
                if !over {
                    v.terminals.surface.hovered = None;
                }
                if !over && v.terminals.links.point(None) {
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|v, e, _, _| v.wheel_terminal(e)))
            // Under the grid; cells with their own background are painted over it.
            .children(self.terminal_backdrop())
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(grid)
                    .children(bar),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoomed_grid_reports_the_cells_that_still_fit() {
        assert_eq!(grid_size(800., 360., 8.), (100, 20));
        crate::ui::settings::set_zoom(200);
        // The pane is the same; rows and columns are twice as big.
        assert_eq!(grid_size(800., 360., 16.), (50, 10));
        assert_eq!(cell_at(17., 37., 16.).row, 1);
        crate::ui::settings::set_zoom(100);
    }

    #[test]
    fn the_grid_follows_the_chosen_line_height() {
        let mut taller = theme::Appearance::DEFAULT;
        taller.terminal_face.leading = 11;
        theme::set(taller);
        assert_eq!(grid_size(800., 360., 8.), (100, 15));
        assert_eq!(cell_at(0., 25., 8.).row, 1);
        theme::set(theme::Appearance::DEFAULT);
    }

    #[test]
    fn the_grid_follows_the_pane_and_the_pointer_finds_its_cell() {
        assert_eq!(grid_size(801., 361., 8.), (100, 20));
        assert_eq!(grid_size(0., 0., 8.), (2, 1));
        let cell = cell_at(21., 37., 8.);
        assert_eq!((cell.column, cell.row, cell.right_half), (2, 2, true));
        assert_eq!(cell_at(-5., -5., 8.).column, 0);
    }

    #[test]
    fn chosen_colors_apply_and_a_programs_rgb_is_kept() {
        let mut chosen = theme::Appearance::DEFAULT;
        for (key, value) in [
            ("terminal.text", "010101"),
            ("terminal.background", "020202"),
            ("terminal.selection", "030303"),
            ("terminal.ansi2", "040404"),
            ("terminal.ansi12", "050505"),
        ] {
            assert!(chosen.set_color(key, value));
        }
        theme::set(chosen.clone());
        let style = |fg, bg| Style {
            fg,
            bg,
            ..Style::default()
        };
        assert_eq!(colors(Style::default()), (0x010101, None));
        assert_eq!(
            colors(style(Color::Indexed(2), Color::Indexed(12))),
            (0x040404, Some(0x050505))
        );
        assert_eq!(
            colors(style(Color::Rgb(9, 8, 7), Color::Rgb(1, 2, 3))),
            (0x090807, Some(0x010203))
        );
        let selected = Style {
            selected: true,
            ..Style::default()
        };
        assert_eq!(colors(selected), (0x010101, Some(0x030303)));
        // The cursor inverts until it has its own color.
        let cursor = Style {
            cursor: true,
            inverse: true,
            ..Style::default()
        };
        assert_eq!(colors(cursor), (0x020202, Some(0x010101)));
        assert!(chosen.set_color("terminal.cursor", "060606"));
        theme::set(chosen);
        assert_eq!(colors(cursor), (0x020202, Some(0x060606)));
        theme::set(theme::Appearance::DEFAULT);
    }

    #[test]
    fn the_text_of_a_run_is_split_at_the_cells_of_its_links() {
        let linked = [3..5, 8..20];
        assert_eq!(
            pieces("ab cd ef gh", 1, 11, &linked),
            [(2, false), (2, true), (3, false), (4, true)]
        );
        assert_eq!(pieces("plain", 0, 5, &[]), [(5, false)]);
        // A wide character takes two cells and is a run of its own.
        assert_eq!(pieces("漢", 4, 2, &linked), [(3, true)]);
    }

    #[test]
    fn a_link_takes_the_blue_of_the_terminal_unless_its_cell_has_a_background() {
        let blue = theme::terminal().ansi[12];
        let plain = Style::default();
        let colored = Style {
            fg: Color::Indexed(1),
            ..plain
        };
        assert_eq!(link_color(plain), Some(blue));
        assert_eq!(link_color(colored), Some(blue));
        let dim = Style { dim: true, ..plain };
        assert_eq!(link_color(dim), Some((blue >> 1) & 0x7f7f7f));
        let filled = Style {
            bg: Color::Indexed(4),
            ..plain
        };
        let inverse = Style {
            inverse: true,
            ..plain
        };
        assert_eq!(link_color(filled), None);
        assert_eq!(link_color(inverse), None);
    }

    #[test]
    fn the_palette_covers_the_cube_and_the_grays() {
        assert_eq!(indexed(1), ink::red());
        assert_eq!(indexed(16), 0x000000);
        assert_eq!(indexed(231), 0xffffff);
        assert_eq!(indexed(232), 0x080808);
        let style = Style {
            inverse: true,
            ..Style::default()
        };
        assert_eq!(colors(style), (ink::page(), Some(ink::text())));
    }
}
