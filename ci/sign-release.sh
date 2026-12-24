#!/usr/bin/env bash
# sign-release.sh DIR: write DIR/SHA256SUMS over every Pr00fview-* file of a release, for all
# systems, and sign it. The updater installs only what these signed sums list.
set -euo pipefail

cd "${1:?usage: sign-release.sh DIR}"
shopt -s nullglob
files=(Pr00fview-*)
[ "${#files[@]}" -gt 0 ] || { echo 'sign-release: no Pr00fview-* files' >&2; exit 1; }
# One release holds one version: a file left from another one would be signed as new.
versions=$(printf '%s\n' "${files[@]}" | sed 's/^Pr00fview-\(.*\)-x86_64.*/\1/' | sort -u)
if [ "$(wc -l <<<"$versions")" -ne 1 ]; then
    echo "sign-release: files of several versions: ${files[*]}" >&2
    exit 1
fi
rm -f SHA256SUMS SHA256SUMS.sig
sha256sum "${files[@]}" >SHA256SUMS
if [ -n "${PR00FVIEW_SIGNING_KEY:-}" ]; then
    ssh-keygen -Y sign -f "$PR00FVIEW_SIGNING_KEY" -n pr00fview-release SHA256SUMS
else
    echo 'sign-release: PR00FVIEW_SIGNING_KEY is not set, SHA256SUMS is not signed' >&2
fi
