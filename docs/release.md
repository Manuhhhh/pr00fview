# Release version gate

Every merge request into `release` must raise `[workspace.package] version` in the root `Cargo.toml` to a SemVer 2.0.0 version strictly greater than the current `release` tip. The `release-semver` job in `.gitlab-ci.yml` enforces this in merge request pipelines. The GitLab settings in [Required GitLab setup](#required-gitlab-setup) are **not applied yet**, so the gate is not active.

## Quick path

1. Raise `version` under `[workspace.package]` in `Cargo.toml` (for example `0.1.0` → `0.2.0`).
2. Update the workspace entries in `Cargo.lock` (see [Cargo.lock](#cargolock)).
3. Commit both files. Rebase onto `release` whenever it moves, and merge only after `release-semver` passes in the current MR pipeline.

Check locally before pushing:

```bash
python3 -m unittest discover -s tests
git fetch origin release
base="$(mktemp)"
git show origin/release:Cargo.toml > "$base"
python3 scripts/check_release_version.py Cargo.toml "$base"
rm "$base"
```

Exit codes: `0` candidate is greater, `1` candidate is not greater, `2` input is missing or invalid.

## Which pipeline checks what

| Pipeline (`CI_MERGE_REQUEST_EVENT_TYPE`) | Tree the job sees in `HEAD` | Job runs? |
|------------------------------------------|-----------------------------|-----------|
| `detached` (default MR pipeline) | Source branch only. Not combined with `release`. | Yes |
| `merged_result` | Release tip merged with the MR. This is what would land. | Yes |
| `merge_train` | Train tree with requests queued ahead. | Yes (unsafe; see below) |

The job reads `Cargo.toml` from `HEAD` and the release tip from a fresh `git fetch --depth=1`. It does not rely on the shallow checkout containing the tip.

## Details

| Topic | Decision |
|-------|----------|
| Version source | `[workspace.package] version` in root `Cargo.toml`. Both crates use `version.workspace = true`. |
| Comparison | Strict SemVer 2.0.0 precedence. Numeric core first. A prerelease sorts below its release. Numeric prerelease identifiers compare as integers and sort below alphanumeric ones. |
| Build metadata | Ignored for precedence: `1.0.0+b2` equals `1.0.0+b1`, so it does not satisfy the gate. |
| Strictness | Rejects `v1.0.0`, `0.1`, leading zeros (`01.0.0`, `1.0.0-01`), surrounding whitespace, and empty identifiers. |
| Fail closed | Missing or unreadable base or candidate file, invalid TOML, missing or non-string version, or invalid SemVer → exit `2`, job fails. A release tip without `Cargo.toml` fails at `git show`, before the check. |
| Runtime | `python:3.12` image. Python standard library only (`tomllib`). |

## Cargo.lock

`Cargo.lock` records the workspace packages (`proofview`, `verify-core`) with their current version. Bumping `[workspace.package] version` without updating the lock leaves those entries stale. Builds with `--locked` then fail.

1. Run `cargo update --workspace`. It changes only workspace package entries, not dependencies.
2. Check `git diff Cargo.lock`: only the `version` lines of `proofview` and `verify-core` should change.
3. Commit `Cargo.toml` and `Cargo.lock` together.

The gate does not check `Cargo.lock`. See the limitations below.

## Stale pipeline race

The gate compares against the release tip at the moment the job fetches it. If `release` moves after that, the result can be stale. Merge trains make this worse:

- A train tests each request against the requests queued ahead of it. The job does not. It compares against the release tip only.
- Two queued requests can both set `0.2.0`. Each one passes against tip `0.1.0`, and both merge. The second merge then has an equal version.

**Recommended instead: fast-forward merges, no merge trains.**

- With the fast-forward merge method, GitLab does not merge until the source contains the current release tip.
- Every time `release` moves, the request must be rebased. The rebase pushes a new commit and starts a new MR pipeline against the new tip.
- Rerun the pipeline after any target change, even if the new tip was already an ancestor of the source.

Do not rely on merge trains for this gate.

## Required GitLab setup

Not applied. This is the setup the gate needs to be effective.

- [ ] Protect `release`: no direct push, no force push, merge allowed for Maintainers only.
- [ ] Settings → Merge requests → merge method: **Fast-forward merge**.
- [ ] Settings → Merge requests: enable **Pipelines must succeed**.
- [ ] Enable **merge request pipelines**. Merged results are optional.
- [ ] Do not enable **merge trains** for `release`.
- [ ] Keep `release-semver` free of `allow_failure` so a failure blocks the merge.
- [ ] CODEOWNERS entries for `.gitlab-ci.yml`, `scripts/`, `tests/`, `Cargo.toml`, and `Cargo.lock`, with release reviewers.
- [ ] On a test merge request into `release`, confirm that the job appears in the MR pipeline and that an equal version fails.

## Limitations

- Use same-project MRs. A fork pipeline may fetch its fork’s release tip instead of the target project’s.
- The race protection depends on the fast-forward setting. With a merge commit method, a stale pipeline can merge.
- It checks only the version string. It does not check `Cargo.lock`, tags, changelog entries, or crate publishing.
- It does not stop direct pushes. Branch protection does that.
- An MR pipeline runs the CI config and script from the MR's own branch, so an MR can edit or remove the gate. Review of those paths (CODEOWNERS, above) is the control.
- Verified locally only: the unit tests, and the job's shell commands run against disposable local repositories with shallow `file://` clones. The `rules:` expression, the merged results event type, and the `python:3.12` image were not run on GitLab.

## Release files

How the AppImage and the Windows files are built and signed together is in
[`ci/README.md`](../ci/README.md#release-files).

## Next step

Apply the required GitLab setup (repository owner decision), then confirm with a test merge request into `release`.
