//! Installed panels: their manifest, their permission and what they exchange with the window.
#![cfg(unix)]

mod support;

use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use pr00fview_core::{
    domain::surface::{
        Action, Block, Creation, Entry, Event, Glyph, Layout, Place, Tone, Update, Value,
    },
    ports::surface::PanelSession,
};
use support::{PROBED, runnable};
use verify_core::external::{self, ServerProcesses};

const MANIFEST: &str = r#"{"manifest":1,"protocol":1,"id":"demo","name":"Demo",
    "category":"panel","icon":[[[2,2],[14,14]]],"command":["run.sh"]}"#;

fn folder(manifest: &str, script: &str) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("pr00fview-extension.json"), manifest).unwrap();
    let program = folder.path().join("run.sh");
    fs::write(&program, format!("#!/bin/sh\n{PROBED}\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    folder
}

fn installed(source: &Path, to: &Path) -> external::Installed {
    external::install(source, to).unwrap();
    let found = external::installed(to).0.remove(0);
    runnable(&found.folder.join("run.sh"));
    found
}

fn started(script: &str) -> (tempfile::TempDir, Box<dyn PanelSession>, Receiver<()>) {
    let source = folder(MANIFEST, script);
    let home = tempfile::tempdir().unwrap();
    let found = installed(source.path(), &home.path().join("extensions"));
    let grant = external::digest(&found).unwrap();
    let processes = ServerProcesses::default();
    let program = external::bind_panel(&found, home.path(), Some(&grant), &processes).unwrap();
    let (wake, woken) = channel();
    let session = program
        .start(
            "es",
            Box::new(move || {
                wake.send(()).ok();
            }),
        )
        .unwrap();
    (home, session, woken)
}

fn updates(session: &dyn PanelSession, woken: &Receiver<()>, count: usize) -> Vec<Update> {
    let end = Instant::now() + Duration::from_secs(10);
    let mut out = Vec::new();
    while out.len() < count {
        assert!(Instant::now() < end, "{out:?} {:?}", session.problem());
        woken.recv_timeout(Duration::from_millis(100)).ok();
        out.extend(session.poll());
    }
    out
}

fn problem(script: &str) -> String {
    let (_home, session, woken) = started(script);
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(problem) = session.problem() {
            return problem;
        }
        assert!(Instant::now() < end);
        woken.recv_timeout(Duration::from_millis(100)).ok();
    }
}

#[test]
fn a_panel_is_read_from_its_manifest_and_starts_only_with_permission() {
    let source = folder(MANIFEST, "touch ran");
    let home = tempfile::tempdir().unwrap();
    let found = installed(source.path(), &home.path().join("extensions"));
    assert_eq!(found.panel, Some(vec![vec![(2, 2), (14, 14)]]));
    assert!(!found.is_linter() && found.suffixes().is_empty());
    let processes = ServerProcesses::default();
    for grant in [None, Some("other files")] {
        let program = external::bind_panel(&found, home.path(), grant, &processes).unwrap();
        assert!(program.start("en", Box::new(|| {})).is_err());
    }
    assert!(!home.path().join("ran").exists());
}

#[test]
fn a_panel_without_a_drawing_is_refused() {
    for icon in ["", r#""icon":[[[2,2]]],"#, r#""icon":[[[2,2],[17,1]]],"#] {
        let manifest = MANIFEST.replace(r#""icon":[[[2,2],[14,14]]],"#, icon);
        let source = folder(&manifest, "");
        let to = tempfile::tempdir().unwrap();
        let refused = external::install(source.path(), to.path()).unwrap_err();
        assert!(refused.to_string().contains("icon"), "{refused}");
    }
}

#[test]
fn a_panel_may_offer_files_to_create() {
    let with = |creates: &str| {
        let creates = format!(r#""creates":{creates},"command""#);
        let source = folder(&MANIFEST.replace(r#""command""#, &creates), "");
        let to = tempfile::tempdir().unwrap();
        external::install(source.path(), to.path())?;
        Ok::<_, std::io::Error>(external::installed(to.path()).0.remove(0).creates)
    };
    let creation = |id: &str, spanish: Option<&str>, beside: &[&str]| Creation {
        id: id.into(),
        label: "New".into(),
        spanish: spanish.map(Into::into),
        beside: beside.iter().map(|e| e.to_string()).collect(),
    };
    assert_eq!(
        with(
            r#"[{"id":"a","label":"New","label_es":"Nueva","beside":[".csproj"]},
                {"id":"b","label":"New"}]"#
        )
        .unwrap(),
        [
            creation("a", Some("Nueva"), &[".csproj"]),
            creation("b", None, &[])
        ]
    );
    for wrong in [
        r#"{}"#,
        r#"[{"id":"a"}]"#,
        r#"[{"id":"","label":"New"}]"#,
        r#"[{"id":"a","label":" "}]"#,
        r#"[{"id":"a","label":"New","beside":".cs"}]"#,
        r#"[{"id":"a","label":"New"},{"id":"a","label":"New"}]"#,
    ] {
        let refused = with(wrong).unwrap_err();
        assert!(
            refused.to_string().contains("creates"),
            "{wrong}: {refused}"
        );
    }
}

#[test]
fn a_file_is_asked_for_and_its_place_or_the_reason_comes_back() {
    let (_home, session, woken) = started(
        r#"read -r open; read -r line
all=yes # in any order
for part in '"action":"create"' '"folder":"src/a"' '"id":"class"' '"name":"Order"' '"revision":5'; do
  case "$line" in *"$part"*) ;; *) all=no ;; esac
done
[ $all = yes ] && echo '{"type":"created","revision":5,"path":"src/a/Order.cs"}'
echo '{"type":"notice","text":"between"}'
read -r line; echo '{"type":"created","revision":6,"problem":"taken"}'
read -r line; echo '{"type":"created","revision":7,"path":"../out.cs"}'"#,
    );
    let ask = |revision| {
        let action = Action::Create {
            folder: "src/a".into(),
            name: "Order".into(),
        };
        let event = Event {
            place: Place::Side,
            revision,
            id: "class".into(),
            action,
            fields: BTreeMap::new(),
        };
        session.send(event).unwrap();
    };
    ask(5);
    assert_eq!(
        updates(&*session, &woken, 2)[0],
        Update::Created(5, Ok("src/a/Order.cs".into()))
    );
    ask(6);
    assert_eq!(
        updates(&*session, &woken, 1),
        [Update::Created(6, Err("taken".into()))]
    );
    // A path that leaves the project ends the program, as anything else malformed.
    ask(7);
    let end = Instant::now() + Duration::from_secs(10);
    while session.problem().is_none() && Instant::now() < end {
        woken.recv_timeout(Duration::from_millis(100)).ok();
    }
    assert!(session.problem().unwrap().contains("inside the project"));
    assert!(session.poll().is_empty());
}

#[test]
fn the_answer_to_a_file_asked_for_is_not_lost_among_notices() {
    let (_home, session, _woken) = started(
        r#"read -r open
for n in $(seq 30); do echo '{"type":"notice","text":"busy"}'; done
echo '{"type":"created","revision":5,"path":"src/a/Order.cs"}'
exit 3"#,
    );
    // Nothing is read until it has said everything.
    let end = Instant::now() + Duration::from_secs(10);
    while session.problem().is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    let updates = session.poll();
    assert_eq!(updates.len(), 21);
    assert_eq!(
        updates.last(),
        Some(&Update::Created(5, Ok("src/a/Order.cs".into())))
    );
}

#[test]
fn a_panel_hears_what_happens_and_answers_with_blocks() {
    // It shows back each line it is sent.
    let (home, session, woken) = started(
        r#"while read -r line; do
  text=$(printf %s "$line" | sed 's/\\/\\\\/g; s/"/\\"/g')
  printf '{"type":"render","place":"side","title":"T","revision":7,"blocks":[{"kind":"text","text":"%s"}]}\n' "$text"
done"#,
    );
    let shown = |mut updates: Vec<Update>| {
        let Some(Update::Show(Place::Side, Some(view))) = updates.pop() else {
            panic!("{updates:?}");
        };
        assert_eq!((view.title.as_str(), view.revision), ("T", 7));
        let Block::Text { text, .. } = &view.blocks[0] else {
            panic!("{view:?}");
        };
        serde_json::from_str::<serde_json::Value>(text).unwrap()
    };
    let opened = shown(updates(&*session, &woken, 1));
    assert_eq!(
        opened,
        serde_json::json!({"protocol": 1, "type": "open", "language": "es",
            "workspace": home.path(), "features": ["menu", "open", "bottom", "header"]})
    );
    session
        .send(Event {
            place: Place::Main,
            revision: 3,
            id: "rows".into(),
            action: Action::Cell { row: 4, column: 2 },
            fields: BTreeMap::from([
                ("name".into(), Value::Text("a \"b\"".into())),
                ("on".into(), Value::On(true)),
            ]),
        })
        .unwrap();
    assert_eq!(
        shown(updates(&*session, &woken, 1)),
        serde_json::json!({"type": "event", "place": "main", "revision": 3, "id": "rows",
            "action": "cell", "row": 4, "column": 2, "fields": {"name": "a \"b\"", "on": true}})
    );
    session.stop();
    assert_eq!(session.problem(), None);
}

#[test]
fn a_panel_that_closes_input_wakes_the_ui_even_with_output_open() {
    let (_home, session, woken) = started(
        r#"read -r opened
exec 0<&-
echo '{"type":"render","place":"side","blocks":[]}'
exec sleep 10"#,
    );
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(session.poll().len(), 1);
    session
        .send(Event {
            place: Place::Side,
            revision: 1,
            id: "refresh".into(),
            action: Action::Press,
            fields: BTreeMap::new(),
        })
        .unwrap();
    woken.recv_timeout(Duration::from_secs(2)).unwrap();
    let problem = session.problem().unwrap();
    assert!(problem.contains("could not write"), "{problem}");
}

#[test]
fn a_panel_that_ends_or_sends_something_else_is_reported() {
    assert!(problem("echo 'no server' >&2; exit 3").contains("no server"));
    for (sent, why) in [
        ("hello", "invalid message"),
        (r#"{"type":"render","place":"top","blocks":[]}"#, "place"),
        (
            r#"{"type":"open","path":"/etc/passwd"}"#,
            "inside the project",
        ),
        (
            r#"{"type":"open","path":"src/../../out"}"#,
            "inside the project",
        ),
        (r#"{"type":"open","path":"a.cs","line":0}"#, "line"),
        (
            r#"{"type":"render","place":"header","blocks":[{"kind":"list","id":"l","items":[]}]}"#,
            "header",
        ),
        (
            r#"{"type":"render","place":"side","blocks":[{"kind":"menu","id":"m","label":"M","menu":[]}]}"#,
            "header",
        ),
        (
            r#"{"type":"render","place":"side","blocks":[{"kind":"list","id":"l","menus":{},"items":[{"id":"1","label":"x","menu":"gone"}]}]}"#,
            "unknown menu",
        ),
        (
            r#"{"type":"render","place":"header","blocks":[{"kind":"menu","id":"m","label":"M","menu":[[{"id":"a","label":"A"},{"id":"a","label":"B"}]]}]}"#,
            "repeated",
        ),
        (
            r#"{"type":"render","place":"side","blocks":[{"kind":"frame"}]}"#,
            "unknown block",
        ),
        (
            r#"{"type":"render","place":"side","blocks":[{"kind":"input","id":"a"},{"kind":"input","id":"a"}]}"#,
            "repeated",
        ),
        (
            r#"{"type":"render","place":"side","blocks":[{"kind":"center","blocks":[{"kind":"center","blocks":[]}]}]}"#,
            "center",
        ),
        (
            r#"{"type":"render","place":"side","blocks":[],"actions":[{"id":"a","label":"A","icon":"nope"}]}"#,
            "unknown icon",
        ),
        (
            r#"{"type":"render","place":"side","blocks":[{"kind":"list","id":"l","items":[{"id":"1","label":"x","actions":[{"id":"l","label":"A","icon":"add"}]}]}]}"#,
            "repeated",
        ),
        (
            r#"{"type":"render","place":"main","blocks":[{"kind":"table","id":"t","columns":["a"],"rows":[["1","2"]]}]}"#,
            "cell per column",
        ),
        (
            r#"{"type":"render","place":"side","blocks":[{"kind":"row","layout":"grid","blocks":[]}]}"#,
            "unknown layout",
        ),
    ] {
        let said = problem(&format!("echo '{sent}'; sleep 30"));
        assert!(said.contains(why), "{said}");
    }
}

#[test]
fn a_row_may_have_a_layout_and_what_it_holds_is_still_found() {
    let view = r#"{"type":"render","place":"side","title":"T","revision":1,"blocks":[
        {"kind":"row","layout":"fill","blocks":[{"kind":"button","id":"b","label":"B"}]},
        {"kind":"row","layout":"quiet","blocks":[{"kind":"button","id":"q","label":"Q"}]},
        {"kind":"row","layout":"fields","blocks":[{"kind":"toggle","id":"t","label":"T","on":true}]},
        {"kind":"row","blocks":[{"kind":"heading","text":"H"}]}]}"#;
    let line = view.replace('\n', "");
    let (_home, session, woken) = started(&format!("echo '{line}'; sleep 30"));
    let Some(Update::Show(_, Some(view))) = updates(&*session, &woken, 1).pop() else {
        panic!("no view");
    };
    let layouts = view.blocks.iter().map(|block| match block {
        Block::Group(layout, _) => Some(*layout),
        _ => None,
    });
    let expected = [Layout::Fill, Layout::Quiet, Layout::Fields].map(Some);
    assert_eq!(
        layouts.collect::<Vec<_>>(),
        [&expected[..], &[None]].concat()
    );
    assert!(matches!(
        view.each().collect::<Vec<_>>()[..],
        [
            Block::Button(_),
            Block::Button(_),
            Block::Toggle { on: true, .. },
            Block::Heading(_)
        ]
    ));
}

#[test]
fn a_view_is_drawn_with_icons_small_buttons_and_a_search() {
    let view = r#"{"type":"render","place":"side","title":"T","revision":1,
        "actions":[{"id":"new","label":"New","icon":"add"}],"blocks":[
        {"kind":"center","blocks":[{"kind":"row","blocks":[
            {"kind":"button","id":"b","label":"B","icon":"play","on":true}]}]},
        {"kind":"input","id":"find","filters":"l"},
        {"kind":"list","id":"l","items":[{"id":"1","label":"x","icon":"table","dim":true,
            "actions":[{"id":"drop","label":"Drop","icon":"trash","confirm":"Sure?"}]}]}]}"#;
    let line = view.replace('\n', "");
    let (_home, session, woken) = started(&format!("echo '{line}'; sleep 30"));
    let Some(Update::Show(_, Some(view))) = updates(&*session, &woken, 1).pop() else {
        panic!("no view");
    };
    assert_eq!(view.actions[0].icon, Some(Glyph::Add));
    let blocks: Vec<_> = view.each().collect();
    let [
        Block::Button(button),
        Block::Input(input),
        Block::List { items, .. },
    ] = blocks[..]
    else {
        panic!("{blocks:?}");
    };
    assert!(button.on && button.icon == Some(Glyph::Play) && !button.compact);
    assert_eq!(input.filters, "l");
    assert!(items[0].dim && items[0].icon == Some(Glyph::Table));
    assert_eq!(items[0].actions[0].confirm.as_deref(), Some("Sure?"));
}

#[test]
fn a_menu_belongs_to_the_items_that_name_it_or_to_the_header() {
    let entry = |id: &str, confirm: Option<&str>, enabled| Entry {
        id: id.into(),
        label: id.to_uppercase(),
        enabled,
        confirm: confirm.map(Into::into),
    };
    let menu = r#"[[{"id":"build","label":"BUILD"}],
        [{"id":"remove","label":"REMOVE","enabled":false,"confirm":"Sure?"}]]"#;
    let read = vec![
        vec![entry("build", None, true)],
        vec![entry("remove", Some("Sure?"), false)],
    ];
    let side = format!(
        r#"{{"type":"render","place":"side","blocks":[{{"kind":"list","id":"tree",
        "menus":{{"project":{menu}}},"items":[
        {{"id":"p","label":"Shop","menu":"project","strong":true,"tone":"bad"}},{{"id":"f","label":"a.cs","tone":"warning"}}]}}]}}"#
    );
    let header = format!(
        r#"{{"type":"render","place":"header","blocks":[
        {{"kind":"menu","id":"m","label":"Build","menu":{menu}}},
        {{"kind":"select","id":"s","options":[{{"value":"Debug"}}],"value":"Debug"}}]}}"#
    );
    // It answers with the line it was sent, once the entry was chosen.
    let (_home, session, woken) = started(&format!(
        r#"echo '{}'; echo '{}'; read -r open; read -r line
case "$line" in *'"action":"menu"'*) echo "$line" | grep -q '"entry":"build"' &&
  echo "$line" | grep -q '"item":"p"' && echo '{{"type":"notice","text":"heard"}}' ;; esac; sleep 30"#,
        side.replace('\n', ""),
        header.replace('\n', "")
    ));
    let shown = updates(&*session, &woken, 2);
    let blocks = |place| {
        let found = shown.iter().find_map(|update| match update {
            Update::Show(at, Some(view)) if *at == place => Some(view.blocks.clone()),
            _ => None,
        });
        found.unwrap()
    };
    let side = blocks(Place::Side);
    let [Block::List { items, menus, .. }] = &side[..] else {
        panic!("{side:?}");
    };
    assert_eq!(menus["project"], read);
    assert_eq!(items[0].menu.as_deref(), Some("project"));
    assert_eq!((items[0].tone, items[1].tone), (Tone::Bad, Tone::Warning));
    assert!(items[0].strong && !items[1].strong && items[1].menu.is_none());
    let header = blocks(Place::Header);
    assert!(
        matches!(&header[0], Block::Menu { label, menu, .. } if label == "Build" && *menu == read)
    );
    session
        .send(Event {
            place: Place::Side,
            revision: 1,
            id: "tree".into(),
            action: Action::Menu {
                item: Some("p".into()),
                entry: "build".into(),
            },
            fields: BTreeMap::new(),
        })
        .unwrap();
    assert_eq!(
        updates(&*session, &woken, 1),
        [Update::Notice("heard".into())]
    );
}

#[test]
fn a_file_of_the_project_is_opened_where_the_panel_says() {
    let (_home, session, woken) = started(
        r#"echo '{"type":"open","path":"src/A.cs","line":12,"column":5}'
echo '{"type":"render","place":"bottom","blocks":[]}'; sleep 30"#,
    );
    let said = updates(&*session, &woken, 2);
    assert_eq!(said[0], Update::Open("src/A.cs".into(), Some((12, 5))));
    assert!(matches!(said[1], Update::Show(Place::Bottom, Some(_))));
}

#[test]
fn a_panel_says_in_its_manifest_that_it_fills_the_header() {
    for (header, expected) in [("", false), (r#""header":true,"#, true)] {
        let manifest = MANIFEST.replace(r#""command""#, &format!(r#"{header}"command""#));
        let source = folder(&manifest, "");
        let to = tempfile::tempdir().unwrap();
        assert_eq!(installed(source.path(), to.path()).header, expected);
    }
    for wrong in [
        MANIFEST.replace(r#""command""#, r#""header":"yes","command""#),
        MANIFEST
            .replace(r#""command""#, r#""header":true,"command""#)
            .replace(
                r#""panel""#,
                r#""linter","detect":{"file_suffixes":[".a"]}"#,
            ),
    ] {
        let source = folder(&wrong, "");
        let to = tempfile::tempdir().unwrap();
        let refused = external::install(source.path(), to.path()).unwrap_err();
        assert!(refused.to_string().contains("header"), "{refused}");
    }
}

const VIEWER: &str = r#"{"manifest":1,"protocol":1,"id":"model","name":"Model",
    "category":"viewer","detect":{"file_suffixes":[".glb"]},"command":["run.sh"]}"#;

#[test]
fn viewer_requires_suffixes_and_is_not_a_linter_or_panel() {
    let home = tempfile::tempdir().unwrap();
    let source = folder(VIEWER, "");
    let found = installed(source.path(), &home.path().join("extensions"));
    assert!(!found.is_linter() && found.panel.is_none());
    assert_eq!(found.suffixes(), [".glb"]);
    let missing = folder(&VIEWER.replace(r#"[".glb"]"#, "[]"), "");
    let error = external::install(missing.path(), home.path()).unwrap_err();
    assert!(error.to_string().contains("file_suffixes"));
}

#[test]
fn viewer_checks_grants_paths_and_exchanges_frames_and_gestures() {
    let source = folder(
        VIEWER,
        r#"
        read -r open
        echo "$open" > opened
        echo '{"type":"frame","width":1,"height":1,"bgra":"AQID/w=="}'
        read -r event
        echo "$event" > event
        echo '{"type":"frame","width":1,"height":1,"bgra":"AQID"}'
        read -r more
    "#,
    );
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let found = installed(source.path(), &root.join("extensions"));
    let grant = external::digest(&found).unwrap();
    let processes = ServerProcesses::default();
    let bind =
        |path: &str, grant| external::bind_viewer(&found, root, Path::new(path), grant, &processes);
    assert!(bind("../a.glb", Some(&grant)).is_none());
    assert!(bind("a.txt", Some(&grant)).is_none());
    fs::create_dir(root.join("assets")).unwrap();
    fs::write(root.join("assets/a.glb"), [255, 0]).unwrap();
    std::os::unix::fs::symlink("/dev/null", root.join("link.glb")).unwrap();
    assert!(
        bind("link.glb", Some(&grant))
            .unwrap()
            .start("en", Box::new(|| {}))
            .is_err()
    );
    assert!(
        bind("assets/a.glb", None)
            .unwrap()
            .start("en", Box::new(|| {}))
            .is_err()
    );
    assert!(!root.join("opened").exists());
    let (wake, woken) = channel();
    let session = bind("assets/a.glb", Some(&grant))
        .unwrap()
        .start(
            "en",
            Box::new(move || {
                wake.send(()).ok();
            }),
        )
        .unwrap();
    assert_eq!(
        updates(&*session, &woken, 1),
        [Update::Frame {
            width: 1,
            height: 1,
            bgra: vec![1, 2, 3, 255]
        }]
    );
    let message = |name| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(name)).unwrap()).unwrap()
    };
    assert_eq!(message("opened")["path"], "assets/a.glb");
    session
        .send(Event {
            place: Place::Main,
            revision: 0,
            id: "viewer".into(),
            action: Action::Drag { dx: -2, dy: 5 },
            fields: Default::default(),
        })
        .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while session.problem().is_none() {
        assert!(Instant::now() < until);
        woken.recv_timeout(Duration::from_millis(100)).ok();
    }
    assert!(session.problem().unwrap().contains("wrong frame size"));
    assert_eq!(message("event")["action"], "drag");
    assert_eq!(message("event")["dx"], -2);
}
