//! Icon extensions loaded through the public adapter API, on disposable folders.
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::{fs, path::Path};

use pr00fview_core::domain::icons::{Art, IconImage, IconKind};
use tempfile::TempDir;
use verify_core::{
    highlight::install,
    icons::{MAX_ICON_BYTES, MAX_ICON_SIDE, load},
};

fn image(art: &Art) -> &IconImage {
    match art {
        Art::Image(image) => image,
        Art::Label { text, .. } => panic!("a label: {text}"),
    }
}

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
    let make = image(icons.files.find("Makefile".as_ref()).unwrap());
    assert_eq!(
        (make.kind, make.bytes.as_slice()),
        (IconKind::Svg, SVG.as_bytes())
    );
    let nix = icons.files.find("x.nix".as_ref()).unwrap();
    assert_eq!(image(nix).kind, IconKind::Png);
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
    // Without it, the name leads to nothing, which is refused too.
    #[cfg(unix)]
    symlink(ext.join("good.svg"), ext.join("link.svg")).unwrap();
    put(
        &ext,
        "icons.json",
        r#"{"icons":{"ok":"good.svg","up":"../outside.svg","gone":"no.svg","big":"big.svg",
            "wide":"wide.png","fake":"fake.png","gif":"picture.gif","link":"link.svg","n":1}}"#,
    );
    let (icons, problems) = load(Some(tmp.path()));
    assert!(icons.files.find("a.ok".as_ref()).is_some());
    for bad in ["up", "gone", "big", "wide", "fake", "gif", "link", "n"] {
        assert!(
            icons.files.find(format!("a.{bad}").as_ref()).is_none(),
            "{bad}"
        );
    }
    assert_eq!(problems.len(), 9, "{problems:#?}");
}

#[test]
fn without_a_directory_there_are_no_icons_and_no_problems() {
    let tmp = TempDir::new().unwrap();
    for dir in [None, Some(tmp.path().join("absent"))] {
        let (icons, problems) = load(dir.as_deref());
        assert!(icons.files.find("lib.rs".as_ref()).is_none());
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
    assert!(load(Some(&ext)).0.files.find("a.nix".as_ref()).is_some());
}

#[test]
fn folders_and_labels_can_be_declared_and_a_bad_label_is_reported() {
    let tmp = TempDir::new().unwrap();
    let ext = tmp.path().join("labels");
    put(&ext, "store.svg", SVG);
    put(
        &ext,
        "icons.json",
        r##"{"folders":{".store":"store.svg"},
            "icons":{"nix":{"label":"Nx","background":"#102030","color":"#ffffff"},
                     "bad":{"label":"Long label","background":"#102030","color":"#ffffff"}}}"##,
    );
    let (icons, problems) = load(Some(tmp.path()));
    assert!(icons.folders.named(".store").is_some());
    assert!(matches!(
        icons.files.find("a.nix".as_ref()).map(|a| &**a),
        Some(Art::Label {
            background: 0x102030,
            ..
        })
    ));
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn an_extension_left_out_brings_no_icons_and_keeps_its_logo() {
    let tmp = TempDir::new().unwrap();
    for (folder, suffix) in [("a", "aaa"), ("b", "bbb")] {
        let folder = tmp.path().join(folder);
        put(&folder, "one.svg", SVG);
        let icons = format!(r#"{{"logo":"one.svg","icons":{{"{suffix}":"one.svg"}}}}"#);
        put(&folder, "icons.json", icons);
    }
    let off = ["b".to_owned()].into();
    let (icons, problems) = verify_core::icons::load_without(Some(tmp.path()), &off);
    assert!(problems.is_empty(), "{problems:?}");
    let has = |name: &str| icons.files.find(name.as_ref()).is_some();
    assert!(has("x.aaa") && !has("x.bbb"));
    assert_eq!(verify_core::icons::logos(Some(tmp.path())).0.len(), 2);
}

#[test]
fn an_extension_shows_the_logo_beside_it_even_without_icons_of_files() {
    let tmp = TempDir::new().unwrap();
    put(&tmp.path().join("panel"), "logo.svg", SVG);
    put(
        &tmp.path().join("panel"),
        "icons.json",
        r#"{"logo":"logo.svg"}"#,
    );
    put(
        &tmp.path().join("bad"),
        "icons.json",
        r#"{"logo":"../logo.svg"}"#,
    );
    put(&tmp.path().join("none"), "icons.json", r#"{"icons":{}}"#);
    let (logos, problems) = verify_core::icons::logos(Some(tmp.path()));
    assert_eq!(logos.keys().collect::<Vec<_>>(), ["panel"]);
    assert!(matches!(&*logos["panel"], Art::Image(_)));
    assert_eq!(problems.len(), 1, "{problems:?}");
    // What cannot be read is told: a program's folder is read nowhere else.
    put(
        &tmp.path().join("bad"),
        "icons.json",
        r#"{"logo":"logo.svg""#,
    );
    let (logos, problems) = verify_core::icons::logos(Some(tmp.path()));
    assert_eq!((logos.len(), problems.len()), (1, 1), "{problems:?}");
    assert!(problems[0].contains("bad"), "{problems:?}");
}

#[test]
fn every_built_in_declaration_reads_whole() {
    let shipped = verify_core::icons::built_in();
    for (id, set) in &shipped {
        assert!(set.logo.is_some() || set.logo_of.is_some(), "{id}");
        if [
            "themes",
            "monochrome",
            "file-icons",
            "dotenv",
            "docker",
            "markdown",
            "media",
            "sql",
            "flint",
        ]
        .contains(id)
        {
            assert!(matches!(set.logo.as_deref(), Some(Art::Image(_))), "{id}");
        }
    }
    let has = |owner: &str, name: &str| {
        let set = &shipped.iter().find(|(id, _)| *id == owner).unwrap().1;
        set.files.find(name.as_ref()).is_some()
    };
    for (owner, name) in [
        ("rust", "a.rs"),
        ("flint", "flint"),
        ("typescript", "a.js"),
        ("react", "a.jsx"),
        ("react", "a.tsx"),
        ("angular", "angular.json"),
        ("angular", "app.component.html"),
        ("angular", "app.service.ts"),
        ("blood", "a.blood"),
        ("lean-coloring", "a.lean"),
        ("dotenv", ".env"),
        ("dotenv", "prod.env"),
        ("dotenv", ".env.example"),
        ("dotenv", ".env.staging"),
        ("dotenv", "env.template"),
        ("dotenv", ".envrc"),
        ("file-icons", "Dockerfile"),
        ("file-icons", "Dockerfile.dev"),
        ("file-icons", "api.dockerfile"),
        ("file-icons", "a.toml"),
        ("file-icons", "a.sh"),
        ("file-icons", "README.md"),
        ("file-icons", "LICENSE-MIT"),
    ] {
        assert!(has(owner, name), "{owner} {name}");
    }
    for (owner, folder) in [
        ("rust", "target"),
        ("typescript", "node_modules"),
        ("blood", ".blood"),
        ("lean-coloring", ".lake"),
        ("file-icons", "dist"),
        ("file-icons", "build"),
    ] {
        let set = &shipped.iter().find(|(id, _)| *id == owner).unwrap().1;
        assert!(set.folders.named(folder).is_some(), "{owner} {folder}");
    }
}
