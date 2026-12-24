//! Which files a name or an ending written in a manifest stands for.
use std::path::Path;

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

#[cfg(test)]
mod tests {
    use super::*;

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
