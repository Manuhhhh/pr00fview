use verify_core::{
    lean::parse_theorems,
    reading::{Formula, parse_reading},
};

#[test]
fn grid_example_retains_every_condition_and_the_successor_bound() {
    let contracts = parse_theorems(include_str!("fixtures/GridBounds.lean"));
    let reading = parse_reading(&contracts[0].statement).unwrap();
    assert_eq!(reading.parameters, [("x y cols rows".into(), "I32".into())]);
    assert_eq!(reading.hypotheses.len(), 3);
    assert_eq!(
        reading.call,
        Some(("grid_index.cell_index x y cols".into(), "i".into()))
    );
    let Formula::And(terms) = reading.conclusion else {
        panic!()
    };
    assert_eq!(terms.len(), 4);
    assert_eq!(
        terms[3],
        Formula::Compare("i.val + 1".into(), '<', "rows.val * cols.val + 1".into())
    );
}

#[test]
fn nested_operators_are_not_flattened_and_ambiguous_forms_are_skipped() {
    let reading = parse_reading(": ∀ n : Nat, (n = 0 ∨ n > 1) → f n ≥ 0").unwrap();
    let Formula::Quantified('∀', _, body) = reading.conclusion else {
        panic!()
    };
    let Formula::Implies(left, _) = *body else {
        panic!()
    };
    assert!(matches!(*left, Formula::Or(_)));
    for statement in [
        ": x < y < z",
        ": x ⦃ i => i.val = 2",
        ": (x ∧ ",
        ": x = ",
        ": if x then y else z",
        ": \"a=b\" = s",
        "(x : T)",
    ] {
        assert!(parse_reading(statement).is_none(), "{statement}");
    }
}

#[test]
fn generic_wall_statement_keeps_function_types_separate_from_hypotheses() {
    let declarations = parse_theorems(include_str!("fixtures/WallBounds.lean"));
    let reading = parse_reading(&declarations[0].statement).expect("generic wall summary");
    assert_eq!(
        reading.parameters,
        [
            ("T".into(), "Type _".into()),
            ("inst".into(), "wall.Coord T".into()),
            ("L".into(), "T → T → Bool".into()),
            ("N".into(), "T → T".into()),
            ("v hs".into(), "T".into()),
        ]
    );
    assert_eq!(reading.hypotheses.len(), 4);
    assert!(matches!(&reading.hypotheses[0], Formula::Quantified('∀', names, _) if names == "a b"));
    assert!(matches!(&reading.conclusion, Formula::Quantified('∃', name, _) if name == "r"));
}

#[test]
fn witnesses_and_propositional_arrows_keep_their_scope() {
    let props = parse_reading("(P Q : Prop) (h : P → Q) : Q").unwrap();
    assert!(matches!(
        props.hypotheses.as_slice(),
        [Formula::Implies(..)]
    ));
    let example = parse_reading("{α : Type u} [inst : Ord α] (f : α → α) (x : α) (h : x = f x → f x = x) : ∃ r, f x = ok r ∧ r = x").unwrap();
    assert_eq!(example.parameters.len(), 4);
    assert!(matches!(
        example.hypotheses.as_slice(),
        [Formula::Implies(..)]
    ));
    let (call, result, conditions) = example.success_case().unwrap();
    assert_eq!((call, result, conditions.len()), ("f x", "r", 1));
    for proposition in [
        ": ∃ r, f x = ok y ∧ r = x",
        ": ∃ r, f r = ok r ∧ r = x",
        ": ∃ r, f x = ok r ∨ r = x",
        ": ∃ r, f x = err r ∧ r = x",
    ] {
        assert!(parse_reading(proposition).unwrap().success_case().is_none());
    }
    for malformed in [
        "{T : Type _) : True",
        "(x : T] : True",
        "[inst : Ord T : True",
    ] {
        assert!(parse_reading(malformed).is_none());
    }
}
