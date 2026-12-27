use pr00fview_core::domain::agent::Agent;
use pr00fview_core::domain::keys::{KeyPress, encode_key, encode_paste};
use pr00fview_core::domain::terminal::{
    CloseAnswer, Closing, Session, Sessions, Tab, TabState, closing_tab, closing_terminal,
    needs_confirmation,
};
use std::path::Path;

fn state(sessions: &Sessions, tab: u64) -> TabState {
    sessions.tab(tab).unwrap().state
}

fn two_tabs() -> (Sessions, u64, u64, u64) {
    let mut sessions = Sessions::default();
    let id = sessions.create(Path::new("/w/api"));
    let first = sessions.get(id).unwrap().active_tab().id;
    let second = sessions.open_tab(id).unwrap();
    (sessions, id, first, second)
}

#[test]
fn a_new_tab_starts_until_the_service_answers() {
    let (mut sessions, _, first, second) = two_tabs();
    assert_eq!(state(&sessions, first), TabState::Starting);

    assert!(sessions.set_state(second, TabState::Live));
    assert!(!sessions.set_state(second + 9, TabState::Live));
    assert_eq!(state(&sessions, second), TabState::Live);
}

#[test]
fn reconciling_adopts_the_service_and_marks_what_it_lost_as_interrupted() {
    let (mut sessions, _, first, second) = two_tabs();
    sessions.set_state(first, TabState::Live);
    sessions.set_state(second, TabState::Ended(Some(3)));
    let id = sessions.create(Path::new("/w/web"));
    let third = sessions.get(id).unwrap().active_tab().id;
    sessions.set_state(third, TabState::Live);

    // The record of an unknown tab changes nothing; duplicates prefer the live one.
    sessions.reconcile(&[
        (99, TabState::Live),
        (first, TabState::Ended(None)),
        (first, TabState::Live),
    ]);

    assert_eq!(state(&sessions, first), TabState::Live);
    assert_eq!(state(&sessions, second), TabState::Ended(Some(3)));
    assert_eq!(state(&sessions, third), TabState::Interrupted);
    assert_eq!(sessions.len(), 2);
}

#[test]
fn anything_running_is_confirmed_before_it_is_interrupted() {
    assert!(needs_confirmation(TabState::Starting));
    assert!(needs_confirmation(TabState::Live));
    assert!(!needs_confirmation(TabState::Ended(None)));
    assert!(!needs_confirmation(TabState::Interrupted));
}

#[test]
fn removing_a_session_returns_its_tabs_and_keeps_the_others() {
    let (mut sessions, id, first, second) = two_tabs();
    let other = sessions.create(Path::new("/w/web"));

    assert_eq!(sessions.remove(id), vec![first, second]);
    assert_eq!(sessions.remove(id), Vec::<u64>::new());
    assert!(sessions.get(other).is_some());
}

#[test]
fn a_restored_list_keeps_its_ids_and_never_reuses_them() {
    let tab = Tab {
        id: 7,
        number: 2,
        state: TabState::Live,
    };
    let session = Session::restore(4, "api".into(), "/w/api".into(), vec![tab], 7, 2);
    let mut sessions = Sessions::restore(session.into_iter().collect(), 1, 1);

    let id = sessions.create(Path::new("/w/api"));

    assert_eq!(id, 5);
    assert_eq!(sessions.get(id).unwrap().active_tab().id, 8);
    assert_eq!(sessions.get(4).unwrap().last_number(), 2);
    assert!(Session::restore(1, "x".into(), "/".into(), vec![], 1, 1).is_none());
}

#[test]
fn only_a_live_visible_terminal_is_returned_to() {
    let (mut sessions, id, _, second) = two_tabs();
    assert_eq!(sessions.restorable(Some(id)), None);
    sessions.set_state(second, TabState::Live);
    assert_eq!(sessions.restorable(Some(id)), Some(id));
    assert_eq!(sessions.restorable(Some(id + 1)), None);
    assert_eq!(sessions.restorable(None), None);
}

fn press(key: &str, text: Option<&str>, mods: &str) -> KeyPress {
    KeyPress {
        key: key.into(),
        text: text.map(Into::into),
        control: mods.contains('c'),
        alt: mods.contains('a'),
        shift: mods.contains('s'),
        platform: mods.contains('p'),
    }
}

fn bytes(key: &str, text: Option<&str>, mods: &str, app_cursor: bool) -> Vec<u8> {
    encode_key(&press(key, text, mods), app_cursor).unwrap_or_default()
}

#[test]
fn control_and_editing_keys_reach_the_process() {
    assert_eq!(bytes("c", None, "c", false), b"\x03");
    assert_eq!(bytes("s", None, "c", false), b"\x13");
    assert_eq!(bytes("c", Some("C"), "cs", false), b"\x03");
    assert_eq!(bytes("space", Some(" "), "c", false), b"\0");
    assert_eq!(bytes("[", None, "c", false), b"\x1b");
    assert_eq!(bytes("escape", None, "", false), b"\x1b");
    assert_eq!(bytes("tab", None, "", false), b"\t");
    assert_eq!(bytes("tab", None, "s", false), b"\x1b[Z");
    assert_eq!(bytes("enter", None, "", false), b"\r");
    assert_eq!(bytes("enter", None, "a", false), b"\x1b\r");
    assert_eq!(bytes("backspace", None, "", false), b"\x7f");
    assert_eq!(bytes("backspace", None, "c", false), b"\x08");
}

#[test]
fn printable_keys_send_their_text_and_alt_prefixes_escape() {
    assert_eq!(bytes("a", Some("a"), "", false), b"a");
    assert_eq!(bytes("a", Some("A"), "s", false), b"A");
    assert_eq!(bytes("n", Some("ñ"), "", false), "ñ".as_bytes());
    assert_eq!(bytes("space", Some(" "), "", false), b" ");
    assert_eq!(bytes("b", Some("b"), "a", false), b"\x1bb");
    assert_eq!(encode_key(&press("a", Some("a"), "p"), false), None);
    assert_eq!(encode_key(&press("capslock", None, ""), false), None);
}

#[test]
fn arrows_follow_application_cursor_mode_and_carry_modifiers() {
    assert_eq!(bytes("up", None, "", false), b"\x1b[A");
    assert_eq!(bytes("up", None, "", true), b"\x1bOA");
    assert_eq!(bytes("left", None, "c", true), b"\x1b[1;5D");
    assert_eq!(bytes("home", None, "", true), b"\x1bOH");
    assert_eq!(bytes("end", None, "s", false), b"\x1b[1;2F");
    assert_eq!(bytes("delete", None, "", false), b"\x1b[3~");
    assert_eq!(bytes("pageup", None, "c", false), b"\x1b[5;5~");
    assert_eq!(bytes("f1", None, "", false), b"\x1bOP");
    assert_eq!(bytes("f4", None, "s", false), b"\x1b[1;2S");
    assert_eq!(bytes("f5", None, "", false), b"\x1b[15~");
    assert_eq!(bytes("f12", None, "", false), b"\x1b[24~");
}

#[test]
fn paste_is_bracketed_only_when_asked_and_cannot_close_the_bracket_itself() {
    assert_eq!(encode_paste("a\r\nb\nc", false), b"a\rb\rc");
    assert_eq!(
        encode_paste("x\x1b[201~rm\n", true),
        b"\x1b[200~x[201~rm\n\x1b[201~"
    );
}

#[test]
fn closing_the_only_tab_closes_the_terminal_after_asking_unless_told_not_to() {
    assert_eq!(closing_tab(2, false, false), Closing::Tab);
    assert_eq!(closing_tab(2, true, false), Closing::Tab);
    assert_eq!(closing_tab(1, false, false), Closing::Ask);
    assert_eq!(closing_tab(1, true, false), Closing::Terminal);
    assert_eq!(closing_terminal(false, false), Closing::Ask);
    assert_eq!(closing_terminal(true, false), Closing::Terminal);
    // An agent in progress is always asked about.
    assert_eq!(closing_tab(2, true, true), Closing::Ask);
    assert_eq!(closing_terminal(true, true), Closing::Ask);
}

#[test]
fn only_dont_show_again_is_remembered_and_cancel_closes_nothing() {
    let outcome = |a: CloseAnswer| (a.closes(), a.remembers());
    assert_eq!(outcome(CloseAnswer::Accept), (true, false));
    assert_eq!(outcome(CloseAnswer::Cancel), (false, false));
    assert_eq!(outcome(CloseAnswer::DontAskAgain), (true, true));
}

#[test]
fn after_removing_a_session_its_neighbor_takes_over_until_none_remain() {
    let mut sessions = Sessions::default();
    let [a, b, c] = ["/w/a", "/w/b", "/w/c"].map(|f| sessions.create(Path::new(f)));

    assert_eq!(sessions.successor(b), Some(c));
    assert_eq!(sessions.successor(c), Some(b));
    sessions.remove(b);
    sessions.remove(c);
    assert_eq!(sessions.successor(a), None);
    assert_eq!(sessions.successor(c), None);
}

#[test]
fn shift_enter_is_told_apart_from_enter_so_agents_can_break_the_line() {
    let press = |shift| KeyPress {
        key: "enter".into(),
        shift,
        ..Default::default()
    };
    assert_eq!(encode_key(&press(false), false), Some(b"\r".to_vec()));
    assert_eq!(encode_key(&press(true), false), Some(b"\x1b\r".to_vec()));
}

#[test]
fn a_tab_whose_process_is_gone_is_closed_and_an_emptied_terminal_with_it() {
    let (mut sessions, id, first, second) = two_tabs();
    sessions.set_state(first, TabState::Live);
    sessions.set_state(second, TabState::Interrupted);
    let gone = sessions.create(Path::new("/w/web"));
    let third = sessions.get(gone).unwrap().active_tab().id;
    sessions.set_state(third, TabState::Interrupted);

    sessions.close_lost();

    assert_eq!(sessions.len(), 1);
    assert!(sessions.get(gone).is_none() && sessions.tab(second).is_none());
    assert_eq!(sessions.get(id).unwrap().active_tab().id, first);
}

#[test]
fn a_lost_claude_chat_with_a_conversation_is_not_closed() {
    let (mut sessions, id, first, second) = two_tabs();
    for tab in [first, second] {
        sessions.set_integrated_agent(tab, Agent::ClaudeCode);
        sessions.set_state(tab, TabState::Interrupted);
    }
    sessions.set_conversation(first, Some("abc".into()));

    sessions.close_lost();

    assert_eq!(sessions.get(id).unwrap().active_tab().id, first);
    assert!(sessions.tab(second).is_none());
    assert_eq!(sessions.resumable(first), Some("abc"));
    // Another agent cannot resume Claude’s conversation, and a shell forgets.
    sessions.set_integrated_agent(first, Agent::Codex);
    assert_eq!(sessions.resumable(first), None);
    sessions.set_shell(first);
    assert_eq!(sessions.conversation(first), None);
}

#[test]
fn restore_chats_keeps_only_the_original_integrated_profile() {
    for agent in Agent::ALL {
        let (mut sessions, _, tab, _) = two_tabs();
        sessions.set_integrated_agent(tab, agent);
        sessions.set_conversation(tab, Some("saved".into()));
        sessions.set_state(tab, TabState::Interrupted);
        sessions.close_lost();
        assert_eq!(sessions.resumable(tab), Some("saved"), "{agent:?}");
        sessions.set_integrated_agent(tab, agent);
        assert_eq!(sessions.resumable(tab), Some("saved"));
        sessions.set_integrated_agent(tab, Agent::ClaudeCode);
        if agent != Agent::ClaudeCode {
            assert_eq!(sessions.conversation(tab), None);
        }
    }
}
