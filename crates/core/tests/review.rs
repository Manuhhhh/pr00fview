//! Use case: review loading and line marks, exercised with fakes only.
mod support;

use std::{io, path::PathBuf};

use pr00fview_core::{
    application::{
        review::{LineMark, load_review},
        standing::review_states,
        workspace::Target,
    },
    domain::{standing::Standing, verdict::grade},
};
use support::{FakeHighlighter, LineFns, LineThms, MemFiles, NoColor};

const RUST: &str = "fn cell_index(x: i32) {}\n}\nfn helper() {}\nfn sorry_fn() {}\n";
const LEAN: &str = "theorem demo.cell_index_bounds : demo.cell_index x := by\n  trivial\ntheorem demo.sorry_fn_ok : demo.sorry_fn := by\n  sorry\n";

fn files() -> MemFiles {
    MemFiles::default()
        .with("lib.rs", RUST)
        .with("spec.lean", LEAN)
}

fn target(lean: &[&str], module: &str) -> Target {
    Target {
        rust: PathBuf::from("lib.rs"),
        lean: lean.iter().map(PathBuf::from).collect(),
        module: module.into(),
    }
}

fn load(files: &MemFiles, module: &str) -> io::Result<pr00fview_core::application::review::Review> {
    load_review(
        files,
        &LineFns,
        &LineThms,
        &NoColor,
        &target(&["spec.lean"], module),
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

#[test]
fn contracts_are_collected_from_every_lean_file_of_the_target() {
    let files = files().with(
        "more.lean",
        "theorem demo.helper_ok : demo.helper := by\n  trivial\n",
    );
    let review = load_review(
        &files,
        &LineFns,
        &LineThms,
        &NoColor,
        &target(&["spec.lean", "more.lean"], "demo"),
    )
    .unwrap();
    assert_eq!(review.mark(1), LineMark::Linked);
    assert_eq!(review.mark(3), LineMark::Linked);
}

#[test]
fn a_target_without_lean_files_has_no_contracts() {
    let review = load_review(
        &files(),
        &LineFns,
        &LineThms,
        &NoColor,
        &target(&[], "demo"),
    )
    .unwrap();
    assert_eq!(review.mark(1), LineMark::NoContract);
}

#[test]
fn a_missing_lean_file_is_reported_as_not_found() {
    let err = load_review(
        &files(),
        &LineFns,
        &LineThms,
        &NoColor,
        &target(&["gone.lean"], "demo"),
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
}

#[test]
fn source_spans_have_one_entry_per_line_and_use_the_file_name() {
    let colors = FakeHighlighter::default();
    let review = load_review(
        &files(),
        &LineFns,
        &LineThms,
        &colors,
        &target(&["spec.lean"], "demo"),
    )
    .unwrap();
    assert_eq!(review.source_spans.len(), RUST.lines().count());
    assert_eq!(
        review.source_spans[0][0].end,
        "fn cell_index(x: i32) {}".len()
    );
    assert_eq!(review.source_spans[0][0].color, Some(1));
    assert!(
        colors
            .calls
            .borrow()
            .contains(&("lib.rs".to_string(), RUST.to_string()))
    );
}

#[test]
fn statement_spans_follow_functions_and_contracts() {
    let colors = FakeHighlighter::default();
    let review = load_review(
        &files(),
        &LineFns,
        &LineThms,
        &colors,
        &target(&["spec.lean"], "demo"),
    )
    .unwrap();
    assert_eq!(review.statement_spans.len(), review.linked.len());
    for (linked, spans) in review.linked.iter().zip(&review.statement_spans) {
        assert_eq!(spans.len(), linked.contracts.len());
    }
    let first = &review.linked[0].contracts[0].statement;
    assert_eq!(review.statement_spans[0][0][0][0].end, first.len());
    assert_eq!(review.statement_spans[0][0][0][0].color, Some(2));
    assert!(
        colors
            .calls
            .borrow()
            .contains(&("lean".to_string(), first.clone()))
    );
    assert!(review.statement_spans[1].is_empty());
}

#[test]
fn a_highlighter_that_finds_nothing_never_fails_the_review() {
    let review = load(&files(), "demo").unwrap();
    assert!(review.source_spans.iter().all(|l| l.is_empty()));
    assert_eq!(review.mark(1), LineMark::Linked);
}

#[test]
fn a_misbehaving_highlighter_is_padded_to_the_text_shape() {
    struct Short;
    impl pr00fview_core::ports::highlight::Highlighter for Short {
        fn highlight(&self, _: &str, _: &str) -> Vec<pr00fview_core::domain::highlight::LineSpans> {
            Vec::new()
        }
    }
    let review = load_review(
        &files(),
        &LineFns,
        &LineThms,
        &Short,
        &target(&["spec.lean"], "demo"),
    )
    .unwrap();
    assert_eq!(review.source_spans.len(), RUST.lines().count());
    assert!(review.source_spans.iter().all(|l| l.is_empty()));
}

#[test]
fn spans_outside_their_line_are_dropped() {
    use pr00fview_core::domain::highlight::{LineSpans, Span};
    struct Wild;
    impl pr00fview_core::ports::highlight::Highlighter for Wild {
        fn highlight(&self, _: &str, text: &str) -> Vec<LineSpans> {
            let span = |start, end| Span {
                start,
                end,
                color: Some(7),
                bold: false,
                italic: false,
            };
            text.lines()
                .map(|_| vec![span(0, 2), span(1, 3), span(4, 4), span(0, 999)])
                .collect()
        }
    }
    let review = load_review(
        &files(),
        &LineFns,
        &LineThms,
        &Wild,
        &target(&["spec.lean"], "demo"),
    )
    .unwrap();
    for (line, spans) in RUST.lines().zip(&review.source_spans) {
        assert_eq!(spans.len(), usize::from(line.len() >= 2), "{line}");
    }
}

#[cfg(unix)]
#[test]
fn a_file_name_that_is_not_utf8_keeps_its_suffix_as_the_language() {
    use pr00fview_core::domain::highlight::language_name;
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let path = PathBuf::from(OsStr::from_bytes(b"a\xff.rs"));
    assert_eq!(language_name(&path), "rs");
    assert_eq!(language_name("dir/Makefile".as_ref()), "Makefile");
}

#[test]
fn a_name_declared_again_by_an_unlinked_theorem_is_never_proved() {
    let files = MemFiles::default()
        .with("lib.rs", RUST)
        .with("spec.lean", "theorem t : True := by\n  trivial\n")
        .with("more.lean", "theorem t : demo.helper := bad\n");
    let review = load_review(
        &files,
        &LineFns,
        &LineThms,
        &NoColor,
        &target(&["spec.lean", "more.lean"], "demo"),
    )
    .unwrap();
    let states = review_states(&review, &[grade("t", Vec::new())]);
    assert_eq!(states.contracts[1][0].standing, Standing::Unverified);
}

#[test]
fn review_reports_what_each_lean_file_could_not_be_read() {
    let files = files().with("more.lean", "SKIP\nSTOP\n");
    let review = load_review(
        &files,
        &LineFns,
        &LineThms,
        &NoColor,
        &target(&["spec.lean", "more.lean"], "demo"),
    )
    .unwrap();
    let unread: Vec<_> = review
        .unread
        .iter()
        .map(|u| (u.path.to_str().unwrap(), u.line, u.reason, u.stops))
        .collect();
    assert_eq!(
        unread,
        [
            ("more.lean", 1, "skipped here", false),
            ("more.lean", 2, "stopped here", true),
        ]
    );
}
