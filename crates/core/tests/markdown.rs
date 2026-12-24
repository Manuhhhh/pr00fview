//! Where the links of a Markdown document lead, and which files are one.
use pr00fview_core::domain::markdown::{
    Block, Destination, Prose, destination, fence_suffix, heading_at, is_markdown,
};
use std::path::Path;

#[test]
fn markdown_files_are_known_by_their_suffix() {
    for name in ["README.md", "docs/a.markdown", "NOTES.MD"] {
        assert!(is_markdown(Path::new(name)), "{name}");
    }
    for name in ["md", ".md", "a.mdx", "a.rs", "README"] {
        assert!(!is_markdown(Path::new(name)), "{name}");
    }
}

#[test]
fn links_lead_to_the_web_a_heading_or_a_file_of_the_workspace() {
    let from = |address| destination(address, Path::new("docs/guide.md"));
    let file = |path: &str| Some(Destination::File(path.into()));
    assert_eq!(
        from("https://a.b/c#d"),
        Some(Destination::Web("https://a.b/c#d".into()))
    );
    assert_eq!(
        from("mailto:a@b.c"),
        Some(Destination::Web("mailto:a@b.c".into()))
    );
    assert_eq!(
        from("#el-t%C3%ADtulo"),
        Some(Destination::Heading("el-título".into()))
    );
    assert_eq!(from("other.md#part"), file("docs/other.md"));
    assert_eq!(from("../src/a%20b.rs"), file("src/a b.rs"));
    assert_eq!(from("/README.md"), file("README.md"));
    assert_eq!(from("./x%zz.md"), file("docs/x%zz.md"));
}

#[test]
fn links_out_of_the_workspace_or_to_other_schemes_lead_nowhere() {
    for address in [
        "../../secret",
        "/../secret",
        "%2e%2e/%2e%2e/secret",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,x",
        "//host/x",
        "",
    ] {
        assert_eq!(
            destination(address, Path::new("docs/guide.md")),
            None,
            "{address}"
        );
    }
}

#[test]
fn headings_are_found_by_the_name_github_gives_them() {
    let heading = |text: &str| Block::Heading {
        level: 2,
        text: Prose {
            text: text.into(),
            ..Prose::default()
        },
    };
    let blocks = [
        heading("Set up: `it`!"),
        Block::Rule,
        heading("Año_1"),
        heading("Set up it"),
    ];
    assert_eq!(heading_at(&blocks, "set-up-it"), Some(0));
    assert_eq!(heading_at(&blocks, "año_1"), Some(2));
    assert_eq!(heading_at(&blocks, "set-up-it-1"), Some(3));
    assert_eq!(heading_at(&blocks, "missing"), None);
}

#[test]
fn fences_name_their_language_in_more_ways_than_its_suffix() {
    assert_eq!(fence_suffix("Rust"), "rs");
    assert_eq!(fence_suffix("bash"), "sh");
    assert_eq!(fence_suffix("powershell"), "ps1");
    assert_eq!(fence_suffix("batch"), "bat");
    assert_eq!(fence_suffix("toml"), "toml");
}
