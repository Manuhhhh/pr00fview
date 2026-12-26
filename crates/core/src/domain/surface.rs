//! What an extension shows in a panel or a file viewer, and what the
//! user does there. Pure: no I/O. Nothing here is ever verification evidence.
use std::{collections::BTreeMap, path::Path};

/// The places a panel can fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// The sidebar.
    Side,
    /// The place of the code, while the panel is open.
    Main,
    /// Under the code, which stays in view: output, a list of errors.
    Bottom,
    /// The bar at the top of the window: menus, and what is chosen for the whole project.
    Header,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Normal,
    Muted,
    Good,
    Warning,
    Bad,
}

/// How a row that is more than blocks side by side is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Its blocks share the width: the main actions.
    Fill,
    /// Its buttons have no box: what is at hand without asking for attention.
    Quiet,
    /// One under another, each name at the left and its value at the right: settings.
    Fields,
}

impl Layout {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "fill" => Some(Self::Fill),
            "quiet" => Some(Self::Quiet),
            "fields" => Some(Self::Fields),
            _ => None,
        }
    }
}

/// One thing in a panel. An `id` names a block in what the user does; it is unique in the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    Text {
        text: String,
        tone: Tone,
        /// In the font of the code.
        code: bool,
    },
    Input(Input),
    /// A switch the user turns on or off.
    Toggle {
        id: String,
        label: String,
        on: bool,
    },
    Select {
        id: String,
        label: String,
        /// Value and label of each one.
        options: Vec<(String, String)>,
        value: String,
    },
    Button(Button),
    /// Blocks side by side.
    Row(Vec<Block>),
    /// A row with a layout of its own.
    Group(Layout, Vec<Block>),
    /// Blocks in the middle of the room there is, in a narrow column: an empty state, a form.
    Center(Vec<Block>),
    List {
        id: String,
        items: Vec<Item>,
        /// Those its items open, each under the name they give.
        menus: BTreeMap<String, Menu>,
    },
    Table(Table),
    /// A title with a menu below it, in [`Place::Header`] only.
    Menu {
        id: String,
        label: String,
        menu: Menu,
    },
}

/// Groups of entries, a line between each two.
pub type Menu = Vec<Vec<Entry>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    /// Unique in its menu.
    pub id: String,
    pub label: String,
    pub enabled: bool,
    /// A question that a second press answers before anything is sent.
    pub confirm: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Input {
    pub id: String,
    pub label: String,
    /// What it holds at first. A later one replaces what was typed only when it changes.
    pub value: String,
    pub placeholder: String,
    /// Painted covered, and never copied.
    pub secret: bool,
    /// Lines in view; one is a single-line field.
    pub lines: usize,
    /// The list that only shows what matches it, as it is written; empty is none.
    pub filters: String,
}

/// A drawing of the app that stands beside a label or in its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Add,
    Close,
    Refresh,
    Search,
    Edit,
    Trash,
    Power,
    Play,
    History,
    Previous,
    Next,
    File,
    Folder,
    Server,
    Database,
    Table,
    View,
    Key,
    Console,
    Check,
}

impl Glyph {
    pub const ALL: [(&str, Self); 20] = [
        ("add", Self::Add),
        ("close", Self::Close),
        ("refresh", Self::Refresh),
        ("search", Self::Search),
        ("edit", Self::Edit),
        ("trash", Self::Trash),
        ("power", Self::Power),
        ("play", Self::Play),
        ("history", Self::History),
        ("previous", Self::Previous),
        ("next", Self::Next),
        ("file", Self::File),
        ("folder", Self::Folder),
        ("server", Self::Server),
        ("database", Self::Database),
        ("table", Self::Table),
        ("view", Self::View),
        ("key", Self::Key),
        ("console", Self::Console),
        ("check", Self::Check),
    ];

    pub fn named(name: &str) -> Option<Self> {
        let found = Self::ALL.iter().find(|(known, _)| *known == name);
        found.map(|(_, glyph)| *glyph)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Button {
    pub id: String,
    pub label: String,
    pub enabled: bool,
    pub primary: bool,
    /// A question that a second press answers before anything is sent.
    pub confirm: Option<String>,
    pub icon: Option<Glyph>,
    /// Only its icon is seen, and the label on hover.
    pub compact: bool,
    /// It is the choice in force, as the tab in view.
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub depth: usize,
    /// Whether what it holds is shown; `None` when it holds nothing.
    pub open: Option<bool>,
    pub selected: bool,
    pub icon: Option<Glyph>,
    /// Drawn weaker: what is not in use.
    pub dim: bool,
    /// Seen while the pointer is on it.
    pub actions: Vec<Button>,
    /// The menu of its list that a right click opens.
    pub menu: Option<String>,
    /// What its drawing says: an error is not one more file.
    pub tone: Tone,
    /// In bold: the one that stands out, such as the project that runs.
    pub strong: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    pub id: String,
    pub columns: Vec<String>,
    /// Cells in the order of `columns`; `None` is the absence of a value, not an empty one.
    pub rows: Vec<Vec<Option<String>>>,
    pub selected: Option<usize>,
}

/// All of one place, replaced whole by the next one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct View {
    pub title: String,
    /// Chosen by the extension and sent back with what the user does on this view, so that
    /// it can tell an action on what is no longer there.
    pub revision: u64,
    pub blocks: Vec<Block>,
    /// Beside the title.
    pub actions: Vec<Button>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// A complete viewer image in row order, blue, green, red, straight alpha.
    Frame {
        width: u32,
        height: u32,
        bgra: Vec<u8>,
    },
    /// `None` leaves the place empty: the code comes back.
    Show(Place, Option<View>),
    /// A brief message.
    Notice(String),
    /// The answer to the [`Action::Create`] of that revision: the new file, from the project,
    /// or why there is none.
    Created(u64, Result<String, String>),
    /// Opens a file of the project, given from its root, at a line and column counted from 1.
    Open(String, Option<(usize, usize)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    On(bool),
}

/// What the user did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Viewer gestures, in logical pixels.
    Drag {
        dx: i32,
        dy: i32,
    },
    Scroll(i32),
    Reset,
    Press,
    /// Enter in a single-line input, or Ctrl+Enter in any.
    Submit,
    Choose(String),
    Turn(bool),
    /// An item of a list, by its id.
    Item(String),
    /// A cell of a table, both counted from 0.
    Cell {
        row: usize,
        column: usize,
    },
    /// The title of a table's column.
    Column(usize),
    /// The main or the bottom place was closed by the user; the extension need not close it.
    Close,
    /// An entry of a menu: that of an item of a list, or of the header without one.
    Menu {
        item: Option<String>,
        entry: String,
    },
    /// A name was given in the explorer to one of its [`Creation`]s, whose id the event has.
    /// It is about no view: its revision is a number of its own, that the answer brings back.
    Create {
        /// From the project, with `/`; empty is its root.
        folder: String,
        name: String,
    },
}

/// A kind of file an extension offers to create in the menu of the explorer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Creation {
    pub id: String,
    pub label: String,
    /// The same in Spanish, when it says it.
    pub spanish: Option<String>,
    /// Offered only in a folder that has, or is inside one that has, a file ending in one of
    /// these. Empty is everywhere.
    pub beside: Vec<String>,
}

impl Creation {
    /// Whether it is offered in `folder` of a project with `files`, all from its root.
    pub fn offered<'a>(&self, folder: &Path, files: impl IntoIterator<Item = &'a Path>) -> bool {
        let named = |file: &Path| {
            let name = file.file_name().map(|n| n.to_string_lossy().to_lowercase());
            let mut endings = self.beside.iter();
            name.is_some_and(|name| endings.any(|e| name.ends_with(&e.to_lowercase())))
        };
        let above = |file: &Path| {
            file.parent()
                .is_some_and(|parent| folder.starts_with(parent))
        };
        self.beside.is_empty() || files.into_iter().any(|file| above(file) && named(file))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub place: Place,
    pub revision: u64,
    /// The block it happened on; empty for [`Action::Close`].
    pub id: String,
    pub action: Action,
    /// What every input, toggle and select of the panel holds.
    pub fields: BTreeMap<String, Value>,
}

/// A drawing in lines over a 16 by 16 grid.
pub type Strokes = Vec<Vec<(i8, i8)>>;

impl View {
    /// Every block, those inside others included.
    pub fn each(&self) -> impl Iterator<Item = &Block> {
        fn flat(block: &Block) -> Vec<&Block> {
            match block {
                Block::Row(inside) | Block::Group(_, inside) | Block::Center(inside) => {
                    inside.iter().flat_map(flat).collect()
                }
                block => vec![block],
            }
        }
        self.blocks.iter().flat_map(flat)
    }

    pub fn each_mut(&mut self) -> impl Iterator<Item = &mut Block> {
        fn flat(block: &mut Block) -> Vec<&mut Block> {
            match block {
                Block::Row(inside) | Block::Group(_, inside) | Block::Center(inside) => {
                    inside.iter_mut().flat_map(flat).collect()
                }
                block => vec![block],
            }
        }
        self.blocks.iter_mut().flat_map(flat)
    }
}

/// The items whose label holds `text`, whatever its case, under the ones that hold them.
pub fn matching(items: &[Item], text: &str) -> Vec<Item> {
    let text = text.trim().to_lowercase();
    let mut kept = Vec::new();
    // The items above the current one that are not in yet, the outermost first.
    let mut above: Vec<&Item> = Vec::new();
    for item in items {
        above.retain(|a| a.depth < item.depth);
        above.push(item);
        if item.label.to_lowercase().contains(&text) {
            kept.extend(above.drain(..).cloned());
        }
    }
    kept
}

/// The cells of a table's row as text to paste elsewhere: a tab between them.
pub fn row_text(row: &[Option<String>]) -> String {
    let cells = row.iter().map(|cell| {
        cell.as_deref()
            .unwrap_or_default()
            .replace(['\t', '\n', '\r'], " ")
    });
    cells.collect::<Vec<_>>().join("\t")
}

/// How many characters each column shows, from its title and its first rows.
pub fn column_widths(table: &Table) -> Vec<usize> {
    const SEEN: usize = 100;
    const WIDTHS: std::ops::RangeInclusive<usize> = 4..=42;
    let cell = |text: &str| text.lines().next().unwrap_or_default().chars().count();
    let widths = table.columns.iter().enumerate().map(|(at, title)| {
        let cells = table.rows.iter().take(SEEN);
        let widest = cells.filter_map(|row| row.get(at)?.as_deref()).map(cell);
        let widest = widest.chain([title.chars().count()]).max().unwrap_or(0);
        widest.clamp(*WIDTHS.start(), *WIDTHS.end())
    });
    widths.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_creation_is_offered_below_the_file_it_goes_beside() {
        let beside = |endings: &[&str]| Creation {
            id: "class".into(),
            label: "New class".into(),
            spanish: None,
            beside: endings.iter().map(|e| e.to_string()).collect(),
        };
        let files = ["README.md", "src/Api/Api.CSPROJ", "src/Api/Models/Order.cs"];
        let offered = |creation: &Creation, folder: &str| {
            creation.offered(Path::new(folder), files.iter().map(Path::new))
        };
        let class = beside(&[".fsproj", ".csproj"]);
        assert!(offered(&class, "src/Api") && offered(&class, "src/Api/Models/Old"));
        for folder in ["", "src", "src/ApiTests", "docs"] {
            assert!(!offered(&class, folder), "{folder}");
        }
        assert!(offered(&beside(&[]), "docs"));
    }
}
