//! Palette extensions: a `palettes.json` at the top of an extension folder declares named
//! sets of colors. Anything broken is reported and skipped.
use std::{collections::BTreeMap, fs, path::Path};

use pr00fview_core::domain::palette::Palette;
use serde_json::Value;

use crate::highlight::{extension_folders, read_capped};

pub const MANIFEST: &str = "palettes.json";
/// Most palettes and most colors of one palette read from a manifest.
const MAX_ENTRIES: usize = 256;

/// The palettes of every extension below `dir`, sorted by name, later folders winning, and
/// what was ignored.
pub fn load(dir: Option<&Path>) -> (Vec<Palette>, Vec<String>) {
    let mut found = BTreeMap::new();
    let mut problems = Vec::new();
    for folder in dir.map(extension_folders).unwrap_or_default() {
        let manifest = folder.join(MANIFEST);
        if !fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let shown = manifest.display();
        let value = read_capped(&manifest)
            .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()));
        let palettes = match value {
            Ok(value) => value.get("palettes").and_then(Value::as_object).cloned(),
            Err(e) => {
                problems.push(format!("{shown}: {e}"));
                continue;
            }
        };
        let Some(palettes) = palettes.filter(|p| p.len() <= MAX_ENTRIES) else {
            problems.push(format!(
                "{shown}: no \"palettes\" object of at most {MAX_ENTRIES}"
            ));
            continue;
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
    (found.into_values().collect(), problems)
}
