# Release version gate

A `release/<version>` branch must carry `<version>` as `[workspace.package] version` in the root `Cargo.toml`, strictly greater by SemVer 2.0.0 than the one in `main`, which holds the latest published release. The `release-version` job of `.github/workflows/linux.yml` checks this on every push to `release/**`.

## Quick path

1. Cut `release/<version>` from `develop`.
2. Set `version` under `[workspace.package]` in `Cargo.toml` to `<version>` and update `Cargo.lock` (see [Cargo.lock](#cargolock)).
3. Commit both files, push, and package only after the workflows pass.

Check locally before pushing:

```bash
python3 -m unittest discover -s tests
base="$(mktemp)"
git fetch origin main
git show origin/main:Cargo.toml > "$base"
python3 scripts/check_release_version.py Cargo.toml "$base" --expect <version>
rm "$base"
```

Exit codes: `0` passes, `1` not greater than `main` or not `<version>`, `2` input is missing or invalid.

## Details

| Topic | Decision |
|-------|----------|
| Version source | `[workspace.package] version` in root `Cargo.toml`. The workspace crates use `version.workspace = true`. |
| Comparison | Strict SemVer 2.0.0 precedence. Numeric core first. A prerelease sorts below its release. Numeric prerelease identifiers compare as integers and sort below alphanumeric ones. |
| Build metadata | Ignored for precedence: `1.0.0+b2` equals `1.0.0+b1`. |
| Strictness | Rejects `v1.0.0`, `0.1`, leading zeros (`01.0.0`, `1.0.0-01`), surrounding whitespace, and empty identifiers. |
| Published release | A commit that `main` already holds only has its version compared with the branch name: publishing moves `main` to it. |
| Fail closed | Missing or unreadable file, invalid TOML, missing or non-string version, or invalid SemVer → exit `2`. |

## Cargo.lock

`Cargo.lock` records the workspace packages (`pr00fview`, `pr00fview-core`, `verify-core`) with their current version. Bumping `[workspace.package] version` without updating the lock leaves those entries stale. Builds with `--locked` then fail.

1. Run `cargo update --workspace`. It changes only workspace package entries, not dependencies.
2. Check `git diff Cargo.lock`: only the `version` lines of those three packages should change.
3. Commit `Cargo.toml` and `Cargo.lock` together.

The gate does not check `Cargo.lock`. See the limitations below.

## Limits

- The gate reports, it does not block: nothing stops a push or a publication. Read the workflow result before packaging.
- It checks only the version string, not `Cargo.lock`, tags or changelog entries.
- A push runs the workflow and script of the pushed commit, which can change the gate.
- The workflow has not run on GitHub yet.

## Release files

How the AppImage and the Windows files are built and signed together is in
[`ci/README.md`](../ci/README.md#release-files).
