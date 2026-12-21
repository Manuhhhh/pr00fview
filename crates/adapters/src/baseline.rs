//! The accepted theorem statements of a target, kept in `<root>/.proofview/baseline/`.
//!
//! One text file per key, named by the SHA-256 of the key so a key can never traverse paths:
//!
//! ```text
//! proofview-baseline v1
//! <key>
//! <name><TAB><statement>        (one line per entry)
//! sha256 <hex of every byte above>
//! ```
//!
//! A file that is missing means nothing was accepted. A file that is unreadable, truncated,
//! altered, for another key or of another version is an error with its reason, never a
//! baseline. `.proofview/` is trusted like the checkout: whoever can write there can hide a
//! change.
use std::{
    fs, io,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use proofview_core::ports::statements::StatementBaseline;

use crate::sha256::sha256_hex;

const HEADER: &str = "proofview-baseline v1";
const PREFIX: &str = "proofview-baseline v";
const MAX_FILE: u64 = 64 * 1024 * 1024;

pub struct FsBaseline {
    root: PathBuf,
}

impl FsBaseline {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn dir(&self) -> PathBuf {
        self.root.join(".proofview/baseline")
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir()
            .join(format!("{}.txt", sha256_hex(key.as_bytes())))
    }

    /// Neither reads nor writes follow a symlinked `.proofview` or `baseline`.
    fn refuse_symlinked_dirs(&self) -> Result<(), String> {
        for part in [self.root.join(".proofview"), self.dir()] {
            if fs::symlink_metadata(&part).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(format!("{} is a symlink", part.display()));
            }
        }
        Ok(())
    }
}

fn key_text(key: &Path) -> Result<&str, String> {
    let text = key
        .to_str()
        .ok_or_else(|| "baseline key is not valid UTF-8".to_string())?;
    if text.contains(['\n', '\r']) {
        return Err("baseline key contains a line break".into());
    }
    Ok(text)
}

fn encode(key: &str, entries: &[(String, String)]) -> Result<Vec<u8>, String> {
    let mut body = format!("{HEADER}\n{key}\n");
    for (name, statement) in entries {
        if name.contains(['\n', '\r', '\t']) {
            return Err(format!(
                "theorem name {name:?} has a tab or line break and cannot be stored"
            ));
        }
        if statement.contains(['\n', '\r']) {
            return Err(format!(
                "statement of {name:?} has a line break and cannot be stored"
            ));
        }
        body.push_str(&format!("{name}\t{statement}\n"));
    }
    let sum = sha256_hex(body.as_bytes());
    Ok(format!("{body}sha256 {sum}\n").into_bytes())
}

fn decode(key: &str, bytes: &[u8]) -> Result<Vec<(String, String)>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not valid UTF-8".to_string())?;
    let (body, sum) = match text.strip_suffix('\n') {
        Some(t) => match t.rfind('\n') {
            Some(i) => (&text[..=i], &t[i + 1..]),
            None => return Err("truncated".into()),
        },
        None => return Err("truncated".into()),
    };
    let first = body.lines().next().unwrap_or("");
    if first != HEADER {
        return Err(match first.strip_prefix(PREFIX) {
            Some(v) => format!("unsupported version {v:?}, expected v1"),
            None => "unrecognized file header".into(),
        });
    }
    let Some(sum) = sum.strip_prefix("sha256 ") else {
        return Err("missing checksum line".into());
    };
    if sum != sha256_hex(body.as_bytes()) {
        return Err("checksum mismatch".into());
    }
    let mut lines = body.lines().skip(1);
    match lines.next() {
        Some(stored) if stored == key => {}
        Some(stored) => return Err(format!("stored for another key {stored:?}")),
        None => return Err("truncated".into()),
    }
    lines
        .map(|line| {
            line.split_once('\t')
                .map(|(n, s)| (n.to_string(), s.to_string()))
                .ok_or_else(|| "entry line without a tab".to_string())
        })
        .collect()
}

impl StatementBaseline for FsBaseline {
    fn load(&self, key: &Path) -> Result<Option<Vec<(String, String)>>, String> {
        let key = key_text(key).map_err(|e| format!("baseline not read: {e}"))?;
        self.refuse_symlinked_dirs()
            .map_err(|e| format!("baseline not read: {e}"))?;
        let path = self.path(key);
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("baseline unreadable: {e}")),
        };
        if !meta.is_file() || meta.len() > MAX_FILE {
            return Err("baseline is not a regular file of acceptable size".into());
        }
        let bytes = fs::read(&path).map_err(|e| format!("baseline unreadable: {e}"))?;
        decode(key, &bytes)
            .map(Some)
            .map_err(|e| format!("baseline rejected: {e}"))
    }

    fn save(&self, key: &Path, entries: &[(String, String)]) -> Result<(), String> {
        let fail = |e: &dyn std::fmt::Display| format!("baseline not written: {e}");
        let key = key_text(key).map_err(|e| fail(&e))?;
        let bytes = encode(key, entries).map_err(|e| fail(&e))?;
        self.refuse_symlinked_dirs().map_err(|e| fail(&e))?;
        let dir = self.dir();
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|e| fail(&e))?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".tmp-")
            .tempfile_in(&dir)
            .map_err(|e| fail(&e))?;
        tmp.write_all(&bytes).map_err(|e| fail(&e))?;
        tmp.as_file().sync_all().map_err(|e| fail(&e))?;
        tmp.persist(self.path(key)).map_err(|e| fail(&e.error))?;
        Ok(())
    }
}
