//! What of a `.env` file may be read while its values are hidden.
use std::path::Path;

use pr00fview_core::domain::dotenv::{is_dotenv, mask, mask_patch};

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
