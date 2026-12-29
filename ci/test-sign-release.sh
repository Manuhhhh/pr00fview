#!/usr/bin/env bash
# Check that sign-release.sh signs only files of one version built from one known commit.
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/sign-release.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
unset PR00FVIEW_SIGNING_KEY
one=1111111111111111111111111111111111111111
two=2222222222222222222222222222222222222222

# release <file[=content]>...: a fresh release folder
release() {
    rm -rf "$work/out"
    mkdir "$work/out"
    local entry
    for entry in "$@"; do
        case $entry in
            *=*) echo "${entry#*=}" >"$work/out/${entry%%=*}" ;;
            *) echo built >"$work/out/$entry" ;;
        esac
    done
}
signs() {
    bash "$script" "$work/out" >"$work/log" 2>&1
    test -s "$work/out/SHA256SUMS"
}
refuses() {
    local code=0
    bash "$script" "$work/out" >"$work/log" 2>&1 || code=$?
    [ "$code" = 1 ]
    grep -qF "$1" "$work/log"
    [ ! -e "$work/out/SHA256SUMS" ]
}

linux=Pr00fview-1.0.0-x86_64.AppImage
windows=Pr00fview-1.0.0-x86_64.exe

release $linux COMMIT-linux=$one
signs
release $linux $windows COMMIT-linux=$one COMMIT-windows=$one
signs
[ "$(grep -c . "$work/out/SHA256SUMS")" = 2 ]
release $linux $windows COMMIT-linux=$one COMMIT-windows=$two
refuses 'built from different commits'
release $linux $windows COMMIT-linux=$one
refuses 'COMMIT-windows is missing'
release $windows COMMIT-windows=$one COMMIT-linux=$one
refuses 'the Linux files are missing'
release $linux
refuses 'COMMIT-linux is missing'
release $linux 'COMMIT-linux=$Format:%H$'
refuses 'COMMIT-linux does not hold a commit'
echo 'sign-release: ok'
