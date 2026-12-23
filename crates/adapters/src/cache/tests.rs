use std::{
    fs, io,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

use pr00fview_core::domain::{
    freshness::Snapshot,
    verdict::{Diagnostics, Status, Verdict, grade},
};
use tempfile::TempDir;

use super::*;

const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn snap(items: &[(&str, &str)]) -> Snapshot {
    items
        .iter()
        .map(|(p, c)| (p.to_string(), c.as_bytes().to_vec()))
        .collect()
}

fn diag() -> Diagnostics {
    Diagnostics {
        exit_code: Some(0),
        stdout: "out\n".into(),
        stderr: "err\n".into(),
        error: None,
    }
}

fn proved() -> Verdict {
    grade("a.b", vec!["propext".into(), "Quot.sound".into()])
}

fn good_file() -> Vec<u8> {
    let verdicts = [
        proved(),
        grade("c", vec!["propext".into(), "sorryAx".into()]),
        grade("d", vec!["myAxiom".into()]),
        Verdict {
            theorem: "e".into(),
            status: Status::Failed,
            detail: "no #print axioms evidence in Lean output".into(),
            axioms: vec![],
        },
        grade("f", vec![]),
    ];
    encode(KEY, &verdicts, &diag()).unwrap()
}

#[test]
fn key_is_64_lowercase_hex_and_deterministic() {
    let k = cache_key(&[7; 32], &snap(&[("a", "b")]));
    assert_eq!(k.len(), 64);
    assert!(k.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    assert_eq!(k, cache_key(&[7; 32], &snap(&[("a", "b")])));
}

#[test]
fn key_distinguishes_every_split_of_the_same_bytes() {
    let fp = [1; 32];
    let keys = [
        cache_key(&fp, &snap(&[("ab", "c")])),
        cache_key(&fp, &snap(&[("a", "bc")])),
        cache_key(&fp, &snap(&[("abc", "")])),
        cache_key(&fp, &snap(&[("", "abc")])),
        cache_key(&fp, &snap(&[("a", "b"), ("c", "")])),
        cache_key(&fp, &snap(&[("a", ""), ("bc", "")])),
        cache_key(&fp, &snap(&[("a", "b"), ("", "c")])),
        cache_key(&fp, &snap(&[])),
    ];
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn key_depends_on_fingerprint_order_and_each_byte() {
    let s = snap(&[("a", "1"), ("b", "2")]);
    let base = cache_key(&[1; 32], &s);
    assert_ne!(base, cache_key(&[2; 32], &s));
    assert_ne!(base, cache_key(&[1; 32], &snap(&[("b", "2"), ("a", "1")])));
    assert_ne!(base, cache_key(&[1; 32], &snap(&[("a", "1"), ("b", "3")])));
}

#[test]
fn roundtrip_returns_exactly_what_was_stored() {
    let stored = decode(KEY, &good_file()).unwrap();
    assert_eq!(stored.diagnostics, diag());
    assert_eq!(stored.verdicts.len(), 5);
    assert_eq!(stored.verdicts[0], proved());
    assert_eq!(stored.verdicts[1].status, Status::HasSorry);
    assert_eq!(stored.verdicts[2].status, Status::Failed);
    assert_eq!(stored.verdicts[4].axioms, Vec::<String>::new());
}

#[test]
fn every_truncation_and_trailing_byte_is_rejected() {
    let file = good_file();
    for len in 0..file.len() {
        assert!(decode(KEY, &file[..len]).is_err(), "prefix {len}");
    }
    for extra in [&b"\n"[..], b"x", b"\0"] {
        let mut longer = file.clone();
        longer.extend_from_slice(extra);
        assert!(decode(KEY, &longer).is_err());
    }
}

#[test]
fn wrong_key_version_and_checksum_are_rejected() {
    let file = good_file();
    let other = "f".repeat(64);
    assert!(decode(&other, &file).is_err());
    let text = String::from_utf8_lossy(&file).replace("v1", "v2");
    assert!(decode(KEY, text.as_bytes()).is_err());
    let mut flipped = file.clone();
    let mid = file.len() / 2;
    flipped[mid] ^= 1;
    assert!(decode(KEY, &flipped).is_err());
    // A valid checksum over a different key header is still a wrong key.
    let sealed = seal(&other, &encode_body(&[proved()], &diag()));
    assert!(decode(KEY, &sealed).is_err());
    assert!(decode(&other, &sealed).is_ok());
}

fn sealed(verdicts: &[Verdict], d: &Diagnostics) -> Result<Stored, String> {
    decode(KEY, &seal(KEY, &encode_body(verdicts, d)))
}

#[test]
fn well_checksummed_but_contradictory_content_is_rejected() {
    let mut v = proved();
    v.axioms.push("sorryAx".into());
    assert!(sealed(&[v], &diag()).is_err(), "Proved with sorryAx");
    let mut v = proved();
    v.axioms.push("myAxiom".into());
    assert!(sealed(&[v], &diag()).is_err(), "Proved with foreign axiom");
    let mut v = proved();
    v.detail = "because".into();
    assert!(sealed(&[v], &diag()).is_err(), "Proved with detail");
    let mut v = grade("c", vec!["sorryAx".into()]);
    v.axioms.clear();
    assert!(sealed(&[v], &diag()).is_err(), "HasSorry without sorryAx");
    let mut v = grade("d", vec!["myAxiom".into()]);
    v.status = Status::Proved;
    assert!(sealed(&[v], &diag()).is_err(), "relabelled foreign axiom");
    let mut v = grade("d", vec!["propext".into()]);
    v.status = Status::Failed;
    assert!(
        sealed(&[v], &diag()).is_err(),
        "Failed with admitted axioms"
    );
    let mut v = proved();
    v.axioms = vec!["a b".into()];
    assert!(sealed(&[v], &diag()).is_err(), "axiom outside grammar");
    let mut v = proved();
    v.axioms = vec![String::new()];
    assert!(sealed(&[v], &diag()).is_err(), "empty axiom");
    let v = Verdict {
        theorem: "e".into(),
        status: Status::Failed,
        detail: String::new(),
        axioms: vec![],
    };
    assert!(sealed(&[v], &diag()).is_err(), "Failed without cause");
}

#[test]
fn stale_verdicts_and_incomplete_runs_are_never_stored_or_loaded() {
    let mut stale = proved();
    stale.status = Status::Stale;
    assert!(encode(KEY, &[stale.clone()], &diag()).is_none());
    assert!(sealed(&[stale], &diag()).is_err());
    for d in [
        Diagnostics {
            exit_code: Some(1),
            ..diag()
        },
        Diagnostics {
            exit_code: None,
            ..diag()
        },
        Diagnostics {
            error: Some("timed out".into()),
            ..diag()
        },
    ] {
        assert!(encode(KEY, &[proved()], &d).is_none());
        assert!(d.error.is_some() || sealed(&[proved()], &d).is_err());
    }
}

#[test]
fn non_utf8_text_is_rejected() {
    let mut body = encode_body(&[proved()], &diag());
    let at = body.windows(3).position(|w| w == b"out").unwrap();
    body[at] = 0xff;
    assert!(decode(KEY, &seal(KEY, &body)).is_err());
}

struct Flip(AtomicUsize);
impl FileReader for Flip {
    fn read(&self, _: &Path) -> io::Result<Vec<u8>> {
        Ok(format!("read {}", self.0.fetch_add(1, Ordering::SeqCst)).into_bytes())
    }
}

#[test]
fn memo_reader_returns_the_first_read_every_time() {
    let flip = Flip(AtomicUsize::new(0));
    let memo = MemoFiles::new(&flip);
    let first = memo.read(Path::new("a")).unwrap();
    assert_eq!(first, b"read 0");
    assert_eq!(memo.read(Path::new("a")).unwrap(), first);
    assert_eq!(memo.read(Path::new("b")).unwrap(), b"read 1");
}

#[test]
fn memo_reader_replays_the_first_error_with_the_same_message() {
    let dir = TempDir::new().unwrap();
    let files = crate::files::ProjectFiles::new(dir.path());
    let memo = MemoFiles::new(&files);
    let first = memo.read(Path::new("x")).unwrap_err();
    fs::write(dir.path().join("x"), "now exists").unwrap();
    let second = memo.read(Path::new("x")).unwrap_err();
    assert_eq!(first.kind(), second.kind());
    assert_eq!(first.to_string(), second.to_string());
}

fn toolchain(root: &Path) {
    let bin = root.join(".aeneas/bin");
    fs::create_dir_all(&bin).unwrap();
    for f in ["aeneas", "charon", "charon-driver", "rust-toolchain"] {
        fs::write(bin.join(f), f).unwrap();
    }
}

#[test]
fn fingerprint_changes_with_each_file_and_top_level_names() {
    let dir = TempDir::new().unwrap();
    toolchain(dir.path());
    let base = toolchain_fingerprint(dir.path()).unwrap();
    assert_eq!(base, toolchain_fingerprint(dir.path()).unwrap());
    for f in ["aeneas", "charon", "charon-driver", "rust-toolchain"] {
        let p = dir.path().join(".aeneas/bin").join(f);
        let old = fs::read(&p).unwrap();
        fs::write(&p, "changed").unwrap();
        assert_ne!(base, toolchain_fingerprint(dir.path()).unwrap(), "{f}");
        fs::write(&p, old).unwrap();
    }
    assert_eq!(base, toolchain_fingerprint(dir.path()).unwrap());
    fs::create_dir(dir.path().join(".aeneas/lean")).unwrap();
    assert_ne!(base, toolchain_fingerprint(dir.path()).unwrap());
}

#[test]
fn fingerprint_covers_the_libraries_and_not_what_runs_write() {
    let dir = TempDir::new().unwrap();
    toolchain(dir.path());
    let aeneas = dir.path().join(".aeneas");
    let library = aeneas.join("backends/lean/Mathlib.olean");
    fs::create_dir_all(library.parent().unwrap()).unwrap();
    fs::create_dir(aeneas.join("cache")).unwrap();
    fs::write(&library, "one").unwrap();
    let written = fs::metadata(&library).unwrap().modified().unwrap();
    let base = toolchain_fingerprint(dir.path()).unwrap();
    assert_eq!(base, toolchain_fingerprint(dir.path()).unwrap());

    fs::write(aeneas.join("cache/log"), "a run").unwrap();
    assert_eq!(base, toolchain_fingerprint(dir.path()).unwrap());

    // The same size and date.
    let file = fs::File::create(&library).unwrap();
    io::Write::write_all(&mut &file, b"two").unwrap();
    file.set_modified(written).unwrap();
    assert_ne!(base, toolchain_fingerprint(dir.path()).unwrap());

    // What a link leads to outside is not covered, so nothing is cached.
    let outside = TempDir::new().unwrap();
    std::os::unix::fs::symlink(outside.path(), aeneas.join("lean")).unwrap();
    assert!(toolchain_fingerprint(dir.path()).is_err());
}

#[test]
fn fingerprint_is_unavailable_when_anything_is_missing() {
    let dir = TempDir::new().unwrap();
    assert!(toolchain_fingerprint(dir.path()).is_err(), "no .aeneas");
    toolchain(dir.path());
    for f in ["aeneas", "charon", "charon-driver", "rust-toolchain"] {
        let p = dir.path().join(".aeneas/bin").join(f);
        fs::remove_file(&p).unwrap();
        assert!(toolchain_fingerprint(dir.path()).is_err(), "{f}");
        fs::create_dir(&p).unwrap();
        assert!(toolchain_fingerprint(dir.path()).is_err(), "dir {f}");
        fs::remove_dir(&p).unwrap();
        fs::write(&p, f).unwrap();
    }
    assert!(toolchain_fingerprint(dir.path()).is_ok());
}

#[test]
fn store_then_load_roundtrips_and_leaves_no_temp_files() {
    let dir = TempDir::new().unwrap();
    assert!(load(dir.path(), KEY).unwrap().is_none());
    store(dir.path(), KEY, &good_file()).unwrap();
    assert!(load(dir.path(), KEY).unwrap().is_some());
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, [format!("{KEY}.v1")]);
}

#[test]
fn load_reports_corruption_and_refuses_non_regular_or_symlinked_locations() {
    let dir = TempDir::new().unwrap();
    store(dir.path(), KEY, &good_file()).unwrap();
    let file = dir.path().join(format!("{KEY}.v1"));
    fs::write(&file, "garbage").unwrap();
    assert!(load(dir.path(), KEY).is_err());

    let other = TempDir::new().unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(other.path(), &link).unwrap();
    assert!(store(&link, KEY, &good_file()).is_err());
    assert!(load(&link, KEY).is_err());
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
}
