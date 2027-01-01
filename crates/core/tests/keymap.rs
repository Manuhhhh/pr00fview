//! Which keys run each command, and which ones can be chosen.
use pr00fview_core::domain::keymap::{Chord, Command, Keymap, Refusal};
use std::collections::HashSet;

fn chord(text: &str) -> Chord {
    Chord::parse(text).unwrap_or_else(|| panic!("{text}"))
}

#[test]
fn chords_are_written_and_read_back() {
    for text in [
        "ctrl-s",
        "ctrl-alt-shift-cmd-f5",
        "ctrl--",
        "-",
        "ctrl-+",
        "space e",
        "alt-ñ",
    ] {
        assert_eq!(chord(text).to_string(), text);
    }
    for text in [
        "",
        "ctrl-",
        "ctrl-ctrl-a",
        "hyper-a",
        "a b",
        "ctrl-a\n",
        "space ",
    ] {
        assert_eq!(Chord::parse(text), None, "{text:?}");
    }
}

#[test]
fn a_symbol_does_not_mind_the_shift_and_a_digit_stands_for_the_nine() {
    assert!(chord("ctrl-+").meets(&chord("ctrl-shift-+")));
    assert!(!chord("ctrl-t").meets(&chord("ctrl-shift-t")));
    assert!(chord("ctrl-digit").meets(&chord("ctrl-9")));
    assert!(!chord("ctrl-digit").meets(&chord("ctrl-0")));
    assert!(!chord("ctrl-digit").meets(&chord("alt-9")));
}

#[test]
fn a_new_agent_has_a_key_of_its_own_everywhere() {
    assert!(Keymap::default().runs(Command::NewAgent, &chord("ctrl-shift-a")));
    assert_eq!(Command::NewAgent.id(), "new-agent");
    assert_eq!(
        Keymap::default().choose(Command::NewAgent, Some(chord("ctrl-shift-t"))),
        Err(Refusal::Taken(Command::NewTerminal))
    );
}

#[test]
fn every_command_has_a_name_of_its_own_and_usual_keys_that_can_be_read() {
    let ids: HashSet<_> = Command::ALL.iter().map(|c| c.id()).collect();
    assert_eq!(ids.len(), Command::ALL.len());
    for &command in Command::ALL {
        let optional = matches!(
            command,
            Command::NewAgentTab
                | Command::ResetChat
                | Command::ResumeChat
                | Command::UndoMessage
                | Command::CompactChat
        );
        assert_eq!(command.defaults().is_empty(), optional, "{command:?}");
        // Going back to them is always possible.
        assert_eq!(Keymap::default().reset(command), Ok(()), "{command:?}");
    }
}

#[test]
fn a_chosen_key_takes_the_place_of_the_usual_ones_until_it_is_reset() {
    let mut map = Keymap::default();
    assert!(map.runs(Command::Save, &chord("cmd-s")));
    map.choose(Command::Save, Some(chord("ctrl-alt-s")))
        .unwrap();
    assert!(map.runs(Command::Save, &chord("ctrl-alt-s")));
    assert!(!map.runs(Command::Save, &chord("ctrl-s")));
    assert!(map.is_changed(Command::Save));
    map.choose(Command::Save, None).unwrap();
    assert!(map.chords(Command::Save).is_empty());
    map.reset(Command::Save).unwrap();
    assert_eq!(map, Keymap::default());
    map.choose(Command::Find, Some(chord("ctrl-f"))).unwrap();
    assert!(!map.any_changed());
}

#[test]
fn a_key_that_runs_something_in_the_same_place_is_refused() {
    let mut map = Keymap::default();
    let mut refused = |command, text| map.choose(command, Some(chord(text))).unwrap_err();
    assert_eq!(
        refused(Command::Save, "ctrl-t"),
        Refusal::Taken(Command::NewTab)
    );
    assert_eq!(
        refused(Command::NewTab, "ctrl-c"),
        Refusal::Taken(Command::Copy)
    );
    assert_eq!(
        refused(Command::NewTab, "ctrl-3"),
        Refusal::Taken(Command::PickFile)
    );
    assert_eq!(
        refused(Command::PickTab, "ctrl-digit"),
        Refusal::Taken(Command::PickFile)
    );
    // A terminal and the text are never listening at once.
    assert_eq!(
        map.choose(Command::TerminalCopy, Some(chord("ctrl-c"))),
        Ok(())
    );
    // Free once its owner has another.
    map.choose(Command::NewTab, Some(chord("ctrl-alt-t")))
        .unwrap();
    map.choose(Command::Save, Some(chord("ctrl-t"))).unwrap();
    assert_eq!(
        map.reset(Command::NewTab),
        Err(Refusal::Taken(Command::Save))
    );
    assert!(map.runs(Command::NewTab, &chord("ctrl-alt-t")));
}

#[test]
fn a_key_needed_to_write_is_refused_where_there_is_text() {
    let mut map = Keymap::default();
    for (command, text) in [
        (Command::Save, "s"),
        (Command::Save, "shift-s"),
        (Command::NewTab, "enter"),
        (Command::TerminalPaste, "up"),
        (Command::Undo, "u"),
        (Command::Cancel, "q"),
        (Command::PickFile, "ctrl-p"),
        (Command::Find, "alt-digit"),
        (Command::Find, "space f"),
        (Command::Verify, "space"),
    ] {
        let refused = map.choose(command, Some(chord(text)));
        assert_eq!(refused, Err(Refusal::Needed), "{command:?} {text}");
    }
    for (command, text) in [
        (Command::Save, "f2"),
        (Command::Verify, "k"),
        (Command::GoToFile, "space p"),
        (Command::Complete, "shift-tab"),
    ] {
        // `shift-tab` goes back a field in dialogs, where the editor's keys also work.
        let expected = match command {
            Command::Complete => Err(Refusal::Taken(Command::PreviousField)),
            _ => Ok(()),
        };
        assert_eq!(map.choose(command, Some(chord(text))), expected, "{text}");
    }
}

#[test]
fn dialogs_keep_their_usual_keys_beside_the_chosen_one() {
    let mut map = Keymap::default();
    map.choose(Command::Cancel, Some(chord("ctrl-g"))).unwrap();
    assert!(map.runs(Command::Cancel, &chord("ctrl-g")));
    assert!(map.runs(Command::Cancel, &chord("escape")));
    map.choose(Command::Cancel, None).unwrap();
    assert!(!map.any_changed());
}

#[test]
fn choices_are_stored_and_what_cannot_be_used_is_left_out() {
    let mut map = Keymap::default();
    map.choose(Command::Find, None).unwrap();
    map.choose(Command::Save, Some(chord("ctrl-alt-s")))
        .unwrap();
    assert_eq!(map.to_stored(), "save=ctrl-alt-s\nfind=");
    assert_eq!(Keymap::from_stored(&map.to_stored()), map);

    // Two commands that traded their keys are read whole, in any order.
    let traded = Keymap::from_stored("new-tab=ctrl-w\nclose-window=ctrl-t");
    assert!(traded.runs(Command::NewTab, &chord("ctrl-w")));
    assert!(traded.runs(Command::CloseWindow, &chord("ctrl-t")));

    let broken = "save=s\nfind=ctrl-\nnope=ctrl-q\nmenu\nredo=ctrl-t\n";
    assert_eq!(Keymap::from_stored(broken), Keymap::default());
}

#[test]
fn shift_held_from_typing_still_erases() {
    let map = Keymap::default();
    for keys in ["backspace", "shift-backspace"] {
        assert!(map.runs(Command::Backspace, &chord(keys)), "{keys}");
    }
}

#[test]
fn optional_chat_and_agent_keys_can_be_bound_saved_and_removed() {
    for id in [
        "new-agent-tab",
        "reset-chat",
        "resume-chat",
        "undo-message",
        "compact-chat",
    ] {
        let command = *Command::ALL.iter().find(|c| c.id() == id).expect(id);
        let mut map = Keymap::default();
        assert!(map.chords(command).is_empty());
        let key = chord("ctrl-alt-f7");
        map.choose(command, Some(key.clone())).unwrap();
        let mut restored = Keymap::from_stored(&map.to_stored());
        assert!(restored.runs(command, &key));
        restored.choose(command, None).unwrap();
        assert_eq!(restored, Keymap::default());
    }
}
