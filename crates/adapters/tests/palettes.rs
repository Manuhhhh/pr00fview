//! Palette extensions loaded through the public adapter API, on disposable folders.
use std::{fs, path::Path};

use tempfile::TempDir;
use verify_core::{
    highlight::install,
    palettes::{all, load},
};

fn put(dir: &Path, text: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("palettes.json"), text).unwrap();
}

#[test]
fn declared_palettes_load_sorted_and_the_later_folder_wins() {
    let tmp = TempDir::new().unwrap();
    put(
        &tmp.path().join("a"),
        r##"{"palettes":{"Zen":{"ui.page":"#000000"},"Day":{"ui.page":"ffffff"}}}"##,
    );
    put(
        &tmp.path().join("b"),
        r#"{"palettes":{"Zen":{"ui.page":"111111"}}}"#,
    );
    let (palettes, problems) = load(Some(tmp.path()));
    assert!(problems.is_empty(), "{problems:?}");
    let names: Vec<&str> = palettes.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Day", "Zen"]);
    assert_eq!(
        palettes[1].colors,
        [("ui.page".to_string(), "111111".to_string())]
    );
}

#[test]
fn an_extension_left_out_brings_no_palettes() {
    let tmp = TempDir::new().unwrap();
    for (folder, name) in [("a", "Kept one"), ("b", "Left out")] {
        let text = format!(r#"{{"palettes":{{"{name}":{{"ui.page":"111111"}}}}}}"#);
        put(&tmp.path().join(folder), &text);
    }
    let off = ["b".to_owned()].into();
    let (palettes, _) = verify_core::palettes::all_without(Some(tmp.path()), &off);
    let has = |name: &str| palettes.iter().any(|p| p.name == name);
    assert!(has("Kept one") && !has("Left out"));
}

#[test]
fn bad_palettes_are_reported_and_the_rest_still_load() {
    let tmp = TempDir::new().unwrap();
    put(&tmp.path().join("broken"), "{");
    put(&tmp.path().join("empty"), "{}");
    put(
        &tmp.path().join("mixed"),
        r#"{"palettes":{"Ok":{"ui.page":"000000","ui.text":7},"":{},"List":[]}}"#,
    );
    let (palettes, problems) = load(Some(tmp.path()));
    assert_eq!(palettes.len(), 1);
    assert_eq!(palettes[0].colors.len(), 1);
    assert_eq!(problems.len(), 5, "{problems:#?}");
    assert!(load(None).0.is_empty() && load(None).1.is_empty());
}

#[test]
fn a_folder_with_only_palettes_can_be_installed() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("colors");
    put(&source, r#"{"palettes":{"One":{}}}"#);
    let ext = tmp.path().join("ext");
    install(&source, &ext).unwrap();
    assert_eq!(load(Some(&ext)).0.len(), 1);
}

#[test]
fn built_in_themes_are_always_offered_and_an_installed_name_replaces_one() {
    let names = |palettes: &[pr00fview_core::domain::palette::Palette]| {
        palettes.iter().map(|p| p.name.clone()).collect::<Vec<_>>()
    };
    let (palettes, problems) = all(None);
    assert!(problems.is_empty(), "{problems:?}");
    let built_in = [
        "Blood", "Dawn", "Ember", "Espresso", "Glacier", "Linen", "Moss", "Ocean", "Paper", "Plum",
        "Sage", "Sky",
    ];
    assert_eq!(names(&palettes), built_in);

    let tmp = TempDir::new().unwrap();
    put(
        &tmp.path().join("mine"),
        r#"{"palettes":{"Ocean":{"ui.page":"111111"},"Zen":{}}}"#,
    );
    let (palettes, _) = all(Some(tmp.path()));
    let mut with_mine = built_in.to_vec();
    with_mine.push("Zen");
    assert_eq!(names(&palettes), with_mine);
    let ocean = palettes.iter().find(|p| p.name == "Ocean").unwrap();
    assert_eq!(
        ocean.colors,
        [("ui.page".to_string(), "111111".to_string())]
    );
}

#[test]
fn the_built_in_light_themes_are_readable_and_distinct() {
    let luminance = |color: &str| {
        let value = u32::from_str_radix(color, 16).unwrap();
        let channel = |shift: u32| {
            let c = ((value >> shift) & 0xff) as f64 / 255.;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    };
    let (palettes, _) = all(None);
    let mut pages = Vec::new();
    for name in ["Linen", "Paper", "Dawn", "Sky", "Sage"] {
        let palette = palettes.iter().find(|p| p.name == name).unwrap();
        let color = |key: &str| {
            let found = palette.colors.iter().find(|c| c.0 == key);
            found
                .unwrap_or_else(|| panic!("{name}: no {key}"))
                .1
                .as_str()
        };
        let page = luminance(color("ui.page"));
        assert!(page > 0.8, "{name} is not light");
        pages.push(color("ui.page"));
        let ansi = (1..=15).map(|n| format!("terminal.ansi{n}"));
        let text = palette.colors.iter().map(|c| c.0.clone());
        let text = text.filter(|key| key.starts_with("editor.syntax."));
        let interface = ["text", "muted", "green", "amber", "red", "blue", "slate"];
        let interface = interface.iter().map(|role| format!("ui.{role}"));
        for key in ansi.chain(text).chain(interface) {
            let ratio = (page + 0.05) / (luminance(color(&key)) + 0.05);
            assert!(ratio >= 4.5, "{name}: {key} has contrast {ratio:.2}");
        }
    }
    pages.sort_unstable();
    pages.dedup();
    assert_eq!(pages.len(), 5);
}
