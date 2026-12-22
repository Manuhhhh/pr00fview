//! The one place for the colors of the interface and the appearance the user can change.
//!
//! Fixed colors are constants. What the user may choose lives in [`Appearance`], read on the
//! GPUI thread by whatever draws, like the zoom, and stored as `name=value` lines.
use gpui::SharedString;
use std::cell::RefCell;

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

// Sizes and line heights, in designed pixels before the zoom.
pub const DEFAULT_SIZE: u16 = 13;
pub const MIN_SIZE: u16 = 8;
pub const MAX_SIZE: u16 = 32;
/// The line height is the size plus this much, so a bigger font keeps its spacing.
pub const MIN_LEADING: u16 = 2;
pub const MAX_LEADING: u16 = 24;
const TEXT_LEADING: u16 = 10;
const TERMINAL_LEADING: u16 = 5;

/// Which of the two monospace faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// File text: the editor, comparisons, patches and statements.
    Text,
    Terminal,
}

/// The font chosen for a face; no family is the window's default monospace one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typeface {
    pub family: Option<String>,
    pub size: u16,
    pub leading: u16,
}

impl Typeface {
    pub const TEXT: Self = Self::new(TEXT_LEADING);
    pub const TERMINAL: Self = Self::new(TERMINAL_LEADING);

    const fn new(leading: u16) -> Self {
        Self {
            family: None,
            size: DEFAULT_SIZE,
            leading,
        }
    }

    pub fn line(&self) -> u16 {
        self.size + self.leading
    }
}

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appearance {
    pub text: Typeface,
    pub terminal_face: Typeface,
    pub editor: EditorColors,
    pub terminal: TerminalColors,
}

impl Appearance {
    pub const DEFAULT: Self = Self {
        text: Typeface::TEXT,
        terminal_face: Typeface::TERMINAL,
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

    pub fn face(&self, face: Face) -> &Typeface {
        match face {
            Face::Text => &self.text,
            Face::Terminal => &self.terminal_face,
        }
    }

    pub fn face_mut(&mut self, face: Face) -> &mut Typeface {
        match face {
            Face::Text => &mut self.text,
            Face::Terminal => &mut self.terminal_face,
        }
    }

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
            let (name, value) = (name.trim(), value.trim());
            read.read_face(name, value);
            if let Some((_, digits, color)) = read.colors().into_iter().find(|c| c.0 == name)
                && value.len() == digits
                && value.bytes().all(|b| b.is_ascii_hexdigit())
                && let Ok(parsed) = u32::from_str_radix(value, 16)
            {
                *color = parsed;
            }
        }
        read
    }

    fn read_face(&mut self, name: &str, value: &str) {
        let Some((face, what)) = name.split_once('.') else {
            return;
        };
        let face = match face {
            "text" => &mut self.text,
            "terminal" => &mut self.terminal_face,
            _ => return,
        };
        match (what, value.parse::<u16>()) {
            ("family", _) if !value.is_empty() => face.family = Some(value.into()),
            ("size", Ok(size)) => face.size = size.clamp(MIN_SIZE, MAX_SIZE),
            ("leading", Ok(leading)) => face.leading = leading.clamp(MIN_LEADING, MAX_LEADING),
            _ => {}
        }
    }

    /// The lines to store: only what differs from the default.
    pub fn to_stored(&self) -> String {
        let mut lines = Vec::new();
        for (name, face, default) in [
            ("text", &self.text, Typeface::TEXT),
            ("terminal", &self.terminal_face, Typeface::TERMINAL),
        ] {
            if let Some(family) = &face.family {
                lines.push(format!("{name}.family={family}"));
            }
            if face.size != default.size {
                lines.push(format!("{name}.size={}", face.size));
            }
            if face.leading != default.leading {
                lines.push(format!("{name}.leading={}", face.leading));
            }
        }
        let (mut chosen, mut default) = (self.clone(), Self::DEFAULT);
        lines.extend(
            chosen
                .colors()
                .into_iter()
                .zip(default.colors())
                .filter(|(chosen, default)| *chosen.2 != *default.2)
                .map(|((name, digits, color), _)| format!("{name}={:0digits$x}", *color)),
        );
        lines.join("\n")
    }
}

thread_local! {
    /// Read and written on the GPUI thread only.
    static CURRENT: RefCell<Appearance> = const { RefCell::new(Appearance::DEFAULT) };
    /// The installed font families; empty while unknown.
    static INSTALLED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn current() -> Appearance {
    CURRENT.with_borrow(Appearance::clone)
}

pub fn set(appearance: Appearance) {
    CURRENT.set(appearance);
}

pub fn editor() -> EditorColors {
    CURRENT.with_borrow(|a| a.editor)
}

pub fn terminal() -> TerminalColors {
    CURRENT.with_borrow(|a| a.terminal)
}

pub fn terminal_face() -> Typeface {
    CURRENT.with_borrow(|a| a.terminal_face.clone())
}

pub fn set_installed(families: Vec<String>) {
    INSTALLED.set(families);
}

pub fn installed() -> Vec<String> {
    INSTALLED.with_borrow(Vec::clone)
}

/// The chosen family of `face` when it is not installed.
pub fn missing(face: Face) -> Option<String> {
    let family = CURRENT.with_borrow(|a| a.face(face).family.clone())?;
    INSTALLED
        .with_borrow(|all| !all.is_empty() && !all.contains(&family))
        .then_some(family)
}

/// The family to draw `face` with: the chosen one if installed, else `default`.
pub fn family(face: Face, default: &'static str) -> SharedString {
    match CURRENT.with_borrow(|a| a.face(face).family.clone()) {
        Some(family) if missing(face).is_none() => family.into(),
        _ => default.into(),
    }
}

/// A text size designed for the default font, at the chosen one.
pub fn text_size(designed: f32) -> f32 {
    designed * f32::from(CURRENT.with_borrow(|a| a.text.size)) / f32::from(Typeface::TEXT.size)
}

/// A line height of file text designed for the default font, at the chosen one.
pub fn text_line(designed: f32) -> f32 {
    designed * f32::from(CURRENT.with_borrow(|a| a.text.line())) / f32::from(Typeface::TEXT.line())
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

    #[test]
    fn a_chosen_typeface_is_stored_and_read_back() {
        let mut chosen = Appearance::DEFAULT;
        chosen.text.family = Some("Fira Code".into());
        chosen.text.size = 16;
        chosen.terminal_face.leading = 8;
        let stored = chosen.to_stored();
        assert_eq!(
            stored,
            "text.family=Fira Code\ntext.size=16\nterminal.leading=8"
        );
        assert_eq!(Appearance::from_stored(&stored), chosen);
    }

    #[test]
    fn a_stored_size_is_bounded_and_garbage_is_the_default() {
        let read = Appearance::from_stored("text.size=900\nterminal.size=big\ntext.leading=0");
        assert_eq!(read.text.size, MAX_SIZE);
        assert_eq!(read.text.leading, MIN_LEADING);
        assert_eq!(read.terminal_face.size, 13);
        assert_eq!(Appearance::from_stored("text.family= ").text.family, None);
    }

    #[test]
    fn the_default_faces_are_the_designed_look_and_the_rest_scales_with_them() {
        set(Appearance::DEFAULT);
        assert_eq!(
            (text_size(12.), text_line(23.), text_line(21.)),
            (12., 23., 21.)
        );
        assert_eq!(terminal_face().line(), 18);
        let mut bigger = Appearance::DEFAULT;
        bigger.text.size = 26;
        set(bigger);
        assert_eq!(text_size(12.), 24.);
        assert_eq!(text_line(23.), 36.);
        set(Appearance::DEFAULT);
    }

    #[test]
    fn a_font_that_is_not_installed_falls_back_and_says_so() {
        let mut chosen = Appearance::DEFAULT;
        chosen.text.family = Some("Gone Mono".into());
        set(chosen);
        set_installed(vec!["Here Mono".into()]);
        assert_eq!(family(Face::Text, "Here Mono"), "Here Mono");
        assert_eq!(missing(Face::Text).as_deref(), Some("Gone Mono"));
        assert_eq!(missing(Face::Terminal), None);
        set_installed(vec!["Gone Mono".into()]);
        assert_eq!(family(Face::Text, "Here Mono"), "Gone Mono");
        assert_eq!(missing(Face::Text), None);
        set_installed(Vec::new());
        set(Appearance::DEFAULT);
    }
}
