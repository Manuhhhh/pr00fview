use proofview_core::domain::diff::{Kind, Line, parse};

fn line(kind: Kind, number: usize, text: &str) -> Line {
    Line {
        kind,
        number,
        text: text.into(),
    }
}

#[test]
fn hunks_keep_the_file_numbers_of_each_side_and_skip_git_headers() {
    let patch = "diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -7,3 +9,3 @@ fn f() {\n keep\n--- old\n+++ new\n end\n\\ No newline at end of file\n@@ -40 +42 @@\n-gone\n+here\n";

    assert_eq!(
        parse(patch),
        [
            line(Kind::Gap, 0, ""),
            line(Kind::Context, 9, "keep"),
            line(Kind::Removed, 8, "-- old"),
            line(Kind::Added, 10, "++ new"),
            line(Kind::Context, 11, "end"),
            line(Kind::Gap, 0, ""),
            line(Kind::Removed, 40, "gone"),
            line(Kind::Added, 42, "here"),
        ]
    );
}

#[test]
fn a_new_untracked_file_is_all_additions_from_line_one() {
    assert_eq!(
        parse("+one\n+@@ not a hunk\n"),
        [
            line(Kind::Added, 1, "one"),
            line(Kind::Added, 2, "@@ not a hunk"),
        ]
    );
}

#[test]
fn a_patch_without_text_has_no_lines() {
    assert_eq!(
        parse("diff --git a/b b/b\nBinary files a/b and b/b differ\n"),
        []
    );
}
