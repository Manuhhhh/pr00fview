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
        agent::{Agent, Report},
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

    /// Whether the screen shows that the input line of `agent` is empty, so that Enter after
    /// a paste sends the paste alone. `None` when how it draws its input is not known.
    pub fn input_is_empty(&self, agent: Agent) -> Option<bool> {
        // As drawn by `claude` 2.1 and `codex` 0.180. Claude Code hides the cursor of the
        // terminal and draws its own; Codex hides it where its input takes no keys.
        let (glyph, own_cursor) = match agent {
            Agent::ClaudeCode => ('\u{276f}', true),
            Agent::Codex => ('\u{203a}', false),
            _ => return None,
        };
        Some(self.shows_empty_input(glyph, own_cursor))
    }

    /// The one shape that is empty: between two rules, a row with the glyph, a blank, the
    /// cursor and at most a dim placeholder. A draft of more rows has no rule right below,
    /// and a dialog or a panel writes something that is not dim.
    fn shows_empty_input(&self, glyph: char, own_cursor: bool) -> bool {
        let grid = self.term.grid();
        let cursor = grid.cursor.point;
        let row = cursor.line.0;
        if cursor.column != Column(2)
            || row < 1
            || row as usize + 1 >= self.term.screen_lines()
            || self.term.columns() < 3
            || !(own_cursor || self.term.mode().contains(TermMode::SHOW_CURSOR))
        {
            return false;
        }
        let rule = |line: i32| (0..2).all(|c| grid[Line(line)][Column(c)].c == '\u{2500}');
        let blank = |c: char| c == ' ' || c == '\u{a0}';
        let cell = |column: usize| &grid[cursor.line][Column(column)];
        if !rule(row - 1) || !rule(row + 1) || cell(0).c != glyph || !blank(cell(1).c) {
            return false;
        }
        let written: Vec<usize> = (2..self.term.columns())
            .filter(|c| !blank(cell(*c).c))
            .collect();
        let dim = |column: &usize| cell(*column).flags.contains(Flags::DIM);
        written.iter().all(|column| {
            // A drawn cursor is on the first letter of the placeholder, and need not be dim.
            dim(column)
                || own_cursor
                    && *column == 2
                    && cell(2).flags.contains(Flags::INVERSE)
                    && written.len() > 1
        })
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
        let wanted = match action {
            MouseAction::Drag => TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
            // Over the history the cell is not one of the program's screen.
            MouseAction::Move if self.term.grid().display_offset() != 0 => return None,
            MouseAction::Move => TermMode::MOUSE_MOTION,
            MouseAction::Press | MouseAction::Release => TermMode::MOUSE_MODE,
        };
        let button = match button {
            // No button held.
            _ if action == MouseAction::Move => 3,
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
        } + if alt { 8 } else { 0 }
            + if control { 16 } else { 0 }
            + if matches!(action, MouseAction::Drag | MouseAction::Move) {
                32
            } else {
                0
            };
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

    /// The screens of `claude` 2.1.357 and `codex` 0.180.0, as they wrote them to a terminal
    /// of 80 by 24: started with no network and throwaway settings, and nothing was sent.
    #[test]
    fn the_input_of_a_real_screen_is_empty_only_when_it_is() {
        macro_rules! captured {
            ($name:literal, $empty:literal) => {
                (
                    $name,
                    include_bytes!(concat!("../../tests/fixtures/prompts/", $name, ".ansi"))
                        .as_slice(),
                    $empty,
                )
            };
        }
        let screens = [
            captured!("claude-empty", true),
            captured!("claude-typed", false),
            captured!("claude-cleared", true),
            captured!("claude-rows", false),
            captured!("claude-rowscleared", true),
            captured!("claude-slash", false),
            captured!("codex-empty", true),
            captured!("codex-typed", false),
            captured!("codex-cleared", true),
            captured!("codex-rows", false),
            captured!("codex-rowscleared", true),
            captured!("codex-slash", false),
        ];
        for (name, bytes, empty) in screens {
            let agent = if name.starts_with("claude") {
                Agent::ClaudeCode
            } else {
                Agent::Codex
            };
            let mut emulator = Emulator::new(80, 24);
            emulator.feed(bytes);
            emulator.end_sync();
            assert_eq!(emulator.input_is_empty(agent), Some(empty), "{name}");
        }
    }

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
    fn only_an_input_line_with_nothing_but_a_dim_placeholder_is_empty() {
        let rule = "\u{2500}".repeat(20);
        // Rows between the rules, and where the cursor is in them.
        let shown = |agent, rows: &str, row: u16, column: u16| {
            let (glyph, cursor) = match agent {
                Agent::Codex => ("\x1b[1m\u{203a}\x1b[0m ", "\x1b[?25h"),
                _ => ("\u{276f}\u{a0}", "\x1b[?25l"),
            };
            let mut term = Emulator::new(40, 10);
            let screen = format!(
                "{rule}\r\n{glyph}{rows}\r\n{rule}\r\n  hints\x1b[{};{}H{cursor}",
                row + 2,
                column + 1
            );
            term.feed(screen.as_bytes());
            term.input_is_empty(agent)
        };
        for agent in [Agent::Codex, Agent::ClaudeCode] {
            let empty = |rows, row, column| shown(agent, rows, row, column) == Some(true);
            assert!(empty("", 0, 2), "{agent:?}");
            assert!(empty("\x1b[2mAsk anything\x1b[0m", 0, 2), "{agent:?}");
            // A draft, spaces, one letter with the cursor moved before it, a shell command.
            assert!(!empty("hello", 0, 7), "{agent:?}");
            assert!(!empty("hello", 0, 2), "{agent:?}");
            assert!(!empty("   ", 0, 5), "{agent:?}");
            assert!(!empty("\x1b[7mx\x1b[0m", 0, 2), "{agent:?}");
            assert!(!empty("[Image #1]", 0, 2), "{agent:?}");
            // More rows: below the cursor, above it, and a line continuation.
            assert!(!empty("\r\n  more", 0, 2), "{agent:?}");
            assert!(!empty("\r\n", 0, 2), "{agent:?}");
            assert!(!empty("ab\r\n  ", 1, 2), "{agent:?}");
            assert!(!empty("\\\r\n  ", 1, 2), "{agent:?}");
            // Grey that is not dim, as the panel of agents of Claude Code writes.
            assert!(!empty("\x1b[7md\x1b[0m\x1b[38;5;248mescribe\x1b[0m", 0, 2));
            // The cursor elsewhere, as in a search of the history.
            assert!(!empty("", 3, 10), "{agent:?}");
        }
        // Claude Code draws its cursor on the first letter of the placeholder.
        let drawn = "\x1b[7mT\x1b[0;2mry this\x1b[0m";
        assert_eq!(shown(Agent::ClaudeCode, drawn, 0, 2), Some(true));
        assert_eq!(shown(Agent::Codex, drawn, 0, 2), Some(false));
        // Another glyph, such as the one of its shell mode, or a choice with no rules.
        let mut term = Emulator::new(40, 10);
        term.feed("\u{276f} 1. Yes\r\n  2. No\x1b[1;3H".as_bytes());
        assert_eq!(term.input_is_empty(Agent::ClaudeCode), Some(false));
        assert_eq!(term.input_is_empty(Agent::OpenCode), None);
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
