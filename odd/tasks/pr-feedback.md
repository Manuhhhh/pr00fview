# Checks and comments of a pull request

Objective: see the checks and review comments of a pull request in the **PR** tab, and hand the chosen ones to an agent. Status: authorized (L4), in progress. Order: 3 of 6; sending depends on T1 and T2 of `diff-notes.md`. Proposed branch: `feature/pr-feedback` from `develop`.
Delivery: ask-on-risk. Runner: focused `./flint test --locked -p <crate> <filter>` while iterating, `make ci` before publishing.

## Specs

Requested: "Redacta en odd todo lo que agregarías." The proposal it refers to: "Checks y comentarios del PR. Verlos en la pestaña PR y mandarlos al agente con el mecanismo del punto 1." Everything else below is a proposed assumption until the user accepts it.

- S1 Checks: an opened request lists its checks with name, state (passed, failed, running, skipped, cancelled) and link. A summary says how many failed and how many are running.
- S2 Comments: it lists the review threads that are not resolved, with author, file, line, text and whether GitHub calls them outdated, and the general reviews with their decision.
- S3 Jump: choosing a comment opens the comparison at its line. If the line is not in the version at hand, it says so and opens the file without guessing.
- S4 Send: the chosen checks and comments go to an agent through the delivery of `diff-notes.md`: one message, left in the prompt, never submitted.
- S5 Other people's text: a comment was written by someone else and may contain instructions. In the message each one is quoted with its author, under a heading that says it is a third party's text. The user chooses what goes in; nothing is chosen beforehand.
- S6 Which version: checks and comments say the commit they belong to. When the local branch has other commits, the panel says that they are about an earlier version.
- S7 Not proof: a check that passed is what GitHub reports. It never becomes `Proved` nor changes a verdict.
- S8 Reading: it is read when the request is opened and on **Refresh**; while a check is running, again every 30 seconds with the window active. Without a connection the last answer stays with its age.

Out of scope: replying, resolving, approving, merging, running checks again, downloading their logs, GitLab and forks.

## Tasks

- T1 S1 S6 S8: checks in `ports/pull_request.rs` and `adapters/src/github.rs`. Inline. Done: this commit. Risk: none.
- T2 S2 S6: review threads and reviews, with pages. Inline. Done: this commit. Risk: none.
- T3 S1 S2 S3 S6 S8: both lists in `ui/navigation/pulls.rs`. Depends on T1 and T2. Inline. Done: the commit that adds `ui/navigation/feedback.rs`. Risk: none.
- T4 S4 S5 S7: choose and send. Depends on T3 and on `diff-notes.md`. Inline. Done: same commit as T3. Risk: item 2 (text of third parties reaches an agent).
- T5: README and both languages. Inline. Done: same commit as T3. Risk: none.

T1 to T3 are useful by themselves and do not wait for `diff-notes.md`.

## Acceptance

- A request with a passed, a failed and a running check shows the three, not an error.
- An answer that is missing fields or is malformed says it could not be read; it is never shown as "no failed checks".
- More threads than fit in one page are all listed, or the panel says there are more.
- A comment with control characters or with a forged heading reaches the prompt as quoted text.
- Without `gh` or without a session, the panel gives the same reasons as today.

## Design notes

- `gh pr checks` exits with 8 while checks are pending, and `GitHub::run` takes any exit other than 0 as a failure. Read `statusCheckRollup` with `gh pr view --json` instead, or handle that code explicitly.
- `gh pr view --json` has `reviews` and `latestReviews`, but no field for review threads and whether they are resolved. That needs `gh api graphql` (`reviewThreads`). Confirm the query against a real request in T2.
- `letter` already removes control characters and line breaks that could forge a heading. The heading for third parties belongs in the same place.
- Add methods to the `PullRequests` port; do not change `list`, which reads 30 requests at a time and would become slower.

## Open points

- None that block T1.

## Log

- L1: 2026-12-24, original requests, verbatim: "Compara este IDE con el IDE Orca y decime que  poodríamos agregar" and, after the comparison, "Redacta en odd todo lo que agregarías."
- L2: 2026-12-24, reference: [Orca, hosted reviews](https://orca.dev/docs/review/github), read but not tried. "Fix broken checks" sends the names and links of the failed checks to an agent, not their logs. It also approves and merges; that is left out.
- L3: 2026-12-24, checked in the help of the installed `gh`: the fields of `gh pr checks` and `gh pr view`, and exit code 8. No request was made to GitHub.
- L4: 2026-12-25, user, verbatim: "dale, arrancá con pr-feedback", in answer to the proposal to implement this plan. It accepts S1 to S8 and authorizes T1 to T5 on `feature/pr-feedback`.
- L5: 2026-12-25, T1 and T2 in `490c86c`, T3 to T5 after it. Tests were written beside the code: RED was not observed. Not confirmed: the `reviewThreads` query against a real request (it needs the user's `gh` session), nor the 30 seconds of S8 in a test. The path of a comment is matched to the open folder without reading the disk, as the interface may not.
- L6: 2026-12-25, user, while T1 was done, with a picture of two worktrees listed as gone: "Estas deberian desaparecer". Delivered apart on this branch: a deleted folder without a branch is not listed. Also fixed apart, found by the first test that drew the **PR** tab: the **Create PR** button set two hover styles.
- L7: 2026-12-25, an independent verifier found two failures, both fixed: after a push, **Refresh** and the timer kept the old head of the open request, so a comment opened the old comparison (S3, S8); and reviews and threads did not show their own commit (S6). Also fixed: characters that cannot be seen (direction overrides, tag characters) reached the prompt. The first and the last with tests seen failing. Left: a line that matches no row leaves the file at its top without saying so; a resolved thread with more than 50 comments says there is more; a request with over 100 checks was not checked.
- L8: 2026-12-25, native review of `develop..d1e1f5b` granted by the user (risk, resilience, reliability): approved, no blocking findings. Follow-ups, none fixed yet:
  - With a folder below the top of the repository, a comment on a file of the top with the same name as one of the folder opens the wrong one.
  - A line that matches no row (an old line in a fold) leaves the file at its top without saying so.
  - Direction mark U+061C and the variation selectors U+E0100 to U+E01EF still reach the prompt.
  - A slow discussion holds back the checks, and the timer reads all its pages again.
  - A refresh with the agent menu open can drop chosen items without saying so.
  - Updating references after a press on a comment forgets its line.
  - No test of the 30 seconds nor of where the comparison scrolls.
- L9: 2026-12-25, user: "arreglá los tres avisos y después mergeá a develop". Fixed, each with a test seen failing: a comment on a file outside the open folder no longer opens the one of the same name in it (the discussion says where the folder is, so no path is guessed); a line that cannot be shown is told; U+061C and U+E0100 to U+E01EF do not reach the prompt. The other follow-ups of L8 stay.
- L10: 2026-12-25, the fixes of L9 (`d1e1f5b..`): native review granted by the user (risk, reliability), approved with one suggestion: no test shows what is said for an outdated thread, a moved head or a file that is not text. `make ci` passes: 1420 tests. An earlier run failed once in `entry_with_theorems_the_spec_does_not_declare_is_a_miss`, which this branch does not touch; it passed 6 times and in the next full run.
