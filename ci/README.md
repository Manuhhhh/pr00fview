# Quality gates (`ci/quality.sh`)

One script runs every quality gate, locally and in GitHub Actions: toolchain preflight, the launcher,
Make, release version and extension checks, locked fetch, rustfmt check, clippy with warnings denied, and the
workspace tests, which include the dependency-boundary architecture suite. GitHub runs it from `.github/workflows/linux.yml`.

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
| Release signing | `bash ci/test-sign-release.sh` | `ci/sign-release.sh`: one version, one commit |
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

## GitHub Actions

`.github/workflows/linux.yml` runs `bash ci/quality.sh` on `ubuntu-latest` for pushes to
`develop`, `release/**` and `main`, for pull requests into `develop`, and by hand. On
`release/**` it also runs the [release version gate](../docs/release.md).

It tests with Cargo and the pinned toolchain, which is what builds the published files. Daily
work tests with Flint (`make ci`), a newer nightly. **Before packaging a release, push its
branch and wait for this workflow and the Windows one to pass.**

## Windows

`.github/workflows/windows.yml` runs clippy and the workspace tests on GitHub's `windows-latest`,
for pushes to `develop`, `release/**` and `main`, and pull requests into `develop`. It does not build or test the installer. Tests that need Unix (modes, `sh` scripts, sockets) are compiled only there, and
`*_windows.rs` hold their counterparts.

## Release files

| Step | Where | Writes |
| --- | --- | --- |
| `make appimage` | Linux with Docker | `target/appimage/Pr00fview-<version>-x86_64.AppImage` and its sums |
| `ci\package-windows.ps1`, after a release build | Windows | `dist\release\Pr00fview-<version>-x86_64.exe`, `.com`, `-windows.zip` and `-setup.exe`. Needs Inno Setup 7 |
| `ci\test-installer.ps1`, after the previous one | Windows | Nothing: it installs, updates and uninstalls under another name |
| `ci/sign-release.sh DIR` | Where the key is | `SHA256SUMS` over every `Pr00fview-*` file of `DIR`, and its signature |

Each build also writes the commit it came from: `COMMIT-linux` beside the AppImage and
`dist\release\COMMIT-windows`. Collect the files of both systems, these included, in one folder
before the last step. It refuses files of two versions or two commits, and files without their
commit. `package-windows.ps1` records the commit of the source when it packages, not of the
program: build again after changing the source. The updater accepts only what those signed sums list.

## Limits

- **Cold builds.** `target/` is not cached (about 6 GB locally). Each workflow run compiles GPUI from scratch, so that is most of the time. Warm local runs take a few seconds.
- **Offline needs a warm cache.** `CARGO_NET_OFFLINE=true` works only when the registry is already populated. The script installs nothing.
- **Lints follow the toolchain.** A newer clippy can add lints, which then fail the gate until fixed. `rust-toolchain.toml` pins the version Cargo uses.
- **Dependency scope.** Lockfile and architecture checks do not audit known vulnerabilities or licenses.
- **Dependency warnings are not failures.** The `proc-macro-error2` future-incompatibility notice comes from a dependency and is not denied.
- **Ignored tests do not run.** The fixture test in `crates/adapters/tests/verify.rs` is marked `#[ignore]` and needs `PR00FVIEW_FIXTURE_ROOT` (the liquid-sim checkout). Run it by hand when the checkout is available.
- **The native packages are checked for Debian and Ubuntu only.** The preflight skips native checks on other systems.

## Checklist

- [ ] `CARGO_NET_OFFLINE=true bash ci/quality.sh` exits 0 from the repo root.
- [ ] Commit `Cargo.lock` when a manifest change alters dependency resolution. `--locked` rejects a stale lockfile, not every manifest edit.
- [ ] A new core dependency fails the architecture suite.
