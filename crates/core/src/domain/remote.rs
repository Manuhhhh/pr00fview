//! Where a Git remote can be read in a browser.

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

#[cfg(test)]
mod tests {
    use super::{github_slug, web_address};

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
