use pr00fview_core::domain::surface::{
    Block, Item, Table, View, column_widths, matching, row_text,
};

#[test]
fn a_row_is_copied_as_one_line_whatever_its_cells_hold() {
    let row = [Some("a\tb".into()), None, Some("c\nd".into())];
    assert_eq!(row_text(&row), "a b\t\tc d");
}

#[test]
fn columns_fit_their_first_line_within_limits_and_short_rows_are_no_problem() {
    let table = Table {
        columns: vec!["id".into(), "description".into(), "body".into()],
        rows: vec![
            vec![Some("1".into())],
            vec![None, None, Some("x".repeat(500))],
            vec![Some("short\nand a very long second line".into())],
        ],
        ..Table::default()
    };
    assert_eq!(column_widths(&table), [5, 11, 42]);
}

#[test]
fn blocks_inside_rows_are_reached() {
    let heading = |t: &str| Block::Heading(t.into());
    let view = View {
        blocks: vec![
            heading("a"),
            Block::Center(vec![heading("b"), Block::Row(vec![heading("c")])]),
        ],
        ..View::default()
    };
    assert_eq!(view.each().count(), 3);
}

#[test]
fn what_matches_keeps_what_holds_it() {
    let item = |depth, label: &str| Item {
        label: label.into(),
        depth,
        ..Item::default()
    };
    let items = [
        item(0, "host"),
        item(1, "public"),
        item(2, "users"),
        item(2, "Outbox"),
        item(1, "audit"),
        item(2, "outbox_old"),
        item(0, "other"),
    ];
    let labels = |text| -> Vec<String> {
        let kept = matching(&items, text).into_iter();
        kept.map(|i| i.label).collect()
    };
    assert_eq!(
        labels(" outbox"),
        ["host", "public", "Outbox", "audit", "outbox_old"]
    );
    assert_eq!(labels("").len(), 7);
    assert!(labels("nothing").is_empty());
}
