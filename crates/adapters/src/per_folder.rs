//! Private files of the user's state folder, one for each project folder.
use crate::{
    platform::{self, Folder},
    preferences::write_private,
    sha256::sha256_hex,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) struct PerFolder {
    folder: Option<PathBuf>,
}

impl PerFolder {
    /// `name` under `$XDG_STATE_HOME`, else `~/.local/state`, `%LOCALAPPDATA%` on Windows.
    pub fn for_user(name: &str) -> Self {
        Self {
            folder: platform::folder(Folder::State).map(|s| s.join("pr00fview").join(name)),
        }
    }

    pub fn in_folder(folder: &Path) -> Self {
        Self {
            folder: Some(folder.to_path_buf()),
        }
    }

    pub fn file(&self, root: &Path) -> io::Result<PathBuf> {
        let folder = self.folder.as_ref().ok_or(io::ErrorKind::NotFound)?;
        // One folder has several spellings here, and its file must be found from any.
        #[cfg(windows)]
        let root = &platform::known_path(root);
        let name = sha256_hex(root.as_os_str().as_encoded_bytes());
        Ok(folder.join(format!("{name}.json")))
    }

    /// What `decode` reads in the file of `root`, or nothing without one. A damaged file is set
    /// aside: the next save must not write over what could be recovered.
    pub fn load<T>(
        &self,
        root: &Path,
        what: &str,
        decode: impl FnOnce(&[u8]) -> Option<Vec<T>>,
    ) -> io::Result<Vec<T>> {
        let file = self.file(root)?;
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        if let Some(read) = decode(&bytes) {
            return Ok(read);
        }
        let aside = file.with_extension("damaged");
        fs::rename(&file, &aside)?;
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("damaged {what} were moved to {}", aside.display()),
        ))
    }

    /// `None` removes the file.
    pub fn save(&self, root: &Path, bytes: Option<&[u8]>) -> io::Result<()> {
        let file = self.file(root)?;
        match bytes {
            Some(bytes) => write_private(&file, bytes),
            None => match fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }
}
