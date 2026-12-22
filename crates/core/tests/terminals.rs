use proofview_core::domain::terminal::Sessions;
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
