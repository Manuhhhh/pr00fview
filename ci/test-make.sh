#!/usr/bin/env bash
# Check dispatch without launching the GUI, installing tools or cleaning real builds.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp Makefile "$work/"
cd "$work"
mkdir ci
printf '%s\n' '#!/bin/sh' 'printf "%s" "${0##*/}"; printf " <%s>" "$@"; echo' > flint
chmod +x flint
cp flint cargo
cp flint ci/quality.sh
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
expect 'cargo <clippy> <--workspace> <--all-targets> <--locked> <--> <-D> <warnings>' lint
expect 'cargo <build> <--locked> <--release> <-p> <pr00fview>' release
expect 'appimage.sh <>' appimage
expect 'quality.sh <>' ci
expect 'flint <clean> <-p> <pr00fview> <-p> <pr00fview-core> <-p> <verify-core>' clean
make -s help >out
for name in run build check test fmt lint release appimage ci clean help; do grep -qw "$name" out; done
