//! Directory listing through the public `FileLister` port.
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::{fs, io, path::PathBuf};

use pr00fview_core::ports::files::FileLister;
use verify_core::files::FsFiles;

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("pr00fview-files-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn touch(&self, rel: &str) {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn lists_matching_files_sorted_and_recursive_on_request() {
    let dir = Scratch::new("recursive");
    for f in ["b.rs", "a.rs", "sub/c.rs", "sub/deep/d.rs", "notes.txt"] {
        dir.touch(f);
    }
    let names = |recursive| {
        FsFiles
            .list(&dir.0, "rs", recursive)
            .unwrap()
            .iter()
            .map(|p| {
                let p = p.strip_prefix(&dir.0).unwrap();
                p.to_str().unwrap().replace(std::path::MAIN_SEPARATOR, "/")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(names(false), ["a.rs", "b.rs"]);
    assert_eq!(names(true), ["a.rs", "b.rs", "sub/c.rs", "sub/deep/d.rs"]);
}

#[cfg(unix)]
#[test]
fn symlinked_files_and_directories_are_not_followed() {
    let dir = Scratch::new("symlink");
    let outside = Scratch::new("symlink-outside");
    outside.touch("secret.rs");
    dir.touch("real.rs");
    symlink(outside.0.join("secret.rs"), dir.0.join("link.rs")).unwrap();
    symlink(&outside.0, dir.0.join("linked_dir")).unwrap();
    let found = FsFiles.list(&dir.0, "rs", true).unwrap();
    assert_eq!(found, [dir.0.join("real.rs")]);
}

#[test]
fn a_missing_directory_is_not_found() {
    let err = FsFiles
        .list(
            &std::env::temp_dir().join("pr00fview-no-such-dir"),
            "rs",
            true,
        )
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
}
