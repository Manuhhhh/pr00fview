//! Which agents this machine has.
use crate::platform;
use std::{ffi::OsStr, path::Path};

/// Whether a program of this name can be run from the `PATH`. Blocking.
pub fn installed(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| found(program, &path))
}

/// Folders that are not absolute are skipped: they would depend on the working folder.
fn found(program: &str, path: &OsStr) -> bool {
    std::env::split_paths(path)
        .filter(|dir| Path::is_absolute(dir))
        .any(|dir| platform::has_program(&dir, program))
}

#[cfg(all(test, unix))]
mod tests {
    use super::found;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_program_is_found_only_as_an_executable_file_of_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, mode| {
            let path = dir.path().join(name);
            std::fs::write(&path, "").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        file("codex", 0o755);
        file("claude", 0o644);
        std::fs::create_dir(dir.path().join("pi")).unwrap();
        let path = dir.path().as_os_str();
        assert!(found("codex", path));
        for missing in ["claude", "pi", "opencode"] {
            assert!(!found(missing, path), "{missing}");
        }
    }
}
