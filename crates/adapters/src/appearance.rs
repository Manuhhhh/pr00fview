//! Installed data extensions: folders with palettes, file icons, commands or syntax
//! colors. They can
//! only be listed and removed.
use pr00fview_core::domain::actions::Action;
use std::{fs, io, path::Path};

use crate::highlight::extension_folders;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    /// The folder below the extensions directory.
    pub folder: String,
    pub palettes: bool,
    pub icons: bool,
    /// It colors some language.
    pub coloring: bool,
    /// The commands it offers.
    pub actions: Vec<Action>,
}

pub fn installed(dir: Option<&Path>) -> Vec<Pack> {
    let declares = |folder: &Path, manifest: &str| {
        fs::symlink_metadata(folder.join(manifest)).is_ok_and(|m| m.is_file())
    };
    dir.map(extension_folders)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|path| {
            let pack = Pack {
                folder: path.file_name()?.to_str()?.to_owned(),
                palettes: declares(&path, crate::palettes::MANIFEST),
                icons: declares(&path, crate::icons::MANIFEST),
                coloring: crate::highlight::brings(&path)
                    .is_ok_and(|brings| brings.contains(&"coloring")),
                actions: crate::actions::read(&path),
            };
            (pack.palettes || pack.icons || pack.coloring || !pack.actions.is_empty())
                .then_some(pack)
        })
        .collect()
}

/// Deletes the folder of an installed appearance extension, and nothing that is not one.
pub fn uninstall(dir: &Path, folder: &str) -> io::Result<()> {
    if !installed(Some(dir)).iter().any(|p| p.folder == folder) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{folder} is not an installed appearance extension"),
        ));
    }
    fs::remove_dir_all(dir.join(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_data_extension_of_the_directory_is_listed_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        for (folder, file) in [
            ("colors", "palettes.json"),
            ("grammar", "a.sublime-syntax"),
            ("notes", "a.txt"),
        ] {
            fs::create_dir(dir.path().join(folder)).unwrap();
            fs::write(dir.path().join(folder).join(file), "{}").unwrap();
        }
        let listed = installed(Some(dir.path()));
        let listed: Vec<_> = listed.iter().map(|p| (&*p.folder, p.coloring)).collect();
        assert_eq!(listed, [("colors", false), ("grammar", true)]);
        for refused in ["notes", "..", "colors/..", "missing"] {
            assert!(uninstall(dir.path(), refused).is_err(), "{refused}");
        }
        uninstall(dir.path(), "colors").unwrap();
        assert!(!dir.path().join("colors").exists());
        uninstall(dir.path(), "grammar").unwrap();
        assert!(!dir.path().join("grammar").exists() && dir.path().join("notes").exists());
    }
}
