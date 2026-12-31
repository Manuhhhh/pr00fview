//! Which release of a GitHub repository each extension came from, whether there is a later one,
//! and changing to it. Nothing downloaded runs, and a program that changed has to be allowed again.
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use pr00fview_core::domain::remote::{ExtensionLink, NewerRelease, ReleaseCheck, plain_name};
use serde_json::{Map, Value, json};

use crate::{
    extension_repository::{PROTOCOLS, Placed, address, download_release, inside, refuse},
    external, highlight, preferences,
    sha256::Sha256,
    update,
};

/// An installed extension that came from a repository.
#[derive(PartialEq)]
struct Origin {
    installed: PathBuf,
    repository: String,
    /// Its folder in the repository, with `/`.
    folder: String,
    /// The tag; `None` when there was no release yet.
    release: Option<String>,
    /// What its files held.
    digest: String,
}

fn list() -> io::Result<PathBuf> {
    Ok(preferences::config_dir()?.join("pr00fview/extension-releases.json"))
}

/// The tag of the latest release of `repository`; `None` when it has none, or is private.
/// Blocks, and it goes to the network.
pub fn latest(repository: &str) -> io::Result<Option<String>> {
    let url = format!("https://api.github.com/repos/{repository}/releases/latest");
    match update::fetch(&url) {
        Ok(answer) => tag_of(&answer).map(Some),
        Err(error) if error.to_string().ends_with("error: 404") => Ok(None),
        Err(error) => Err(error),
    }
}

fn tag_of(answer: &[u8]) -> io::Result<String> {
    let release: Value = serde_json::from_slice(answer)?;
    let tag = release["tag_name"].as_str().filter(|tag| plain_name(tag));
    let tag = tag.ok_or_else(|| refuse("the tag of the latest release cannot be used".into()))?;
    Ok(tag.to_owned())
}

/// Whether the release `tag` replaces `installed`. The latest one of a repository that does not
/// number its releases is any other than the installed one.
fn replaces(tag: &str, installed: Option<&str>) -> bool {
    let Some(installed) = installed else {
        return true;
    };
    match (update::version(tag), update::version(installed)) {
        (Some(new), Some(old)) => new > old,
        _ => tag != installed,
    }
}

/// What every file of `folder` holds, as one text.
fn digest(folder: &Path) -> io::Result<String> {
    fn look(folder: &Path, hash: &mut Sha256) -> io::Result<()> {
        let mut entries = fs::read_dir(folder)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let (name, kind) = (entry.file_name(), entry.file_type()?);
            let bytes = match kind.is_file() {
                true => fs::read(entry.path())?,
                false => Vec::new(),
            };
            hash.update(&[u8::from(kind.is_dir())]);
            for field in [name.as_encoded_bytes(), &bytes] {
                hash.update(&(field.len() as u64).to_le_bytes());
                hash.update(field);
            }
            if kind.is_dir() {
                look(&entry.path(), hash)?;
                hash.update(&[2]);
            }
        }
        Ok(())
    }
    let mut hash = Sha256::new();
    look(folder, &mut hash)?;
    Ok(hash.finalize_hex())
}

/// Those of `file` that are still installed.
fn read(file: &Path) -> io::Result<Vec<Origin>> {
    let bytes = match fs::read(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read?,
    };
    let stored: Map<String, Value> = serde_json::from_slice(&bytes)?;
    let origin = |(installed, value): (String, Value)| {
        let text = |name: &str| value[name].as_str().map(str::to_owned);
        Some(Origin {
            installed: installed.into(),
            repository: text("repository")?,
            folder: text("folder")?,
            release: text("release"),
            digest: text("digest")?,
        })
    };
    let origins = stored.into_iter().filter_map(origin);
    Ok(origins.filter(|o| o.installed.is_dir()).collect())
}

fn write(file: &Path, origins: &[Origin]) -> io::Result<()> {
    let stored: Map<String, Value> = origins
        .iter()
        .filter_map(|o| {
            let value = json!({
                "repository": o.repository,
                "folder": o.folder,
                "release": o.release,
                "digest": o.digest,
            });
            Some((o.installed.to_str()?.to_owned(), value))
        })
        .collect();
    preferences::write_atomic(file, &serde_json::to_vec_pretty(&stored)?)
}

/// Forgets where the extension in `installed` came from: another one was put there.
pub fn forget(installed: &Path) -> io::Result<()> {
    let file = list()?;
    let mut origins = read(&file)?;
    let before = origins.len();
    origins.retain(|o| o.installed != installed);
    match origins.len() == before {
        true => Ok(()),
        false => write(&file, &origins),
    }
}

/// Keeps where the extensions in `placed` came from.
pub(crate) fn remember(
    repository: &str,
    release: Option<&str>,
    placed: &[Placed],
) -> io::Result<()> {
    remember_in(&list()?, repository, release, placed)
}

fn remember_in(
    file: &Path,
    repository: &str,
    release: Option<&str>,
    placed: &[Placed],
) -> io::Result<()> {
    let mut origins = read(file)?;
    origins.retain(|o| placed.iter().all(|one| one.to != o.installed));
    for one in placed {
        origins.push(Origin {
            installed: one.to.clone(),
            repository: repository.to_owned(),
            folder: one.folder.clone(),
            release: release.map(str::to_owned),
            digest: digest(&one.to)?,
        });
    }
    write(file, &origins)
}

/// Looks for a later release of every repository that extensions came from. Blocks, and it goes
/// to the network when there is any.
pub fn check() -> io::Result<ReleaseCheck> {
    check_in(&list()?, &latest)
}

fn check_in(
    file: &Path,
    latest: &dyn Fn(&str) -> io::Result<Option<String>>,
) -> io::Result<ReleaseCheck> {
    let mut repositories: BTreeMap<String, Vec<Origin>> = BTreeMap::new();
    for origin in read(file)? {
        let of = repositories.entry(origin.repository.clone());
        of.or_default().push(origin);
    }
    let mut found = ReleaseCheck {
        repositories: repositories.len(),
        ..ReleaseCheck::default()
    };
    for (repository, origins) in repositories {
        let tag = match latest(&repository) {
            Ok(Some(tag)) => tag,
            Ok(None) => continue,
            Err(error) => {
                found.problems.push(format!("{repository}: {error}"));
                continue;
            }
        };
        let old = origins.into_iter();
        let old = old.filter(|o| replaces(&tag, o.release.as_deref()));
        let installed: Vec<PathBuf> = old.map(|o| o.installed).collect();
        if !installed.is_empty() {
            found.newer.push(NewerRelease {
                repository,
                tag,
                installed,
            });
        }
    }
    Ok(found)
}

/// Puts the extensions of `newer` in the place of the installed ones: all of them or, when one
/// cannot be, none. One that was changed on this machine is left as it is. Blocks.
pub fn install(newer: &NewerRelease) -> io::Result<()> {
    install_from(&address(&newer.repository), PROTOCOLS, &list()?, newer)
}

fn install_from(url: &str, protocols: &str, file: &Path, newer: &NewerRelease) -> io::Result<()> {
    let (origins, swaps) = prepare(url, protocols, file, newer)?;
    apply(file, &origins, swaps)
}

fn prepare(
    url: &str,
    protocols: &str,
    file: &Path,
    newer: &NewerRelease,
) -> io::Result<(Vec<Origin>, Vec<Swap>)> {
    let mut origins = read(file)?;
    for path in &newer.installed {
        let Some(origin) = origins
            .iter()
            .find(|o| o.installed == *path && o.repository == newer.repository)
        else {
            return Err(refuse(format!(
                "{} is no longer installed from this repository",
                path.display()
            )));
        };
        if !replaces(&newer.tag, origin.release.as_deref()) {
            return Err(refuse(format!(
                "{} is no longer an update for {}",
                newer.tag,
                path.display()
            )));
        }
        unchanged(path, path, &origin.digest)?;
    }
    let staging = tempfile::tempdir()?;
    let link = ExtensionLink {
        repository: newer.repository.clone(),
        reference: Some(newer.tag.clone()),
        folder: String::new(),
    };
    let root = download_release(url, protocols, &link.repository, &newer.tag, staging.path())?;
    // Another update may have finished while the release was downloading.
    if read(file)? != origins {
        return Err(refuse(
            "the installed extensions changed during download; check for updates again".into(),
        ));
    }
    let wanted =
        |o: &Origin| o.repository == newer.repository && newer.installed.contains(&o.installed);
    let mut swaps = Vec::new();
    for origin in origins.iter_mut().filter(|o| wanted(o)) {
        let swap = Swap::prepare(&inside(&root, &link, &origin.folder)?, origin)?;
        origin.release = Some(newer.tag.clone());
        origin.digest = digest(&swap.new)?;
        swaps.push(swap);
    }
    Ok((origins, swaps))
}

fn apply(file: &Path, origins: &[Origin], swaps: Vec<Swap>) -> io::Result<()> {
    let done = swaps
        .iter()
        .try_for_each(Swap::exchange)
        .and_then(|()| write(file, origins));
    let Err(error) = done else {
        return Ok(());
    };
    let mut why = error.to_string();
    for swap in swaps {
        if let Err(left) = swap.restore() {
            // What was there is not thrown away with the rest.
            let kept = swap.folder.keep();
            why += &format!("; what was installed is in {}: {left}", kept.display());
        }
    }
    Err(io::Error::new(error.kind(), why))
}

fn unchanged(folder: &Path, installed: &Path, expected: &str) -> io::Result<()> {
    if digest(folder)? != expected {
        return Err(refuse(format!(
            "{} was changed on this machine; delete it to install the new release",
            installed.display()
        )));
    }
    Ok(())
}

/// An extension about to take the place of another one.
struct Swap {
    /// Beside the folder of the extensions, which is watched: there a rename is enough, and what
    /// is half copied is not taken for an extension.
    folder: tempfile::TempDir,
    new: PathBuf,
    old: PathBuf,
    expected: String,
    installed: PathBuf,
}

impl Swap {
    fn prepare(source: &Path, origin: &Origin) -> io::Result<Self> {
        let installed = &origin.installed;
        let above = installed.parent().and_then(Path::parent);
        let folder = tempfile::tempdir_in(above.ok_or(io::ErrorKind::InvalidInput)?)?;
        let program = |folder: &Path| folder.join(external::MANIFEST).exists();
        let place = folder.path().join("new");
        let new = match program(source) {
            true => external::install(source, &place)?,
            false => highlight::install(source, &place)?,
        };
        if program(source) != program(installed) || new.file_name() != installed.file_name() {
            return Err(refuse(format!(
                "{} is another extension in the new release",
                installed.display()
            )));
        }
        Ok(Self {
            expected: origin.digest.clone(),
            old: folder.path().join("old"),
            folder,
            new,
            installed: installed.to_owned(),
        })
    }

    fn exchange(&self) -> io::Result<()> {
        fs::rename(&self.installed, &self.old)?;
        // Check the actual original moved aside, including edits during the download.
        unchanged(&self.old, &self.installed, &self.expected)?;
        fs::rename(&self.new, &self.installed)
    }

    /// Takes back an exchange, whole or half done.
    fn restore(&self) -> io::Result<()> {
        if !self.old.exists() {
            return Ok(());
        }
        if self.installed.exists() {
            fs::rename(&self.installed, &self.new)?;
        }
        fs::rename(&self.old, &self.installed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension_repository::tests::{ICONS, commit, git, repository, write as put};

    struct Machine {
        remote: tempfile::TempDir,
        home: tempfile::TempDir,
    }

    impl Machine {
        /// With `one` and `two` of the release `v1.0.0` installed, and `v1.1.0` published with
        /// `files` changed.
        fn new(files: &[(&str, &str)]) -> Self {
            let remote = repository(&[("one/icons.json", ICONS), ("two/icons.json", ICONS)]);
            git(remote.path(), &["tag", "v1.0.0"]);
            let home = tempfile::tempdir().unwrap();
            let this = Self { remote, home };
            let placed: Vec<Placed> = ["one", "two"]
                .map(|name| Placed {
                    to: highlight::install(&this.remote.path().join(name), &this.place()).unwrap(),
                    folder: name.into(),
                })
                .into();
            remember_in(&this.list(), "o/pack", Some("v1.0.0"), &placed).unwrap();
            put(this.remote.path(), files);
            commit(this.remote.path());
            git(this.remote.path(), &["tag", "v1.1.0"]);
            this
        }

        fn place(&self) -> PathBuf {
            self.home.path().join("extensions")
        }

        fn list(&self) -> PathBuf {
            self.home.path().join("list.json")
        }

        fn check(&self, latest: &str) -> Vec<NewerRelease> {
            let found = check_in(&self.list(), &|_| Ok(Some(latest.into()))).unwrap();
            assert_eq!(found.repositories, 1);
            found.newer
        }

        fn update(&self) -> io::Result<()> {
            let newer = self.check("v1.1.0").remove(0);
            install_from(
                self.remote.path().to_str().unwrap(),
                "file",
                &self.list(),
                &newer,
            )
        }

        fn has(&self, file: &str) -> bool {
            self.place().join(file).exists()
        }

        /// Only the extensions and the list: nothing of an update is left behind.
        fn is_clean(&self) -> bool {
            let count = |folder: &Path| fs::read_dir(folder).unwrap().count();
            count(self.home.path()) == 2 && count(&self.place()) == 2
        }
    }

    #[test]
    fn a_later_release_takes_the_place_of_every_extension_and_is_then_the_installed_one() {
        let machine = Machine::new(&[("one/a.svg", "a"), ("two/b.svg", "b")]);
        assert!(machine.check("v1.0.0").is_empty());
        assert!(machine.check("v0.9.0").is_empty());
        let newer = machine.check("v1.1.0");
        assert_eq!(newer[0].installed.len(), 2);
        machine.update().unwrap();
        assert!(machine.has("one/a.svg") && machine.has("two/b.svg"));
        assert!(machine.check("v1.1.0").is_empty());
        assert!(machine.is_clean());
    }

    #[test]
    fn one_changed_on_this_machine_keeps_all_as_they_are() {
        let machine = Machine::new(&[("one/a.svg", "a")]);
        fs::write(machine.place().join("two/mine.svg"), "mine").unwrap();
        let error = machine.update().unwrap_err();
        assert!(
            error.to_string().contains("changed on this machine"),
            "{error}"
        );
        assert!(machine.has("two/mine.svg") && !machine.has("one/a.svg"));
        assert_eq!(machine.check("v1.1.0").len(), 1);
    }

    #[test]
    fn an_edit_after_preparation_restores_both_originals() {
        let machine = Machine::new(&[("one/a.svg", "a"), ("two/b.svg", "b")]);
        let file = machine.list();
        let before = fs::read(&file).unwrap();
        let newer = machine.check("v1.1.0").remove(0);
        let (origins, swaps) = prepare(
            machine.remote.path().to_str().unwrap(),
            "file",
            &file,
            &newer,
        )
        .unwrap();
        let local = swaps[1].installed.join("mine.svg");
        fs::write(&local, "mine").unwrap();
        let error = apply(&file, &origins, swaps).unwrap_err();
        assert!(
            error.to_string().contains("changed on this machine"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(local).unwrap(), "mine");
        assert!(machine.has("one/icons.json") && machine.has("two/icons.json"));
        assert!(!machine.has("one/a.svg") && !machine.has("two/b.svg"));
        assert_eq!(fs::read(file).unwrap(), before);
        assert!(machine.is_clean());
    }

    #[test]
    fn a_saved_offer_cannot_downgrade_a_newer_installation() {
        let machine = Machine::new(&[("one/a.svg", "a")]);
        let saved = machine.check("v1.1.0").remove(0);
        let remote = machine.remote.path();
        put(remote, &[("two/b.svg", "b")]);
        commit(remote);
        git(remote, &["tag", "v1.2.0"]);
        let install = |offer: &NewerRelease| {
            install_from(remote.to_str().unwrap(), "file", &machine.list(), offer)
        };
        install(&machine.check("v1.2.0").remove(0)).unwrap();
        let before = fs::read(machine.list()).unwrap();
        assert!(install(&saved).is_err());
        assert!(machine.has("one/a.svg") && machine.has("two/b.svg"));
        assert_eq!(fs::read(machine.list()).unwrap(), before);
        assert!(machine.is_clean());
    }

    #[test]
    fn a_release_requires_the_tag_even_when_a_branch_has_its_name() {
        let machine = Machine::new(&[("one/tag.svg", "tag")]);
        let remote = machine.remote.path();
        git(remote, &["tag", "-d", "v1.1.0"]);
        git(remote, &["branch", "v1.1.0", "v1.0.0"]);
        let before = fs::read(machine.list()).unwrap();
        assert!(machine.update().is_err());
        assert_eq!(fs::read(machine.list()).unwrap(), before);
        git(remote, &["tag", "v1.1.0"]);
        machine.update().unwrap();
        assert!(machine.has("one/tag.svg"));
        assert!(machine.check("v1.1.0").is_empty());
    }

    #[test]
    fn a_release_without_one_of_them_changes_none() {
        let machine = Machine::new(&[("one/a.svg", "a")]);
        git(machine.remote.path(), &["rm", "-rq", "two"]);
        commit(machine.remote.path());
        git(machine.remote.path(), &["tag", "-f", "v1.1.0"]);
        let error = machine.update().unwrap_err();
        assert!(error.to_string().contains("no folder two"), "{error}");
        assert!(!machine.has("one/a.svg") && machine.has("two/icons.json"));
        assert!(machine.is_clean());
    }

    #[test]
    fn what_was_exchanged_goes_back_when_another_cannot_be() {
        let machine = Machine::new(&[("one/a.svg", "a")]);
        let source = machine.remote.path().join("one");
        let origins = read(&machine.list()).unwrap();
        let origin = origins.iter().find(|o| o.folder == "one").unwrap();
        let swap = Swap::prepare(&source, origin).unwrap();
        swap.exchange().unwrap();
        assert!(machine.has("one/a.svg"));
        swap.restore().unwrap();
        assert!(machine.has("one/icons.json") && !machine.has("one/a.svg"));
        // Half done: the old one is out and nothing took its place.
        fs::rename(&swap.installed, &swap.old).unwrap();
        swap.restore().unwrap();
        assert!(machine.has("one/icons.json"));
    }

    #[test]
    fn a_repository_that_does_not_answer_does_not_hide_the_others() {
        let machine = Machine::new(&[("one/a.svg", "a")]);
        let other = Placed {
            to: highlight::install(
                &machine.remote.path().join("one"),
                &machine.home.path().join("x"),
            )
            .unwrap(),
            folder: String::new(),
        };
        remember_in(&machine.list(), "a/gone", None, &[other]).unwrap();
        let found = check_in(&machine.list(), &|repository| match repository {
            "a/gone" => Err(io::Error::other("no answer")),
            _ => Ok(Some("v2.0.0".into())),
        });
        let found = found.unwrap();
        assert_eq!((found.repositories, found.newer.len()), (2, 1));
        assert_eq!(found.problems, ["a/gone: no answer"]);
    }

    #[test]
    fn one_that_is_no_longer_installed_is_not_asked_about() {
        let machine = Machine::new(&[("one/a.svg", "a")]);
        fs::remove_dir_all(machine.place()).unwrap();
        let found = check_in(&machine.list(), &|_| panic!("asked")).unwrap();
        assert_eq!(found, ReleaseCheck::default());
        let none = check_in(Path::new("/nowhere/list.json"), &|_| panic!("asked"));
        assert_eq!(none.unwrap(), ReleaseCheck::default());
    }

    #[test]
    fn a_release_replaces_an_earlier_one_or_none_at_all() {
        assert!(replaces("v1.10.0", Some("v1.9.0")));
        assert!(!replaces("v1.0.0", Some("v1.0.0")) && !replaces("v1.0.0", Some("v1.1.0")));
        assert!(replaces("v1.0.0", None));
        assert!(replaces("june", Some("may")) && !replaces("may", Some("may")));
    }

    #[test]
    fn a_tag_that_git_could_read_as_something_else_is_refused() {
        assert_eq!(tag_of(br#"{"tag_name":"v1.0.0"}"#).unwrap(), "v1.0.0");
        for answer in [
            r#"{"tag_name":"--upload-pack=x"}"#,
            r#"{"tag_name":"a b"}"#,
            "{}",
            "no",
        ] {
            assert!(tag_of(answer.as_bytes()).is_err(), "{answer}");
        }
    }
}
