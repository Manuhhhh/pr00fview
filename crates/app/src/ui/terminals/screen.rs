//! Draws the emulator's grid and turns the pointer into cells.
use super::*;
use crate::ui::theme::ink;
use crate::ui::theme::{self, Face};
use gpui::{
    BorderStyle, Bounds, Corners, Edges, Font, FontStyle, MouseButton, Pixels, Point, ScrollEvent,
    TextAlign, TextRun, canvas, fill, font, point, quad,
};
use pr00fview_core::{
    domain::screen::{Color, Run, Style},
    ports::terminal::{SelectPoint, Selecting},
};
use std::{cell::Cell, rc::Rc};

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

    fn run(&self, run: &Run, row: f32, mono: &Font, window: &mut Window, cx: &mut App) {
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
        let style = TextRun {
            len: text.len(),
            font,
            color: rgb(fg).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(
            text.into(),
            zpx(font_size()),
            &[style],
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
        let sliding = self.terminals.diff.sliding;
        let screen = self.terminals.screen.as_ref().map(|s| s.1.clone());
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
                        painter.run(run, row as f32, &mono, window, cx);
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &gpui::MouseDownEvent, w, cx| {
                    w.focus(&focus, cx);
                    v.terminals.diff.clear_selection();
                    v.terminals.surface.selecting = true;
                    let at = v.pointed_cell(e.position);
                    v.terminals
                        .command(Command::Select(Selecting::Start(at, e.click_count)));
                }),
            )
            .on_mouse_move(cx.listener(|v, e: &gpui::MouseMoveEvent, _, _| {
                if v.terminals.surface.selecting && e.pressed_button == Some(MouseButton::Left) {
                    let at = v.pointed_cell(e.position);
                    v.terminals.command(Command::Select(Selecting::Extend(at)));
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _, _, _| v.terminals.surface.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _, _, _| v.terminals.surface.selecting = false),
            )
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
