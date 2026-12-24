//! Installing the extensions of a GitHub repository. Git downloads it to a temporary folder and
//! each extension is copied from there like one of a local folder: nothing of it runs.
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use pr00fview_core::domain::remote::ExtensionLink;

use crate::{bounded::bounded, external, highlight, platform};

const LIMIT: Duration = Duration::from_secs(120);
/// Most extensions installed from one repository.
const MOST: usize = 32;

/// Downloads what `link` names and gives each extension of it to `place`, which copies it and
/// returns where it went. When one is refused, those already placed are removed. Blocks.
pub fn install(
    link: &ExtensionLink,
    place: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> io::Result<Vec<PathBuf>> {
    let url = format!("https://github.com/{}.git", link.repository);
    // SSH only counts for who has Git rewrite the links of GitHub to it.
    install_from(&url, "https:ssh", link, place)
}

fn install_from(
    url: &str,
    protocols: &str,
    link: &ExtensionLink,
    place: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> io::Result<Vec<PathBuf>> {
    let staging = tempfile::tempdir()?;
    // An extension of data is installed under the name of its folder.
    let name = link.repository.rsplit('/').next().unwrap_or_default();
    let root = staging.path().join(name);
    download(url, protocols, link.reference.as_deref(), &root)?;
    let folder = root.join(&link.folder);
    // A folder of the repository may be a link to one of this machine.
    let real = fs::canonicalize(&folder)
        .ok()
        .filter(|f| f.is_dir() && fs::canonicalize(&root).is_ok_and(|root| f.starts_with(root)))
        .ok_or_else(|| refuse(format!("{} has no folder {}", link.repository, link.folder)))?;
    let mut placed = Vec::new();
    for extension in extensions(&real)? {
        match place(&extension) {
            Ok(to) => placed.push(to),
            Err(error) => {
                let name = extension.file_name().unwrap_or_default().to_string_lossy();
                let mut why = format!("{name}: {error}");
                // Each was created by this call, so it holds nothing else.
                for to in placed {
                    if let Err(left) = fs::remove_dir_all(&to) {
                        why += &format!("; {} could not be removed: {left}", to.display());
                    }
                }
                return Err(io::Error::new(error.kind(), why));
            }
        }
    }
    Ok(placed)
}

fn refuse(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Leaves the files of the last commit in `to`, without the data of Git.
fn download(url: &str, protocols: &str, reference: Option<&str>, to: &Path) -> io::Result<()> {
    let mut git = platform::program("git");
    git.args(["-c", "core.hooksPath=/dev/null"])
        // The files as they were published, whatever the system writes at the end of a line.
        .args(["-c", "core.autocrlf=false"])
        .args(platform::GIT_OPTIONS)
        .args(["clone", "--quiet", "--depth", "1", "--no-tags"])
        .args(["--no-recurse-submodules", "--template="])
        .args(reference.map(|name| format!("--branch={name}")))
        .arg("--")
        .arg(url)
        .arg(to)
        // Nothing can answer a prompt here.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("GIT_ALLOW_PROTOCOL", protocols)
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    let out = bounded(&mut git, None, LIMIT)
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => {
                io::Error::new(error.kind(), "git is needed to install from a link")
            }
            _ => error,
        })?
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "the download took too long"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        // GitHub asks for a user rather than say that there is nothing to see.
        if said.contains("could not read Username") {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the repository does not exist, or it is private and Git has no access to it",
            ));
        }
        return Err(io::Error::other(cause(&said).to_owned()));
    }
    fs::remove_dir_all(to.join(".git"))
}

/// What went wrong in what Git said: its last lines may only be advice.
fn cause(said: &str) -> &str {
    let mut lines = said.lines().filter(|l| !l.trim().is_empty());
    let fatal = lines.clone().find(|l| l.starts_with("fatal: "));
    fatal.or(lines.next_back()).unwrap_or("git failed")
}

fn is_extension(folder: &Path) -> bool {
    folder.join(external::MANIFEST).is_file() || highlight::is_extension(folder)
}

/// `folder` when it is an extension, else those directly inside it, by name.
fn extensions(folder: &Path) -> io::Result<Vec<PathBuf>> {
    if is_extension(folder) {
        return Ok(vec![folder.to_owned()]);
    }
    let mut found = highlight::extension_folders(folder);
    found.retain(|f| is_extension(f));
    match found.len() {
        0 => Err(refuse(
            "no extension there, nor in the folders directly inside".into(),
        )),
        n if n > MOST => Err(refuse(format!("more than {MOST} extensions"))),
        _ => Ok(found),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(root: &Path, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    fn commit(root: &Path) {
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "step"]);
    }

    fn repository(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        write(dir.path(), files);
        commit(dir.path());
        dir
    }

    fn link(reference: Option<&str>, folder: &str) -> ExtensionLink {
        ExtensionLink {
            repository: "o/pack".into(),
            reference: reference.map(str::to_owned),
            folder: folder.into(),
        }
    }

    /// Installs into `to` as the app does, and returns the names of what was installed.
    fn installed(from: &Path, link: &ExtensionLink, to: &Path) -> io::Result<Vec<String>> {
        let place = |folder: &Path| match folder.join(external::MANIFEST).exists() {
            true => external::install(folder, to),
            false => highlight::install(folder, to),
        };
        let done = install_from(from.to_str().unwrap(), "file", link, &place)?;
        let name = |p: PathBuf| p.file_name().unwrap().to_str().unwrap().to_owned();
        Ok(done.into_iter().map(name).collect())
    }

    fn left(to: &Path) -> usize {
        fs::read_dir(to).map_or(0, |entries| entries.count())
    }

    const ICONS: &str = r#"{"icons":{}}"#;

    #[test]
    fn a_repository_that_is_an_extension_takes_its_name_and_leaves_git_out() {
        let from = repository(&[("icons.json", ICONS), ("README.md", "hi")]);
        let to = tempfile::tempdir().unwrap();
        assert_eq!(
            installed(from.path(), &link(None, ""), to.path()).unwrap(),
            ["pack"]
        );
        assert!(to.path().join("pack/icons.json").is_file());
        assert!(!to.path().join("pack/.git").exists());
    }

    #[test]
    fn every_extension_directly_inside_is_installed_and_the_other_folders_are_not() {
        let from = repository(&[
            ("README.md", "hi"),
            ("docs/a.md", "a"),
            ("two/palettes.json", "{}"),
            ("one/icons.json", ICONS),
            ("deep/er/icons.json", ICONS),
        ]);
        let to = tempfile::tempdir().unwrap();
        let done = installed(from.path(), &link(None, ""), to.path()).unwrap();
        assert_eq!(done, ["one", "two"]);
        assert_eq!(left(to.path()), 2);
    }

    #[test]
    fn a_link_to_a_folder_of_a_branch_installs_only_that_one() {
        let from = repository(&[("one/icons.json", ICONS)]);
        git(from.path(), &["checkout", "-qb", "dev"]);
        write(from.path(), &[("in/two/icons.json", ICONS)]);
        commit(from.path());
        git(from.path(), &["checkout", "-q", "main"]);
        let to = tempfile::tempdir().unwrap();
        assert!(installed(from.path(), &link(None, "in/two"), to.path()).is_err());
        let done = installed(from.path(), &link(Some("dev"), "in/two"), to.path()).unwrap();
        assert_eq!(done, ["two"]);
        assert!(installed(from.path(), &link(Some("gone"), ""), to.path()).is_err());
        assert_eq!(left(to.path()), 1);
    }

    #[test]
    fn one_that_is_refused_takes_back_the_others_and_keeps_what_was_there() {
        let from = repository(&[("a/icons.json", ICONS), ("b/icons.json", ICONS)]);
        let to = tempfile::tempdir().unwrap();
        write(to.path(), &[("b/mine.txt", "mine")]);
        let error = installed(from.path(), &link(None, ""), to.path()).unwrap_err();
        assert!(error.to_string().starts_with("b: "), "{error}");
        assert!(!to.path().join("a").exists());
        assert_eq!(
            fs::read_to_string(to.path().join("b/mine.txt")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn what_could_not_be_taken_back_is_named() {
        let from = repository(&[("a/icons.json", ICONS), ("b/icons.json", ICONS)]);
        let place = |folder: &Path| match folder.ends_with("a") {
            true => Ok(PathBuf::from("/nowhere/a")),
            false => Err(refuse("no".into())),
        };
        let from = from.path().to_str().unwrap();
        let error = install_from(from, "file", &link(None, ""), &place).unwrap_err();
        assert!(
            error.to_string().contains("/nowhere/a could not be"),
            "{error}"
        );
    }

    #[test]
    fn the_cause_of_a_failed_download_is_not_its_advice() {
        let said = "git@github.com: Permission denied (publickey).\n\
                    fatal: Could not read from remote repository.\n\n\
                    Please make sure you have the correct access rights\n\
                    and the repository exists.\n";
        assert_eq!(cause(said), "fatal: Could not read from remote repository.");
        assert_eq!(cause("one\ntwo\n\n"), "two");
        assert_eq!(cause(""), "git failed");
    }

    #[test]
    fn a_repository_without_extensions_says_so() {
        let from = repository(&[("README.md", "hi")]);
        let to = tempfile::tempdir().unwrap();
        let error = installed(from.path(), &link(None, ""), to.path()).unwrap_err();
        assert!(error.to_string().contains("no extension"), "{error}");
        assert_eq!(left(to.path()), 0);
    }

    #[cfg(unix)]
    #[test]
    fn links_to_folders_of_this_machine_are_not_followed() {
        let mine = tempfile::tempdir().unwrap();
        write(mine.path(), &[("in/icons.json", ICONS)]);
        let from = repository(&[("one/icons.json", ICONS)]);
        std::os::unix::fs::symlink(mine.path(), from.path().join("out")).unwrap();
        commit(from.path());
        let to = tempfile::tempdir().unwrap();
        for folder in ["out", "out/in"] {
            let refused = installed(from.path(), &link(None, folder), to.path());
            assert!(refused.is_err(), "{folder}");
        }
        let done = installed(from.path(), &link(None, ""), to.path()).unwrap();
        assert_eq!(done, ["one"]);
    }
}
