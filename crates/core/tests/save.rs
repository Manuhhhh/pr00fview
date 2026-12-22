//! Use case: save an edited file only when the disk still holds what the editor opened.
use std::{cell::RefCell, collections::HashMap, io, path::Path, path::PathBuf};

use pr00fview_core::{
    application::save::{SaveError, save_file},
    ports::files::{FileReader, FileWriter},
};

/// One-file disk that records every write attempt.
struct Disk {
    files: RefCell<HashMap<PathBuf, Vec<u8>>>,
    read_error: Option<io::ErrorKind>,
    write_error: Option<&'static str>,
    writes: RefCell<Vec<(PathBuf, Vec<u8>)>>,
}

impl Disk {
    fn holding(text: &[u8]) -> Self {
        Self {
            files: RefCell::new(HashMap::from([(PathBuf::from("src/a.rs"), text.to_vec())])),
            read_error: None,
            write_error: None,
            writes: RefCell::default(),
        }
    }

    fn on_disk(&self) -> Vec<u8> {
        self.files.borrow()[Path::new("src/a.rs")].clone()
    }
}

impl FileReader for Disk {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if let Some(kind) = self.read_error {
            return Err(io::Error::new(kind, "denied by the fake"));
        }
        self.files
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing"))
    }
}

impl FileWriter for Disk {
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.writes
            .borrow_mut()
            .push((path.to_path_buf(), bytes.to_vec()));
        if let Some(message) = self.write_error {
            return Err(io::Error::other(message));
        }
        self.files
            .borrow_mut()
            .insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }
}

#[test]
fn an_unchanged_file_is_replaced_by_exactly_the_edited_text() {
    let disk = Disk::holding(b"fn a() {}\n");
    save_file(
        &disk,
        Path::new("src/a.rs"),
        "fn a() {}\n",
        "fn b() {}\n// ñ\n",
    )
    .unwrap();
    assert_eq!(disk.on_disk(), "fn b() {}\n// ñ\n".as_bytes());
    assert_eq!(disk.writes.borrow().len(), 1, "one write, no more");
}

#[test]
fn a_file_that_changed_on_disk_is_not_written() {
    let disk = Disk::holding(b"fn a() { /* changed elsewhere */ }\n");
    let err = save_file(&disk, Path::new("src/a.rs"), "fn a() {}\n", "fn b() {}\n").unwrap_err();
    assert!(matches!(err, SaveError::ChangedOnDisk), "{err:?}");
    assert!(disk.writes.borrow().is_empty(), "nothing is written");
    assert_eq!(disk.on_disk(), b"fn a() { /* changed elsewhere */ }\n");
    assert!(err.to_string().contains("cambi"), "{err}");
}

#[test]
fn a_file_that_is_no_longer_utf8_counts_as_changed() {
    let disk = Disk::holding(&[0xff, 0xfe]);
    let err = save_file(&disk, Path::new("src/a.rs"), "fn a() {}\n", "x").unwrap_err();
    assert!(matches!(err, SaveError::ChangedOnDisk), "{err:?}");
    assert!(disk.writes.borrow().is_empty());
}

#[test]
fn an_unreadable_file_is_not_written() {
    let mut disk = Disk::holding(b"fn a() {}\n");
    disk.read_error = Some(io::ErrorKind::PermissionDenied);
    let err = save_file(&disk, Path::new("src/a.rs"), "fn a() {}\n", "x").unwrap_err();
    assert!(
        matches!(&err, SaveError::Unreadable(e) if e.kind() == io::ErrorKind::PermissionDenied)
    );
    assert!(err.to_string().contains("denied by the fake"), "{err}");
    assert!(disk.writes.borrow().is_empty());
    assert_eq!(disk.on_disk(), b"fn a() {}\n");
}

#[test]
fn a_missing_file_is_unreadable_and_is_not_created() {
    let disk = Disk::holding(b"");
    let err = save_file(&disk, Path::new("src/gone.rs"), "x", "y").unwrap_err();
    assert!(matches!(err, SaveError::Unreadable(_)), "{err:?}");
    assert!(disk.writes.borrow().is_empty());
}

#[test]
fn a_write_failure_keeps_the_original_message() {
    let mut disk = Disk::holding(b"fn a() {}\n");
    disk.write_error = Some("disk full");
    let err = save_file(&disk, Path::new("src/a.rs"), "fn a() {}\n", "x").unwrap_err();
    assert!(matches!(&err, SaveError::Write(e) if e.to_string() == "disk full"));
    assert_eq!(err.to_string(), "disk full");
    assert_eq!(disk.on_disk(), b"fn a() {}\n");
}
