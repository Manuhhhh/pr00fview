//! The integrations that ship with Pr00fview, declared as extensions.
use verify_core::external;

#[test]
fn every_built_in_integration_is_declared_under_the_id_it_already_uses() {
    let declared: Vec<_> = external::natives()
        .into_iter()
        .map(|n| (n.id, n.name, n.category, n.suffixes.join(" ")))
        .collect();
    let expected = [
        ("vitest", "Vitest", "tests", ""),
        ("tla-ts", "TLA-ts", "properties", ""),
        ("lean", "Lean", "catalog", ".lean"),
        ("aeneas-lean", "Aeneas + Lean", "contracts", ".rs .lean"),
        ("rust", "Rust", "coloring", ".rs"),
        ("rust-tests", "Rust tests", "tests", ""),
        ("cargo", "Cargo", "compiler", ""),
        ("flint", "Flint", "compiler", ""),
        ("blood", "Blood", "coloring", ".blood"),
        ("blood-contracts", "Blood effects", "effects", ""),
        (
            "blood-refinements",
            "Blood refinement types",
            "refinements",
            "",
        ),
        ("blood-tests", "Blood tests", "tests", ""),
        ("bun", "Bun", "tests", ""),
        (
            "typescript",
            "TypeScript",
            "coloring",
            ".ts .mts .cts .js .mjs .cjs",
        ),
        ("react", "React", "coloring", ".tsx .jsx"),
        ("angular", "Angular", "coloring", ".html"),
        ("lean-coloring", "Lean coloring", "coloring", ".lean"),
        ("dotenv", ".env", "coloring", ".env"),
        ("docker", "Docker", "coloring", "Dockerfile"),
        ("markdown", "Markdown", "viewer", ".md .markdown"),
        (
            "media",
            "Media",
            "viewer",
            ".png .jpg .jpeg .gif .webp .bmp .mp4 .webm .mkv .mov .avi .svg",
        ),
        ("sql", "SQL", "panel", ""),
        ("file-icons", "File icons", "icons", ""),
        ("monochrome", "Monochrome", "palette", ""),
        ("themes", "Themes", "palette", ""),
    ];
    assert_eq!(
        declared,
        expected.map(|(i, n, c, s)| (i.into(), n.into(), c.into(), s.into()))
    );
}

#[test]
fn a_folder_copied_from_a_native_manifest_is_not_installed() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["lean", "rust", "vitest"] {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../extensions/native/{name}/pr00fview-extension.json"
        ));
        std::fs::copy(source, folder.path().join("pr00fview-extension.json")).unwrap();
        assert!(external::install(folder.path(), &folder.path().join("to")).is_err());
    }
}
