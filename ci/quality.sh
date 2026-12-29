#!/usr/bin/env bash
# Quality gate: toolchain and native-lib preflight, launcher check (ci/test-flint.sh),
# locked fetch, rustfmt check, strict clippy, workspace tests (which include the
# dependency-boundary architecture suite).
#
# Usage (from any directory):
#   bash ci/quality.sh                          # online, as in GitHub Actions
#   CARGO_NET_OFFLINE=true bash ci/quality.sh   # offline; needs a warm cargo cache
#   COMPILER=flint bash ci/quality.sh           # linted and tested with Flint, as `make ci` does
#
# Fails fast: the first failing step stops the run with its exit code.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

die() {
  echo "quality: $*" >&2
  exit 2
}

# Runs one named step, prints the command and its wall time, and stops on failure.
# (An ERR trap would not fire here: functions do not inherit it without errtrace.)
run() {
  local label=$1
  shift
  printf '\n==> %s\n    $ %s\n' "$label" "$*"
  local start end rc=0
  start=$(date +%s)
  "$@" || rc=$?
  end=$(date +%s)
  if ((rc != 0)); then
    echo "quality: FAILED at '$label' (exit $rc)" >&2
    exit "$rc"
  fi
  printf '==> %s: ok (%ds)\n' "$label" "$((end - start))"
}

# Flint has no command of its own to format, so rustfmt always comes from Cargo.
case "${COMPILER:-cargo}" in
  cargo) compiler=cargo ;;
  flint) compiler=./flint ;;
  *) die "COMPILER must be flint or cargo" ;;
esac

# ---- Preflight: toolchain and Linux native dev libraries (fail before any build) ----

command -v cargo >/dev/null || die "cargo not found; install the Rust toolchain (see ci/README.md)"
command -v rustc >/dev/null || die "rustc not found; install the Rust toolchain (see ci/README.md)"
cargo fmt --version >/dev/null 2>&1 || die "rustfmt component missing (cargo fmt unavailable)"
"$compiler" --version >/dev/null || die "$compiler does not run (see Local development in README.md)"
"$compiler" clippy --version >/dev/null ||
  die "$compiler clippy does not run (is its clippy component installed? see Local development in README.md)"
echo "linted and tested with: $compiler"
echo "toolchain: $(rustc --version) | $(cargo --version)"

for tool in make python3 node; do
  command -v "$tool" >/dev/null || die "$tool not found (see ci/README.md)"
done

if [[ "$(uname -s)" == Linux ]]; then
  command -v pkg-config >/dev/null || die "pkg-config not found (see ci/README.md, Linux native libraries)"
  for lib in freetype2 fontconfig xkbcommon xkbcommon-x11 wayland-client wayland-cursor x11 x11-xcb xcb; do
    pkg-config --exists "$lib" || die "pkg-config cannot find '$lib' (install its -dev package, see ci/README.md)"
  done
fi

# ---- Gates ----

# Host triple only: a bare `cargo fetch --locked` also downloads Windows-only crates
# from Cargo.lock, which an offline cache does not hold. The build needs only the host.
HOST="$(rustc -vV | sed -n 's/^host: //p')"

run "flint launcher" bash ci/test-flint.sh
run "make targets" bash ci/test-make.sh
run "release signing" bash ci/test-sign-release.sh
run "release version check" python3 -m unittest discover -s tests
run "extensions" node --test ci/test-extensions.mjs
run "fetch (locked, host target)" cargo fetch --locked --target "$HOST"
run "fmt" cargo fmt --all --check
run "clippy (workspace, all targets, deny warnings)" \
  "$compiler" clippy --workspace --all-targets --locked -- -D warnings
# The architecture suite (crates/core/tests/architecture.rs) runs inside this step;
# it shells out to `cargo tree --offline --locked`, which the fetch above prepares.
run "tests (workspace, incl. architecture suite)" "$compiler" test --workspace --locked

echo
echo "quality: all gates passed"
