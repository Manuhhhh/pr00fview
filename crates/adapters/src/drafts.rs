//! Unsaved edits in the user's state folder, one private file per workspace.
use crate::per_folder::PerFolder;
use pr00fview_core::ports::drafts::{Drafts, Unsaved};
use std::{io, path::Path};

pub struct UserDrafts(PerFolder);

impl UserDrafts {
    pub fn for_user() -> Self {
        Self(PerFolder::for_user("drafts"))
    }

    pub fn in_folder(folder: &Path) -> Self {
        Self(PerFolder::in_folder(folder))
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
        self.0.load(root, "drafts", decode)
    }

    fn save(&self, root: &Path, drafts: &[Unsaved]) -> io::Result<()> {
        if drafts.is_empty() {
            return self.0.save(root, None);
        }
        // A path that is not UTF-8 cannot be written down, so its draft is not kept.
        let stored: Vec<_> = drafts
            .iter()
            .filter_map(|d| Some((d.path.to_str()?, &d.baseline, &d.text)))
            .collect();
        self.0.save(root, Some(&serde_json::to_vec(&stored)?))
    }
}
