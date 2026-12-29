# Quality gates (`ci/quality.sh`)

One script runs every quality gate, locally and in GitLab: toolchain preflight, the launcher,
Make, release version and extension checks, locked fetch, rustfmt check, clippy with warnings denied, and the
workspace tests, which include the dependency-boundary architecture suite. GitLab runs it as the `quality` job in `.gitlab-ci.yml`.

## Quick path

1. Install the Rust toolchain with `rustfmt` and `clippy`, and the Linux dev packages in [Native libraries](#native-libraries).
2. From the repo root, run `CARGO_NET_OFFLINE=true bash ci/quality.sh`. Drop the variable to let cargo download.
   `make ci` runs the same script with the lints and tests run by Flint (`COMPILER=flint`). It is online unless you set that variable too.
3. Expect `quality: all gates passed` and exit code 0. Preflight failures explain the missing prerequisite. A failing gate stops the run and prints `quality: FAILED at '<step>' (exit N)`.

## Details

### Gates

| Step | Command | Catches |
|------|---------|---------|
| Preflight | `cargo fmt --version`, `cargo clippy --version` (`./flint clippy --version` with Flint), `pkg-config --exists …` | Missing components or native libraries, before any build |
| Launcher and Make | `bash ci/test-flint.sh`, `bash ci/test-make.sh` | The `./flint` launcher and the Make targets |
| Release version check | `python3 -m unittest discover -s tests` | `scripts/check_release_version.py` |
| Extensions | `node --test ci/test-extensions.mjs` | The providers of `extensions/`, over recorded tool output |
| Fetch | `cargo fetch --locked --target <host>` | `Cargo.lock` drift; a cache that is missing offline |
| Format | `cargo fmt --all --check` | Formatting |
| Clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` (`./flint clippy …` with Flint) | Lints in libs, tests and benches. No `allow` waivers are used |
| Tests | `cargo test --workspace --locked`, or `./flint test …` with `COMPILER=flint` | Behavior, including the architecture suite |

### Architecture suite

`crates/core/tests/architecture.rs` runs inside the tests gate. It enforces:

- `pr00fview-core` has no dependencies.
- `verify-core` (adapters) depends on core and never on `pr00fview` (app) or `gpui`.
- `pr00fview` (app) depends on core and adapters.
- Core does not use `std::fs` or `std::process`. Domain does not reach application or ports.
- The UI does not touch the filesystem, processes, adapters or verification.
- Adapter sources do not use `gpui`.

The crate-edge tests call `cargo tree --offline --locked`, so the fetch step must run first.

### Fetch uses the host target

A bare `cargo fetch --locked` also downloads Windows-only crates listed in `Cargo.lock`. An offline
cache does not hold those, so the script fetches for the host triple only. The build needs nothing else.

### Native libraries

GPUI and its `-sys` dependencies need these Debian packages. The preflight checks each pkg-config name.

| Package | pkg-config name | Reason |
|---------|-----------------|--------|
| `libfreetype-dev` | `freetype2` | Linked at build time (the only system library the current build links) |
| `libfontconfig-dev` | `fontconfig` | Font discovery |
| `libxkbcommon-dev`, `libxkbcommon-x11-dev` | `xkbcommon`, `xkbcommon-x11` | Keyboard handling |
| `libwayland-dev` | `wayland-client`, `wayland-cursor` | Wayland windowing |
| `libx11-dev`, `libx11-xcb-dev`, `libxcb1-dev` | `x11`, `x11-xcb`, `xcb` | X11 windowing |
| `pkg-config`, `build-essential` | (tools) | Probing and the C linker |

The gate also needs `make`, Python 3.11 or newer and Node.js.

The preflight runs only on Linux.

## GitLab integration

| Item | Value |
|------|-------|
| File | `.gitlab-ci.yml` |
| Job | `quality`, stage `test` (no global `stages:` key) |
| Image | `rust:1.100.1` (official image; keep it in step with `rust-toolchain.toml`) |
| Pipelines | Merge request events, and pushes to the default branch |
| Duplicates | A push to a branch with an open MR starts one pipeline (the MR one) |
| Cache | `.cargo-home/registry/` and `.cargo-home/git/`, keyed by `Cargo.lock` |
| Before script | Installs the native packages, then `rustup component add rustfmt clippy` (a no-op when present) |

The workflow rules and the job rules are the same two conditions. Each job also carries
explicit rules, so it never falls back to implicit defaults.

### Adding the SemVer job later

Both branches introduce `.gitlab-ci.yml`. When integrating `feat/release-semver`, keep this workflow and `quality`, then retain `release-semver` as a separate job in the same `test` stage with its own rule for MRs targeting `release`. Confirm that both jobs run on those MRs. A successful quality check alone does not enforce SemVer.

## Limits

- **Not run on a GitLab runner yet.** The YAML was checked by parsing it and by a local simulation of the rules. The `rust:1.100.1` tag and the apt package names are not verified on a runner. The first pipeline is the real check.
- **Linux only.** The preflight skips native checks on other systems, and the CI image is Debian.
  Windows has a workflow of its own, below.

## Windows

`.github/workflows/windows.yml` runs clippy and the workspace tests on GitHub's `windows-latest`,
for pull requests into `develop`. It does not build or test the installer. Tests that need Unix (modes, `sh` scripts, sockets) are compiled only there, and
`*_windows.rs` hold their counterparts.

## Release files

| Step | Where | Writes |
| --- | --- | --- |
| `make appimage` | Linux with Docker | `target/appimage/Pr00fview-<version>-x86_64.AppImage` and its sums |
| `ci\package-windows.ps1`, after a release build | Windows | `dist\release\Pr00fview-<version>-x86_64.exe`, `.com`, `-windows.zip` and `-setup.exe`. Needs Inno Setup 7 |
| `ci\test-installer.ps1`, after the previous one | Windows | Nothing: it installs, updates and uninstalls under another name |
| `ci/sign-release.sh DIR` | Where the key is | `SHA256SUMS` over every `Pr00fview-*` file of `DIR`, and its signature |

Collect the files of both systems in one folder before the last step. It refuses files of two
versions. The updater accepts only what those signed sums list.
- **Cold builds.** `target/` is not cached (about 6 GB locally). Each pipeline compiles GPUI from scratch, so that is most of the time. Warm local runs take a few seconds.
- **Offline needs a warm cache.** `CARGO_NET_OFFLINE=true` works only when the registry is already populated. The script installs nothing.
- **Lints follow the image.** A newer clippy can add lints, which then fail the gate until fixed. Pin the image tag to control this.
- **Dependency scope.** Lockfile and architecture checks do not audit known vulnerabilities or licenses.
- **Dependency warnings are not failures.** The `proc-macro-error2` future-incompatibility notice comes from a dependency and is not denied.
- **Ignored tests do not run.** The fixture test in `crates/adapters/tests/verify.rs` is marked `#[ignore]` and needs `PR00FVIEW_FIXTURE_ROOT` (the liquid-sim checkout). Run it by hand when the checkout is available.
- **No other pipeline sources.** Manual, scheduled and tag pipelines do not run the job.

## Checklist

- [ ] `CARGO_NET_OFFLINE=true bash ci/quality.sh` exits 0 from the repo root.
- [ ] Commit `Cargo.lock` when a manifest change alters dependency resolution. `--locked` rejects a stale lockfile, not every manifest edit.
- [ ] A new core dependency fails the architecture suite.
- [ ] The `quality` job runs for merge requests and default-branch pushes only.

## Next step

Push the branch with an MR and open the first pipeline. Check the apt step, the image pull and the
cold-build time, then compare them with the local timings above.
