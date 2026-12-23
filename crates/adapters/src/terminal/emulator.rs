//! `alacritty_terminal` behind the screen data the window draws. History is bounded.

use super::status::{self, Found, Scanner};
use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{Config, Term, TermMode, cell::Flags, viewport_to_point},
    vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Processor},
};
use pr00fview_core::{
    domain::{
        agent::Report,
        keys::{encode_mouse, encode_wheel},
        screen::{Color, Run, Screen, Style},
    },
    ports::terminal::{MouseAction, MouseButton, SelectPoint, Selecting},
};
use std::{
    sync::mpsc::{Receiver, Sender, channel},
    time::Instant,
};

pub const HISTORY_LINES: usize = 5000;

struct Size {
    columns: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// Keeps what the emulator wants to answer the program.
struct Replies(Sender<String>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        // Titles never rename a session, and programs cannot touch the clipboard.
        if let Event::PtyWrite(text) = event {
            let _ = self.0.send(text);
        }
    }
}

pub struct Emulator {
    term: Term<Replies>,
    parser: Processor,
    replies: Receiver<String>,
    answer: Sender<String>,
    status: Scanner,
}

fn size(columns: u16, rows: u16) -> Size {
    Size {
        columns: usize::from(columns.max(2)),
        rows: usize::from(rows.max(1)),
    }
}

impl Emulator {
    pub fn new(columns: u16, rows: u16) -> Self {
        let (send, replies) = channel();
        let config = Config {
            scrolling_history: HISTORY_LINES,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size(columns, rows), Replies(send.clone())),
            parser: Processor::new(),
            replies,
            answer: send,
            status: Scanner::default(),
        }
    }

    /// Draws the output and returns the program's status reports in it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Report> {
        let mut reports = Vec::new();
        let mut drawn = 0;
        for (end, found) in self.status.scan(bytes) {
            match found {
                // Answered in the order asked: programs close their questions with another.
                Found::Query => {
                    self.parser.advance(&mut self.term, &bytes[drawn..end]);
                    drawn = end;
                    let _ = self.answer.send(status::QUERY_REPLY.into());
                }
                Found::Report(report) => reports.push(report),
            }
        }
        self.parser.advance(&mut self.term, &bytes[drawn..]);
        reports
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        self.replies
            .try_iter()
            .flat_map(String::into_bytes)
            .collect()
    }

    /// When a synchronized update that never ended must be shown anyway.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    pub fn end_sync(&mut self) {
        self.parser.stop_sync(&mut self.term);
    }

    pub fn resize(&mut self, columns: u16, rows: u16) {
        self.term.resize(size(columns, rows));
    }

    pub fn app_cursor(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// A full-screen program without mouse support, where the wheel sends arrows.
    pub fn wheel_sends_arrows(&self) -> bool {
        let mode = self.term.mode();
        mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
            && !mode.intersects(TermMode::MOUSE_MODE)
    }

    /// The bytes for one wheel step at `at`, when the program captures the mouse.
    pub fn wheel_report(&self, up: bool, at: SelectPoint) -> Option<Vec<u8>> {
        let mode = self.term.mode();
        mode.intersects(TermMode::MOUSE_MODE)
            .then(|| encode_wheel(up, at.column, at.row, mode.contains(TermMode::SGR_MOUSE)))
    }

    /// The bytes for a button at `at`, when the program asked to hear of it.
    pub fn mouse_report(
        &self,
        button: MouseButton,
        action: MouseAction,
        at: SelectPoint,
        alt: bool,
        control: bool,
    ) -> Option<Vec<u8>> {
        let mode = self.term.mode();
        let wanted = if action == MouseAction::Drag {
            TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION
        } else {
            TermMode::MOUSE_MODE
        };
        let button = match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
        } + if alt { 8 } else { 0 }
            + if control { 16 } else { 0 }
            + if action == MouseAction::Drag { 32 } else { 0 };
        mode.intersects(wanted).then(|| {
            encode_mouse(
                button,
                action == MouseAction::Release,
                at.column,
                at.row,
                mode.contains(TermMode::SGR_MOUSE),
            )
        })
    }

    /// Positive goes back into history.
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    /// Typing returns to the prompt and drops the selection. True when that changes what
    /// is shown.
    pub fn follow_input(&mut self) -> bool {
        let moved = self.term.selection.take().is_some() || self.term.grid().display_offset() != 0;
        self.term.scroll_display(Scroll::Bottom);
        moved
    }

    fn point(&self, at: SelectPoint) -> (Point, Side) {
        let row = usize::from(at.row).min(self.term.screen_lines() - 1);
        let column = usize::from(at.column).min(self.term.columns() - 1);
        let point = viewport_to_point(
            self.term.grid().display_offset(),
            Point::new(row, Column(column)),
        );
        let side = if at.right_half {
            Side::Right
        } else {
            Side::Left
        };
        (point, side)
    }

    pub fn select(&mut self, selecting: Selecting) {
        match selecting {
            Selecting::Start(at, clicks) => {
                let kind = match clicks {
                    0 | 1 => SelectionType::Simple,
                    2 => SelectionType::Semantic,
                    _ => SelectionType::Lines,
                };
                let (point, side) = self.point(at);
                self.term.selection = Some(Selection::new(kind, point, side));
            }
            Selecting::Extend(at) => {
                let (point, side) = self.point(at);
                if let Some(selection) = &mut self.term.selection {
                    selection.update(point, side);
                }
            }
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string().filter(|s| !s.is_empty())
    }

    pub fn screen(&self) -> Screen {
        let content = self.term.renderable_content();
        let offset = content.display_offset;
        let cursor = (content.cursor.shape != CursorShape::Hidden).then_some(content.cursor.point);
        let grid = self.term.grid();
        let (columns, rows) = (self.term.columns(), self.term.screen_lines());
        let lines = (0..rows)
            .map(|row| {
                let line = Line(row as i32 - offset as i32);
                let mut runs: Vec<Run> = Vec::new();
                for column in 0..columns {
                    let point = Point::new(line, Column(column));
                    let cell = &grid[point];
                    if cell
                        .flags
                        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                    {
                        continue;
                    }
                    let wide = cell.flags.contains(Flags::WIDE_CHAR);
                    let style = Style {
                        fg: color(cell.fg),
                        bg: color(cell.bg),
                        bold: cell.flags.contains(Flags::BOLD),
                        italic: cell.flags.contains(Flags::ITALIC),
                        underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                        strike: cell.flags.contains(Flags::STRIKEOUT),
                        dim: cell.flags.contains(Flags::DIM),
                        inverse: cell.flags.contains(Flags::INVERSE) != (cursor == Some(point)),
                        selected: content.selection.is_some_and(|s| s.contains(point)),
                        cursor: cursor == Some(point),
                    };
                    let blank = cell.c == ' ' || cell.flags.contains(Flags::HIDDEN);
                    if blank && style == Style::default() {
                        continue;
                    }
                    let mut text = String::from(if blank { ' ' } else { cell.c });
                    text.extend(cell.zerowidth().into_iter().flatten());
                    let cells = if wide { 2 } else { 1 };
                    match runs.last_mut() {
                        // Only single-width characters share a run, so columns stay exact.
                        Some(run)
                            if !wide
                                && run.style == style
                                && usize::from(run.column + run.cells) == column
                                && usize::from(run.cells) == run.text.chars().count() =>
                        {
                            run.text.push_str(&text);
                            run.cells += cells;
                        }
                        _ => runs.push(Run {
                            column: column as u16,
                            cells,
                            text,
                            style,
                        }),
                    }
                }
                runs
            })
            .collect();
        Screen {
            mouse: self.term.mode().intersects(TermMode::MOUSE_MODE),
            // The service knows the processes; this only knows their output.
            cwd: None,
            columns: columns as u16,
            rows: rows as u16,
            lines,
            scrolled: offset,
            history: grid.history_size(),
        }
    }
}

fn color(color: AnsiColor) -> Color {
    match color {
        AnsiColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        AnsiColor::Indexed(index) => Color::Indexed(index),
        AnsiColor::Named(named) => match named {
            NamedColor::Foreground
            | NamedColor::Background
            | NamedColor::Cursor
            | NamedColor::BrightForeground
            | NamedColor::DimForeground => Color::Default,
            NamedColor::DimBlack => Color::Indexed(0),
            NamedColor::DimRed => Color::Indexed(1),
            NamedColor::DimGreen => Color::Indexed(2),
            NamedColor::DimYellow => Color::Indexed(3),
            NamedColor::DimBlue => Color::Indexed(4),
            NamedColor::DimMagenta => Color::Indexed(5),
            NamedColor::DimCyan => Color::Indexed(6),
            NamedColor::DimWhite => Color::Indexed(7),
            named => Color::Indexed(named as u8),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(column: u16, row: u16, right_half: bool) -> SelectPoint {
        SelectPoint {
            column,
            row,
            right_half,
        }
    }

    #[test]
    fn colors_bold_unicode_wide_characters_and_the_cursor_reach_the_screen() {
        let mut term = Emulator::new(20, 3);
        term.feed("\x1b[1;31mred\x1b[0m ñ 漢x\r\n\x1b[48;2;1;2;3m!".as_bytes());
        let screen = term.screen();

        assert_eq!(screen.text(), "red ñ 漢x\n!\n\n");
        let red = &screen.lines[0][0];
        assert_eq!(
            (red.text.as_str(), red.style.fg),
            ("red", Color::Indexed(1))
        );
        assert!(red.style.bold);
        let wide = screen.lines[0].iter().find(|r| r.text == "漢").unwrap();
        assert_eq!((wide.column, wide.cells), (6, 2));
        let after = screen.lines[0].iter().find(|r| r.text == "x").unwrap();
        assert_eq!(after.column, 8);
        assert_eq!(screen.lines[1][0].style.bg, Color::Rgb(1, 2, 3));
        // The cursor is the inverted blank after `!`.
        let cursor = &screen.lines[1][1];
        assert_eq!((cursor.column, cursor.style.inverse), (1, true));
        assert!(cursor.style.cursor && !screen.lines[1][0].style.cursor);
    }

    #[test]
    fn a_sequence_split_across_frames_and_the_alternate_screen_work() {
        let mut term = Emulator::new(20, 3);
        for chunk in b"main\x1b[?1049h\x1b[Halt\x1b[?1h\x1b[?2004h".chunks(3) {
            term.feed(chunk);
        }
        assert!(term.screen().text().starts_with("alt"));
        assert!(term.app_cursor() && term.bracketed_paste() && term.wheel_sends_arrows());

        term.feed(b"\x1b[?1049l");
        assert!(term.screen().text().starts_with("main"));
        assert!(!term.wheel_sends_arrows());
    }

    #[test]
    fn scrolling_shows_history_and_typing_returns_to_the_prompt() {
        let mut term = Emulator::new(10, 2);
        term.feed(b"one\r\ntwo\r\nthree");
        term.scroll(5);
        assert_eq!(term.screen().text(), "one\ntwo\n");
        assert_eq!(term.screen().scrolled, 1);
        assert_eq!(term.screen().history, 1);
        // A full-screen program has nothing to scroll back to.
        term.feed(b"\x1b[?1049h");
        assert_eq!(term.screen().history, 0);
        term.feed(b"\x1b[?1049l");
        term.follow_input();
        assert_eq!(term.screen().text(), "two\nthree\n");
    }

    #[test]
    fn a_dragged_selection_is_marked_and_copied_and_resizing_keeps_the_text() {
        let mut term = Emulator::new(20, 3);
        term.feed(b"copy this text");
        term.select(Selecting::Start(at(0, 0, false), 1));
        term.select(Selecting::Extend(at(3, 0, true)));
        assert_eq!(term.selected_text().as_deref(), Some("copy"));
        assert!(term.screen().lines[0][0].style.selected);

        term.select(Selecting::Start(at(6, 0, false), 2));
        assert_eq!(term.selected_text().as_deref(), Some("this"));

        term.resize(40, 5);
        assert!(term.screen().text().starts_with("copy this text"));
        assert_eq!(term.screen().columns, 40);
    }

    #[test]
    fn replies_to_the_program_are_collected() {
        let mut term = Emulator::new(10, 2);
        term.feed(b"\x1b[6n");
        assert_eq!(term.take_replies(), b"\x1b[1;1R");
        assert!(term.take_replies().is_empty());

        // The status question is answered before the one that closes it.
        let reports = term.feed(b"\x1b]7501;?\x1b\\\x1b[6n\x1b]7501;state=idle\x07");
        assert_eq!(reports.len(), 1);
        let expected = [status::QUERY_REPLY.as_bytes(), b"\x1b[1;1R"].concat();
        assert_eq!(term.take_replies(), expected);
        assert_eq!(term.screen().text(), "\n\n");
    }
}
