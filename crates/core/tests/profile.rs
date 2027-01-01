use pr00fview_core::domain::{
    agent::Agent,
    profile::{Change, Effect, Planned, Profile, Refused, Setup, Tuning, plan},
};

fn profile(name: &str) -> Profile {
    Profile {
        name: name.into(),
        orchestrator: Setup::plain(Agent::ClaudeCode),
        workers: Setup::plain(Agent::Codex),
    }
}

fn two() -> [Profile; 2] {
    [profile("A"), profile("B")]
}

fn rename(name: &str, to: &str) -> Change {
    Change::Rename {
        name: name.into(),
        to: to.into(),
    }
}

fn duplicate(name: &str, to: &str) -> Change {
    Change::Duplicate {
        name: name.into(),
        to: to.into(),
    }
}

fn delete(name: &str) -> Change {
    Change::Delete { name: name.into() }
}

#[test]
fn a_new_name_is_trimmed_and_neither_empty_nor_taken() {
    let planned = plan(&two(), "A", &Change::Create(profile(" C "))).unwrap();
    let effect = Effect::Append {
        profile: profile("C"),
        like: None,
    };
    assert_eq!(
        planned,
        Planned {
            effect,
            default: None
        }
    );
    for (name, why) in [("  ", Refused::EmptyName), (" B ", Refused::NameTaken)] {
        for change in [
            Change::Create(profile(name)),
            rename("A", name),
            duplicate("A", name),
        ] {
            assert_eq!(plan(&two(), "A", &change), Err(why), "{change:?}");
        }
    }
}

#[test]
fn a_profile_that_is_not_there_cannot_be_changed() {
    for change in [
        Change::Set(profile("C")),
        rename("C", "D"),
        duplicate("C", "D"),
        delete("C"),
        Change::SetDefault(Some("C".into())),
    ] {
        assert_eq!(plan(&two(), "", &change), Err(Refused::Missing));
    }
}

#[test]
fn renaming_takes_the_default_along() {
    let planned = plan(&two(), "B\n", &rename("B", "C")).unwrap();
    let effect = Effect::Replace {
        at: 1,
        profile: profile("C"),
    };
    assert_eq!(planned.effect, effect);
    assert_eq!(planned.default.as_deref(), Some("C"));
    assert_eq!(plan(&two(), "A", &rename("B", "C")).unwrap().default, None);
    assert_eq!(plan(&two(), "B", &rename("B", "B")).unwrap().default, None);
}

#[test]
fn deleting_the_default_leaves_none_and_never_another() {
    let planned = plan(&two(), "A", &delete("A")).unwrap();
    assert_eq!(planned.effect, Effect::Remove { at: 0 });
    assert_eq!(planned.default.as_deref(), Some(""));
    assert_eq!(plan(&two(), "B", &delete("A")).unwrap().default, None);
}

#[test]
fn a_duplicate_is_like_its_source_and_leaves_the_default() {
    let planned = plan(&two(), "B", &duplicate("B", "C")).unwrap();
    let effect = Effect::Append {
        profile: profile("C"),
        like: Some(1),
    };
    assert_eq!(planned.effect, effect);
    assert_eq!(planned.default, None);
}

#[test]
fn setting_keeps_the_name_and_drops_empty_tuning() {
    let mut changed = profile("B");
    changed.workers.tuning = Tuning {
        model: Some(String::new()),
        effort: Some("high".into()),
    };
    let planned = plan(&two(), "B", &Change::Set(changed.clone())).unwrap();
    changed.workers.tuning.model = None;
    let effect = Effect::Replace {
        at: 1,
        profile: changed,
    };
    assert_eq!(planned.effect, effect);
    assert_eq!(planned.default, None);
}

#[test]
fn the_default_is_set_or_cleared() {
    let set = plan(&two(), "A", &Change::SetDefault(Some("B".into()))).unwrap();
    assert_eq!(set.effect, Effect::Keep);
    assert_eq!(set.default.as_deref(), Some("B"));
    let cleared = plan(&two(), "A", &Change::SetDefault(None)).unwrap();
    assert_eq!(cleared.default.as_deref(), Some(""));
}

#[test]
fn autocompact_overrides_the_global_limit_only_with_valid_usage() {
    use pr00fview_core::domain::profile::Autocompact::{self, Global, Native, Tokens};
    let tokens = Tokens(800.try_into().unwrap());
    assert!(!tokens.reached(799, 1000, Tokens(700.try_into().unwrap())));
    assert!(tokens.reached(800, 1000, Native));
    assert!(!tokens.reached(800, 799, Native));
    assert!(!Native.reached(999, 1000, Tokens(900.try_into().unwrap())));
    assert!(!Global.reached(999, 1000, Native));
    assert!(Global.reached(900, 1000, Tokens(900.try_into().unwrap())));
    assert!(Autocompact::preset("80%").unwrap().reached(
        800,
        1000,
        Tokens(900.try_into().unwrap())
    ));
}

#[test]
fn native_compaction_hints_scale_with_the_reported_window() {
    use pr00fview_core::domain::profile::native_tokens;
    assert_eq!(native_tokens(Agent::Codex, 200_000), Some(180_000));
    assert_eq!(native_tokens(Agent::Pi, 200_000), Some(183_616));
    assert_eq!(native_tokens(Agent::OpenCode, 200_000), Some(170_000));
    assert_eq!(native_tokens(Agent::OpenCode, 64_000), Some(48_000));
    assert_eq!(native_tokens(Agent::Pi, 8192), None);
    assert_eq!(native_tokens(Agent::Antigravity, 200_000), None);
}

#[test]
fn max_tracks_the_current_window() {
    use pr00fview_core::domain::profile::Autocompact::{Global, Max, Native};
    assert!(!Max.reached(0, 0, Native));
    assert!(!Max.reached(199999, 200000, Native));
    assert!(Max.reached(200000, 200000, Native));
    assert!(Global.reached(1000000, 1000000, Max));
}

#[test]
fn chat_compaction_edits_only_the_matching_profile_role() {
    use pr00fview_core::domain::profile::Autocompact;
    let mut profiles = two();
    profiles[0].workers.tuning.effort = Some("high".into());
    let change = Change::Compact {
        name: "A".into(),
        worker: true,
        agent: Agent::Codex,
        model: Some("small".into()),
        limit: Autocompact::Max,
    };
    let mut expected = profiles[0].clone();
    expected.workers.autocompact = Autocompact::Max;
    assert_eq!(
        plan(&profiles, "B", &change).unwrap(),
        Planned {
            effect: Effect::Replace {
                at: 0,
                profile: expected
            },
            default: None,
        }
    );
    profiles[0].workers.tuning.model = Some("large".into());
    assert_eq!(plan(&profiles, "B", &change), Err(Refused::ModelChanged));
}
