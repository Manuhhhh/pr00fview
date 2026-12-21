//! Per-function extents and content hashes from the Rust scanner.
use verify_core::rust::{self, FnHash};
use verify_core::sha256::sha256_hex;

fn hash_of(src: &str, name: &str) -> String {
    rust::function_hashes(src)
        .into_iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .hash
}

#[test]
fn hash_is_sha256_of_exact_text_first_line_to_closing_brace() {
    let src = "// head\npub fn a(x: u8) -> u8 {\n    x + 1\n}\n\nfn b() {}\n";
    let fns = rust::function_hashes(src);
    assert_eq!(
        fns,
        vec![
            FnHash {
                name: "a".into(),
                line: 2,
                hash: sha256_hex(b"pub fn a(x: u8) -> u8 {\n    x + 1\n}")
            },
            FnHash {
                name: "b".into(),
                line: 6,
                hash: sha256_hex(b"fn b() {}")
            },
        ]
    );
}

#[test]
fn extents_cover_first_line_through_closing_brace() {
    let src = "fn a() {\n    if true {\n    }\n}\nfn b() {}\n";
    let ext = rust::parse_function_extents(src);
    let got: Vec<_> = ext
        .iter()
        .map(|e| (e.name.as_str(), e.line, e.end_line))
        .collect();
    assert_eq!(got, [("a", 1, 4), ("b", 5, 5)]);
}

#[test]
fn bodyless_declaration_ends_on_its_line() {
    let src = "trait T {\n    fn m(&self, a: [u8; 3]) -> u8;\n    fn n(&self);\n}\n";
    let got: Vec<_> = rust::parse_function_extents(src)
        .into_iter()
        .map(|e| (e.name, e.line, e.end_line))
        .collect();
    assert_eq!(got, [("m".to_string(), 2, 2), ("n".to_string(), 3, 3)]);
}

#[test]
fn braces_in_strings_comments_and_chars_do_not_end_the_body() {
    let src = "fn a() {\n    let s = \"}\"; // }\n    let c = '}';\n    /* } */\n    let r = r#\"}\"#;\n}\nfn b() {}\n";
    let got: Vec<_> = rust::parse_function_extents(src)
        .into_iter()
        .map(|e| (e.name, e.end_line))
        .collect();
    assert_eq!(got, [("a".to_string(), 6), ("b".to_string(), 7)]);
}

#[test]
fn moving_a_function_keeps_its_hash() {
    let a = "fn one() {\n    1;\n}\nfn two() {\n    2;\n}\n";
    let b = "// moved\n\nfn two() {\n    2;\n}\nfn one() {\n    1;\n}\n";
    assert_eq!(hash_of(a, "one"), hash_of(b, "one"));
    assert_eq!(hash_of(a, "two"), hash_of(b, "two"));
}

#[test]
fn editing_one_function_leaves_the_others_alone() {
    let a = "fn one() {\n    1;\n}\nfn two() {\n    2;\n}\n";
    let b = "fn one() {\n    1;\n}\nfn two() {\n    3;\n}\n";
    assert_eq!(hash_of(a, "one"), hash_of(b, "one"));
    assert_ne!(hash_of(a, "two"), hash_of(b, "two"));
}

#[test]
fn whitespace_only_change_inside_a_function_changes_its_hash() {
    let a = "fn f() {\n    1;\n}\n";
    assert_ne!(hash_of(a, "f"), hash_of("fn f() {\n  1;\n}\n", "f"));
    assert_ne!(hash_of(a, "f"), hash_of("fn f() {\n    1; \n}\n", "f"));
}

#[test]
fn existing_scanner_output_is_unchanged() {
    let src = "pub fn a() {\n}\n#[cfg(test)]\nmod t {\n    fn hidden() {}\n}\nfn b() {}\n";
    let names: Vec<_> = rust::parse_functions(src)
        .into_iter()
        .map(|f| (f.name, f.line))
        .collect();
    assert_eq!(names, [("a".to_string(), 1), ("b".to_string(), 7)]);
    let hashed: Vec<_> = rust::function_hashes(src)
        .into_iter()
        .map(|f| (f.name, f.line))
        .collect();
    assert_eq!(hashed, names);
}

#[test]
fn end_lines_stay_exact_for_multiline_bodies_crlf_and_declarations() {
    let src = "fn a() {\n    let x = 1;\n}\r\nfn b();\nfn c() { 1 }\n\nfn d() {\n    {\n    }\n}\n";
    let got: Vec<(String, usize, usize)> = verify_core::rust::parse_function_extents(src)
        .into_iter()
        .map(|e| (e.name, e.line, e.end_line))
        .collect();
    assert_eq!(
        got,
        [
            ("a".into(), 1, 3),
            ("b".into(), 4, 4),
            ("c".into(), 5, 5),
            ("d".into(), 7, 10)
        ]
    );
}
