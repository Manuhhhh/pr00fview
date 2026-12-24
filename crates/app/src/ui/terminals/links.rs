//! What a Ctrl+click on the terminal would open, to underline it under the pointer: URLs, and
//! the paths that exist. Looking for those never happens on the UI thread.
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use super::*;
use pr00fview_core::domain::files::plain;
use pr00fview_core::domain::pointed::{Pointed, links};

/// Files come and go: what was found is looked for again after this long.
const FRESH: Duration = Duration::from_secs(5);

/// The cells of a link in its row, and the path to look for; a URL has none.
type Candidate = (Range<usize>, Option<String>);

#[derive(Default)]
pub(in crate::ui) struct Links {
    /// Where the relative paths on screen start.
    folder: Option<PathBuf>,
    rows: Vec<Vec<Candidate>>,
    /// Whether each path already looked for is there.
    known: HashMap<String, bool>,
    looked: Option<Instant>,
    looking: bool,
    /// The row and column under the pointer, while it is over the terminal.
    pointer: Option<(usize, usize)>,
}

impl Links {
    fn paths(&self) -> impl Iterator<Item = &String> {
        self.rows
            .iter()
            .flatten()
            .filter_map(|(_, path)| path.as_ref())
    }

    /// The row and cells of the link under the pointer, the only one underlined.
    pub(in crate::ui) fn hovered(&self) -> Option<(usize, Range<usize>)> {
        let (row, column) = self.pointer?;
        let (cells, path) = self
            .rows
            .get(row)?
            .iter()
            .find(|(cells, _)| cells.contains(&column))?;
        let there = path
            .as_ref()
            .is_none_or(|path| self.known.get(path) == Some(&true));
        there.then(|| (row, cells.clone()))
    }

    /// Follows the pointer. True when what is underlined changed.
    pub(in crate::ui) fn point(&mut self, pointer: Option<(usize, usize)>) -> bool {
        let before = self.hovered();
        self.pointer = pointer;
        before != self.hovered()
    }
}

/// The file or folder a printed path names, from the folder it was printed in.
pub(super) fn existing(path: &str, folder: Option<&Path>) -> Option<PathBuf> {
    let path = match (path.strip_prefix("~/"), home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    };
    // Joining an absolute path keeps it as it is.
    folder
        .map_or(path.clone(), |f| f.join(&path))
        .canonicalize()
        .ok()
        .map(plain)
}

/// Whether a printed word can be underlined. The name of a folder is also a common word, so it
/// needs a `/`; it opens all the same.
fn worth_marking(path: &str, folder: Option<&Path>) -> bool {
    path.contains(char::is_alphanumeric)
        && existing(path, folder).is_some_and(|found| path.contains('/') || found.is_file())
}

impl ReviewView {
    /// The folder of the program on screen, or that of its session.
    pub(super) fn printed_from(&self) -> Option<PathBuf> {
        let session = self
            .terminals
            .selected
            .and_then(|id| self.terminals.sessions.get(id));
        let screen = self.terminals.screen.as_ref();
        screen
            .and_then(|(_, screen)| screen.cwd.clone())
            .or_else(|| session.map(|s| s.cwd.clone()))
    }

    /// Follows a new screen.
    pub(super) fn find_links(&mut self, cx: &mut Context<Self>) {
        let folder = self.printed_from();
        let Some((_, screen)) = &self.terminals.screen else {
            return;
        };
        let rows = (0..screen.lines.len()).map(|row| {
            let found = links(&screen.row_cells(row)).into_iter();
            let candidate = |(cells, pointed)| match pointed {
                Pointed::Url(_) => (cells, None),
                Pointed::Path { path, .. } => (cells, Some(path)),
            };
            found.map(candidate).collect()
        });
        let rows = rows.collect();
        let links = &mut self.terminals.links;
        links.rows = rows;
        if links.folder != folder {
            links.folder = folder;
            links.known.clear();
            links.looked = None;
        }
        self.look_for_paths(cx);
    }

    /// One look at a time: output that never stops does not pile them up.
    fn look_for_paths(&mut self, cx: &mut Context<Self>) {
        let links = &mut self.terminals.links;
        if links.looking {
            return;
        }
        let again = links.looked.is_none_or(|at| at.elapsed() > FRESH);
        let mut wanted: Vec<String> = links
            .paths()
            .filter(|path| again || !links.known.contains_key(*path))
            .cloned()
            .collect();
        if wanted.is_empty() {
            return;
        }
        wanted.sort_unstable();
        wanted.dedup();
        links.looking = true;
        let folder = links.folder.clone();
        let from = folder.clone();
        let job = cx.background_executor().spawn(async move {
            let look = |path: String| {
                let there = worth_marking(&path, from.as_deref());
                (path, there)
            };
            wanted.into_iter().map(look).collect::<HashMap<_, _>>()
        });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                let links = &mut v.terminals.links;
                links.looking = false;
                if links.folder == folder {
                    if again {
                        links.known = found;
                        links.looked = Some(Instant::now());
                    } else {
                        links.known.extend(found);
                    }
                    cx.notify();
                }
                // What was printed meanwhile.
                v.look_for_paths(cx);
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_marked_and_folders_only_when_written_as_paths() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        let marked = |path: &str| worth_marking(path, Some(folder));
        assert!(marked("Cargo.toml") && marked("src/ui") && marked("src/"));
        for word in ["src", ".", "..", "./", "/", "missing.rs", "and/or"] {
            assert!(!marked(word), "{word}");
        }
    }
}
