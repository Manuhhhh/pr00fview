//! What of a `.env` file may be read while its values are hidden.
use std::path::Path;

use pr00fview_core::domain::dotenv::{is_dotenv, mask, mask_fragment, mask_patch};

#[test]
fn dotenv_files_are_named_env_or_start_with_it() {
    for name in [".env", ".env.local", ".env.example", "app/.env.production"] {
        assert!(is_dotenv(Path::new(name)), "{name}");
    }
    for name in ["env", "prod.env", ".envrc", ".environment", ".env/config"] {
        assert!(!is_dotenv(Path::new(name)), "{name}");
    }
}

#[test]
fn names_and_comments_stay_and_values_are_covered() {
    let cases = [
        ("KEY=abc", "KEY=***"),
        ("  export KEY = a b", "  export KEY = ***"),
        ("KEY: abc", "KEY: ***"),
        ("# KEY=abc", "# KEY=abc"),
        ("KEY=abc # note", "KEY=*** # note"),
        ("KEY=", "KEY="),
        ("KEY= # note", "KEY= # note"),
        // Without a space before it, `#` is part of the value.
        ("KEY=a#b", "KEY=***"),
        ("KEY=\"a # b\" # note", "KEY=******* # note"),
        ("KEY=\"a\\\"b\"", "KEY=******"),
        // A quote left in the value: the `#` may be inside it.
        ("KEY=a\"b # c\"", "KEY=********"),
        ("URL=a=b", "URL=***"),
        ("NEW_NAME", "NEW_NAME"),
        ("not a name", "**********"),
        ("A=1\r\nB=2\r\n", "A=*\r\nB=*\r\n"),
    ];
    for (text, shown) in cases {
        assert_eq!(mask(text), shown, "{text}");
    }
}

#[test]
fn a_quoted_value_is_covered_over_all_its_lines() {
    assert_eq!(
        mask("K=\"one\n# two\nX=three\"\nY=4"),
        "K=****\n*****\n********\nY=*"
    );
    // Nothing closes it: what follows may still be the secret.
    assert_eq!(mask("K='one\ntwo"), "K=****\n***");
}

#[test]
fn covered_text_keeps_every_character_boundary() {
    let text = "K=aé€🔑z\nL=ñ";
    let covered = mask(text);
    let edges = |t: &str| t.char_indices().map(|(at, _)| at).collect::<Vec<_>>();
    assert_eq!(edges(&covered), edges(text));
    assert!(!covered.contains(['é', '€', '🔑', 'z', 'ñ']));
}

#[test]
fn a_patch_keeps_its_headers_and_signs() {
    let patch = "--- a/.env\n+++ b/.env\n@@ -1,2 +1,2 @@\n # note\n-KEY=old\n+KEY=new\n";
    assert_eq!(
        mask_patch(patch),
        "--- a/.env\n+++ b/.env\n@@ -1,2 +1,2 @@\n # note\n-KEY=***\n+KEY=***\n"
    );
}

#[test]
fn a_patch_covers_the_rest_of_a_value_that_takes_several_lines() {
    let cases = [
        // The value opens in the hunk; each side is read on its own.
        (
            "@@ -1,3 +1,3 @@\n K=\"one\n-# old\n+# new\n X=y\"\n",
            "@@ -1,3 +1,3 @@\n K=****\n-*****\n+*****\n ****\n",
        ),
        // It opens above the hunk: all until its closing quote may be part of it.
        (
            "@@ -5,4 +5,4 @@\n NAME=a\n # two\n-AbC9==\n+AbD9==\n end\"\n B=1 # b\n",
            "@@ -5,4 +5,4 @@\n ******\n *****\n-******\n+******\n ****\n B=* # b\n",
        ),
        // Not even the closing quote is there: padding is not the value of a name.
        ("@@ -9 +9 @@\n+AbC9xQ==\n", "@@ -9 +9 @@\n+********\n"),
        ("@@ -9 +9 @@\n+AbC9xQa=\n", "@@ -9 +9 @@\n+********\n"),
        // A closing quote after padding, which reads like one that opens.
        (
            "@@ -9,2 +9,2 @@\n AbC9xQ=\"\n+PORT=1\n",
            "@@ -9,2 +9,2 @@\n ********\n+******\n",
        ),
        (
            "@@ -9,3 +9,3 @@\n AbC=\"\n P=\"x\n+Sec=y\n",
            "@@ -9,3 +9,3 @@\n *****\n ****\n+*****\n",
        ),
        // A closing quote with a comment after it: the `#` may still be inside the value.
        (
            "@@ -8,3 +8,3 @@\n Top=a\n+Sec=tail' # don't\n B=1\n",
            "@@ -8,3 +8,3 @@\n *****\n+*****************\n B=*\n",
        ),
        (
            "@@ -9 +9 @@\n+#sec\" # prod\n",
            "@@ -9 +9 @@\n+***** # prod\n",
        ),
        // An escaped quote closes nothing.
        (
            "@@ -8,2 +8,2 @@\n Top=a\\\"b\n+end\"\n",
            "@@ -8,2 +8,2 @@\n ********\n+****\n",
        ),
        // Each hunk starts anew, and names without a value are still read.
        (
            "@@ -1 +1 @@\n+A=\"b\n@@ -9 +9 @@\n+NEW=\n+C=don\n",
            "@@ -1 +1 @@\n+A=**\n@@ -9 +9 @@\n+NEW=\n+C=***\n",
        ),
        // Quotes that open and close on their line, and a quote in a comment.
        (
            "@@ -1,3 +1,3 @@\n # don't\n A='x'\n+B=\"it's\" # it's\n",
            "@@ -1,3 +1,3 @@\n # don't\n A=***\n+B=****** # it's\n",
        ),
    ];
    for (patch, shown) in cases {
        assert_eq!(mask_patch(patch), shown, "{patch}");
    }
}

#[test]
fn a_patch_shows_no_value_outside_its_lines_either() {
    // Git writes a line from above the hunk after its header.
    assert_eq!(
        mask_patch(
            "diff --git a/.env b/.env\n@@ -9 +9 @@ KEY=secret\n-A=1\n\\ No newline at end of file\n+A=2\n"
        ),
        "diff --git a/.env b/.env\n@@ -9 +9 @@\n-A=*\n\\ No newline at end of file\n+A=*\n"
    );
    // The bare lines of a new file, and the patch of a conflict with a sign for each parent.
    assert_eq!(mask_patch("+A=1\n+# b\n"), "+A=*\n+# b\n");
    assert_eq!(
        mask_patch("diff --cc .env\n@@@ -1 -1 +1,2 @@@ K=v\n- A=1\n++B=2\n  C=3\n"),
        "diff --cc .env\n@@@ -1 -1 +1,2 @@@\n- A=*\n++B=*\n  C=*\n"
    );
}

#[test]
fn no_part_of_a_file_shows_what_the_whole_file_covers() {
    let texts = [
        "# keys\nA=1\nPEM=\"-----BEGIN KEY-----\nMIIEvQIBADANBgkqhkiG9w0B\nab/cd+ef==\n\
         AbC9xQ==\n-----END KEY-----\"\n# after\nJSON='{\n  \"id\": \"x\",\n  \"k\": 5\n}' # end\n\
         NEW=\nexport B=two # note",
        // Closed right after the padding, by each quote, with others around.
        "A='x'\nK=\"\nab/cd+\nAbC9xQ=\"\nB=\"y\" # it's\nL='ab+c\nDeF8=' # don't\nC=`q\nr==`\nD=2",
        "J=\"{\\\"id\\\": 1,\nName: a\\\"b\nLast=c\" # \"d\"\nE=don't\nF=\"\"\nG=''",
    ];
    for text in texts {
        let whole = mask(text);
        let (lines, covered): (Vec<_>, Vec<_>) = (text.lines().collect(), whole.lines().collect());
        for from in 0..lines.len() {
            for to in from + 1..=lines.len() {
                let part = lines[from..to].join("\n");
                let shown = mask_fragment(&part);
                let expected = covered[from..to].join("\n");
                for ((own, one), other) in part.chars().zip(shown.chars()).zip(expected.chars()) {
                    assert!(
                        one == other || one != own,
                        "{from}..{to}:\n{part}\n\n{shown}"
                    );
                }
            }
        }
    }
    // What needs no covering is still read.
    let plain = "# ====\nNEW=\nB=2 # a\nC='x' # it's\nD=\"\"";
    let shown = "# ====\nNEW=\nB=* # a\nC=*** # it's\nD=**";
    assert_eq!(mask_fragment(plain), shown);
}
