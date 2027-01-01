//! Keys that were changed, pressed on the window: what they run and what they no longer do.
use super::*;
use crate::ui::{
    ai::{Starter, set_default_agent},
    keys,
    windows::WindowRef,
};
use gpui::{InputPreference, Keystroke, KeystrokeEvent, Window};
use pr00fview_core::domain::{activation::Scope, agent::Agent, keymap::Command};

/// Presses `text` where every key goes first.
fn press(text: &'static str, v: &mut ReviewView, w: &mut Window, cx: &mut Context<ReviewView>) {
    let event = KeystrokeEvent {
        keystroke: Keystroke::parse(text).expect("keystroke"),
        input_preference: InputPreference::KeyBindings,
        action: None,
        context_stack: Vec::new(),
    };
    v.intercept(&event, w, cx);
}

fn with_window(
    script: impl FnOnce(&mut ReviewView, &mut Window, &mut Context<ReviewView>) + 'static,
) {
    let ran = Rc::new(RefCell::new(false));
    let report = ran.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        crate::ui::editor::bind_keys(cx);
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, w, cx| {
                    script(v, w, cx);
                    *report.borrow_mut() = true;
                })
                .expect("view");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    keys::set_stored("");
    assert!(*ran.borrow(), "the script did not end");
}

#[test]
fn a_key_is_changed_by_pressing_it_in_settings_and_the_old_one_does_nothing() {
    with_window(|v, w, cx| {
        v.show_settings(cx);
        assert_eq!(keys::label(Command::GoToFile), "Espacio E");
        assert_eq!(keys::quick_letter().as_deref(), Some("E"));
        v.await_keys(Command::GoToFile, w, cx);
        // What the pressed keys run now does not happen while they are recorded.
        press("ctrl-w", v, w, cx);
        assert!(v.settings_shown());
        assert_eq!(keys::label(Command::GoToFile), "Espacio E");
        // It was refused: another can be pressed at once.
        press("ctrl-alt-p", v, w, cx);
        assert_eq!(keys::label(Command::GoToFile), "Ctrl+Alt+P");
        assert_eq!(keys::quick_letter().as_deref(), None);
        assert!(v.nav.quick.is_none());

        press("space", v, w, cx);
        press("e", v, w, cx);
        assert!(v.nav.quick.is_none());
        press("ctrl-alt-p", v, w, cx);
        assert!(v.nav.quick.is_some());
        press("escape", v, w, cx);
        assert!(v.nav.quick.is_none());

        v.await_keys(Command::GoToFile, w, cx);
        press("space", v, w, cx);
        press("p", v, w, cx);
        assert_eq!(keys::label(Command::GoToFile), "Espacio P");
        assert_eq!(keys::quick_letter().as_deref(), Some("P"));
        press("space", v, w, cx);
        press("p", v, w, cx);
        assert!(v.nav.quick.is_some());
    });
}

#[test]
fn escape_leaves_the_keys_of_a_command_as_they_were() {
    with_window(|v, w, cx| {
        v.show_settings(cx);
        v.await_keys(Command::Save, w, cx);
        press("escape", v, w, cx);
        assert_eq!(keys::label(Command::Save), "Ctrl+S");
        // Nothing waits any more: the keys run what they run.
        press("ctrl-w", v, w, cx);
        assert!(!v.settings_shown());
    });
}

#[test]
fn digits_are_changed_for_the_nine_at_once_and_shift_goes_with_their_symbol() {
    with_window(|v, w, cx| {
        v.show_settings(cx);
        v.windows.files.push(WindowRef::File("/w/a.rs".into()));
        v.await_keys(Command::SwapFile, w, cx);
        press("ctrl-alt-3", v, w, cx);
        assert_eq!(keys::label(Command::SwapFile), "Ctrl+Alt+1…9");
        assert_eq!(v.windows.files[0], WindowRef::Settings);
        press("ctrl-alt-2", v, w, cx);
        assert_eq!(v.windows.files[1], WindowRef::Settings);
    });
}

#[test]
fn a_key_chosen_for_dialogs_works_beside_the_usual_one() {
    keys::set_stored("cancel=ctrl-g\nnext=ctrl-n");
    with_window(|v, w, cx| {
        for close in ["ctrl-g", "escape"] {
            press("f10", v, w, cx);
            assert!(v.menus_open());
            press("ctrl-n", v, w, cx);
            press(close, v, w, cx);
            assert!(!v.menus_open(), "{close}");
        }
    });
}

#[test]
fn the_editor_drops_the_keys_it_no_longer_has() {
    keys::set_stored("undo=ctrl-alt-u\nredo=");
    with_window(|_, _, cx| {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let bound = |action: &dyn gpui::Action| -> Vec<String> {
            keymap
                .bindings_for_action(action)
                .flat_map(|b| b.keystrokes())
                .map(|k| k.inner().key.clone())
                .collect()
        };
        assert_eq!(bound(&crate::ui::editor::Undo), ["u"]);
        assert!(bound(&crate::ui::editor::Redo).is_empty());
        assert!(!bound(&crate::ui::editor::Copy).is_empty());
    });
}

#[test]
fn a_hidden_extension_leaves_the_side_panel_and_stays_in_settings() {
    with_window(|v, w, cx| {
        let ids = |listed: Vec<crate::ui::extensions::Listed>| -> Vec<String> {
            listed.into_iter().map(|e| e.id).collect()
        };
        let all = ids(v.listed_extensions(""));
        let id = all[0].clone();
        assert_eq!(ids(v.shown_extensions("")), all);
        v.toggle_unlisted(&id, cx);
        assert!(!ids(v.shown_extensions("")).contains(&id));
        assert!(!ids(v.shown_extensions(&id)).contains(&id));
        assert_eq!(ids(v.listed_extensions("")), all);
        // It is one of this machine, whatever project is open.
        v.enter_workspace(None, Vec::new(), cx);
        assert!(!ids(v.shown_extensions("")).contains(&id));
        assert!(!v.ext.hidden_open && !v.ext.listed_folded);
        v.toggle_unlisted(&id, cx);
        assert!(ids(v.shown_extensions("")).contains(&id));
        let _ = w;
    });
    // As it is stored.
    settings::set_unlisted("rust\n\n stack-lean \n");
    assert!(settings::unlisted("rust") && settings::unlisted("stack-lean"));
    assert!(!settings::unlisted("") && !settings::unlisted("bun"));
}

#[test]
fn one_list_of_extensions_takes_the_room_and_gives_it_back() {
    with_window(|v, _, cx| {
        assert_eq!(v.ext.expanded(), None);
        v.toggle_expanded(Scope::Off, cx);
        assert_eq!(v.ext.expanded(), Some(Scope::Off));
        v.toggle_expanded(Scope::Global, cx);
        assert_eq!(v.ext.expanded(), Some(Scope::Global));
        v.toggle_expanded(Scope::Global, cx);
        assert_eq!(v.ext.expanded(), None);
    });
}

#[test]
fn the_new_agent_key_opens_a_session_with_the_default_agent_or_claude() {
    with_window(|v, w, cx| {
        let started = |v: &ReviewView| {
            let id = v.terminals.selected.expect("a session");
            let tab = v.terminals.sessions.get(id).expect("listed").active_tab();
            v.terminals.sessions.integrated_agent(tab.id)
        };
        set_default_agent("codex-acp");
        press("ctrl-shift-a", v, w, cx);
        assert_eq!(started(v), Some(Agent::Codex));
        let session = v.terminals.selected;
        let first = v.terminals.current_tab().unwrap().id;
        keys::set_stored("new-agent-tab=ctrl-alt-f7");
        press("ctrl-alt-f7", v, w, cx);
        assert_eq!(v.terminals.selected, session);
        assert_ne!(v.terminals.current_tab().unwrap().id, first);
        assert_eq!(started(v), Some(Agent::Codex));
        // Without a default it is Claude, in its terminal, as from the box of the chat.
        set_default_agent("");
        assert_eq!(v.new_agent_starter(), Starter::Terminal(Agent::ClaudeCode));
    });
}

#[test]
fn the_search_of_the_keys_finds_by_name_or_by_assigned_key() {
    use Command::*;
    with_window(|v, w, cx| {
        let listed = keys::listed;
        assert_eq!(listed("  "), Command::ALL);
        assert_eq!(listed("key:"), Command::ALL);
        let named = listed("TERMINAL");
        assert!(named.contains(&NewTerminal) && named.contains(&TerminalCopy));
        assert!(!named.contains(&Save));
        assert!(listed("qwerty").is_empty());
        assert!(!listed("key:ctrl+cmd+a").contains(&SelectAll));

        for query in ["key:ctrl+shift+t", "Key: Ctrl-Shift-T", "key:shift ctrl t"] {
            assert_eq!(listed(query), [NewTerminal], "{query}");
        }
        // A key is a whole one: the `t` of `ctrl` or `shift` is not it.
        assert_eq!(listed("key:t"), [NewTab, NewTerminal]);
        assert_eq!(listed("key:f12"), [GoToDefinition]);
        assert!(listed("key:ctrl++").contains(&ZoomIn));
        let third = listed("key:ctrl+3");
        assert!(third.contains(&PickFile) && !third.contains(&PickTab));
        assert!(listed("key:space+e").contains(&GoToFile));

        // It follows what was chosen.
        v.show_settings(cx);
        v.await_keys(NewTerminal, w, cx);
        press("ctrl-alt-j", v, w, cx);
        assert_eq!(listed("key:ctrl+alt+j"), [NewTerminal]);
        assert!(listed("key:ctrl+shift+t").is_empty());
    });
}

#[test]
fn what_is_written_in_the_profile_search_runs_no_review_key() {
    with_window(|v, w, cx| {
        v.open_profile_menu(Default::default(), vec![], w, cx);
        // Any review key that acts forgets the pending confirmation.
        v.confirm_clear = true;
        for key in ["a", "1", "z"] {
            let keystroke = Keystroke::parse(key).expect("keystroke");
            v.on_key(
                &gpui::KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                },
                w,
                cx,
            );
        }
        assert!(v.confirm_clear);
    });
}

#[test]
fn space_in_the_profile_search_stays_in_the_search() {
    with_window(|v, w, cx| {
        v.open_profile_menu(Default::default(), vec![], w, cx);
        press("space", v, w, cx);
        assert!(v.nav.space.is_none(), "Space waits for no second key");
        press("e", v, w, cx);
        assert!(v.nav.quick.is_none(), "Go to file stays closed");
        assert!(v.terminals.profile_menu.is_some());
    });
}

#[test]
fn a_chord_with_modifiers_still_runs_from_the_profile_search() {
    with_window(|v, w, cx| {
        assert!(!v.terminals.shown && !v.terminals.docked);
        v.open_profile_menu(Default::default(), vec![], w, cx);
        press("ctrl-shift-t", v, w, cx);
        assert!(v.terminals.shown || v.terminals.docked);
    });
}

#[test]
fn escape_dismisses_the_extension_menu_without_hiding_the_entry() {
    with_window(|v, w, cx| {
        let id = v.shown_extensions("")[0].id.clone();
        v.select_extension(id.clone(), Default::default(), cx);
        assert!(v.ext.scope_menu_open());
        press("down", v, w, cx);
        press("escape", v, w, cx);
        assert!(!v.ext.scope_menu_open());
        assert!(v.shown_extensions("").iter().any(|entry| entry.id == id));
    });
}

#[test]
fn selecting_an_extension_waits_for_a_scope_and_skips_the_current_one() {
    with_window(|v, w, cx| {
        Arc::make_mut(&mut v.services).activation = Some(crate::ui::Activations {
            load: Arc::new(|_| Default::default()),
            set: Arc::new(|_, _, _| Ok(())),
        });
        let entry = v
            .shown_extensions("")
            .into_iter()
            .find(|e| v.scoped_ids(e).is_some())
            .unwrap();
        for id in v.scoped_ids(&entry).unwrap() {
            v.ext.activation.set(&id, Scope::Global);
        }
        let search = v.nav.field(Field::Extensions).clone();
        search.update(cx, |input, cx| input.type_text(&entry.name, cx));
        w.focus(&search.focus_handle(cx), cx);
        press("enter", v, w, cx);
        assert!(v.ext.scope_menu_open());
        press("enter", v, w, cx);
        assert!(v.ext.scope_menu_open());
        assert_eq!(v.bucket(&entry), Scope::Global);
        press("down", v, w, cx);
        press("enter", v, w, cx);
        assert_eq!(v.bucket(&entry), Scope::Project);
        assert!(!v.ext.scope_menu_open());
    });
}

#[test]
fn workspace_keyboard_moves_the_open_project_and_keeps_its_focus() {
    use crate::ui::navigation::Panel;
    use pr00fview_core::ports::recent::Recent;
    with_window(|v, w, cx| {
        v.toggle_panel(Panel::Projects, w, cx);
        v.selector.entries = ["demo", "other"]
            .into_iter()
            .map(|name| Recent {
                name: name.into(),
                root: name.into(),
                current: name == "demo",
            })
            .collect();
        press("right", v, w, cx);
        press("enter", v, w, cx);
        assert!(v.selector.entries[1].current);
        assert!(!v.focus.is_focused(w));
        press("escape", v, w, cx);
        assert!(v.focus.is_focused(w));
    });
}

#[test]
fn workspace_chat_keyboard_picks_the_other_clone_without_opening_it() {
    use pr00fview_core::ports::recent::Recent;
    with_window(|v, w, cx| {
        v.root = Some("/a/demo".into());
        v.selector.entries = vec![Recent {
            root: "/b/demo".into(),
            name: "demo".into(),
            current: false,
        }];
        v.chat_home(w, cx);
        for key in ["tab", "down", "enter"] {
            assert!(v.chat_key(
                &KeystrokeEvent {
                    keystroke: Keystroke::parse(key).unwrap(),
                    input_preference: InputPreference::KeyBindings,
                    action: None,
                    context_stack: Vec::new(),
                },
                w,
                cx
            ));
        }
        assert_eq!(v.chat.project.as_deref(), Some(Path::new("/b/demo")));
        assert_eq!(v.root.as_deref(), Some(Path::new("/a/demo")));
    });
}
