//! Icon extensions loaded through the public adapter API, on disposable folders.
use std::{fs, os::unix::fs::symlink, path::Path};

use pr00fview_core::domain::icons::IconKind;
use tempfile::TempDir;
use verify_core::{
    highlight::install,
    icons::{MAX_ICON_BYTES, MAX_ICON_SIDE, load},
};

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"/>"#;

fn put(dir: &Path, name: &str, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(name), bytes).unwrap();
}

/// A PNG signature and header: enough to state a size.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes
}

#[test]
fn declared_svg_and_png_icons_load_and_the_later_folder_wins() {
    let tmp = TempDir::new().unwrap();
    let a = tmp.path().join("a");
    put(&a, "one.svg", SVG);
    put(
        &a,
        "icons.json",
        r#"{"icons":{"Makefile":"one.svg","nix":"one.svg"}}"#,
    );
    let b = tmp.path().join("b");
    put(&b, "two.PNG", png(32, 32));
    put(&b, "icons.json", r#"{"icons":{"nix":"two.PNG"}}"#);
    let (icons, problems) = load(Some(tmp.path()));
    assert!(problems.is_empty(), "{problems:?}");
    let make = icons.find("Makefile".as_ref()).unwrap();
    assert_eq!(
        (make.kind, make.bytes.as_slice()),
        (IconKind::Svg, SVG.as_bytes())
    );
    assert_eq!(icons.find("x.nix".as_ref()).unwrap().kind, IconKind::Png);
}

#[test]
fn bad_icons_are_reported_and_the_rest_still_load() {
    let tmp = TempDir::new().unwrap();
    put(tmp.path(), "outside.svg", SVG);
    put(&tmp.path().join("broken"), "icons.json", "{");
    let ext = tmp.path().join("mixed");
    put(&ext, "good.svg", SVG);
    put(&ext, "big.svg", vec![b' '; MAX_ICON_BYTES as usize + 1]);
    put(&ext, "wide.png", png(MAX_ICON_SIDE + 1, 1));
    put(&ext, "fake.png", "not a png");
    put(&ext, "picture.gif", "GIF89a");
    symlink(ext.join("good.svg"), ext.join("link.svg")).unwrap();
    put(
        &ext,
        "icons.json",
        r#"{"icons":{"ok":"good.svg","up":"../outside.svg","gone":"no.svg","big":"big.svg",
            "wide":"wide.png","fake":"fake.png","gif":"picture.gif","link":"link.svg","n":1}}"#,
    );
    let (icons, problems) = load(Some(tmp.path()));
    assert!(icons.find("a.ok".as_ref()).is_some());
    for bad in ["up", "gone", "big", "wide", "fake", "gif", "link", "n"] {
        assert!(icons.find(format!("a.{bad}").as_ref()).is_none(), "{bad}");
    }
    assert_eq!(problems.len(), 9, "{problems:#?}");
}

#[test]
fn without_a_directory_there_are_no_icons_and_no_problems() {
    let tmp = TempDir::new().unwrap();
    for dir in [None, Some(tmp.path().join("absent"))] {
        let (icons, problems) = load(dir.as_deref());
        assert!(icons.find("lib.rs".as_ref()).is_none());
        assert!(problems.is_empty());
    }
}

#[test]
fn a_folder_with_only_icons_can_be_installed() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("icons-only");
    put(&source, "icons.json", r#"{"icons":{"nix":"one.svg"}}"#);
    put(&source, "one.svg", SVG);
    let ext = tmp.path().join("ext");
    install(&source, &ext).unwrap();
    assert!(load(Some(&ext)).0.find("a.nix".as_ref()).is_some());
}

#[test]
fn the_file_icons_shipped_in_the_repository_load_without_problems() {
    let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions");
    let (icons, problems) = verify_core::icons::load(Some(&shipped));
    assert_eq!(problems, Vec::<String>::new());
    for name in [
        "a.txt",
        "README.md",
        "setup.exe",
        ".env",
        "LICENSE-MIT",
        "Makefile",
    ] {
        assert!(icons.find(std::path::Path::new(name)).is_some(), "{name}");
    }
}
