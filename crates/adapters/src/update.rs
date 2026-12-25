//! Updates from the GitHub releases of Pr00fview, with no server of our own.
//!
//! A release carries the AppImage, the two programs for Windows, `SHA256SUMS` and
//! `SHA256SUMS.sig`. Nothing is installed unless the sums are signed by a key built into this
//! app and the file of this system matches them.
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

pub(crate) fn version(text: &str) -> Option<[u64; 3]> {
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

/// What a program that could not be started leaves the user to do.
fn missing(program: &str) -> impl Fn(io::Error) -> io::Error {
    let hint = match (cfg!(windows), program) {
        (true, "ssh-keygen") => " (Settings, Optional features, OpenSSH Client)",
        _ => "",
    };
    let why = format!("{program} is needed to update and was not found{hint}");
    move |error| match error.kind() {
        io::ErrorKind::NotFound => io::Error::new(io::ErrorKind::NotFound, why.clone()),
        _ => error,
    }
}

pub(crate) fn fetch(url: &str) -> io::Result<Vec<u8>> {
    let out = curl(url, MAX_TEXT).output().map_err(missing("curl"))?;
    match out.status.success() {
        true => Ok(out.stdout),
        false => Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        )),
    }
}

/// The tag of the latest release, when it is later than `current`. Blocks.
pub fn check(current: &str) -> io::Result<Option<String>> {
    if let Ok(program) = installed() {
        platform::forget_replaced(&program);
    }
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
        .status()
        .map_err(missing("ssh-keygen"))?;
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

/// What a release calls each file of this system, and the file that it replaces.
fn wanted(version: &str, target: &Path) -> Vec<(String, PathBuf)> {
    let name = |kind: &str| format!("Pr00fview-{version}-x86_64.{kind}");
    if cfg!(not(windows)) {
        return vec![(name("AppImage"), target.to_owned())];
    }
    // The program and its twin for the terminal, unless only one of them was kept.
    ["exe", "com"]
        .map(|kind| (name(kind), target.with_extension(kind)))
        .into_iter()
        .filter(|(_, file)| file.is_file())
        .collect()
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
    // The names carry the version, so an older signed release cannot pass as this one.
    let sums = String::from_utf8(sums).map_err(io::Error::other)?;
    let folder = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let version = format!("{major}.{minor}.{patch}");
    let mut files = Vec::new();
    for (name, file) in wanted(&version, &target) {
        let Some(expected) = listed(&sums, &name) else {
            return refuse("the signed sums do not list this version");
        };
        let url = format!("{release}/{name}");
        let new = verified(&url, expected, folder).map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData => {
                io::Error::other("the download does not match its signed sum")
            }
            _ => e,
        })?;
        files.push((new, file));
    }
    platform::replace(files)?;
    platform::list_version(&target, &version);
    Ok(target)
}

/// Downloads the program at `url` to `target`, which changes only if its SHA-256 is `sum`.
pub(crate) fn download(url: &str, sum: &str, target: &Path) -> io::Result<()> {
    let folder = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let file = verified(url, sum, folder)?;
    file.persist(target).map_err(|e| e.error)?;
    Ok(())
}

/// The program at `url`, in a file of `folder` that is only kept if it is put in its place.
fn verified(url: &str, sum: &str, folder: &Path) -> io::Result<tempfile::NamedTempFile> {
    let file = tempfile::NamedTempFile::new_in(folder)?;
    let status = curl(url, MAX_APP)
        .arg("--output")
        .arg(file.path())
        .status()
        .map_err(missing("curl"))?;
    if !status.success() {
        return Err(io::Error::other("the download failed"));
    }
    expected(file, sum)
}

/// `file`, ready to run, if it is the one with this sum.
fn expected(file: tempfile::NamedTempFile, sum: &str) -> io::Result<tempfile::NamedTempFile> {
    if sum_of(file.path())? != sum {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the download does not match its sum",
        ));
    }
    platform::make_executable(file.path())?;
    Ok(file)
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
        let refused = expected(downloaded(), &"0".repeat(64)).unwrap_err();
        // How the updater knows that it was the sum.
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        // Nothing of it is left behind.
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        let sum = sum_of(downloaded().path()).unwrap();
        let new = expected(downloaded(), &sum).unwrap();
        platform::replace(vec![(new, target.clone())]).unwrap();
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

    #[test]
    fn each_system_updates_with_its_own_files() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("pr00fview.exe");
        fs::write(&target, "").unwrap();
        let names = || -> Vec<String> {
            let files = wanted("0.4.0", &target).into_iter();
            files.map(|(name, _)| name).collect()
        };
        #[cfg(unix)]
        assert_eq!(names(), ["Pr00fview-0.4.0-x86_64.AppImage"]);
        #[cfg(windows)]
        {
            assert_eq!(names(), ["Pr00fview-0.4.0-x86_64.exe"]);
            fs::write(target.with_extension("com"), "").unwrap();
            let both = ["Pr00fview-0.4.0-x86_64.exe", "Pr00fview-0.4.0-x86_64.com"];
            assert_eq!(names(), both);
        }
    }

    /// The window that updates and the service of its terminals run from the file they replace.
    #[cfg(windows)]
    #[test]
    fn a_program_is_replaced_while_it_runs_and_put_back_if_the_rest_cannot_be() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("pr00fview.exe");
        let system = std::env::var_os("SystemRoot").unwrap();
        let ping = Path::new(&system).join(r"System32\ping.exe");
        fs::copy(&ping, &target).unwrap();
        let mut running = platform::program(&target)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let new = |text: &str| {
            let mut file = tempfile::NamedTempFile::new_in(folder.path()).unwrap();
            file.write_all(text.as_bytes()).unwrap();
            file
        };
        let left = || fs::read_dir(folder.path()).unwrap().count();
        let nowhere = folder.path().join("missing").join("pr00fview.com");
        let failed = vec![(new("one"), target.clone()), (new("two"), nowhere)];
        assert!(platform::replace(failed).is_err());
        assert_eq!(fs::read(&target).unwrap(), fs::read(&ping).unwrap());
        assert_eq!(left(), 1);
        for text in ["one", "two"] {
            platform::replace(vec![(new(text), target.clone())]).unwrap();
            assert_eq!(fs::read_to_string(&target).unwrap(), text);
        }
        assert!(running.try_wait().unwrap().is_none());
        assert_eq!(left(), 2, "what still runs stays aside");
        running.kill().unwrap();
        running.wait().unwrap();
        let mine = folder.path().join("pr00fview.exe.older");
        fs::write(&mine, "").unwrap();
        platform::forget_replaced(&target);
        assert_eq!(left(), 2);
        assert!(target.is_file() && mine.is_file());
    }
}
