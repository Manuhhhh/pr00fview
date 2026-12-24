//! Unsaved edits in the user's state folder, one private file per workspace.
use crate::{
    platform::{self, Folder},
    preferences::write_private,
    sha256::sha256_hex,
};
use pr00fview_core::ports::drafts::{Drafts, Unsaved};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub struct UserDrafts {
    folder: Option<PathBuf>,
}

impl UserDrafts {
    /// Under `$XDG_STATE_HOME`, else `~/.local/state`, `%LOCALAPPDATA%` on Windows.
    pub fn for_user() -> Self {
        Self {
            folder: platform::folder(Folder::State).map(|s| s.join("pr00fview/drafts")),
        }
    }

    pub fn in_folder(folder: &Path) -> Self {
        Self {
            folder: Some(folder.to_path_buf()),
        }
    }

    fn file(&self, root: &Path) -> io::Result<PathBuf> {
        let folder = self.folder.as_ref().ok_or(io::ErrorKind::NotFound)?;
        // One folder has several spellings here, and its drafts must be found from any.
        #[cfg(windows)]
        let root = &platform::known_path(root);
        let name = sha256_hex(root.as_os_str().as_encoded_bytes());
        Ok(folder.join(format!("{name}.json")))
    }
}

fn decode(bytes: &[u8]) -> Option<Vec<Unsaved>> {
    let stored: Vec<(String, String, String)> = serde_json::from_slice(bytes).ok()?;
    let drafts = stored.into_iter().map(|(path, baseline, text)| Unsaved {
        path: path.into(),
        baseline,
        text,
    });
    Some(drafts.collect())
}

impl Drafts for UserDrafts {
    fn load(&self, root: &Path) -> io::Result<Vec<Unsaved>> {
        let file = self.file(root)?;
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        match decode(&bytes) {
            Some(drafts) => Ok(drafts),
            None => {
                // Set aside: the next save must not write over what could be recovered.
                let aside = file.with_extension("damaged");
                fs::rename(&file, &aside)?;
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("damaged drafts were moved to {}", aside.display()),
                ))
            }
        }
    }

    fn save(&self, root: &Path, drafts: &[Unsaved]) -> io::Result<()> {
        let file = self.file(root)?;
        if drafts.is_empty() {
            return match fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        // A path that is not UTF-8 cannot be written down, so its draft is not kept.
        let stored: Vec<_> = drafts
            .iter()
            .filter_map(|d| Some((d.path.to_str()?, &d.baseline, &d.text)))
            .collect();
        write_private(&file, &serde_json::to_vec(&stored)?)
    }
}
