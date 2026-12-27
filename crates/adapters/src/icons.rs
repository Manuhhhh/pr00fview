//! Icon declarations: an `icons.json` in an extension folder, built-in or installed, maps
//! whole file names or suffixes (`icons`) and folder names (`folders`) to an SVG or PNG file
//! beside it, or to a `{"label", "background", "color"}` square. Its `logo` marks the
//! extension in the list. Anything broken is reported and skipped.
use std::{
    collections::{BTreeSet, HashMap},
    ffi::OsStr,
    fs,
    path::Path,
    sync::Arc,
};

use pr00fview_core::domain::icons::{Art, IconImage, IconKind, IconSet};
use serde_json::{Map, Value};

use crate::highlight::{folders_without, read_capped};

pub const MANIFEST: &str = "icons.json";
/// Largest icon file; many are loaded at startup.
pub const MAX_ICON_BYTES: u64 = 64 * 1024;
/// Longest side of a PNG icon.
pub const MAX_ICON_SIDE: u32 = 512;
/// Most entries read from one manifest.
const MAX_ENTRIES: usize = 1024;
/// Longest text of a label icon.
const MAX_LABEL: usize = 3;

/// The icons of every extension below `dir`, later folders winning, and what was ignored.
pub fn load(dir: Option<&Path>) -> (IconSet, Vec<String>) {
    load_without(dir, &BTreeSet::new())
}

/// [`load`], leaving out the extensions whose folder is in `off`.
pub fn load_without(dir: Option<&Path>, off: &BTreeSet<String>) -> (IconSet, Vec<String>) {
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    let mut problems = Vec::new();
    for folder in folders_without(dir, off) {
        let manifest = folder.join(MANIFEST);
        if !fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let shown = manifest.display();
        let declared = read_capped(&manifest).and_then(|text| {
            let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let (icons, dirs) = (object(&value, "icons"), object(&value, "folders"));
            if icons.is_none() && dirs.is_none() {
                return Err("no \"icons\" object".into());
            }
            let (icons, dirs) = (icons.unwrap_or_default(), dirs.unwrap_or_default());
            if icons.len() + dirs.len() > MAX_ENTRIES {
                return Err(format!("more than {MAX_ENTRIES} icons"));
            }
            Ok((icons, dirs))
        });
        let (icons, dirs) = match declared {
            Ok(declared) => declared,
            Err(e) => {
                problems.push(format!("{shown}: {e}"));
                continue;
            }
        };
        for (entries, found) in [(icons, &mut files), (dirs, &mut folders)] {
            for (key, value) in entries {
                match art(&value, |name| read_icon(&folder, name)) {
                    Ok(icon) => found.push((key, Arc::new(icon))),
                    Err(e) => problems.push(format!("{shown}: {key}: {e}")),
                }
            }
        }
    }
    let set = IconSet {
        files: files.into_iter().collect(),
        folders: folders.into_iter().collect(),
        ..IconSet::default()
    };
    (set, problems)
}

/// The `logo` of every extension below `dir`, by its folder: it marks the extension in the
/// list, so one that is switched off keeps it. An `icons.json` with nothing else is enough.
pub fn logos(dir: Option<&Path>) -> (HashMap<String, Arc<Art>>, Vec<String>) {
    let (mut found, mut problems) = (HashMap::new(), Vec::new());
    for folder in folders_without(dir, &BTreeSet::new()) {
        let Some(name) = folder.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        match logo(&folder) {
            Ok(Some(logo)) => drop(found.insert(name.to_owned(), logo)),
            Ok(None) => {}
            Err(problem) => problems.push(problem),
        }
    }
    (found, problems)
}

/// The `logo` that the extension in `folder` declares, if any.
pub(crate) fn logo(folder: &Path) -> Result<Option<Arc<Art>>, String> {
    let manifest = folder.join(MANIFEST);
    if !fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file()) {
        return Ok(None);
    }
    let declared = read_capped(&manifest)
        .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()))
        .map_err(|e| format!("{}: {e}", manifest.display()))?;
    let Some(logo) = declared.get("logo") else {
        return Ok(None);
    };
    art(logo, |file| read_icon(folder, file))
        .map(|logo| Some(Arc::new(logo)))
        .map_err(|e| format!("{}: logo: {e}", manifest.display()))
}

macro_rules! built_in {
    ($id:literal $(, $file:literal)*) => {
        (
            $id,
            include_str!(concat!("../../../extensions/native/", $id, "/icons.json")),
            &[$((
                $file,
                include_bytes!(concat!("../../../extensions/native/", $id, "/", $file)).as_slice(),
            )),*] as &[(&str, &[u8])],
        )
    };
}

/// The icons each built-in extension ships, by its id.
pub fn built_in() -> Vec<(&'static str, IconSet)> {
    let shipped = [
        built_in!("rust", "logo.svg", "file.svg", "target.svg"),
        built_in!("rust-tests"),
        // Before the languages whose files they also claim.
        built_in!("react", "logo.svg"),
        built_in!("angular", "logo.svg"),
        built_in!("typescript", "logo.svg", "modules.svg"),
        built_in!("vitest", "logo.svg"),
        built_in!("bun", "logo.svg"),
        built_in!("blood", "logo.png", "store.svg"),
        built_in!("blood-tests"),
        built_in!("blood-contracts"),
        built_in!("blood-refinements"),
        built_in!("lean-coloring", "file.svg", "lake.svg"),
        built_in!("dotenv", "file.svg"),
        built_in!("docker", "logo.svg"),
        built_in!("markdown", "logo.svg"),
        built_in!("media", "logo.svg"),
        built_in!("sql", "logo.svg"),
        built_in!("lean"),
        built_in!("aeneas-lean"),
        built_in!("tla-ts"),
        built_in!("cargo"),
        built_in!("flint", "logo.svg"),
        built_in!("monochrome", "logo.svg"),
        built_in!("themes", "logo.svg"),
        built_in!(
            "file-icons",
            "archive.svg",
            "audio.svg",
            "build.svg",
            "container.svg",
            "database.svg",
            "document.svg",
            "executable.svg",
            "font.svg",
            "git.svg",
            "html.svg",
            "image.svg",
            "json.svg",
            "key.svg",
            "license.svg",
            "logo.svg",
            "markdown.svg",
            "output.svg",
            "pdf.svg",
            "settings.svg",
            "table.svg",
            "text.svg",
            "toml.svg",
            "video.svg"
        ),
    ];
    shipped
        .into_iter()
        .map(|(id, manifest, assets)| {
            let value: Value = serde_json::from_str(manifest).unwrap_or_default();
            let read = |name: &str| {
                let (_, bytes) = assets
                    .iter()
                    .find(|(file, _)| *file == name)
                    .ok_or_else(|| format!("{name} is not shipped"))?;
                let kind = if name.ends_with(".png") {
                    IconKind::Png
                } else {
                    IconKind::Svg
                };
                Ok(IconImage {
                    kind,
                    bytes: bytes.to_vec(),
                })
            };
            let entries = |key| {
                let declared = object(&value, key).unwrap_or_default().into_iter();
                declared
                    .filter_map(|(k, v)| Some((k, Arc::new(art(&v, read).ok()?))))
                    .collect()
            };
            let set = IconSet {
                files: entries("icons"),
                folders: entries("folders"),
                logo: value
                    .get("logo")
                    .and_then(|v| art(v, read).ok())
                    .map(Arc::new),
                logo_of: value
                    .get("logo_of")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                always_shown: value
                    .get("always_shown")
                    .and_then(Value::as_array)
                    .map(|names| names.iter().filter_map(Value::as_str))
                    .into_iter()
                    .flatten()
                    .map(str::to_owned)
                    .collect(),
                ..IconSet::default()
            };
            (id, set)
        })
        .collect()
}

fn object(value: &Value, key: &str) -> Option<Map<String, Value>> {
    value.get(key).and_then(Value::as_object).cloned()
}

/// A file name, read by `file`, or a label.
fn art(value: &Value, file: impl Fn(&str) -> Result<IconImage, String>) -> Result<Art, String> {
    if let Some(name) = value.as_str() {
        return file(name).map(Art::Image);
    }
    let color = |key: &str| {
        value[key]
            .as_str()
            .and_then(|c| c.strip_prefix('#'))
            .filter(|c| c.len() == 6)
            .and_then(|c| u32::from_str_radix(c, 16).ok())
    };
    match (value["label"].as_str(), color("background"), color("color")) {
        (Some(text), Some(background), Some(color))
            if (1..=MAX_LABEL).contains(&text.chars().count()) =>
        {
            Ok(Art::Label {
                text: text.to_owned(),
                background,
                color,
            })
        }
        _ => Err("not a file name or a label with #rrggbb colors".into()),
    }
}

/// A regular file directly inside `folder`, small enough and of a supported kind.
fn read_icon(folder: &Path, name: &str) -> Result<IconImage, String> {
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
