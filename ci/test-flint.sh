#!/usr/bin/env bash
# Check which Flint ./flint starts, with fake installations in disposable repositories.
set -euo pipefail
cd "$(dirname "$0")/.."
launcher=$PWD/flint
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
work=$(cd "$work" && pwd -P)

# Nothing from the caller's Git or Flint setup may reach the fakes.
unset CARGO_TARGET_DIR FLINT_HOME RUSTUP_HOME RUSTUP_TOOLCHAIN
unset GIT_DIR GIT_COMMON_DIR GIT_WORK_TREE GIT_INDEX_FILE
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

fake() {
    mkdir -p "$(dirname "$1")"
    cat >"$1" <<'EOF'
#!/bin/sh
echo "ran=$0"
echo "args=$*"
echo "target=${CARGO_TARGET_DIR-}"
echo "flint_home=${FLINT_HOME-}"
echo "rustup_home=${RUSTUP_HOME-}"
echo "toolchain=${RUSTUP_TOOLCHAIN-}"
EOF
    chmod +x "$1"
}

# expect_local <checkout> <installation> [command prefix...]
expect_local() {
    local checkout=$1 tools=$2/.flint-local
    shift 2
    diff -u <(printf '%s\n' "ran=$tools/bin/flint" 'args=build a b' "target=$checkout/target/flint" \
        "flint_home=$tools" "rustup_home=$tools/rustup" 'toolchain=nightly-2026-11-13') \
        <("$@" "$checkout/flint" build 'a b')
}

# expect_path <checkout>
expect_path() {
    diff -u <(printf '%s\n' "ran=$work/bin/flint" 'args=build a b' "target=$1/target/flint" \
        'flint_home=' 'rustup_home=' 'toolchain=') <("$1/flint" build 'a b')
}

fake "$work/bin/flint"
export PATH="$work/bin:$PATH"

# Spaces in both paths: they must survive the lookup of the main worktree.
main="$work/main tree"
linked="$work/linked tree"
git init -q "$main"
cp "$launcher" "$main/flint"
git -C "$main" add flint
git -C "$main" -c user.name=test -c user.email=test@example.invalid commit -qm launcher
git -C "$main" worktree add -q -b linked "$linked"

# Without any local installation, both checkouts use PATH.
expect_path "$main"
expect_path "$linked"

# A linked worktree borrows the main one's installation, not its build output.
fake "$main/.flint-local/bin/flint"
expect_local "$main" "$main"
expect_local "$linked" "$main"

# Git variables of the caller, as set in hooks, do not redirect the lookup.
git init -q "$work/other"
expect_local "$linked" "$main" env GIT_DIR="$work/other/.git" GIT_WORK_TREE="$work/other"

diff -u <(echo "target=$work/shared") \
    <(CARGO_TARGET_DIR="$work/shared" "$linked/flint" | grep '^target=')

# A plain folder inside a repository is not a linked worktree: it borrows nothing.
mkdir "$main/copy"
cp "$launcher" "$main/copy/flint"
expect_path "$main/copy"

# The worktree's own installation wins.
fake "$linked/.flint-local/bin/flint"
expect_local "$linked" "$linked"

# No Flint anywhere.
rm -rf "$linked/.flint-local" "$main/.flint-local" "$work/bin/flint"
mkdir "$work/tools"
for tool in sh dirname git sed; do ln -s "$(command -v "$tool")" "$work/tools/$tool"; done
status=0
PATH="$work/tools" "$linked/flint" build >"$work/out" 2>"$work/err" || status=$?
test "$status" = 127
test ! -s "$work/out"
diff -u <(echo 'Flint not found. See Local development in README.md.') "$work/err"
