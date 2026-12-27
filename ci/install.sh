#!/usr/bin/env bash
# Replace the installed program with a built one, keeping a verified backup.
# Usage: install.sh <built program>; INSTALL_PATH overrides the destination.
set -euo pipefail
src=$1
dest=${INSTALL_PATH:-$HOME/.local/bin/pr00fview}
if [ -d "$dest" ]; then
    echo "install: $dest is a directory; INSTALL_PATH must name the program file" >&2
    exit 1
fi
mkdir -p -- "$(dirname -- "$dest")"
new=$(mktemp -- "$dest.new.XXXXXXXX")
trap 'rm -f -- "$new"' EXIT
install -m755 -- "$src" "$new"
cmp -- "$src" "$new"
if [ -e "$dest" ]; then
    backup=$(mktemp -- "$dest.bak.XXXXXXXX")
    cp -p -- "$dest" "$backup"
    cmp -- "$dest" "$backup"
    echo "Previous program kept at $backup"
fi
# A rename in the same folder: there is always a whole program at the destination.
mv -f -- "$new" "$dest"
echo "Installed $dest"
