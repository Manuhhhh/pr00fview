
use super::{Failing, Path, PathBuf, io};
use pr00fview_core::ports::worktree::*;

impl Worktrees for Failing {
    fn list(&self, _: &Path) -> io::Result<Vec<Worktree>> {
        if self.0.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(io::Error::other("bad config"));
        }
        Ok(vec![Worktree {
            folder: "/w/api".into(),
            branch: Some("refs/heads/main".into()),
            main: true,
            ..Default::default()
        }])
    }
    fn starts(&self, _: &Path) -> io::Result<Vec<String>> {
        unimplemented!()
    }
    fn plan(&self, _: &Path, _: &str, _: Option<&str>) -> Result<Plan, CreateError> {
        unimplemented!()
    }
    fn create(&self, _: &Path, _: &Plan, _: bool) -> Result<Option<String>, CreateError> {
        unimplemented!()
    }
    fn undo(&self, _: &Path, _: &Left) -> Result<(), RemoveError> {
        unimplemented!()
    }
    fn loss(&self, _: &Path, _: &Path) -> Result<Loss, RemoveError> {
        unimplemented!()
    }
    fn remove(&self, _: &Path, _: &Path, _: &Loss) -> Result<(), RemoveError> {
        unimplemented!()
    }
    fn merged(&self, _: &Path, _: &str) -> io::Result<bool> {
        unimplemented!()
    }
    fn unwatched(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        unimplemented!()
    }
    fn private_files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        unimplemented!()
    }
    fn copy(&self, _: &Path, _: &Path, _: &Path) -> io::Result<()> {
        unimplemented!()
    }
}
