//! Palette extensions: a `palettes.json` at the top of an extension folder declares named
//! sets of colors. Anything broken is reported and skipped.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use pr00fview_core::domain::palette::Palette;
use serde_json::Value;

use crate::highlight::{folders_without, read_capped};

pub const MANIFEST: &str = "palettes.json";
/// Most palettes and most colors of one palette read from a manifest.
const MAX_ENTRIES: usize = 256;
/// The palettes of the built-in Themes extension.
const BUILT_IN: &str = include_str!("../../../extensions/native/themes/palettes.json");

/// The built-in palettes and those installed below `dir`, sorted by name, an installed one
/// replacing the built-in one of the same name, and what was ignored.
pub fn all(dir: Option<&Path>) -> (Vec<Palette>, Vec<String>) {
    all_without(dir, &BTreeSet::new())
}

/// [`all`], leaving out the extensions whose folder is in `off`.
pub fn all_without(dir: Option<&Path>, off: &BTreeSet<String>) -> (Vec<Palette>, Vec<String>) {
    let mut found = BTreeMap::new();
    let mut problems = Vec::new();
    add(
        &mut found,
        &mut problems,
        "built-in themes",
        Ok(BUILT_IN.into()),
    );
    let (installed, ignored) = load_from(folders_without(dir, off));
    found.extend(installed.into_iter().map(|p| (p.name.clone(), p)));
    problems.extend(ignored);
    (found.into_values().collect(), problems)
}

/// The palettes of every extension below `dir`, sorted by name, later folders winning, and
/// what was ignored.
pub fn load(dir: Option<&Path>) -> (Vec<Palette>, Vec<String>) {
    load_from(folders_without(dir, &BTreeSet::new()))
}

fn load_from(folders: Vec<PathBuf>) -> (Vec<Palette>, Vec<String>) {
    let mut found = BTreeMap::new();
    let mut problems = Vec::new();
    for folder in folders {
        let manifest = folder.join(MANIFEST);
        if !fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let shown = manifest.display().to_string();
        add(&mut found, &mut problems, &shown, read_capped(&manifest));
    }
    (found.into_values().collect(), problems)
}

/// Adds the palettes declared by `text`, the manifest shown as `shown`.
fn add(
    found: &mut BTreeMap<String, Palette>,
    problems: &mut Vec<String>,
    shown: &str,
    text: Result<String, String>,
) {
    let value =
        text.and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()));
    let palettes = match value {
        Ok(value) => value.get("palettes").and_then(Value::as_object).cloned(),
        Err(e) => {
            problems.push(format!("{shown}: {e}"));
            return;
        }
    };
    let Some(palettes) = palettes.filter(|p| p.len() <= MAX_ENTRIES) else {
        problems.push(format!(
            "{shown}: no \"palettes\" object of at most {MAX_ENTRIES}"
        ));
        return;
    };
    for (name, colors) in palettes {
        // The name is stored on one line.
        let named = !name.trim().is_empty() && !name.contains(char::is_control);
        let Some(colors) = colors
            .as_object()
            .filter(|c| named && c.len() <= MAX_ENTRIES)
        else {
            problems.push(format!("{shown}: {name:?} is not a palette"));
            continue;
        };
        let mut kept = Vec::new();
        for (key, color) in colors {
            match color.as_str() {
                Some(color) => kept.push((key.clone(), color.to_owned())),
                None => problems.push(format!("{shown}: {name}: {key} is not a color")),
            }
        }
        found.insert(name.clone(), Palette { name, colors: kept });
    }
}
