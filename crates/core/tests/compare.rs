//! Rules of the two-sided comparison: which lines face each other, what is folded away and
//! how rows survive an edit.
use pr00fview_core::domain::compare::{
    Row, Run, Shown, align, change_line, counts, fold, follow, line_in, nearest_new, runs,
    section_at, splice, unified,
};
use pr00fview_core::domain::diff::{PatchKind, patch_view};
use std::collections::BTreeSet;

/// One row as `old|new`, `-` for a missing side and `*` for a changed one.
fn show(rows: &[Row]) -> Vec<String> {
    let side = |n: Option<usize>| n.map_or("-".to_string(), |n| n.to_string());
    rows.iter()
        .map(|r| {
            let mark = if r.changed { "*" } else { "" };
            format!("{}|{}{mark}", side(r.old), side(r.new))
        })
        .collect()
}

#[test]
fn an_inserted_line_faces_a_blank() {
    assert_eq!(show(&align("a\nc", "a\nb\nc")), ["0|0", "-|1*", "1|2"]);
}

#[test]
fn a_deleted_line_faces_a_blank() {
    assert_eq!(show(&align("a\nb\nc", "a\nc")), ["0|0", "1|-*", "2|1"]);
}

#[test]
fn replaced_lines_face_each_other_and_the_rest_stays_alone() {
    assert_eq!(
        show(&align("a\nb\nc\nz", "a\nB\nC\nD\nz")),
        ["0|0", "1|1*", "2|2*", "-|3*", "3|4"]
    );
}

#[test]
fn a_missing_old_side_has_no_lines_and_the_document_always_has_one() {
    assert_eq!(show(&align("", "a\nb")), ["-|0*", "-|1*"]);
    assert_eq!(show(&align("a\nb", "")), ["0|-*", "1|-*", "-|0"]);
}

#[test]
fn line_endings_alone_do_not_change_a_line() {
    assert_eq!(show(&align("a\nb", "a\r\nb")), ["0|0", "1|1"]);
}

#[test]
fn unified_lists_the_removed_lines_of_a_block_before_the_added_ones() {
    let rows = align("a\nb\nc\nz", "a\nB\nC\nz");
    assert_eq!(
        show(&unified(&rows)),
        ["0|0", "1|-*", "2|-*", "-|1*", "-|2*", "3|3"]
    );
}

#[test]
fn counts_follow_the_changed_rows() {
    assert_eq!(counts(&align("a\nb\nc", "a\nB\nC\nD")), (3, 2));
}

#[test]
fn unchanged_lines_far_from_a_change_fold_until_expanded() {
    let old = "0\n1\n2\n3\n4\n5\n6\n7\n8\n9";
    let new = "0\n1\n2\n3\n4\nX\n6\n7\n8\n9";
    let rows = align(old, new);
    let folded = |expanded: &BTreeSet<usize>| -> Vec<String> {
        fold(&rows, 2, expanded)
            .iter()
            .map(|s| match s {
                Shown::Row(r) => show(&[*r]).join(""),
                Shown::Fold { len, .. } => format!("fold {len}"),
            })
            .collect()
    };
    assert_eq!(
        folded(&BTreeSet::new()),
        ["fold 3", "3|3", "4|4", "5|5*", "6|6", "7|7", "fold 2"]
    );
    assert_eq!(
        folded(&BTreeSet::from([1])),
        [
            "0|0", "1|1", "2|2", "3|3", "4|4", "5|5*", "6|6", "7|7", "fold 2"
        ]
    );
    // Without a change there is nothing to fold around.
    assert_eq!(fold(&align(old, old), 2, &BTreeSet::new()).len(), 10);
}

#[test]
fn rows_stay_usable_right_after_an_edit() {
    let before = "a\nb\nc";
    let rows = align("a\nb\nc", before);
    // A line typed in the middle: the rows below keep their partner under a new number.
    assert_eq!(
        show(&follow(&rows, before, "a\nb\nnew\nc")),
        ["0|0", "1|1", "-|2*", "2|3"]
    );
    // A line removed: its old side stays as removed.
    assert_eq!(show(&follow(&rows, before, "a\nc")), ["0|0", "1|-*", "2|1"]);
    // An edited line: the old one is removed and the typed one added until recomputed.
    assert_eq!(
        show(&follow(&rows, before, "a\nbee\nc")),
        ["0|0", "1|-*", "-|1*", "2|2"]
    );
    // Appending at the end.
    assert_eq!(
        show(&follow(&rows, before, "a\nb\nc\n")),
        ["0|0", "1|1", "2|2", "-|3*"]
    );
}

#[test]
fn a_removed_line_leads_to_the_nearest_line_that_remains() {
    let rows = align("a\nb\nc", "a\nc");
    assert_eq!(nearest_new(&rows, 1), Some(1));
    assert_eq!(nearest_new(&align("a\nb", "a"), 1), Some(0));
    // A line of the old side, found in the new one.
    assert_eq!(line_in(&align("a\nb\nc", "x\na\nb\nc"), 2), 3);
    assert_eq!(line_in(&rows, 1), 1);
}

#[test]
fn a_very_different_pair_still_answers() {
    let old: Vec<String> = (0..5000).map(|n| format!("old {n}")).collect();
    let new: Vec<String> = (0..5000).map(|n| format!("new {n}")).collect();
    let rows = align(&old.join("\n"), &new.join("\n"));
    assert_eq!(counts(&rows), (5000, 5000));
}

/// One patch line as `old|new mark`.
fn numbered(patch: &str) -> Vec<String> {
    let side = |n: Option<usize>| n.map_or("-".to_string(), |n| n.to_string());
    patch_view(patch)
        .iter()
        .map(|l| {
            let mark = match l.kind {
                PatchKind::Added => "add",
                PatchKind::Removed => "del",
                PatchKind::Context => "ctx",
                PatchKind::Hunk => "hunk",
                PatchKind::Header => "head",
            };
            format!("{}|{} {mark}", side(l.old), side(l.new))
        })
        .collect()
}

#[test]
fn a_patch_is_numbered_from_its_hunks_and_its_file_headers_are_not_changes() {
    let patch = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -7,3 +9,3 @@\n a\n--- b\n+++ c\n d\n";
    assert_eq!(
        numbered(patch),
        [
            "-|- head", "-|- head", "-|- head", "-|- head", "-|- hunk", "7|9 ctx", "8|- del",
            "-|10 add", "9|11 ctx",
        ]
    );
    // The bare added lines of a new file.
    assert_eq!(numbered("+a\n+b\n"), ["-|1 add", "-|2 add"]);
}

#[test]
fn the_combined_patch_of_a_conflict_is_numbered_too() {
    let patch = "diff --cc a\nindex 1,2..0\n--- a/a\n+++ b/a\n@@@ -1,1 -1,1 +1,4 @@@\n++<<<<<<< HEAD\n +main\n++=======\n+ other\n";
    assert_eq!(
        numbered(patch)[5..],
        ["-|1 add", "1|2 add", "-|3 add", "-|4 add"]
    );
}

#[test]
fn the_scroll_position_names_its_section_and_the_distance_into_it() {
    let heights = [100., 50., 200.];
    assert_eq!(section_at(&heights, 0.), (0, 0.));
    assert_eq!(section_at(&heights, 99.), (0, 99.));
    assert_eq!(section_at(&heights, 100.), (1, 0.));
    assert_eq!(section_at(&heights, 160.), (2, 10.));
    // Past the end is still the last one.
    assert_eq!(section_at(&heights, 900.), (2, 750.));
    assert_eq!(section_at(&[], 5.), (0, 5.));
}

#[test]
fn open_file_goes_to_the_change_on_screen() {
    let old = "a\nb\nc\nd\ne\nf";
    let rows = align(old, "a\nB\nc\nd\nE\nf");
    // From the top, the first change; from below it, the next one.
    assert_eq!(change_line(&rows, 0), 1);
    assert_eq!(change_line(&rows, 2), 4);
    // Past the last change, the first one again.
    assert_eq!(change_line(&rows, 6), 1);
    // A deleted line leads to the closest context.
    assert_eq!(change_line(&align("a\nb\nc", "a\nc"), 0), 1);
    assert_eq!(change_line(&align("a\nb", "a\nb"), 0), 0);
}

#[test]
fn a_block_is_spliced_into_a_side_without_touching_its_other_bytes() {
    let (old, new) = ("a\r\nb\r\nc\n", "a\r\nB\r\nc\nd");
    let found = runs(&align(old, new));
    assert_eq!(
        found,
        [
            Run {
                old: 1..2,
                new: 1..2
            },
            Run {
                old: 3..4,
                new: 3..4
            }
        ]
    );
    let first = &found[0];
    assert_eq!(
        splice(old, new, first.old.clone(), first.new.clone()),
        "a\r\nB\r\nc\n"
    );
}
