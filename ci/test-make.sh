#!/usr/bin/env bash
# Check dispatch without launching the GUI, installing tools or cleaning real builds.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp Makefile "$work/"
gate=$PWD/ci/quality.sh
installer=$PWD/ci/install.sh
cd "$work"
mkdir ci
printf '%s\n' '#!/bin/sh' 'printf "%s" "${0##*/}"; printf " <%s>" "$@"; echo' > flint
chmod +x flint
cp flint cargo
printf '%s\n' '#!/bin/sh' 'echo "quality.sh $COMPILER"' > ci/quality.sh
cp flint ci/appimage.sh
export PATH="$work:$PATH"
unset COMPILER ARGS MAKEFLAGS MAKELEVEL INSTALL_PATH CARGO_TARGET_DIR
# The installed program of whoever runs this must never be touched.
export HOME="$work/home"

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
for name in run build check test fmt lint release install appimage ci clean help; do grep -qw "$name" out; done

# Install: build the release, keep the previous program and put the new one in its place.
if [ -f "$installer" ]; then cp "$installer" ci/install.sh; fi
mkdir -p target/flint/release target/release
echo new > target/flint/release/pr00fview
dest=$HOME/.local/bin/pr00fview
built='flint <build> <--locked> <--release> <-p> <pr00fview>'
installs() { make -s install "$@" >out 2>err && test ! -s err && grep -qxF "$built" out; }

installs # nothing there yet: no backup
cmp target/flint/release/pr00fview "$dest"
[ -x "$dest" ]
[ "$(ls -A "${dest%/*}")" = pr00fview ]

echo old > "$dest"
installs
cmp target/flint/release/pr00fview "$dest"
backup=("$dest".bak.*)
[ "${#backup[@]}" = 1 ]
[ "$(cat "${backup[0]}")" = old ]
grep -qxF "Previous program kept at ${backup[0]}" out
grep -qxF "Installed $dest" out

# Another destination, with spaces and shell characters, from another build folder.
other="$work/other dir/\$(touch injected)/pr00fview"
mkdir -p elsewhere/release
echo elsewhere > elsewhere/release/pr00fview
installs INSTALL_PATH="$other" CARGO_TARGET_DIR="$work/elsewhere"
[ "$(cat "$other")" = elsewhere ]
[ ! -e injected ]
cmp target/flint/release/pr00fview "$dest"

# A directory is not a program to replace.
mkdir "$work/folder"
! make -s install INSTALL_PATH="$work/folder" >out 2>err || exit 1
grep -q 'is a directory' err
[ -z "$(ls -A "$work/folder")" ]

# A copy that does not match leaves the installed program as it was, with nothing left over.
mkdir bad
printf '%s\n' '#!/bin/sh' 'exit 1' > bad/cmp
chmod +x bad/cmp
echo kept > "$dest"
rm "$dest".bak.*
! PATH="$work/bad:$PATH" make -s install >out 2>err || exit 1
[ "$(cat "$dest")" = kept ]
[ "$(ls -A "${dest%/*}")" = pr00fview ]

# The real gate, with every tool replaced: which compiler lints and builds the tests.
cp "$gate" ci/quality.sh
cp flint rustc
cp flint pkg-config
echo 'echo launcher-checked' > ci/test-flint.sh
cp flint python3
cp flint node
echo 'echo make-checked' > ci/test-make.sh
echo 'echo signing-checked' > ci/test-sign-release.sh
bash ci/quality.sh >out
for step in launcher-checked make-checked signing-checked 'python3 <-m> <unittest> <discover> <-s> <tests>' \
    'node <--test> <ci/test-extensions.mjs>'; do
    grep -qxF "$step" out
done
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
