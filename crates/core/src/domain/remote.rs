//! Where a Git remote can be read in a browser.
use std::{path::PathBuf, sync::Arc};

use super::icons::Art;

/// The web page of the repository at `url`, for the hosts whose links are known. Credentials
/// written in the URL never reach the result.
pub fn web_address(url: &str) -> Option<String> {
    let url = url.trim();
    let (host, path) = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        (host.split(':').next()?, path)
    } else {
        // `user@host:path`, the short form of SSH.
        let (authority, path) = url.split_once(':')?;
        (authority.split_once('@')?.1, path)
    };
    if !matches!(host, "github.com" | "gitlab.com") {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./".contains(c);
    (path.contains('/') && path.chars().all(plain)).then(|| format!("https://{host}/{path}"))
}

/// `owner/name` when `url` is a repository on GitHub.
pub fn github_slug(url: &str) -> Option<String> {
    let page = web_address(url)?;
    let slug = page.strip_prefix("https://github.com/")?;
    // Neither part may read as an option or a relative path.
    let part = |p: &str| !p.is_empty() && !p.starts_with(['-', '.']);
    let (owner, name) = slug.split_once('/')?;
    (part(owner) && part(name) && !name.contains('/')).then(|| slug.to_owned())
}

/// A place on GitHub to install extensions from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionLink {
    /// `owner/name`.
    pub repository: String,
    /// The branch or tag; the default branch when the link names none.
    pub reference: Option<String>,
    /// The folder inside the repository, with `/`; empty for all of it.
    pub folder: String,
}

/// What a link would install, to be seen before it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    pub title: String,
    /// The first paragraph of its README; may be empty.
    pub description: String,
    /// The branch or tag; `None` is the default branch.
    pub reference: Option<String>,
    pub extensions: Vec<OfferedExtension>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedExtension {
    /// The name of its folder once installed.
    pub folder: String,
    pub name: String,
    /// What it brings, as a manifest names it: "panel", "coloring"…
    pub brings: Vec<&'static str>,
    /// It has a program, which runs once it is allowed.
    pub runs: bool,
    pub logo: Option<Arc<Art>>,
}

/// A later release of a repository that extensions were installed from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewerRelease {
    /// `owner/name`.
    pub repository: String,
    pub tag: String,
    /// The folders of the extensions it updates.
    pub installed: Vec<PathBuf>,
}

/// What looking for later releases found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleaseCheck {
    /// How many repositories were asked about.
    pub repositories: usize,
    pub newer: Vec<NewerRelease>,
    /// Why some of them could not be asked.
    pub problems: Vec<String>,
}

/// Whether `text` can name a branch or tag, or a part of a folder: never an option, a relative
/// path or the data of Git.
pub fn plain_name(text: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.+".contains(c);
    !text.is_empty() && !text.starts_with(['-', '.']) && text.chars().all(plain)
}

/// Reads what is copied from GitHub: a repository, with or without `https://`, or the page of
/// one of its folders (`/tree/<branch>/<folder>`, for a branch without `/` in its name).
pub fn extension_link(text: &str) -> Option<ExtensionLink> {
    let text = text.trim();
    let text = text.split(['?', '#']).next()?.trim_end_matches('/');
    let whole = |repository| ExtensionLink {
        repository,
        reference: None,
        folder: String::new(),
    };
    let full = match text.starts_with("github.com/") {
        true => format!("https://{text}"),
        false => text.replacen("https://www.github.com/", "https://github.com/", 1),
    };
    if let Some(repository) = github_slug(&full) {
        return Some(whole(repository));
    }
    let (repository, rest) = full.split_once("/tree/")?;
    let mut parts = rest.split('/');
    let reference = parts.next()?;
    let folder: Vec<&str> = parts.collect();
    (plain_name(reference) && folder.iter().all(|p| plain_name(p))).then_some(())?;
    Some(ExtensionLink {
        reference: Some(reference.to_owned()),
        folder: folder.join("/"),
        ..whole(github_slug(repository)?)
    })
}

#[cfg(test)]
mod tests {
    use super::{extension_link, github_slug, web_address};

    #[test]
    fn a_link_names_a_repository_or_one_of_its_folders() {
        for text in [
            "https://github.com/o/r",
            " https://github.com/o/r.git\n",
            "https://github.com/o/r/",
            "https://www.github.com/o/r?tab=readme-ov-file#install",
            "github.com/o/r",
            "git@github.com:o/r.git",
        ] {
            let link = extension_link(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(link.repository, "o/r", "{text}");
            assert_eq!((link.reference, link.folder), (None, String::new()));
        }
        let link = extension_link("https://github.com/o/r/tree/v1.0/extensions/lean4/").unwrap();
        assert_eq!(link.repository, "o/r");
        assert_eq!(link.reference.as_deref(), Some("v1.0"));
        assert_eq!(link.folder, "extensions/lean4");
        let branch = extension_link("https://github.com/o/r/tree/dev").unwrap();
        assert_eq!(
            (branch.reference.as_deref(), &*branch.folder),
            (Some("dev"), "")
        );
    }

    #[test]
    fn a_link_that_leaves_the_repository_or_reads_as_an_option_is_refused() {
        for text in [
            "",
            "o/r",
            "https://gitlab.com/o/r",
            "http://github.com/o/r",
            "https://github.com/o",
            "https://github.com/o/r/blob/main/a.json",
            "https://github.com/o/r/tree/--upload-pack=x",
            "https://github.com/o/r/tree/main/../../etc",
            "https://github.com/o/r/tree/main/.git",
            "https://github.com/o/r/tree/main/a//b",
            "https://github.com/o/r/tree/main/a b",
        ] {
            assert_eq!(extension_link(text), None, "{text}");
        }
    }

    #[test]
    fn only_a_github_repository_has_a_slug() {
        assert_eq!(github_slug("git@github.com:o/r.git"), Some("o/r".into()));
        for url in [
            "https://gitlab.com/o/r",
            "https://github.com/o/r/s",
            "git@github.com:-o/r",
            "/tmp/bare.git",
        ] {
            assert_eq!(github_slug(url), None, "{url}");
        }
    }

    #[test]
    fn known_hosts_become_a_page_without_credentials() {
        let page = Some("https://github.com/o/r".to_owned());
        for url in [
            "https://github.com/o/r.git",
            "https://user:secret@github.com/o/r",
            "ssh://git@github.com:22/o/r.git",
            "git@github.com:o/r.git\n",
        ] {
            assert_eq!(web_address(url), page, "{url}");
        }
        for url in [
            "/tmp/bare.git",
            "../bare",
            "https://example.org/o/r",
            "git@github.com:o",
            "https://github.com/o/r?x=1",
        ] {
            assert_eq!(web_address(url), None, "{url}");
        }
    }
}
