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

/// The definition: a theorem is a contract of a function when its statement mentions the
/// qualified name as a whole word, in theorem order.
fn reference(module: &str, fns: &[RustFn], theorems: &[Theorem]) -> Vec<(String, Vec<String>)> {
    use proofview_core::domain::symbols::contains_word;
    fns.iter()
        .map(|f| {
            let qualified = format!("{module}.{}", f.name);
            let names = theorems
                .iter()
                .filter(|t| contains_word(&t.statement, &qualified))
                .map(|t| t.name.clone())
                .collect();
            (f.name.clone(), names)
        })
        .collect()
}

#[test]
fn linking_matches_the_whole_word_definition_on_tricky_statements() {
    let fns = [
        func("f", 1),
        func("f1", 2),
        func("f10", 3),
        func("f", 4), // same name twice: both keep their contracts
        func("é", 5),
        func("g'", 6),
        func("missing", 7),
    ];
    let theorems = [
        thm("t0", "m.f x ⦃ i => 0 ≤ i ⦄"),
        thm("t1", "m.f1 x ∧ m.f10 y"),
        thm("t2", "m.f.x = 1"),          // continues with '.': not f
        thm("t3", "xm.f x"),             // glued before: not f
        thm("t4", "(m.f) ∧ [m.f]"),      // punctuation boundaries
        thm("t5", "m.f m.f m.f"),        // repeated: listed once
        thm("t6", "m.é + m.g' - m.g'x"), // unicode and primes
        thm("t7", "m.f10"),
        thm("t8", ""),
        thm("t9", "m.f\nm.f1"),
    ];
    let linked = link("m", &fns, &theorems);
    let got: Vec<(String, Vec<String>)> = linked
        .iter()
        .map(|l| {
            (
                l.function.name.clone(),
                l.contracts.iter().map(|t| t.name.clone()).collect(),
            )
        })
        .collect();
    assert_eq!(got, reference("m", &fns, &theorems));
    assert_eq!(got[0].1, ["t0", "t4", "t5", "t9"]);
    // A module the index cannot tokenize still follows the definition.
    let odd = [thm("u", "a-b.f x")];
    let want = reference("a-b", &fns[..1], &odd);
    let got = link("a-b", &fns[..1], &odd);
    assert_eq!(got[0].contracts.len(), want[0].1.len());
}
