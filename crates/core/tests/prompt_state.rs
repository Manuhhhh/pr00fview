use pr00fview_core::domain::{
    agent::Activity,
    keys::KeyPress,
    terminal::prompt_state::{Draft, PromptState},
};

const LIMIT: usize = 8;

fn press(key: &str) -> KeyPress {
    KeyPress {
        key: key.into(),
        text: (key.chars().count() == 1).then(|| key.into()),
        ..KeyPress::default()
    }
}

fn typed(keys: &[&str]) -> PromptState {
    let mut state = PromptState::new();
    for key in keys {
        state.key(&press(key), false);
    }
    state
}

#[test]
fn a_new_prompt_is_empty() {
    let state = PromptState::new();
    assert_eq!(state.draft(), None);
    assert_eq!(state.message(), Some(""));
    assert!(!state.escaped() && !state.backslash() && !state.doubtful());
}

#[test]
fn typing_and_entering_move_the_draft() {
    let mut state = typed(&["a", "b", "backspace"]);
    assert_eq!(state.draft(), Some(Draft::Unsent));
    assert_eq!(state.message(), Some("a"));
    state.key(&press("enter"), false);
    assert_eq!(state.draft(), Some(Draft::Submitted));
    assert_eq!(state.message(), Some(""));
}

#[test]
fn enter_on_an_empty_prompt_sends_nothing() {
    assert_eq!(typed(&["enter"]).draft(), None);
}

#[test]
fn an_escaped_enter_only_breaks_the_line() {
    let state = typed(&["\\", "enter"]);
    assert_eq!(state.draft(), Some(Draft::Unsent));
    assert_eq!(state.message(), None);
}

#[test]
fn moving_after_a_backslash_is_doubtful_and_loses_the_message() {
    let state = typed(&["\\", "left"]);
    assert!(state.doubtful());
    assert_eq!(state.message(), None);
}

#[test]
fn an_answer_to_a_question_stays_out_of_the_prompt() {
    let mut state = PromptState::new();
    state.key(&press("y"), true);
    assert_eq!(state.draft(), None);
    assert_eq!(state.message(), Some(""));
    // It may have been typed after the answer, so it still holds the prompt.
    assert!(!state.free(None, || true));
    state.key(&press("enter"), false);
    assert_eq!(state.draft(), Some(Draft::Submitted));
}

#[test]
fn a_paste_joins_the_message_up_to_the_limit() {
    let mut state = PromptState::new();
    state.pasted("a\r\nb\r@", LIMIT, false);
    assert_eq!(state.message(), Some("a\nb\n@"));
    assert_eq!(state.draft(), Some(Draft::Unsent));
    assert!(state.doubtful());
    state.pasted("123456789", LIMIT, false);
    assert_eq!(state.message(), None);
}

#[test]
fn a_wheel_arrow_may_bring_back_a_prompt() {
    let mut state = PromptState::new();
    state.wheeled(false, true, false);
    assert_eq!(state.draft(), None, "nothing is below an empty prompt");
    assert_eq!(state.message(), None);
    state.wheeled(true, true, false);
    assert_eq!(state.draft(), Some(Draft::Unsent));
}

#[test]
fn a_pointer_report_loses_the_message() {
    let mut state = typed(&["\\"]);
    state.moved();
    assert_eq!(state.message(), None);
    assert!(state.doubtful());
}

#[test]
fn what_was_left_is_not_what_the_user_wrote() {
    let mut state = PromptState::new();
    state.left("note", false);
    assert_eq!(state.draft(), Some(Draft::Left));
    assert!(state.unwritten(None, || true));
    assert!(!state.free(None, || true));
    let mut written = typed(&["a"]);
    written.left("note", false);
    assert_eq!(written.draft(), Some(Draft::Unsent));
}

#[test]
fn the_screen_decides_when_it_is_known() {
    let written = typed(&["a"]);
    assert!(written.free(Some(true), || true));
    assert!(!written.free(Some(true), || false));
    assert!(!written.free(Some(false), || true));
    assert!(!written.free(None, || true));
    assert!(written.unwritten(Some(true), || true));
    assert!(!written.unwritten(Some(false), || true));
    assert!(PromptState::new().unwritten(Some(false), || false));
}

#[test]
fn enter_sends_only_a_message_written_and_shown() {
    assert!(typed(&["a"]).holds_message(false));
    assert!(!typed(&["a"]).holds_message(true));
    assert!(!typed(&["\\"]).holds_message(false));
    assert!(!PromptState::new().holds_message(false));
    let mut left = PromptState::new();
    left.left("note", false);
    assert!(left.holds_message(false));
}

#[test]
fn a_new_turn_takes_what_was_submitted() {
    let mut state = typed(&["@", "enter"]);
    state.agent_moved(Some(Activity::Done), Some(Activity::Working));
    assert_eq!(state.draft(), None);
    assert!(!state.doubtful() && !state.backslash());
}

#[test]
fn the_end_of_a_turn_takes_only_an_undoubted_enter() {
    let mut state = typed(&["a", "enter"]);
    state.agent_moved(Some(Activity::Working), Some(Activity::Done));
    assert_eq!(state.draft(), None);
    let mut doubted = typed(&["@", "enter"]);
    doubted.agent_moved(Some(Activity::Working), Some(Activity::Done));
    assert_eq!(doubted.draft(), Some(Draft::Submitted));
}

#[test]
fn a_question_keeps_what_was_submitted() {
    let mut state = typed(&["a", "enter"]);
    state.agent_moved(Some(Activity::Working), Some(Activity::AwaitingReply));
    assert_eq!(state.draft(), Some(Draft::Unsent));
    let mut resumed = typed(&["a", "enter"]);
    resumed.agent_moved(Some(Activity::AwaitingReply), Some(Activity::Working));
    assert_eq!(resumed.draft(), Some(Draft::Submitted));
}

#[test]
fn submitting_and_erasing_replace_the_draft() {
    let mut state = typed(&["a"]);
    state.submitted();
    assert_eq!(state.draft(), Some(Draft::Submitted));
    state.erased();
    assert_eq!(state.draft(), None);
    assert_eq!(state.message(), Some(""));
}
