//! Rules of the explorer's file operations: names, destinations, undo history and the speed
//! of the scroll while dragging. Paths are relative to the project; the empty path is its root.
use super::files::is_device;
use std::{
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Separator,
    /// `.`, `..` or, on Windows, the name of a device.
    Reserved,
    /// A character no file of Windows can have.
    Character,
    /// Windows drops a final point or space, and would name another file.
    Ending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveError {
    /// The root, or a path that leaves the project.
    Outside,
    IntoItself,
    SameFolder,
}

/// What one step of the history did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    NewFile,
    NewFolder,
    Copy,
    Move,
    Rename,
    Delete,
}

/// A finished operation, with what is needed to take it back safely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    /// `stamp` digests the content as it was created.
    Created {
        path: PathBuf,
        folder: bool,
        stamp: String,
    },
    Copied {
        path: PathBuf,
        stamp: String,
    },
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    /// `ticket` names the exact trash entry; empty when it could not be identified.
    Deleted {
        path: PathBuf,
        stamp: String,
        ticket: String,
    },
}

/// What undoing a step has to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inverse<'a> {
    /// Only if `to` is free.
    MoveBack { from: &'a Path, to: &'a Path },
    /// Only if the content still matches `stamp`; never a permanent removal.
    TrashIfUnchanged { path: &'a Path, stamp: &'a str },
    /// Only the entry `ticket`, and only if `path` is free.
    Restore {
        path: &'a Path,
        stamp: &'a str,
        ticket: &'a str,
    },
}

impl Done {
    pub fn operation(&self) -> Operation {
        match self {
            Self::Created { folder: true, .. } => Operation::NewFolder,
            Self::Created { .. } => Operation::NewFile,
            Self::Copied { .. } => Operation::Copy,
            Self::Moved { from, to } if from.parent() == to.parent() => Operation::Rename,
            Self::Moved { .. } => Operation::Move,
            Self::Deleted { .. } => Operation::Delete,
        }
    }

    pub fn inverse(&self) -> Inverse<'_> {
        match self {
            Self::Created { path, stamp, .. } | Self::Copied { path, stamp } => {
                Inverse::TrashIfUnchanged { path, stamp }
            }
            Self::Moved { from, to } => Inverse::MoveBack { from: to, to: from },
            Self::Deleted {
                path,
                stamp,
                ticket,
            } => Inverse::Restore {
                path,
                stamp,
                ticket,
            },
        }
    }
}

/// Steps kept per project.
pub const HISTORY_LIMIT: usize = 50;

/// The operations that can be undone, newest last.
#[derive(Debug, Default)]
pub struct History {
    steps: Vec<Done>,
}

impl History {
    pub fn push(&mut self, done: Done) {
        if self.steps.len() == HISTORY_LIMIT {
            self.steps.remove(0);
        }
        self.steps.push(done);
    }

    pub fn pop(&mut self) -> Option<Done> {
        self.steps.pop()
    }

    pub fn last(&self) -> Option<&Done> {
        self.steps.last()
    }
}

/// Whether `name` can be the name of one new entry.
pub fn check_name(name: &str) -> Result<(), NameError> {
    if name.trim().is_empty() {
        Err(NameError::Empty)
    } else if name.contains(['/', '\0']) {
        Err(NameError::Separator)
    } else if name == "." || name == ".." {
        Err(NameError::Reserved)
    } else if cfg!(windows) {
        check_windows_name(name)
    } else {
        Ok(())
    }
}

/// What Windows adds. A colon matters most: `a.txt:b` writes inside the existing `a.txt`.
fn check_windows_name(name: &str) -> Result<(), NameError> {
    if name.contains(|c: char| c < ' ' || r#"<>:"\|?*"#.contains(c)) {
        Err(NameError::Character)
    } else if name.ends_with(['.', ' ']) {
        Err(NameError::Ending)
    } else if is_device(name) {
        Err(NameError::Reserved)
    } else {
        Ok(())
    }
}

/// The name to try for a pasted entry: itself, then `name copy`, `name copy 2`… A file
/// keeps its extension.
pub fn copy_name(name: &OsStr, folder: bool, attempt: usize) -> OsString {
    if attempt == 0 {
        return name.to_owned();
    }
    let path = Path::new(name);
    let (stem, extension) = match path.file_stem() {
        Some(stem) if !folder => (stem, path.extension()),
        _ => (name, None),
    };
    let mut copy = stem.to_owned();
    copy.push(" copy");
    if attempt > 1 {
        copy.push(format!(" {attempt}"));
    }
    if let Some(extension) = extension {
        copy.push(".");
        copy.push(extension);
    }
    copy
}

/// Whether `path` names something below the project: not the root, and no `..` or `/`.
pub fn is_inside(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// The folder that receives what is dropped or pasted on a row: the folder itself, the
/// folder of a file, or the root on the empty area.
pub fn target_folder(row: Option<(&Path, bool)>) -> PathBuf {
    match row {
        Some((path, true)) => path.into(),
        Some((path, false)) => path.parent().unwrap_or(Path::new("")).into(),
        None => PathBuf::new(),
    }
}

/// Whether `source` can be moved into `folder`.
pub fn check_move(source: &Path, folder: &Path) -> Result<(), MoveError> {
    if !is_inside(source) || !(folder.as_os_str().is_empty() || is_inside(folder)) {
        Err(MoveError::Outside)
    } else if folder.starts_with(source) {
        Err(MoveError::IntoItself)
    } else if source.parent() == Some(folder) {
        Err(MoveError::SameFolder)
    } else {
        Ok(())
    }
}

/// Where `path` is once `from` became `to`; `None` when it did not move.
pub fn rebase(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.into()
    } else {
        to.join(rest)
    })
}

/// Height of the band at the top and bottom of the tree that scrolls it.
pub const EDGE: f32 = 32.;
const SLOWEST: f32 = 60.;
const FASTEST: f32 = 900.;

/// Pixels per second to scroll while dragging with the pointer at `y`, for a tree from `top`
/// to `bottom`: negative near the top, faster closer to the edge, zero elsewhere or outside.
pub fn edge_speed(y: f32, top: f32, bottom: f32) -> f32 {
    let band = EDGE.min((bottom - top) / 2.);
    if band <= 0. || y < top || y > bottom {
        return 0.;
    }
    let speed = |depth: f32| SLOWEST + (FASTEST - SLOWEST) * (depth / band);
    if y < top + band {
        -speed(top + band - y)
    } else if y > bottom - band {
        speed(y - (bottom - band))
    } else {
        0.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> &Path {
        Path::new(text)
    }

    #[test]
    fn a_name_is_one_plain_entry() {
        assert_eq!(check_name(""), Err(NameError::Empty));
        assert_eq!(check_name("  "), Err(NameError::Empty));
        assert_eq!(check_name("a/b"), Err(NameError::Separator));
        assert_eq!(check_name("/a"), Err(NameError::Separator));
        assert_eq!(check_name("."), Err(NameError::Reserved));
        assert_eq!(check_name(".."), Err(NameError::Reserved));
        for good in ["a.rs", ".env", "nombre copy 2"] {
            assert_eq!(check_name(good), Ok(()));
        }
        // What only Windows refuses.
        for name in ["...", "a:b", "nul"] {
            assert_eq!(check_name(name).is_err(), cfg!(windows), "{name}");
        }
    }

    #[test]
    fn windows_names_never_reach_another_file() {
        for name in ["a.txt:b", r"a\b", "a*", "a?", "\"a\"", "a\tb", "<a>", "a|b"] {
            assert_eq!(
                check_windows_name(name),
                Err(NameError::Character),
                "{name}"
            );
        }
        for name in ["a.", "a ", "..."] {
            assert_eq!(check_windows_name(name), Err(NameError::Ending), "{name}");
        }
        for name in ["nul", "Con.txt", "COM1", "lpt9.log", "com¹"] {
            assert_eq!(check_windows_name(name), Err(NameError::Reserved), "{name}");
        }
        for name in ["a.rs", ".env", "console", "comm", "common.rs", "año 1.txt"] {
            assert_eq!(check_windows_name(name), Ok(()), "{name}");
        }
    }

    #[test]
    fn copies_are_numbered_and_keep_the_extension_of_a_file() {
        let name = |text: &str, folder, n| copy_name(OsStr::new(text), folder, n);
        assert_eq!(name("a.rs", false, 0), "a.rs");
        assert_eq!(name("a.rs", false, 1), "a copy.rs");
        assert_eq!(name("a.rs", false, 2), "a copy 2.rs");
        assert_eq!(name("v1.0", true, 1), "v1.0 copy");
        assert_eq!(name(".env", false, 1), ".env copy");
        assert_eq!(name("Makefile", false, 3), "Makefile copy 3");
    }

    #[test]
    fn only_paths_below_the_root_are_inside() {
        assert!(is_inside(path("a/b")));
        for outside in ["", "/a", "..", "a/../../b", "./a"] {
            assert!(!is_inside(path(outside)), "{outside}");
        }
    }

    #[test]
    fn a_drop_goes_to_the_folder_of_the_row_or_to_the_root() {
        assert_eq!(target_folder(Some((path("a/b"), true))), path("a/b"));
        assert_eq!(target_folder(Some((path("a/b.rs"), false))), path("a"));
        assert_eq!(target_folder(Some((path("b.rs"), false))), path(""));
        assert_eq!(target_folder(None), path(""));
    }

    #[test]
    fn a_folder_never_goes_into_itself() {
        assert_eq!(check_move(path("a"), path("a")), Err(MoveError::IntoItself));
        assert_eq!(
            check_move(path("a"), path("a/b")),
            Err(MoveError::IntoItself)
        );
        assert_eq!(
            check_move(path("a/b"), path("a")),
            Err(MoveError::SameFolder)
        );
        assert_eq!(check_move(path(""), path("a")), Err(MoveError::Outside));
        assert_eq!(check_move(path("a"), path("../x")), Err(MoveError::Outside));
        assert_eq!(check_move(path("a"), path("ab")), Ok(()));
        assert_eq!(check_move(path("a/b"), path("")), Ok(()));
    }

    #[test]
    fn rebasing_follows_the_moved_path_and_nothing_alike() {
        let at = |p: &str| rebase(path(p), path("a"), path("x/a"));
        assert_eq!(at("a"), Some("x/a".into()));
        assert_eq!(at("a/b.rs"), Some("x/a/b.rs".into()));
        assert_eq!(at("ab/b.rs"), None);
    }

    #[test]
    fn the_history_is_bounded_and_pops_the_newest_first() {
        let mut history = History::default();
        assert_eq!(history.pop(), None);
        for i in 0..HISTORY_LIMIT + 5 {
            history.push(Done::Moved {
                from: i.to_string().into(),
                to: "x".into(),
            });
        }
        let mut left = Vec::new();
        while let Some(Done::Moved { from, .. }) = history.pop() {
            left.push(from);
        }
        assert_eq!(left.len(), HISTORY_LIMIT);
        assert_eq!(left.first(), Some(&PathBuf::from("54")));
        assert_eq!(left.last(), Some(&PathBuf::from("5")));
    }

    #[test]
    fn every_step_has_a_safe_inverse() {
        let renamed = Done::Moved {
            from: "a/x".into(),
            to: "a/y".into(),
        };
        assert_eq!(renamed.operation(), Operation::Rename);
        assert_eq!(
            renamed.inverse(),
            Inverse::MoveBack {
                from: path("a/y"),
                to: path("a/x")
            }
        );
        let moved = Done::Moved {
            from: "a/x".into(),
            to: "x".into(),
        };
        assert_eq!(moved.operation(), Operation::Move);
        let copied = Done::Copied {
            path: "c".into(),
            stamp: "s".into(),
        };
        assert_eq!(
            copied.inverse(),
            Inverse::TrashIfUnchanged {
                path: path("c"),
                stamp: "s"
            }
        );
        let created = Done::Created {
            path: "d".into(),
            folder: true,
            stamp: "s".into(),
        };
        assert_eq!(created.operation(), Operation::NewFolder);
        assert!(matches!(
            created.inverse(),
            Inverse::TrashIfUnchanged { .. }
        ));
        let deleted = Done::Deleted {
            path: "e".into(),
            stamp: "s".into(),
            ticket: "t".into(),
        };
        assert!(matches!(
            deleted.inverse(),
            Inverse::Restore { ticket: "t", .. }
        ));
    }

    #[test]
    fn the_scroll_grows_toward_an_edge_and_stops_away_from_it() {
        let at = |y| edge_speed(y, 100., 400.);
        assert_eq!(at(250.), 0.);
        assert_eq!(at(99.), 0.);
        assert_eq!(at(401.), 0.);
        assert!(at(130.) < 0. && at(101.) < at(130.));
        assert!(at(370.) > 0. && at(399.) > at(370.));
        assert_eq!(at(100.), -at(400.));
        // A tree shorter than two bands still has no overlap.
        assert_eq!(edge_speed(10., 0., 20.), 0.);
    }
}
