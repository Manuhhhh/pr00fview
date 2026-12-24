//! Which files are licenses in plain text, and the page they make.
use pr00fview_core::domain::{
    license::{blocks, is_license},
    markdown::Block,
};
use std::path::Path;

/// Each block in a line: `# ` before a heading and `---` for a rule.
fn shown(text: &str) -> Vec<String> {
    blocks(text)
        .into_iter()
        .map(|block| match block {
            Block::Heading { text, .. } => format!("# {}", text.text),
            Block::Paragraph(text) => text.text,
            Block::Rule => "---".into(),
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn licenses_are_known_by_their_name() {
    for name in [
        "LICENSE",
        "a/LICENSE-MIT",
        "LICENSE.txt",
        "license",
        "LICENCE",
        "COPYING",
        "COPYING.LESSER",
        "LICENSE-APACHE-2.0",
        "LICENSE_1_0.txt",
        "UNLICENSE",
        "LICENSE.MIT",
    ] {
        assert!(is_license(Path::new(name)), "{name}");
    }
    for name in [
        "LICENSE.md",
        "license.rs",
        "license.svg",
        "LICENSES",
        "licensed",
        "LICENSE.",
        "MY-LICENSE",
        "README",
        "license/a",
        "license-check.sh",
    ] {
        assert!(!is_license(Path::new(name)), "{name}");
    }
}

#[test]
fn the_lines_of_a_paragraph_are_joined_and_those_ended_on_purpose_are_not() {
    let text = "\u{feff}MIT License\r\n\r\nCopyright (c) 2026 A\r\nCopyright (c) 2026 B\r\n\r\n\
        Permission is hereby granted, free of charge, to any person obtaining a copy\r\n\
        of this software.\r\n";
    assert_eq!(
        shown(text),
        [
            "# MIT License",
            "Copyright (c) 2026 A\nCopyright (c) 2026 B",
            "Permission is hereby granted, free of charge, to any person obtaining a copy of this software.",
        ]
    );
}

#[test]
fn a_centered_title_items_and_rules_stay_apart() {
    let text = "                                 Apache License
                           Version 2.0, January 2004
                        http://www.apache.org/licenses/

   1. Definitions.

      \"License\" shall mean the terms and conditions for use, reproduction,
      and distribution, version
      2.0 of them.
      (a) You must give any other recipients of the Work a copy of it, and more
      * Redistributions of source code
   ----
";
    assert_eq!(
        shown(text),
        [
            "# Apache License",
            "Version 2.0, January 2004\nhttp://www.apache.org/licenses/",
            "1. Definitions.",
            "\"License\" shall mean the terms and conditions for use, reproduction, and distribution, version\n2.0 of them.",
            "(a) You must give any other recipients of the Work a copy of it, and more",
            "* Redistributions of source code",
            "---",
        ]
    );
}

#[test]
fn a_file_that_starts_with_its_holder_or_a_sentence_has_no_title() {
    assert_eq!(shown("Copyright 2026 A\n"), ["Copyright 2026 A"]);
    assert_eq!(shown("All rights reserved.\n"), ["All rights reserved."]);
    assert!(shown(" \n\n").is_empty());
}

#[test]
fn addresses_are_links_without_what_surrounds_them() {
    let [Block::Paragraph(prose)] =
        &blocks("See <https://a.b/c>, http://ñ.d/. No http:// or https.")[..]
    else {
        panic!("one paragraph");
    };
    assert_eq!(prose.links, ["https://a.b/c", "http://ñ.d/"]);
    let marked: Vec<_> = prose
        .runs
        .iter()
        .map(|r| &prose.text[r.range.clone()])
        .collect();
    assert_eq!(marked, prose.links);
}
