use verify_core::lean::{parse_theorems, scan};

fn names(src: &str) -> Vec<String> {
    parse_theorems(src).into_iter().map(|t| t.name).collect()
}

#[test]
fn skips_declarations_inside_comments() {
    let src = "/- outer /- nested -/\ntheorem hidden : False := by\n  sorry\n-/\n\
               -- theorem also_hidden : False := sorry\n\
               theorem real : True := trivial\n";
    assert_eq!(names(src), ["real"]);
}

#[test]
fn comments_do_not_end_or_split_a_declaration() {
    let src = "theorem a -- was x := y\n    : True /- := -/ := by\n\
               -- a note at column 0\n  sorry\n";
    let ths = parse_theorems(src);
    assert!(ths[0].statement.ends_with(": True /- := -/"));
    assert!(ths[0].has_sorry);
}

#[test]
fn sorry_in_a_comment_or_string_is_not_a_sorry() {
    let src = "theorem a : s = \":=\" := by\n  -- no sorry here\n  exact f \"sorry\" '\"'\n\
               theorem b : True := by\n  sorry\n";
    let ths = parse_theorems(src);
    assert_eq!(ths[0].statement, ": s = \":=\"");
    assert!(!ths[0].has_sorry);
    assert!(ths[1].has_sorry);
}

#[test]
fn reads_modifiers_and_attributes() {
    let src = "private theorem a : True := trivial\n\
               protected lemma b : True := trivial\n\
               @[simp, norm_cast] nonrec theorem c : True := trivial\n\
               @[simp]\ntheorem d : True := trivial\n\
               set_option maxHeartbeats 400000 in theorem e : True := trivial\n\
               open Nat in\ntheorem f : True := trivial\n";
    assert_eq!(names(src), ["private a", "b", "c", "d", "e", "f"]);
    assert_eq!(parse_theorems(src)[3].line, 5);
}

#[test]
fn ends_the_name_before_binders_type_or_universes() {
    let src = "theorem a: True := trivial\ntheorem b(n : Nat) : True := trivial\n\
               theorem c.{u} : True := trivial\n";
    let ths = parse_theorems(src);
    assert_eq!(names(src), ["a", "b", "c"]);
    assert_eq!(ths[0].statement, ": True");
    assert_eq!(ths[2].statement, ": True");
}

#[test]
fn qualifies_names_with_the_open_namespaces() {
    let src = "namespace A.B\nsection S\ntheorem x : True := trivial\n\
               theorem _root_.y : True := trivial\nend S\n\
               namespace C\ntheorem z : True := trivial\nend C\nend A.B\n\
               noncomputable section\ntheorem w : True := trivial\nend\n";
    assert_eq!(names(src), ["A.B.x", "y", "A.B.C.z", "w"]);
}

#[test]
fn reads_indented_declarations() {
    let src = "namespace A\n  theorem a : True := by\n    trivial\n  theorem b : True := by\n    sorry\nend A\n";
    let ths = parse_theorems(src);
    assert_eq!(names(src), ["A.a", "A.b"]);
    assert!(!ths[0].has_sorry);
    assert!(ths[1].has_sorry);
}

#[test]
fn keeps_pattern_arms_written_at_the_declaration_indentation() {
    let src = "theorem a : ∀ n : Nat, True\n| 0 => trivial\n| _ => by sorry\n";
    let ths = parse_theorems(src);
    assert!(ths[0].statement.contains("sorry"));
}

#[test]
fn reports_what_it_cannot_list_instead_of_dropping_it() {
    let src = "example : True := by\n  trivial\n\
               theorem : True := trivial\n\
               @[simp,\n  norm_cast] theorem a : True := trivial\n\
               theorem b : True := trivial\n\
               /- never closed\n";
    let found = scan(src);
    let lines: Vec<_> = found
        .unsupported
        .iter()
        .map(|u| (u.line, u.reason))
        .collect();
    assert_eq!(
        lines,
        [
            (1, "`example` has no name to check"),
            (3, "theorem without a name"),
            (5, "unrecognized theorem declaration"),
            (7, "unterminated block comment"),
        ]
    );
    assert_eq!(found.theorems.len(), 1);
    assert_eq!(found.theorems[0].name, "b");
}

#[test]
fn marks_private_names_so_they_cannot_match_a_public_one() {
    let src = "namespace A\nprivate theorem t : True := trivial\n@[simp] private\n\
               theorem u : True := trivial\ntheorem v : True := trivial\nend A\n";
    assert_eq!(names(src), ["private A.t", "private A.u", "A.v"]);
}

#[test]
fn reads_scope_commands_after_attributes_and_modifiers() {
    for opener in [
        "public section",
        "@[expose] public section",
        "public meta section",
        "private noncomputable section S",
    ] {
        let src = format!(
            "namespace A\n{opener}\ntheorem x : True := trivial\nend\n\
             theorem y : True := trivial\nend A\n"
        );
        assert_eq!(names(&src), ["A.x", "A.y"], "{opener}");
    }
    let found = parse_theorems("theorem a : True := trivial\n@[expose] public section\n");
    assert_eq!(found[0].statement, ": True");
}

#[test]
fn raw_strings_hide_nothing_around_them() {
    let src = "def a := r\"\\\"\ntheorem one : True := by sorry\n\
               def b := r#\"a \" /- \"#\nnamespace N\ntheorem two : True := by sorry\n";
    let ths = parse_theorems(src);
    assert_eq!(names(src), ["one", "N.two"]);
    assert!(ths.iter().all(|t| t.has_sorry));
}

#[test]
fn interpolated_code_is_lexed_as_code() {
    for opener in ["s!", "m!", "throwError "] {
        let src =
            format!("def a := {opener}\"x {{f \"/-\"}} y\"\ntheorem t : True := by sorry\n-- -/\n");
        assert_eq!(names(&src), ["t"], "{opener}");
    }
    let ths = parse_theorems("theorem a : True := by\n  exact f s!\"{g '}' (sorry)}\"\n");
    assert!(ths[0].has_sorry);
}

#[test]
fn nothing_is_trusted_from_what_never_closes() {
    for open in ["/-", "\"", "r#\"x\"", "s!\"{x"] {
        let src = format!(
            "theorem a : True := trivial\ntheorem b : True := by\n  exact {open}\n  sorry\n\
             namespace N\ntheorem c : True := trivial\n"
        );
        let found = scan(&src);
        assert_eq!(names(&src), ["a"], "{open}");
        assert_eq!(found.unsupported[0].line, 3, "{open}");
    }
}

#[test]
fn a_sorry_in_a_pattern_arm_counts_without_an_assignment() {
    let ths = parse_theorems("theorem a : ∀ n : Nat, True\n| 0 => trivial\n| _ => sorry\n");
    assert!(ths[0].has_sorry);
}

#[test]
fn a_scope_command_later_in_a_line_ends_what_is_trusted() {
    for line in [
        "theorem a : True := trivial end N",
        "namespace M namespace Mine",
        "end N namespace M",
        "universe u end N",
        "section end",
        "mutual end",
    ] {
        let src = format!(
            "namespace N\ntheorem first : True := trivial\n{line}\n\
             theorem later : False := bad\n"
        );
        assert_eq!(names(&src), ["N.first"], "{line}");
        assert_eq!(scan(&src).unsupported[0].line, 3, "{line}");
    }
}

#[test]
fn unrecognized_interpolation_that_would_hide_code_ends_what_is_trusted() {
    for inner in ["\"/-\"", "\"--\"", "\"x\" ++ sorry"] {
        let src = format!(
            "theorem first : True := trivial\ndef f := do trace[x] \"{{g {inner}}}\"\n\
             /-- doc -/\ntheorem later : False := bad\n"
        );
        assert_eq!(names(&src), ["first"], "{inner}");
        assert_eq!(scan(&src).unsupported[0].line, 2, "{inner}");
    }
    let plain = "def b := \"{\" ++ x ++ \"}\"\ntheorem t : True := trivial\n";
    assert_eq!(names(plain), ["t"]);
}
