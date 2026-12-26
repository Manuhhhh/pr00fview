//! The one place for the colors of the interface and the appearance the user can change.
//!
//! Fixed colors are constants. What the user may choose lives in [`Appearance`], read on the
//! GPUI thread by whatever draws, like the zoom, and stored as `name=value` lines.
use gpui::{HighlightStyle, Hsla, SharedString, rgb};
use pr00fview_core::domain::crop::{self, Crop};
use pr00fview_core::domain::palette::Palette;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ops::Range,
};

// Surfaces and lines of the interface.
const PAGE: u32 = 0x090909;
const PANEL: u32 = 0x101010;
const LINE: u32 = 0x2a2a2a;
const SELECTED: u32 = 0x222222;
const TEXT: u32 = 0xd4d4d4;
const WHITE: u32 = 0xf6f6f6;
const MUTED: u32 = 0x999999;
// State colors. They only reinforce the glyph and label; each reads at >= 4.5:1 on PAGE and PANEL.
const GREEN: u32 = 0x4ade80;
const AMBER: u32 = 0xfbbf24;
const RED: u32 = 0xf87171;
const BLUE: u32 = 0x60a5fa;
const SLATE: u32 = 0x94a3b8;
/// Behind a chosen segment, row or toggle.
const ACTIVE: u32 = 0x363636;
const HOVER: u32 = 0x303030;
const HOVER_STRONG: u32 = 0x404040;
const HOVER_SOFT: u32 = 0x292929;
const HOVER_FAINT: u32 = 0x191919;
const HOVER_ROW: u32 = 0x151515;
/// The track of a group of segments and of a heading.
const SEGMENTS: u32 = 0x171717;
const CARD: u32 = 0x0d0d0d;
/// A box slightly raised over the panel.
const RAISED: u32 = 0x161616;
const DISABLED: u32 = 0x606060;
const SWITCH_OFF: u32 = 0x505050;
/// The border of a control and of a window over the window.
const BORDER: u32 = 0x404040;
const SURFACE_EDGE: u32 = 0x414141;
/// Where a dragged entry may be dropped, and the entry itself.
const DROP_ROOT: u32 = 0x17263a;
const DROP: u32 = 0x1e3a5f;
const DRAGGED: u32 = 0x2b5288;
/// The letters of a name that match what was typed.
const MATCH: u32 = 0x75caff;
/// The marks along the scrollbar of a file: what is selected, what Ctrl+F finds and what the
/// search of the project finds.
const MARK_SELECTION: u32 = 0x4cc9f0;
const MARK_FIND: u32 = 0xffb020;
const MARK_PROJECT: u32 = 0xc77dff;
// Translucent, as RGBA.
const SCRIM: u32 = 0x000000b3;
const SHADE: u32 = 0x00000099;
const SHADE_LIGHT: u32 = 0x00000088;
const THUMB: u32 = 0xffffff48;
const THUMB_HELD: u32 = 0xffffff80;
/// Behind a comparison row that stands for nothing: a blank facing the other side, or a fold.
const BLANK_ROW: u32 = 0x8080800f;
/// Variables of a statement, apart from the verdict palette so a variable's color cannot be
/// mistaken for a change in proof status.
const VARIABLES: [u32; 8] = [
    0x82caff, 0xffbd87, 0xceabff, 0x79e1d2, 0xffda79, 0xff9fc7, 0xa6d693, 0xabbaff,
];

/// The colors of the interface by role, as the chosen palette gives them.
macro_rules! roles {
    ($($role:ident $key:literal $designed:ident,)*) => {
        #[allow(non_camel_case_types)]
        enum Role { $($role,)* }

        /// The name a palette gives each role, and the designed color.
        const ROLES: [(&str, u32); [$($key),*].len()] = [$(($key, $designed),)*];

        pub mod ink {
            use super::{Role, VARIABLE_COLORS, ROLE_COLORS};
            $(pub fn $role() -> u32 {
                ROLE_COLORS.with_borrow(|c| c[Role::$role as usize])
            })*
            pub fn variables() -> [u32; 8] {
                VARIABLE_COLORS.get()
            }
        }
    };
}

roles! {
    page "page" PAGE,
    panel "panel" PANEL,
    line "line" LINE,
    selected "selected" SELECTED,
    text "text" TEXT,
    white "white" WHITE,
    muted "muted" MUTED,
    green "green" GREEN,
    amber "amber" AMBER,
    red "red" RED,
    blue "blue" BLUE,
    slate "slate" SLATE,
    active "active" ACTIVE,
    hover "hover" HOVER,
    hover_strong "hover-strong" HOVER_STRONG,
    hover_soft "hover-soft" HOVER_SOFT,
    hover_faint "hover-faint" HOVER_FAINT,
    hover_row "hover-row" HOVER_ROW,
    segments "segments" SEGMENTS,
    card "card" CARD,
    raised "raised" RAISED,
    disabled "disabled" DISABLED,
    switch_off "switch-off" SWITCH_OFF,
    border "border" BORDER,
    surface_edge "surface-edge" SURFACE_EDGE,
    drop_root "drop-root" DROP_ROOT,
    drop_over "drop-over" DROP,
    dragged "dragged" DRAGGED,
    matched "matched" MATCH,
    mark_selection "mark-selection" MARK_SELECTION,
    mark_find "mark-find" MARK_FIND,
    mark_project "mark-project" MARK_PROJECT,
    scrim "scrim" SCRIM,
    shade "shade" SHADE,
    shade_light "shade-light" SHADE_LIGHT,
    thumb "thumb" THUMB,
    thumb_held "thumb-held" THUMB_HELD,
    blank_row "blank-row" BLANK_ROW,
}

thread_local! {
    /// Read and written on the GPUI thread only, like the appearance.
    static ROLE_COLORS: RefCell<[u32; ROLES.len()]> = RefCell::new(ROLES.map(|role| role.1));
    static VARIABLE_COLORS: Cell<[u32; 8]> = const { Cell::new(VARIABLES) };
}

/// Name under which the chosen palette is stored; empty is the designed one.
pub const PALETTE: &str = "palette";
/// Roles drawn over others, so their colors carry transparency.
const TRANSLUCENT: [&str; 6] = [
    "scrim",
    "shade",
    "shade-light",
    "thumb",
    "thumb-held",
    "blank-row",
];
/// Roles that report evidence: kept visible on the page whatever a palette says.
const STATES: [&str; 5] = ["green", "amber", "red", "blue", "slate"];

/// The installed palettes, and the one that was chosen.
#[derive(Default)]
struct Palettes {
    installed: Vec<Palette>,
    /// Made by the user, who can delete them.
    custom: Vec<Palette>,
    chosen: Option<String>,
}

thread_local! {
    static PALETTES: RefCell<Palettes> = RefCell::default();
    /// The look with nothing chosen by hand: the designed one as the palette recolors it.
    static BASE: RefCell<Appearance> = const { RefCell::new(Appearance::DEFAULT) };
}

pub fn base() -> Appearance {
    BASE.with_borrow(Appearance::clone)
}

/// Sets the installed palettes and returns what in them means nothing.
pub fn set_palettes(palettes: Vec<Palette>) -> Vec<String> {
    let mut problems = Vec::new();
    for palette in &palettes {
        for (key, value) in &palette.colors {
            let (mut roles, mut variables) = (ROLES.map(|r| r.1), VARIABLES);
            let mut look = Appearance::DEFAULT;
            if !recolor(&mut roles, &mut variables, &mut look, key, value) {
                problems.push(format!(
                    "palette {}: {key}={value} is not a color of the interface",
                    palette.name
                ));
            }
        }
    }
    PALETTES.with_borrow_mut(|p| p.installed = palettes);
    problems
}

/// The names of the installed palettes, and the chosen one, installed or not.
pub fn palettes() -> (Vec<String>, Option<String>) {
    PALETTES.with_borrow(|p| {
        let all = p.installed.iter().chain(&p.custom);
        let names = all.map(|p| p.name.clone()).collect();
        (names, p.chosen.clone())
    })
}

/// Name under which the user's palettes are stored.
pub const CUSTOM_PALETTES: &str = "custom-palettes";

/// Name under which the choice of high contrast is stored.
pub const HIGH_CONTRAST: &str = "high-contrast";

thread_local! {
    static STRONG: Cell<bool> = const { Cell::new(false) };
}

pub fn high_contrast() -> bool {
    STRONG.get()
}

/// Takes effect when the palette is chosen again.
pub fn set_high_contrast(on: bool) {
    STRONG.set(on);
}

/// `color` taken `percent` of the way to `to`.
fn toward(color: u32, to: u32, percent: u32) -> u32 {
    let part = |shift: u32| {
        let (a, b) = ((color >> shift) & 0xff, (to >> shift) & 0xff);
        (a * (100 - percent) + b * percent) / 100
    };
    part(16) << 16 | part(8) << 8 | part(0)
}

/// Black or white, whichever reads better on `page`.
fn strongest(page: u32) -> u32 {
    if contrast(0xffffff, page) >= contrast(0, page) {
        0xffffff
    } else {
        0
    }
}

pub fn is_custom(name: &str) -> bool {
    PALETTES.with_borrow(|p| p.custom.iter().any(|p| p.name == name))
}

/// Why a palette cannot be saved under a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Taken,
}

/// Keeps what is on screen as a new palette: the chosen one with the colors chosen by
/// hand on top. Returns the name it was saved under.
pub fn add_custom(name: &str) -> Result<String, NameError> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim().to_owned();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    let lower = name.to_lowercase();
    if palettes().0.iter().any(|n| n.to_lowercase() == lower) {
        return Err(NameError::Taken);
    }
    let (mut look, mut base) = (current(), base());
    PALETTES.with_borrow_mut(|p| {
        let chosen = p.installed.iter().chain(&p.custom);
        let mut colors: BTreeMap<String, String> = chosen
            .filter(|c| Some(&c.name) == p.chosen.as_ref())
            .flat_map(|c| c.colors.clone())
            .collect();
        for ((key, digits, color), plain) in look.colors().into_iter().zip(base.colors()) {
            if *color != *plain.2 {
                colors.insert(key, format!("{:0digits$x}", *color));
            }
        }
        let colors = colors.into_iter().collect();
        p.custom.push(Palette {
            name: name.clone(),
            colors,
        });
    });
    Ok(name)
}

pub fn remove_custom(name: &str) {
    PALETTES.with_borrow_mut(|p| p.custom.retain(|p| p.name != name));
}

/// The user's palettes as stored: a `[name]` line followed by its `key=color` lines.
pub fn custom_to_stored() -> String {
    PALETTES.with_borrow(|p| {
        let mut lines = Vec::new();
        for palette in &p.custom {
            lines.push(format!("[{}]", palette.name));
            lines.extend(palette.colors.iter().map(|(k, v)| format!("{k}={v}")));
        }
        lines.join("\n")
    })
}

pub fn load_custom(stored: &str) {
    let mut custom: Vec<Palette> = Vec::new();
    for line in stored.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            custom.push(Palette {
                name: name.to_owned(),
                colors: Vec::new(),
            });
        } else if let (Some(palette), Some((key, value))) =
            (custom.last_mut(), line.split_once('='))
        {
            palette.colors.push((key.to_owned(), value.to_owned()));
        }
    }
    PALETTES.with_borrow_mut(|p| p.custom = custom);
}

/// Draws with the palette `name`; the designed one when there is none or it is gone. The
/// colors chosen by hand stay on top: set the appearance again from what is stored.
pub fn choose_palette(name: Option<&str>) {
    let chosen = name.filter(|n| !n.is_empty()).map(str::to_owned);
    let found = PALETTES.with_borrow_mut(|p| {
        p.chosen = chosen.clone();
        p.installed
            .iter()
            .chain(&p.custom)
            .find(|p| Some(&p.name) == chosen.as_ref())
            .cloned()
    });
    let colors = found.map(|p| p.colors).unwrap_or_default();
    let (roles, variables, base) = resolve(&colors, high_contrast());
    ROLE_COLORS.set(roles);
    VARIABLE_COLORS.set(variables);
    BASE.set(base);
}

/// The colors of the interface, the variables and the look that `colors` give.
fn resolve(
    colors: &[(String, String)],
    strong: bool,
) -> ([u32; ROLES.len()], [u32; 8], Appearance) {
    let mut roles = ROLES.map(|r| r.1);
    let mut variables = VARIABLES;
    let mut ignored = Appearance::DEFAULT;
    // Roles first: the editor and the terminal start from them.
    for (key, value) in colors {
        recolor(&mut roles, &mut variables, &mut ignored, key, value);
    }
    let strong = strong.then(|| strongest(roles[Role::page as usize]));
    if let Some(ink) = strong {
        for (role, percent) in [
            (Role::text, 100),
            (Role::white, 100),
            (Role::muted, 70),
            (Role::line, 55),
            (Role::border, 60),
        ] {
            let color = &mut roles[role as usize];
            *color = toward(*color, ink, percent);
        }
    }
    let role = |role: Role| roles[role as usize];
    let page = role(Role::page);
    let mut base = Appearance::DEFAULT;
    base.editor.background = page;
    base.editor.text = role(Role::text);
    base.editor.cursor = role(Role::white);
    base.editor.line_number = role(Role::muted);
    base.editor.current_line = role(Role::selected);
    base.terminal.background = page;
    base.terminal.text = role(Role::text);
    for (key, value) in colors {
        recolor(
            &mut roles.clone(),
            &mut variables.clone(),
            &mut base,
            key,
            value,
        );
    }
    if let Some(ink) = strong {
        for color in &mut base.editor.syntax {
            *color = toward(*color, ink, 30);
        }
    }
    for (name, color) in ROLES.iter().zip(roles.iter_mut()) {
        if STATES.contains(&name.0) {
            *color = legible(*color, page);
        }
    }
    (roles, variables, base)
}

/// The colors a small drawing of the window is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Swatch {
    pub page: u32,
    pub panel: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub syntax: [u32; 9],
    pub terminal: u32,
    pub terminal_text: u32,
}

impl Swatch {
    fn new(roles: &[u32], look: &Appearance) -> Self {
        Self {
            page: look.editor.background,
            panel: roles[Role::panel as usize],
            line: roles[Role::line as usize],
            text: look.editor.text,
            muted: roles[Role::muted as usize],
            syntax: look.editor.syntax,
            terminal: look.terminal.background,
            terminal_text: look.terminal.text,
        }
    }

    /// The window as it is drawn now, hand-chosen colors included.
    pub fn current() -> Self {
        ROLE_COLORS.with_borrow(|roles| Self::new(roles, &self::current()))
    }

    /// The window as the palette `name` would draw it, without choosing it.
    pub fn of(name: Option<&str>, strong: bool) -> Self {
        let colors = PALETTES.with_borrow(|p| {
            let all = p.installed.iter().chain(&p.custom);
            let found = all.into_iter().find(|p| Some(p.name.as_str()) == name);
            found.map(|p| p.colors.clone()).unwrap_or_default()
        });
        let (roles, _, look) = resolve(&colors, strong);
        Self::new(&roles, &look)
    }
}

/// Applies one color of a palette: `ui.<role>`, `ui.variable1` to `ui.variable8`, or a key of
/// [`Appearance::color_keys`]. False when the key or the color means nothing.
fn recolor(
    roles: &mut [u32; ROLES.len()],
    variables: &mut [u32; 8],
    look: &mut Appearance,
    key: &str,
    value: &str,
) -> bool {
    let Some(role) = key.strip_prefix("ui.") else {
        return look.set_color(key, value);
    };
    if let Some(n) = role.strip_prefix("variable") {
        let slot = n.parse::<usize>().ok().filter(|n| (1..=8).contains(n));
        return slot.is_some_and(|n| set_hex(&mut variables[n - 1], 6, value));
    }
    let digits = if TRANSLUCENT.contains(&role) { 8 } else { 6 };
    ROLES
        .iter()
        .position(|r| r.0 == role)
        .is_some_and(|at| set_hex(&mut roles[at], digits, value))
}

/// Sets a color from `digits` hex digits, with or without `#`. A translucent color also takes
/// six and keeps its transparency.
fn set_hex(color: &mut u32, digits: usize, input: &str) -> bool {
    let input = input.trim();
    let input = input.strip_prefix('#').unwrap_or(input);
    let alpha_kept = digits == 8 && input.len() == 6;
    if !(input.len() == digits || alpha_kept) || !input.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let Ok(parsed) = u32::from_str_radix(input, 16) else {
        return false;
    };
    *color = if alpha_kept {
        parsed << 8 | *color & 0xff
    } else {
        parsed
    };
    true
}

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

/// The text color of the syntax theme; drawn as the chosen text color.
pub const SYNTAX_PLAIN: u32 = 0xd3d0c8;
/// The colors of the built-in syntax theme (base16-eighties) and what each one marks. The
/// user's choice replaces them when drawing; an installed theme's other colors are kept.
pub const SYNTAX: [(&str, u32); 9] = [
    ("comment", 0x747369),
    ("keyword", 0xcc99cc),
    ("string", 0x99cc99),
    ("constant", 0xf99157),
    ("type", 0xffcc66),
    ("function", 0x6699cc),
    ("variable", 0xf2777a),
    ("operator", 0x66cccc),
    ("other", 0xd27b53),
];
const fn designed_syntax() -> [u32; 9] {
    let mut colors = [0; 9];
    let mut i = 0;
    while i < SYNTAX.len() {
        colors[i] = SYNTAX[i].1;
        i += 1;
    }
    colors
}
/// A terminal cursor color left alone: the cell under the cursor is inverted.
const INVERTED: u32 = u32::MAX;

// Strength of a background image, in percent. It starts low, so text reads over any image.
pub const MIN_OPACITY: u16 = 5;
pub const MAX_OPACITY: u16 = 100;
const DEFAULT_OPACITY: u16 = 20;
/// How far the background color can be darkened or lightened, in percent.
pub const MAX_BRIGHTNESS: i16 = 50;

/// What is behind the views of one face: its background color, shaded, and an image over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backdrop {
    pub image: Option<String>,
    /// The image is switched off; which one it was is kept.
    pub hidden: bool,
    /// The part of the image that is shown.
    pub crop: Crop,
    /// How many times the image is turned 90 degrees clockwise, below 4.
    pub turns: u8,
    pub opacity: u16,
    /// Negative darkens the background color and positive lightens it.
    pub brightness: i16,
    /// How much of the chosen background color covers the designed one, in percent.
    pub color_opacity: u16,
}

impl Backdrop {
    pub const NONE: Self = Self {
        image: None,
        hidden: false,
        crop: Crop::FULL,
        turns: 0,
        opacity: DEFAULT_OPACITY,
        brightness: 0,
        color_opacity: 100,
    };

    /// Turns the image 90 degrees clockwise, and its frame along.
    pub fn turn(&mut self) {
        self.turns = (self.turns + 1) % 4;
        self.crop = self.crop.turned();
    }

    /// `color` as drawn over the `designed` background.
    fn shade(&self, color: u32, designed: u32) -> u32 {
        let covering = percent(designed, color, self.color_opacity);
        let end = if self.brightness < 0 {
            0x000000
        } else {
            0xffffff
        };
        percent(covering, end, self.brightness.unsigned_abs())
    }
}

/// Colors of the editor and of the other views of file text. `selection`, `added` and
/// `removed` are RGBA, the rest RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorColors {
    pub background: u32,
    pub text: u32,
    pub syntax: [u32; 9],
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
    /// Read it with [`TerminalColors::cursor`].
    cursor: u32,
    /// The 16 ANSI colors.
    pub ansi: [u32; 16],
}

impl TerminalColors {
    /// The chosen cursor color; `None` inverts the cell under the cursor.
    pub fn cursor(&self) -> Option<u32> {
        (self.cursor != INVERTED).then_some(self.cursor)
    }
}

/// Everything the user can change about how the window looks. The default is the designed look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appearance {
    pub text: Typeface,
    pub terminal_face: Typeface,
    pub editor: EditorColors,
    pub terminal: TerminalColors,
    pub text_backdrop: Backdrop,
    pub terminal_backdrop: Backdrop,
}

impl Appearance {
    pub const DEFAULT: Self = Self {
        text: Typeface::TEXT,
        terminal_face: Typeface::TERMINAL,
        editor: EditorColors {
            background: PAGE,
            text: TEXT,
            syntax: designed_syntax(),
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
            cursor: INVERTED,
            ansi: [
                0x1d1f21, 0xf87171, 0x86efac, 0xfbbf24, 0x7aa2f7, 0xc792ea, 0x67d4e0, 0xd4d4d4,
                0x666666, 0xff9e9e, 0xb4f8c8, 0xfde68a, 0xa6c1ff, 0xddb6f2, 0xa0eaf2, 0xffffff,
            ],
        },
        text_backdrop: Backdrop::NONE,
        terminal_backdrop: Backdrop::NONE,
    };

    pub fn backdrop(&self, face: Face) -> &Backdrop {
        match face {
            Face::Text => &self.text_backdrop,
            Face::Terminal => &self.terminal_backdrop,
        }
    }

    pub fn backdrop_mut(&mut self, face: Face) -> &mut Backdrop {
        match face {
            Face::Text => &mut self.text_backdrop,
            Face::Terminal => &mut self.terminal_backdrop,
        }
    }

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
            ("editor.background".into(), 6, &mut e.background),
            ("editor.text".into(), 6, &mut e.text),
            ("editor.selection".into(), 8, &mut e.selection),
            ("editor.cursor".into(), 6, &mut e.cursor),
            ("editor.line-number".into(), 6, &mut e.line_number),
            ("editor.current-line".into(), 6, &mut e.current_line),
            ("editor.added".into(), 8, &mut e.added),
            ("editor.removed".into(), 8, &mut e.removed),
            ("editor.diff-selection".into(), 6, &mut e.diff_selection),
            ("terminal.text".into(), 6, &mut t.text),
            ("terminal.background".into(), 6, &mut t.background),
            ("terminal.cursor".into(), 6, &mut t.cursor),
            ("terminal.selection".into(), 6, &mut t.selection),
        ];
        all.extend(
            SYNTAX
                .iter()
                .zip(e.syntax.iter_mut())
                .map(|((name, _), color)| (format!("editor.syntax.{name}"), 6, color)),
        );
        all.extend(
            t.ansi
                .iter_mut()
                .enumerate()
                .map(|(i, color)| (format!("terminal.ansi{i}"), 6, color)),
        );
        all
    }

    /// The names of every color that can be chosen.
    pub fn color_keys() -> Vec<String> {
        Self::DEFAULT
            .clone()
            .colors()
            .into_iter()
            .map(|c| c.0)
            .collect()
    }

    /// The value of a color and how many hex digits it takes.
    pub fn color(&self, key: &str) -> Option<(u32, usize)> {
        let mut all = self.clone();
        let found = all.colors().into_iter().find(|c| c.0 == key);
        let (value, digits) = found.map(|c| (*c.2, c.1))?;
        Some((
            if value == INVERTED {
                self.terminal.text
            } else {
                value
            },
            digits,
        ))
    }

    fn raw_color(&self, key: &str) -> Option<u32> {
        let mut all = self.clone();
        let found = all.colors().into_iter().find(|c| c.0 == key);
        found.map(|c| *c.2)
    }

    pub fn is_default_color(&self, key: &str) -> bool {
        self.raw_color(key) == base().raw_color(key)
    }

    /// Sets a color from hex digits, with or without `#`. A translucent color also takes six
    /// digits and keeps its transparency. Anything else changes nothing and returns false.
    pub fn set_color(&mut self, key: &str, input: &str) -> bool {
        self.colors()
            .into_iter()
            .find(|c| c.0 == key)
            .is_some_and(|(_, digits, color)| set_hex(color, digits, input))
    }

    /// Whether any color differs from what the palette gives.
    pub fn has_hand_colors(&self) -> bool {
        let keys = Self::color_keys();
        keys.iter().any(|key| !self.is_default_color(key))
    }

    /// Gives every color back to the palette; fonts and images stay.
    pub fn reset_colors(&mut self) {
        for key in Self::color_keys() {
            self.reset_color(&key);
        }
    }

    pub fn reset_color(&mut self, key: &str) {
        let Some(default) = base().raw_color(key) else {
            return;
        };
        if let Some(color) = self.colors().into_iter().find(|c| c.0 == key) {
            *color.2 = default;
        }
    }

    /// Reads stored lines; a missing, unknown or unreadable one leaves the default.
    pub fn from_stored(stored: &str) -> Self {
        let mut read = base();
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
        let (face, backdrop) = match face {
            "text" => (&mut self.text, &mut self.text_backdrop),
            "terminal" => (&mut self.terminal_face, &mut self.terminal_backdrop),
            _ => return,
        };
        if what == "image-off" {
            backdrop.hidden = value == "true";
        }
        if what == "image-frame" {
            let mut parts = value.split(',').map(|n| n.parse::<u16>().ok());
            if let (Some(Some(left)), Some(Some(top)), Some(Some(size))) =
                (parts.next(), parts.next(), parts.next())
            {
                backdrop.crop = Crop {
                    left: left.min(1000),
                    top: top.min(1000),
                    size: size.clamp(crop::MIN_SIZE, 1000),
                };
            }
        }
        if what == "brightness"
            && let Ok(brightness) = value.parse::<i16>()
        {
            backdrop.brightness = brightness.clamp(-MAX_BRIGHTNESS, MAX_BRIGHTNESS);
        }
        match (what, value.parse::<u16>()) {
            ("color-opacity", Ok(opacity)) => backdrop.color_opacity = opacity.min(100),
            ("family", _) if !value.is_empty() => face.family = Some(value.into()),
            ("size", Ok(size)) => face.size = size.clamp(MIN_SIZE, MAX_SIZE),
            ("leading", Ok(leading)) => face.leading = leading.clamp(MIN_LEADING, MAX_LEADING),
            ("image", _) if !value.is_empty() => backdrop.image = Some(value.into()),
            ("image-turns", Ok(turns)) => backdrop.turns = (turns % 4) as u8,
            ("image-opacity", Ok(opacity)) => {
                backdrop.opacity = opacity.clamp(MIN_OPACITY, MAX_OPACITY)
            }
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
        for (name, backdrop) in [
            ("text", &self.text_backdrop),
            ("terminal", &self.terminal_backdrop),
        ] {
            if let Some(image) = &backdrop.image {
                lines.push(format!("{name}.image={image}"));
            }
            if backdrop.hidden {
                lines.push(format!("{name}.image-off=true"));
            }
            if backdrop.crop != Crop::FULL {
                let Crop { left, top, size } = backdrop.crop;
                lines.push(format!("{name}.image-frame={left},{top},{size}"));
            }
            if backdrop.turns != 0 {
                lines.push(format!("{name}.image-turns={}", backdrop.turns));
            }
            if backdrop.opacity != DEFAULT_OPACITY {
                lines.push(format!("{name}.image-opacity={}", backdrop.opacity));
            }
            if backdrop.brightness != 0 {
                lines.push(format!("{name}.brightness={}", backdrop.brightness));
            }
            if backdrop.color_opacity != 100 {
                lines.push(format!("{name}.color-opacity={}", backdrop.color_opacity));
            }
        }
        let (mut chosen, mut default) = (self.clone(), base());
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

/// The editor's colors as drawn: the background carries its brightness and opacity.
pub fn editor() -> EditorColors {
    CURRENT.with_borrow(|a| EditorColors {
        background: a
            .text_backdrop
            .shade(a.editor.background, base().editor.background),
        ..a.editor
    })
}

/// The terminal's colors as drawn, like [`editor`].
pub fn terminal() -> TerminalColors {
    CURRENT.with_borrow(|a| TerminalColors {
        background: a
            .terminal_backdrop
            .shade(a.terminal.background, base().terminal.background),
        ..a.terminal
    })
}

/// The background of a file text view designed as `designed`: that, until one is chosen.
pub fn surface(designed: u32) -> u32 {
    let chosen = editor().background;
    if chosen == base().editor.background {
        designed
    } else {
        chosen
    }
}

/// `color` as a syntax highlight draws it: the chosen one for a color of the built-in theme.
pub fn syntax_color(color: Hsla) -> Hsla {
    chosen_syntax(color).map_or(color, |chosen| rgb(chosen).into())
}

/// The chosen color that replaces `color`, when it is one of the built-in theme's.
fn chosen_syntax(color: Hsla) -> Option<u32> {
    let chosen = editor();
    if chosen.text != TEXT && color == rgb(SYNTAX_PLAIN).into() {
        return Some(chosen.text);
    }
    SYNTAX
        .iter()
        .zip(chosen.syntax)
        .find(|((_, designed), _)| color == rgb(*designed).into())
        .map(|(_, chosen)| chosen)
}

/// The chosen color of a kind of [`SYNTAX`], as it can be seen on `background`.
pub fn syntax_on(kind: &str, background: u32) -> u32 {
    let chosen = editor();
    let at = SYNTAX.iter().position(|(name, _)| *name == kind);
    legible(at.map_or(chosen.text, |at| chosen.syntax[at]), background)
}

/// Highlights with the colors the syntax theme's are replaced by.
pub fn recolored(
    highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    highlights
        .into_iter()
        .map(|(range, mut style)| {
            style.color = style.color.map(syntax_color);
            (range, style)
        })
        .collect()
}

/// Highlights of code drawn on a panel, which keeps its own background: a chosen color that
/// would not be seen there (3:1) is left out.
pub fn recolored_on(
    highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    panel: u32,
) -> Vec<(Range<usize>, HighlightStyle)> {
    highlights
        .into_iter()
        .map(|(range, mut style)| {
            style.color = style.color.map(|color| {
                chosen_syntax(color)
                    .filter(|chosen| contrast(*chosen, panel) >= 3.)
                    .map_or(color, |chosen| rgb(chosen).into())
            });
            (range, style)
        })
        .collect()
}

fn luminance(color: u32) -> f32 {
    let channel = |shift: u32| {
        let c = ((color >> shift) & 0xff) as f32 / 255.;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `from` moved `eighths` of the way to `to`.
fn mix(from: u32, to: u32, eighths: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        let (a, b) = ((from >> shift) & 0xff, (to >> shift) & 0xff);
        out | ((a * (8 - eighths) + b * eighths) / 8) << shift
    })
}

/// `from` moved `percent` of the way to `to`.
fn percent(from: u32, to: u32, percent: u16) -> u32 {
    let percent = u32::from(percent);
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        let (a, b) = ((from >> shift) & 0xff, (to >> shift) & 0xff);
        out | ((a * (100 - percent) + b * percent) / 100) << shift
    })
}

/// What an RGBA tint over an RGB background looks like.
pub fn blend(tint: u32, under: u32) -> u32 {
    let alpha = tint & 0xff;
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        let (a, b) = ((tint >> (shift + 8)) & 0xff, (under >> shift) & 0xff);
        out | ((a * alpha + b * (255 - alpha)) / 255) << shift
    })
}

/// A state color as drawn on `background`: itself while it can be seen there (3:1), else
/// moved towards white or black only as far as needed, keeping its hue where possible.
pub fn legible(color: u32, background: u32) -> u32 {
    let end = if contrast(0xffffff, background) >= contrast(0x000000, background) {
        0xffffff
    } else {
        0x000000
    };
    (0..=8)
        .map(|eighths| mix(color, end, eighths))
        .find(|shown| contrast(*shown, background) >= 3.)
        .unwrap_or(end)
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
    use gpui::{Hsla, rgb};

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
    fn a_color_is_set_only_from_valid_hex_and_can_be_reset() {
        let mut chosen = Appearance::DEFAULT;
        for bad in [
            "",
            "#",
            "12345",
            "1234567",
            "red",
            "+12345",
            "#12345g",
            "123456789",
        ] {
            assert!(!chosen.set_color("terminal.ansi1", bad), "{bad:?}");
        }
        assert!(!chosen.set_color("terminal.nothing", "000000"));
        assert_eq!(chosen, Appearance::DEFAULT);
        assert!(chosen.set_color("terminal.ansi1", " #0000FF "));
        assert_eq!(chosen.terminal.ansi[1], 0x0000ff);
        // Six digits keep the transparency a translucent color already has.
        assert!(chosen.set_color("editor.added", "102030"));
        assert_eq!(chosen.editor.added, 0x1020301c);
        assert!(chosen.set_color("editor.added", "10203040"));
        assert_eq!(chosen.editor.added, 0x10203040);
        assert!(!chosen.set_color("editor.text", "10203040"));
        chosen.reset_color("editor.added");
        chosen.reset_color("terminal.ansi1");
        assert_eq!(chosen, Appearance::DEFAULT);
    }

    #[test]
    fn every_offered_color_has_a_key_and_is_stored_and_read_back() {
        let mut chosen = Appearance::DEFAULT;
        for (i, key) in Appearance::color_keys().iter().enumerate() {
            assert!(chosen.is_default_color(key), "{key}");
            assert!(chosen.set_color(key, &format!("{:06x}", i + 1)), "{key}");
            assert!(!chosen.is_default_color(key), "{key}");
        }
        assert_eq!(Appearance::from_stored(&chosen.to_stored()), chosen);
        assert_eq!(Appearance::color_keys().len(), 38);
    }

    #[test]
    fn high_contrast_strengthens_text_and_lines_until_switched_off() {
        set_high_contrast(true);
        choose_palette(None);
        assert_eq!((ink::text(), base().editor.text), (0xffffff, 0xffffff));
        assert!(contrast(ink::muted(), ink::page()) > contrast(MUTED, PAGE));
        set_high_contrast(false);
        choose_palette(None);
        assert_eq!(ink::text(), TEXT);
    }

    #[test]
    fn a_saved_palette_keeps_the_hand_chosen_colors_and_can_be_deleted() {
        set_palettes(vec![Palette {
            name: "Day".into(),
            colors: vec![("ui.page".into(), "ffffff".into())],
        }]);
        load_custom("");
        choose_palette(Some("Day"));
        let mut mine = base();
        assert!(mine.set_color("editor.cursor", "00ff00"));
        set(mine);
        assert!(current().has_hand_colors());

        assert_eq!(add_custom("  "), Err(NameError::Empty));
        assert_eq!(add_custom("day"), Err(NameError::Taken));
        assert_eq!(add_custom(" Mine "), Ok("Mine".into()));
        let stored = custom_to_stored();
        load_custom(&stored);
        assert_eq!(custom_to_stored(), stored);

        set(base());
        choose_palette(Some("Mine"));
        set(Appearance::from_stored(""));
        assert!(is_custom("Mine") && !is_custom("Day"));
        // It carries the palette it started from and the color chosen by hand.
        assert_eq!(ink::page(), 0xffffff);
        assert_eq!(current().editor.cursor, 0x00ff00);
        assert!(!current().has_hand_colors());

        remove_custom("Mine");
        assert_eq!(palettes().0, ["Day"]);
        choose_palette(None);
        set_palettes(Vec::new());
        set(Appearance::DEFAULT);
    }

    #[test]
    fn a_palette_recolors_the_interface_and_hand_chosen_colors_stay_on_top() {
        let palette = |colors: &[(&str, &str)]| Palette {
            name: "Day".into(),
            colors: colors
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        };
        let problems = set_palettes(vec![palette(&[
            ("ui.page", "#ffffff"),
            ("ui.text", "101010"),
            ("ui.scrim", "112233"),
            ("ui.variable8", "010203"),
            ("ui.green", "ffffff"),
            ("editor.syntax.keyword", "ff0000"),
            ("ui.nothing", "000000"),
            ("ui.panel", "zz"),
        ])]);
        assert_eq!(problems.len(), 2, "{problems:?}");
        // Installing changes nothing until it is chosen.
        assert_eq!(ink::page(), PAGE);

        let mut mine = Appearance::DEFAULT;
        assert!(mine.set_color("editor.cursor", "00ff00"));
        let stored = mine.to_stored();
        choose_palette(Some("Day"));
        set(Appearance::from_stored(&stored));
        assert_eq!((ink::page(), ink::text()), (0xffffff, 0x101010));
        assert_eq!(ink::scrim(), 0x112233b3);
        assert_eq!(ink::variables()[7], 0x010203);
        assert_eq!(ink::panel(), PANEL);
        assert!(contrast(ink::green(), ink::page()) >= 3.);
        let look = current();
        assert_eq!(look.editor.background, 0xffffff);
        assert_eq!(look.terminal.text, 0x101010);
        assert_eq!(look.editor.syntax[1], 0xff0000);
        assert_eq!(look.editor.cursor, 0x00ff00);
        assert_eq!(look.to_stored(), stored);
        assert!(look.is_default_color("editor.text"));
        assert_eq!(editor().background, 0xffffff);
        assert_eq!(surface(PANEL), PANEL);
        assert_eq!(
            syntax_color(rgb(0xcc99cc).into()),
            Hsla::from(rgb(0xff0000))
        );

        // A palette that is gone leaves the designed colors, and is still remembered.
        choose_palette(Some("Gone"));
        assert_eq!(ink::page(), PAGE);
        assert_eq!(base(), Appearance::DEFAULT);
        assert_eq!(palettes(), (vec!["Day".to_string()], Some("Gone".into())));
        choose_palette(None);
        set_palettes(Vec::new());
        set(Appearance::DEFAULT);
    }

    #[test]
    fn every_built_in_theme_names_its_colors_and_keeps_text_readable() {
        let (themes, problems) = verify_core::palettes::all(None);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(themes.len() >= 9, "{}", themes.len());
        // What the interface derives from these is not named by a theme.
        let derived = [
            "editor.background",
            "editor.text",
            "editor.cursor",
            "editor.line-number",
            "editor.current-line",
            "editor.diff-selection",
            "terminal.text",
            "terminal.background",
        ];
        let mut needed: Vec<String> = ROLES.iter().map(|r| format!("ui.{}", r.0)).collect();
        needed.extend((1..=8).map(|n| format!("ui.variable{n}")));
        let drawn = Appearance::color_keys().into_iter();
        needed.extend(drawn.filter(|key| !derived.contains(&key.as_str())));
        for theme in themes {
            let name = &theme.name;
            for key in &needed {
                let named = theme.colors.iter().any(|c| c.0 == *key);
                assert!(named, "{name} does not name {key}");
            }
            let (roles, _, look) = resolve(&theme.colors, false);
            let role = |role: Role| roles[role as usize];
            let surfaces = [Role::page, Role::panel, Role::selected, Role::card];
            for under in surfaces.map(role) {
                for ink in [Role::text, Role::white].map(role) {
                    assert!(
                        contrast(ink, under) >= 4.5,
                        "{name}: {ink:06x} on {under:06x}"
                    );
                }
                let muted = role(Role::muted);
                assert!(contrast(muted, under) >= 3., "{name}: muted on {under:06x}");
            }
            let page = look.editor.background;
            assert!(contrast(role(Role::muted), page) >= 4.5, "{name}: muted");
            for (color, part) in look.editor.syntax.iter().zip(SYNTAX) {
                assert!(
                    contrast(*color, page) >= 3.,
                    "{name}: {} {color:06x}",
                    part.0
                );
            }
            let terminal = &look.terminal;
            assert!(
                contrast(terminal.text, terminal.background) >= 4.5,
                "{name}"
            );
            // The first is the black of the program's own backgrounds.
            for (at, color) in terminal.ansi.iter().enumerate().skip(1) {
                // Bright black is what programs dim text with.
                let least = if at == 8 { 2. } else { 3. };
                let readable = contrast(*color, terminal.background) >= least;
                assert!(readable, "{name}: ansi{at} {color:06x}");
            }
        }
    }

    #[test]
    fn the_terminal_cursor_inverts_the_cell_until_a_color_is_chosen() {
        let mut chosen = Appearance::DEFAULT;
        assert_eq!(chosen.terminal.cursor(), None);
        assert!(chosen.set_color("terminal.cursor", "ff0000"));
        assert_eq!(chosen.terminal.cursor(), Some(0xff0000));
    }

    #[test]
    fn syntax_colors_of_the_theme_are_replaced_by_the_chosen_ones() {
        let keyword: Hsla = rgb(0xcc99cc).into();
        let plain: Hsla = rgb(SYNTAX_PLAIN).into();
        let other: Hsla = rgb(0x123456).into();
        set(Appearance::DEFAULT);
        assert_eq!(syntax_color(keyword), keyword);
        assert_eq!(syntax_color(plain), plain);
        let mut chosen = Appearance::DEFAULT;
        assert!(chosen.set_color("editor.syntax.keyword", "ff0000"));
        assert!(chosen.set_color("editor.text", "00ff00"));
        set(chosen);
        assert_eq!(syntax_color(keyword), rgb(0xff0000).into());
        assert_eq!(syntax_color(plain), rgb(0x00ff00).into());
        assert_eq!(syntax_color(other), other);
        set(Appearance::DEFAULT);
    }

    #[test]
    fn a_kind_of_syntax_has_its_chosen_color_and_is_seen_on_a_panel() {
        assert_eq!(syntax_on("string", PANEL), 0x99cc99);
        let mut chosen = Appearance::DEFAULT;
        assert!(chosen.set_color("editor.syntax.string", "00ff00"));
        assert!(chosen.set_color("editor.syntax.function", "101010"));
        set(chosen);
        assert_eq!(syntax_on("string", PANEL), 0x00ff00);
        assert!(contrast(syntax_on("function", PANEL), PANEL) >= 3.);
        set(Appearance::DEFAULT);
    }

    #[test]
    fn statements_on_a_panel_keep_a_color_that_is_seen_there() {
        let shown = |color: u32| {
            let style = HighlightStyle {
                color: Some(rgb(color).into()),
                ..Default::default()
            };
            recolored_on([(0..1, style)], SELECTED)[0].1.color
        };
        let mut chosen = Appearance::DEFAULT;
        chosen.editor.background = 0xffffff;
        assert!(chosen.set_color("editor.text", "000000"));
        assert!(chosen.set_color("editor.syntax.keyword", "ff0000"));
        set(chosen);
        assert_eq!(shown(SYNTAX_PLAIN), Some(rgb(SYNTAX_PLAIN).into()));
        // A chosen color that is seen on the panel still applies.
        assert_eq!(shown(0xcc99cc), Some(rgb(0xff0000).into()));
        set(Appearance::DEFAULT);
    }

    #[test]
    fn a_views_background_is_its_own_until_one_is_chosen() {
        set(Appearance::DEFAULT);
        assert_eq!(surface(PANEL), PANEL);
        let mut chosen = Appearance::DEFAULT;
        chosen.editor.background = 0xffffff;
        set(chosen);
        assert_eq!(surface(PANEL), 0xffffff);
        set(Appearance::DEFAULT);
    }

    #[test]
    fn a_state_color_stays_visible_on_any_background() {
        for background in [PAGE, 0xffffff, AMBER, GREEN, RED, BLUE, SLATE, 0x808080] {
            for color in [GREEN, AMBER, RED, BLUE, SLATE, MUTED, WHITE] {
                let shown = legible(color, background);
                assert!(
                    contrast(shown, background) >= 3.,
                    "{color:06x} on {background:06x}"
                );
            }
        }
        assert_eq!(legible(GREEN, PAGE), GREEN);
        // A tint is judged by what it looks like over the background.
        assert_eq!(blend(0xff000080, 0x000000), 0x800000);
        assert_eq!(blend(0x00000000, 0x123456), 0x123456);
    }

    #[test]
    fn the_background_color_takes_a_brightness_and_an_opacity() {
        let mut chosen = Appearance::DEFAULT;
        chosen.editor.background = 0xffffff;
        chosen.backdrop_mut(Face::Text).color_opacity = 0;
        set(chosen.clone());
        assert_eq!(editor().background, PAGE);
        assert_eq!(surface(PANEL), PANEL);
        chosen.backdrop_mut(Face::Text).color_opacity = 50;
        set(chosen.clone());
        assert_eq!(editor().background, 0x848484);
        chosen.backdrop_mut(Face::Text).color_opacity = 100;
        chosen.backdrop_mut(Face::Text).brightness = -50;
        chosen.backdrop_mut(Face::Terminal).brightness = 50;
        set(chosen.clone());
        assert_eq!(editor().background, 0x7f7f7f);
        assert_eq!(terminal().background, 0x848484);
        let stored = chosen.to_stored();
        assert_eq!(
            stored,
            "text.brightness=-50\nterminal.brightness=50\neditor.background=ffffff"
        );
        assert_eq!(Appearance::from_stored(&stored), chosen);
        let read = Appearance::from_stored("text.brightness=-99\ntext.color-opacity=200");
        assert_eq!(read.backdrop(Face::Text).brightness, -MAX_BRIGHTNESS);
        assert_eq!(read.backdrop(Face::Text).color_opacity, 100);
        set(Appearance::DEFAULT);
    }

    #[test]
    fn the_turns_of_an_image_are_stored_and_wrap_around() {
        let mut chosen = Appearance::DEFAULT;
        let backdrop = chosen.backdrop_mut(Face::Text);
        backdrop.turn();
        assert_eq!(chosen.to_stored(), "text.image-turns=1");
        assert_eq!(Appearance::from_stored("text.image-turns=1"), chosen);
        for _ in 0..3 {
            chosen.backdrop_mut(Face::Text).turn();
        }
        assert_eq!(chosen, Appearance::DEFAULT);
        assert_eq!(
            Appearance::from_stored("text.image-turns=7\ntext.image-turns=x"),
            Appearance::from_stored("text.image-turns=3")
        );
    }

    #[test]
    fn backgrounds_are_stored_with_a_bounded_opacity() {
        let mut chosen = Appearance::DEFAULT;
        chosen.backdrop_mut(Face::Text).image = Some("/tmp/a b=c.png".into());
        chosen.backdrop_mut(Face::Terminal).opacity = 30;
        let stored = chosen.to_stored();
        assert_eq!(
            stored,
            "text.image=/tmp/a b=c.png\nterminal.image-opacity=30"
        );
        assert_eq!(Appearance::from_stored(&stored), chosen);
        let read = Appearance::from_stored("text.image-opacity=250\nterminal.image-opacity=0");
        assert_eq!(read.backdrop(Face::Text).opacity, MAX_OPACITY);
        assert_eq!(read.backdrop(Face::Terminal).opacity, MIN_OPACITY);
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
