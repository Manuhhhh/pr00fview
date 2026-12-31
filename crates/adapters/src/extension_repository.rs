//! Installing the extensions of a GitHub repository. Git downloads it to a temporary folder and
//! each extension is copied from there like one of a local folder: nothing of it runs.
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use pr00fview_core::domain::{
    markdown::Block,
    panel::Category,
    remote::{ExtensionLink, Offer, OfferedExtension},
};

use crate::{
    bounded::bounded, extension_releases, external, highlight, icons, markdown, platform, update,
};

/// SSH only counts for who has Git rewrite the links of GitHub to it.
pub(crate) const PROTOCOLS: &str = "https:ssh";
const LIMIT: Duration = Duration::from_secs(120);
/// Most extensions installed from one repository.
const MOST: usize = 32;
const MAX_README: u64 = 1024 * 1024;
/// Most characters of its title, and of its first paragraph.
const MAX_INTRODUCTION: usize = 400;

/// Installs what `link` names, like [`fetch`] and [`Download::install`]. Blocks.
pub fn install(
    link: &ExtensionLink,
    place: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> io::Result<Vec<PathBuf>> {
    fetch(link)?.install(place)
}

/// Extensions in a temporary folder, which goes away with this.
pub struct Download {
    link: ExtensionLink,
    /// Whether later releases are looked for once it is installed.
    followed: bool,
    root: PathBuf,
    extensions: Vec<PathBuf>,
    _staging: tempfile::TempDir,
}

/// Downloads what `link` names, which is the latest release when it names no branch or tag and
/// there is one. Installs nothing. Blocks.
pub fn fetch(link: &ExtensionLink) -> io::Result<Download> {
    let latest = match &link.reference {
        None => extension_releases::latest(&link.repository)?,
        Some(_) => None,
    };
    fetch_selected(&address(&link.repository), PROTOCOLS, link.clone(), latest)
}

fn fetch_selected(
    url: &str,
    protocols: &str,
    mut link: ExtensionLink,
    latest: Option<String>,
) -> io::Result<Download> {
    let staging = tempfile::tempdir()?;
    let (root, followed) = if let Some(tag) = latest {
        let root = download_release(url, protocols, &link.repository, &tag, staging.path())?;
        link.reference = Some(tag);
        (root, true)
    } else {
        download(url, protocols, &link, staging.path())?
    };
    let extensions = extensions(&inside(&root, &link, &link.folder)?)?;
    Ok(Download {
        link,
        followed,
        root,
        extensions,
        _staging: staging,
    })
}

impl Download {
    /// Gives each extension to `place`, which copies it and returns where it went. When one is
    /// refused, those already placed are removed. Blocks.
    pub fn install(
        &self,
        place: &dyn Fn(&Path) -> io::Result<PathBuf>,
    ) -> io::Result<Vec<PathBuf>> {
        let placed = self.put(place)?;
        let repository = &self.link.repository;
        if self.followed {
            let release = self.link.reference.as_deref();
            if let Err(error) = extension_releases::remember(repository, release, &placed) {
                eprintln!("pr00fview: updates of {repository} will not be found: {error}");
            }
        }
        Ok(placed.into_iter().map(|one| one.to).collect())
    }

    fn put(&self, place: &dyn Fn(&Path) -> io::Result<PathBuf>) -> io::Result<Vec<Placed>> {
        let mut placed: Vec<Placed> = Vec::new();
        for extension in &self.extensions {
            match place(extension) {
                Ok(to) => placed.push(Placed {
                    to,
                    folder: extension
                        .strip_prefix(&self.root)
                        .ok()
                        .and_then(platform::portable)
                        .unwrap_or_default(),
                }),
                Err(error) => {
                    let name = extension.file_name().unwrap_or_default().to_string_lossy();
                    let mut why = format!("{name}: {error}");
                    // Each was created by this call, so it holds nothing else.
                    for Placed { to, .. } in placed {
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

    /// What it would install. An extension that would be refused is an error here too.
    pub fn offer(&self) -> io::Result<Offer> {
        let extensions = self.extensions.iter().map(|e| offered(e));
        let extensions = extensions.collect::<io::Result<Vec<_>>>()?;
        let (title, description) = introduction(&self.root.join(&self.link.folder));
        let last = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
        let title = title.unwrap_or_else(|| match (&*extensions, &*self.link.folder) {
            ([only], _) => only.name.clone(),
            (_, "") => last(&self.link.repository),
            (_, folder) => last(folder),
        });
        Ok(Offer {
            title,
            description,
            reference: self.link.reference.clone(),
            extensions,
        })
    }
}

/// What the extension in `folder` says of itself.
fn offered(folder: &Path) -> io::Result<OfferedExtension> {
    let own = folder.file_name().unwrap_or_default().to_string_lossy();
    // A logo that cannot be drawn does not keep it from being installed.
    let logo = icons::logo(folder).ok().flatten();
    if !folder.join(external::MANIFEST).is_file() {
        return Ok(OfferedExtension {
            folder: own.clone().into_owned(),
            name: own.into_owned(),
            brings: highlight::brings(folder)?,
            runs: false,
            logo,
        });
    }
    let found = external::manifest(folder)
        .map_err(|error| io::Error::new(error.kind(), format!("{own}: {error}")))?;
    let brings = match found.category {
        Some(Category::Tests) => "tests",
        Some(_) => "properties",
        None if found.viewer => "viewer",
        None if found.panel.is_some() => "panel",
        None if found.language.is_some() => "lsp",
        None => "linter",
    };
    Ok(OfferedExtension {
        folder: found.id,
        name: found.name,
        brings: vec![brings],
        runs: true,
        logo,
    })
}

/// The title and the first paragraph of the README of `folder`.
fn introduction(folder: &Path) -> (Option<String>, String) {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let readme = entries
        .filter(|e| e.file_name().eq_ignore_ascii_case("readme.md"))
        .find(|e| {
            let small = |m: fs::Metadata| m.is_file() && m.len() <= MAX_README;
            fs::symlink_metadata(e.path()).is_ok_and(small)
        });
    let text = readme.and_then(|e| fs::read_to_string(e.path()).ok());
    let blocks = markdown::parse(&text.unwrap_or_default());
    let short = |text: &str| -> String {
        let shown = |c: &char| !c.is_control() || c.is_whitespace();
        let text: String = text.chars().filter(shown).take(MAX_INTRODUCTION).collect();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let title = blocks.iter().find_map(|block| match block {
        Block::Heading { level: 1, text } => Some(short(&text.text)),
        _ => None,
    });
    let paragraph = blocks.iter().find_map(|block| match block {
        Block::Paragraph(text) => Some(short(&text.text)).filter(|text| !text.is_empty()),
        _ => None,
    });
    (
        title.filter(|title| !title.is_empty()),
        paragraph.unwrap_or_default(),
    )
}

pub(crate) fn address(repository: &str) -> String {
    format!("https://github.com/{repository}.git")
}

/// An installed extension, and its folder in the repository, with `/`.
pub(crate) struct Placed {
    pub to: PathBuf,
    pub folder: String,
}

pub(crate) fn refuse(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// The real path of `folder` of the repository downloaded to `root`.
pub(crate) fn inside(root: &Path, link: &ExtensionLink, folder: &str) -> io::Result<PathBuf> {
    // It may be a link to one of this machine.
    fs::canonicalize(root.join(folder))
        .ok()
        .filter(|f| f.is_dir() && f.starts_with(root))
        .ok_or_else(|| refuse(format!("{} has no folder {folder}", link.repository)))
}

/// Fetch only the published tag. Git clone --branch prefers a branch of the same name.
pub(crate) fn download_release(
    url: &str,
    protocols: &str,
    repository: &str,
    tag: &str,
    staging: &Path,
) -> io::Result<PathBuf> {
    let to = destination(repository, staging);
    run_git(
        git(protocols)
            .args(["init", "--quiet", "--template="])
            .arg(&to),
    )?;
    run_git(
        git(protocols)
            .current_dir(&to)
            .args([
                "fetch",
                "--quiet",
                "--depth",
                "1",
                "--no-tags",
                "--no-recurse-submodules",
                "--",
                url,
            ])
            .arg(format!("refs/tags/{tag}")),
    )?;
    run_git(git(protocols).current_dir(&to).args([
        "checkout",
        "--quiet",
        "--detach",
        "FETCH_HEAD",
    ]))?;
    finish(&to)
}

fn destination(repository: &str, staging: &Path) -> PathBuf {
    // An extension of data is installed under the name of its folder.
    staging.join(repository.rsplit('/').next().unwrap_or_default())
}

fn download(
    url: &str,
    protocols: &str,
    link: &ExtensionLink,
    staging: &Path,
) -> io::Result<(PathBuf, bool)> {
    let to = destination(&link.repository, staging);
    run_git(
        git(protocols)
            .args(["clone", "--quiet", "--depth", "1", "--no-tags"])
            .args(["--no-recurse-submodules", "--template="])
            .args(link.reference.iter().map(|name| format!("--branch={name}")))
            .arg("--")
            .arg(url)
            .arg(&to),
    )?;
    // An explicit branch stays on that branch, even if its name looks like a version.
    // Cloning a tag leaves HEAD detached.
    let followed = match &link.reference {
        None => true,
        Some(name) => {
            update::version(name).is_some()
                && !fs::read_to_string(to.join(".git/HEAD"))?.starts_with("ref:")
        }
    };
    Ok((finish(&to)?, followed))
}

fn finish(to: &Path) -> io::Result<PathBuf> {
    fs::remove_dir_all(to.join(".git"))?;
    fs::canonicalize(to)
}

fn git(protocols: &str) -> std::process::Command {
    let mut git = platform::program("git");
    git.args(["-c", "core.hooksPath=/dev/null"])
        // The files as they were published, whatever the system writes at the end of a line.
        .args(["-c", "core.autocrlf=false"])
        .args(platform::GIT_OPTIONS)
        // Nothing can answer a prompt here.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("GIT_ALLOW_PROTOCOL", protocols)
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    git
}

fn run_git(git: &mut std::process::Command) -> io::Result<()> {
    let out = bounded(git, None, LIMIT)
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
    Ok(())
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
pub(crate) mod tests {
    use super::*;
    use std::process::Command;

    pub(crate) fn git(root: &Path, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }

    pub(crate) fn write(root: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    pub(crate) fn commit(root: &Path) {
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "step"]);
    }

    pub(crate) fn repository(files: &[(&str, &str)]) -> tempfile::TempDir {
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

    fn fetch_from(url: &str, protocols: &str, link: ExtensionLink) -> io::Result<Download> {
        fetch_selected(url, protocols, link, None)
    }

    /// Installs into `to` as the app does, and returns the names of what was installed.
    fn installed(from: &Path, link: &ExtensionLink, to: &Path) -> io::Result<Vec<String>> {
        let place = |folder: &Path| match folder.join(external::MANIFEST).exists() {
            true => external::install(folder, to),
            false => highlight::install(folder, to),
        };
        let done = fetch_from(from.to_str().unwrap(), "file", link.clone())?.put(&place)?;
        let name = |p: PathBuf| p.file_name().unwrap().to_str().unwrap().to_owned();
        Ok(done.into_iter().map(|one| name(one.to)).collect())
    }

    fn left(to: &Path) -> usize {
        fs::read_dir(to).map_or(0, |entries| entries.count())
    }

    pub(crate) const ICONS: &str = r#"{"icons":{}}"#;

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

    fn offer(files: &[(&str, &str)], folder: &str) -> io::Result<Offer> {
        let from = repository(files);
        fetch_from(from.path().to_str().unwrap(), "file", link(None, folder))?.offer()
    }

    #[test]
    fn a_viewer_is_offered_as_an_executable_viewer() {
        let viewer = r#"{"manifest":1,"protocol":1,"id":"models","name":"Models","category":"viewer",
            "detect":{"file_suffixes":[".glb"]},"command":["run.sh"]}"#;
        let from = repository(&[
            ("viewer/pr00fview-extension.json", viewer),
            ("viewer/run.sh", ""),
            ("viewer/run.cmd", ""),
        ]);
        git(
            from.path(),
            &["update-index", "--chmod=+x", "viewer/run.sh"],
        );
        git(from.path(), &["commit", "-qm", "mode"]);
        let url = from.path().to_str().unwrap();
        let offer = fetch_from(url, "file", link(None, ""))
            .unwrap()
            .offer()
            .unwrap();
        assert_eq!(offer.extensions[0].brings, ["viewer"]);
        assert!(offer.extensions[0].runs);
    }

    #[test]
    fn a_repository_is_shown_by_its_readme_and_by_what_it_brings() {
        let icons = r##"{"logo":{"label":"T","background":"#000000","color":"#ffffff"}}"##;
        let panel = r#"{"manifest":1,"protocol":1,"id":"board","name":"Board","category":"panel",
            "icon":[[[0,0],[1,1]]],"command":["run.sh"]}"#;
        let from = repository(&[
            (
                "README.md",
                "![badge](b.png)\n\n# My *tools*\n\nTwo\nthings.\n\nMore.",
            ),
            ("colors/a.sublime-syntax", ""),
            ("colors/icons.json", icons),
            ("panel/pr00fview-extension.json", panel),
            ("panel/run.sh", ""),
            ("panel/run.cmd", ""),
        ]);
        git(from.path(), &["update-index", "--chmod=+x", "panel/run.sh"]);
        git(from.path(), &["commit", "-qm", "mode"]);
        let url = from.path().to_str().unwrap();
        let offer = fetch_from(url, "file", link(None, "")).unwrap().offer();
        let offer = offer.unwrap();
        assert_eq!(
            (&*offer.title, &*offer.description),
            ("My tools", "Two things.")
        );
        let [colors, panel] = &offer.extensions[..] else {
            panic!("{offer:?}");
        };
        assert_eq!(colors.brings, ["coloring", "icons"]);
        assert!(colors.logo.is_some() && !colors.runs);
        assert_eq!((&*panel.folder, &*panel.name), ("board", "Board"));
        assert!(panel.brings == ["panel"] && panel.runs && panel.logo.is_none());
    }

    #[test]
    fn without_a_readme_it_goes_by_its_name_and_a_wrong_one_is_told_before_installing() {
        let found = offer(&[("one/icons.json", ICONS), ("two/icons.json", ICONS)], "").unwrap();
        assert_eq!((&*found.title, &*found.description), ("pack", ""));
        let found = offer(&[("in/one/icons.json", ICONS)], "in/one").unwrap();
        assert_eq!(found.title, "one");
        let error = offer(&[("bad/pr00fview-extension.json", "{}")], "").unwrap_err();
        assert!(error.to_string().starts_with("bad: "), "{error}");
    }

    #[test]
    fn a_version_named_branch_is_explicit_and_is_not_followed_as_a_release() {
        let from = repository(&[("icons.json", ICONS)]);
        let root = from.path();
        git(root, &["branch", "v1.0.0"]);
        write(root, &[("tag.svg", "tag")]);
        commit(root);
        git(root, &["tag", "v1.0.0"]);
        let explicit =
            || fetch_from(root.to_str().unwrap(), "file", link(Some("v1.0.0"), "")).unwrap();
        let latest = fetch_selected(
            root.to_str().unwrap(),
            "file",
            link(None, ""),
            Some("v1.0.0".into()),
        )
        .unwrap();
        assert!(latest.root.join("tag.svg").exists());
        assert!(latest.followed);
        assert_eq!(latest.link.reference.as_deref(), Some("v1.0.0"));
        let branch = explicit();
        assert!(!branch.root.join("tag.svg").exists());
        assert!(!branch.followed);
        git(root, &["branch", "-D", "v1.0.0"]);
        let tag = explicit();
        assert!(tag.root.join("tag.svg").exists());
        assert!(tag.followed);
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
        let error = fetch_from(from, "file", link(None, ""))
            .unwrap()
            .put(&place)
            .err()
            .unwrap();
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
