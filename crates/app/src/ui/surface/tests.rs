use std::{cell::RefCell, sync::Mutex, time::Duration};

use pr00fview_core::{
    domain::activation::{Activation, Scope, data_id},
    domain::surface::{Entry, Menu},
    ports::surface::Woken,
};

use super::super::editor_regressions::plain_view;
use super::*;

/// A program that says what it is told to and remembers what it hears.
#[derive(Default)]
struct Fake {
    waiting: Mutex<Vec<Update>>,
    heard: Mutex<Vec<Event>>,
    stopped: Mutex<usize>,
    woken: Mutex<Option<Woken>>,
    problem: Mutex<Option<String>>,
}

impl Fake {
    fn say(&self, update: Update) {
        self.waiting.lock().unwrap().push(update);
        if let Some(woken) = &*self.woken.lock().unwrap() {
            woken();
        }
    }
}

struct Handle(Arc<Fake>);

impl PanelProgram for Handle {
    fn id(&self) -> &str {
        "demo"
    }
    fn start(&self, _: &str, woken: Woken) -> Result<Box<dyn PanelSession>, String> {
        *self.0.woken.lock().unwrap() = Some(woken);
        self.0.say(Update::Show(Place::Side, Some(form("a"))));
        Ok(Box::new(Handle(self.0.clone())))
    }
}

impl PanelSession for Handle {
    fn send(&self, event: Event) -> Result<(), String> {
        self.0.heard.lock().unwrap().push(event);
        Ok(())
    }
    fn poll(&self) -> Vec<Update> {
        std::mem::take(&mut self.0.waiting.lock().unwrap())
    }
    fn problem(&self) -> Option<String> {
        self.0.problem.lock().unwrap().clone()
    }
    fn stop(&self) {
        *self.0.stopped.lock().unwrap() += 1;
    }
}

fn input(id: &str, value: &str, secret: bool, lines: usize) -> Block {
    Block::Input(Input {
        id: id.into(),
        value: value.into(),
        secret,
        lines,
        ..Input::default()
    })
}

fn menu() -> Menu {
    let entry = |id: &str, confirm: Option<&str>, enabled| Entry {
        id: id.into(),
        label: id.into(),
        enabled,
        confirm: confirm.map(Into::into),
    };
    vec![
        vec![entry("rows", None, true), entry("off", None, false)],
        vec![entry("drop", Some("Sure?"), true)],
    ]
}

fn form(host: &str) -> View {
    View {
        title: "Demo".into(),
        revision: 4,
        blocks: vec![
            Block::Row(vec![input("host", host, false, 1)]),
            input("password", "", true, 1),
            Block::Toggle {
                id: "save".into(),
                label: "Save".into(),
                on: false,
            },
            Block::Select {
                id: "kind".into(),
                label: "Kind".into(),
                options: vec![("x".into(), "X".into()), ("y".into(), "Y".into())],
                value: "x".into(),
            },
            Block::Button(Button {
                id: "go".into(),
                label: "Go".into(),
                enabled: true,
                primary: true,
                confirm: Some("Sure?".into()),
                ..Button::default()
            }),
            Block::List {
                id: "tree".into(),
                items: (0..500)
                    .map(|at| Item {
                        id: at.to_string(),
                        label: format!("table {at}"),
                        detail: "view".into(),
                        depth: at % 3,
                        open: Some(true),
                        selected: at == 2,
                        icon: Some(Glyph::Table),
                        menu: Some("table".into()),
                        strong: at == 0,
                        actions: vec![Button {
                            id: format!("drop-{at}"),
                            label: "Drop".into(),
                            enabled: true,
                            icon: Some(Glyph::Trash),
                            compact: true,
                            ..Button::default()
                        }],
                        ..Item::default()
                    })
                    .collect(),
                menus: BTreeMap::from([("table".into(), menu())]),
            },
        ],
        ..View::default()
    }
}

fn grid() -> View {
    let row = |at: usize| vec![Some(format!("{at}\nmore")), None, Some("w".repeat(90))];
    View {
        title: "Rows".into(),
        revision: 1,
        blocks: vec![
            input("sql", "SELECT 1", false, 6),
            Block::Text {
                text: "ok\n\nend".into(),
                tone: Tone::Good,
                code: true,
            },
            Block::Table(Table {
                id: "rows".into(),
                columns: vec!["a".into(), "b".into(), "c".into()],
                rows: (0..2_000).map(row).collect(),
                selected: Some(1),
            }),
        ],
        ..View::default()
    }
}

fn side() -> Spot {
    Spot {
        panel: 0,
        place: Place::Side,
    }
}

type Step = Box<dyn FnMut(&mut ReviewView, &mut Window, &mut Context<ReviewView>) -> bool>;

/// Runs `steps` on a window with the panel of `fake`, each repeated until it is true.
fn with_panel(fake: &Arc<Fake>, built_in: bool, mut steps: Vec<Step>) {
    let (fake, done) = (fake.clone(), Rc::new(RefCell::new(0)));
    let (count, reached) = (steps.len(), done.clone());
    gpui_platform::headless().run(move |cx| {
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| {
                let mut view = plain_view(Path::new("demo"), "x", cx);
                let services = Arc::get_mut(&mut view.services).unwrap();
                services.external.panels = vec![PanelInfo {
                    id: "demo".into(),
                    name: "Demo".into(),
                    icon: vec![vec![(1, 1), (9, 9)]],
                    creates: vec![Creation {
                        id: "class".into(),
                        label: "New class".into(),
                        spanish: None,
                        beside: vec![".csproj".into()],
                    }],
                    header: false,
                    built_in,
                }];
                let program = fake.clone();
                services.external.panel =
                    Arc::new(move |_, _, _| Some(Box::new(Handle(program.clone()))));
                services.activation = Some(crate::ui::Activations {
                    load: Arc::new(|_| Default::default()),
                    set: Arc::new(|_, _, _| Ok(())),
                });
                view.ext.activation = Activation::default();
                view.ext.activation.set("demo", Scope::Global);
                view
            })
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            for step in &mut steps {
                for turn in 0.. {
                    let ready = cx.update(|cx| {
                        let ready = window.update(cx, |v, w, cx| step(v, w, cx)).unwrap();
                        // Drawn after each step: a block that cannot be laid out fails here.
                        gpui::AnyWindowHandle::from(window)
                            .update(cx, |_, w, cx| {
                                w.refresh();
                                w.draw(cx).clear(cx);
                            })
                            .unwrap();
                        ready
                    });
                    if ready {
                        break;
                    }
                    assert!(turn < 200, "step {} never happened", reached.borrow());
                    cx.background_executor()
                        .timer(Duration::from_millis(10))
                        .await;
                }
                *reached.borrow_mut() += 1;
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(*done.borrow(), count);
}

fn once(then: impl Fn(&mut ReviewView, &mut Window, &mut Context<ReviewView>) + 'static) -> Step {
    Box::new(move |v, w, cx| {
        then(v, w, cx);
        true
    })
}

fn written(v: &ReviewView, id: &str) -> Entity<Editor> {
    let fields = &v.surface().unwrap().fields;
    let field = fields.iter().find(|((_, name), _)| name == id).unwrap().1;
    match field {
        Field::Text(_, editor) => editor.clone(),
        _ => panic!("{id} is no text"),
    }
}

fn shows(v: &ReviewView, place: Place) -> bool {
    v.surface().is_some_and(|s| s.shown(place).is_some())
}

fn open(v: &mut ReviewView, w: &mut Window, cx: &mut Context<ReviewView>) {
    v.toggle_panel(Panel::Extension(0), w, cx);
}

#[test]
fn viewer_opens_only_matching_files_and_stops_on_close() {
    let fake = Arc::new(Fake::default());
    let (start, drawing, end) = (fake.clone(), fake.clone(), fake.clone());
    with_panel(
        &fake,
        false,
        vec![
            once(move |v, _, cx| {
                let external = &mut Arc::get_mut(&mut v.services).unwrap().external;
                external.panels.clear();
                external.viewers.push(ViewerInfo {
                    id: "demo".into(),
                    name: "Models".into(),
                    suffixes: vec![".glb".into()],
                });
                let program = start.clone();
                external.panel = Arc::new(move |_, _, file| {
                    assert_eq!(file, Some(Path::new("models/car.glb")));
                    Some(Box::new(Handle(program.clone())))
                });
                assert!(!v.open_viewer(Path::new("note.md"), cx));
                assert!(!v.open_viewer(Path::new("../car.glb"), cx));
                v.ext.activation.set("demo", Scope::Off);
                assert!(!v.open_viewer(Path::new("models/car.glb"), cx));
                v.ext.activation.set("demo", Scope::Project);
                v.browse("models/car.glb".into(), None, cx);
                assert!(v.draft_hidden());
            }),
            Box::new(|v, _, _| v.viewer_waiting("demo")),
            once(move |v, _, cx| {
                assert!(drawing.woken.lock().unwrap().is_none());
                Arc::get_mut(&mut v.services).unwrap().external.allowed =
                    Arc::new(|_| ["demo".to_owned()].into());
                v.surface_permitted("demo", cx);
                drawing.say(Update::Frame {
                    width: 1,
                    height: 1,
                    bgra: vec![1, 2, 3, 255],
                });
            }),
            Box::new(|v, _, _| {
                v.surfaces
                    .viewer
                    .as_ref()
                    .is_some_and(|view| view.image.is_some())
            }),
            once(|v, _, cx| {
                v.gesture(Action::Reset, cx);
                v.close_surface(cx);
                assert!(!v.surface_shown());
            }),
            Box::new(move |_, _, _| {
                assert_eq!(end.heard.lock().unwrap()[0].action, Action::Reset);
                *end.stopped.lock().unwrap() == 1
            }),
        ],
    );
}

#[test]
fn a_panel_starts_when_opened_and_hears_what_its_fields_hold() {
    let fake = Arc::new(Fake::default());
    let (saying, hearing, renaming) = (fake.clone(), fake.clone(), fake.clone());
    with_panel(
        &fake,
        true,
        vec![
            once(|v, _, _| {
                assert_eq!(v.surface_rail().len(), 1);
                assert!(v.surfaces.open.is_empty());
            }),
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(|v, _, cx| {
                written(v, "host").update(cx, |e, cx| e.type_text("b", cx));
                let password = written(v, "password");
                password.update(cx, |e, cx| {
                    e.type_text("ñ1", cx);
                    e.select_all(cx);
                    cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
                    e.copy(cx);
                    e.cut(cx);
                    assert_eq!((e.text(), e.painted()), ("ñ1", "***"));
                });
                let kept = cx.read_from_clipboard().and_then(|c| c.text());
                assert_ne!(kept.as_deref(), Some("ñ1"));
                v.surface_act(side(), "go", Action::Press, cx);
            }),
            once(move |_, _, _| {
                let heard = hearing.heard.lock().unwrap();
                let event = heard.last().unwrap();
                assert_eq!((event.revision, event.id.as_str()), (4, "go"));
                let text = |t: &str| Value::Text(t.into());
                let fields = [
                    ("host", text("ba")),
                    ("kind", text("x")),
                    ("password", text("ñ1")),
                    ("save", Value::On(false)),
                ];
                assert_eq!(event.fields, fields.map(|(k, v)| (k.into(), v)).into());
                drop(heard);
                // The same value again keeps what was written; another one replaces it.
                hearing.say(Update::Show(Place::Side, Some(form("a"))));
            }),
            Box::new(|v, _, cx| written(v, "host").read(cx).text() == "ba"),
            once(move |_, _, _| saying.say(Update::Show(Place::Side, Some(form("c"))))),
            Box::new(|v, _, cx| written(v, "host").read(cx).text() == "c"),
            // A field that takes the place of another keeps the keyboard.
            once(move |v, w, cx| {
                let host = written(v, "host");
                w.focus(&host.focus_handle(cx), cx);
                let mut view = form("c");
                view.blocks[0] = input("host-2", "", false, 1);
                renaming.say(Update::Show(Place::Side, Some(view)));
            }),
            Box::new(|v, w, cx| v.surface_field(w, cx) == Some((side(), "host-2".into()))),
        ],
    );
}

#[test]
fn the_main_place_covers_the_code_until_it_is_left() {
    let fake = Arc::new(Fake::default());
    let (saying, again, hearing) = (fake.clone(), fake.clone(), fake.clone());
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(move |v, _, cx| {
                v.surface_act(side(), "tree", Action::Item("3".into()), cx);
                saying.say(Update::Show(Place::Main, Some(grid())));
            }),
            Box::new(|v, _, _| v.surface_shown()),
            // The query that arrived has the keyboard: a space is text, not a shortcut.
            Box::new(|v, w, cx| v.surface_captures(w, cx)),
            once(|v, w, cx| {
                let mut key = |name: &'static str| {
                    let event = KeystrokeEvent {
                        keystroke: gpui::Keystroke::parse(name).unwrap(),
                        action: None,
                        context_stack: Vec::new(),
                        input_preference: gpui::InputPreference::CharacterInput,
                    };
                    v.surface_key(&event, w, cx)
                };
                assert_eq!([key("space"), key("enter")], [Some(false); 2]);
                assert_eq!(key("ctrl-enter"), Some(true));
            }),
            once(|v, _, cx| {
                assert!(v.draft_hidden());
                v.show_view(crate::ui::View::Both, cx);
                assert!(!v.surface_shown() && shows(v, Place::Main));
            }),
            once(move |v, _, cx| {
                v.surface_act(side(), "tree", Action::Item("4".into()), cx);
                again.say(Update::Show(Place::Main, Some(grid())));
            }),
            Box::new(|v, _, _| v.surface_shown()),
            once(move |v, _, cx| {
                v.close_surface(cx);
                assert!(!v.surface_shown());
                let heard = hearing.heard.lock().unwrap();
                assert_eq!(heard.last().unwrap().action, Action::Close);
            }),
        ],
    );
}

#[test]
fn switching_the_extension_off_stops_it_and_takes_its_button_away() {
    let fake = Arc::new(Fake::default());
    let stopped = fake.clone();
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(|v, _, cx| {
                v.set_activation(vec!["demo".into()], Scope::Off, cx);
                assert!(v.surface_rail().is_empty() && v.nav.shows(Panel::Files));
                assert!(v.surfaces.open.is_empty());
            }),
            Box::new(move |_, _, _| *stopped.stopped.lock().unwrap() == 1),
        ],
    );
}

#[test]
fn an_installed_panel_waits_for_its_permission_and_says_why_it_ended() {
    let fake = Arc::new(Fake::default());
    let (quiet, ending) = (fake.clone(), fake.clone());
    with_panel(
        &fake,
        false,
        vec![
            once(open),
            Box::new(|v, _, _| matches!(v.surface().unwrap().state, State::Denied)),
            once(move |v, _, cx| {
                assert!(quiet.woken.lock().unwrap().is_none());
                let services = Arc::get_mut(&mut v.services).unwrap();
                services.external.allowed = Arc::new(|_| ["demo".to_owned()].into());
                v.surface_permitted("demo", cx);
            }),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(move |_, _, _| {
                *ending.problem.lock().unwrap() = Some("it exited".into());
                ending.say(Update::Notice("bye".into()));
            }),
            Box::new(|v, _, _| {
                let state = &v.surface().unwrap().state;
                matches!(state, State::Stopped(why) if why == "it exited")
                    && v.notice.as_deref() == Some("bye")
            }),
        ],
    );
}

fn named(v: &mut ReviewView, name: &str, w: &mut Window, cx: &mut Context<ReviewView>) {
    let input = v.nav.explorer.name_input().clone();
    input.update(cx, |input, cx| {
        input.clear_query(cx);
        input.type_text(name, cx);
    });
    assert!(input.focus_handle(cx).is_focused(w));
    v.commit_naming(cx);
}

#[test]
fn a_file_named_in_the_explorer_is_made_by_the_extension_and_opened() {
    let fake = Arc::new(Fake::default());
    let (refusing, making, last) = (fake.clone(), fake.clone(), fake.clone());
    let asked = |fake: &Fake| fake.heard.lock().unwrap().len();
    with_panel(
        &fake,
        false,
        vec![
            once(|v, w, cx| {
                v.nav.files = Arc::new(vec!["src/A.csproj".into(), "b.txt".into()]);
                let at = point(px(9.), px(9.));
                v.open_explorer_menu(None, at, w, cx);
                assert_eq!(v.menu_creations(), [""; 0]);
                v.open_explorer_menu(Some(("src/A.csproj".into(), false)), at, w, cx);
                assert_eq!(v.menu_creations(), ["class"]);
                // Without permission its panel opens, where it is given.
                v.choose_creation(0, w, cx);
                assert!(v.nav.explorer.naming.is_none() && v.nav.shows(Panel::Extension(0)));
            }),
            Box::new(|v, _, _| matches!(v.surface().unwrap().state, State::Denied)),
            once(|v, w, cx| {
                let services = Arc::make_mut(&mut v.services);
                services.external.allowed = Arc::new(|_| ["demo".to_owned()].into());
                v.ext.allowed.insert("demo".into());
                v.nav.show_files();
                let at = point(px(9.), px(9.));
                v.open_explorer_menu(Some(("src".into(), true)), at, w, cx);
                v.choose_creation(0, w, cx);
            }),
            once(|v, w, cx| {
                // It is still starting: the name waits for it, and one given up is never
                // sent.
                named(v, "Dropped", w, cx);
                v.cancel_naming(cx);
                let at = point(px(9.), px(9.));
                v.open_explorer_menu(Some(("src".into(), true)), at, w, cx);
                v.choose_creation(0, w, cx);
                named(v, "Order", w, cx);
                v.commit_naming(cx);
                assert!(v.nav.shows(Panel::Files) && !v.surface_shown());
            }),
            Box::new(move |_, _, _| asked(&refusing) == 1),
            once(move |_, _, _| {
                let heard = making.heard.lock().unwrap().remove(0);
                let (folder, name) = ("src".into(), "Order".into());
                assert_eq!(heard.id, "class");
                assert_eq!(heard.action, Action::Create { folder, name });
                making.say(Update::Created(heard.revision, Err("taken".into())));
            }),
            Box::new(|v, _, _| {
                let naming = v.nav.explorer.naming.as_ref().unwrap();
                naming.error.as_deref() == Some("taken")
            }),
            once(move |v, w, cx| {
                // Given up after it was sent, its answer says nothing about the next one.
                named(v, "Late", w, cx);
                v.cancel_naming(cx);
                let at = point(px(9.), px(9.));
                v.open_explorer_menu(Some(("src".into(), true)), at, w, cx);
                v.choose_creation(0, w, cx);
                named(v, "Other", w, cx);
                let sent = last.heard.lock().unwrap();
                let tickets: Vec<u64> = sent.iter().map(|e| e.revision).collect();
                drop(sent);
                assert!(tickets.len() == 2 && tickets[0] != tickets[1]);
                v.creation_answered(tickets[0], Err("late".into()), cx);
                v.creation_answered(tickets[0], Ok("src/Late.cs".into()), cx);
                let naming = v.nav.explorer.naming.as_ref().unwrap();
                assert!(naming.error.is_none() && v.editor.is_none());
                last.say(Update::Created(tickets[1], Ok("src/Other.cs".into())));
            }),
            Box::new(|v, _, _| {
                let opened = v.editor.as_ref().map(|d| d.path.ends_with("src/Other.cs"));
                // The files were listed again: those of this fake project are none.
                let listed = v.nav.files.is_empty();
                v.nav.explorer.naming.is_none() && opened == Some(true) && listed
            }),
        ],
    );
}

fn at(place: Place) -> Spot {
    Spot { panel: 0, place }
}

fn strip(text: &str) -> View {
    View {
        title: "Output".into(),
        revision: 2,
        actions: vec![Button {
            id: "errors".into(),
            label: "Error List".into(),
            enabled: true,
            icon: Some(Glyph::Check),
            on: true,
            ..Button::default()
        }],
        blocks: vec![Block::Text {
            text: text.into(),
            tone: Tone::Normal,
            code: true,
        }],
    }
}

fn header() -> View {
    View {
        revision: 3,
        blocks: vec![
            Block::Menu {
                id: "build".into(),
                label: "Build".into(),
                menu: menu(),
            },
            Block::Select {
                id: "configuration".into(),
                label: String::new(),
                options: vec![("Debug".into(), "Debug".into())],
                value: "Debug".into(),
            },
            Block::Button(Button {
                id: "start".into(),
                label: "Shop.Api".into(),
                enabled: true,
                icon: Some(Glyph::Play),
                ..Button::default()
            }),
        ],
        ..View::default()
    }
}

#[test]
fn a_right_click_opens_the_menu_of_an_item_and_a_question_is_answered_first() {
    let fake = Arc::new(Fake::default());
    let hearing = fake.clone();
    let heard = move || hearing.heard.lock().unwrap().clone();
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(move |v, w, cx| {
                let place = point(px(9.), px(90.));
                let mut opens = |v: &mut ReviewView, item: &str| {
                    let item = Some(item.to_owned());
                    v.open_added_menu(side(), "tree".into(), item, place, w, cx);
                };
                opens(v, "gone");
                assert!(!v.added_menu_open());
                opens(v, "4");
                assert!(v.menus_open() && v.added_title_open().is_none());
                // Another place of the bar closes it, and so does Escape.
                v.close_added_menu();
                opens(v, "4");
                v.choose_added(1, cx);
                assert!(v.added_menu_open() && heard().is_empty());
                v.choose_added(2, cx);
                assert!(v.added_menu_open() && heard().is_empty());
                v.choose_added(2, cx);
                assert!(!v.added_menu_open());
                let event = heard().pop().unwrap();
                assert_eq!((event.id.as_str(), event.revision), ("tree", 4));
                let entry = "drop".into();
                let item = Some("4".into());
                assert_eq!(event.action, Action::Menu { item, entry });
            }),
            once(|v, w, cx| {
                let place = point(px(9.), px(90.));
                v.open_added_menu(side(), "tree".into(), Some("5".into()), place, w, cx);
            }),
            once(|v, w, cx| {
                for key in ["down", "down", "right", "x"] {
                    v.added_menu_key(key, false, w, cx);
                }
                assert!(v.added_menu_open());
                v.added_menu_key("escape", false, w, cx);
                assert!(!v.menus_open());
            }),
        ],
    );
}

#[test]
fn what_is_under_the_code_leaves_it_in_view_and_shares_its_room_with_a_terminal() {
    let fake = Arc::new(Fake::default());
    let (first, again, asked, gone) = (fake.clone(), fake.clone(), fake.clone(), fake.clone());
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(move |_, _, _| first.say(Update::Show(Place::Bottom, Some(strip("a"))))),
            Box::new(|v, _, _| v.spot_below() == Some(at(Place::Bottom))),
            once(move |v, _, _| {
                assert!(!v.surface_shown() && !v.code_covered());
                v.nav.show_files();
                assert!(v.spot_below().is_some());
                // More of the same does not take the room from a terminal.
                v.terminals.docked = true;
                assert!(v.spot_below().is_none());
                again.say(Update::Show(Place::Bottom, Some(strip("a\nb"))));
            }),
            Box::new(|v, _, _| {
                let shown = v.surface_of(0).unwrap().bottom.as_ref().unwrap();
                shown.view == strip("a\nb") && v.terminals.docked
            }),
            once(move |v, _, cx| {
                v.surface_act(side(), "go", Action::Press, cx);
                asked.say(Update::Show(Place::Bottom, Some(strip("c"))));
            }),
            Box::new(|v, _, _| v.spot_below().is_some() && !v.terminals.docked),
            once(move |v, _, cx| {
                v.close_below(cx);
                let heard = gone.heard.lock().unwrap();
                let last = heard.last().unwrap();
                assert_eq!((last.place, &last.action), (Place::Bottom, &Action::Close));
                assert!(v.spot_below().is_none());
            }),
        ],
    );
}

#[test]
fn a_strip_nobody_asked_for_waits_behind_the_terminal() {
    let fake = Arc::new(Fake::default());
    let (first, later) = (fake.clone(), fake.clone());
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(move |v, _, _| {
                v.terminals.docked = true;
                first.say(Update::Show(Place::Bottom, Some(strip("a"))));
            }),
            Box::new(|v, _, _| shows(v, Place::Bottom)),
            once(move |v, w, cx| {
                assert!(v.terminals.docked && v.spot_below().is_none());
                // It is there once the terminal leaves.
                v.terminals.docked = false;
                assert_eq!(v.spot_below(), Some(at(Place::Bottom)));
                // The terminal is asked for after what was done in the panel.
                v.surface_act(side(), "go", Action::Press, cx);
                v.open_dock(w, cx);
                later.say(Update::Show(Place::Bottom, Some(strip("b"))));
            }),
            Box::new(|v, _, _| {
                let shown = v.surface_of(0).unwrap().bottom.as_ref().unwrap();
                shown.view == strip("b")
            }),
            once(|v, _, _| assert!(v.terminals.docked)),
        ],
    );
}

#[test]
fn closing_the_strip_leaves_what_was_asked_over_the_code() {
    let fake = Arc::new(Fake::default());
    let (first, answer) = (fake.clone(), fake.clone());
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(move |_, _, _| first.say(Update::Show(Place::Bottom, Some(strip("a"))))),
            Box::new(|v, _, _| v.spot_below().is_some()),
            once(move |v, _, cx| {
                v.surfaces.front = false;
                v.surface_act(side(), "go", Action::Press, cx);
                v.close_below(cx);
                answer.say(Update::Show(Place::Main, Some(strip("answer"))));
            }),
            Box::new(|v, _, _| shows(v, Place::Main)),
            once(|v, _, _| assert!(v.surface_shown())),
        ],
    );
}

#[test]
fn a_menu_whose_item_left_does_not_come_back_with_it() {
    let fake = Arc::new(Fake::default());
    let (gone, back) = (fake.clone(), fake.clone());
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(move |v, w, cx| {
                let place = point(px(9.), px(90.));
                v.open_added_menu(side(), "tree".into(), Some("4".into()), place, w, cx);
                assert!(v.added_menu_open());
                gone.say(Update::Show(Place::Side, Some(strip("loading"))));
            }),
            Box::new(|v, _, _| !v.added_menu_open()),
            once(move |_, _, _| back.say(Update::Show(Place::Side, Some(form("a"))))),
            Box::new(|v, _, _| {
                let shown = v.surface_of(0).unwrap().side.as_ref().unwrap();
                shown.items.contains_key("tree")
            }),
            once(|v, _, _| assert!(!v.added_menu_open())),
        ],
    );
}

#[test]
fn long_output_is_drawn_from_its_end() {
    let text = (0..5_000).map(|n| format!("{n}\n")).collect::<String>();
    let (hidden, seen) = tail(&text);
    assert_eq!((hidden, seen.len()), (5_000 - OUTPUT_LINES, OUTPUT_LINES));
    assert_eq!(seen.last(), Some(&"4999"));
    assert_eq!(tail("a\n\nb"), (0, vec!["a", "", "b"]));
}

#[test]
fn a_panel_with_a_header_starts_with_the_project_and_adds_to_the_bar() {
    use crate::ui::menubar::{Menu as Own, Title};
    let fake = Arc::new(Fake::default());
    let (saying, hearing, opening, ending) =
        (fake.clone(), fake.clone(), fake.clone(), fake.clone());
    with_panel(
        &fake,
        false,
        vec![
            once(|v, _, cx| {
                let services = Arc::get_mut(&mut v.services).unwrap();
                services.external.panels[0].header = true;
                services.external.allowed = Arc::new(|_| ["demo".to_owned()].into());
                v.start_headers(cx);
                // Nothing runs before it is allowed to.
                assert!(v.surfaces.open.is_empty() && v.starts_with_project("demo"));
                v.ext.allowed.insert("demo".into());
                v.start_headers(cx);
                v.nav.show_files();
            }),
            Box::new(|v, _, _| {
                let state = v.surface_of(0).map(|s| &s.state);
                matches!(state, Some(State::Running(_)))
            }),
            once(move |_, _, _| saying.say(Update::Show(Place::Header, Some(header())))),
            Box::new(|v, _, cx| {
                v.added_menus() == [(at(Place::Header), "build".into(), "Build".into())]
                    && v.header_tools(cx).len() == 1
            }),
            once(move |v, w, cx| {
                // It goes before Help, with the mouse and with the keyboard.
                v.step_title(&Title::Own(Own::Help), -1, w, cx);
                assert_eq!(v.added_title_open(), Some((at(Place::Header), "build")));
                v.added_menu_key("right", false, w, cx);
                assert!(v.added_title_open().is_none() && v.menus_open());
                v.step_title(&Title::Own(Own::Terminal), 1, w, cx);
                v.added_menu_key("down", false, w, cx);
                v.added_menu_key("enter", false, w, cx);
                assert!(!v.menus_open());
                let event = hearing.heard.lock().unwrap().pop().unwrap();
                assert_eq!((event.place, event.revision), (Place::Header, 3));
                let entry = "rows".into();
                assert_eq!(event.action, Action::Menu { item: None, entry });
                // What it asked for over the code brings its panel along.
                assert!(v.nav.shows(Panel::Files));
                hearing.say(Update::Show(Place::Main, Some(grid())));
            }),
            Box::new(|v, _, _| v.surface_shown() && v.nav.shows(Panel::Extension(0))),
            once(move |v, _, cx| {
                v.surface_act(side(), "tree", Action::Item("1".into()), cx);
                opening.say(Update::Open("src/Other.cs".into(), Some((1, 2))));
                opening.say(Update::Show(Place::Side, Some(form("a"))));
            }),
            Box::new(|v, _, _| {
                let opened = v.editor.as_ref().map(|d| d.path.ends_with("src/Other.cs"));
                opened == Some(true) && !v.surface_shown()
            }),
            once(move |_, _, _| {
                *ending.problem.lock().unwrap() = Some("it exited".into());
                ending.say(Update::Notice("bye".into()));
            }),
            Box::new(|v, _, _| v.added_menus().is_empty()),
        ],
    );
}

/// Extensions read again as `next` leaves what the window has now.
fn reloading(
    v: &mut ReviewView,
    stamp: &[(&str, u64)],
    next: impl Fn(&mut crate::ui::External) + Send + Sync + 'static,
) {
    let external = v.services.external.clone();
    let stamp: crate::ui::reloading::Stamp = stamp
        .iter()
        .map(|(id, number)| (Path::new("installed").join(id), *number))
        .collect();
    let look = stamp.clone();
    let services = Arc::get_mut(&mut v.services).unwrap();
    services.extensions = Some(crate::ui::ExtensionSource {
        seen: Default::default(),
        off: Default::default(),
        stamp: Arc::new(move || look.clone()),
        load: Arc::new(move |activation| {
            let mut external = external.clone();
            next(&mut external);
            let packs = external.appearances.iter().map(|p| p.folder.clone());
            crate::ui::LoadedExtensions {
                stamp: stamp.clone(),
                off: packs.filter(|f| !activation.active(&data_id(f))).collect(),
                external,
                execution: None,
                palettes: Vec::new(),
                icons: Default::default(),
                grammars: None,
            }
        }),
    });
}

fn demo_in(v: &ReviewView) -> Option<usize> {
    let panels = &v.services.external.panels;
    panels.iter().position(|p| p.id == "demo")
}

#[test]
fn an_extension_installed_meanwhile_leaves_the_open_panel_running() {
    let fake = Arc::new(Fake::default());
    let kept = fake.clone();
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(|v, _, cx| {
                v.ext.seen = [("installed/demo".into(), 1)].into();
                reloading(v, &[("demo", 1), ("another", 1)], |external| {
                    let mut first = external.panels[0].clone();
                    first.id = "another".into();
                    external.panels.insert(0, first);
                });
                v.reload_extensions(cx);
            }),
            Box::new(|v, _, _| demo_in(v) == Some(1)),
            once(move |v, _, _| {
                assert_eq!(v.surface_id(), Some("demo"));
                assert!(shows(v, Place::Side) && !v.ext.reloading);
                assert_eq!(*kept.stopped.lock().unwrap(), 0);
            }),
        ],
    );
}

#[test]
fn a_program_that_changed_stops_and_asks_again_and_one_removed_leaves_the_bar() {
    let fake = Arc::new(Fake::default());
    let (again, first, last) = (fake.clone(), fake.clone(), fake.clone());
    with_panel(
        &fake,
        false,
        vec![
            once(|v, w, cx| {
                let services = Arc::get_mut(&mut v.services).unwrap();
                services.external.allowed = Arc::new(|_| ["demo".to_owned()].into());
                open(v, w, cx);
            }),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(|v, _, cx| {
                v.ext.seen = [("installed/demo".into(), 1)].into();
                // Updated and still allowed: the new one takes its place.
                reloading(v, &[("demo", 2)], |_| {});
                v.reload_extensions(cx);
            }),
            Box::new(move |v, _, _| *again.stopped.lock().unwrap() == 1 && shows(v, Place::Side)),
            once(|v, _, cx| {
                v.ext.confirming = Some("demo".into());
                // A permission for exact files does not cover others.
                reloading(v, &[("demo", 3)], |external| {
                    external.allowed = Arc::new(|_| Default::default());
                });
                v.reload_extensions(cx);
            }),
            Box::new(|v, _, _| {
                let denied = v.surface().map(|s| matches!(s.state, State::Denied));
                denied == Some(true)
            }),
            Box::new(move |_, _, _| *first.stopped.lock().unwrap() == 2),
            once(|v, _, cx| {
                assert_eq!(v.ext.confirming, None);
                reloading(v, &[], |external| external.panels.clear());
                v.reload_extensions(cx);
            }),
            Box::new(|v, _, _| demo_in(v).is_none()),
            once(move |v, _, _| {
                assert!(v.nav.shows(Panel::Files) && v.surfaces.open.is_empty());
                assert_eq!(*last.stopped.lock().unwrap(), 2);
            }),
        ],
    );
}

#[test]
fn a_change_on_disk_is_noticed_and_a_data_extension_moves_between_the_lists() {
    with_panel(
        &Arc::default(),
        true,
        vec![
            once(|v, _, cx| {
                reloading(v, &[("icons", 1)], |external| {
                    external.appearances = vec![crate::ui::AppearanceInfo {
                        folder: "icons".into(),
                        palettes: false,
                        icons: true,
                        coloring: false,
                        actions: Vec::new(),
                    }];
                });
                v.watch_extensions(cx);
            }),
            once(|v, _, _| assert!(v.services.external.appearances.is_empty())),
            Box::new(|v, _, _| !v.services.external.appearances.is_empty()),
            once(|v, _, cx| {
                let listed = v.listed_extensions("");
                let entry = listed.iter().find(|e| e.id == "icons").unwrap();
                assert_eq!(v.bucket(entry), Scope::Global);
                let ids = v.scoped_ids(entry).expect("it can be dragged");
                v.place(ids, Scope::Project, cx);
                assert_eq!(v.bucket(entry), Scope::Project);
                assert!(v.ext.off.is_empty() && !v.ext.reloading);
                let ids = v.scoped_ids(entry).unwrap();
                v.place(ids, Scope::Off, cx);
                assert_eq!(v.bucket(entry), Scope::Off);
                assert!(v.ext.reloading);
            }),
            Box::new(|v, _, _| v.ext.off.contains("icons") && !v.ext.reloading),
        ],
    );
}

#[test]
fn a_replaced_extension_needs_two_new_presses_even_while_its_folder_changes() {
    let grants = Arc::new(Mutex::new(Vec::new()));
    let recorded = grants.clone();
    let finished = grants.clone();
    with_panel(
        &Arc::default(),
        false,
        vec![
            once(move |v, _, cx| {
                v.ext.seen = [("installed/demo".into(), 1)].into();
                v.ext.restless.insert("installed/demo".into());
                v.set_permission("demo", true, cx);
                assert_eq!(v.ext.confirming.as_deref(), Some("demo"));
                // The other folder settled, so both programs are read again.
                let recorded = recorded.clone();
                reloading(v, &[("demo", 2), ("other", 1)], move |external| {
                    external.panels[0].name = "Replacement".into();
                    let recorded = recorded.clone();
                    external.allow = Arc::new(move |_, id, allow| {
                        recorded.lock().unwrap().push((id.to_owned(), allow));
                        Ok(())
                    });
                });
                v.reload_extensions(cx);
            }),
            Box::new(|v, _, _| !v.ext.reloading),
            once(move |v, _, cx| {
                assert_eq!(v.services.external.panels[0].name, "Replacement");
                v.set_permission("demo", true, cx);
                assert_eq!(v.ext.confirming.as_deref(), Some("demo"));
                assert!(grants.lock().unwrap().is_empty());
                v.set_permission("demo", true, cx);
            }),
            Box::new(move |_, _, _| *finished.lock().unwrap() == [("demo".to_owned(), true)]),
        ],
    );
}

#[test]
fn switching_projects_keeps_the_extension_snapshot_until_removal_is_seen() {
    with_panel(
        &Arc::default(),
        false,
        vec![
            once(|v, _, cx| {
                reloading(v, &[], |external| external.panels.clear());
                let services = Arc::get_mut(&mut v.services).unwrap();
                services.extensions.as_mut().unwrap().seen = [("installed/demo".into(), 1)].into();
                v.watch_extensions(cx);
                v.enter_workspace(Some("next".into()), Vec::new(), cx);
                assert!(demo_in(v).is_some() && v.services.external.appearances.is_empty());
                assert!(v.ext.seen.contains_key(Path::new("installed/demo")));
            }),
            Box::new(|v, _, _| demo_in(v).is_none()),
        ],
    );
}

#[test]
fn a_program_that_writes_in_its_folder_holds_back_only_itself() {
    let fake = Arc::new(Fake::default());
    let (meanwhile, last) = (fake.clone(), fake.clone());
    let writing = Arc::new(Mutex::new(10));
    let quiet = writing.clone();
    with_panel(
        &fake,
        true,
        vec![
            once(open),
            Box::new(|v, _, _| shows(v, Place::Side)),
            once(move |v, _, cx| {
                let demo = || Path::new("installed/demo").to_path_buf();
                reloading(v, &[("icons", 1), ("demo", 2)], |external| {
                    external.appearances = vec![crate::ui::AppearanceInfo {
                        folder: "icons".into(),
                        palettes: false,
                        icons: true,
                        coloring: false,
                        actions: Vec::new(),
                    }];
                });
                let services = Arc::get_mut(&mut v.services).unwrap();
                let source = services.extensions.as_mut().unwrap();
                source.seen = [(demo(), 1)].into();
                let number = writing.clone();
                // Another number in each look, until it is set to 0.
                source.stamp = Arc::new(move || {
                    let mut number = number.lock().unwrap();
                    if *number > 0 {
                        *number += 1;
                    }
                    let now = if *number > 0 { *number } else { 2 };
                    [("installed/icons".into(), 1), (demo(), now)].into()
                });
                v.watch_extensions(cx);
            }),
            Box::new(|v, _, _| !v.services.external.appearances.is_empty()),
            once(move |v, _, _| {
                assert!(shows(v, Place::Side));
                assert_eq!(*meanwhile.stopped.lock().unwrap(), 0);
                *quiet.lock().unwrap() = 0;
            }),
            Box::new(move |_, _, _| *last.stopped.lock().unwrap() == 1),
        ],
    );
}

#[test]
fn only_the_grammars_asked_for_last_are_used_and_they_are_read_once() {
    let used: Arc<Mutex<Vec<bool>>> = Arc::default();
    let loads: Arc<Mutex<usize>> = Arc::default();
    let (all, times) = (used.clone(), loads.clone());
    with_panel(
        &Arc::default(),
        true,
        vec![
            once(move |v, _, cx| {
                reloading(v, &[("icons", 1)], |external| {
                    external.appearances = vec![crate::ui::AppearanceInfo {
                        folder: "icons".into(),
                        palettes: false,
                        icons: true,
                        coloring: false,
                        actions: Vec::new(),
                    }];
                });
                let services = Arc::get_mut(&mut v.services).unwrap();
                // Without a list to store in, what is off is still what was read.
                services.activation = None;
                let source = services.extensions.as_mut().unwrap();
                let (read, used, loads) = (source.load.clone(), used.clone(), loads.clone());
                let (release, held) = std::sync::mpsc::channel();
                let held = Mutex::new(held);
                source.load = Arc::new(move |activation| {
                    let on = activation.active(&data_id("icons"));
                    // The first one asked for ends last.
                    if on {
                        held.lock()
                            .unwrap()
                            .recv_timeout(Duration::from_secs(10))
                            .expect("the second load ended");
                    }
                    *loads.lock().unwrap() += 1;
                    let used = used.clone();
                    let loaded = crate::ui::LoadedExtensions {
                        grammars: Some(Arc::new(move || used.lock().unwrap().push(on))),
                        ..read(activation)
                    };
                    if !on {
                        release.send(()).unwrap();
                    }
                    loaded
                });
                v.reload_extensions(cx);
                v.ext.activation.set(&data_id("icons"), Scope::Off);
                v.reload_extensions(cx);
            }),
            // Both ran, and the newest one was taken.
            Box::new(move |v, _, _| *times.lock().unwrap() >= 2 && !v.ext.reloading),
            once(|_, _, _| std::thread::sleep(Duration::from_millis(100))),
            once(move |v, _, _| {
                assert!(!v.ext.reloading, "it is read again and again");
                assert_eq!(*all.lock().unwrap(), [false]);
            }),
        ],
    );
}

#[test]
fn an_extension_read_half_written_is_read_again_once_it_is_gone() {
    // It is being copied while another one is taken up, and then it is deleted.
    let there = Arc::new(Mutex::new(true));
    let (seen, gone, listed) = (there.clone(), there.clone(), there);
    with_panel(
        &Arc::default(),
        true,
        vec![
            once(move |v, _, cx| {
                let pack = |folder: &str| crate::ui::AppearanceInfo {
                    folder: folder.into(),
                    palettes: false,
                    icons: true,
                    coloring: false,
                    actions: Vec::new(),
                };
                let listed = listed.clone();
                reloading(v, &[("icons", 1), ("half", 5)], move |external| {
                    external.appearances = vec![pack("icons")];
                    if *listed.lock().unwrap() {
                        external.appearances.push(pack("half"));
                    }
                });
                let services = Arc::get_mut(&mut v.services).unwrap();
                let source = services.extensions.as_mut().unwrap();
                let (seen, number) = (seen.clone(), Mutex::new(10));
                source.stamp = Arc::new(move || {
                    let mut now: crate::ui::reloading::Stamp =
                        [("installed/icons".into(), 1)].into();
                    if *seen.lock().unwrap() {
                        let mut number = number.lock().unwrap();
                        *number += 1;
                        now.insert("installed/half".into(), *number);
                    }
                    now
                });
                v.watch_extensions(cx);
            }),
            Box::new(|v, _, _| v.services.external.appearances.len() == 2),
            once(move |_, _, _| *gone.lock().unwrap() = false),
            Box::new(|v, _, _| v.services.external.appearances.len() == 1),
        ],
    );
}
