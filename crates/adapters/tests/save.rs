//! Atomic file replacement through the public `FileWriter` port, on disposable directories.
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

use proofview_core::ports::files::FileWriter;
use verify_core::files::FsFiles;

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn the_content_is_replaced_and_no_temp_file_stays() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.rs");
    fs::write(&file, "old").unwrap();
    FsFiles.write(&file, "new ñ\n".as_bytes()).unwrap();
    assert_eq!(fs::read(&file).unwrap(), "new ñ\n".as_bytes());
    assert_eq!(names(dir.path()), ["a.rs"]);
}

#[test]
fn permissions_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("run.rs");
    fs::write(&file, "old").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
    FsFiles.write(&file, b"new").unwrap();
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o751
    );
}

#[test]
fn a_symlink_target_is_refused_and_its_destination_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.rs");
    let link = dir.path().join("link.rs");
    fs::write(&real, "precious").unwrap();
    symlink(&real, &link).unwrap();
    let err = FsFiles.write(&link, b"overwritten").unwrap_err();
    assert!(err.to_string().contains("symlink"), "{err}");
    assert_eq!(fs::read(&real).unwrap(), b"precious");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(names(dir.path()), ["link.rs", "real.rs"]);
}

#[test]
fn a_missing_file_is_an_error_and_is_not_created() {
    let dir = tempfile::tempdir().unwrap();
    let err = FsFiles
        .write(&dir.path().join("gone.rs"), b"x")
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    assert!(names(dir.path()).is_empty());
}

#[test]
fn a_directory_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub.rs");
    fs::create_dir(&sub).unwrap();
    assert!(FsFiles.write(&sub, b"x").is_err());
    assert_eq!(names(dir.path()), ["sub.rs"]);
    assert!(sub.is_dir());
}

#[test]
fn a_failed_write_leaves_the_original_and_no_temp_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.rs");
    fs::write(&file, "original").unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let result = FsFiles.write(&file, b"new");
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    // Root ignores directory permissions, so only check the failure when it applies.
    if result.is_ok() {
        return;
    }
    assert_eq!(fs::read(&file).unwrap(), b"original");
    assert_eq!(names(dir.path()), ["a.rs"]);
}
