//! Icons declared for file names. Pure data; reading them is an adapter's job.

use std::{collections::HashMap, path::Path};

use super::highlight::language_name;

/// How an icon's bytes are encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Svg,
    Png,
}

/// One icon file, still encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconImage {
    pub kind: IconKind,
    pub bytes: Vec<u8>,
}

/// Icons by whole file name (`Makefile`) or suffix (`rs`, `test.ts`). Suffix keys are written
/// in lowercase and match any case.
#[derive(Debug, Clone)]
pub struct Icons<T>(HashMap<String, T>);

impl<T> Default for Icons<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

/// Later entries replace earlier ones.
impl<T> FromIterator<(String, T)> for Icons<T> {
    fn from_iter<I: IntoIterator<Item = (String, T)>>(entries: I) -> Self {
        Self(entries.into_iter().collect())
    }
}

impl<T> Icons<T> {
    /// The icon of the whole name, else of its longest declared suffix.
    pub fn find(&self, path: &Path) -> Option<&T> {
        if self.0.is_empty() {
            return None;
        }
        let name = language_name(path);
        self.0.get(name).or_else(|| {
            name.match_indices('.')
                .find_map(|(dot, _)| self.0.get(&name[dot + 1..].to_lowercase()))
        })
    }

    pub fn map<U>(self, convert: impl Fn(T) -> U) -> Icons<U> {
        Icons(self.0.into_iter().map(|(k, v)| (k, convert(v))).collect())
    }
}
