//! Notes on diffs in the user's state folder, one private file per folder with changes.
use crate::per_folder::PerFolder;
use pr00fview_core::{
    domain::note::{Anchor, Note, Side},
    ports::notes::Notes,
};
use serde_json::{Value, json};
use std::{io, path::Path};

pub struct UserNotes(PerFolder);

impl UserNotes {
    pub fn for_user() -> Self {
        Self(PerFolder::for_user("notes"))
    }

    pub fn in_folder(folder: &Path) -> Self {
        Self(PerFolder::in_folder(folder))
    }
}

fn encode(note: &Note) -> Value {
    let anchor = &note.anchor;
    json!({
        "id": note.id, "source": note.source, "text": note.text, "sent": note.sent,
        "file": anchor.file, "old": anchor.side == Side::Old, "first": anchor.first,
        "lines": anchor.lines, "covered": anchor.covered, "above": anchor.above, "outdated": anchor.outdated,
    })
}

fn decode_note(value: &Value) -> Option<Note> {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    Some(Note {
        id: value["id"].as_u64()?,
        source: text(&value["source"]),
        text: text(&value["text"])?,
        sent: value["sent"].as_bool()?,
        anchor: Anchor {
            file: text(&value["file"])?,
            side: if value["old"].as_bool()? {
                Side::Old
            } else {
                Side::New
            },
            first: usize::try_from(value["first"].as_u64()?).ok()?,
            lines: value["lines"]
                .as_array()?
                .iter()
                .map(text)
                .collect::<Option<_>>()?,
            covered: value["covered"].as_bool()?,
            above: value["above"].as_u64()?,
            outdated: value["outdated"].as_bool()?,
        },
    })
}

impl Notes for UserNotes {
    fn load(&self, root: &Path) -> io::Result<Vec<Note>> {
        self.0.load(root, "notes", |bytes| {
            let stored: Vec<Value> = serde_json::from_slice(bytes).ok()?;
            stored.iter().map(decode_note).collect()
        })
    }

    fn save(&self, root: &Path, notes: &[Note]) -> io::Result<()> {
        if notes.is_empty() {
            return self.0.save(root, None);
        }
        let stored: Vec<_> = notes.iter().map(encode).collect();
        self.0.save(root, Some(&serde_json::to_vec(&stored)?))
    }
}
