//! The editing buffer is pure: text, selection and history, checked through its public API.
use pr00fview_core::domain::buffer::Buffer;

fn at(text: &str, cursor: usize) -> Buffer {
    let mut b = Buffer::new(text);
    b.set_cursor(cursor);
    b
}

#[test]
fn insert_puts_text_at_the_cursor_and_moves_after_it() {
    let mut b = at("ac", 1);
    b.insert("b");
    assert_eq!(b.text(), "abc");
    assert_eq!(b.cursor(), 2);
}

#[test]
fn insert_replaces_the_selection() {
    let mut b = Buffer::new("hello world");
    b.select(0..5);
    b.insert("bye");
    assert_eq!(b.text(), "bye world");
    assert_eq!(b.selection(), 3..3);
}

#[test]
fn backspace_removes_one_char_or_the_selection() {
    let mut b = at("héllo", 3); // after the two-byte 'é'
    b.delete_backward();
    assert_eq!(b.text(), "hllo");
    assert_eq!(b.cursor(), 1);
    b.select(0..2);
    b.delete_backward();
    assert_eq!(b.text(), "lo");
    assert_eq!(b.cursor(), 0);
}

#[test]
fn backspace_at_start_and_delete_at_end_change_nothing() {
    let mut b = at("ab", 0);
    b.delete_backward();
    let mut e = at("ab", 2);
    e.delete_forward();
    assert_eq!((b.text(), e.text()), ("ab", "ab"));
    assert!(!b.undo() && !e.undo(), "a no-op edit leaves no history");
}

#[test]
fn horizontal_moves_respect_utf8_boundaries_and_ends() {
    let mut b = at("aé", 0);
    b.move_right(false);
    b.move_right(false);
    assert_eq!(b.cursor(), 3);
    b.move_right(false);
    assert_eq!(b.cursor(), 3);
    b.move_left(false);
    assert_eq!(b.cursor(), 1);
    b.move_left(false);
    b.move_left(false);
    assert_eq!(b.cursor(), 0);
}

#[test]
fn extending_a_move_keeps_the_anchor() {
    let mut b = at("abcd", 1);
    b.move_right(true);
    b.move_right(true);
    assert_eq!(b.selection(), 1..3);
    b.move_left(false); // collapsing without extend goes to the start of the selection
    assert_eq!(b.selection(), 1..1);
}

#[test]
fn vertical_moves_keep_the_column_across_short_lines() {
    let mut b = at("abcd\nx\nefgh", 3);
    b.move_down(false);
    assert_eq!(b.cursor(), 6, "short line clamps to its end");
    b.move_down(false);
    assert_eq!(b.cursor(), 10, "column 3 is remembered, not 1");
    b.move_up(false);
    b.move_up(false);
    assert_eq!(b.cursor(), 3);
    b.move_up(false);
    assert_eq!(b.cursor(), 0, "up on the first line goes to the start");
}

#[test]
fn line_and_column_are_zero_based_in_chars() {
    let b = at("é\nab", 5);
    assert_eq!(b.line_col(), (1, 2));
    assert_eq!(b.line_count(), 2);
}

#[test]
fn undo_and_redo_restore_text_and_selection() {
    let mut b = at("ab", 2);
    b.insert("c");
    b.end_run();
    b.insert("d");
    assert!(b.undo());
    assert_eq!((b.text(), b.cursor()), ("abc", 3));
    assert!(b.undo());
    assert_eq!((b.text(), b.cursor()), ("ab", 2));
    assert!(!b.undo());
    assert!(b.redo());
    assert_eq!(b.text(), "abc");
    assert!(b.redo());
    assert_eq!(b.text(), "abcd");
    assert!(!b.redo());
}

#[test]
fn a_new_edit_discards_the_redo_history() {
    let mut b = at("a", 1);
    b.insert("b");
    b.undo();
    b.insert("c");
    assert!(!b.redo());
    assert_eq!(b.text(), "ac");
}

#[test]
fn undoing_a_replaced_selection_brings_back_the_selected_text() {
    let mut b = Buffer::new("hello world");
    b.select(0..5);
    b.insert("bye");
    b.undo();
    assert_eq!(b.text(), "hello world");
    assert_eq!(b.selection(), 0..5);
}

#[test]
fn modified_tracks_the_saved_text() {
    let mut b = Buffer::new("a");
    assert!(!b.modified());
    b.set_cursor(1);
    b.insert("b");
    assert!(b.modified());
    b.undo();
    assert!(!b.modified(), "back to the saved text");
    b.insert("b");
    b.mark_saved();
    assert!(!b.modified());
}

#[test]
fn matching_saved_bytes_are_clean_even_on_a_different_undo_branch() {
    let mut b = at("a", 1);
    b.insert("b");
    b.mark_saved();
    assert!(b.undo());
    assert!(b.modified());
    b.insert("c");
    assert_eq!(b.text(), "ac");
    assert!(b.modified(), "the same history depth is not the same text");
    b.select(1..2);
    b.insert("b");
    assert_eq!(b.text(), "ab");
    assert!(
        !b.modified(),
        "returning to saved bytes makes the draft clean"
    );
    assert!(b.undo());
    assert!(b.modified());
    assert!(b.redo());
    assert!(!b.modified());
}

#[test]
fn save_completion_records_written_bytes_even_after_undo_or_more_typing() {
    let mut b = at("a", 1);
    b.insert("b");
    let written = b.text().to_owned();
    assert!(b.undo());
    assert_eq!((b.text(), b.persisted(), b.modified()), ("a", "a", false));

    b.mark_persisted(written);
    assert_eq!((b.text(), b.persisted(), b.modified()), ("a", "ab", true));
    assert_eq!(b.cursor(), 1);
    assert!(b.redo());
    assert_eq!((b.text(), b.persisted(), b.modified()), ("ab", "ab", false));

    b.insert("c");
    let written = b.text().to_owned();
    b.end_run();
    b.insert("d");
    b.mark_persisted(written);
    assert_eq!(
        (b.text(), b.persisted(), b.modified()),
        ("abcd", "abc", true)
    );
    assert!(b.undo());
    assert_eq!(
        (b.text(), b.persisted(), b.modified()),
        ("abc", "abc", false)
    );
}

#[test]
fn offsets_past_the_end_or_inside_a_char_are_clamped() {
    let mut b = Buffer::new("é");
    b.set_cursor(99);
    assert_eq!(b.cursor(), 2);
    b.set_cursor(1);
    assert_eq!(b.cursor(), 0, "inside a char snaps back to its start");
    b.select(0..99);
    assert_eq!(b.selection(), 0..2);
}

#[test]
fn home_and_end_go_to_the_ends_of_the_current_line_and_can_extend() {
    let mut b = at("ab\ncde\nf", 5);
    b.move_home(false);
    assert_eq!(b.cursor(), 3);
    b.move_end(false);
    assert_eq!(b.cursor(), 6);
    b.move_home(true);
    assert_eq!(b.selection(), 3..6);
    let mut last = at("ab\nc", 4);
    last.move_end(false);
    assert_eq!(
        last.cursor(),
        4,
        "the last line ends at the end of the text"
    );
}

#[test]
fn select_all_covers_the_whole_text() {
    let mut b = at("a\nb", 1);
    b.select_all();
    assert_eq!(b.selection(), 0..3);
    b.insert("x");
    assert_eq!(b.text(), "x");
}

#[test]
fn select_to_moves_the_head_and_keeps_the_anchor() {
    let mut b = at("abcdef", 2);
    b.select_to(5);
    assert_eq!(b.selection(), 2..5);
    b.select_to(0);
    assert_eq!(
        b.selection(),
        0..2,
        "dragging past the anchor flips the selection"
    );
    b.select_to(99);
    assert_eq!(b.selection(), 2..6);
}

/// Line queries and `modified` must agree with a from-scratch computation after any edit mix.
fn assert_matches_scan(b: &Buffer, persisted: &str) {
    let text = b.text();
    assert_eq!(b.line_count(), text.matches('\n').count() + 1);
    let before = &text[..b.cursor()];
    let line = before.matches('\n').count();
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    assert_eq!(b.line_col(), (line, before[start..].chars().count()));
    assert_eq!(b.modified(), text != persisted);
}

#[test]
fn indexed_queries_match_a_full_scan_through_edits_undo_and_redo() {
    let mut b = Buffer::new("héllo\nwörld\n\nlast");
    let persisted = b.text().to_string();
    assert_matches_scan(&b, &persisted);
    let steps: [&dyn Fn(&mut Buffer); 14] = [
        &|b| b.insert("a\nb\r\n日本\n"),
        &|b| b.select(2..9),
        &|b| b.insert(""),
        &|b| b.insert("\n\n"),
        &|b| b.delete_backward(),
        &|b| b.delete_forward(),
        &|b| b.select_all(),
        &|b| b.insert("x\ny"),
        &|b| b.move_up(false),
        &|b| b.move_down(true),
        &|b| b.insert("é\n"),
        &|b| b.move_home(false),
        &|b| b.delete_backward(),
        &|b| b.insert("tail\n"),
    ];
    let mut applied = 0;
    for step in steps {
        step(&mut b);
        applied += 1;
        assert_matches_scan(&b, &persisted);
    }
    for _ in 0..applied + 2 {
        b.undo();
        assert_matches_scan(&b, &persisted);
    }
    assert_eq!(b.text(), persisted);
    assert!(!b.modified());
    for _ in 0..applied + 2 {
        b.redo();
        assert_matches_scan(&b, &persisted);
    }
}

#[test]
fn modified_tracks_the_persisted_text_not_the_edit_history() {
    let mut b = Buffer::new("a\nb");
    b.insert("x");
    assert!(b.modified());
    b.mark_saved();
    assert!(!b.modified());
    b.delete_backward();
    assert!(b.modified());
    b.undo();
    assert!(!b.modified());
    b.mark_persisted("other".into());
    assert!(b.modified());
}

#[test]
fn line_range_excludes_the_newline_and_line_of_inverts_it() {
    let mut b = Buffer::new("ab\n\nçd");
    b.insert("é\n");
    let text = b.text().to_string();
    for (line, expected) in text.split('\n').enumerate() {
        let range = b.line_range(line);
        assert_eq!(&text[range.clone()], expected);
        assert_eq!(b.line_of(range.start), line);
        assert_eq!(b.line_of(range.end), line);
    }
}

#[test]
fn word_moves_skip_spaces_then_one_run_of_the_same_kind() {
    let text = "let foo_bar = a.b;";
    let mut b = at(text, 0);
    let mut stops = Vec::new();
    for _ in 0..7 {
        b.move_word_right(false);
        stops.push(b.cursor());
    }
    // let | foo_bar | = | a | . | b | ;
    assert_eq!(stops, [3, 11, 13, 15, 16, 17, 18]);
    let mut back = Vec::new();
    for _ in 0..7 {
        b.move_word_left(false);
        back.push(b.cursor());
    }
    assert_eq!(back, [17, 16, 15, 14, 12, 4, 0]);
}

#[test]
fn word_moves_cross_line_breaks_and_can_extend_the_selection() {
    let mut b = at("ab\n  cd", 2);
    b.move_word_right(false);
    assert_eq!(b.cursor(), 7);
    b.move_word_left(true);
    assert_eq!(b.selection(), 5..7);
    b.move_word_left(false);
    assert_eq!((b.cursor(), b.selection()), (0, 0..0));
}

#[test]
fn ctrl_backspace_and_delete_remove_a_word_or_the_selection() {
    let mut b = at("foo bar  baz", 8);
    b.delete_word_backward();
    assert_eq!((b.text(), b.cursor()), ("foo  baz", 4));
    let mut b = at("foo bar", 0);
    b.delete_word_forward();
    assert_eq!(b.text(), " bar");
    let mut b = Buffer::new("foo bar");
    b.select(2..5);
    b.delete_word_backward();
    assert_eq!(b.text(), "foar");
    let mut b = at("foo", 0);
    b.delete_word_backward();
    assert_eq!(b.text(), "foo");
}

#[test]
fn moving_lines_swaps_with_the_neighbor_keeps_the_selection_and_is_one_undo() {
    let mut b = Buffer::new("a\nb\nc\nd");
    b.select(2..5); // "b\nc"
    b.move_lines(false);
    assert_eq!(b.text(), "a\nd\nb\nc");
    assert_eq!(b.selection(), 4..7);
    b.move_lines(true);
    b.move_lines(true);
    assert_eq!(b.text(), "b\nc\na\nd");
    assert_eq!(b.selection(), 0..3);
    // Already at the top: nothing happens.
    b.move_lines(true);
    assert_eq!(b.text(), "b\nc\na\nd");
    assert!(b.undo());
    assert_eq!(b.text(), "a\nb\nc\nd");
}

#[test]
fn moving_a_single_line_uses_the_cursor_and_stops_at_the_ends() {
    let mut b = at("one\ntwo\nthree", 5);
    b.move_lines(true);
    assert_eq!((b.text(), b.cursor()), ("two\none\nthree", 1));
    let mut b = at("one\ntwo", 5);
    b.move_lines(false);
    assert_eq!(b.text(), "one\ntwo");
    // A selection ending at the start of a line does not take that line.
    let mut b = Buffer::new("a\nb\nc");
    b.select(0..2);
    b.move_lines(false);
    assert_eq!(b.text(), "b\na\nc");
}

#[test]
fn select_word_takes_the_word_under_the_offset_from_either_edge() {
    // let | foo_bar | => | x
    let text = "let foo_bar => x\n\n  é1";
    let word = |offset| {
        let mut b = Buffer::new(text);
        b.select_word(offset);
        b.text()[b.selection()].to_string()
    };
    assert_eq!(word(4), "foo_bar");
    assert_eq!(word(7), "foo_bar");
    assert_eq!(word(11), "foo_bar");
    assert_eq!(word(13), "=>");
    assert_eq!(word(16), "x");
    assert_eq!(word(text.len()), "é1");
    // Nothing but blanks around: only the cursor moves there.
    assert_eq!(word(17), "");
}

#[test]
fn occurrences_ignore_case_do_not_overlap_and_keep_byte_offsets() {
    use pr00fview_core::domain::buffer::occurrences;
    assert_eq!(occurrences("Foo foo fOO", "foo"), [0..3, 4..7, 8..11]);
    assert_eq!(occurrences("aaaa", "aa"), [0..2, 2..4]);
    assert_eq!(occurrences("añ ÑAÑ", "ñ"), [1..3, 4..6, 7..9]);
    assert!(occurrences("abc", "").is_empty());
    assert!(occurrences("abc", "abcd").is_empty());
}

#[test]
fn over_text_two_clicks_take_the_word_three_the_line_and_four_the_file() {
    let text = "one two\nthree\n";
    let mut b = Buffer::new(text);
    for (clicks, selection) in [(2, 4..7), (3, 0..7), (4, 0..text.len()), (5, 0..text.len())] {
        b.select_click(5, clicks, true);
        assert_eq!(b.selection(), selection, "{clicks} clicks");
    }
}

#[test]
fn away_from_text_two_clicks_take_the_line_and_three_the_file() {
    let text = "one two\n\n    three\n";
    let mut b = Buffer::new(text);
    for (at, clicks, selection) in [
        (7, 2, 0..7),
        (8, 2, 8..8),
        (11, 2, 9..18),
        (7, 3, 0..text.len()),
    ] {
        b.select_click(at, clicks, false);
        assert_eq!(b.selection(), selection, "{clicks} clicks at {at}");
    }
}

#[test]
fn a_windows_line_break_is_never_split() {
    let mut b = at("ab\r\ncd\r\n", 0);
    b.move_end(false);
    assert_eq!(b.cursor(), 2);
    b.insert("x");
    assert_eq!(b.text(), "abx\r\ncd\r\n");
    b.move_right(false);
    assert_eq!((b.cursor(), b.line_col()), (5, (1, 0)));
    b.move_left(false);
    assert_eq!(b.cursor(), 3);
    b.delete_forward();
    assert_eq!(b.text(), "abxcd\r\n");
    b.undo();
    b.set_cursor(5);
    b.delete_backward();
    assert_eq!(b.text(), "abxcd\r\n");
    b.undo();
    // Neither a click nor a column beyond a short line lands inside a break.
    b.set_cursor(4);
    assert_eq!(b.cursor(), 3);
    assert_eq!(b.line_range(1), 5..7);
    let mut b = at("a\r\nlong\r\n", 6);
    b.move_up(false);
    assert_eq!(b.cursor(), 1);
}

#[test]
fn what_is_written_takes_the_line_breaks_of_the_file() {
    for (text, after) in [
        ("a\r\nb", "1\r\n2\r\n3a\r\nb"),
        ("a\nb", "1\n2\n3a\nb"),
        ("a", "1\n2\n3a"),
    ] {
        let mut b = at(text, 0);
        b.insert_typed("1\n2\r\n3");
        assert_eq!(b.text(), after);
        b.undo();
        assert_eq!(b.text(), text);
    }
}

#[test]
fn moved_lines_keep_windows_line_breaks() {
    let mut b = at("a\r\nbb\r\nc", 4);
    b.move_lines(true);
    assert_eq!((b.text(), b.cursor()), ("bb\r\na\r\nc", 1));
    b.move_lines(false);
    assert_eq!((b.text(), b.cursor()), ("a\r\nbb\r\nc", 4));
}
