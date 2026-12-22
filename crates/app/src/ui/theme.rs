//! The one place for the colors of the interface and the appearance the user can change.
//!
//! Fixed colors are constants. What the user may choose lives in [`Appearance`], read on the
//! GPUI thread by whatever draws, like the zoom, and stored as `name=value` lines.
use std::cell::Cell;

// Surfaces and lines of the interface.
pub const PAGE: u32 = 0x090909;
pub const PANEL: u32 = 0x101010;
pub const LINE: u32 = 0x2a2a2a;
pub const SELECTED: u32 = 0x222222;
pub const TEXT: u32 = 0xd4d4d4;
pub const WHITE: u32 = 0xf6f6f6;
pub const MUTED: u32 = 0x999999;
// State colors. They only reinforce the glyph and label; each reads at >= 4.5:1 on PAGE and PANEL.
pub const GREEN: u32 = 0x4ade80;
pub const AMBER: u32 = 0xfbbf24;
pub const RED: u32 = 0xf87171;
pub const BLUE: u32 = 0x60a5fa;
pub const SLATE: u32 = 0x94a3b8;
/// Behind a chosen segment, row or toggle.
pub const ACTIVE: u32 = 0x363636;
pub const HOVER: u32 = 0x303030;
pub const HOVER_STRONG: u32 = 0x404040;
pub const HOVER_SOFT: u32 = 0x292929;
pub const HOVER_FAINT: u32 = 0x191919;
pub const HOVER_ROW: u32 = 0x151515;
/// The track of a group of segments and of a heading.
pub const SEGMENTS: u32 = 0x171717;
pub const CARD: u32 = 0x0d0d0d;
/// A box slightly raised over the panel.
pub const RAISED: u32 = 0x161616;
pub const DISABLED: u32 = 0x606060;
pub const SWITCH_OFF: u32 = 0x505050;
/// The border of a control and of a window over the window.
pub const BORDER: u32 = 0x404040;
pub const SURFACE_EDGE: u32 = 0x414141;
/// Where a dragged entry may be dropped, and the entry itself.
pub const DROP_ROOT: u32 = 0x17263a;
pub const DROP: u32 = 0x1e3a5f;
pub const DRAGGED: u32 = 0x2b5288;
/// The letters of a name that match what was typed.
pub const MATCH: u32 = 0x75caff;
// Translucent, as RGBA.
pub const SCRIM: u32 = 0x000000b3;
pub const SHADE: u32 = 0x00000099;
pub const SHADE_LIGHT: u32 = 0x00000088;
pub const THUMB: u32 = 0xffffff48;
pub const THUMB_HELD: u32 = 0xffffff80;
/// Behind a comparison row that stands for nothing: a blank facing the other side, or a fold.
pub const BLANK_ROW: u32 = 0x8080800f;
/// Variables of a statement, apart from the verdict palette so a variable's color cannot be
/// mistaken for a change in proof status.
pub const VARIABLES: [u32; 8] = [
    0x82caff, 0xffbd87, 0xceabff, 0x79e1d2, 0xffda79, 0xff9fc7, 0xa6d693, 0xabbaff,
];

/// Name under which the appearance is stored.
pub const APPEARANCE: &str = "appearance";

/// Colors of the editor and of the other views of file text. `selection`, `added` and
/// `removed` are RGBA, the rest RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorColors {
    pub selection: u32,
    pub cursor: u32,
    pub line_number: u32,
    pub current_line: u32,
    /// Behind an added and a removed line.
    pub added: u32,
    pub removed: u32,
    /// Behind the text selected in the diff beside a terminal.
    pub diff_selection: u32,
}

/// Colors of the terminal. Colors a program asks for by RGB are never replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalColors {
    pub text: u32,
    pub background: u32,
    pub selection: u32,
    /// The 16 ANSI colors.
    pub ansi: [u32; 16],
}

/// Everything the user can change about how the window looks. The default is the designed look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Appearance {
    pub editor: EditorColors,
    pub terminal: TerminalColors,
}

impl Appearance {
    pub const DEFAULT: Self = Self {
        editor: EditorColors {
            selection: 0x3b82f640,
            cursor: WHITE,
            line_number: MUTED,
            current_line: SELECTED,
            added: 0x2ea0431c,
            removed: 0xf851491c,
            diff_selection: 0x264f78,
        },
        terminal: TerminalColors {
            text: TEXT,
            background: PAGE,
            selection: 0x264f78,
            ansi: [
                0x1d1f21, 0xf87171, 0x86efac, 0xfbbf24, 0x7aa2f7, 0xc792ea, 0x67d4e0, 0xd4d4d4,
                0x666666, 0xff9e9e, 0xb4f8c8, 0xfde68a, 0xa6c1ff, 0xddb6f2, 0xa0eaf2, 0xffffff,
            ],
        },
    };

    /// Every color with its stored name and how many hex digits it takes.
    fn colors(&mut self) -> Vec<(String, usize, &mut u32)> {
        let e = &mut self.editor;
        let t = &mut self.terminal;
        let mut all = vec![
            ("editor.selection".into(), 8, &mut e.selection),
            ("editor.cursor".into(), 6, &mut e.cursor),
            ("editor.line-number".into(), 6, &mut e.line_number),
            ("editor.current-line".into(), 6, &mut e.current_line),
            ("editor.added".into(), 8, &mut e.added),
            ("editor.removed".into(), 8, &mut e.removed),
            ("editor.diff-selection".into(), 6, &mut e.diff_selection),
            ("terminal.text".into(), 6, &mut t.text),
            ("terminal.background".into(), 6, &mut t.background),
            ("terminal.selection".into(), 6, &mut t.selection),
        ];
        all.extend(
            t.ansi
                .iter_mut()
                .enumerate()
                .map(|(i, color)| (format!("terminal.ansi{i}"), 6, color)),
        );
        all
    }

    /// Reads stored lines; a missing, unknown or unreadable one leaves the default.
    pub fn from_stored(stored: &str) -> Self {
        let mut read = Self::DEFAULT;
        for (name, value) in stored.lines().filter_map(|line| line.split_once('=')) {
            let value = value.trim();
            if let Some((_, digits, color)) = read.colors().into_iter().find(|c| c.0 == name.trim())
                && value.len() == digits
                && value.bytes().all(|b| b.is_ascii_hexdigit())
                && let Ok(parsed) = u32::from_str_radix(value, 16)
            {
                *color = parsed;
            }
        }
        read
    }

    /// The lines to store: only what differs from the default.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "written by the settings that change the appearance"
        )
    )]
    pub fn to_stored(mut self) -> String {
        let mut default = Self::DEFAULT;
        self.colors()
            .into_iter()
            .zip(default.colors())
            .filter(|(chosen, default)| *chosen.2 != *default.2)
            .map(|((name, digits, color), _)| format!("{name}={:0digits$x}", *color))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

thread_local! {
    /// Read and written on the GPUI thread only.
    static CURRENT: Cell<Appearance> = const { Cell::new(Appearance::DEFAULT) };
}

pub fn current() -> Appearance {
    CURRENT.get()
}

pub fn set(appearance: Appearance) {
    CURRENT.set(appearance);
}

pub fn editor() -> EditorColors {
    current().editor
}

pub fn terminal() -> TerminalColors {
    current().terminal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_look_stores_nothing_and_is_what_nothing_stored_means() {
        assert_eq!(Appearance::DEFAULT.to_stored(), "");
        assert_eq!(Appearance::from_stored(""), Appearance::DEFAULT);
    }

    #[test]
    fn a_chosen_color_is_stored_and_read_back() {
        let mut chosen = Appearance::DEFAULT;
        chosen.editor.selection = 0x00000010;
        chosen.terminal.ansi[15] = 0x000001;
        let stored = chosen.to_stored();
        assert_eq!(stored, "editor.selection=00000010\nterminal.ansi15=000001");
        assert_eq!(Appearance::from_stored(&stored), chosen);
    }

    #[test]
    fn what_cannot_be_read_leaves_the_default() {
        let stored = "editor.selection=123456\nterminal.text=+12345\nterminal.background=zzzzzz\n\
                      nonsense\nother.thing=000000\nterminal.selection=010203";
        let mut expected = Appearance::DEFAULT;
        expected.terminal.selection = 0x010203;
        assert_eq!(Appearance::from_stored(stored), expected);
    }
}
