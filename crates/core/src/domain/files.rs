//! Which files a name or an ending written in a manifest stands for.
use std::path::{Path, PathBuf};

/// How the files that build an image are named in manifests: it stands for all of them.
pub const DOCKERFILE: &str = "Dockerfile";

/// Whether a file is a `Dockerfile` or a `Containerfile`, one with a purpose after its name
/// (`Dockerfile.dev`) or before it (`api.dockerfile`).
pub fn is_dockerfile(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let (stem, purpose) = name.split_once('.').unwrap_or((name, ""));
    // `Dockerfile.dockerignore` lists what the build leaves out.
    ([DOCKERFILE, "Containerfile"].contains(&stem) && purpose != "dockerignore")
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(DOCKERFILE))
}

/// Whether `file` ends in `suffix`, as extensions declare their files.
pub fn claims(suffix: &str, file: &Path) -> bool {
    let name = file.as_os_str().as_encoded_bytes();
    name.ends_with(suffix.as_bytes()) || (suffix == DOCKERFILE && is_dockerfile(file))
}

/// Whether Windows takes `name` for a device, whatever its extension.
pub(super) fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let numbered = ["COM", "LPT"].iter().any(|port| {
        stem.get(..3).is_some_and(|s| s.eq_ignore_ascii_case(port))
            && stem.chars().count() == 4
            && stem.ends_with(|c: char| c.is_ascii_digit() || "¹²³".contains(c))
    });
    numbered
        || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
            .iter()
            .any(|d| stem.eq_ignore_ascii_case(d))
}

/// A resolved Windows path as people and programs write it: `\\?\C:\a` is `C:\a`. The long
/// form stays where the short one could name something else, and any other path is untouched.
pub fn plain(path: PathBuf) -> PathBuf {
    let short = path
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .filter(|rest| {
            let drive = rest.as_bytes();
            drive.first().is_some_and(u8::is_ascii_alphabetic)
                && rest.get(1..3) == Some(":\\")
                && !rest.contains('/')
                && !rest[3..]
                    .split('\\')
                    .any(|name| name.ends_with(['.', ' ']) || is_device(name))
        })
        .map(PathBuf::from);
    short.unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resolved_windows_path_loses_its_prefix_only_when_it_still_names_the_same() {
        let plain = |text: &str| plain(text.into()).into_os_string().into_string().unwrap();
        assert_eq!(plain(r"\\?\C:\Mis cosas\ñ.rs"), r"C:\Mis cosas\ñ.rs");
        assert_eq!(plain(r"\\?\C:\"), r"C:\");
        assert_eq!(plain(r"\\?\C:\console\common.rs"), r"C:\console\common.rs");
        for kept in [
            r"\\?\UNC\server\share",
            r"\\?\Volume{0}\a",
            r"\\?\C:\nul",
            r"\\?\C:\a\com1.txt",
            r"\\?\C:\a \b",
            r"\\?\C:\a.",
            r"C:\a",
            "/home/a",
        ] {
            assert_eq!(plain(kept), kept);
        }
    }

    #[test]
    fn a_dockerfile_is_known_by_its_name_with_or_without_a_purpose() {
        for name in [
            "Dockerfile",
            "api/Dockerfile",
            "Containerfile",
            "Dockerfile.dev",
            "Containerfile.ci",
            "api.dockerfile",
            "api.Dockerfile",
        ] {
            assert!(claims(DOCKERFILE, Path::new(name)), "{name}");
        }
        for name in [
            "Dockerfile.dockerignore",
            ".dockerignore",
            "dockerfile.rs",
            "Dockerfiles/a",
        ] {
            assert!(!claims(DOCKERFILE, Path::new(name)), "{name}");
        }
        assert!(claims(".rs", Path::new("src/a.rs")));
        assert!(!claims(".rs", Path::new("Dockerfile")));
    }
}
