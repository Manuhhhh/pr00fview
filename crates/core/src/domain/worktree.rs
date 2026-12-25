//! Where the working folder of a new branch goes. Pure rules.
use std::path::{Path, PathBuf};

/// The branch as one plain folder name on every system.
pub fn folder_name(branch: &str) -> String {
    let plain = |c: char| match c {
        '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '-',
        c if c.is_control() => '-',
        c => c,
    };
    branch.chars().map(plain).collect()
}

/// `<repo-parent>/<repo-name>-worktrees/<name>`, beside the repository whose main folder is
/// `main`. `None` when that folder has no name or no parent to stand beside.
pub fn folder_beside(main: &Path, branch: &str) -> Option<PathBuf> {
    let mut group = main.file_name()?.to_owned();
    group.push("-worktrees");
    Some(main.parent()?.join(group).join(folder_name(branch)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worktree_goes_beside_the_repository_in_one_folder_named_after_its_branch() {
        let main = Path::new("/code/my app ñ");
        assert_eq!(
            folder_beside(main, "feature/login").unwrap(),
            Path::new("/code/my app ñ-worktrees/feature-login")
        );
        assert_eq!(folder_name("fix/a<b>|\"c"), "fix-a-b---c");
        assert_eq!(folder_beside(Path::new("/"), "x"), None);
    }
}
