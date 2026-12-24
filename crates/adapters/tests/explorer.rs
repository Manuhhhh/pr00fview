//! Every operation on disposable folders. The trash tests run in a child process whose HOME
//! and XDG_DATA_HOME are inside the same temporary directory, never the user's. Windows has one
//! Recycle Bin for each user: there they take out of it exactly what they put.
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use pr00fview_core::{
    domain::explorer::Done,
    ports::explorer::{Explorer, Failure},
};
use verify_core::explorer::LocalExplorer;

#[cfg(windows)]
use pr00fview_core::domain::files::plain;

const E: LocalExplorer = LocalExplorer;

fn write(root: &Path, path: &str, text: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, text).unwrap();
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

fn p(path: &str) -> &Path {
    Path::new(path)
}

fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    write(&root, "a.txt", "one");
    write(&root, "dir/b.txt", "two");
    (dir, root)
}

#[test]
fn creating_never_touches_an_existing_entry() {
    let (_dir, root) = project();
    E.create(&root, p("dir/new.rs"), false).unwrap();
    E.create(&root, p("fresh"), true).unwrap();
    assert_eq!(read(&root, "dir/new.rs"), "");
    assert_eq!(E.create(&root, p("a.txt"), false), Err(Failure::Taken));
    assert_eq!(E.create(&root, p("dir"), true), Err(Failure::Taken));
    assert_eq!(E.create(&root, p("../x"), false), Err(Failure::Outside));
    assert_eq!(read(&root, "a.txt"), "one");
    assert_eq!(E.empty_folders(&root), [PathBuf::from("fresh")]);
}

#[test]
fn renaming_and_moving_never_overwrite_and_can_be_undone() {
    let (_dir, root) = project();
    write(&root, "dir/a.txt", "keep");
    assert_eq!(
        E.relocate(&root, p("a.txt"), p("dir/a.txt")),
        Err(Failure::Taken)
    );
    // A folder onto an empty folder is where a plain rename would overwrite.
    fs::create_dir(root.join("empty")).unwrap();
    assert_eq!(E.relocate(&root, p("dir"), p("empty")), Err(Failure::Taken));
    assert_eq!(
        E.relocate(&root, p("dir"), p("dir/inside")),
        Err(Failure::IntoItself)
    );
    let moved = E.relocate(&root, p("a.txt"), p("empty/z.txt")).unwrap();
    write(&root, "a.txt", "other");
    assert_eq!(E.undo(&root, &moved), Err(Failure::Taken));
    assert_eq!(read(&root, "a.txt"), "other");
    assert_eq!(read(&root, "empty/z.txt"), "one");
    fs::remove_file(root.join("a.txt")).unwrap();
    E.undo(&root, &moved).unwrap();
    assert_eq!(read(&root, "a.txt"), "one");
}

#[test]
fn a_cut_entry_takes_a_free_name_where_it_lands() {
    let (_dir, root) = project();
    write(&root, "dir/a.txt", "theirs");
    let done = E.move_into(&root, p("a.txt"), p("dir")).unwrap();
    assert!(matches!(done, Done::Moved { ref to, .. } if to == p("dir/a copy.txt")));
    assert_eq!(read(&root, "dir/a.txt"), "theirs");
    E.undo(&root, &done).unwrap();
    assert_eq!(read(&root, "a.txt"), "one");
    assert_eq!(
        E.move_into(&root, p("dir"), p("dir")),
        Err(Failure::IntoItself)
    );
}

#[cfg(unix)]
#[test]
fn a_copy_gets_a_free_name_and_keeps_links_as_links() {
    let (dir, root) = project();
    write(dir.path(), "outside.txt", "secret");
    symlink(dir.path().join("outside.txt"), root.join("dir/link")).unwrap();
    for expected in ["a copy.txt", "a copy 2.txt"] {
        let done = E.copy(&root, p("a.txt"), p("")).unwrap();
        assert!(matches!(done, Done::Copied { ref path, .. } if path == p(expected)));
    }
    E.copy(&root, p("dir"), p("")).unwrap();
    assert_eq!(read(&root, "dir copy/b.txt"), "two");
    let link = fs::symlink_metadata(root.join("dir copy/link")).unwrap();
    assert!(link.is_symlink());
    assert_eq!(E.copy(&root, p("dir"), p("dir")), Err(Failure::IntoItself));
    assert!(fs::read_dir(&root).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".pr00fview-copy-")
    }));
}

#[cfg(unix)]
#[test]
fn a_link_is_the_target_of_an_operation_and_never_a_way_out() {
    let (dir, root) = project();
    let outside = dir.path().join("outside");
    write(&outside, "a.txt", "theirs");
    symlink(&outside, root.join("out")).unwrap();
    for refused in [
        E.create(&root, p("out/new"), false),
        E.relocate(&root, p("out/a.txt"), p("mine")),
        E.relocate(&root, p("a.txt"), p("out/mine")),
        E.copy(&root, p("a.txt"), p("out")),
        E.copy(&root, p("out/a.txt"), p("")),
        E.trash(&root, p("out/a.txt")),
        E.trash(&root, p("")),
    ] {
        assert_eq!(refused, Err(Failure::Outside));
    }
    assert_eq!(E.folder(&root, p("out")), Err(Failure::Outside));
    E.relocate(&root, p("out"), p("renamed")).unwrap();
    assert!(
        fs::symlink_metadata(root.join("renamed"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(read(&outside, "a.txt"), "theirs");
}

/// Runs the named test again with an isolated HOME and XDG_DATA_HOME.
fn isolated(name: &str, body: fn(&Path)) {
    const SCRATCH: &str = "PR00FVIEW_TRASH_SCRATCH";
    if let Some(scratch) = std::env::var_os(SCRATCH).map(PathBuf::from) {
        let data = PathBuf::from(std::env::var_os("XDG_DATA_HOME").unwrap());
        assert!(data.starts_with(&scratch), "the trash is not isolated");
        body(&scratch);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().canonicalize().unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(SCRATCH, &scratch)
        .env("HOME", scratch.join("home"))
        .env("XDG_DATA_HOME", scratch.join("data"))
        .status()
        .unwrap();
    #[cfg(windows)]
    trash::os_limited::purge_all(recycled(&scratch)).unwrap();
    assert!(status.success());
}

/// What the Recycle Bin holds from inside `scratch`.
#[cfg(windows)]
fn recycled(scratch: &Path) -> Vec<trash::TrashItem> {
    let scratch = plain(scratch.into());
    let all = trash::os_limited::list().unwrap().into_iter();
    all.filter(|item| item.original_parent.starts_with(&scratch))
        .collect()
}

/// The content of the only trashed `path` of the project, or of a file inside it.
fn read_trashed(scratch: &Path, path: &str, inside: &str) -> String {
    #[cfg(windows)]
    let kept = {
        let mut found = recycled(scratch);
        found.retain(|item| item.name == path);
        assert_eq!(found.len(), 1);
        PathBuf::from(&found[0].id)
    };
    #[cfg(not(windows))]
    let kept = scratch.join("data/Trash/files").join(path);
    fs::read_to_string(if inside.is_empty() {
        kept
    } else {
        kept.join(inside)
    })
    .unwrap()
}

fn trash_project(scratch: &Path) -> PathBuf {
    let root = scratch.join("project");
    write(&root, "a.txt", "one");
    write(&root, "dir/b.txt", "two");
    root
}

#[test]
fn a_deletion_goes_to_the_trash_and_undo_restores_that_exact_entry() {
    isolated(
        "a_deletion_goes_to_the_trash_and_undo_restores_that_exact_entry",
        |scratch| {
            let root = trash_project(scratch);
            let first = E.trash(&root, p("a.txt")).unwrap();
            assert!(!root.join("a.txt").exists());
            assert_eq!(read_trashed(scratch, "a.txt", ""), "one");
            // A second file of the same name, deleted later.
            write(&root, "a.txt", "newer");
            E.trash(&root, p("a.txt")).unwrap();
            write(&root, "a.txt", "current");
            assert_eq!(E.undo(&root, &first), Err(Failure::Taken));
            assert_eq!(read(&root, "a.txt"), "current");
            fs::remove_file(root.join("a.txt")).unwrap();
            E.undo(&root, &first).unwrap();
            assert_eq!(read(&root, "a.txt"), "one");
            assert_eq!(E.undo(&root, &first), Err(Failure::Taken));

            let folder = E.trash(&root, p("dir")).unwrap();
            E.undo(&root, &folder).unwrap();
            assert_eq!(read(&root, "dir/b.txt"), "two");
        },
    );
}

#[test]
fn undoing_a_creation_or_a_copy_trashes_it_only_when_unchanged() {
    isolated(
        "undoing_a_creation_or_a_copy_trashes_it_only_when_unchanged",
        |scratch| {
            let root = trash_project(scratch);
            let created = E.create(&root, p("new.txt"), false).unwrap();
            write(&root, "new.txt", "typed");
            assert_eq!(E.undo(&root, &created), Err(Failure::Changed));
            assert_eq!(read(&root, "new.txt"), "typed");

            let folder = E.create(&root, p("made"), true).unwrap();
            write(&root, "made/x", "");
            assert_eq!(E.undo(&root, &folder), Err(Failure::Changed));

            let copy = E.copy(&root, p("dir"), p("")).unwrap();
            E.undo(&root, &copy).unwrap();
            assert!(!root.join("dir copy").exists());
            assert_eq!(read_trashed(scratch, "dir copy", "b.txt"), "two");
        },
    );
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_copies_without_leftovers() {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir_all(d.join("ro/inner")).unwrap();
    fs::write(d.join("ro/inner/f"), "x").unwrap();
    fs::create_dir(d.join("dst")).unwrap();
    let mode = |p: &str, m| fs::set_permissions(d.join(p), fs::Permissions::from_mode(m));
    mode("ro/inner", 0o555).unwrap();
    mode("ro", 0o555).unwrap();
    let done = verify_core::explorer::LocalExplorer.copy(d, Path::new("ro"), Path::new("dst"));
    let names: Vec<_> = fs::read_dir(d.join("dst"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let copied = fs::metadata(d.join("dst/ro")).map(|m| m.permissions().mode() & 0o777);
    for p in ["ro", "ro/inner", "dst/ro", "dst/ro/inner"] {
        let _ = mode(p, 0o755);
    }
    assert!(done.is_ok(), "{done:?}");
    assert_eq!(names, ["ro"]);
    assert_eq!(copied.unwrap(), 0o555);
}

#[test]
fn only_the_capitals_of_a_name_can_change() {
    let (_dir, root) = project();
    let names = |at: &Path| -> Vec<_> {
        let all = fs::read_dir(at).unwrap();
        let mut all: Vec<_> = all.map(|e| e.unwrap().file_name()).collect();
        all.sort();
        all
    };
    let file = E.relocate(&root, p("a.txt"), p("A.txt")).unwrap();
    E.relocate(&root, p("dir"), p("Dir")).unwrap();
    assert_eq!(names(&root), ["A.txt", "Dir"]);
    assert_eq!(read(&root, "A.txt"), "one");
    E.undo(&root, &file).unwrap();
    assert_eq!(names(&root), ["Dir", "a.txt"]);
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_name_that_reaches_another_file_is_refused() {
        let (_dir, root) = project();
        for name in ["a.txt:hidden", "a.txt.", "nul"] {
            assert_eq!(E.create(&root, p(name), false), Err(Failure::Outside));
            let moved = E.relocate(&root, p("dir/b.txt"), p(name));
            assert_eq!(moved, Err(Failure::Outside), "{name}");
        }
        assert_eq!(E.create(&root, p("A.TXT"), false), Err(Failure::Taken));
        assert_eq!(
            E.relocate(&root, p("dir/b.txt"), p("A.TXT")),
            Err(Failure::Taken)
        );
        assert_eq!(read(&root, "a.txt"), "one");
    }

    /// A junction is what any user can make; a link needs a permission.
    #[test]
    fn a_junction_is_never_a_way_out() {
        let (dir, root) = project();
        let outside = dir.path().join("outside");
        write(&outside, "a.txt", "theirs");
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([root.join("out"), outside.clone()])
            .output()
            .unwrap();
        assert!(made.status.success());
        for refused in [
            E.create(&root, p("out/new"), false),
            E.relocate(&root, p("out/a.txt"), p("mine")),
            E.relocate(&root, p("a.txt"), p("out/mine")),
            E.copy(&root, p("a.txt"), p("out")),
            E.copy(&root, p("out/a.txt"), p("")),
            E.trash(&root, p("out/a.txt")),
        ] {
            assert_eq!(refused, Err(Failure::Outside));
        }
        E.relocate(&root, p("out"), p("renamed")).unwrap();
        let meta = fs::symlink_metadata(root.join("renamed")).unwrap();
        assert!(meta.is_symlink());
        assert_eq!(read(&outside, "a.txt"), "theirs");
    }

    #[test]
    fn a_file_in_use_stays_where_it_is() {
        isolated("windows::a_file_in_use_stays_where_it_is", |scratch| {
            let root = trash_project(scratch);
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(root.join("a.txt"))
                .unwrap();
            let moved = E.relocate(&root, p("a.txt"), p("z.txt"));
            assert!(matches!(moved, Err(Failure::Io(_))), "{moved:?}");
            let copied = E.copy(&root, p("a.txt"), p("dir"));
            assert!(matches!(copied, Err(Failure::Io(_))), "{copied:?}");
            let trashed = E.trash(&root, p("a.txt"));
            assert!(matches!(trashed, Err(Failure::NoTrash(_))), "{trashed:?}");
            drop(held);
            assert_eq!(read(&root, "a.txt"), "one");
            assert_eq!(fs::read_dir(root.join("dir")).unwrap().count(), 1);
        });
    }

    #[test]
    fn long_paths_and_read_only_files_are_copied_and_moved() {
        let (_dir, root) = project();
        let deep: PathBuf = ["una carpeta de nombre largo ñ"; 10].iter().collect();
        write(&root, deep.join("a.txt").to_str().unwrap(), "deep");
        let file = root.join(deep.join("a.txt"));
        let mut marked = fs::metadata(&file).unwrap().permissions();
        marked.set_readonly(true);
        fs::set_permissions(&file, marked).unwrap();
        let copied = E.copy(&root, &deep, p("dir")).unwrap();
        assert!(matches!(copied, Done::Copied { .. }));
        let copy = deep.file_name().unwrap();
        assert_eq!(
            fs::read_to_string(root.join("dir").join(copy).join("a.txt")).unwrap(),
            "deep"
        );
        E.relocate(&root, &deep.join("a.txt"), p("near.txt"))
            .unwrap();
        assert_eq!(read(&root, "near.txt"), "deep");
        // Windows removes no read-only file, nor the folder that holds it.
        for left in [
            root.join("near.txt"),
            root.join("dir").join(copy).join("a.txt"),
        ] {
            let mut open = fs::metadata(&left).unwrap().permissions();
            #[expect(clippy::permissions_set_readonly_false)]
            open.set_readonly(false);
            fs::set_permissions(&left, open).unwrap();
        }
    }
}
