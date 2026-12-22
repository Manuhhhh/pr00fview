use super::*;

#[test]
fn a_focused_terminal_takes_every_key_and_the_review_takes_none() {
    for (key, modified) in [
        ("c", true),
        ("escape", false),
        ("tab", false),
        ("up", false),
        ("s", true),
        ("1", false),
    ] {
        assert_eq!(
            route_terminal_key(KeyTarget::Terminal, key, modified),
            TerminalKey::Send
        );
    }
}

#[test]
fn the_list_inputs_keep_their_keys_to_themselves() {
    use KeyTarget::{Elsewhere, Filter, Rename};
    assert_eq!(route_terminal_key(Filter, "c", false), TerminalKey::Type);
    assert_eq!(
        route_terminal_key(Filter, "space", false),
        TerminalKey::Type
    );
    assert_eq!(
        route_terminal_key(Filter, "down", false),
        TerminalKey::Move(1)
    );
    assert_eq!(
        route_terminal_key(Filter, "enter", false),
        TerminalKey::Open
    );
    assert_eq!(
        route_terminal_key(Rename, "enter", false),
        TerminalKey::Commit
    );
    assert_eq!(route_terminal_key(Rename, "up", false), TerminalKey::Type);
    assert_eq!(
        route_terminal_key(Rename, "escape", false),
        TerminalKey::Cancel
    );
    assert_eq!(route_terminal_key(Elsewhere, "c", false), TerminalKey::Pass);
}

#[test]
fn only_control_shift_c_and_v_are_the_clipboard_and_the_rest_is_input() {
    let stroke = |text: &str| gpui::Keystroke::parse(text).expect("keystroke");
    assert_eq!(terminal_input(&stroke("ctrl-shift-c")), TerminalInput::Copy);
    assert_eq!(
        terminal_input(&stroke("ctrl-shift-v")),
        TerminalInput::Paste
    );
    for keys in ["ctrl-c", "ctrl-v", "ctrl-s", "escape", "tab", "f5"] {
        assert!(matches!(
            terminal_input(&stroke(keys)),
            TerminalInput::Key(_)
        ));
    }
}
