//! Domain policies: qualified-name linking and theorem-name validity.
use proofview_core::domain::{
    link::link,
    symbols::{RustFn, Theorem, is_simple_name},
};

fn func(name: &str, line: usize) -> RustFn {
    RustFn {
        name: name.to_string(),
        line,
    }
}

fn thm(name: &str, statement: &str) -> Theorem {
    Theorem {
        name: name.to_string(),
        line: 1,
        statement: statement.to_string(),
        has_sorry: false,
    }
}

#[test]
fn links_on_the_qualified_name_as_a_whole_word() {
    let linked = link(
        "m",
        &[func("cell_index", 1)],
        &[thm("a.b", "m.cell_index x")],
    );
    assert_eq!(linked[0].contracts.len(), 1);
    assert_eq!(linked[0].contracts[0].name, "a.b");
}

#[test]
fn a_prefix_of_the_function_name_does_not_link() {
    let linked = link("m", &[func("cell", 1)], &[thm("a", "m.cell_index x")]);
    assert!(linked[0].contracts.is_empty());
}

#[test]
fn a_longer_identifier_ending_in_the_qualified_name_does_not_link() {
    let linked = link("m", &[func("cell", 1)], &[thm("a", "xm.cell x")]);
    assert!(linked[0].contracts.is_empty());
}

#[test]
fn every_theorem_that_mentions_the_function_is_kept() {
    let theorems = [thm("a", "m.f x"), thm("b", "m.g x"), thm("c", "(m.f y)")];
    let linked = link("m", &[func("f", 1)], &theorems);
    let names: Vec<_> = linked[0]
        .contracts
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, ["a", "c"]);
}

#[test]
fn function_without_theorem_has_no_contract() {
    let linked = link("m", &[func("lonely", 1)], &[]);
    assert!(linked[0].contracts.is_empty());
    assert_eq!(linked[0].function.line, 1);
}

#[test]
fn only_dotted_lean_identifiers_are_simple_names() {
    assert!(is_simple_name("demo.cell_index_bounds"));
    assert!(is_simple_name("a.b'"));
    assert!(!is_simple_name(""));
    assert!(!is_simple_name("bad:=name"));
    assert!(!is_simple_name("1abc"));
    assert!(!is_simple_name("a..b"));
}
