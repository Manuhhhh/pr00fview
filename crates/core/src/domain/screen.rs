//! What an emulated terminal shows, ready to draw. Plain data.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Color {
    /// The window's own foreground or background.
    #[default]
    Default,
    /// One of the 256 terminal colors.
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub dim: bool,
    /// Foreground and background swap, as the cursor does.
    pub inverse: bool,
    pub selected: bool,
    /// The cursor is on this cell; `inverse` already draws it.
    pub cursor: bool,
}

/// Neighboring cells with one style. A wide character is a run of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub column: u16,
    /// Cells the run covers.
    pub cells: u16,
    pub text: String,
    pub style: Style,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub columns: u16,
    pub rows: u16,
    /// One entry per row, top first. Blank cells with the default style are left out.
    pub lines: Vec<Vec<Run>>,
    /// Lines scrolled back into history.
    pub scrolled: usize,
    /// Lines kept above the screen; none on the alternate screen.
    pub history: usize,
    /// The program on screen captures the mouse.
    pub mouse: bool,
    /// The folder of the program in front, where the relative paths it prints start.
    pub cwd: Option<std::path::PathBuf>,
}

impl Screen {
    /// A row cell by cell, with `'\0'` in the second half of a wide character.
    pub fn row_cells(&self, row: usize) -> Vec<char> {
        let mut cells = Vec::new();
        for run in self.lines.get(row).into_iter().flatten() {
            cells.resize(usize::from(run.column), ' ');
            let wide = usize::from(run.cells) > run.text.chars().count();
            for c in run.text.chars() {
                cells.push(c);
                if wide {
                    cells.push('\0');
                }
            }
        }
        cells
    }

    /// The visible text, one line per row without trailing blanks.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            let start = out.len();
            let mut column = 0;
            for run in line {
                out.extend(std::iter::repeat_n(' ', usize::from(run.column - column)));
                out.push_str(&run.text);
                column = run.column + run.cells;
            }
            out.truncate(start + out[start..].trim_end().len());
            out.push('\n');
        }
        out
    }
}
