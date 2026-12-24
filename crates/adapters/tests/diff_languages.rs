//! The languages a diff usually holds must come out colored without any installed extension.

use pr00fview_core::ports::highlight::Highlighter;
use std::collections::HashSet;
use verify_core::highlight::SyntectHighlighter;

#[test]
fn common_project_files_are_colored() {
    let highlighter = SyntectHighlighter::new(None);
    let plain: Vec<&str> = [
        ("rs", "fn main() { let a = \"b\"; } // c\n"),
        ("lean", "theorem t (n : Nat) : n = n := by rfl -- c\n"),
        ("toml", "# c\n[package]\nname = \"a\"\nedition = 2024\n"),
        ("sh", "# c\nif true; then echo \"a\"; fi\n"),
        ("bash", "# c\nif true; then echo \"a\"; fi\n"),
        ("bat", "@echo off\nREM c\nset A=b\n"),
        ("ps1", "# c\n$a = \"b\"\n"),
        ("iss", "; c\n[Setup]\nAppName=a\n"),
        ("ts", "const a: string = \"b\"; // c\n"),
        ("tsx", "const a = <b c=\"d\">{1}</b>; // e\n"),
        ("md", "# Title\n\nSome `code` and **bold**.\n"),
        ("json", "{\"a\": [1, true, \"b\"]}\n"),
        ("yaml", "# c\na: \"b\"\nd: 1\n"),
        ("js", "const a = \"b\"; // c\n"),
        ("py", "def a():\n    return \"b\"  # c\n"),
    ]
    .into_iter()
    .filter(|(extension, text)| {
        let colors: HashSet<_> = highlighter
            .highlight(extension, text)
            .iter()
            .flatten()
            .map(|span| span.color)
            .collect();
        colors.len() < 2
    })
    .map(|(extension, _)| extension)
    .collect();

    assert_eq!(plain, [""; 0], "shown without colors");
}
