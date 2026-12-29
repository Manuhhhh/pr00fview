# debt-3: CI and release
Branch `chore/debt-3` from `develop`. Inline, sequential (files overlap). ask-on-risk. Runners: `python3 -m unittest`, shell tests under `ci/`, `make ci`.

## Specs
- S1 (task 174): "Run ci/quality.sh from a GitHub Linux workflow and remove the GitLab YAML"
- S2 (task 175): test daily with Flint, publish with stable Cargo, and the GitHub workflow tests with Cargo on `release/**` and `main`.
- S3 (task 176): "Fix the release version gate (branch release/<version>) and the stale docs/release.md and ci/README.md"
- S4 (task 177): "Trigger Windows CI on pushes to develop, release/** and main (.github/workflows/windows.yml)"
- S5 (task 178): "Wire unused checks into quality.sh and adopt nextest or delete .config/nextest.toml"
- S6 (task 179): "Record the commit of each release artifact and compare before signing (ci/sign-release.sh)"

## Tasks
- [x] T5 unused checks into quality.sh, delete nextest config (S5) · inline · d4a4d93
- [x] T1+T2 Linux workflow with Cargo, remove GitLab YAML (S1, S2) · inline · efffbec
- [x] T3 version gate and docs (S3) · inline · ee49f6f · RED 2 failures, GREEN 13
- [x] T4 Windows triggers (S4) · inline · 3704bae
- [x] T6 artifact commits (S6) · inline · 152789e · RED exit 1, GREEN

## Log
- L1: "vamos con debt-3"
- L2 (2026-12-29): asked about 175; user answered "flint", then "Espera, que recomendas y por que", then "Bueno, dale" to: Flint locally, publish with Cargo, GitHub workflow with Cargo on `release/**` and `main`, branch `chore/debt-3` in this folder.
- Base checks green before change: unittest (12), test-make.sh, test-extensions.mjs (17).
- Checks after change: test-sign-release.sh, test-make.sh, unittest (13) green; `git archive` of a commit fills ci/source-commit. Not run: workflows on GitHub, package-windows.ps1 on Windows, `make appimage`, full `make ci`.
- Risk: item 5 (CI, release).
- Independent verifier: S1-S6 pass; two minor defects (published-release branch name, stale local main in docs) fixed and rechecked.
