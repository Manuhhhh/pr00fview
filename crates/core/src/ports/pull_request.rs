//! The hosting service's pull requests: a provider apart from reading and publishing with
//! Git. Branches always belong to the one repository named.
use crate::domain::feedback::{Checks, Discussion};
use std::path::Path;

/// The repository pull requests are listed and created in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Repository {
    /// The Git remote that publishes to it.
    pub remote: String,
    /// `owner/name`.
    pub slug: String,
}

/// Which requests to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PrFilter {
    #[default]
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PrState {
    #[default]
    Open,
    Draft,
    Merged,
    /// Closed without merging.
    Closed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub head: String,
    pub base: String,
    /// The last commit of each side, when the provider told.
    pub head_sha: Option<String>,
    pub base_sha: Option<String>,
    pub author: String,
    pub state: PrState,
    /// The last update, ready to show.
    pub updated: String,
    /// The provider's page for it.
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub pulls: Vec<PullRequest>,
    /// The provider holds more than were asked for.
    pub more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewPull {
    pub base: String,
    pub head: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrError {
    /// No publishing remote with one address on the supported host.
    Unsupported,
    /// The provider's command line program is not there.
    NotInstalled,
    SignedOut,
    TimedOut,
    Failed(String),
}

pub trait PullRequests: Send + Sync {
    /// The repository of the current branch's publishing remote, without using the network.
    fn repository(&self, root: &Path) -> Result<Repository, PrError>;
    fn default_branch(&self, root: &Path, repository: &Repository) -> Result<String, PrError>;
    /// The newest `limit` requests that match, newest first.
    fn list(
        &self,
        root: &Path,
        repository: &Repository,
        filter: PrFilter,
        limit: usize,
    ) -> Result<Listing, PrError>;
    /// The open request from `head` into `base`, if there is one.
    fn find_open(
        &self,
        root: &Path,
        repository: &Repository,
        head: &str,
        base: &str,
    ) -> Result<Option<PullRequest>, PrError>;
    /// Creates the request. It never publishes anything: `head` must be there already.
    fn create(
        &self,
        root: &Path,
        repository: &Repository,
        new: &NewPull,
    ) -> Result<PullRequest, PrError>;
    /// The checks of the last commit of a request.
    fn checks(
        &self,
        root: &Path,
        repository: &Repository,
        number: u64,
    ) -> Result<Checks, PrError>;
    /// The review threads that are not resolved, and the reviews that say something.
    fn discussion(
        &self,
        root: &Path,
        repository: &Repository,
        number: u64,
    ) -> Result<Discussion, PrError>;
}
