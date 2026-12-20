use verify_core::{lean, link, rust};

const RUST: &str = include_str!("fixtures/grid_index.rs");
const LEAN: &str = include_str!("fixtures/GridBounds.lean");

#[test]
fn finds_public_functions_with_line_numbers() {
    let fns = rust::parse_functions(RUST);
    assert_eq!(fns.len(), 1);
    assert_eq!(fns[0].name, "cell_index");
    assert_eq!(fns[0].line, 4);
}

#[test]
fn ignores_functions_inside_cfg_test_modules() {
    let src = "pub fn a() {}\n#[cfg(test)]\nmod tests {\n    fn helper() {}\n}\n";
    let names: Vec<_> = rust::parse_functions(src)
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, ["a"]);
}

#[test]
fn parses_theorem_name_statement_and_line() {
    let ths = lean::parse_theorems(LEAN);
    assert_eq!(ths.len(), 1);
    assert_eq!(ths[0].name, "grid_index.cell_index_bounds");
    assert_eq!(ths[0].line, 7);
    assert!(ths[0].statement.contains("cell_index x y cols"));
    assert!(
        !ths[0].statement.contains("unfold"),
        "proof must not leak into statement"
    );
    assert!(!ths[0].has_sorry);
}

#[test]
fn detects_sorry_in_proof() {
    let src = "theorem m.f_ok (x : I32) : m.f x ⦃ _ => True ⦄ := by\n  sorry\n";
    assert!(lean::parse_theorems(src)[0].has_sorry);
}

#[test]
fn links_theorem_to_function_by_qualified_name() {
    let fns = rust::parse_functions(RUST);
    let ths = lean::parse_theorems(LEAN);
    let report = link::link("grid_index", &fns, &ths);
    assert_eq!(report.len(), 1);
    assert_eq!(report[0].function.name, "cell_index");
    assert_eq!(report[0].contracts.len(), 1);
    assert_eq!(report[0].contracts[0].name, "grid_index.cell_index_bounds");
}

#[test]
fn function_without_theorem_has_no_contract() {
    let fns = rust::parse_functions("pub fn lonely() {}\n");
    let report = link::link("m", &fns, &[]);
    assert!(report[0].contracts.is_empty());
}

#[test]
fn does_not_link_on_name_prefix_collisions() {
    let fns = rust::parse_functions("pub fn cell() {}\n");
    let ths = lean::parse_theorems(LEAN);
    let report = link::link("grid_index", &fns, &ths);
    assert!(report[0].contracts.is_empty());
}
