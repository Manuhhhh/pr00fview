use pr00fview_core::domain::pointed::{Pointed, links, pointed};

/// What a click on the first cell of `needle` finds.
fn at(line: &str, needle: &str) -> Option<Pointed> {
    let column = line[..line.find(needle).unwrap()].chars().count();
    pointed(&line.chars().collect::<Vec<_>>(), column)
}

fn url(url: &str) -> Option<Pointed> {
    Some(Pointed::Url(url.into()))
}

fn path(path: &str, line: Option<usize>) -> Option<Pointed> {
    Some(Pointed::Path {
        path: path.into(),
        line,
    })
}

#[test]
fn a_url_is_found_without_the_punctuation_around_it() {
    let line = "see (https://example.com/a_(b)?q=1), now.";
    assert_eq!(at(line, "example"), url("https://example.com/a_(b)?q=1"));
    assert_eq!(at("url=http://x.dev/.", "url"), url("http://x.dev/"));
}

#[test]
fn a_path_is_found_with_the_line_it_names() {
    assert_eq!(
        at("  --> src/ui/mod.rs:12:5", "ui"),
        path("src/ui/mod.rs", Some(12))
    );
    assert_eq!(
        at(r"error: C:\a\b.rs:12:5.", "b.rs"),
        path(r"C:\a\b.rs", Some(12))
    );
    assert_eq!(at("open '~/a/b.txt':", "a/b"), path("~/a/b.txt", None));
    assert_eq!(at("at Cargo.toml.", "Cargo"), path("Cargo.toml", None));
}

#[test]
fn nothing_is_found_on_blank_cells_or_past_the_line() {
    assert_eq!(at("a  b", " "), None);
    assert_eq!(pointed(&['a'], 7), None);
}

#[test]
fn every_link_of_a_line_says_which_cells_it_takes() {
    // Wide characters take two cells.
    let line = "漢\0 (src/a.rs:3:1), --out=b.txt 'c 漢\0.md' https://x.dev/.";
    let cells: Vec<char> = line.chars().collect();
    let found: Vec<(String, Pointed)> = links(&cells)
        .into_iter()
        .map(|(at, pointed)| (cells[at].iter().collect(), pointed))
        .collect();
    let expected = [
        ("漢\0", path("漢", None)),
        ("src/a.rs:3:1", path("src/a.rs", Some(3))),
        ("b.txt", path("b.txt", None)),
        ("c", path("c", None)),
        ("漢\0.md", path("漢.md", None)),
        ("https://x.dev/", url("https://x.dev/")),
    ];
    assert_eq!(
        found,
        expected.map(|(cells, found)| (cells.to_owned(), found.unwrap()))
    );
    assert!(links(&[' ', '|']).is_empty());
}
