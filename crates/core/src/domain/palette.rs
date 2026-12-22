//! A named set of colors declared by an extension. Which names mean something is up to
//! whoever draws.

/// Colors by name, each still as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub name: String,
    pub colors: Vec<(String, String)>,
}
