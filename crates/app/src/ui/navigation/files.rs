use std::{
    collections::{BTreeMap, HashSet},
    ops::Range,
    path::PathBuf,
};

#[derive(Default)]
pub(super) struct Tree {
    dirs: BTreeMap<PathBuf, Tree>,
    files: Vec<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Row {
    pub path: PathBuf,
    pub depth: usize,
    pub folder: bool,
}

impl Tree {
    pub fn new(files: &[PathBuf]) -> Self {
        let mut tree = Self::default();
        for file in files {
            let mut node = &mut tree;
            let mut prefix = PathBuf::new();
            if let Some(parent) = file.parent() {
                for name in parent {
                    prefix.push(name);
                    node = node.dirs.entry(prefix.clone()).or_default();
                }
            }
            node.files.push(file.clone());
        }
        tree
    }

    /// A folder that holds no file.
    pub fn add_folder(&mut self, folder: &std::path::Path) {
        let mut node = self;
        let mut prefix = PathBuf::new();
        for name in folder {
            prefix.push(name);
            node = node.dirs.entry(prefix.clone()).or_default();
        }
    }

    /// A file the listing left out.
    pub fn add_file(&mut self, file: &std::path::Path) {
        let mut node = self;
        let mut prefix = PathBuf::new();
        for name in file.parent().into_iter().flatten() {
            prefix.push(name);
            node = node.dirs.entry(prefix.clone()).or_default();
        }
        let file = file.to_path_buf();
        // Kept in the order of the listing.
        if let Err(at) = node.files.binary_search(&file) {
            node.files.insert(at, file);
        }
    }

    pub fn rows(&self, expanded: &HashSet<PathBuf>, depth: usize, rows: &mut Vec<Row>) {
        for (dir, subtree) in &self.dirs {
            rows.push(Row {
                path: dir.clone(),
                depth,
                folder: true,
            });
            if expanded.contains(dir) {
                subtree.rows(expanded, depth + 1, rows);
            }
        }
        rows.extend(self.files.iter().map(|path| Row {
            path: path.clone(),
            depth,
            folder: false,
        }));
    }
}

// A contiguous basename beats a substring of a directory, then prefer small gaps.
// Space-separated fragments may appear in any order.
fn score(full: &str, terms: &[&str], mut matched: impl FnMut(Range<usize>)) -> Option<usize> {
    let name = full.rsplit('/').next()?;
    let mut cost = 0;
    for term in terms {
        if let Some(offset) = name.find(term) {
            let start = full.len() - name.len() + offset;
            matched(start..start + term.len());
            cost += if name == *term {
                0
            } else if offset == 0 {
                1
            } else {
                2
            };
        } else if let Some(start) = full.find(term) {
            matched(start..start + term.len());
            cost += 3;
        } else {
            let mut start = 0;
            cost += 4;
            for c in term.chars() {
                let gap = full[start..].find(c)?;
                if start != 0 {
                    cost += gap;
                }
                start += gap;
                matched(start..start + c.len_utf8());
                start += c.len_utf8();
            }
        }
    }
    Some(cost)
}

fn fold(text: &str) -> String {
    text.replace('\\', "/")
        .chars()
        .flat_map(char::to_lowercase)
        .collect()
}

/// Reproduce the ranking on visible rows only. Map lowercase byte offsets back
/// to the original characters before painting, including expanding lowercase forms.
pub(super) fn match_ranges(path: &str, query: &str) -> Vec<Range<usize>> {
    let folded = fold(path);
    let query = fold(query);
    let terms: Vec<_> = query.split_whitespace().collect();
    let mut mask = vec![false; folded.len()];
    if score(&folded, &terms, |range| mask[range].fill(true)).is_none() {
        return vec![];
    }
    let mut ranges: Vec<Range<usize>> = vec![];
    let mut offset = 0;
    for (start, c) in path.char_indices() {
        let end = offset + c.to_lowercase().map(char::len_utf8).sum::<usize>();
        if mask[offset..end].contains(&true) {
            if let Some(last) = ranges.last_mut()
                && last.end == start
            {
                last.end += c.len_utf8();
            } else {
                ranges.push(start..start + c.len_utf8());
            }
        }
        offset = end;
    }
    ranges
}

pub(super) fn ranked(files: &[PathBuf], query: &str) -> Vec<PathBuf> {
    let query = fold(query);
    let terms: Vec<_> = query.split_whitespace().collect();
    if terms.is_empty() {
        return files.to_owned();
    }
    let mut hits: Vec<_> = files
        .iter()
        .filter_map(|p| {
            Some((
                score(&fold(&p.to_string_lossy()), &terms, |_| {})?,
                p.as_os_str().len(),
                p,
            ))
        })
        .collect();
    hits.sort_unstable();
    hits.into_iter().map(|(_, _, p)| p.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_expansion_is_scoped_to_the_full_path() {
        let tree = Tree::new(&[
            "a/src/lib.rs".into(),
            "b/src/lib.rs".into(),
            "root.rs".into(),
        ]);
        let mut rows = vec![];
        tree.rows(
            &HashSet::from(["a".into(), "b".into(), "b/src".into()]),
            0,
            &mut rows,
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.path.clone(), r.depth, r.folder))
                .collect::<Vec<_>>(),
            [
                ("a", 0, true),
                ("a/src", 1, true),
                ("b", 0, true),
                ("b/src", 1, true),
                ("b/src/lib.rs", 2, false),
                ("root.rs", 0, false)
            ]
            .map(|(path, depth, folder)| (PathBuf::from(path), depth, folder))
        );
    }
    #[test]
    fn highlighted_parts_follow_the_ranked_match_on_original_utf8_boundaries() {
        let path = "src/İndex/Árbol.rs";
        let parts = |query| {
            match_ranges(path, query)
                .into_iter()
                .map(|r| &path[r])
                .collect::<Vec<_>>()
        };
        assert_eq!(parts("ábl s/i"), ["s", "/İ", "Á", "b", "l"]);
        assert_eq!(parts("árbol bol"), ["Árbol"]);
        assert!(parts("missing").is_empty());
        assert_eq!(
            match_ranges("src/src.rs", "src"),
            std::iter::once(4..7).collect::<Vec<_>>()
        );
    }

    #[test]
    fn partial_paths_rank_basenames_first_and_handle_unicode() {
        let paths = ["a/file/config.rs", "app/src/File.rs", "lib/Árbol.rs"].map(PathBuf::from);
        assert_eq!(ranked(&paths, "file")[0], paths[1]);
        assert_eq!(ranked(&paths, "flrs app\\sr"), [paths[1].clone()]);
        assert_eq!(ranked(&paths, "ábl"), [paths[2].clone()]);
        assert!(ranked(&paths, "missing").is_empty());
    }
}
