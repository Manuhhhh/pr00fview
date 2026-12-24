//! Updates from the GitHub releases of Pr00fview, with no server of our own.
//!
//! A release carries the AppImage, `SHA256SUMS` and `SHA256SUMS.sig`. Nothing is installed
//! unless the sums are signed by a key built into this app and the AppImage matches them.
//! The network is `curl` and the signature is checked by `ssh-keygen`.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::Value;

use crate::{platform, sha256::Sha256};

const LATEST: &str = "https://api.github.com/repos/Manuhhhh/pr00fview/releases/latest";
const DOWNLOADS: &str = "https://github.com/Manuhhhh/pr00fview/releases/download";
const SIGNERS: &str = include_str!("../../../ci/release-signers");
const SIGNER: &str = "pr00fview";
const NAMESPACE: &str = "pr00fview-release";
const MAX_TEXT: &str = "1048576";
const MAX_APP: &str = "314572800";

fn version(text: &str) -> Option<[u64; 3]> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut next = || parts.next()?.parse().ok();
    let version = [next()?, next()?, next()?];
    parts.next().is_none().then_some(version)
}

/// `tag` when it is a release later than `current`.
fn later(tag: &str, current: &str) -> Option<String> {
    (version(tag)? > version(current)?).then(|| tag.to_owned())
}

fn curl(url: &str, limit: &str) -> Command {
    let mut command = platform::program("curl");
    command
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--proto", "=https", "--max-time", "600"])
        .args(["--max-filesize", limit, "--user-agent", "pr00fview"])
        .arg(url)
        .stdin(Stdio::null());
    command
}

fn fetch(url: &str) -> io::Result<Vec<u8>> {
    let out = curl(url, MAX_TEXT).output()?;
    match out.status.success() {
        true => Ok(out.stdout),
        false => Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        )),
    }
}

/// The tag of the latest release, when it is later than `current`. Blocks.
pub fn check(current: &str) -> io::Result<Option<String>> {
    let release: Value = serde_json::from_slice(&fetch(LATEST)?).map_err(io::Error::other)?;
    Ok(release["tag_name"]
        .as_str()
        .and_then(|tag| later(tag, current)))
}

/// Whether `signature` over `text` was made with one of `signers`.
fn signed(signers: &str, text: &[u8], signature: &[u8]) -> io::Result<bool> {
    let folder = tempfile::tempdir()?;
    let (allowed, sig) = (folder.path().join("signers"), folder.path().join("sig"));
    fs::write(&allowed, signers)?;
    fs::write(&sig, signature)?;
    // The `ssh-keygen` of Windows never sees the end of a pipe, but it does of a file.
    let content = folder.path().join("text");
    fs::write(&content, text)?;
    let status = platform::program("ssh-keygen")
        .args(["-Y", "verify", "-I", SIGNER, "-n", NAMESPACE, "-f"])
        .arg(&allowed)
        .arg("-s")
        .arg(&sig)
        .stdin(fs::File::open(&content)?)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    Ok(status.success())
}

/// The sum listed for exactly `name`.
fn listed<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.split_once("  ")?;
        (file == name).then_some(sum)
    })
}

/// The file an update replaces: the AppImage that is running, else this program.
fn installed() -> io::Result<PathBuf> {
    if let Some(image) = std::env::var_os("APPIMAGE") {
        return Ok(image.into());
    }
    let program = std::env::current_exe()?;
    if program.components().any(|c| c.as_os_str() == "target") {
        return Err(io::Error::other(
            "this is a development build: update it from the sources",
        ));
    }
    Ok(program)
}

fn sum_of(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::default();
    let mut block = vec![0; 1 << 16];
    loop {
        match io::Read::read(&mut file, &mut block)? {
            0 => return Ok(hash.finalize_hex()),
            read => hash.update(&block[..read]),
        }
    }
}

/// Downloads release `tag`, verifies it and puts it in place of the running program,
/// which it returns. Blocks. Nothing changes unless every check passes.
pub fn install(tag: &str) -> io::Result<PathBuf> {
    let refuse = |why: &str| Err(io::Error::other(why.to_owned()));
    if !SIGNERS
        .lines()
        .any(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        return refuse("this build has no release key, so it cannot verify an update");
    }
    let Some([major, minor, patch]) = version(tag) else {
        return refuse("the release has no version");
    };
    let target = installed()?;
    let release = format!("{DOWNLOADS}/v{major}.{minor}.{patch}");
    let sums = fetch(&format!("{release}/SHA256SUMS"))?;
    let signature = fetch(&format!("{release}/SHA256SUMS.sig"))?;
    if !signed(SIGNERS, &sums, &signature)? {
        return refuse("the release is not signed with the Pr00fview key");
    }
    // The name carries the version, so an older signed release cannot pass as this one.
    let name = format!("Pr00fview-{major}.{minor}.{patch}-x86_64.AppImage");
    let sums = String::from_utf8(sums).map_err(io::Error::other)?;
    let Some(expected) = listed(&sums, &name) else {
        return refuse("the signed sums do not list this version");
    };
    download(&format!("{release}/{name}"), expected, &target).map_err(|e| match e.kind() {
        io::ErrorKind::InvalidData => {
            io::Error::other("the download does not match its signed sum")
        }
        _ => e,
    })?;
    Ok(target)
}

/// Downloads the program at `url` to `target`, which changes only if its SHA-256 is `sum`.
pub(crate) fn download(url: &str, sum: &str, target: &Path) -> io::Result<()> {
    let folder = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let file = tempfile::NamedTempFile::new_in(folder)?;
    let status = curl(url, MAX_APP)
        .arg("--output")
        .arg(file.path())
        .status()?;
    if !status.success() {
        return Err(io::Error::other("the download failed"));
    }
    place(file, sum, target)
}

/// Puts a downloaded program in place if it is the expected one.
fn place(file: tempfile::NamedTempFile, sum: &str, target: &Path) -> io::Result<()> {
    if sum_of(file.path())? != sum {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the download does not match its sum",
        ));
    }
    platform::make_executable(file.path())?;
    file.persist(target).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_a_later_version_is_an_update() {
        assert_eq!(later("v0.3.0", "0.2.0"), Some("v0.3.0".into()));
        assert_eq!(later("v0.10.0", "0.9.9"), Some("v0.10.0".into()));
        for tag in ["v0.2.0", "v0.1.9", "nightly", "v1.0", "v1.0.0-rc1"] {
            assert_eq!(later(tag, "0.2.0"), None, "{tag}");
        }
    }

    #[test]
    fn a_download_takes_the_place_of_a_program_only_with_the_expected_sum() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("tool");
        fs::write(&target, "old").unwrap();
        let downloaded = || {
            let mut file = tempfile::NamedTempFile::new_in(folder.path()).unwrap();
            file.write_all(b"new").unwrap();
            file
        };
        let refused = place(downloaded(), &"0".repeat(64), &target).unwrap_err();
        // How the updater knows that it was the sum.
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        // Nothing of it is left behind.
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        let sum = sum_of(downloaded().path()).unwrap();
        place(downloaded(), &sum, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        #[cfg(unix)]
        assert_eq!(
            platform::mode(&fs::metadata(&target).unwrap()) & 0o777,
            0o755
        );
    }

    #[test]
    fn a_sum_is_found_only_under_its_exact_name() {
        let sums = "abc  Pr00fview-0.3.0-x86_64.AppImage\n";
        assert_eq!(listed(sums, "Pr00fview-0.3.0-x86_64.AppImage"), Some("abc"));
        assert_eq!(listed(sums, "Pr00fview-0.4.0-x86_64.AppImage"), None);
    }

    #[test]
    fn only_a_signature_of_an_allowed_key_over_the_same_bytes_passes() {
        let folder = tempfile::tempdir().unwrap();
        let (key, sums) = (folder.path().join("key"), folder.path().join("sums"));
        let run = |args: &[&str]| {
            let status = Command::new("ssh-keygen")
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
        };
        run(&["-q", "-t", "ed25519", "-N", "", "-f", key.to_str().unwrap()]);
        fs::write(&sums, "sums\n").unwrap();
        let (key_path, sums_path) = (key.to_str().unwrap(), sums.to_str().unwrap());
        run(&["-Y", "sign", "-f", key_path, "-n", NAMESPACE, sums_path]);
        let public = fs::read_to_string(key.with_extension("pub")).unwrap();
        let allowed = format!("{SIGNER} {public}");
        let signature = fs::read(folder.path().join("sums.sig")).unwrap();
        assert!(signed(&allowed, b"sums\n", &signature).unwrap());
        assert!(!signed(&allowed, b"other\n", &signature).unwrap());
        assert!(!signed("pr00fview ssh-ed25519 AAAA\n", b"sums\n", &signature).unwrap());
    }

    #[test]
    fn every_built_in_key_is_listed_for_the_signer_that_is_verified() {
        let keys = SIGNERS
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'));
        for line in keys {
            assert!(line.starts_with(&format!("{SIGNER} ssh-")), "{line}");
        }
    }
}
