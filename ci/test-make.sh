#!/usr/bin/env bash
# Check dispatch without launching the GUI, installing tools or cleaning real builds.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp Makefile "$work/"
gate=$PWD/ci/quality.sh
cd "$work"
mkdir ci
printf '%s\n' '#!/bin/sh' 'printf "%s" "${0##*/}"; printf " <%s>" "$@"; echo' > flint
chmod +x flint
cp flint cargo
printf '%s\n' '#!/bin/sh' 'echo "quality.sh $COMPILER"' > ci/quality.sh
cp flint ci/appimage.sh
export PATH="$work:$PATH"
unset COMPILER ARGS MAKEFLAGS MAKELEVEL

expect() {
    local expected=$1
    shift
    make -s "$@" >out 2>err
    diff -u <(printf '%s\n' "$expected") out
    test ! -s err
}

expect 'flint <run> <--locked> <-p> <pr00fview> <-->'
expect 'flint <run> <--locked> <-p> <pr00fview> <--> <../bevy>' run ARGS=../bevy
expect 'cargo <run> <--locked> <-p> <pr00fview> <--> <a.rs> <b.lean> <grid>' run COMPILER=cargo 'ARGS=a.rs b.lean grid'
expect 'flint <build> <--locked> <-p> <pr00fview>' build
expect 'cargo <check> <--locked> <--workspace>' check COMPILER=cargo
expect 'flint <test> <--locked> <--workspace>' test
expect 'cargo <fmt> <--all>' fmt
expect 'flint <clippy> <--workspace> <--all-targets> <--locked> <--> <-D> <warnings>' lint
expect 'cargo <clippy> <--workspace> <--all-targets> <--locked> <--> <-D> <warnings>' lint COMPILER=cargo
expect $'flint <build> <--locked> <--release> <-p> <pr00fview>\nBuilt target/flint/release/pr00fview' release
expect $'cargo <build> <--locked> <--release> <-p> <pr00fview>\nBuilt target/release/pr00fview' release COMPILER=cargo
expect $'flint <build> <--locked> <--release> <-p> <pr00fview>\nBuilt /elsewhere/release/pr00fview' release CARGO_TARGET_DIR=/elsewhere
expect 'appimage.sh <>' appimage
expect 'quality.sh flint' ci
expect 'quality.sh cargo' ci COMPILER=cargo
expect 'flint <clean> <-p> <pr00fview> <-p> <pr00fview-core> <-p> <verify-core>' clean
make -s help >out
for name in run build check test fmt lint release appimage ci clean help; do grep -qw "$name" out; done

# The real gate, with every tool replaced: which compiler lints and builds the tests.
cp "$gate" ci/quality.sh
cp flint rustc
cp flint pkg-config
tests() { bash ci/quality.sh | grep -x '[a-z]* <test>.*'; }
[ "$(tests)" = 'cargo <test> <--workspace> <--locked>' ]
[ "$(COMPILER=cargo tests)" = 'cargo <test> <--workspace> <--locked>' ]
[ "$(COMPILER=flint tests)" = 'flint <test> <--workspace> <--locked>' ]
lints() { bash ci/quality.sh | grep -x '[a-z]* <clippy> <--workspace>.*'; }
[ "$(lints)" = 'cargo <clippy> <--workspace> <--all-targets> <--locked> <--> <-D> <warnings>' ]
[ "$(COMPILER=flint lints)" = 'flint <clippy> <--workspace> <--all-targets> <--locked> <--> <-D> <warnings>' ]
code=0
COMPILER=other bash ci/quality.sh >out 2>err || code=$?
[ "$code" = 2 ]
grep -q 'COMPILER must be flint or cargo' err
# When Flint's Clippy does not run, the gate stops before any build and shows Flint's own error.
cp flint flint.whole
printf '%s\n' '#!/bin/sh' '[ "$1" != clippy ] || { echo "the cause" >&2; exit 1; }' > flint
code=0
COMPILER=flint bash ci/quality.sh >out 2>err || code=$?
[ "$code" = 2 ]
grep -qx 'the cause' err
grep -q './flint clippy does not run' err
! grep -q '<fetch>' out || exit 1
mv flint.whole flint
# Without a Flint that runs, the gate stops and says so: Cargo does not take its place.
printf '%s\n' '#!/bin/sh' 'exit 127' > flint
code=0
COMPILER=flint bash ci/quality.sh >out 2>err || code=$?
[ "$code" = 2 ]
grep -q 'flint does not run' err
! grep -q '<test>' out || exit 1
