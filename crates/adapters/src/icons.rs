//! Icon extensions: an `icons.json` at the top of an extension folder maps whole file names
//! or suffixes to SVG or PNG files beside it.
//! Anything broken is reported and skipped; the file keeps its built-in icon.
use std::{ffi::OsStr, fs, path::Path, sync::Arc};

use pr00fview_core::domain::icons::{IconImage, IconKind, Icons};
use serde_json::Value;

use crate::highlight::{extension_folders, read_capped};

pub const MANIFEST: &str = "icons.json";
/// Largest icon file; many are loaded at startup.
pub const MAX_ICON_BYTES: u64 = 64 * 1024;
/// Longest side of a PNG icon.
pub const MAX_ICON_SIDE: u32 = 512;
/// Most entries read from one manifest.
const MAX_ENTRIES: usize = 1024;

/// The icons of every extension below `dir`, later folders winning, and what was ignored.
pub fn load(dir: Option<&Path>) -> (Icons<Arc<IconImage>>, Vec<String>) {
    let mut found = Vec::new();
    let mut problems = Vec::new();
    for folder in dir.map(extension_folders).unwrap_or_default() {
        let manifest = folder.join(MANIFEST);
        if !fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let entries = read_capped(&manifest).and_then(|text| {
            let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            match value.get("icons").and_then(Value::as_object) {
                Some(icons) if icons.len() <= MAX_ENTRIES => Ok(icons.clone()),
                Some(_) => Err(format!("more than {MAX_ENTRIES} icons")),
                None => Err("no \"icons\" object".into()),
            }
        });
        let entries = match entries {
            Ok(entries) => entries,
            Err(e) => {
                problems.push(format!("{}: {e}", manifest.display()));
                continue;
            }
        };
        for (key, file) in entries {
            match read_icon(&folder, &file) {
                Ok(icon) => found.push((key, Arc::new(icon))),
                Err(e) => problems.push(format!("{}: {key}: {e}", manifest.display())),
            }
        }
    }
    (found.into_iter().collect(), problems)
}

/// A regular file directly inside `folder`, small enough and of a supported kind.
fn read_icon(folder: &Path, file: &Value) -> Result<IconImage, String> {
    let name = file.as_str().ok_or("not a file name")?;
    if Path::new(name).file_name() != Some(OsStr::new(name)) {
        return Err(format!("{name} is not a file in the extension folder"));
    }
    let path = folder.join(name);
    let found = fs::symlink_metadata(&path).map_err(|e| format!("{name}: {e}"))?;
    if !found.is_file() {
        return Err(format!("{name} is not a regular file"));
    }
    if found.len() > MAX_ICON_BYTES {
        return Err(format!("{name} is larger than {MAX_ICON_BYTES} bytes"));
    }
    let kind = match path
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("svg") => IconKind::Svg,
        Some("png") => IconKind::Png,
        _ => return Err(format!("{name} is not an .svg or .png file")),
    };
    let bytes = fs::read(&path).map_err(|e| format!("{name}: {e}"))?;
    if kind == IconKind::Png && !png_fits(&bytes) {
        return Err(format!(
            "{name} is not a PNG of at most {MAX_ICON_SIDE} pixels"
        ));
    }
    Ok(IconImage { kind, bytes })
}

/// The size a PNG states in its header, checked before anything decodes it.
fn png_fits(bytes: &[u8]) -> bool {
    let side = |at: usize| {
        let found = bytes.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_be_bytes(found))
    };
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && [side(16), side(20)]
            .iter()
            .all(|side| side.is_some_and(|s| (1..=MAX_ICON_SIDE).contains(&s)))
}
