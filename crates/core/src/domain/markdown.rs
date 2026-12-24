//! A Markdown document as the blocks a reader sees. Pure data; an adapter parses the text.
use std::{
    ops::Range,
    path::{Component, Path, PathBuf},
};

/// How a piece of text is set apart from the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Emphasis {
    pub bold: bool,
    pub italic: bool,
    pub struck: bool,
    pub code: bool,
}

/// A piece of a text that is not plain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub range: Range<usize>,
    pub emphasis: Emphasis,
    /// Where it leads, as an index into `Prose::links`.
    pub link: Option<usize>,
}

/// Text without its marks. The runs are in order, do not overlap and lie on characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prose {
    pub text: String,
    pub runs: Vec<Run>,
    pub links: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Whether the box of a task is ticked; `None` for an ordinary item.
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        text: Prose,
    },
    Paragraph(Prose),
    /// `language` is what the fence says, and may be empty.
    Code {
        language: String,
        text: String,
    },
    Quote(Vec<Block>),
    /// `first` is the number of the first item of an ordered list.
    List {
        first: Option<u64>,
        items: Vec<Item>,
    },
    /// The first row is the header.
    Table(Vec<Vec<Prose>>),
    /// An image of the workspace on its own.
    Image {
        alt: String,
        source: String,
    },
    Rule,
}

/// Whether a file is Markdown, by its suffix.
pub fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|suffix| suffix.to_str())
        .is_some_and(|suffix| {
            suffix.eq_ignore_ascii_case("md") || suffix.eq_ignore_ascii_case("markdown")
        })
}

/// The file suffix that stands for the language a fence names.
pub fn fence_suffix(language: &str) -> String {
    let name = language.to_lowercase();
    match name.as_str() {
        "rust" => "rs",
        "python" => "py",
        "javascript" => "js",
        "typescript" => "ts",
        "bash" | "shell" | "zsh" | "console" => "sh",
        "powershell" | "pwsh" => "ps1",
        "batch" => "bat",
        "yml" => "yaml",
        "markdown" => "md",
        "ruby" => "rb",
        "c++" => "cpp",
        "csharp" | "c#" => "cs",
        "haskell" => "hs",
        "lean4" => "lean",
        "dockerfile" => "Dockerfile",
        "makefile" => "Makefile",
        other => other,
    }
    .to_owned()
}

/// Where a link of a document leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// An address for the browser.
    Web(String),
    /// A heading of the same document.
    Heading(String),
    /// A file, relative to the workspace.
    File(PathBuf),
}

/// Whether an address names something outside the workspace, such as `https:` or `data:`.
pub fn is_remote(address: &str) -> bool {
    if address.starts_with("//") {
        return true;
    }
    address.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    })
}

/// Where `address` leads from `document`, a path relative to the workspace. `None` for what
/// lies outside the workspace and for any scheme but the web's and mail.
pub fn destination(address: &str, document: &Path) -> Option<Destination> {
    let address = address.trim();
    if is_remote(address) {
        let lower = address.to_ascii_lowercase();
        return ["https://", "http://", "mailto:"]
            .iter()
            .any(|scheme| lower.starts_with(scheme))
            .then(|| Destination::Web(address.to_owned()));
    }
    if let Some(heading) = address.strip_prefix('#') {
        return Some(Destination::Heading(decoded(heading)));
    }
    let path = decoded(address.split(['#', '?']).next()?);
    if path.is_empty() {
        return None;
    }
    // A leading slash is the top of the workspace, as in a hosted repository.
    let (mut full, path) = match path.strip_prefix('/') {
        Some(rest) => (PathBuf::new(), rest),
        None => (
            document.parent().unwrap_or(Path::new("")).to_owned(),
            &path[..],
        ),
    };
    for part in Path::new(path).components() {
        match part {
            Component::Normal(name) => full.push(name),
            Component::CurDir => {}
            Component::ParentDir if full.pop() => {}
            _ => return None,
        }
    }
    (!full.as_os_str().is_empty()).then_some(Destination::File(full))
}

/// `text` with its `%20` and the like as the characters they stand for.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = bytes.get(at + 1..at + 3).filter(|_| bytes[at] == b'%');
        let value = pair
            .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit))
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        out.push(value.unwrap_or(bytes[at]));
        at += if value.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// The top-level block whose heading `name` points to, named as GitHub does.
pub fn heading_at(blocks: &[Block], name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    let mut seen = std::collections::HashMap::<String, usize>::new();
    blocks.iter().position(|block| {
        let Block::Heading { text, .. } = block else {
            return false;
        };
        let slug = slug(&text.text);
        let repeated = seen.entry(slug.clone()).or_default();
        let own = match *repeated {
            0 => slug,
            n => format!("{slug}-{n}"),
        };
        *repeated += 1;
        own == name
    })
}

fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}
