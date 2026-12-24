//! Icons declared for file names. Pure data; reading them is an adapter's job.

use std::{collections::HashMap, path::Path, sync::Arc};

use super::{
    dotenv::is_dotenv,
    files::{DOCKERFILE, is_dockerfile},
    highlight::language_name,
};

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

/// What is drawn for an icon: a picture, or a short text on a colored square.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Art {
    Image(IconImage),
    Label {
        text: String,
        background: u32,
        color: u32,
    },
}

/// What one extension, or the installed ones together, declare.
#[derive(Debug, Clone, Default)]
pub struct IconSet {
    pub files: Icons<Arc<Art>>,
    pub folders: Icons<Arc<Art>>,
    pub logo: Option<Arc<Art>>,
    /// The logos of the installed extensions by their folder, those switched off included.
    pub logos: HashMap<String, Arc<Art>>,
    /// The extension whose logo this one shares.
    pub logo_of: Option<String>,
    /// Folders listed even while hidden files are not.
    pub always_shown: Vec<String>,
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
    /// The icon of the whole name, else of its longest declared suffix. `.env.local` and the
    /// like are `env` files, and `Dockerfile.dev` a `Dockerfile`, unless something more precise
    /// is declared.
    pub fn find(&self, path: &Path) -> Option<&T> {
        if self.0.is_empty() {
            return None;
        }
        let name = language_name(path);
        self.0
            .get(name)
            .or_else(|| {
                name.match_indices('.')
                    .find_map(|(dot, _)| self.0.get(&name[dot + 1..].to_lowercase()))
            })
            .or_else(|| self.0.get("env").filter(|_| is_dotenv(path)))
            .or_else(|| self.0.get(DOCKERFILE).filter(|_| is_dockerfile(path)))
    }

    /// The icon declared for exactly this name, as folders are matched.
    pub fn named(&self, name: &str) -> Option<&T> {
        self.0.get(name)
    }

    pub fn map<U>(self, convert: impl Fn(T) -> U) -> Icons<U> {
        Icons(self.0.into_iter().map(|(k, v)| (k, convert(v))).collect())
    }
}
