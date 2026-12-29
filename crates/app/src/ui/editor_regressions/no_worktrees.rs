
use super::{NoGit, Path, PathBuf, io};
use pr00fview_core::ports::worktree::*;

impl Worktrees for NoGit {
    fn list(&self, _: &Path) -> io::Result<Vec<Worktree>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn starts(&self, _: &Path) -> io::Result<Vec<String>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn plan(&self, _: &Path, _: &str, _: Option<&str>) -> Result<Plan, CreateError> {
        Err(CreateError::NoStart)
    }
    fn create(&self, _: &Path, _: &Plan, _: bool) -> Result<Option<String>, CreateError> {
        Err(CreateError::NoStart)
    }
    fn undo(&self, _: &Path, _: &Left) -> Result<(), RemoveError> {
        Err(RemoveError::Unknown)
    }
    fn loss(&self, _: &Path, _: &Path) -> Result<Loss, RemoveError> {
        Err(RemoveError::Unknown)
    }
    fn remove(&self, _: &Path, _: &Path, _: &Loss) -> Result<(), RemoveError> {
        Err(RemoveError::Unknown)
    }
    fn merged(&self, _: &Path, _: &str) -> io::Result<bool> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn unwatched(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn private_files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn copy(&self, _: &Path, _: &Path, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
