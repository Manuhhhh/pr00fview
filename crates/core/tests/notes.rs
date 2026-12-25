//! Notes on lines of a diff: which lines, following their text and the message for an agent.
use pr00fview_core::domain::{
    diff::parse,
    note::{Anchor, Note, Pick, Side, Unpicked, message, pick},
};
use std::path::Path;

const PATCH: &str = "@@ -1,4 +1,4 @@\n one\n-two\n+TWO\n three\n four\n@@ -20 +20 @@\n+far\n";

fn picked(range: std::ops::Range<usize>) -> Result<Pick, Unpicked> {
    let lines = parse(PATCH);
    pick(lines[range].iter().map(|l| (l.kind, l.number, &*l.text)))
}

fn at(side: Side, first: usize, lines: &[&str]) -> Pick {
    Pick {
        side,
        first,
        lines: lines.iter().map(|l| (*l).to_owned()).collect(),
    }
}

fn anchor(file: &str, first: usize, lines: &[&str], content: &str) -> Anchor {
    Anchor::place(file, false, &at(Side::New, first, lines), content).expect("the lines are there")
}

fn note(id: u64, anchor: Anchor, text: &str) -> Note {
    Note {
        id,
        source: None,
        anchor,
        text: text.into(),
        sent: false,
    }
}

#[test]
fn a_selection_is_the_lines_of_one_side_with_their_numbers_there() {
    // `one`, `-two`, `+TWO`, `three`: an added line makes it the new side.
    assert_eq!(picked(1..5), Ok(at(Side::New, 1, &["one", "TWO", "three"])));
    assert_eq!(picked(1..3), Ok(at(Side::Old, 1, &["one", "two"])));
    assert_eq!(picked(2..3), Ok(at(Side::Old, 2, &["two"])));
    assert_eq!(picked(4..6), Ok(at(Side::New, 3, &["three", "four"])));
    // The mark of a hunk at an end is no line; between lines it hides some.
    assert_eq!(picked(0..2), Ok(at(Side::New, 1, &["one"])));
    assert_eq!(picked(5..8), Err(Unpicked::Skips));
    assert_eq!(picked(0..1), Err(Unpicked::Nothing));
}

#[test]
fn a_note_is_only_placed_where_its_lines_are() {
    let pick = at(Side::New, 2, &["b", "c"]);
    let placed = Anchor::place("a.rs", false, &pick, "a\r\nb\r\nc\r\n").unwrap();
    assert_eq!((placed.first, placed.last()), (2, 3));
    assert!(!placed.outdated);
    assert_eq!(Anchor::place("a.rs", false, &pick, "a\nx\nb\nc\n"), None);
    assert_eq!(Anchor::place("a.rs", false, &pick, "a\nb"), None);
}

#[test]
fn a_note_follows_its_text_and_is_outdated_when_the_text_is_edited() {
    let mut anchor = anchor("a.rs", 2, &["b", "c"], "a\nb\nc\nd\n");
    anchor.follow(Some("new\nlines\na\nb\nc\nd\n"));
    assert_eq!((anchor.first, anchor.outdated), (4, false));

    anchor.follow(Some("a\nb\nedited\nd\n"));
    assert_eq!((anchor.first, anchor.outdated), (4, true));
    assert_eq!(anchor.lines, ["b", "c"]);

    // The text came back, as after an undo.
    anchor.follow(Some("a\nb\nc\nd\n"));
    assert_eq!((anchor.first, anchor.outdated), (2, false));

    anchor.follow(None);
    assert!(anchor.outdated);
}

#[test]
fn a_repeated_text_is_never_followed_to_a_guessed_line() {
    let start = anchor("a.rs", 2, &["}"], "x\n}\ny\n}\n");
    // Nothing above it changed, so it is the same line.
    let mut below = start.clone();
    below.follow(Some("x\n}\nother\n}\n}\n"));
    assert_eq!((below.first, below.outdated), (2, false));

    // Another `}` is now on line 2.
    let mut above = start.clone();
    above.follow(Some("}\n}\nx\n}\ny\n"));
    assert_eq!((above.first, above.outdated), (2, true));

    // It overlaps itself: two places, not one.
    let mut twice = anchor("a.rs", 2, &["a", "a"], "x\na\na\ny\n");
    twice.follow(Some("a\na\na\n"));
    assert!(twice.outdated);
}

#[test]
fn a_covered_value_is_neither_kept_nor_sent() {
    let content = "HOST=db\nTOKEN=s3cret\n";
    let covered = anchor("app/.env.local", 2, &["TOKEN=s3cret"], content);
    let sent = message(Path::new("/w"), &[&note(1, covered.clone(), "rotate it")]);
    assert!(!format!("{covered:?}").contains("s3cret"));
    assert!(
        sent.contains("TOKEN=***") && !sent.contains("s3cret"),
        "{sent}"
    );

    let mut moved = covered;
    moved.follow(Some("A=1\nHOST=db\nTOKEN=s3cret\n"));
    assert_eq!((moved.first, moved.outdated), (3, false));

    // The rest of a value on lines of its own, even when it looks like a name.
    let content = "KEY=\nQUJDREVG==\n";
    let rest = anchor(".env", 2, &["QUJDREVG=="], content);
    assert_eq!(rest.lines, ["**********"]);
}

#[test]
fn a_file_that_was_a_dotenv_stays_covered_under_its_new_name() {
    let pick = at(Side::New, 1, &["TOKEN=s3cret"]);
    let mut anchor = Anchor::place("env.sample", true, &pick, "TOKEN=s3cret\n").unwrap();
    assert_eq!(anchor.lines, ["TOKEN=******"]);
    anchor.follow(Some("A=1\nTOKEN=s3cret\n"));
    assert_eq!((anchor.first, anchor.outdated), (2, false));
}

#[test]
fn covered_lines_without_a_name_are_not_followed_to_others_that_look_the_same() {
    let content = "KEY='\nabcd\n'\n";
    let mut anchor = anchor(".env", 2, &["abcd"], content);
    anchor.follow(Some("A=1\nKEY='\nwxyz\n'\n"));
    assert_eq!((anchor.first, anchor.outdated), (2, true));
}

#[test]
fn the_message_holds_every_note_in_file_and_line_order() {
    let content = "a\nb\nc\nd\n";
    let old = Anchor::place("b.rs", false, &at(Side::Old, 1, &["a"]), content).unwrap();
    let mut gone = anchor("a.rs", 3, &["c"], content);
    gone.follow(Some(""));
    let mut commit = note(4, anchor("c.rs", 4, &["d"], content), "four");
    commit.source = Some("commit 1a2b3c4".into());
    let notes = [
        commit,
        note(3, old, "three"),
        note(2, gone, "two\nlines"),
        note(1, anchor("a.rs", 1, &["a", "b"], content), "one"),
    ];
    assert_eq!(
        message(Path::new("/w/x"), &notes.each_ref()),
        "[Notes from the user on a diff, written in Pr00fview. Folder: /w/x]\n\
         \n\
         a.rs, lines 1-2:\n```\na\nb\n```\none\n\
         \n\
         a.rs, line 3 when the note was written; it has changed since:\n```\nc\n```\ntwo\nlines\n\
         \n\
         b.rs, line 1 before the change:\n```\na\n```\nthree\n\
         \n\
         c.rs, line 4 in commit 1a2b3c4:\n```\nd\n```\nfour"
    );
}

#[test]
fn nothing_in_a_note_acts_on_the_program_or_closes_its_fragment() {
    let content = "```\n\u{1b}[201~x\n";
    let anchor = anchor("a\nb.md", 1, &["```", "\u{1b}[201~x"], content);
    let sent = message(Path::new("/w\n/z"), &[&note(1, anchor, "ok\r\u{3}")]);
    assert_eq!(
        sent,
        "[Notes from the user on a diff, written in Pr00fview. Folder: /w /z]\n\
         \n\
         a b.md, lines 1-2:\n````\n```\n[201~x\n````\nok"
    );
}
