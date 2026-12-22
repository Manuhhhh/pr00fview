//! Previewing and creating a pull request. Publishing is Git's and creating is the
//! provider's, so each step is retried on its own.
use crate::ports::{
    git::{Compared, Entry, GitRead, GitWrite, Proposal, Status, WriteError},
    pull_request::{NewPull, PrError, PullRequest, PullRequests, Repository},
};
use std::path::Path;

/// Commits of a proposal listed in its preview.
pub const COMMITS: usize = 100;

/// What would be proposed, as it was when prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub repository: Repository,
    /// The repository as read for this preview; publishing checks it still is.
    pub seen: Status,
    pub head: String,
    pub base: String,
    /// `None` when the base branch is not known locally yet.
    pub proposal: Option<Proposal>,
    /// The files of the whole proposal, from the common base.
    pub files: Vec<Entry>,
    pub files_outside: usize,
    /// The open request for these branches.
    pub existing: Option<PullRequest>,
    /// The remote does not have the head commit.
    pub needs_push: bool,
    /// The base branch moved in the remote since the last exchange.
    pub stale: bool,
}

impl Preview {
    pub fn same_branch(&self) -> bool {
        self.head == self.base
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareError {
    /// Git could not be read.
    Read(String),
    Detached,
    NoCommits,
    Provider(PrError),
}

/// Reads everything a preview shows. `base` is the remote's default branch when not given.
pub fn prepare(
    git: &dyn GitRead,
    write: &dyn GitWrite,
    pulls: &dyn PullRequests,
    root: &Path,
    base: Option<&str>,
) -> Result<Preview, PrepareError> {
    use PrepareError::{Provider, Read};
    let seen = git.status(root).map_err(|e| Read(e.to_string()))?;
    let Some(head) = seen.branch.clone() else {
        return Err(PrepareError::Detached);
    };
    let Some(sha) = seen.revision.head.clone() else {
        return Err(PrepareError::NoCommits);
    };
    let repository = pulls.repository(root).map_err(Provider)?;
    let base = match base.map(str::trim).filter(|b| !b.is_empty()) {
        Some(base) => base.to_owned(),
        None => pulls.default_branch(root, &repository).map_err(Provider)?,
    };
    let tracking = format!("refs/remotes/{}/{base}", repository.remote);
    let proposal = git
        .proposal(root, &tracking, &sha, COMMITS)
        .map_err(|e| Read(e.to_string()))?;
    let (mut files, mut files_outside) = (Vec::new(), 0);
    if let Some(proposal) = &proposal {
        let compared = Compared {
            sha: sha.clone(),
            parent: Some(proposal.merge_base.clone()),
        };
        let listed = git
            .commit_files(root, &compared)
            .map_err(|e| Read(e.to_string()))?;
        (files, files_outside) = (listed.entries, listed.outside);
    }
    let there = |branch: &str| {
        write
            .remote_head(root, &repository.remote, branch)
            .ok()
            .flatten()
    };
    let needs_push = there(&head).as_ref() != Some(&sha);
    // Unknown is not stale: without an answer there is nothing to offer.
    let stale = there(&base).is_some_and(|now| proposal.as_ref().is_none_or(|p| p.base_sha != now));
    let existing = if head == base {
        None
    } else {
        pulls
            .find_open(root, &repository, &head, &base)
            .map_err(Provider)?
    };
    Ok(Preview {
        repository,
        seen,
        head,
        base,
        proposal,
        files,
        files_outside,
        existing,
        needs_push,
        stale,
    })
}

/// What the form holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub title: String,
    pub body: String,
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Submitted {
    Created(PullRequest),
    /// One was already open: its branch now has the commits.
    Existing(PullRequest),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitError {
    SameBranch,
    NoTitle,
    /// The remote does not have the target branch.
    NoBase,
    /// The branch was not published, so nothing was asked of the provider.
    Publish(WriteError),
    /// The branch is published and no request was found; submitting again only creates it.
    Provider(PrError),
}

/// Publishes the previewed commit if the remote lacks it, and then creates the request,
/// unless one is already open. Nothing is published unless the remote is still the previewed
/// repository and has the target branch.
pub fn submit(
    write: &dyn GitWrite,
    pulls: &dyn PullRequests,
    root: &Path,
    preview: &Preview,
    request: &Request,
) -> Result<Submitted, SubmitError> {
    let (repository, head, base) = (&preview.repository, &preview.head, &preview.base);
    if preview.same_branch() {
        return Err(SubmitError::SameBranch);
    }
    let title = request.title.trim();
    if preview.existing.is_none() && title.is_empty() {
        return Err(SubmitError::NoTitle);
    }
    // The remote's address may have changed since the preview.
    if pulls.repository(root).ok().as_ref() != Some(repository) {
        return Err(SubmitError::Publish(WriteError::Changed));
    }
    let target = write.remote_head(root, &repository.remote, base);
    if target.map_err(SubmitError::Publish)?.is_none() {
        return Err(SubmitError::NoBase);
    }
    let there = write
        .remote_head(root, &repository.remote, head)
        .ok()
        .flatten();
    if there.is_none() || there != preview.seen.revision.head {
        write
            .publish(root, &preview.seen)
            .map_err(SubmitError::Publish)?;
    }
    let find = || pulls.find_open(root, repository, head, base);
    // Asked right before creating, so a lost answer or another program never makes two.
    if let Some(open) = find().map_err(SubmitError::Provider)? {
        return Ok(Submitted::Existing(open));
    }
    if title.is_empty() {
        return Err(SubmitError::NoTitle);
    }
    let new = NewPull {
        base: base.clone(),
        head: head.clone(),
        title: title.to_owned(),
        body: request.body.clone(),
        draft: request.draft,
    };
    match pulls.create(root, repository, &new) {
        Ok(made) => Ok(Submitted::Created(made)),
        // The answer may be all that was lost.
        Err(error) => match find() {
            Ok(Some(made)) => Ok(Submitted::Created(made)),
            _ => Err(SubmitError::Provider(error)),
        },
    }
}
