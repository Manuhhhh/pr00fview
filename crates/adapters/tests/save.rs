//! Atomic file replacement through the public `FileWriter` port, on disposable directories.
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
use std::{fs, path::Path};

use pr00fview_core::{
    application::{save::SaveError, workspace::discover},
    ports::files::{FileReader, FileWriter},
};
use verify_core::files::{FsFiles, save_rust_file};

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[cfg(unix)]
#[test]
fn a_discovered_file_in_a_linked_src_outside_the_workspace_cannot_be_saved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("workspace");
    let outside = dir.path().join("workspace-other");
    let src = root.join("src");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("a.rs"), "old").unwrap();
    symlink(&outside, &src).unwrap();
    let targets = discover(&FsFiles, &root).unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].rust, src.join("a.rs"));

    let result = save_rust_file(Some(&root), &targets[0].rust, "old", "new");
    assert_eq!(fs::read(outside.join("a.rs")).unwrap(), b"old");
    assert_eq!(fs::read_link(&src).unwrap(), outside);
    assert_eq!(names(&outside), ["a.rs"]);
    assert_eq!(names(&root), ["src"]);
    let SaveError::Write(err) = result.unwrap_err() else {
        panic!("expected a write refusal");
    };
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        err.to_string(),
        format!(
            "refusing to save outside the workspace: {}",
            targets[0].rust.display()
        )
    );
}

#[test]
fn an_explicit_lean_file_can_still_be_read_but_cannot_be_saved() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("proof.lean");
    fs::write(&file, "old").unwrap();
    assert_eq!(FsFiles.read(&file).unwrap(), b"old");

    let result = save_rust_file(None, &file, "old", "new");
    assert_eq!(fs::read(&file).unwrap(), b"old");
    assert_eq!(names(dir.path()), ["proof.lean"]);
    let SaveError::Write(err) = result.unwrap_err() else {
        panic!("expected a write refusal");
    };
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(
        err.to_string(),
        format!("refusing to save a non-Rust file: {}", file.display())
    );
}

#[test]
fn a_normal_rust_file_can_be_saved_in_workspace_and_explicit_modes() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    fs::create_dir(&src).unwrap();
    let file = src.join("a.rs");
    fs::write(&file, "old").unwrap();

    save_rust_file(Some(dir.path()), &file, "old", "workspace edit").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"workspace edit");
    save_rust_file(None, &file, "workspace edit", "explicit edit").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"explicit edit");
    assert_eq!(names(&src), ["a.rs"]);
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

#[cfg(unix)]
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

#[cfg(unix)]
#[test]
fn a_symlink_target_is_refused_and_its_destination_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.rs");
    let link = dir.path().join("link.rs");
    fs::write(&real, "precious").unwrap();
    symlink(&real, &link).unwrap();
    let err = save_rust_file(Some(dir.path()), &link, "precious", "overwritten").unwrap_err();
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

#[cfg(unix)]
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

#[test]
fn a_workspace_without_src_skips_hidden_and_target_directories_on_disk() {
    let root = tempfile::tempdir().unwrap();
    for rel in ["crates/a/src/lib.rs", "target/debug/gen.rs", ".git/hook.rs"] {
        let file = root.path().join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    let targets = discover(&FsFiles, root.path()).unwrap();
    let rust: Vec<_> = targets.into_iter().map(|t| t.rust).collect();
    assert_eq!(rust, vec![root.path().join("crates/a/src/lib.rs")]);
}

#[cfg(unix)]
#[test]
fn workspace_text_saves_compare_before_writing_and_stay_inside_root() {
    use verify_core::files::save_workspace_file;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    for name in [
        "Proof.lean",
        "Cargo.toml",
        "index.js",
        "types.ts",
        "code.c",
        "LICENSE",
    ] {
        let path = root.join(name);
        fs::write(&path, "original").unwrap();
        save_workspace_file(&root, &path, "original", "edited").unwrap();
        assert!(matches!(
            save_workspace_file(&root, &path, "original", "new"),
            Err(SaveError::ChangedOnDisk)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "edited");
    }
    let outside = dir.path().join("other.toml");
    fs::write(&outside, "outside").unwrap();
    symlink(&outside, root.join("link.toml")).unwrap();
    for path in [&outside, &root.join("link.toml")] {
        assert!(save_workspace_file(&root, path, "outside", "changed").is_err());
    }
    assert_eq!(fs::read_to_string(outside).unwrap(), "outside");
}
