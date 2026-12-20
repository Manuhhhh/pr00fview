//! Use case: review loading and line marks, exercised with fakes only.
mod support;

use std::{io, path::Path};

use proofview_core::application::review::{LineMark, load_review};
use support::{LineFns, LineThms, MemFiles};

const RUST: &str = "fn cell_index(x: i32) {}\n}\nfn helper() {}\nfn sorry_fn() {}\n";
const LEAN: &str = "theorem demo.cell_index_bounds : demo.cell_index x := by\n  trivial\ntheorem demo.sorry_fn_ok : demo.sorry_fn := by\n  sorry\n";

fn files() -> MemFiles {
    MemFiles::default()
        .with("lib.rs", RUST)
        .with("spec.lean", LEAN)
}

fn load(files: &MemFiles, module: &str) -> io::Result<proofview_core::application::review::Review> {
    load_review(
        files,
        &LineFns,
        &LineThms,
        Path::new("lib.rs"),
        Path::new("spec.lean"),
        module,
    )
}

#[test]
fn marks_follow_the_qualified_name_links() {
    let review = load(&files(), "demo").unwrap();
    assert_eq!(review.mark(1), LineMark::Linked);
    assert_eq!(review.mark(2), LineMark::NotAFunction);
    assert_eq!(review.mark(3), LineMark::NoContract);
    assert_eq!(review.mark(4), LineMark::HasSorry);
}

#[test]
fn review_keeps_source_text_and_the_linked_contract() {
    let review = load(&files(), "demo").unwrap();
    assert_eq!(review.source, RUST);
    assert_eq!(review.linked.len(), 3);
    assert_eq!(review.linked[0].function.name, "cell_index");
    assert_eq!(review.linked[0].contracts[0].name, "demo.cell_index_bounds");
}

#[test]
fn a_different_module_links_nothing() {
    let review = load(&files(), "grid").unwrap();
    assert_eq!(review.mark(1), LineMark::NoContract);
    assert_eq!(review.mark(4), LineMark::NoContract);
}

#[test]
fn missing_source_is_reported_as_not_found() {
    let files = MemFiles::default().with("spec.lean", LEAN);
    let err = load(&files, "demo").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
}

#[test]
fn non_utf8_source_keeps_the_cli_message() {
    let files = MemFiles::default()
        .with("lib.rs", vec![0xff])
        .with("spec.lean", LEAN);
    let err = load(&files, "demo").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert_eq!(err.to_string(), "stream did not contain valid UTF-8");
}
