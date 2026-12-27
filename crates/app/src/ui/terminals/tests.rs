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
    let stroke = |text: &'static str| gpui::Keystroke::parse(text).expect("keystroke");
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

#[test]
fn control_t_and_control_shift_t_open_anywhere_and_control_w_closes_only_on_the_terminal_view() {
    let shortcut = |keys: &'static str, shown| {
        terminal_shortcut(&gpui::Keystroke::parse(keys).expect("keystroke"), shown)
    };
    for shown in [false, true] {
        assert_eq!(shortcut("ctrl-t", shown), Some(Shortcut::Window));
        assert_eq!(shortcut("ctrl-shift-t", shown), Some(Shortcut::New));
        assert_eq!(shortcut("ctrl-shift-a", shown), Some(Shortcut::Agent));
    }
    assert_eq!(shortcut("ctrl-w", true), Some(Shortcut::Close));
    for shown in [false, true] {
        assert_eq!(shortcut("alt-r", shown), Some(Shortcut::RenameTab));
        assert_eq!(
            shortcut("alt-shift-r", shown),
            Some(Shortcut::RenameTerminal)
        );
    }
    assert_eq!(shortcut("ctrl-w", false), None);
    assert_eq!(shortcut("ctrl-1", true), None);
    for keys in ["t", "w", "ctrl-shift-w", "alt-w", "ctrl-c"] {
        assert_eq!(shortcut(keys, true), None, "{keys}");
    }
}

#[test]
fn a_dead_key_waits_for_the_letter_it_accents() {
    // What GPUI reports for the Latin American acute key: the US name of the
    // physical key and no text, because nothing has been typed yet.
    let dead = gpui::Keystroke {
        key: "[".into(),
        key_char: None,
        ..Default::default()
    };
    assert_eq!(terminal_input(&dead), TerminalInput::Ignore);

    let composed = gpui::Keystroke {
        key: "aacute".into(),
        key_char: Some("á".into()),
        ..Default::default()
    };
    assert!(matches!(terminal_input(&composed), TerminalInput::Key(_)));
}

#[test]
fn enter_sends_the_prompt_of_an_agent_and_other_keys_write_in_it() {
    use KeyTarget::Prompt;
    assert_eq!(
        route_terminal_key(Prompt, "enter", false),
        TerminalKey::Submit
    );
    assert_eq!(
        route_terminal_key(Prompt, "shift-enter", true),
        TerminalKey::Newline
    );
    for (key, modified) in [("enter", true), ("a", false), ("escape", false)] {
        assert_eq!(route_terminal_key(Prompt, key, modified), TerminalKey::Type);
    }
}
