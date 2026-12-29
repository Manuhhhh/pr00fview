#!/usr/bin/env bash
# sign-release.sh DIR: write DIR/SHA256SUMS over every Pr00fview-* file of a release, for all
# systems, and sign it. The updater installs only what these signed sums list. The files of each
# system come with the commit they were built from (COMMIT-linux, COMMIT-windows): all must agree.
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
refuse() {
    echo "sign-release: $*" >&2
    exit 1
}
systems=()
for file in "${files[@]}"; do
    case $file in
        *.AppImage) systems+=(linux) ;;
        *) systems+=(windows) ;;
    esac
done
# A commit file without its artifacts means they were not copied here.
for record in COMMIT-*; do
    systems+=("${record#COMMIT-}")
done
commit=
for system in $(printf '%s\n' "${systems[@]}" | sort -u); do
    [ -f "COMMIT-$system" ] || refuse "COMMIT-$system is missing"
    built=$(tr -d '\r\n' <"COMMIT-$system")
    [[ $built =~ ^[0-9a-f]{40}$ ]] || refuse "COMMIT-$system does not hold a commit: $built"
    [ -z "$commit" ] || [ "$built" = "$commit" ] || refuse 'files built from different commits'
    commit=$built
done
compgen -G 'Pr00fview-*.AppImage' >/dev/null || [ ! -f COMMIT-linux ] || refuse 'the Linux files are missing'
compgen -G 'Pr00fview-*.exe' >/dev/null || [ ! -f COMMIT-windows ] || refuse 'the Windows files are missing'
echo "sign-release: files built from $commit"
sha256sum "${files[@]}" >SHA256SUMS
if [ -n "${PR00FVIEW_SIGNING_KEY:-}" ]; then
    ssh-keygen -Y sign -f "$PR00FVIEW_SIGNING_KEY" -n pr00fview-release SHA256SUMS
else
    echo 'sign-release: PR00FVIEW_SIGNING_KEY is not set, SHA256SUMS is not signed' >&2
fi
