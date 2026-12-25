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
    domain::surface::{Action, Block, Event, Glyph, Layout, Place, Update, Value},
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
            "workspace": home.path()})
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
fn a_panel_that_ends_or_sends_something_else_is_reported() {
    assert!(problem("echo 'no server' >&2; exit 3").contains("no server"));
    for (sent, why) in [
        ("hello", "invalid message"),
        (r#"{"type":"render","place":"top","blocks":[]}"#, "place"),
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
