use pr00fview_core::domain::terminal::Sessions;
use std::path::Path;

fn names(sessions: &Sessions, query: &str) -> Vec<String> {
    sessions.matching(query).map(|s| s.name.clone()).collect()
}

#[test]
fn a_new_session_is_named_after_its_folder_and_keeps_that_folder() {
    let mut sessions = Sessions::default();
    let first = sessions.create(Path::new("/w/api"));
    let second = sessions.create(Path::new("/w/api"));
    sessions.create(Path::new("/"));

    assert_ne!(first, second);
    assert_eq!(names(&sessions, ""), ["api", "api · 2", "/"]);
    assert_eq!(sessions.get(first).unwrap().cwd, Path::new("/w/api"));
}

#[test]
fn renaming_trims_and_refuses_an_empty_name() {
    let mut sessions = Sessions::default();
    let id = sessions.create(Path::new("/w/api"));

    assert!(sessions.rename(id, "  Review API "));
    assert!(!sessions.rename(id, "   "));
    assert!(!sessions.rename(id + 1, "Other"));
    assert_eq!(names(&sessions, ""), ["Review API"]);
}

#[test]
fn the_filter_matches_name_fragments_in_any_case_and_keeps_the_order() {
    let mut sessions = Sessions::default();
    for folder in ["/w/api", "/w/web", "/w/API-docs"] {
        sessions.create(Path::new(folder));
    }

    assert_eq!(names(&sessions, " aPi "), ["api", "API-docs"]);
    assert_eq!(names(&sessions, "zzz"), Vec::<String>::new());
}

#[test]
fn arrows_move_through_the_filtered_rows_only() {
    let mut sessions = Sessions::default();
    let api = sessions.create(Path::new("/w/api"));
    let web = sessions.create(Path::new("/w/web"));
    let docs = sessions.create(Path::new("/w/api-docs"));

    assert_eq!(sessions.neighbor("api", Some(api), 1), Some(docs));
    assert_eq!(sessions.neighbor("api", Some(docs), 1), Some(docs));
    assert_eq!(sessions.neighbor("api", Some(web), 1), Some(api));
    assert_eq!(sessions.neighbor("", None, -1), Some(api));
    assert_eq!(sessions.neighbor("zzz", Some(api), 1), None);
}

fn tabs(sessions: &Sessions, id: u64) -> (Vec<u32>, u32) {
    let session = sessions.get(id).unwrap();
    let numbers = session.tabs.iter().map(|t| t.number).collect();
    (numbers, session.active_tab().number)
}

#[test]
fn a_session_opens_tabs_and_shows_the_newest_without_touching_the_others() {
    let mut sessions = Sessions::default();
    let api = sessions.create(Path::new("/w/api"));
    let web = sessions.create(Path::new("/w/web"));

    let second = sessions.open_tab(api).unwrap();

    assert_eq!(tabs(&sessions, api), (vec![1, 2], 2));
    assert_eq!(tabs(&sessions, web), (vec![1], 1));
    assert_ne!(second, sessions.get(web).unwrap().active_tab().id);
    assert_eq!(sessions.open_tab(web + 100), None);
}

#[test]
fn closing_the_shown_tab_moves_to_its_neighbor_and_the_last_one_stays() {
    let mut sessions = Sessions::default();
    let api = sessions.create(Path::new("/w/api"));
    let first = sessions.get(api).unwrap().active_tab().id;
    let second = sessions.open_tab(api).unwrap();
    let third = sessions.open_tab(api).unwrap();

    assert!(sessions.select_tab(api, second));
    assert!(sessions.close_tab(api, second));
    assert_eq!(tabs(&sessions, api), (vec![1, 3], 3));

    assert!(sessions.close_tab(api, third));
    assert_eq!(tabs(&sessions, api), (vec![1], 1));

    assert!(!sessions.close_tab(api, first));
    assert!(!sessions.select_tab(api, third));
    // A number is never reused while the session lives.
    sessions.open_tab(api);
    assert_eq!(tabs(&sessions, api), (vec![1, 4], 4));
}

#[test]
fn a_tab_takes_a_name_that_blanks_remove_and_closing_it_forgets() {
    let mut sessions = Sessions::default();
    let id = sessions.create(std::path::Path::new("/w/api"));
    let first = sessions.get(id).unwrap().active_tab().id;
    let second = sessions.open_tab(id).unwrap();

    assert!(sessions.rename_tab(second, "  build "));
    assert_eq!(sessions.get(id).unwrap().tab_name(second), Some("build"));
    assert_eq!(sessions.get(id).unwrap().tab_name(first), None);

    assert!(sessions.rename_tab(second, "   "));
    assert_eq!(sessions.get(id).unwrap().tab_name(second), None);
    assert!(!sessions.rename_tab(999, "x"));

    sessions.rename_tab(second, "build");
    assert!(sessions.close_tab(id, second));
    assert_eq!(sessions.get(id).unwrap().tab_name(second), None);
}

#[test]
fn a_tab_trades_places_with_another_and_stays_the_one_shown() {
    let mut sessions = Sessions::default();
    let id = sessions.create(std::path::Path::new("/w"));
    let first = sessions.get(id).unwrap().active_tab().id;
    let second = sessions.open_tab(id).unwrap();
    let third = sessions.open_tab(id).unwrap();
    let order = |s: &Sessions| {
        let tabs = &s.get(id).unwrap().tabs;
        tabs.iter().map(|t| t.id).collect::<Vec<_>>()
    };
    assert!(sessions.swap_tab(id, third, 0));
    assert_eq!(order(&sessions), [third, second, first]);
    assert_eq!(sessions.get(id).unwrap().active_tab().id, third);
    assert!(!sessions.swap_tab(id, third, 3));
    assert!(!sessions.swap_tab(id, 999, 0));
    assert_eq!(order(&sessions), [third, second, first]);
}

#[test]
fn a_session_moves_to_the_start_or_the_end_of_the_list() {
    let mut sessions = Sessions::default();
    let ids = ["a", "b", "c"].map(|name| sessions.create(std::path::Path::new(name)));
    let order = |sessions: &Sessions| sessions.all().iter().map(|s| s.id).collect::<Vec<_>>();

    assert!(sessions.move_session(ids[0], true));
    assert_eq!(order(&sessions), [ids[1], ids[2], ids[0]]);
    assert!(sessions.move_session(ids[2], false));
    assert_eq!(order(&sessions), [ids[2], ids[1], ids[0]]);
    assert!(!sessions.move_session(99, true));
    assert_eq!(order(&sessions), [ids[2], ids[1], ids[0]]);
}

fn shown(sessions: &Sessions, query: &str) -> Vec<(u64, Vec<bool>)> {
    let rows = sessions.rows(query).into_iter();
    rows.map(|(session, guides)| (session.id, guides)).collect()
}

/// An orchestrator, a terminal of its own, two workers and a worker of the first worker.
fn orchestrated() -> (Sessions, [u64; 5]) {
    let mut sessions = Sessions::default();
    let ids = ["/w/main", "/w/other", "/w/one", "/w/two", "/w/deep"]
        .map(|folder| sessions.create(Path::new(folder)));
    let tab = |sessions: &Sessions, id| sessions.get(id).unwrap().active_tab().id;
    for (worker, spawner) in [(ids[2], ids[0]), (ids[3], ids[0]), (ids[4], ids[2])] {
        let spawner = tab(&sessions, spawner);
        sessions.set_spawner(worker, spawner);
    }
    (sessions, ids)
}

#[test]
fn workers_are_shown_right_under_whoever_spawned_them() {
    let (sessions, [main, other, one, two, deep]) = orchestrated();
    assert_eq!(
        shown(&sessions, ""),
        [
            (main, vec![]),
            (one, vec![true]),
            (deep, vec![true, false]),
            (two, vec![false]),
            (other, vec![]),
        ]
    );
}

#[test]
fn a_worker_whose_orchestrator_is_not_listed_is_a_normal_row() {
    let (mut sessions, [main, other, one, two, deep]) = orchestrated();
    // Filtered out.
    assert_eq!(shown(&sessions, "two"), [(two, vec![])]);
    sessions.remove(main);
    assert_eq!(
        shown(&sessions, ""),
        [
            (other, vec![]),
            (one, vec![]),
            (deep, vec![false]),
            (two, vec![]),
        ]
    );
}

#[test]
fn closing_the_tab_that_spawned_frees_its_workers() {
    let mut sessions = Sessions::default();
    let main = sessions.create(Path::new("/w/main"));
    let second = sessions.open_tab(main).unwrap();
    let worker = sessions.create(Path::new("/w/one"));
    sessions.set_spawner(worker, second);
    assert_eq!(sessions.orchestrator(worker), Some(main));
    sessions.close_tab(main, second);
    assert_eq!(sessions.orchestrator(worker), None);
}

#[test]
fn rows_that_spawned_each_other_are_all_still_shown() {
    let mut sessions = Sessions::default();
    let a = sessions.create(Path::new("/w/a"));
    let b = sessions.create(Path::new("/w/b"));
    let tab = |sessions: &Sessions, id| sessions.get(id).unwrap().active_tab().id;
    let (of_a, of_b) = (tab(&sessions, a), tab(&sessions, b));
    sessions.set_spawner(a, of_b);
    sessions.set_spawner(b, of_a);
    assert_eq!(shown(&sessions, "").len(), 2);
}

#[test]
fn the_arrows_and_the_row_that_takes_a_place_follow_what_is_on_screen() {
    let (sessions, [main, other, one, _, _]) = orchestrated();
    assert_eq!(sessions.neighbor("", Some(main), 1), Some(one));
    assert_eq!(sessions.neighbor("", Some(other), 1), Some(other));
    assert_eq!(sessions.successor(main), Some(one));
}

#[test]
fn only_the_terminal_that_was_spawned_is_a_worker() {
    let (sessions, [main, other, one, ..]) = orchestrated();
    let tab = |id| sessions.get(id).unwrap().active_tab().id;
    assert!(sessions.is_worker(tab(one)));
    assert!(!sessions.is_worker(tab(main)));
    assert!(!sessions.is_worker(tab(other)));
    assert!(!sessions.is_worker(999));
}

#[test]
fn a_session_family_is_its_orchestrator_then_the_workers_as_a_tree() {
    let (sessions, [main, other, one, two, deep]) = orchestrated();
    // The same family, whichever of its members is asked about.
    for member in [main, one, deep] {
        assert_eq!(sessions.family(member), [main, one, deep, two]);
    }
    assert_eq!(sessions.family(other), [other]);
    assert!(sessions.family(99).is_empty());
}
