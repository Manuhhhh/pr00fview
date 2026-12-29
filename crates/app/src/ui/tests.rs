use super::*;
use pr00fview_core::domain::verdict::{Status, failed, grade};
use review_session::Evidence;

#[test]
fn saving_and_verification_exclude_one_another_until_completion() {
    let mut activity = Activity::Idle;
    assert!(activity.start(Activity::Saving));
    assert!(!activity.start(Activity::Verifying));
    assert!(!activity.start(Activity::Saving));
    assert_eq!(activity, Activity::Saving);
    activity = Activity::Idle;
    assert!(activity.start(Activity::Verifying));
    assert!(!activity.start(Activity::Saving));
    assert!(!activity.start(Activity::Verifying));
    assert_eq!(activity, Activity::Verifying);
}

#[test]
fn a_conflicting_or_failed_reload_cannot_replace_the_written_review() {
    let review = |text: &str| Review {
        source: text.into(),
        ..empty_review()
    };
    assert_eq!(confirmed_reload(Ok(review("B")), "B").unwrap().source, "B");
    let message = |result| match confirmed_reload(result, "B") {
        Ok(_) => panic!("expected the reload to be rejected"),
        Err(error) => reload_failed_notice(Path::new("src/a.rs"), &error),
    };
    assert_eq!(
        message(Ok(review("C"))),
        "Guardado, pero no se pudo recargar src/a.rs: el contenido leído no coincide con lo guardado"
    );
    assert_eq!(
        message(Err(io::Error::other("disk unavailable"))),
        "Guardado, pero no se pudo recargar src/a.rs: disk unavailable"
    );
}

#[test]
fn dirty_drafts_and_completed_saves_mask_run_evidence_without_losing_diagnostics() {
    use pr00fview_core::application::standing::CacheNote;

    let summary = RunSummary {
        finished_at: 60,
        cache: CacheNote::Miss,
        error: Some("tool diagnostic".into()),
    };
    let original = vec![
        grade("good", vec!["propext".into()]),
        failed("bad", "theorem diagnostic\nsecond line"),
    ];
    let run = || Verification {
        verdicts: original.clone(),
        summary: summary.clone(),
    };
    let mut evidence = Evidence::default();
    evidence.record_run(run());
    let visible = evidence.visible(Activity::Idle, true, false);
    assert!(
        visible
            .iter()
            .all(|verdict| verdict.status() == Status::Stale)
    );
    assert_eq!(Tally::of(&visible).stale, 2);
    assert_eq!(Tally::of(&visible).proved, 0);
    assert_eq!(visible[0].axioms(), original[0].axioms());
    assert_eq!(visible[1].detail(), original[1].detail());
    assert_eq!(evidence.run.as_ref(), Some(&summary));
    assert_eq!(
        evidence.visible(Activity::Idle, false, false).as_ref(),
        original
    );

    assert_eq!(
        evidence.visible(Activity::Saving, false, false)[0].status(),
        Status::Stale
    );
    evidence.invalidate_after_save();
    evidence.refresh(vec![original[0].clone()]);
    let visible = evidence.visible(Activity::Idle, false, false);
    assert_eq!(Tally::of(&visible).stale, 2);
    assert_eq!(visible[1].detail(), original[1].detail());
    evidence.record_run(run());
    assert_eq!(
        evidence.visible(Activity::Idle, false, true)[0].status(),
        Status::Stale
    );
    assert_eq!(
        evidence.visible(Activity::Idle, true, false)[0].status(),
        Status::Stale
    );
    assert_eq!(
        evidence.visible(Activity::Idle, false, false).as_ref(),
        original
    );
}

#[test]
fn navigation_stops_at_either_end_and_handles_empty_reviews() {
    assert_eq!(neighbor(0, 0, 1), None);
    assert_eq!(neighbor(0, 1, -1), None);
    assert_eq!(neighbor(0, 1, 1), None);
    assert_eq!(neighbor(0, 3, 1), Some(1));
    assert_eq!(neighbor(2, 3, -1), Some(1));
    assert_eq!(neighbor(2, 3, 1), None);
}

#[test]
fn a_run_starts_only_with_a_workspace_and_all_inputs_and_none_running() {
    assert!(may_start(true, None, Activity::Idle));
    assert!(!may_start(true, None, Activity::Verifying));
    assert!(!may_start(true, None, Activity::Saving));
    assert!(!may_start(true, Some("x"), Activity::Idle));
    assert!(!may_start(false, None, Activity::Idle));
}

#[test]
fn unavailability_names_the_cause() {
    assert_eq!(unavailable(true, None), None);
    assert_eq!(
        unavailable(true, Some("verification/check.sh")).as_deref(),
        Some("Verificación no disponible: falta verification/check.sh")
    );
    assert_eq!(
        unavailable(false, None).as_deref(),
        Some("Verificación no disponible: sin workspace")
    );
}

#[test]
fn every_state_has_its_own_glyph_and_label() {
    let states = [
        FunctionState::NoContract,
        FunctionState::Contracts(Standing::Unverified),
        FunctionState::Contracts(Standing::Proved),
        FunctionState::Contracts(Standing::HasSorry),
        FunctionState::Contracts(Standing::Failed),
        FunctionState::Contracts(Standing::Stale),
    ];
    let labels: Vec<_> = states.iter().map(|s| function_label(*s)).collect();
    assert_eq!(
        labels,
        [
            "Sin contrato",
            "Sin verificar",
            "Probada",
            "Con sorry",
            "Fallida",
            "Desactualizada"
        ]
    );
    let glyphs: Vec<_> = states[1..]
        .iter()
        .map(|s| match s {
            FunctionState::Contracts(c) => glyph_text(*c),
            FunctionState::NoContract => unreachable!(),
        })
        .collect();
    let mut unique = glyphs.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), glyphs.len(), "{glyphs:?}");
    assert!(glyphs.iter().all(|g| !g.is_empty()));
}

#[test]
fn contracts_are_offered_only_when_lean_specs_exist() {
    let target = |lean: Vec<PathBuf>| Target {
        rust: "src/lib.rs".into(),
        lean,
        module: "lib".into(),
    };
    assert!(!has_contracts(&[]));
    assert!(!has_contracts(&[target(vec![])]));
    assert!(has_contracts(&[
        target(vec![]),
        target(vec!["v/A.lean".into()])
    ]));
}

#[test]
fn failed_files_take_priority_over_sorry_and_other_files_keep_the_normal_color() {
    let mut c = Coverage {
        pending: 2,
        proved: 1,
        uncovered: 1,
        ..Default::default()
    };
    assert_eq!(file_tint(&c), None);
    c.sorry = 1;
    assert_eq!(file_tint(&c), Some(ink::amber()));
    c.failed = 1;
    assert_eq!(file_tint(&c), Some(ink::red()));
}

#[test]
fn coverage_keeps_its_text_and_tints_each_counter() {
    let c = Coverage {
        proved: 2,
        sorry: 1,
        failed: 0,
        pending: 3,
        uncovered: 4,
    };
    assert_eq!(coverage_text(&c), "✓2 !1 ✕0 ?3 ○4");
    let colors = coverage_parts(&c).map(|(_, color)| color);
    assert_eq!(
        colors,
        [
            ink::green(),
            ink::amber(),
            ink::red(),
            ink::slate(),
            ink::muted()
        ]
    );
}

#[test]
fn the_v_key_is_the_only_trigger_besides_the_button() {
    assert!(keys::runs(Command::Verify, "v", &Modifiers::default()));
    assert!(!keys::runs(Command::Verify, "V1", &Modifiers::default()));
}

#[test]
fn keys_are_typing_while_the_editor_has_focus_and_shortcuts_otherwise() {
    let none = Modifiers::default();
    for key in [
        "c", "v", "a", "z", "1", "2", "3", "up", "down", "e", "escape",
    ] {
        assert_eq!(
            route_key(key, &none, false, true, true),
            KeyRoute::Ignore,
            "{key} types in the editor"
        );
        assert_eq!(
            route_key(key, &none, false, false, true),
            KeyRoute::Shortcut,
            "{key} is a shortcut on the window"
        );
    }
    let ctrl = Modifiers::control();
    assert_eq!(route_key("s", &ctrl, false, true, true), KeyRoute::Save);
    assert_eq!(route_key("s", &ctrl, false, false, true), KeyRoute::Save);
    // Nothing to save: the chord does nothing.
    assert_eq!(route_key("s", &ctrl, false, true, false), KeyRoute::Ignore);
    assert_eq!(route_key("v", &ctrl, false, false, true), KeyRoute::Ignore);
}

#[test]
fn the_modal_handles_only_escape() {
    let none = Modifiers::default();
    assert_eq!(
        route_key("escape", &none, true, false, true),
        KeyRoute::Cancel
    );
    for key in ["c", "v", "a", "z", "1", "enter", "up", "e"] {
        assert_eq!(
            route_key(key, &none, true, false, true),
            KeyRoute::Ignore,
            "{key}"
        );
    }
    assert_eq!(
        route_key("s", &Modifiers::control(), true, false, true),
        KeyRoute::Ignore
    );
}

#[test]
fn the_modal_says_what_it_discards_in_each_case() {
    let file = "src/a.rs";
    assert_eq!(Pending::Discard.title(), "¿Descartar los cambios?");
    assert_eq!(
        Pending::Discard.body(file),
        "Se perderán los cambios sin guardar de src/a.rs."
    );
    assert_eq!(Pending::Discard.confirm_label(), "Descartar");
    let pending = Pending::OpenWorkspace("w".into());
    assert_eq!(pending.title(), "Hay cambios sin guardar");
    assert_eq!(
        pending.body(file),
        "Se descartarán los cambios sin guardar de src/a.rs si abrís otro archivo."
    );
    assert_eq!(pending.confirm_label(), "Descartar y abrir");
}

#[test]
fn ctrl_s_and_cmd_s_save_and_nothing_else_does() {
    let with = |control, platform, shift, alt| Modifiers {
        control,
        platform,
        shift,
        alt,
        ..Default::default()
    };
    assert!(is_save_key("s", &with(true, false, false, false)));
    assert!(is_save_key("s", &with(false, true, false, false)));
    assert!(
        !is_save_key("s", &with(false, false, false, false)),
        "typing s"
    );
    assert!(!is_save_key("s", &with(true, false, true, false)));
    assert!(!is_save_key("s", &with(true, false, false, true)));
    assert!(!is_save_key("v", &with(true, false, false, false)));
}

#[test]
fn save_notices_carry_the_reason_and_the_file() {
    assert_eq!(SAVED_NOTICE, "Guardado");
    assert_eq!(
        save_failed_notice(Path::new("src/a.rs"), &SaveError::ChangedOnDisk),
        "No se pudo guardar src/a.rs: El archivo cambió en disco desde que se abrió; no se guardó"
    );
    assert_eq!(
        save_failed_notice(
            Path::new("src/a.rs"),
            &SaveError::Write(io::Error::other("disk full"))
        ),
        "No se pudo guardar src/a.rs: disk full"
    );
    assert_eq!(
        reload_failed_notice(Path::new("src/a.rs"), &io::Error::other("gone")),
        "Guardado, pero no se pudo recargar src/a.rs: gone"
    );
}

#[test]
fn a_discarded_draft_names_its_file() {
    assert_eq!(
        discarded_notice(Path::new("src/a.rs")),
        "Se descartaron los cambios sin guardar de src/a.rs"
    );
}

#[test]
fn with_the_window_focused_the_global_keys_keep_their_meaning() {
    assert!(keys::runs(Command::Verify, "v", &Modifiers::default()));
    assert_eq!(
        route_key("v", &Modifiers::default(), false, false, false),
        KeyRoute::Shortcut,
        "v verifies unless the editor has the keyboard"
    );
    assert_eq!(neighbor(0, 3, 1), Some(1));
    assert_eq!(neighbor(1, 3, -1), Some(0));
}

fn check_of(names: &[&str], theorems: &[StatementState], removed: &[&str]) -> StatementCheck {
    StatementCheck {
        names: names.iter().map(|n| n.to_string()).collect(),
        report: pr00fview_core::domain::statement::StatementReport {
            theorems: theorems.to_vec(),
            removed: removed.iter().map(|n| n.to_string()).collect(),
        },
        unconfirmed: Vec::new(),
        snapshot: Vec::new(),
        baseline: None,
        can_undo: false,
    }
}

#[test]
fn states_are_looked_up_by_theorem_name_and_duplicates_are_ambiguous() {
    use StatementState::*;
    let view = StatementsView::from_result(Ok(check_of(
        &["a", "b", "dup", "dup"],
        &[Unchanged, Changed, Changed, Unchanged],
        &[],
    )));
    assert_eq!(view.state_of("a"), Some(Unchanged));
    assert_eq!(view.state_of("b"), Some(Changed));
    assert_eq!(view.state_of("dup"), Some(Ambiguous));
    assert_eq!(view.state_of("missing"), None);
}

#[test]
fn no_badge_while_pending_unavailable_or_failed() {
    for view in [
        StatementsView::Pending,
        StatementsView::NoWorkspace,
        StatementsView::Failed("corrupt".into()),
    ] {
        assert_eq!(view.state_of("a"), None);
        assert_eq!(view.heading_note(), None);
        assert_eq!(view.removed_note(), None);
    }
}

#[test]
fn a_failed_check_names_its_reason_and_is_never_unchanged() {
    assert_eq!(
        StatementsView::Failed("checksum mismatch".into())
            .footer_note()
            .as_deref(),
        Some("Enunciados: checksum mismatch")
    );
    assert_eq!(
        StatementsView::NoWorkspace.footer_note().as_deref(),
        Some("Enunciados no disponibles: sin workspace")
    );
    assert_eq!(StatementsView::Pending.footer_note(), None);
    assert_eq!(
        StatementsView::from_result(Err("x".into())),
        StatementsView::Failed("x".into())
    );
}

#[test]
fn the_heading_counts_changed_new_and_removed() {
    use StatementState::*;
    let note = |theorems: &[StatementState], removed: &[&str]| {
        let names: Vec<&str> = ["a", "b", "c", "d"][..theorems.len()].to_vec();
        StatementsView::from_result(Ok(check_of(&names, theorems, removed))).heading_note()
    };
    assert_eq!(
        note(&[Changed, New, New, Unchanged], &["gone"]).as_deref(),
        Some("1 cambió · 2 nuevos · 1 desaparecido")
    );
    assert_eq!(
        note(&[Changed, Changed], &[]).as_deref(),
        Some("2 cambiaron")
    );
    assert_eq!(note(&[Unchanged], &[]).as_deref(), Some("sin cambios"));
    assert_eq!(
        note(&[NoBaseline, NoBaseline], &[]).as_deref(),
        Some("sin base")
    );
    assert_eq!(note(&[Ambiguous], &[]).as_deref(), Some("1 ambiguo"));
    assert_eq!(note(&[], &[]), None);
    assert_eq!(note(&[], &["x", "y"]).as_deref(), Some("2 desaparecidos"));
}

#[test]
fn removed_names_are_listed_and_capped() {
    let names = |n: usize| (0..n).map(|i| format!("t{i}")).collect::<Vec<_>>();
    assert_eq!(removed_text(&[]), None);
    assert_eq!(
        removed_text(&names(2)).as_deref(),
        Some("Desaparecidos: t0, t1")
    );
    assert_eq!(
        removed_text(&names(7)).as_deref(),
        Some("Desaparecidos: t0, t1, t2, t3, t4 y 2 más")
    );
}

#[test]
fn accepting_needs_a_workspace_a_successful_check_and_no_other_activity() {
    let ready = StatementsView::from_result(Ok(check_of(&[], &[], &[])));
    assert!(may_accept(true, &ready, Activity::Idle));
    assert!(!may_accept(false, &ready, Activity::Idle));
    assert!(!may_accept(true, &ready, Activity::Saving));
    assert!(!may_accept(true, &ready, Activity::Verifying));
    for view in [
        StatementsView::Pending,
        StatementsView::NoWorkspace,
        StatementsView::Failed("x".into()),
    ] {
        assert!(!may_accept(true, &view, Activity::Idle), "{view:?}");
    }
}

#[test]
fn the_accept_key_is_a_and_the_notices_count() {
    assert!(keys::runs(Command::Accept, "a", &Modifiers::default()));
    assert!(!keys::runs(Command::Accept, "v", &Modifiers::default()));
    assert_eq!(accepted_notice(1), "Aceptado 1 enunciado");
    assert_eq!(accepted_notice(0), "Aceptados 0 enunciados");
    assert_eq!(accepted_notice(3), "Aceptados 3 enunciados");
    assert_eq!(
        accept_failed_notice("disk full"),
        "No se pudieron aceptar los enunciados: disk full"
    );
    assert_eq!(
        route_key("a", &Modifiers::default(), false, true, false),
        KeyRoute::Ignore,
        "a types while the editor has focus"
    );
}

#[test]
fn undoing_needs_a_workspace_a_ready_check_with_something_to_undo_and_no_other_activity() {
    let with = |can_undo| {
        let mut check = check_of(&[], &[], &[]);
        check.can_undo = can_undo;
        StatementsView::from_result(Ok(check))
    };
    assert!(may_undo(true, &with(true), Activity::Idle));
    assert!(!may_undo(true, &with(false), Activity::Idle));
    assert!(!may_undo(false, &with(true), Activity::Idle));
    assert!(!may_undo(true, &with(true), Activity::Saving));
    assert!(!may_undo(true, &with(true), Activity::Verifying));
    for view in [
        StatementsView::Pending,
        StatementsView::NoWorkspace,
        StatementsView::Failed("x".into()),
    ] {
        assert!(!may_undo(true, &view, Activity::Idle), "{view:?}");
    }
}

#[test]
fn the_undo_key_is_z_and_the_notices_say_what_happened() {
    assert!(keys::runs(Command::UndoAccept, "z", &Modifiers::default()));
    assert!(!keys::runs(Command::UndoAccept, "a", &Modifiers::default()));
    assert_eq!(
        route_key("z", &Modifiers::default(), false, true, false),
        KeyRoute::Ignore,
        "z undoes the acceptance only when the editor does not have focus"
    );
    assert_eq!(undone_notice(), "Aceptación deshecha");
    assert_eq!(
        undo_failed_notice("nothing to undo"),
        "No se pudo deshacer: nothing to undo"
    );
}

#[test]
fn only_pending_states_offer_to_accept_one() {
    use StatementState::*;
    for (state, offered) in [
        (Changed, true),
        (New, true),
        (NoBaseline, true),
        (Unchanged, false),
        (Ambiguous, false),
    ] {
        assert_eq!(offers_accept(state), offered, "{state:?}");
    }
}

#[test]
fn accepting_one_needs_what_accepting_needs_and_a_pending_name() {
    use StatementState::*;
    let view = StatementsView::from_result(Ok(check_of(
        &["c", "u", "amb", "amb"],
        &[Changed, Unchanged, New, New],
        &["gone"],
    )));
    for name in ["c", "gone"] {
        assert!(may_accept_one(true, &view, Activity::Idle, name), "{name}");
        assert!(!may_accept_one(false, &view, Activity::Idle, name));
        assert!(!may_accept_one(true, &view, Activity::Saving, name));
        assert!(!may_accept_one(true, &view, Activity::Verifying, name));
    }
    for name in ["u", "amb", "missing"] {
        assert!(!may_accept_one(true, &view, Activity::Idle, name), "{name}");
    }
    for view in [
        StatementsView::Pending,
        StatementsView::NoWorkspace,
        StatementsView::Failed("x".into()),
    ] {
        assert!(
            !may_accept_one(true, &view, Activity::Idle, "c"),
            "{view:?}"
        );
    }
}

#[test]
fn unconfirmed_names_are_named_as_unread_and_offer_nothing() {
    let mut check = check_of(&["a"], &[StatementState::Unchanged], &[]);
    check.unconfirmed = vec!["b".into()];
    let view = StatementsView::from_result(Ok(check));
    assert_eq!(view.heading_note().as_deref(), Some("1 sin confirmar"));
    assert_eq!(view.removed_note(), None);
    assert_eq!(
        view.unconfirmed_note().as_deref(),
        Some("Sin confirmar, la lectura se detuvo: b")
    );
    assert!(view.removed_offered().is_empty());
}

#[test]
fn every_reason_of_the_lean_scanner_is_translated() {
    // The UI may not call the scanner: a new reason there is added here by hand.
    for reason in [
        "unterminated block comment",
        "unterminated raw string",
        "unterminated interpolation",
        "unterminated string",
        "string that may be interpolated",
        "unrecognized theorem declaration",
        "`example` has no name to check",
        "theorem without a name",
        "scope command that is not alone on its line",
    ] {
        assert_ne!(reason_text(reason), reason);
    }
}

#[test]
fn an_unread_line_names_file_line_and_reason() {
    let gap = UnreadLean {
        path: "/w/proofs/A.lean".into(),
        line: 7,
        reason: "unterminated string",
        stops: true,
    };
    assert_eq!(
        unread_text(&gap, Some(Path::new("/w"))),
        "proofs/A.lean:7 · cadena sin cerrar; no se leyó nada más del archivo"
    );
}

#[test]
fn at_most_five_disappeared_names_get_a_button() {
    let names = |n: usize| (0..n).map(|i| format!("t{i}")).collect::<Vec<_>>();
    assert_eq!(removed_shown(&names(2)), &names(2)[..]);
    assert_eq!(removed_shown(&names(5)).len(), 5);
    assert_eq!(removed_shown(&names(7)), &names(5)[..]);
    let none = StatementsView::from_result(Ok(check_of(&[], &[], &[])));
    assert!(none.removed_offered().is_empty());
    let many = StatementsView::from_result(Ok(check_of(&[], &[], &["a", "b", "c", "d", "e", "f"])));
    assert_eq!(many.removed_offered(), ["a", "b", "c", "d", "e"]);
    assert!(StatementsView::Pending.removed_offered().is_empty());
}

#[test]
fn the_accept_one_notices_name_the_theorem() {
    assert_eq!(accepted_one_notice("grid.one"), "Aceptado grid.one");
    assert_eq!(
        accept_one_failed_notice("grid.one", "la base cambió"),
        "No se pudo aceptar grid.one: la base cambió"
    );
}

#[test]
fn only_theorems_with_an_entry_in_the_baseline_offer_to_revoke() {
    use StatementState::*;
    for (state, offered) in [
        (Unchanged, true),
        (Changed, true),
        (New, false),
        (NoBaseline, false),
        (Ambiguous, false),
    ] {
        assert_eq!(offers_revoke(state), offered, "{state:?}");
    }
}

#[test]
fn revoking_one_needs_what_accepting_needs_and_an_accepted_name() {
    use StatementState::*;
    let view = StatementsView::from_result(Ok(check_of(
        &["u", "c", "n", "amb", "amb"],
        &[Unchanged, Changed, New, Ambiguous, Ambiguous],
        &["gone"],
    )));
    for name in ["u", "c"] {
        assert!(may_revoke(true, &view, Activity::Idle, name), "{name}");
        assert!(!may_revoke(false, &view, Activity::Idle, name));
        assert!(!may_revoke(true, &view, Activity::Saving, name));
        assert!(!may_revoke(true, &view, Activity::Verifying, name));
    }
    for name in ["n", "amb", "gone", "missing"] {
        assert!(!may_revoke(true, &view, Activity::Idle, name), "{name}");
    }
    for view in [
        StatementsView::Pending,
        StatementsView::NoWorkspace,
        StatementsView::Failed("x".into()),
    ] {
        assert!(!may_revoke(true, &view, Activity::Idle, "u"), "{view:?}");
    }
}

#[test]
fn clearing_needs_a_ready_check_with_a_baseline_and_no_other_activity() {
    let with = |baseline: Option<Vec<(String, String)>>| {
        let mut check = check_of(&[], &[], &[]);
        check.baseline = baseline;
        StatementsView::from_result(Ok(check))
    };
    let some = with(Some(Vec::new()));
    assert!(may_clear(true, &some, Activity::Idle), "even an empty one");
    assert!(!may_clear(false, &some, Activity::Idle));
    assert!(!may_clear(true, &some, Activity::Saving));
    assert!(!may_clear(true, &some, Activity::Verifying));
    assert!(!may_clear(true, &with(None), Activity::Idle));
    for view in [
        StatementsView::Pending,
        StatementsView::NoWorkspace,
        StatementsView::Failed("x".into()),
    ] {
        assert!(!may_clear(true, &view, Activity::Idle), "{view:?}");
    }
}

#[test]
fn clearing_arms_on_the_first_press_and_runs_on_the_second() {
    assert_eq!(clear_step(true, false), ClearStep::Arm);
    assert_eq!(clear_step(true, true), ClearStep::Run);
    assert_eq!(clear_step(false, false), ClearStep::Ignore);
    assert_eq!(clear_step(false, true), ClearStep::Ignore);
    assert_eq!(clear_label(false), "Quitar todas las aceptaciones");
    assert_eq!(clear_label(true), "¿Seguro? Quitar todas");
}

#[test]
fn the_revoke_and_clear_notices_say_what_happened() {
    assert_eq!(revoked_notice("grid.one"), "Aceptación de grid.one quitada");
    assert_eq!(
        revoke_failed_notice("grid.one", "la base cambió"),
        "No se pudo quitar la aceptación de grid.one: la base cambió"
    );
    assert_eq!(cleared_notice(), "Aceptaciones quitadas");
    assert_eq!(
        clear_failed_notice("nothing to clear"),
        "No se pudieron quitar las aceptaciones: nothing to clear"
    );
}
fn linked_of(contracts: &[&[&str]]) -> Vec<pr00fview_core::domain::link::Linked> {
    use pr00fview_core::domain::{
        link::Linked,
        symbols::{RustFn, Theorem},
    };
    contracts
        .iter()
        .enumerate()
        .map(|(i, names)| Linked {
            function: RustFn {
                name: format!("f{i}"),
                line: i + 1,
            },
            contracts: names
                .iter()
                .map(|n| Theorem {
                    name: (*n).into(),
                    line: 1,
                    statement: "s".into(),
                    has_sorry: false,
                })
                .collect(),
        })
        .collect()
}

fn states_of(pairs: &[(&str, StatementState)]) -> HashMap<String, StatementState> {
    pairs.iter().map(|(n, s)| ((*n).into(), *s)).collect()
}

#[test]
fn all_shows_every_function_and_pending_hides_unchanged_only_and_no_contract() {
    use StatementState::*;
    // f0 only unchanged, f1 mixed, f2 no contract, f3 changed, f4 ambiguous, f5 new.
    let linked = linked_of(&[&["a"], &["b", "c"], &[], &["d"], &["e"], &["f"]]);
    let states = states_of(&[
        ("a", Unchanged),
        ("b", Unchanged),
        ("c", Changed),
        ("d", Changed),
        ("e", Ambiguous),
        ("f", New),
    ]);
    assert_eq!(
        visible_functions(StatementFilter::All, &linked, Some(&states)),
        [0, 1, 2, 3, 4, 5]
    );
    assert_eq!(
        visible_functions(StatementFilter::Pending, &linked, Some(&states)),
        [1, 3, 4, 5]
    );
    assert!(visible_functions(StatementFilter::All, &[], Some(&states)).is_empty());
    assert!(visible_functions(StatementFilter::Pending, &[], Some(&states)).is_empty());
}

#[test]
fn no_baseline_counts_as_pending_and_an_unknown_name_is_never_hidden() {
    use StatementState::*;
    let linked = linked_of(&[&["a"], &["ghost"]]);
    let states = states_of(&[("a", NoBaseline)]);
    assert_eq!(
        visible_functions(StatementFilter::Pending, &linked, Some(&states)),
        [0, 1]
    );
}

#[test]
fn without_a_ready_check_the_pending_filter_behaves_as_all() {
    let linked = linked_of(&[&["a"], &[]]);
    assert_eq!(
        visible_functions(StatementFilter::Pending, &linked, None),
        [0, 1]
    );
}

#[test]
fn only_a_known_unchanged_theorem_is_hidden_by_the_filter() {
    use StatementState::*;
    for (state, shown) in [
        (Some(Unchanged), false),
        (Some(Changed), true),
        (Some(New), true),
        (Some(NoBaseline), true),
        (Some(Ambiguous), true),
        (None, true),
    ] {
        assert_eq!(theorem_shown(true, state), shown, "{state:?}");
        assert!(theorem_shown(false, state), "{state:?} without the filter");
    }
}

#[test]
fn a_hidden_selection_moves_to_the_nearest_visible_function() {
    assert_eq!(nearest_visible(&[1, 4, 5], 4), Some(4));
    assert_eq!(nearest_visible(&[1, 4, 5], 0), Some(1));
    assert_eq!(nearest_visible(&[1, 4, 5], 2), Some(1), "closer one wins");
    assert_eq!(nearest_visible(&[1, 4, 5], 3), Some(4));
    assert_eq!(
        nearest_visible(&[1, 5], 3),
        Some(1),
        "a tie goes to the earlier"
    );
    assert_eq!(nearest_visible(&[1, 4], 9), Some(4));
    assert_eq!(nearest_visible(&[], 2), None);
}

#[test]
fn arrows_walk_the_visible_functions_and_stop_at_the_ends() {
    let visible = [1, 3, 4];
    assert_eq!(step_visible(&visible, 1, 1), Some(3));
    assert_eq!(step_visible(&visible, 3, 1), Some(4));
    assert_eq!(step_visible(&visible, 4, 1), None);
    assert_eq!(step_visible(&visible, 4, -1), Some(3));
    assert_eq!(step_visible(&visible, 1, -1), None);
    // A function hidden by the filter (clicked in the Rust pane) steps to its neighbours.
    assert_eq!(step_visible(&visible, 2, 1), Some(3));
    assert_eq!(step_visible(&visible, 2, -1), Some(1));
    assert_eq!(step_visible(&visible, 0, -1), None);
    assert_eq!(step_visible(&visible, 9, 1), None);
    assert_eq!(step_visible(&[], 0, 1), None);
    // Unfiltered it is the same walk as `neighbor`.
    let all = [0, 1, 2];
    for selected in 0..3 {
        for step in [-1, 1] {
            assert_eq!(
                step_visible(&all, selected, step),
                neighbor(selected, 3, step)
            );
        }
    }
}

#[test]
fn the_footer_position_counts_all_functions_or_the_visible_ones() {
    assert_eq!(
        selection_text(false, &[0, 1, 2], 1, 3).as_deref(),
        Some("Función 2 de 3")
    );
    assert_eq!(selection_text(false, &[], 0, 0), None);
    assert_eq!(
        selection_text(true, &[1, 4], 4, 6).as_deref(),
        Some("Función 2 de 2 (filtrado)")
    );
    assert_eq!(
        selection_text(true, &[1, 4], 0, 6).as_deref(),
        Some("Función – de 2 (filtrado)")
    );
    assert_eq!(selection_text(true, &[], 0, 6), None);
}

#[test]
fn the_filter_options_have_their_labels() {
    assert_eq!(filter_label(StatementFilter::All), "Todos");
    assert_eq!(filter_label(StatementFilter::Pending), "Pendientes");
    assert_eq!(StatementFilter::default(), StatementFilter::All);
    assert_eq!(EMPTY_FILTERED, "Nada pendiente de aceptar");
}
