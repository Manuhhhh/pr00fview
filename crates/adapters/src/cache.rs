//! On-disk cache of whole-run results, one folder per project under the user's own cache
//! directory: `<cache home>/pr00fview/verify/<project>/<key>.v1`. It is never inside the
//! project, whose files travel with a checkout and could bring a result nobody checked.
//!
//! Everything here fails closed: a missing, unreadable, corrupt or contradictory entry is
//! never an error for the run, only a miss, and nothing read back can become `Proved`
//! unless the grading rule in pr00fview-core agrees. The checksum guards against damage,
//! not against forgery: whoever can write the user's cache directory is the user.
//!
//! File format `v1` (all integers big-endian, all text UTF-8):
//!
//! ```text
//! pr00fview-cache v1\n
//! key <64 hex>\n
//! body <decimal length>\n
//! <body bytes>
//! <64 hex: SHA-256 of the body>\n
//! ```
//!
//! The body is length-prefixed fields: exit code (flag byte, `i32`), stdout, stderr, the
//! verdict count, then per verdict its theorem, status tag, detail, axiom count and axioms.

use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt},
    },
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use pr00fview_core::{
    domain::{
        freshness::Snapshot,
        verdict::{Diagnostics, Status, Verdict, grade},
    },
    ports::files::FileReader,
};

use crate::{
    lean::is_axiom_name,
    sha256::{Sha256, sha256_hex},
};

/// Bump when the grading or trust rules change, so older entries are never reused.
pub(crate) const TRUST_POLICY_VERSION: u32 = 2;

const KEY_TAG: &[u8] = b"pr00fview-cache-key-v1";
const TOOLCHAIN_TAG: &[u8] = b"pr00fview-toolchain-v1";
const MAGIC: &str = "pr00fview-cache v1\n";
/// Largest entry read back; anything bigger is a miss.
const MAX_FILE: u64 = 64 * 1024 * 1024;
/// Files under `.aeneas` whose content enters the toolchain fingerprint.
const TOOLCHAIN_FILES: [&str; 4] = [
    "bin/aeneas",
    "bin/charon",
    "bin/charon-driver",
    "bin/rust-toolchain",
];
/// Top-level folders of `.aeneas` that a run itself writes to.
const WRITTEN_BY_RUNS: [&str; 2] = ["cache", "cargo"];

/// What a hit returns, already validated.
#[derive(Debug)]
pub(crate) struct Stored {
    pub verdicts: Vec<Verdict>,
    pub diagnostics: Diagnostics,
}

// ---- Toolchain fingerprint and key ----

fn put(h: &mut Sha256, bytes: &[u8]) {
    h.update(&(bytes.len() as u64).to_be_bytes());
    h.update(bytes);
}

/// SHA-256 over the four toolchain files, the sorted top-level names of `.aeneas` and the
/// size and times of every other file in it: the Lean libraries are gigabytes, so their
/// content is not read. `Err` (with the reason) when any of them is missing or unreadable; then nothing is cached.
pub(crate) fn toolchain_fingerprint(project: &Path) -> Result<[u8; 32], String> {
    let root = fs::canonicalize(project.join(".aeneas"))
        .map_err(|e| format!("toolchain fingerprint unavailable: .aeneas: {e}"))?;
    if !root.is_dir() {
        return Err("toolchain fingerprint unavailable: .aeneas is not a directory".into());
    }
    let unavailable = |what: &str, e: &dyn std::fmt::Display| {
        format!("toolchain fingerprint unavailable: {what}: {e}")
    };
    let mut h = Sha256::new();
    put(&mut h, TOOLCHAIN_TAG);
    for rel in TOOLCHAIN_FILES {
        let mut file = fs::File::open(root.join(rel)).map_err(|e| unavailable(rel, &e))?;
        let meta = file.metadata().map_err(|e| unavailable(rel, &e))?;
        if !meta.is_file() {
            return Err(unavailable(rel, &"not a regular file"));
        }
        put(&mut h, rel.as_bytes());
        h.update(&meta.len().to_be_bytes());
        let (mut total, mut buf) = (0u64, vec![0u8; 64 * 1024]);
        loop {
            let n = file.read(&mut buf).map_err(|e| unavailable(rel, &e))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            total += n as u64;
        }
        if total != meta.len() {
            return Err(unavailable(rel, &"changed while being hashed"));
        }
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&root).map_err(|e| unavailable(".aeneas", &e))? {
        let entry = entry.map_err(|e| unavailable(".aeneas", &e))?;
        names.push(entry.file_name());
    }
    names.sort();
    h.update(&(names.len() as u64).to_be_bytes());
    for name in &names {
        put(&mut h, name.as_bytes());
        if !WRITTEN_BY_RUNS.iter().any(|w| name == w) {
            stamp(&mut h, &root, &root.join(name)).map_err(|e| unavailable(".aeneas", &e))?;
        }
    }
    Ok(h.finalize())
}

/// Adds what identifies `path` without reading it, and everything below it.
fn stamp(h: &mut Sha256, root: &Path, path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    put(h, path.as_os_str().as_bytes());
    if meta.is_symlink() {
        // What a link leads to is only covered while it stays inside.
        if fs::canonicalize(path).is_ok_and(|real| !real.starts_with(root)) {
            let message = format!("{} leads outside", path.display());
            return Err(io::Error::other(message));
        }
        put(h, fs::read_link(path)?.as_os_str().as_bytes());
    } else if meta.is_dir() {
        let mut held = fs::read_dir(path)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<io::Result<Vec<_>>>()?;
        held.sort();
        h.update(&(held.len() as u64).to_be_bytes());
        for path in &held {
            stamp(h, root, path)?;
        }
    } else if !TOOLCHAIN_FILES.iter().any(|rel| path == root.join(rel)) {
        h.update(&meta.len().to_be_bytes());
        // The change time also moves when a file is replaced keeping its date.
        for time in [
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
        ] {
            h.update(&time.to_be_bytes());
        }
    }
    Ok(())
}

/// Canonical key: SHA-256 over length-prefixed tag, trust-policy version, toolchain
/// fingerprint and each input as (path, content), in input order.
pub(crate) fn cache_key(fingerprint: &[u8; 32], snapshot: &Snapshot) -> String {
    let mut h = Sha256::new();
    put(&mut h, KEY_TAG);
    put(&mut h, &TRUST_POLICY_VERSION.to_be_bytes());
    put(&mut h, fingerprint);
    h.update(&(snapshot.len() as u64).to_be_bytes());
    for (path, bytes) in snapshot {
        put(&mut h, path.as_bytes());
        put(&mut h, bytes);
    }
    h.finalize_hex()
}

fn is_key(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// ---- Encoding ----

fn status_tag(status: Status) -> &'static str {
    match status {
        Status::Proved => "proved",
        Status::HasSorry => "has_sorry",
        Status::Failed => "failed",
        Status::Stale => "stale",
    }
}

fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    out.extend_from_slice(bytes);
}

pub(crate) fn encode_body(verdicts: &[Verdict], d: &Diagnostics) -> Vec<u8> {
    let mut out = Vec::new();
    match d.exit_code {
        Some(code) => {
            out.push(1);
            out.extend_from_slice(&code.to_be_bytes());
        }
        None => out.push(0),
    }
    field(&mut out, d.stdout.as_bytes());
    field(&mut out, d.stderr.as_bytes());
    out.extend_from_slice(&(verdicts.len() as u64).to_be_bytes());
    for v in verdicts {
        field(&mut out, v.theorem.as_bytes());
        field(&mut out, status_tag(v.status).as_bytes());
        field(&mut out, v.detail.as_bytes());
        out.extend_from_slice(&(v.axioms.len() as u64).to_be_bytes());
        for a in &v.axioms {
            field(&mut out, a.as_bytes());
        }
    }
    out
}

/// Header, body and checksum for `key`.
pub(crate) fn seal(key: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!("{MAGIC}key {key}\nbody {}\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out.extend_from_slice(sha256_hex(body).as_bytes());
    out.push(b'\n');
    out
}

/// The file contents for a run that may be stored (S6), or `None` when it may not:
/// a run error, an exit code other than 0, or a `Stale` verdict.
pub(crate) fn encode(key: &str, verdicts: &[Verdict], d: &Diagnostics) -> Option<Vec<u8>> {
    let complete = d.error.is_none() && d.exit_code == Some(0);
    let fresh = verdicts.iter().all(|v| v.status != Status::Stale);
    (complete && fresh && is_key(key)).then(|| seal(key, &encode_body(verdicts, d)))
}

// ---- Decoding ----

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if n > self.0.len() {
            return Err("truncated".into());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u64(&mut self) -> Result<u64, String> {
        let bytes: [u8; 8] = self.take(8)?.try_into().map_err(|_| "truncated")?;
        Ok(u64::from_be_bytes(bytes))
    }

    /// A count that cannot exceed what is left (each element takes at least one byte).
    fn count(&mut self) -> Result<usize, String> {
        let n = self.u64()?;
        if n > self.0.len() as u64 {
            return Err("count exceeds remaining bytes".into());
        }
        Ok(n as usize)
    }

    fn text(&mut self) -> Result<String, String> {
        let n = self.count()?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| "text is not UTF-8".into())
    }
}

/// Splits `line\n` off the front of `bytes`.
fn line<'a>(bytes: &mut &'a [u8]) -> Result<&'a str, String> {
    let end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .ok_or("truncated header")?;
    let (head, rest) = bytes.split_at(end);
    *bytes = &rest[1..];
    std::str::from_utf8(head).map_err(|_| "header is not UTF-8".to_string())
}

/// Strictly parses and re-validates a cache file for `key`. Any deviation is an `Err`.
pub(crate) fn decode(key: &str, bytes: &[u8]) -> Result<Stored, String> {
    let mut rest = bytes;
    if line(&mut rest).map(|l| format!("{l}\n")) != Ok(MAGIC.to_string()) {
        return Err("unknown format or version".into());
    }
    let stored = line(&mut rest)?
        .strip_prefix("key ")
        .ok_or("missing key")?
        .to_string();
    if !is_key(&stored) || stored != key {
        return Err("key mismatch".into());
    }
    let len_text = line(&mut rest)?
        .strip_prefix("body ")
        .ok_or("missing length")?;
    if len_text.is_empty()
        || !len_text.bytes().all(|b| b.is_ascii_digit())
        || (len_text.len() > 1 && len_text.starts_with('0'))
    {
        return Err("malformed body length".into());
    }
    let len: usize = len_text.parse().map_err(|_| "malformed body length")?;
    if rest.len() != len.checked_add(65).ok_or("malformed body length")? {
        return Err("size does not match header".into());
    }
    let (body, sum) = rest.split_at(len);
    if sum != format!("{}\n", sha256_hex(body)).as_bytes() {
        return Err("checksum mismatch".into());
    }
    parse_body(body)
}

fn parse_body(body: &[u8]) -> Result<Stored, String> {
    let mut c = Cursor(body);
    let exit_code = match c.take(1)?[0] {
        1 => Some(i32::from_be_bytes(
            c.take(4)?.try_into().map_err(|_| "truncated")?,
        )),
        _ => return Err("entry is not a completed run".into()),
    };
    let diagnostics = Diagnostics {
        exit_code,
        stdout: c.text()?,
        stderr: c.text()?,
        error: None,
    };
    if exit_code != Some(0) {
        return Err("entry is not a completed run".into());
    }
    let mut verdicts = Vec::new();
    for _ in 0..c.count()? {
        let theorem = c.text()?;
        let status = match c.text()?.as_str() {
            "proved" => Status::Proved,
            "has_sorry" => Status::HasSorry,
            "failed" => Status::Failed,
            other => return Err(format!("unknown status {other:?}")),
        };
        let detail = c.text()?;
        let mut axioms = Vec::new();
        for _ in 0..c.count()? {
            let axiom = c.text()?;
            if !is_axiom_name(&axiom) {
                return Err("axiom outside the grammar".into());
            }
            axioms.push(axiom);
        }
        let verdict = Verdict {
            theorem,
            status,
            detail,
            axioms,
        };
        validate(&verdict)?;
        verdicts.push(verdict);
    }
    if !c.0.is_empty() {
        return Err("trailing bytes in body".into());
    }
    Ok(Stored {
        verdicts,
        diagnostics,
    })
}

/// A verdict is accepted only when the grading rule reproduces it from its axioms.
fn validate(v: &Verdict) -> Result<(), String> {
    match v.status {
        Status::Stale => Err("stale verdict".into()),
        Status::Failed if v.axioms.is_empty() => {
            if v.detail.is_empty() {
                Err(format!("{}: failed without a cause", v.theorem))
            } else {
                Ok(())
            }
        }
        _ => {
            let graded = grade(&v.theorem, v.axioms.clone());
            if graded == *v {
                Ok(())
            } else {
                Err(format!("{}: contradicts the grading rule", v.theorem))
            }
        }
    }
}

// ---- Disk ----

/// The user's own cache directory (`$XDG_CACHE_HOME` or `$HOME/.cache`).
pub(crate) fn home() -> Result<PathBuf, String> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    absolute("XDG_CACHE_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".cache")))
        .ok_or_else(|| "no user cache directory".into())
}

/// Where the entries of `project` are.
pub(crate) fn dir(home: &Path, project: &Path) -> PathBuf {
    let project = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    home.join("pr00fview/verify")
        .join(sha256_hex(project.as_os_str().as_bytes()))
}

/// `Ok(None)`: no entry. `Err`: an entry exists but cannot be used (a miss to be healed).
pub(crate) fn load(dir: &Path, key: &str) -> Result<Option<Stored>, String> {
    refuse_symlinked_dirs(dir).map_err(|e| format!("cache not read: {e}"))?;
    let path = dir.join(format!("{key}.v1"));
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cache entry unreadable: {e}")),
    };
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err("cache entry is not a regular file of acceptable size".into());
    }
    let bytes = fs::read(&path).map_err(|e| format!("cache entry unreadable: {e}"))?;
    decode(key, &bytes)
        .map(Some)
        .map_err(|e| format!("cache entry rejected: {e}"))
}

/// Neither reads nor writes follow a link in place of the folders [`dir`] adds: another
/// project's entries must never be served as this one's.
fn refuse_symlinked_dirs(dir: &Path) -> Result<(), String> {
    for part in dir.ancestors().take(3) {
        if fs::symlink_metadata(part).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a symlink", part.display()));
        }
    }
    Ok(())
}

/// Writes `bytes` atomically (temp file in the same directory, then rename). Refuses to
/// follow a link.
pub(crate) fn store(dir: &Path, key: &str, bytes: &[u8]) -> Result<(), String> {
    let fail = |e: &dyn std::fmt::Display| format!("cache not written: {e}");
    refuse_symlinked_dirs(dir).map_err(|e| fail(&e))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| fail(&e))?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".tmp-")
        .tempfile_in(dir)
        .map_err(|e| fail(&e))?;
    tmp.write_all(bytes).map_err(|e| fail(&e))?;
    tmp.as_file().sync_all().map_err(|e| fail(&e))?;
    tmp.persist(dir.join(format!("{key}.v1")))
        .map_err(|e| fail(&e.error))?;
    Ok(())
}

// ---- Consistent reads ----

/// Reads each path from `inner` once and replays that result (bytes or error) afterwards,
/// so the cache key and the check are built from exactly the same bytes.
type Memo = Result<Vec<u8>, (io::ErrorKind, String)>;

pub(crate) struct MemoFiles<'a> {
    inner: &'a dyn FileReader,
    seen: Mutex<HashMap<PathBuf, Memo>>,
}

impl<'a> MemoFiles<'a> {
    pub fn new(inner: &'a dyn FileReader) -> Self {
        Self {
            inner,
            seen: Mutex::new(HashMap::new()),
        }
    }
}

impl FileReader for MemoFiles<'_> {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.entry(path.to_path_buf())
            .or_insert_with(|| self.inner.read(path).map_err(|e| (e.kind(), e.to_string())))
            .clone()
            .map_err(|(kind, msg)| io::Error::new(kind, msg))
    }
}

#[cfg(test)]
mod tests;
