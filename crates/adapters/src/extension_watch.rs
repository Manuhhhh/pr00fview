//! Tells when the installed extensions changed, without reading what their files hold.
use std::{
    collections::BTreeMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use crate::platform;

/// One number for each extension folder; another one once a file of it is written, added,
/// removed or renamed.
pub type Stamp = BTreeMap<PathBuf, u64>;

/// Most entries looked at in one extension, and how deep.
const MOST_ENTRIES: usize = 4_096;
const DEEPEST: usize = 8;

/// The folders directly inside `places`; one that does not exist has none. Runs nothing.
/// Blocks.
pub fn stamp(places: &[PathBuf]) -> Stamp {
    let folders = places.iter().filter_map(|place| fs::read_dir(place).ok());
    folders
        .flat_map(|entries| entries.flatten())
        .map(|entry| entry.path())
        .filter(|folder| folder.is_dir())
        .map(|folder| {
            let (mut hash, mut left) = (DefaultHasher::new(), MOST_ENTRIES);
            look(&folder, DEEPEST, &mut left, &mut hash);
            // Never 0, which stands for no look.
            (folder, hash.finish().max(1))
        })
        .collect()
}

fn look(folder: &Path, deeper: usize, left: &mut usize, hash: &mut DefaultHasher) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).take(*left).collect();
    *left -= paths.len();
    paths.sort();
    for path in paths {
        path.hash(hash);
        // A link is what it says, not what it leads to.
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if deeper > 0 {
                look(&path, deeper - 1, left, hash);
            }
            continue;
        }
        (meta.len(), meta.modified().ok(), platform::mode(&meta)).hash(hash);
    }
}
